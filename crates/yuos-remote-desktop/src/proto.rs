//! Messages between the Root daemon and the in-session bridge over a private
//! `SOCK_SEQPACKET` socketpair. Frames travel through one shared memfd; a
//! message carries the descriptor only when the bridge (re)allocates it.

use std::io;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};

pub const MAX_MESSAGE: usize = 80 * 1024;
pub const MAX_DAMAGE: usize = 64;
pub const MAX_CURSOR: u32 = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug)]
pub enum ToBridge {
    /// Start capturing at this output size.
    /// `scale` is the client's desktop scale factor in percent.
    Attach { width: u32, height: u32, scale: u32 },
    /// Stop capturing; no RDP client is connected.
    Detach,
    /// The daemon copied this frame buffer; the bridge may capture into it again.
    Ack { buffer: u8 },
    /// Send the whole output on the next frame.
    Refresh,
    /// Linux evdev key code.
    Key { code: u32, pressed: bool },
    /// Absolute pointer position in output pixels.
    Motion { x: u32, y: u32 },
    /// Linux evdev button code.
    Button { code: u32, pressed: bool },
    /// Wheel rotation in 1/120 notches; positive scrolls down or right.
    Axis { horizontal: bool, value120: i32 },
}

pub enum ToDaemon {
    Frame(Frame),
    Cursor(Cursor),
}

#[derive(Debug)]
pub struct Frame {
    /// Which of the bridge's two frame buffers holds the image.
    pub buffer: u8,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub y_invert: bool,
    /// Every pixel changed (first frame, refresh or resize).
    pub full: bool,
    pub damage: Vec<Rect>,
}

/// Pointer image, B,G,R,A bytes top-down, drawn by the RDP client locally.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    pub width: u32,
    pub height: u32,
    pub hot_x: u32,
    pub hot_y: u32,
    pub pixels: Vec<u8>,
}

impl ToBridge {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(16);
        match *self {
            Self::Attach { width, height, scale } => {
                out.push(1);
                put(&mut out, width);
                put(&mut out, height);
                put(&mut out, scale);
            }
            Self::Detach => out.push(2),
            Self::Ack { buffer } => {
                out.push(3);
                out.push(buffer);
            }
            Self::Refresh => out.push(4),
            Self::Key { code, pressed } => {
                out.push(5);
                put(&mut out, code);
                out.push(pressed as u8);
            }
            Self::Motion { x, y } => {
                out.push(6);
                put(&mut out, x);
                put(&mut out, y);
            }
            Self::Button { code, pressed } => {
                out.push(7);
                put(&mut out, code);
                out.push(pressed as u8);
            }
            Self::Axis { horizontal, value120 } => {
                out.push(8);
                out.push(horizontal as u8);
                put(&mut out, value120 as u32);
            }
        }
        out
    }

    pub fn decode(data: &[u8]) -> io::Result<Self> {
        let mut r = Reader(data);
        let message = match r.u8()? {
            1 => Self::Attach { width: r.u32()?, height: r.u32()?, scale: r.u32()? },
            2 => Self::Detach,
            3 => Self::Ack { buffer: r.u8()? },
            4 => Self::Refresh,
            5 => Self::Key { code: r.u32()?, pressed: r.u8()? != 0 },
            6 => Self::Motion { x: r.u32()?, y: r.u32()? },
            7 => Self::Button { code: r.u32()?, pressed: r.u8()? != 0 },
            8 => Self::Axis { horizontal: r.u8()? != 0, value120: r.u32()? as i32 },
            _ => return Err(invalid()),
        };
        r.end()?;
        Ok(message)
    }
}

impl ToDaemon {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::Frame(frame) => frame.encode(),
            Self::Cursor(cursor) => {
                let mut out = Vec::with_capacity(17 + cursor.pixels.len());
                out.push(2);
                for value in [cursor.width, cursor.height, cursor.hot_x, cursor.hot_y] {
                    put(&mut out, value);
                }
                out.extend_from_slice(&cursor.pixels);
                out
            }
        }
    }

    pub fn decode(data: &[u8]) -> io::Result<Self> {
        match data.first() {
            Some(1) => Frame::decode(&data[1..]).map(Self::Frame),
            Some(2) => {
                let mut r = Reader(&data[1..]);
                let (width, height, hot_x, hot_y) = (r.u32()?, r.u32()?, r.u32()?, r.u32()?);
                if width == 0 || height == 0 || width > MAX_CURSOR || height > MAX_CURSOR || hot_x >= width || hot_y >= height
                    || r.0.len() != (width * height * 4) as usize
                {
                    return Err(invalid());
                }
                Ok(Self::Cursor(Cursor { width, height, hot_x, hot_y, pixels: r.0.to_vec() }))
            }
            _ => Err(invalid()),
        }
    }
}

