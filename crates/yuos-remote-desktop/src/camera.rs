//! Camera, on demand as with Windows: the client's camera runs only while an
//! app in the session captures from the "Remote Camera". The root login
//! worker gives each remote session a v4l2loopback device, which apps see as
//! an ordinary webcam. The bridge writes to it, which keeps it listed, and
//! v4l2loopback tells it when an app starts and stops capturing; the daemon
//! then opens and closes the client's camera channel (MS-RDPECAM). The bridge
//! decodes what arrives (H.264, MJPEG or raw) into 1280x720 I420 pictures.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::num::NonZeroU8;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use ironrdp_dvc::DrdynvcServer;
use ironrdp_rdpecam::pdu::{DeviceDescriptor, MediaFormat, MediaType, ProtocolVersion};
use ironrdp_rdpecam::{DesiredCameraFormat, DeviceServer, EnumerationServer};
use ironrdp_server::{DynamicChannelFactory, ServerEvent};
use openh264::formats::YUVSource;
use tokio::sync::mpsc::UnboundedSender;

use crate::server::{Bound, Link};

const WIDTH: usize = 1280;
const HEIGHT: usize = 720;
const DESIRED: DesiredCameraFormat =
    DesiredCameraFormat { width: 1280, height: 720, frame_rate: 30.0, max_width: 1920, max_height: 1080 };
/// Pictures requested ahead, so a long round trip does not lower the frame rate.
const OUTSTANDING: NonZeroU8 = NonZeroU8::new(8).unwrap();

/// A session's v4l2loopback device, made by the root login worker for the
/// signed-in user and removed at logout.
pub struct Device(u32);

const CONTROL: &str = "/dev/v4l2loopback";
const CTL_ADD: libc::c_ulong = 0x4048_7e01;
const CTL_REMOVE: libc::c_ulong = 0x4004_7e02;

#[repr(C)]
struct LoopbackConfig {
    output_nr: i32,
    unused: i32,
    card_label: [u8; 32],
    min_width: u32,
    max_width: u32,
    min_height: u32,
    max_height: u32,
    max_buffers: i32,
    max_openers: i32,
    debug: i32,
    announce_all_caps: i32,
}

impl Device {
    /// Apps list the camera as `name`, at most 31 bytes. `None` when the system has no v4l2loopback module.
    pub fn create(uid: u32, gid: u32, name: &str) -> Option<Self> {
        if !std::path::Path::new(CONTROL).exists() {
            let _ = Command::new("modprobe").args(["v4l2loopback", "devices=0"]).status();
        }
        let control = File::open(CONTROL).ok()?;
        let mut card_label = [0; 32];
        card_label[..name.len()].copy_from_slice(name.as_bytes());
        let mut config = LoopbackConfig {
            output_nr: -1,
            unused: -1,
            card_label,
            min_width: 0,
            max_width: 0,
            min_height: 0,
            max_height: 0,
            max_buffers: 0,
            max_openers: 0,
            debug: 0,
            announce_all_caps: 0,
        };
        let number = unsafe { libc::ioctl(control.as_raw_fd(), CTL_ADD, &mut config) };
        if number < 0 {
            tracing::warn!(error = %std::io::Error::last_os_error(), "no remote camera device");
            return None;
        }
        let device = Self(number as u32);
        // udev sets the node's group and mode first; the user owns it after.
        let _ = Command::new("udevadm").args(["settle", "--timeout=5"]).status();
        let path = device.path();
        std::os::unix::fs::chown(&path, Some(uid), Some(gid)).ok()?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).ok()?;
        Some(device)
    }

    pub fn path(&self) -> String {
        format!("/dev/video{}", self.0)
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        if let Ok(control) = File::open(CONTROL) {
            unsafe { libc::ioctl(control.as_raw_fd(), CTL_REMOVE, libc::c_ulong::from(self.0)) };
        }
    }
}

/// The connection's camera list from the client.
pub struct Factory(pub Arc<Bound>);

