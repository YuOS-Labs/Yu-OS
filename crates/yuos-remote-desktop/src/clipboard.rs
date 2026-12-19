//! Clipboard sharing. The client's clipboard channel ends in the daemon, which
//! relays it to the bridge; there IronRDP's data-control backend keeps the
//! session's Wayland clipboard in step with the client's, turning text and
//! images into the formats Windows and macOS use. Data moves only when
//! something pastes.

use std::os::fd::{AsRawFd, OwnedFd};
use std::sync::Arc;

use anyhow::Result;
use ironrdp_cliprdr::backend::{ClipboardMessage, ClipboardMessageProxy, CliprdrBackend, CliprdrBackendFactory};
use ironrdp_cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest, FileContentsResponse,
    FormatDataRequest, FormatDataResponse, LockDataId,
};
use ironrdp_cliprdr_native::LinuxClipboard;
use ironrdp_server::{CliprdrServerFactory, ServerEvent, ServerEventSender};
use tokio::sync::mpsc::UnboundedSender;

use crate::proto::{self, ToBridge, ToDaemon};
use crate::server::Bound;

/// The daemon's clipboard channel for one connection.
pub struct Factory(pub Arc<Bound>);

impl CliprdrBackendFactory for Factory {
    fn build_cliprdr_backend(&self) -> Box<dyn CliprdrBackend> {
        Box::new(Relay { bound: self.0.clone(), started: false })
    }
}

impl ServerEventSender for Factory {
    fn set_sender(&mut self, _sender: UnboundedSender<ServerEvent>) {}
}

impl CliprdrServerFactory for Factory {}

/// Hands the channel's callbacks to the bridge of the bound session.
struct Relay {
    bound: Arc<Bound>,
    started: bool,
}

ironrdp_core::impl_as_any!(Relay);

impl std::fmt::Debug for Relay {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Relay")
    }
}

impl Relay {
    fn send(&self, message: ToBridge, fd: Option<OwnedFd>) {
        if let Some(link) = self.bound.link.get() {
            link.send_with(message, fd);
        }
    }
}

impl CliprdrBackend for Relay {
    fn temporary_directory(&self) -> &str {
        ".cliprdr"
    }

    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::empty()
    }

    fn on_ready(&mut self) {}

    fn on_request_format_list(&mut self) {}

    fn on_process_negotiated_capabilities(&mut self, _capabilities: ClipboardGeneralCapabilityFlags) {}

    /// The channel starts with the client's clipboard, as in Windows App; the
    /// session's copies go to the client from then on.
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        self.send(ToBridge::ClipboardOffer(formats.to_vec()), None);
        if !std::mem::replace(&mut self.started, true) {
            self.send(ToBridge::ClipboardAdvertise, None);
        }
    }

    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        self.send(ToBridge::ClipboardRender(request.format.value()), None);
    }

    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        let blob = (!response.is_error()).then(|| proto::blob(response.data()).ok()).flatten();
        self.send(ToBridge::ClipboardData { ok: blob.is_some() }, blob);
    }

    fn on_file_contents_request(&mut self, _request: FileContentsRequest) {}

    fn on_file_contents_response(&mut self, _response: FileContentsResponse<'_>) {}

    fn on_lock(&mut self, _data_id: LockDataId) {}

    fn on_unlock(&mut self, _data_id: LockDataId) {}
}

/// A message from the bridge for the connection's clipboard channel.
pub fn from_bridge(message: ToDaemon, fd: Option<OwnedFd>) -> Option<ClipboardMessage> {
    Some(match message {
        ToDaemon::ClipboardOffer(formats) => ClipboardMessage::SendInitiateCopy(formats),
        ToDaemon::ClipboardData { ok } => ClipboardMessage::SendFormatData(response(ok, fd)),
        ToDaemon::ClipboardPaste(format) => ClipboardMessage::SendInitiatePaste(ClipboardFormatId::new(format)),
        _ => return None,
    })
}

fn response(ok: bool, fd: Option<OwnedFd>) -> FormatDataResponse<'static> {
    match fd.filter(|_| ok).map(proto::read_blob) {
        Some(Ok(data)) => FormatDataResponse::new_data(data),
        _ => FormatDataResponse::new_error(),
    }
}

/// The bridge's side: the session's clipboard.
pub struct Session {
    clipboard: LinuxClipboard,
    backend: Box<dyn CliprdrBackend>,
}

impl Session {
    pub fn open(daemon: &OwnedFd) -> Result<Self> {
        let clipboard = LinuxClipboard::new(ToDaemonProxy(daemon.try_clone()?))?;
        let backend = clipboard.backend_factory().build_cliprdr_backend();
        Ok(Self { clipboard, backend })
    }

    pub fn handle(&mut self, message: ToBridge, fd: Option<OwnedFd>) {
        match message {
            ToBridge::ClipboardReset => self.backend = self.clipboard.backend_factory().build_cliprdr_backend(),
            ToBridge::ClipboardAdvertise => self.backend.on_request_format_list(),
            ToBridge::ClipboardOffer(formats) => self.backend.on_remote_copy(&formats),
            ToBridge::ClipboardRender(format) => {
                self.backend.on_format_data_request(FormatDataRequest { format: ClipboardFormatId::new(format) })
            }
            ToBridge::ClipboardData { ok } => self.backend.on_format_data_response(response(ok, fd)),
            _ => {}
        }
    }
}

/// Sends the session clipboard's messages to the daemon, from the clipboard
/// thread; each is one datagram, so they never interleave with the bridge's.
#[derive(Debug)]
struct ToDaemonProxy(OwnedFd);

impl ClipboardMessageProxy for ToDaemonProxy {
    fn send_clipboard_message(&self, message: ClipboardMessage) {
        let (message, blob) = match message {
            ClipboardMessage::SendInitiateCopy(formats) => (ToDaemon::ClipboardOffer(formats), None),
            ClipboardMessage::SendFormatData(response) => {
                let blob = (!response.is_error()).then(|| proto::blob(response.data()).ok()).flatten();
                (ToDaemon::ClipboardData { ok: blob.is_some() }, blob)
            }
            ClipboardMessage::SendInitiatePaste(format) => (ToDaemon::ClipboardPaste(format.value()), None),
            ClipboardMessage::Error(error) => return tracing::warn!(%error, "session clipboard"),
            _ => return,
        };
        let fd = blob.as_ref().map(|blob| blob.as_raw_fd());
        if let Err(error) = proto::send(self.0.as_raw_fd(), &message.encode(), fd) {
            tracing::debug!(%error, "clipboard message dropped");
        }
    }
}
