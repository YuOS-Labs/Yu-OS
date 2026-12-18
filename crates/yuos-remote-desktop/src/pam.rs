//! Minimal Linux-PAM application binding: one handle drives authentication,
//! account checks, credentials and the login session, like greetd.

use std::ffi::{c_char, c_int, c_void, CStr, CString};

use anyhow::{anyhow, Result};

const PAM_SUCCESS: c_int = 0;
const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_PROMPT_ECHO_ON: c_int = 2;
const PAM_BUF_ERR: c_int = 5;
const PAM_CONV_ERR: c_int = 19;
const PAM_USER: c_int = 2;
pub const PAM_RHOST: c_int = 4;
pub const PAM_ESTABLISH_CRED: c_int = 0x2;
pub const PAM_DELETE_CRED: c_int = 0x4;
const PAM_DISALLOW_NULL_AUTHTOK: c_int = 0x1;
const PAM_SILENT: c_int = 0x8000;

#[repr(C)]
struct Message {
    style: c_int,
    text: *const c_char,
}

#[repr(C)]
struct Response {
    text: *mut c_char,
    code: c_int,
}

#[repr(C)]
struct Conversation {
    callback: extern "C" fn(c_int, *mut *const Message, *mut *mut Response, *mut c_void) -> c_int,
    data: *mut c_void,
}

