//! Sudo-style reuse of a password in one terminal.
//!
//! After an administrator approves a third-party App's system permission or a
//! root command through the `auth_admin` helper, the same owner's further
//! approvals from the same terminal session need no password for five minutes,
//! like sudo's tty ticket. After the owner approves a Yu Agent request with
//! their own password, further Yu Agent requests need none there for as long,
//! or until they sign out when they are signed in to the desktop.
//!
//! The ticket is derived from the kernel-verified peer: owner uid,
//! controlling terminal, session id and the session leader's start time, so
//! another terminal, another owner or a reused pid never inherits it. A caller
//! without a controlling terminal has no ticket and is always asked. Tickets
//! live only in this process; a restart asks again.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::client_identity::ClientIdentity;

/// sudo's default `timestamp_timeout`.
const WINDOW: Duration = Duration::from_secs(5 * 60);

static TICKETS: Mutex<BTreeMap<(Ticket, Password), Instant>> = Mutex::new(BTreeMap::new());

/// Whose password a terminal accepted.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Password {
    Owner,
    Administrator,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Ticket {
    owner: u32,
    tty: u64,
    session: u32,
    leader_start: u64,
}

/// `password` just approved something for `owner` from `client`'s terminal.
pub(super) fn record(owner: u32, client: &ClientIdentity, password: Password) {
    if let Some(ticket) = ticket(owner, client) {
        let mut tickets = TICKETS.lock().unwrap_or_else(PoisonError::into_inner);
        // Forget the terminals that have closed.
        tickets.retain(|(ticket, _), _| {
            stat(ticket.session).is_some_and(|(_, _, start)| start == ticket.leader_start)
        });
        tickets.insert((ticket, password), Instant::now());
    }
}

/// Does `password`, entered earlier in `client`'s terminal session, still
/// approve for `owner`?
pub(super) fn reusable(owner: u32, client: &ClientIdentity, password: Password) -> bool {
    let issued = ticket(owner, client).and_then(|ticket| {
        TICKETS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(ticket, password))
            .copied()
    });
    issued.is_some_and(|issued| {
        valid(issued, Instant::now())
            || password == Password::Owner && super::login_session::signed_in(owner)
    })
}

/// A change that reaches everyone who uses this computer.
#[derive(Clone, Copy, Debug)]
pub(super) enum Change {
    Software,
    /// Another account's or a system process.
    Process,
    /// A system service.
    Service,
}

/// Lets `owner` make a change for everyone. A standard account needs an
/// administrator's password on its desktop. An administrator may already change
/// software and stop any process, but is asked before a service changes. A
/// headless install has no desktop to ask on; its socket group is the decision.
pub(super) async fn authorize(owner: u32, change: Change) -> Result<(), String> {
    use super::server::desktop_accounts::{enabled, restricted};
    if owner == 0
        || !enabled()
        || !matches!(change, Change::Service) && !restricted(owner)
    {
        return Ok(());
    }
    let action = match change {
        Change::Software => "authorize-software",
        Change::Process | Change::Service => "authorize-system",
    };
    let status = tokio::process::Command::new("/usr/libexec/yuos-system-settings")
        .args([action, &owner.to_string()])
        .env_clear()
        .env("LANG", "C.UTF-8")
        .env("PATH", "/usr/sbin:/usr/bin")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .status()
        .await;
    if status.is_ok_and(|status| status.success()) {
        Ok(())
    } else {
        Err("This change needs an administrator's password".into())
    }
}

fn valid(issued: Instant, now: Instant) -> bool {
    now.duration_since(issued) < WINDOW
}

fn ticket(owner: u32, client: &ClientIdentity) -> Option<Ticket> {
    let (session, tty, start) = stat(client.pid?)?;
    if Some(start) != client.start_time_ticks || tty == 0 {
        return None;
    }
    let (_, _, leader_start) = stat(session)?;
    Some(Ticket {
        owner,
        tty,
        session,
        leader_start,
    })
}

fn stat(pid: u32) -> Option<(u32, u64, u64)> {
    parse_stat(&std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// Session id, controlling terminal and start time: fields 6, 7 and 22.
/// The command name may contain spaces and parentheses, so fields are
/// counted after its closing parenthesis.
fn parse_stat(stat: &str) -> Option<(u32, u64, u64)> {
    let fields: Vec<&str> = stat.get(stat.rfind(')')? + 1..)?.split_whitespace().collect();
    Some((
        fields.get(3)?.parse().ok()?,
        fields.get(4)?.parse().ok()?,
        fields.get(19)?.parse().ok()?,
    ))
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/administrator.rs"
    ));
}