impl Frame {
    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(26 + self.damage.len() * 16);
        out.push(1);
        out.push(self.buffer);
        for value in [self.width, self.height, self.stride] {
            put(&mut out, value);
        }
        out.push(self.y_invert as u8);
        out.push(self.full as u8);
        put(&mut out, self.damage.len() as u32);
        for rect in &self.damage {
            for value in [rect.x, rect.y, rect.width, rect.height] {
                put(&mut out, value);
            }
        }
        out
    }

    fn decode(data: &[u8]) -> io::Result<Self> {
        let mut r = Reader(data);
        let buffer = r.u8()?;
        let (width, height, stride) = (r.u32()?, r.u32()?, r.u32()?);
        let (y_invert, full) = (r.u8()? != 0, r.u8()? != 0);
        let count = r.u32()? as usize;
        if count > MAX_DAMAGE {
            return Err(invalid());
        }
        let mut damage = Vec::with_capacity(count);
        for _ in 0..count {
            damage.push(Rect { x: r.u32()?, y: r.u32()?, width: r.u32()?, height: r.u32()? });
        }
        r.end()?;
        let frame = Self { buffer, width, height, stride, y_invert, full, damage };
        if buffer > 1
            || width == 0
            || height == 0
            || width > 8192
            || height > 8192
            || (stride as u64) < width as u64 * 4
            || frame.damage.iter().any(|d| {
                d.width == 0 || d.height == 0 || d.x + d.width > width || d.y + d.height > height
            })
        {
            return Err(invalid());
        }
        Ok(frame)
    }
}

fn put(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn u8(&mut self) -> io::Result<u8> {
        let (&first, rest) = self.0.split_first().ok_or_else(invalid)?;
        self.0 = rest;
        Ok(first)
    }

    fn u32(&mut self) -> io::Result<u32> {
        if self.0.len() < 4 {
            return Err(invalid());
        }
        let (head, rest) = self.0.split_at(4);
        self.0 = rest;
        Ok(u32::from_le_bytes(head.try_into().unwrap()))
    }

    fn end(&self) -> io::Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(invalid())
        }
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "malformed remote desktop message")
}

pub fn seqpacket_pair() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    if unsafe {
        libc::socketpair(
            libc::AF_UNIX,
            libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC,
            0,
            fds.as_mut_ptr(),
        )
    } != 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

/// Send one message, optionally with one descriptor.
pub fn send(socket: RawFd, data: &[u8], fd: Option<RawFd>) -> io::Result<()> {
    let mut iov = libc::iovec { iov_base: data.as_ptr() as *mut _, iov_len: data.len() };
    let mut control = [0u8; 64];
    let mut header: libc::msghdr = unsafe { std::mem::zeroed() };
    header.msg_iov = &mut iov;
    header.msg_iovlen = 1;
    if let Some(fd) = fd {
        let space = unsafe { libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as u32) } as usize;
        header.msg_control = control.as_mut_ptr().cast();
        header.msg_controllen = space;
        unsafe {
            let cmsg = libc::CMSG_FIRSTHDR(&header);
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<RawFd>() as u32) as usize;
            std::ptr::write_unaligned(libc::CMSG_DATA(cmsg).cast::<RawFd>(), fd);
        }
    }
    loop {
        let sent = unsafe { libc::sendmsg(socket, &header, libc::MSG_NOSIGNAL) };
        if sent >= 0 {
            return Ok(());
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
}

/// Receive one message and at most one descriptor. `Ok(None)` means the peer
/// closed the socket.
pub fn recv(socket: RawFd, flags: i32) -> io::Result<Option<(Vec<u8>, Option<OwnedFd>)>> {
    let mut data = vec![0u8; MAX_MESSAGE];
    let mut iov = libc::iovec { iov_base: data.as_mut_ptr().cast(), iov_len: data.len() };
    let mut control = [0u8; 64];
    let mut header: libc::msghdr = unsafe { std::mem::zeroed() };
    header.msg_iov = &mut iov;
    header.msg_iovlen = 1;
    header.msg_control = control.as_mut_ptr().cast();
    header.msg_controllen = control.len();
    let received = loop {
        let received = unsafe { libc::recvmsg(socket, &mut header, libc::MSG_CMSG_CLOEXEC | flags) };
        if received >= 0 {
            break received as usize;
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            return Err(error);
        }
    };
    let mut fd = None;
    unsafe {
        let mut cmsg = libc::CMSG_FIRSTHDR(&header);
        while !cmsg.is_null() {
            if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                let count = ((*cmsg).cmsg_len - libc::CMSG_LEN(0) as usize) / std::mem::size_of::<RawFd>();
                for index in 0..count {
                    let raw = std::ptr::read_unaligned(libc::CMSG_DATA(cmsg).cast::<RawFd>().add(index));
                    let owned = OwnedFd::from_raw_fd(raw);
                    if fd.is_none() {
                        fd = Some(owned);
                    }
                }
            }
            cmsg = libc::CMSG_NXTHDR(&header, cmsg);
        }
    }
    if header.msg_flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) != 0 {
        return Err(invalid());
    }
    if received == 0 && fd.is_none() {
        return Ok(None);
    }
    data.truncate(received);
    Ok(Some((data, fd)))
}