#[link(name = "pam")]
extern "C" {
    fn pam_start(service: *const c_char, user: *const c_char, conv: *const Conversation, handle: *mut *mut c_void) -> c_int;
    fn pam_end(handle: *mut c_void, status: c_int) -> c_int;
    fn pam_authenticate(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_acct_mgmt(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_setcred(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_open_session(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_close_session(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_putenv(handle: *mut c_void, name_value: *const c_char) -> c_int;
    fn pam_getenvlist(handle: *mut c_void) -> *mut *mut c_char;
    fn pam_set_item(handle: *mut c_void, item: c_int, value: *const c_void) -> c_int;
    fn pam_get_item(handle: *mut c_void, item: c_int, value: *mut *const c_void) -> c_int;
    fn pam_strerror(handle: *mut c_void, code: c_int) -> *const c_char;
}

struct Secrets {
    user: CString,
    password: Vec<u8>,
}

impl Drop for Secrets {
    fn drop(&mut self) {
        for byte in self.password.iter_mut() {
            unsafe { std::ptr::write_volatile(byte, 0) };
        }
    }
}

extern "C" fn converse(
    count: c_int,
    messages: *mut *const Message,
    responses: *mut *mut Response,
    data: *mut c_void,
) -> c_int {
    if count <= 0 || count > 32 || messages.is_null() || responses.is_null() || data.is_null() {
        return PAM_CONV_ERR;
    }
    let secrets = unsafe { &*(data as *const Secrets) };
    let replies = unsafe { libc::calloc(count as usize, std::mem::size_of::<Response>()) } as *mut Response;
    if replies.is_null() {
        return PAM_BUF_ERR;
    }
    for index in 0..count as usize {
        let message = unsafe { &**messages.add(index) };
        let answer = match message.style {
            PAM_PROMPT_ECHO_ON => secrets.user.as_ptr(),
            PAM_PROMPT_ECHO_OFF => secrets.password.as_ptr().cast(),
            _ => continue,
        };
        let copy = unsafe { libc::strdup(answer) };
        if copy.is_null() {
            for done in 0..index {
                unsafe { libc::free((*replies.add(done)).text.cast()) };
            }
            unsafe { libc::free(replies.cast()) };
            return PAM_BUF_ERR;
        }
        unsafe { (*replies.add(index)).text = copy };
    }
    unsafe { *responses = replies };
    PAM_SUCCESS
}

pub struct Pam {
    handle: *mut c_void,
    status: c_int,
    _conversation: Box<Conversation>,
    _secrets: Box<Secrets>,
}

impl Pam {
    pub fn start(service: &str, user: &str, password: &str) -> Result<Self> {
        let mut password = password.as_bytes().to_vec();
        if password.contains(&0) {
            return Err(anyhow!("password contains NUL"));
        }
        password.push(0);
        let secrets = Box::new(Secrets { user: CString::new(user)?, password });
        let conversation = Box::new(Conversation {
            callback: converse,
            data: &*secrets as *const Secrets as *mut c_void,
        });
        let service = CString::new(service)?;
        let mut handle = std::ptr::null_mut();
        let status = unsafe { pam_start(service.as_ptr(), secrets.user.as_ptr(), &*conversation, &mut handle) };
        if status != PAM_SUCCESS || handle.is_null() {
            return Err(anyhow!("pam_start failed ({status})"));
        }
        Ok(Self { handle, status: PAM_SUCCESS, _conversation: conversation, _secrets: secrets })
    }

    fn check(&mut self, step: &str, status: c_int) -> Result<()> {
        self.status = status;
        if status == PAM_SUCCESS {
            return Ok(());
        }
        let text = unsafe { CStr::from_ptr(pam_strerror(self.handle, status)) }.to_string_lossy();
        Err(anyhow!("{step}: {text}"))
    }

    pub fn set_item(&mut self, item: c_int, value: &str) -> Result<()> {
        let value = CString::new(value)?;
        let status = unsafe { pam_set_item(self.handle, item, value.as_ptr().cast()) };
        self.check("pam_set_item", status)
    }

    pub fn authenticate(&mut self) -> Result<()> {
        let status = unsafe { pam_authenticate(self.handle, PAM_SILENT | PAM_DISALLOW_NULL_AUTHTOK) };
        self.check("authentication", status)
    }

    pub fn account(&mut self) -> Result<()> {
        let status = unsafe { pam_acct_mgmt(self.handle, PAM_SILENT | PAM_DISALLOW_NULL_AUTHTOK) };
        self.check("account", status)
    }

    pub fn setcred(&mut self, flag: c_int) -> Result<()> {
        let status = unsafe { pam_setcred(self.handle, PAM_SILENT | flag) };
        self.check("credentials", status)
    }

    pub fn putenv(&mut self, name_value: &str) -> Result<()> {
        let value = CString::new(name_value)?;
        let status = unsafe { pam_putenv(self.handle, value.as_ptr()) };
        self.check("pam_putenv", status)
    }

    pub fn open_session(&mut self) -> Result<()> {
        let status = unsafe { pam_open_session(self.handle, PAM_SILENT) };
        self.check("open session", status)
    }

    pub fn close_session(&mut self) -> Result<()> {
        let status = unsafe { pam_close_session(self.handle, PAM_SILENT) };
        self.check("close session", status)
    }

    /// The account name PAM settled on, which modules may canonicalize.
    pub fn user(&self) -> Result<String> {
        let mut value = std::ptr::null();
        if unsafe { pam_get_item(self.handle, PAM_USER, &mut value) } != PAM_SUCCESS || value.is_null() {
            return Err(anyhow!("PAM has no user"));
        }
        Ok(unsafe { CStr::from_ptr(value.cast()) }.to_str()?.to_owned())
    }

    pub fn environment(&self) -> Vec<(String, String)> {
        let list = unsafe { pam_getenvlist(self.handle) };
        let mut out = Vec::new();
        if list.is_null() {
            return out;
        }
        let mut index = 0;
        loop {
            let entry = unsafe { *list.add(index) };
            if entry.is_null() {
                break;
            }
            if let Some((name, value)) = unsafe { CStr::from_ptr(entry) }.to_string_lossy().split_once('=') {
                out.push((name.to_owned(), value.to_owned()));
            }
            unsafe { libc::free(entry.cast()) };
            index += 1;
        }
        unsafe { libc::free(list.cast()) };
        out
    }
}

impl Drop for Pam {
    fn drop(&mut self) {
        unsafe { pam_end(self.handle, self.status) };
    }
}

/// Authenticate and check the account without opening a session.
pub fn verify(service: &str, user: &str, password: &str) -> Result<String> {
    let mut pam = Pam::start(service, user, password)?;
    pam.authenticate()?;
    pam.account()?;
    pam.user()
}
