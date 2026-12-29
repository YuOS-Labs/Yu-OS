//! `yu cloud pair --lan` and `--code`: authorize a phone that connects directly,
//! without a cloud server or account.

use std::net::Ipv4Addr;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::signal::unix::{signal, Signal, SignalKind};

use super::relay::{lan_addresses, LAN_PORT};
use super::state::{self, DirectProgress, Ended};
use super::{b64, random_secret, show_qr, start_connector, SERVICE};

const POLL: Duration = Duration::from_secs(1);
const LISTENER_CHECK: Duration = Duration::from_millis(250);
/// The connector looks for a new identity every two seconds.
const LISTENER_CHECKS: u32 = 40;

/// Ctrl-C, a closed terminal and `kill`, any of which cancels a pairing.
struct Interrupt {
    signals: [Signal; 3],
}

impl Interrupt {
    fn new() -> Result<Self, String> {
        let listen = |kind| signal(kind).map_err(|error| format!("listen for signals: {error}"));
        Ok(Self {
            signals: [
                listen(SignalKind::interrupt())?,
                listen(SignalKind::terminate())?,
                listen(SignalKind::hangup())?,
            ],
        })
    }

    async fn received(&mut self) {
        let [interrupt, terminate, hangup] = &mut self.signals;
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = terminate.recv() => {}
            _ = hangup.recv() => {}
        }
    }

    /// Whether a signal came within `time`.
    async fn within(&mut self, time: Duration) -> bool {
        tokio::time::timeout(time, self.received()).await.is_ok()
    }
}

pub(super) async fn pair_lan(name: Option<&str>, json_events: bool) -> Result<Value, String> {
    let mut interrupt = Interrupt::new()?;
    if !state::lan_is_announced()? {
        check_port()?;
    }
    let identity = state::ensure_identity(name)?;
    start_connector();
    let mut checks = 0;
    while !state::lan_is_announced()? {
        if checks == LISTENER_CHECKS {
            check_port()?;
            return Err(format!(
                "the phone connector is not running; start {SERVICE} or run `yu cloud run`, then try again"
            ));
        }
        checks += 1;
        if interrupt.within(LISTENER_CHECK).await {
            return ended("cancelled", "Cancelled.", json_events);
        }
    }
    let addresses = lan_addresses(LAN_PORT);
    if addresses.is_empty() {
        return Err("this computer has no private IPv4 address; connect it to the phone's network first".into());
    }

    let secret = random_secret()?;
    let expires_at = state::issue_direct_secret(&secret)?;
    let uri = format!(
        "yuos://lan?v=1&k={}&t={}&a={}",
        identity.public_key,
        b64(&secret),
        addresses.join(",")
    );
    if json_events {
        println!("{}", json!({ "event": "pairing_qr", "uri": uri, "expires_at": expires_at }));
    } else {
        show_qr("Scan with the Yu app on the same network, within 5 minutes:", &uri)?;
    }
    loop {
        let progress = if interrupt.within(POLL).await {
            state::cancel_direct_secret(&secret, expires_at)?
        } else {
            state::direct_progress(&secret, expires_at)?
        };
        let message = match progress {
            DirectProgress::Waiting | DirectProgress::Redeemed => continue,
            DirectProgress::Authorized => {
                return Ok(json!({ "status": "authorized", "name": identity.name }));
            }
            DirectProgress::Ended(Ended::Cancelled) => "Cancelled; the QR code no longer works.",
            DirectProgress::Ended(Ended::Replaced) => "A newer QR code replaced this one.",
            DirectProgress::Ended(Ended::Expired | Ended::HandshakeExpired) => {
                "The QR code expired; run the command again."
            }
        };
        return ended(reason(&progress), message, json_events);
    }
}

