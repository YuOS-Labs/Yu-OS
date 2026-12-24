// SPDX-License-Identifier: GPL-3.0-only

use std::cell::UnsafeCell;
use std::ffi::CString;
use std::io::Write;
use std::os::fd::BorrowedFd;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::ptr;
use std::sync::Arc;
use std::thread::ThreadId;

use yuos_display_control::desktop::{
    self, Command as DesktopCommand, MarkPlace, MouseAct, MouseButton, PixelRegion, PointerTarget,
};
use yuos_display_control::selection::Payload;
use yuos_display_control::Error;

use crate::authority::{Authority, Origin};

struct YuOsCompositor {
    owner: ThreadId,
    authority: UnsafeCell<Authority>,
}

struct YuOsSelection {
    payload: Arc<Payload>,
    mimes: Vec<CString>,
}

#[derive(Default)]
#[repr(C)]
struct YuOsCommand {
    serial: u64,
    token: u64,
    kind: u32,
}

#[repr(C)]
struct YuOsDesktopRequest {
    kind: u32,
    identifier: u64,
    app_id: [u8; 256],
    workspace: [u8; 80],
    observation: [u8; 33],
    expires_ms: u64,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    keys: [u8; 64],
    button: u32,
    count: u32,
    to_x: u32,
    to_y: u32,
    scroll_x: i32,
    scroll_y: i32,
}

impl YuOsDesktopRequest {
    fn place(&mut self, region: PixelRegion) {
        self.x = region.x;
        self.y = region.y;
        self.width = region.width;
        self.height = region.height;
    }
}

impl Default for YuOsDesktopRequest {
    fn default() -> Self {
        Self {
            kind: 0,
            identifier: 0,
            app_id: [0; 256],
            workspace: [0; 80],
            observation: [0; 33],
            expires_ms: 0,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            keys: [0; 64],
            button: 0,
            count: 0,
            to_x: 0,
            to_y: 0,
            scroll_x: 0,
            scroll_y: 0,
        }
    }
}

fn boundary<T>(failure: T, operation: impl FnOnce() -> Result<T, Error>) -> T {
    // Rust unwinding must never cross the native compositor ABI.
    match catch_unwind(AssertUnwindSafe(operation)) {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => {
            let _ = writeln!(std::io::stderr(), "Yu OS compositor control: {error}");
            failure
        }
        Err(_) => {
            let _ = writeln!(std::io::stderr(), "Yu OS compositor control panicked");
            failure
        }
    }
}

unsafe fn with_authority<T>(
    handle: *mut YuOsCompositor,
    operation: impl FnOnce(&mut Authority) -> Result<T, Error>,
) -> Result<T, Error> {
    let handle = unsafe { handle.as_ref() }.ok_or(Error::Identity)?;
    if handle.owner != std::thread::current().id() {
        return Err(Error::Protocol(
            "compositor control used outside its owning event thread",
        ));
    }
    operation(unsafe { &mut *handle.authority.get() })
}

unsafe fn text<'a>(bytes: *const u8, length: usize, maximum: usize) -> Result<&'a str, Error> {
    if bytes.is_null() || length == 0 || length > maximum {
        return Err(Error::Protocol("native text argument exceeds its bound"));
    }
    std::str::from_utf8(unsafe { std::slice::from_raw_parts(bytes, length) })
        .map_err(|_| Error::Protocol("native text argument is not UTF-8"))
}

unsafe fn descriptor<'a>(fd: i32) -> Result<BorrowedFd<'a>, Error> {
    if fd < 0 {
        return Err(Error::Identity);
    }
    Ok(unsafe { BorrowedFd::borrow_raw(fd) })
}