impl DynamicChannelFactory for Factory {
    fn attach(&self, channels: DrdynvcServer) -> DrdynvcServer {
        let (added, removed) = (self.0.clone(), self.0.clone());
        channels.with_dynamic_channel(EnumerationServer::new(
            Box::new(move |version, device| {
                if let Some(link) = added.link.get() {
                    link.camera_added(&added, Camera { version, device, capture: None });
                }
            }),
            Box::new(move |_, channel_name| {
                if let Some(link) = removed.link.get() {
                    link.camera_removed(&channel_name);
                }
            }),
        ))
    }
}

/// The client camera the session uses, and its capture while an app captures.
pub struct Camera {
    version: ProtocolVersion,
    pub device: DeviceDescriptor,
    pub capture: Option<Arc<Capture>>,
}

/// One capture: its channel's ID once created, and whether the session still
/// captures.
pub struct Capture {
    channel: AtomicU32,
    wanted: AtomicBool,
    closed: AtomicBool,
}

impl Capture {
    /// Open a channel to the client's camera; it starts sending pictures.
    pub fn start(link: Arc<Link>, events: UnboundedSender<ServerEvent>, camera: &Camera) -> Arc<Self> {
        let capture = Arc::new(Self { channel: AtomicU32::new(0), wanted: AtomicBool::new(true), closed: AtomicBool::new(false) });
        let (shared, device, version) = (capture.clone(), camera.device.clone(), camera.version);
        let _ = events.clone().send(ServerEvent::CreateDynamicChannel(Box::new(move |channel| {
            shared.channel.store(channel, Ordering::Release);
            let on_frame = Box::new(move |media_type: MediaType, data: &[u8]| {
                if shared.wanted.load(Ordering::Acquire) {
                    link.camera_frame(&media_type, data);
                } else {
                    shared.close(&events);
                }
            });
            Box::new(DeviceServer::new(&device, version, DESIRED, on_frame).with_h264(true).with_outstanding_sample_requests(OUTSTANDING))
        })));
        capture
    }

    /// Stop the client's camera; a channel still being created closes on its
    /// first picture.
    pub fn stop(&self, events: &UnboundedSender<ServerEvent>) {
        self.wanted.store(false, Ordering::Release);
        self.close(events);
    }

    fn close(&self, events: &UnboundedSender<ServerEvent>) {
        let channel = self.channel.load(Ordering::Acquire);
        if channel != 0 && !self.closed.swap(true, Ordering::AcqRel) {
            let _ = events.send(ServerEvent::CloseDynamicChannel { channel_id: channel, is_current: Box::new(|| true) });
        }
    }
}

/// The bridge's side: the writer of the session's camera device.
pub struct Writer {
    file: File,
    picture: Vec<u8>,
    h264: Option<openh264::decoder::Decoder>,
    capturing: bool,
}

const VIDIOC_S_FMT: libc::c_ulong = 0xc0d0_5605;
const VIDIOC_SUBSCRIBE_EVENT: libc::c_ulong = 0x4020_565a;
const VIDIOC_DQEVENT: libc::c_ulong = 0x8088_5659;
const BUF_TYPE_VIDEO_OUTPUT: u32 = 2;
const PIX_FMT_YUV420: u32 = u32::from_le_bytes(*b"YU12");
const FIELD_NONE: u32 = 1;
/// v4l2loopback's count of apps capturing.
const EVENT_CLIENT_USAGE: u32 = 0x0800_0000 + 0x08E0_0000 + 1;

#[repr(C)]
struct Format {
    kind: u32,
    _pad: u32,
    width: u32,
    height: u32,
    pixelformat: u32,
    field: u32,
    bytesperline: u32,
    sizeimage: u32,
    _rest: [u32; 6],
    _union: [u8; 200 - 48],
}

#[repr(C)]
struct Subscription {
    kind: u32,
    id: u32,
    flags: u32,
    reserved: [u32; 5],
}

#[repr(C)]
struct Event {
    kind: u32,
    _pad: u32,
    data: [u8; 64],
    _rest: [u8; 64],
}

