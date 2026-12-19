//! H.264 (AVC420) frames over the RDP graphics pipeline (MS-RDPEGFX).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use ironrdp_egfx::pdu::{
    Avc420Region, CapabilitiesAdvertisePdu, CapabilitiesV103Flags, CapabilitiesV104Flags, CapabilitiesV107Flags,
    CapabilitiesV10Flags, CapabilitiesV81Flags, CapabilitySet,
};
use ironrdp_egfx::server::{GraphicsPipelineHandler, PlanarRegion};
use ironrdp_graphics::rdp6::{BgrAChannels, BitmapStreamEncoder};
use ironrdp_pdu::geometry::ExclusiveRectangle;
use ironrdp_server::{EgfxServerMessage, GfxContext, GfxServerFactory, GfxServerHandle, ServerEvent, ServerEventSender};
use openh264::encoder::{
    BitRate, Complexity, Encoder, EncoderConfig, FrameRate, IntraFramePeriod, QpRange, RateControlMode, UsageType,
};
use openh264::formats::YUVSlices;
use openh264::{OpenH264API, Timestamp};
use tokio::sync::mpsc::UnboundedSender;
use yuv::{BufferStoreMut, YuvConversionMode, YuvPlanarImageMut, YuvRange, YuvStandardMatrix};

use crate::proto::Rect;

/// How long a client that offers the graphics pipeline gets to finish
/// negotiating it before frames go out as bitmaps.
pub const NEGOTIATION: Duration = Duration::from_secs(2);
/// Unacknowledged frames on the wire: about a round trip's worth at 60 frames
/// a second, so a long link still shows every frame, but the fewest once
/// acknowledgements come back well behind the round trip, as frames then
/// only queue behind a slow link.
const IN_FLIGHT: (u32, u32) = (2, 8);
const FRAME_MS: f32 = 1000.0 / 60.0;
const BITRATE: u32 = 40_000_000;
/// Changes up to this many pixels go out losslessly as Planar bitmaps, which
/// skips the H.264 encode and decode; larger ones as H.264.
const PLANAR_MAX_AREA: usize = 256 * 128;
const QP: (u8, u8) = (10, 22);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum State {
    Negotiating,
    Ready,
    Declined,
}

/// One connection's graphics pipeline, shared by its factory, handler and display.
pub struct Pipeline {
    sender: Mutex<Option<UnboundedSender<ServerEvent>>>,
    state: Mutex<State>,
    pub changed: tokio::sync::Notify,
}

impl Pipeline {
    pub fn new() -> Arc<Self> {
        Arc::new(Self { sender: Mutex::new(None), state: Mutex::new(State::Negotiating), changed: Default::default() })
    }

    pub fn state(&self) -> State {
        *self.state.lock().unwrap()
    }

    fn set(&self, state: State) {
        *self.state.lock().unwrap() = state;
        self.changed.notify_one();
    }
}

pub struct Factory(pub Arc<Pipeline>);

impl ServerEventSender for Factory {
    fn set_sender(&mut self, sender: UnboundedSender<ServerEvent>) {
        *self.0.sender.lock().unwrap() = Some(sender);
    }
}

impl GfxServerFactory for Factory {
    fn build_gfx_handler(&self, _ctx: GfxContext) -> Box<dyn GraphicsPipelineHandler> {
        Box::new(Handler(self.0.clone()))
    }
}

struct Handler(Arc<Pipeline>);

impl GraphicsPipelineHandler for Handler {
    fn capabilities_advertise(&mut self, _pdu: &CapabilitiesAdvertisePdu) {}

    /// Only H.264 is encoded here; a client without it keeps bitmap updates.
    fn accept_capabilities(&mut self, negotiated: &CapabilitySet) -> bool {
        let avc = avc420(negotiated);
        if !avc {
            self.0.set(State::Declined);
        }
        avc
    }

    fn on_ready(&mut self, _negotiated: &CapabilitySet) {
        self.0.set(State::Ready);
    }

    fn on_frame_ack(&mut self, _frame_id: u32, _queue_depth: u32, _total_frames_decoded: u32) {
        self.0.changed.notify_one();
    }

    fn on_close(&mut self) {
        self.0.set(State::Declined);
    }
}