/// `yu cloud pair --code`: pairs through `yu agent serve`, which may run behind
/// a reverse proxy, with a code the owner types on the phone.
pub(super) async fn pair_code(
    name: Option<&str>,
    url: Option<&str>,
    json_events: bool,
) -> Result<Value, String> {
    let url = url.map(server_url).transpose()?;
    let mut interrupt = Interrupt::new()?;
    let identity = state::ensure_identity(name)?;
    let issued = state::issue_manual_code()?;
    let code = &issued.code;
    if json_events {
        println!(
            "{}",
            json!({ "event": "pairing_code", "code": code, "expires_at": issued.expires_at })
        );
    } else {
        eprintln!(
            "\nPairing code: {}-{}-{}   valid for 5 minutes, works once\n\
             In the Yu app choose \"Connect manually\", then enter the server address and this code.",
            &code[..4],
            &code[4..8],
            &code[8..]
        );
        if let Some(url) = &url {
            let uri = reqwest::Url::parse_with_params("yuos://pair", [("url", url), ("code", code)])
                .map_err(|error| format!("pairing link: {error}"))?;
            show_qr("Or scan with the Yu app:", uri.as_str())?;
        }
    }
    if !state::serve_is_announced()? {
        eprintln!(
            "\nNo running `yu agent serve` was found in {}.\n\
             If it is running, check that both use the same system user and the same YUOS_USER_DATA_DIR.",
            crate::paths::user_data_dir().display()
        );
    }

    let mut claimed = false;
    loop {
        let progress = if interrupt.within(POLL).await {
            state::cancel_manual_code(&issued)?
        } else {
            state::manual_progress(&issued)?
        };
        if !claimed && matches!(progress, DirectProgress::Redeemed | DirectProgress::Authorized) {
            claimed = true;
            if json_events {
                println!("{}", json!({ "event": "pairing_claimed" }));
            } else {
                eprintln!("Code accepted. Waiting for the phone to connect…");
            }
        }
        let message = match progress {
            DirectProgress::Waiting | DirectProgress::Redeemed => continue,
            DirectProgress::Authorized => {
                eprintln!("The phone is connected.");
                return Ok(json!({ "status": "authorized", "name": identity.name }));
            }
            DirectProgress::Ended(Ended::Expired) => "The pairing code expired; run the command again.",
            DirectProgress::Ended(Ended::HandshakeExpired) => {
                "A phone submitted the pairing code but did not connect; run the command again."
            }
            DirectProgress::Ended(Ended::Cancelled) => "Cancelled; the pairing code no longer works.",
            DirectProgress::Ended(Ended::Replaced) => "A newer pairing code replaced this one.",
        };
        return ended(reason(&progress), message, json_events);
    }
}

/// The address as phones save it: `https`, without a trailing slash.
fn server_url(text: &str) -> Result<String, String> {
    const MAX_URL: usize = 2048;
    let text = text.trim();
    let text = if text.contains("://") { text.to_string() } else { format!("https://{text}") };
    let url = reqwest::Url::parse(&text).map_err(|error| format!("--url: {error}"))?;
    if url.scheme() != "https" {
        return Err("--url must be an https:// address".into());
    }
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.port() == Some(0)
    {
        return Err("--url may only contain a host, a port and a path".into());
    }
    let url = url.as_str().trim_end_matches('/');
    if url.len() > MAX_URL {
        return Err(format!("--url is longer than {MAX_URL} bytes"));
    }
    Ok(url.to_string())
}

fn reason(progress: &DirectProgress) -> &'static str {
    match progress {
        DirectProgress::Ended(Ended::Expired) => "expired",
        DirectProgress::Ended(Ended::HandshakeExpired) => "handshake_expired",
        DirectProgress::Ended(Ended::Replaced) => "replaced",
        _ => "cancelled",
    }
}

/// The failure of a pairing that ended without a phone. With JSON events the
/// last line of the output is the event itself.
fn ended(reason: &str, message: &str, json_events: bool) -> Result<Value, String> {
    if json_events {
        eprintln!("{message}");
        Err(json!({ "event": "pairing_ended", "reason": reason }).to_string())
    } else {
        Err(message.into())
    }
}

/// Fails if another program holds the port phones connect to.
fn check_port() -> Result<(), String> {
    std::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, LAN_PORT))
        .map(drop)
        .map_err(|error| format!("TCP port {LAN_PORT} is not available for phones: {error}"))
}