impl Writer {
    pub fn open(path: &str) -> Result<Self> {
        let file = OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(path)?;
        let size = WIDTH * HEIGHT * 3 / 2;
        let mut format = Format {
            kind: BUF_TYPE_VIDEO_OUTPUT,
            _pad: 0,
            width: WIDTH as u32,
            height: HEIGHT as u32,
            pixelformat: PIX_FMT_YUV420,
            field: FIELD_NONE,
            bytesperline: WIDTH as u32,
            sizeimage: size as u32,
            _rest: [0; 6],
            _union: [0; 152],
        };
        let mut subscription = Subscription { kind: EVENT_CLIENT_USAGE, id: 0, flags: 0, reserved: [0; 5] };
        if unsafe { libc::ioctl(file.as_raw_fd(), VIDIOC_S_FMT, &mut format) } < 0
            || unsafe { libc::ioctl(file.as_raw_fd(), VIDIOC_SUBSCRIBE_EVENT, &mut subscription) } < 0
        {
            return Err(anyhow!("set up the camera device: {}", std::io::Error::last_os_error()));
        }
        let mut writer = Self { file, picture: black(), h264: None, capturing: false };
        // A device that has been written to is listed as a camera.
        writer.show();
        Ok(writer)
    }

    pub fn fd(&self) -> RawFd {
        self.file.as_raw_fd()
    }

    /// Whether apps started (`Some(true)`) or stopped (`Some(false)`) capturing.
    pub fn changed(&mut self) -> Option<bool> {
        let mut changed = None;
        let mut event = Event { kind: 0, _pad: 0, data: [0; 64], _rest: [0; 64] };
        while unsafe { libc::ioctl(self.file.as_raw_fd(), VIDIOC_DQEVENT, &mut event) } == 0 {
            if event.kind != EVENT_CLIENT_USAGE {
                continue;
            }
            let capturing = u32::from_ne_bytes(event.data[..4].try_into().unwrap()) > 0;
            if capturing != self.capturing {
                self.capturing = capturing;
                changed = Some(capturing);
                if capturing {
                    // Something to show until the client's camera starts.
                    self.picture = black();
                    self.h264 = None;
                    self.show();
                }
            }
        }
        changed
    }

    /// A picture from the client's camera.
    pub fn frame(&mut self, format: u8, width: u32, height: u32, data: &[u8]) {
        let (width, height) = (width as usize, height as usize);
        match MediaFormat::try_from(format) {
            Ok(MediaFormat::H264) => {
                if self.h264.is_none() {
                    self.h264 = openh264::decoder::Decoder::new().ok();
                }
                let Some(decoder) = &mut self.h264 else { return };
                if let Ok(Some(yuv)) = decoder.decode(data) {
                    let (width, height) = yuv.dimensions();
                    let strides = yuv.strides();
                    let source = Planes { width, height, planes: [yuv.y(), yuv.u(), yuv.v()], strides: [strides.0, strides.1, strides.2], full_range: false };
                    source.scale_into(&mut self.picture);
                }
            }
            Ok(MediaFormat::Mjpg) => {
                let options = zune_jpeg::zune_core::options::DecoderOptions::default()
                    .jpeg_set_out_colorspace(zune_jpeg::zune_core::colorspace::ColorSpace::YCbCr);
                let mut decoder = zune_jpeg::JpegDecoder::new_with_options(std::io::Cursor::new(data), options);
                let (Ok(pixels), Some(info)) = (decoder.decode(), decoder.info()) else { return };
                let (width, height) = (usize::from(info.width), usize::from(info.height));
                if pixels.len() < width * height * 3 {
                    return;
                }
                let [y, u, v] = from_ycbcr(&pixels, width, height);
                Planes { width, height, planes: [&y, &u, &v], strides: [width, width / 2, width / 2], full_range: true }
                    .scale_into(&mut self.picture);
            }
            Ok(MediaFormat::I420) if data.len() >= width * height * 3 / 2 => {
                let (y, chroma) = data.split_at(width * height);
                let (u, v) = chroma.split_at(width / 2 * (height / 2));
                Planes { width, height, planes: [y, u, v], strides: [width, width / 2, width / 2], full_range: false }
                    .scale_into(&mut self.picture);
            }
            Ok(MediaFormat::Nv12) if data.len() >= width * height * 3 / 2 => {
                let (y, uv) = data.split_at(width * height);
                let u: Vec<u8> = uv.iter().step_by(2).copied().collect();
                let v: Vec<u8> = uv.iter().skip(1).step_by(2).copied().collect();
                Planes { width, height, planes: [y, &u, &v], strides: [width, width / 2, width / 2], full_range: false }
                    .scale_into(&mut self.picture);
            }
            Ok(MediaFormat::Yuy2) if data.len() >= width * height * 2 => {
                let [y, u, v] = from_yuy2(data, width, height);
                Planes { width, height, planes: [&y, &u, &v], strides: [width, width / 2, width / 2], full_range: false }
                    .scale_into(&mut self.picture);
            }
            _ => return,
        }
        self.show();
    }

