//! Yu Agent authentication that lasts for one desktop login.
//!
//! The owner authenticates once through the approval helper; further Yu Agent
//! permission decisions from the same kernel login session need no password.
//! The login is the kernel audit identity (`loginuid`/`sessionid`), never
//! request data, and the record ends with the authenticated display epoch
//! (sign-out) or a `yuosd` restart.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use yuos_display_control::Epoch;

use super::client_identity::ClientIdentity;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Login {
    owner: u32,
    session: u32,
}

struct Entry {
    epoch: Epoch,
    authenticated: bool,
}

static LOGINS: Mutex<BTreeMap<Login, Entry>> = Mutex::new(BTreeMap::new());

/// The owner authenticated through the root approval helper `client`.
pub(super) fn authenticate(owner: u32, client: &ClientIdentity) {
    update(owner, client, |entry| entry.authenticated = true);
}

/// The owner peer `client` belongs to a login that already authenticated.
pub(super) fn authenticated(client: &ClientIdentity) -> bool {
    let Some(login) = login(client) else {
        return false;
    };
    client.uid == Some(login.owner)
        && current(login).is_some_and(|epoch| {
            entries()
                .get(&login)
                .is_some_and(|entry| entry.epoch == epoch && entry.authenticated)
        })
}

/// Is `owner` signed in to the desktop?
pub(super) fn signed_in(owner: u32) -> bool {
    !desktop_logins(owner).is_empty()
}

fn desktop_logins(owner: u32) -> Vec<(Login, Epoch)> {
    let Ok(registry) = yuos_display_registry::Registry::get() else {
        return Vec::new();
    };
    registry
        .owner_sessions(owner)
        .into_iter()
        .filter_map(|session| {
            let login = Login { owner, session };
            current(login).map(|epoch| (login, epoch))
        })
        .collect()
}

fn update(owner: u32, client: &ClientIdentity, apply: impl FnOnce(&mut Entry)) {
    if let Some(login) = login(client).filter(|login| login.owner == owner) {
        update_login(login, apply);
    }
}

fn update_login(login: Login, apply: impl FnOnce(&mut Entry)) {
    let Some(epoch) = current(login) else {
        return;
    };
    let mut entries = entries();
    let entry = entries.entry(login).or_insert_with(|| Entry {
        epoch,
        authenticated: false,
    });
    if entry.epoch != epoch {
        *entry = Entry {
            epoch,
            authenticated: false,
        };
    }
    apply(entry);
}

fn entries() -> std::sync::MutexGuard<'static, BTreeMap<Login, Entry>> {
    LOGINS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn current(login: Login) -> Option<Epoch> {
    yuos_display_registry::Registry::get()
        .ok()?
        .login_epoch(login.owner, login.session)
}

/// Kernel audit login of the verified peer process.
fn login(client: &ClientIdentity) -> Option<Login> {
    let pid = client.pid?;
    let start = client.start_time_ticks?;
    let read = |name: &str| -> Option<u32> {
        std::fs::read_to_string(format!("/proc/{pid}/{name}"))
            .ok()?
            .trim()
            .parse()
            .ok()
            .filter(|value| *value != u32::MAX)
    };
    let login = Login {
        owner: read("loginuid")?,
        session: read("sessionid")?,
    };
    (login.owner != 0 && crate::proc::read_start_time_ticks_pub(pid) == Some(start))
        .then_some(login)
}