fn avc420(set: &CapabilitySet) -> bool {
    match set {
        CapabilitySet::V8_1 { flags } => flags.contains(CapabilitiesV81Flags::AVC420_ENABLED),
        CapabilitySet::V10 { flags } | CapabilitySet::V10_2 { flags } => !flags.contains(CapabilitiesV10Flags::AVC_DISABLED),
        CapabilitySet::V10_1 => true,
        CapabilitySet::V10_3 { flags } => !flags.contains(CapabilitiesV103Flags::AVC_DISABLED),
        CapabilitySet::V10_4 { flags }
        | CapabilitySet::V10_5 { flags }
        | CapabilitySet::V10_6 { flags }
        | CapabilitySet::V10_6Err { flags } => !flags.contains(CapabilitiesV104Flags::AVC_DISABLED),
        CapabilitySet::V10_7 { flags } => !flags.contains(CapabilitiesV107Flags::AVC_DISABLED),
        _ => false,
    }
}

/// Encodes one connection's frames onto a single output-sized surface.
pub struct Output {
    handle: GfxServerHandle,
    pipeline: Arc<Pipeline>,
    surface: Option<(u16, u16, u16)>,
    encoder: Option<Encoder>,
    planes: Option<Planes>,
    epoch: Instant,
}

/// A captured XRGB8888 frame.
pub struct Image<'a> {
    pub pixels: &'a [u8],
    pub width: u16,
    pub height: u16,
    pub stride: usize,
    pub y_invert: bool,
}

impl Output {
    pub fn new(handle: GfxServerHandle, pipeline: Arc<Pipeline>) -> Self {
        Self { handle, pipeline, surface: None, encoder: None, planes: None, epoch: Instant::now() }
    }

    /// Whether the client has room for another frame.
    pub fn accepts_frame(&self) -> bool {
        let mut server = self.handle.lock().unwrap();
        let window = match server.qoe_snapshot() {
            Some(qoe) if qoe.avg_rtt_ms < qoe.min_rtt_ms * 2.0 + 10.0 => (qoe.min_rtt_ms / FRAME_MS).ceil() as u32 + 1,
            _ => IN_FLIGHT.0,
        };
        server.set_max_frames_in_flight(window.clamp(IN_FLIGHT.0, IN_FLIGHT.1));
        !server.should_backpressure()
    }

    /// Encode and send `image`, of which only `damage` changed since the last
    /// frame (`None`: all of it). Returns the new output size when the pipeline
    /// was reset for it.
    pub fn send(&mut self, image: &Image<'_>, damage: Option<&[Rect]>) -> Result<Option<(u16, u16)>> {
        let (width, height) = (image.width, image.height);
        let mut resized = None;
        let mut damage = damage;
        if self.surface.map(|(_, w, h)| (w, h)) != Some((width, height)) {
            let mut server = self.handle.lock().unwrap();
            if self.surface.is_some() || server.output_dimensions() != (width, height) {
                server.resize(width, height);
                resized = Some((width, height));
            }
            let id = server.create_surface(width, height).context("create the graphics surface")?;
            server.map_surface_to_output(id, 0, 0);
            self.surface = Some((id, width, height));
            self.encoder = Some(encoder()?);
            self.planes = Some(Planes::new(usize::from(width), usize::from(height)));
            damage = None;
        }
        let (Some((surface, ..)), Some(encoder), Some(planes)) = (self.surface, self.encoder.as_mut(), self.planes.as_mut())
        else {
            return Err(anyhow!("graphics surface missing"));
        };

        let started = Instant::now();
        let whole = [Rect { x: 0, y: 0, width: u32::from(width), height: u32::from(height) }];
        let mut changed = Vec::new();
        for rect in damage.unwrap_or(&whole) {
            changed.extend(planes.update(image, rect)?);
        }
        let area: usize = changed.iter().map(|&(x0, y0, x1, y1)| (x1 - x0) * (y1 - y0)).sum();
        let elapsed = self.epoch.elapsed().as_millis() as u64;
        if damage.is_some() {
            // The compositor also reports damage under the pointer, which the
            // client draws itself; such frames would only spend a frame slot.
            if changed.is_empty() {
                return Ok(resized);
            }
            if area <= PLANAR_MAX_AREA {
                let regions = changed.iter().map(|&bounds| planar(image, bounds)).collect::<Result<Vec<_>>>()?;
                let bytes: usize = regions.iter().map(|region| region.bitmap_data.len()).sum();
                let mut server = self.handle.lock().unwrap();
                server
                    .try_send_planar_update(surface, None, regions, elapsed as u32)
                    .map_err(|error| anyhow!("send the Planar frame: {error:?}"))?;
                let messages = server.drain_output();
                let channel = server.channel_id();
                drop(server);
                tracing::debug!(area, bytes, micros = started.elapsed().as_micros() as u64, "Planar frame");
                self.flush(channel, messages)?;
                return Ok(resized);
            }
        }
        let converted = started.elapsed();
        let (w, h) = (planes.width, planes.height);
        let yuv = YUVSlices::new((&planes.y, &planes.u, &planes.v), (w, h), (w, w / 2, w / 2));
        let data = encoder
            .encode_at(&yuv, Timestamp::from_millis(elapsed))
            .map_err(|error| anyhow!("H.264 encode: {error}"))?
            .to_vec();
        tracing::debug!(
            area,
            bytes = data.len(),
            convert_us = converted.as_micros() as u64,
            encode_us = (started.elapsed() - converted).as_micros() as u64,
            "H.264 frame"
        );

        let mut server = self.handle.lock().unwrap();
        if !data.is_empty() {
            let region = Avc420Region { left: 0, top: 0, right: width, bottom: height, quantization_parameter: QP.1, quality: 100 };
            server
                .try_send_avc420_frame(surface, &data, &[region], elapsed as u32)
                .map_err(|error| anyhow!("send the H.264 frame: {error:?}"))?;
        }
        let messages = server.drain_output();
        let channel = server.channel_id();
        drop(server);
        self.flush(channel, messages)?;
        Ok(resized)
    }