    /// A full device buffer drops the picture rather than waiting.
    fn show(&mut self) {
        let _ = self.file.write(&self.picture);
    }
}

fn black() -> Vec<u8> {
    let mut picture = vec![16; WIDTH * HEIGHT];
    picture.resize(WIDTH * HEIGHT * 3 / 2, 128);
    picture
}

/// Planes from JPEG's interleaved Y, Cb, Cr, with the chroma of every second
/// pixel of every second row.
fn from_ycbcr(pixels: &[u8], width: usize, height: usize) -> [Vec<u8>; 3] {
    let y = pixels.chunks_exact(3).map(|pixel| pixel[0]).collect();
    let (mut u, mut v) = (Vec::new(), Vec::new());
    for row in (0..height / 2 * 2).step_by(2) {
        for pixel in pixels[row * width * 3..][..width / 2 * 2 * 3].chunks_exact(6) {
            u.push(pixel[1]);
            v.push(pixel[2]);
        }
    }
    [y, u, v]
}

/// Planes from YUY2 (Y0 U Y1 V), with the chroma of every second row.
fn from_yuy2(data: &[u8], width: usize, height: usize) -> [Vec<u8>; 3] {
    let y = data[..width * height * 2].iter().step_by(2).copied().collect();
    let (mut u, mut v) = (Vec::new(), Vec::new());
    for row in (0..height / 2 * 2).step_by(2) {
        for pair in data[row * width * 2..][..width / 2 * 4].chunks_exact(4) {
            u.push(pair[1]);
            v.push(pair[3]);
        }
    }
    [y, u, v]
}

/// A 4:2:0 picture.
struct Planes<'a> {
    width: usize,
    height: usize,
    planes: [&'a [u8]; 3],
    strides: [usize; 3],
    /// JPEG's 0-255 levels, rather than video's 16-235.
    full_range: bool,
}

impl Planes<'_> {
    /// Fit into the device's picture, keeping the shape, with black bars.
    fn scale_into(&self, picture: &mut [u8]) {
        if self.width < 2 || self.height < 2 {
            return;
        }
        let (width, height) = if self.width * HEIGHT > self.height * WIDTH {
            (WIDTH, (WIDTH * self.height / self.width) & !1)
        } else {
            ((HEIGHT * self.width / self.height) & !1, HEIGHT)
        };
        let (left, top) = ((WIDTH - width) / 2 & !1, (HEIGHT - height) / 2 & !1);
        let (luma, chroma) = picture.split_at_mut(WIDTH * HEIGHT);
        if width < WIDTH || height < HEIGHT {
            luma.fill(16);
            chroma.fill(128);
        }
        let (cb, cr) = chroma.split_at_mut(WIDTH / 2 * (HEIGHT / 2));
        let level = |value: u8, luma: bool| match (self.full_range, luma) {
            (false, _) => value,
            (true, true) => (16 + u32::from(value) * 219 / 255) as u8,
            (true, false) => (128 + (i32::from(value) - 128) * 224 / 255) as u8,
        };
        for row in 0..height {
            let source = &self.planes[0][row * self.height / height * self.strides[0]..];
            let target = &mut luma[(top + row) * WIDTH + left..][..width];
            for (column, sample) in target.iter_mut().enumerate() {
                *sample = level(source[column * self.width / width], true);
            }
        }
        let (width, height, left, top) = (width / 2, height / 2, left / 2, top / 2);
        let (source_width, source_height) = (self.width / 2, self.height / 2);
        for (plane, target_plane) in [(1, &mut *cb), (2, &mut *cr)] {
            for row in 0..height {
                let source = &self.planes[plane][row * source_height / height * self.strides[plane]..];
                let target = &mut target_plane[(top + row) * (WIDTH / 2) + left..][..width];
                for (column, sample) in target.iter_mut().enumerate() {
                    *sample = level(source[column * source_width / width], false);
                }
            }
        }
    }
}
