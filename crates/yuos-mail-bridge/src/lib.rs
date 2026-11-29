//! Private Mail protocol validation, Thunderbird socket exchange, and Native Messaging bridge.

pub const MAIL_APP: &str = "email";
pub const MAIL_ROOT: &str = "/usr/lib/yuos/apps/email";
/// Canonical provenance key ID of the official App signing key.
pub const MAIL_PUBLISHER: &str =
    "sha256:446530c9189e8aff4a5db3871f3ac8ed82b2f06e1c0423c4bfb28babd81f5ed1";
pub const PROTOCOL_MARKER: &str = "mail-private-protocol.json";
pub const SOCKET_NAME: &str = "yuos-thunderbird.sock";
pub const MAIL_PROTOCOL_VERSION: u32 = 2;
pub const MAX_MAIL_FRAME: usize = 32 * 1024 * 1024;
pub const NATIVE_HOST_EXECUTABLE: &str = "/usr/lib/yuos/yuos-mail-ai-host";
pub const THUNDERBIRD_EXECUTABLE: &str = "/usr/bin/thunderbird";
pub const THUNDERBIRD_SERVICE: &str = "thunderbird";

pub mod exchange;
pub mod launcher;
pub use launcher::validate_native_mail_launcher;

#[cfg(target_os = "linux")]
pub mod native;