    fn flush(&self, channel: Option<u32>, messages: Vec<ironrdp_dvc::DvcMessage>) -> Result<()> {
        if !messages.is_empty() {
            let channel = channel.context("graphics channel closed")?;
            let messages =
                ironrdp_dvc::encode_dvc_messages(channel, messages, ironrdp_svc::ChannelFlags::SHOW_PROTOCOL)
                    .map_err(|error| anyhow!("encode graphics messages: {error}"))?;
            self.pipeline
                .sender
                .lock()
                .unwrap()
                .as_ref()
                .context("connection not started")?
                .send(ServerEvent::Egfx(EgfxServerMessage::SendMessages { messages }))
                .map_err(|_| anyhow!("connection closed"))?;
        }
        Ok(())
    }
}

/// Columns `x0..x1` and rows `y0..y1`.
type Bounds = (usize, usize, usize, usize);

/// Lossless, top-down Planar bitmap of `bounds`.
fn planar(image: &Image<'_>, (x0, y0, x1, y1): Bounds) -> Result<PlanarRegion> {
    let (w, h) = (x1 - x0, y1 - y0);
    let mut pixels = Vec::with_capacity(w * h * 4);
    for row in y0..y1 {
        let source = if image.y_invert { usize::from(image.height) - 1 - row } else { row };
        let start = source * image.stride + x0 * 4;
        pixels.extend_from_slice(image.pixels.get(start..start + w * 4).context("short frame")?);
    }
    let mut data = vec![0; w * h * 4 + 1024];
    let len = BitmapStreamEncoder::new(w, h)
        .encode_bitmap::<BgrAChannels>(&pixels, &mut data, true)
        .map_err(|error| anyhow!("Planar encode: {error:?}"))?;
    data.truncate(len);
    Ok(PlanarRegion {
        destination: ExclusiveRectangle { left: x0 as u16, top: y0 as u16, right: x1 as u16, bottom: y1 as u16 },
        bitmap_data: data,
        alpha: None,
    })
}

fn encoder() -> Result<Encoder> {
    let config = EncoderConfig::new()
        .usage_type(UsageType::ScreenContentRealTime)
        .rate_control_mode(RateControlMode::Quality)
        .bitrate(BitRate::from_bps(BITRATE))
        .max_frame_rate(FrameRate::from_hz(120.0))
        .skip_frames(false)
        .complexity(Complexity::Low)
        .qp(QpRange::new(QP.0, QP.1))
        .scene_change_detect(true)
        .background_detection(false)
        .adaptive_quantization(false)
        .intra_frame_period(IntraFramePeriod::from_num_frames(0));
    Encoder::with_api_config(OpenH264API::from_source(), config).map_err(|error| anyhow!("H.264 encoder: {error}"))
}

/// I420 copy of the screen, converted only where it changed.
struct Planes {
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
    width: usize,
    height: usize,
    scratch: Vec<u8>,
    before: Vec<u8>,
}

