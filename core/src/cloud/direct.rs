//! `yu cloud pair --lan`: authorizes a phone that connects directly, without a
//! cloud server or account.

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
        match progress {
            DirectProgress::Waiting => {}
            DirectProgress::Authorized => {
                return Ok(json!({ "status": "authorized", "name": identity.name }));
            }
            DirectProgress::Ended(Ended::Expired) => {
                return ended("expired", "The QR code expired; run the command again.", json_events);
            }
            DirectProgress::Ended(Ended::Cancelled) => {
                return ended("cancelled", "Cancelled; the QR code no longer works.", json_events);
            }
            DirectProgress::Ended(Ended::Replaced) => {
                return ended("replaced", "A newer QR code replaced this one.", json_events);
            }
        }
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
