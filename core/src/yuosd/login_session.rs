//! Yu Agent authentication and permissions that last for one desktop login.
//!
//! The owner authenticates once through the approval helper; further Yu Agent
//! permission decisions from the same kernel login session need no password.
//! "Allow for Session" on a Yu Agent request covers the owner's Agent tasks
//! until that login ends. The login is the kernel audit identity
//! (`loginuid`/`sessionid`), never request data, and both records end with the
//! authenticated display epoch (sign-out) or a `yuosd` restart.
//!
//! A permission allowed for one conversation covers every target of that
//! permission in the conversation and its agents, whichever terminal approved
//! it. It ends when the desktop logins open at that moment have signed out;
//! without one (SSH, a text console) it lasts until `yuosd` restarts. Root
//! commands are allowed this way only after an administrator's password.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use yuos_display_control::Epoch;

use crate::caps::{Cap, CapSet, Scope, Verb};

use super::client_identity::ClientIdentity;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Login {
    owner: u32,
    session: u32,
}

struct Entry {
    epoch: Epoch,
    authenticated: bool,
    caps: CapSet,
}

static LOGINS: Mutex<BTreeMap<Login, Entry>> = Mutex::new(BTreeMap::new());

struct Conversation {
    logins: Vec<(Login, Epoch)>,
    caps: CapSet,
}

impl Conversation {
    fn live(&self, logins: &[(Login, Epoch)]) -> bool {
        self.logins.is_empty() || self.logins.iter().any(|login| logins.contains(login))
    }
}

/// Keyed by owner and root conversation id.
static CONVERSATIONS: Mutex<BTreeMap<(u32, String), Conversation>> = Mutex::new(BTreeMap::new());

/// Read-only system diagnostics approved as one group.
pub(crate) fn diagnostics() -> [Cap; 3] {
    [
        Cap::new(Verb::SYS_OBSERVE, Scope::name("services")),
        Cap::new(Verb::SYS_CRASH, Scope::name("system")),
        Cap::new(Verb::SYS_EVENTS, Scope::name("observe")),
    ]
}

pub(crate) fn is_diagnostic(cap: &Cap) -> bool {
    diagnostics().contains(cap)
}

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

/// Remember a Yu Agent "Allow for Session" choice made from `client`'s login.
pub(super) fn allow(owner: u32, client: &ClientIdentity, cap: &Cap) {
    update(owner, client, |entry| insert(entry, cap));
}

/// Remember an "Allow for Session" choice signed by the owner's phone. The
/// phone belongs to no login, so it covers every login the owner has now.
pub(super) fn allow_owner(owner: u32, cap: &Cap) {
    let Ok(registry) = yuos_display_registry::Registry::get() else {
        return;
    };
    for session in registry.owner_sessions(owner) {
        update_login(Login { owner, session }, |entry| insert(entry, cap));
    }
}

/// Allow `verb` for every target in the conversation `root`.
pub(super) fn allow_conversation(owner: u32, root: &str, verb: Verb) {
    let logins = desktop_logins(owner);
    let mut conversations = conversations();
    conversations.retain(|(uid, _), conversation| *uid != owner || conversation.live(&logins));
    conversations
        .entry((owner, root.to_string()))
        .or_insert_with(|| Conversation {
            logins,
            caps: CapSet::new(),
        })
        .caps
        .insert(Cap::new(verb, Scope::Wild));
}

fn conversation_covers(owner: u32, session_id: &str, cap: &Cap) -> bool {
    if !conversations().keys().any(|(uid, _)| *uid == owner) {
        return false;
    }
    let key = (owner, super::agents::root_session(session_id));
    let logins = desktop_logins(owner);
    conversations()
        .get(&key)
        .is_some_and(|conversation| conversation.live(&logins) && conversation.caps.covers(cap))
}

fn insert(entry: &mut Entry, cap: &Cap) {
    if is_diagnostic(cap) {
        for cap in diagnostics().to_vec() {
            entry.caps.insert(cap);
        }
    } else {
        entry.caps.insert(cap.clone());
    }
}

/// May the Yu Agent of `owner` use `cap` in `session_id` without asking? A live
/// login or the conversation allows it, or it is a root command that only looks.
pub(crate) fn covers(owner: u32, session_id: &str, cap: &Cap) -> bool {
    cap.verb == Verb::SYS_ROOT_EXEC && crate::sandbox::root_exec_only_looks(&cap.scope)
        || login_covers(owner, cap)
        || conversation_covers(owner, session_id, cap)
}

fn login_covers(owner: u32, cap: &Cap) -> bool {
    let logins: Vec<Login> = entries()
        .keys()
        .filter(|login| login.owner == owner)
        .copied()
        .collect();
    logins.into_iter().any(|login| {
        let epoch = current(login);
        let mut guard = entries();
        match (guard.get(&login), epoch) {
            (Some(entry), Some(epoch)) if entry.epoch == epoch => entry.caps.covers(cap),
            (Some(_), _) => {
                guard.remove(&login);
                false
            }
            _ => false,
        }
    })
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
        caps: CapSet::new(),
    });
    if entry.epoch != epoch {
        *entry = Entry {
            epoch,
            authenticated: false,
            caps: CapSet::new(),
        };
    }
    apply(entry);
}

fn entries() -> std::sync::MutexGuard<'static, BTreeMap<Login, Entry>> {
    LOGINS.lock().unwrap_or_else(PoisonError::into_inner)
}

fn conversations() -> std::sync::MutexGuard<'static, BTreeMap<(u32, String), Conversation>> {
    CONVERSATIONS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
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