impl Planes {
    fn new(width: usize, height: usize) -> Self {
        let chroma = width * height / 4;
        Self {
            y: vec![0; width * height],
            u: vec![128; chroma],
            v: vec![128; chroma],
            width,
            height,
            scratch: Vec::new(),
            before: Vec::new(),
        }
    }

    /// Convert `rect`, widened to whole 2x2 chroma blocks. Returns the bounds
    /// of what actually changed.
    fn update(&mut self, image: &Image<'_>, rect: &Rect) -> Result<Option<Bounds>> {
        let x0 = (rect.x as usize & !1).min(self.width);
        let y0 = (rect.y as usize & !1).min(self.height);
        let x1 = ((rect.x as usize + rect.width as usize + 1) & !1).min(self.width);
        let y1 = ((rect.y as usize + rect.height as usize + 1) & !1).min(self.height);
        if x1 <= x0 || y1 <= y0 {
            return Ok(None);
        }
        let (w, h) = (x1 - x0, y1 - y0);
        let (source, stride) = if image.y_invert {
            self.scratch.clear();
            for row in y0..y1 {
                let start = (self.height - 1 - row) * image.stride + x0 * 4;
                self.scratch.extend_from_slice(image.pixels.get(start..start + w * 4).context("short frame")?);
            }
            (&self.scratch[..], w * 4)
        } else {
            let start = y0 * image.stride + x0 * 4;
            (image.pixels.get(start..start + (h - 1) * image.stride + w * 4).context("short frame")?, image.stride)
        };
        let chroma_width = self.width / 2;
        let luma_rows = (self.width, x0, x1, y0, y1);
        let chroma_rows = (chroma_width, x0 / 2, x1 / 2, y0 / 2, y1 / 2);
        self.before.clear();
        for row in rows(&self.y, luma_rows).chain(rows(&self.u, chroma_rows)).chain(rows(&self.v, chroma_rows)) {
            self.before.extend_from_slice(row);
        }
        let luma = y0 * self.width + x0;
        let chroma = y0 / 2 * chroma_width + x0 / 2;
        let chroma_end = chroma + (h / 2 - 1) * chroma_width + w / 2;
        let mut planar = YuvPlanarImageMut {
            y_plane: BufferStoreMut::Borrowed(&mut self.y[luma..luma + (h - 1) * self.width + w]),
            y_stride: self.width as u32,
            u_plane: BufferStoreMut::Borrowed(&mut self.u[chroma..chroma_end]),
            u_stride: chroma_width as u32,
            v_plane: BufferStoreMut::Borrowed(&mut self.v[chroma..chroma_end]),
            v_stride: chroma_width as u32,
            width: w as u32,
            height: h as u32,
        };
        // RDP AVC420 is BT.709 full range.
        yuv::bgra_to_yuv420(
            &mut planar,
            source,
            stride as u32,
            YuvRange::Full,
            YuvStandardMatrix::Bt709,
            YuvConversionMode::Balanced,
        )
        .map_err(|error| anyhow!("convert to YUV: {error:?}"))?;

        let mut bounds: Option<Bounds> = None;
        let mut offset = 0;
        let planes = [(&self.y, luma_rows, 1), (&self.u, chroma_rows, 2), (&self.v, chroma_rows, 2)];
        for (plane, area, scale) in planes {
            for (index, row) in rows(plane, area).enumerate() {
                let old = &self.before[offset..offset + row.len()];
                offset += row.len();
                let Some(first) = row.iter().zip(old).position(|(new, old)| new != old) else { continue };
                let last = row.len() - row.iter().rev().zip(old.iter().rev()).position(|(new, old)| new != old).unwrap_or(0);
                let (left, right) = (x0 + first * scale, x0 + last * scale);
                let (top, bottom) = (area.3 * scale + index * scale, area.3 * scale + (index + 1) * scale);
                bounds = Some(match bounds {
                    None => (left, top, right, bottom),
                    Some((l, t, r, b)) => (l.min(left), t.min(top), r.max(right), b.max(bottom)),
                });
            }
        }
        Ok(bounds.map(|(l, t, r, b)| (l & !1, t & !1, ((r + 1) & !1).min(self.width), ((b + 1) & !1).min(self.height))))
    }
}

/// Rows `y0..y1`, columns `x0..x1` of a plane with `stride`.
fn rows(plane: &[u8], (stride, x0, x1, y0, y1): (usize, usize, usize, usize, usize)) -> impl Iterator<Item = &[u8]> {
    (y0..y1).map(move |row| &plane[row * stride + x0..row * stride + x1])
}
