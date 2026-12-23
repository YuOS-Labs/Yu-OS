//! Remote (RDP) sign-in to the protected Yu OS desktop.

mod bridge;
mod camera;
mod clipboard;
mod config;
mod gfx;
mod input;
mod location;
mod microphone;
mod pam;
mod proto;
mod seat;
mod server;
mod session;
mod sound;
mod tls;

/// Whether the session shows Simplified Chinese; `variable` reads its environment.
fn chinese(variable: impl Fn(&str) -> Option<String>) -> bool {
    ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(variable)
        .find(|value| !value.is_empty())
        .is_some_and(|value| value.starts_with("zh"))
}

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("YUOS_REMOTE_DESKTOP_LOG").unwrap_or_else(|_| "info".into()),
        )
        .with_writer(std::io::stderr)
        .without_time()
        .init();
    let mut args = std::env::args().skip(1);
    let result = match args.next().as_deref() {
        Some("serve") => server::run(),
        Some("session") => session::run(),
        Some("bridge") => bridge::run(),
        Some("status") => config::status(),
        Some("enable") => config::enable(args.next().as_deref() == Some("--public")),
        Some("disable") => config::disable(),
        _ => {
            eprintln!("usage: yuos-remote-desktop status | enable [--public] | disable");
            std::process::exit(2);
        }
    };
    if let Err(error) = result {
        eprintln!("yuos-remote-desktop: {error:#}");
        std::process::exit(1);
    }
}
