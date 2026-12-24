//! Root-owned display activation registry and GUI instance custody.

pub const SHELL_APP: &str = "desktop-shell";
pub const DESKTOP_NAMES: &str = "Hyprland:X-YuOS";
/// Electron uses the keyring only on desktops it knows, and matches "xfce"
/// anywhere in this name. Other known names make Chromium ignore `http_proxy`.
pub const DESKTOP_SESSION: &str = "yuos-xfce";
pub const OWNER_MENU_YU_ARG0: &str = "yu:owner-menu";
pub const LOCK_START_MS: u64 = 8000;

#[cfg(target_os = "linux")]
pub mod containment;
#[cfg(target_os = "linux")]
pub use containment::protected_executable;
#[cfg(target_os = "linux")]
pub mod creator;
#[cfg(target_os = "linux")]
pub mod registry;
#[cfg(target_os = "linux")]
pub use registry::{Hooks, Registry};
#[cfg(target_os = "linux")]
pub mod runtime;