#[no_mangle]
extern "C" fn yuos_compositor_open() -> *mut YuOsCompositor {
    boundary(ptr::null_mut(), || {
        let authority = Authority::open()?;
        Ok(Box::into_raw(Box::new(YuOsCompositor {
            owner: std::thread::current().id(),
            authority: UnsafeCell::new(authority),
        })))
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_close(handle: *mut YuOsCompositor) {
    boundary((), || {
        let borrowed = unsafe { handle.as_ref() }.ok_or(Error::Identity)?;
        if borrowed.owner != std::thread::current().id() {
            return Err(Error::Protocol(
                "compositor control closed outside its owning thread",
            ));
        }
        drop(unsafe { Box::from_raw(handle) });
        Ok(())
    });
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_ready(
    handle: *mut YuOsCompositor,
    display: *const u8,
    length: usize,
) -> bool {
    boundary(false, || unsafe {
        let display = text(display, length, 128)?.to_owned();
        with_authority(handle, |authority| authority.ready(display))?;
        Ok(true)
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_desktop_changed(handle: *mut YuOsCompositor) -> bool {
    boundary(false, || unsafe {
        with_authority(handle, |authority| authority.desktop_changed())?;
        Ok(true)
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_next(
    handle: *mut YuOsCompositor,
    command: *mut YuOsCommand,
) -> i32 {
    boundary(-1, || unsafe {
        let command = command.as_mut().ok_or(Error::Identity)?;
        *command = YuOsCommand::default();
        with_authority(handle, |authority| match authority.next()? {
            Some(next) => {
                *command = YuOsCommand {
                    serial: next.serial,
                    token: next.token,
                    kind: next.kind as u32,
                };
                Ok(1)
            }
            None => Ok(0),
        })
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_acknowledge(
    handle: *mut YuOsCompositor,
    serial: u64,
    accepted: bool,
) -> bool {
    boundary(false, || unsafe {
        with_authority(handle, |authority| authority.acknowledge(serial, accepted))?;
        Ok(true)
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_take_descriptor(
    handle: *mut YuOsCompositor,
    serial: u64,
) -> i32 {
    boundary(-1, || unsafe {
        with_authority(handle, |authority| authority.take_descriptor(serial))
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_take_desktop(
    handle: *mut YuOsCompositor,
    serial: u64,
    request: *mut YuOsDesktopRequest,
) -> bool {
    boundary(false, || unsafe {
        let output = request.as_mut().ok_or(Error::Identity)?;
        *output = YuOsDesktopRequest::default();
        with_authority(handle, |authority| {
            let (command, expires_ms) = authority.take_desktop(serial)?;
            output.expires_ms = expires_ms;
            match command {
                DesktopCommand::List => output.kind = 1,
                DesktopCommand::Observe => output.kind = 10,
                DesktopCommand::Focus { identifier } => {
                    output.kind = 2;
                    output.identifier = identifier;
                }
                DesktopCommand::Close { identifier } => {
                    output.kind = 3;
                    output.identifier = identifier;
                }
                DesktopCommand::CloseApp { identifier, app_id } => {
                    output.kind = 4;
                    output.identifier = identifier;
                    output.app_id[..app_id.len()].copy_from_slice(app_id.as_bytes());
                }
                DesktopCommand::FocusWorkspace { workspace } => {
                    output.kind = 5;
                    output.workspace[..workspace.len()].copy_from_slice(workspace.as_bytes());
                }
                DesktopCommand::ToggleSpecial { workspace } => {
                    output.kind = 6;
                    output.workspace[..workspace.len()].copy_from_slice(workspace.as_bytes());
                }
                DesktopCommand::MoveWindow {
                    identifier,
                    workspace,
                } => {
                    output.kind = 7;
                    output.identifier = identifier;
                    output.workspace[..workspace.len()].copy_from_slice(workspace.as_bytes());
                }
                DesktopCommand::ToggleFloating { identifier } => {
                    output.kind = 8;
                    output.identifier = identifier;
                }
                DesktopCommand::TogglePin { identifier } => {
                    output.kind = 9;
                    output.identifier = identifier;
                }
                DesktopCommand::VisualCapture { identifier, output: name, observation, region } => {
                    output.kind = 11;
                    output.identifier = identifier;
                    output.workspace[..name.len()].copy_from_slice(name.as_bytes());
                    output.observation[..32].copy_from_slice(observation.as_bytes());
                    if let Some(region) = region {
                        output.place(region);
                    }
                }
                DesktopCommand::VisualMouse { identifier, step, act } => {
                    output.kind = 12;
                    output.identifier = identifier;
                    output.observation[..32].copy_from_slice(step.as_bytes());
                    match act {
                        MouseAct::Click { button, count } => {
                            output.x = 1;
                            // BTN_LEFT, BTN_RIGHT and BTN_MIDDLE
                            output.button = match button {
                                MouseButton::Left => 0x110,
                                MouseButton::Right => 0x111,
                                MouseButton::Middle => 0x112,
                            };
                            output.count = count;
                        }
                        MouseAct::Drag { x, y } => {
                            output.x = 2;
                            (output.to_x, output.to_y) = (x, y);
                        }
                        MouseAct::Scroll { x, y } => {
                            output.x = 3;
                            (output.scroll_x, output.scroll_y) = (x, y);
                        }
                    }
                }
                DesktopCommand::VisualKey { identifier, keys } => {
                    output.kind = 13;
                    output.identifier = identifier;
                    output.keys[..keys.len()].copy_from_slice(keys.as_bytes());
                }
                DesktopCommand::VisualMark { identifier, output: name, place } => {
                    output.kind = 15;
                    output.identifier = identifier;
                    output.workspace[..name.len()].copy_from_slice(name.as_bytes());
                    match place {
                        MarkPlace::Output => {}
                        MarkPlace::Picture { observation, area } => {
                            output.observation[..32].copy_from_slice(observation.as_bytes());
                            output.place(area);
                        }
                        MarkPlace::Window(area) => {
                            output.count = 1;
                            output.place(area);
                        }
                    }
                }
                DesktopCommand::VisualPoint { identifier, step, target } => {
                    output.kind = 14;
                    output.identifier = identifier;
                    output.observation[..32].copy_from_slice(step.as_bytes());
                    match target {
                        PointerTarget::Caret => output.x = 1,
                        PointerTarget::Title => output.x = 2,
                        PointerTarget::Close => output.x = 3,
                        PointerTarget::Pixel { x, y } => {
                            output.x = 4;
                            (output.to_x, output.to_y) = (x, y);
                        }
                        PointerTarget::Box { area, point } => {
                            output.place(area);
                            if let Some(point) = point {
                                output.count = 1;
                                (output.to_x, output.to_y) = point;
                            }
                        }
                    }
                }
            }
            Ok(())
        })?;
        Ok(true)
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_desktop_response(
    handle: *mut YuOsCompositor,
    serial: u64,
    bytes: *const u8,
    length: usize,
) -> bool {
    boundary(false, || unsafe {
        let value = text(bytes, length, desktop::MAX_RESPONSE_BYTES)?;
        with_authority(handle, |authority| {
            authority.desktop_response(serial, value.as_bytes())
        })?;
        Ok(true)
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_rights(
    handle: *mut YuOsCompositor,
    origin: u32,
    token: u64,
) -> u32 {
    boundary(0, || unsafe {
        let origin = Origin::from_native(origin, token)?;
        with_authority(handle, |authority| authority.rights(origin))
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_accepts_login(handle: *mut YuOsCompositor, fd: i32) -> bool {
    boundary(false, || unsafe {
        let fd = descriptor(fd)?;
        with_authority(handle, |authority| authority.accepts_login(fd))
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_started_by_desktop(
    handle: *mut YuOsCompositor,
    fd: i32,
) -> bool {
    boundary(false, || unsafe {
        let fd = descriptor(fd)?;
        with_authority(handle, |authority| authority.started_by_desktop(fd))
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_started_by_agent(handle: *mut YuOsCompositor, fd: i32) -> bool {
    boundary(false, || unsafe {
        let fd = descriptor(fd)?;
        with_authority(handle, |authority| authority.started_by_agent(fd))
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_client_added(
    handle: *mut YuOsCompositor,
    origin: u32,
    token: u64,
    fd: i32,
) -> bool {
    boundary(false, || unsafe {
        let origin = Origin::from_native(origin, token)?;
        let fd = descriptor(fd)?;
        with_authority(handle, |authority| authority.client_added(origin, fd))?;
        Ok(true)
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_client_removed(
    handle: *mut YuOsCompositor,
    origin: u32,
    token: u64,
) -> bool {
    boundary(false, || unsafe {
        let origin = Origin::from_native(origin, token)?;
        with_authority(handle, |authority| authority.client_removed(origin))?;
        Ok(true)
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_context_created(
    handle: *mut YuOsCompositor,
    origin: u32,
    token: u64,
) -> bool {
    boundary(false, || unsafe {
        let origin = Origin::from_native(origin, token)?;
        with_authority(handle, |authority| authority.context_created(origin))?;
        Ok(true)
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_listener_added(
    handle: *mut YuOsCompositor,
    token: u64,
) -> bool {
    boundary(false, || unsafe {
        with_authority(handle, |authority| authority.listener_added(token))?;
        Ok(true)
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_listener_removed(
    handle: *mut YuOsCompositor,
    token: u64,
) -> bool {
    boundary(false, || unsafe {
        with_authority(handle, |authority| authority.listener_removed(token))?;
        Ok(true)
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_accepts_context(
    handle: *mut YuOsCompositor,
    token: u64,
    fd: i32,
) -> bool {
    boundary(false, || unsafe {
        let fd = descriptor(fd)?;
        with_authority(handle, |authority| authority.accepts_context(token, fd))
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_compositor_take_selection(
    handle: *mut YuOsCompositor,
    serial: u64,
) -> *mut YuOsSelection {
    boundary(ptr::null_mut(), || unsafe {
        let payload = with_authority(handle, |authority| authority.take_selection(serial))?;
        let mimes = payload
            .entries
            .iter()
            .map(|entry| {
                CString::new(entry.mime.as_bytes())
                    .map_err(|_| Error::Protocol("selection MIME contains a NUL"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Box::into_raw(Box::new(YuOsSelection { payload, mimes })))
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_selection_count(selection: *const YuOsSelection) -> usize {
    boundary(0, || {
        Ok(unsafe { selection.as_ref() }
            .ok_or(Error::Identity)?
            .mimes
            .len())
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_selection_mime(
    selection: *const YuOsSelection,
    index: usize,
) -> *const libc::c_char {
    boundary(ptr::null(), || {
        Ok(unsafe { selection.as_ref() }
            .ok_or(Error::Identity)?
            .mimes
            .get(index)
            .ok_or(Error::Protocol("selection MIME index is out of bounds"))?
            .as_ptr())
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_selection_send(
    selection: *const YuOsSelection,
    mime: *const u8,
    length: usize,
    fd: i32,
) -> bool {
    boundary(false, || unsafe {
        let selection = selection.as_ref().ok_or(Error::Identity)?;
        let mime = text(mime, length, 256)?;
        if !selection
            .payload
            .entries
            .iter()
            .any(|entry| entry.mime == mime)
        {
            return Err(Error::Protocol("selection MIME is unavailable"));
        }
        let output = descriptor(fd)?.try_clone_to_owned()?;
        selection.payload.send(mime, output);
        Ok(true)
    })
}

#[no_mangle]
unsafe extern "C" fn yuos_selection_close(selection: *mut YuOsSelection) {
    boundary((), || {
        if selection.is_null() {
            return Err(Error::Identity);
        }
        drop(unsafe { Box::from_raw(selection) });
        Ok(())
    });
}
