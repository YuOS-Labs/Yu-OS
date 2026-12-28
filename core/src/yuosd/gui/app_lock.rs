//! An App that its owner keeps locked is locked for Yu too.
//!
//! The desktop asks for the sign-in password before it opens such an App. Whoever sits at the
//! computer could otherwise have Yu tell them what is in it, so Yu's calls to it wait for the same
//! password, which then opens the App on the desktop as well. Work that starts by itself, such as a
//! schedule, is not held up. Yu cannot see the hidden windows either: the compositor leaves them out
//! of its pictures and its readable windows.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use tokio::sync::Mutex;

use super::owner;
use crate::agent::service::Store;
use crate::apps::App;
use crate::i18n::tr;
use crate::session::SessionSource;
use crate::yuosd::owner_files;
use crate::yuosd::protocol::BrokerError;

/// How long the password counts, as for an App on the desktop that is out of view.
const OPEN_FOR: Duration = Duration::from_secs(5 * 60);
const LIST_MAX_BYTES: u64 = 64 * 1024;

/// When an owner last answered for an App, and whether they gave their password.
static ANSWERS: LazyLock<Mutex<HashMap<(u32, String), (Instant, bool)>>> =
    LazyLock::new(Mutex::default);

/// Lets this task of Yu's use the App, after its owner gave their password if it is locked.
pub(in crate::yuosd) async fn admit(
    owner: u32,
    home: &Path,
    app: &App,
    task: &str,
) -> Result<(), BrokerError> {
    let Some(name) = locked_as(home, app) else {
        return Ok(());
    };
    if starts_by_itself(owner, task)? {
        return Ok(());
    }
    let called = Instant::now();
    let key = (owner, app.manifest.id.clone());
    let mut answers = ANSWERS.lock().await;
    let open = match answers.get(&key) {
        Some((at, true)) if at.elapsed() < OPEN_FOR => true,
        // They were asked for another call while this one waited.
        Some((at, false)) if *at > called => false,
        _ => {
            let reason = tr(
                "Yu wants to use this App. Enter your sign-in password to let it.",
                "Yu 想使用这个 App，请输入登录密码。",
            );
            let open = owner::ask(owner, &name, app.manifest.name.current(), reason).await?;
            answers.insert(key, (Instant::now(), open));
            open
        }
    };
    if open {
        return Ok(());
    }
    Err(BrokerError::authorization(format!(
        "The owner keeps {} locked and did not give their password. Tell them so, and do not look \
         for its content elsewhere.",
        app.manifest.name.en_str()
    )))
}

/// The name under which the desktop has this App locked right now. The compositor keeps the window
/// classes of the locked Apps in this file, and among them are the names of their desktop entries, or
/// the id of an App whose entry is in another package.
fn locked_as(home: &Path, app: &App) -> Option<String> {
    let mut locked = String::new();
    owner_files::source(&home.join(".cache/yuos/locked-apps"))
        .ok()?
        .take(LIST_MAX_BYTES)
        .read_to_string(&mut locked)
        .ok()?;
    std::fs::read_dir(app.dir.join("resources/usr/share/applications"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| Some(entry.path().file_stem()?.to_str()?.to_string()))
        .chain([
            format!("com.yuos.{}", app.manifest.id),
            app.manifest.id.clone(),
        ])
        .find(|name| locked.lines().any(|class| class.eq_ignore_ascii_case(name)))
}

/// No one waits for the answer of a schedule, a trigger or automatic Activity work.
fn starts_by_itself(owner: u32, task: &str) -> Result<bool, BrokerError> {
    let found = Store::open_default()
        .and_then(|store| store.locate_for_owner(task, Some(owner)))
        .map_err(|error| BrokerError::unavailable(error.to_string()))?;
    Ok(found.is_some_and(|(_, job)| {
        job.client.source == SessionSource::ScheduledTrigger
            || job.activity_work_generation.is_some()
    }))
}
