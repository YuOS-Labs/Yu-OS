//! Desktop-only display supervisor and session subscriber implementations.

#[cfg(target_os = "linux")]
pub mod client;
#[cfg(target_os = "linux")]
pub mod host;
#[cfg(target_os = "linux")]
mod locker;
#[cfg(target_os = "linux")]
mod session;
#[cfg(target_os = "linux")]
mod sleep;
