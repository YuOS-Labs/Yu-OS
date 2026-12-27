//! Official package delivery uses APT; snapshots are not an installation fallback.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::approvals::system_review::{self as reviews, DeliveryPackage, DeliveryReview};
use crate::apps::{debian, store};
use crate::provenance::runtime::PackageRef;

use super::{apps_root, root, secure_directory, MutationFence, Prepared};
use crate::yuosd::client_identity::ClientIdentity;
use crate::yuosd::protocol::BrokerError;

const HOOK: &str = "/usr/lib/yuos/bin/yuos-app-apt-hook";
const TIMEOUT: Duration = Duration::from_secs(15 * 60);
pub(crate) static TRANSACTION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Plan {
    pub digest: String,
    pub(crate) status_sha256: String,
    pub(crate) packages: Vec<Package>,
    pub reviews: Vec<AppReview>,
    pub affected_apps: Vec<String>,
    pub hook_consumed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Package {
    pub(crate) file: String,
    pub(crate) identity: DeliveryPackage,
    pub(crate) size: u64,
    pub(crate) sha256: String,
    pub(crate) inventory: Option<store::AptPackage>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AppReview {
    pub app_id: String,
    pub review_id: String,
    pub(crate) source: PathBuf,
    pub(crate) package: PackageRef,
}

pub(crate) enum DeliveryContext<'a> {
    WebStore,
    Transaction { actions: &'a Value, official_store: bool },
}

#[derive(Clone)]
pub(crate) struct HookContext {
    pid: u32,
    start: u64,
}

fn hooks() -> &'static Mutex<BTreeMap<String, HookContext>> {
    static HOOKS: OnceLock<Mutex<BTreeMap<String, HookContext>>> = OnceLock::new();
    HOOKS.get_or_init(Default::default)
}

pub(crate) fn directory(id: &str) -> Result<PathBuf, String> {
    super::request_path(id)?;
    Ok(root().join("staging").join(id))
}

pub(crate) fn verify_source(review: &AppReview) -> Result<crate::provenance::VerifiedPackage, String> {
    let package = crate::provenance::verify::verify_package(
        &review.source,
        &crate::provenance::VerifyOptions::new(crate::provenance::PackageKind::App),
        &crate::provenance::trust_store(),
    )
    .map_err(|error| error.to_string())?;
    if PackageRef::of(&package) != review.package {
        return Err("Prepared App bytes or publisher changed after delivery review".into());
    }
    Ok(package)
}

pub(crate) async fn run(
    program: &'static str,
    args: Vec<String>,
    commit: Option<String>,
    input: Option<Vec<u8>>,
) -> Result<crate::worker::exec::WorkerOutput, String> {
    run_bounded(program, args, commit, input, TIMEOUT).await
}

pub(crate) async fn run_bounded(
    program: &'static str,
    args: Vec<String>,
    commit: Option<String>,
    input: Option<Vec<u8>>,
    timeout: Duration,
) -> Result<crate::worker::exec::WorkerOutput, String> {
    tokio::task::spawn_blocking(move || {
        let retained_package = commit.as_deref()
            .map(crate::yuosd::package_transactions::owns).transpose()?.unwrap_or(false);
        let mut retained_identity = None;
        let mut registry = if commit.is_some() {
            Some(
                hooks()
                    .lock()
                    .map_err(|_| "APT hook registry is unavailable")?,
            )
        } else {
            None
        };
        let mut command = std::process::Command::new(program);
        command
            .args(&args)
            .env_clear()
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .env("HOME", "/root")
            .env("DEBIAN_FRONTEND", "noninteractive")
            .env("APT_LISTCHANGES_FRONTEND", "none")
            .env("LC_ALL", "C.UTF-8")
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        if let Some(id) = &commit {
            command.env("YUOS_APP_STORE_REQUEST", id);
            command.env(
                crate::yuosd::config::SOCKET_ENV,
                crate::yuosd::config::socket_path(),
            );
        }
        let parent = std::process::id() as libc::pid_t;
        unsafe {
            command.pre_exec(move || {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0
                    || libc::getppid() != parent
                {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command.spawn().map_err(|error| error.to_string())?;
        let pid = child.id();
        if let Some(id) = &commit {
            let Some(start) = crate::proc::read_start_time_ticks_pub(pid) else {
                let _ = child.kill();
                let _ = child.wait();
                return Err("APT child kernel identity is unavailable".into());
            };
            if retained_package {
                if let Err(error) = crate::yuosd::package_transactions::apt_started(id, pid, start) {
                    unsafe { libc::kill(-(pid as i32), libc::SIGKILL); }
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(error);
                }
                retained_identity = Some((id.clone(), start));
            }
            registry
                .as_mut()
                .unwrap()
                .insert(id.clone(), HookContext { pid, start });
        }
        drop(registry);
        let writer = input.map(|bytes| {
            let mut stdin = child.stdin.take().expect("prepared package stdin");
            std::thread::spawn(move || stdin.write_all(&bytes))
        });
        let stdout = child.stdout.take().ok_or("APT stdout is unavailable")?;
        let stderr = child.stderr.take().ok_or("APT stderr is unavailable")?;
        let output =
            std::thread::spawn(move || crate::worker::exec::read_bounded(stdout, 4 * 1024 * 1024));
        let errors =
            std::thread::spawn(move || crate::worker::exec::read_bounded(stderr, 4 * 1024 * 1024));
        let waited = crate::worker::exec::wait_bounded(&mut child, Some(timeout), || unsafe {
            libc::kill(-(pid as i32), libc::SIGKILL);
        });
        if waited.is_err() {
            unsafe {
                libc::kill(-(pid as i32), libc::SIGKILL);
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(id) = &commit {
            hooks()
                .lock()
                .map_err(|_| "APT hook registry is unavailable")?
                .remove(id);
        }
        let (stdout, stdout_truncated) = output.join().map_err(|_| "APT output reader failed")?;
        let (stderr, stderr_truncated) = errors.join().map_err(|_| "APT error reader failed")?;
        if let Some(writer) = writer {
            writer
                .join()
                .map_err(|_| "APT request writer failed")?
                .map_err(|error| error.to_string())?;
        }
        let (status, timed_out) = waited?;
        if !timed_out {
            if let (Some((id, start)), Some(code)) = (retained_identity, status.code()) {
                crate::yuosd::package_transactions::apt_finished(&id, pid, start, code)?;
            }
        }
        if timed_out || stdout_truncated || stderr_truncated || !status.success() {
            return Err(format!(
                "OS package command did not complete successfully (exit {:?})",
                status.code()
            ));
        }
        Ok(crate::worker::exec::WorkerOutput {
            status,
            stdout,
            stderr,
            stdout_truncated,
            stderr_truncated,
            timed_out,
        })
    })
    .await
    .map_err(|error| error.to_string())?
}

/// One `name TAB state LF` row for every package dpkg knows.
const PACKAGE_STATES: &str = "--showformat=${Package}\\t${db:Status-Status}\\n";

/// The one reply for every unfinished or unreadable package state. It names no
/// package or path.
const REPAIR_REQUIRED: &str = "REPAIR_REQUIRED: Software on this computer has not finished \
    installing. Open Settings, choose Check for Updates, then try again.";

/// Packages an interrupted installation left half set up.
pub(crate) async fn half_installed_packages() -> Result<Vec<String>, String> {
    let packages =
        run("/usr/bin/dpkg-query", vec!["--show".into(), PACKAGE_STATES.into()], None, None).await?;
    Ok(packages
        .stdout_string()
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .filter(|(_, status)| !matches!(*status, "installed" | "config-files" | "not-installed"))
        .map(|(name, _)| name.to_string())
        .collect())
}

/// Decides from one observation whether more software may be set up. Anything
/// unfinished, unknown or unreadable is refused; nothing is repaired.
fn check_package_readiness(
    rows: Result<&[u8], String>,
    pending_updates: Result<bool, String>,
) -> Result<(), String> {
    let refuse = || REPAIR_REQUIRED.to_string();
    // dpkg leaves its unsaved changes behind when it is cut off.
    if pending_updates.map_err(|_| refuse())? {
        return Err(refuse());
    }
    let rows = std::str::from_utf8(rows.map_err(|_| refuse())?).map_err(|_| refuse())?;
    let rows = rows.strip_suffix('\n').ok_or_else(refuse)?;
    for row in rows.split('\n') {
        let (name, state) = row.split_once('\t').ok_or_else(refuse)?;
        if name.is_empty() || !matches!(state, "installed" | "config-files" | "not-installed") {
            return Err(refuse());
        }
    }
    Ok(())
}

/// Refuses more software while some of it is half set up. Reads only; finishing
/// an interrupted installation is left to Check for Updates.
pub(crate) async fn require_finished_packages() -> Result<(), String> {
    let pending_updates = std::fs::read_dir("/var/lib/dpkg/updates")
        .and_then(|mut unsaved| unsaved.next().transpose())
        .map(|unsaved| unsaved.is_some())
        .map_err(|error| error.to_string());
    let packages =
        run("/usr/bin/dpkg-query", vec!["--show".into(), PACKAGE_STATES.into()], None, None).await;
    check_package_readiness(
        packages.as_ref().map(|output| output.stdout.as_slice()).map_err(String::clone),
        pending_updates,
    )
}

fn arguments(cache: &Path, selected: &store::AptPackage, install: bool) -> Vec<String> {
    let mut args = selection_arguments(
        vec!["-o".into(), format!("Dir::Cache::archives={}", cache.display())],
        if install { "--no-download" } else { "--download-only" },
        selected,
    );
    if install {
        args.splice(
            0..0,
            ["-o".into(), format!("DPkg::Pre-Install-Pkgs::=exec {HOOK}")],
        );
    }
    args
}

/// The read-only question asked before anything is staged: what installing
/// exactly this candidate would do. It keeps every source-safety option of the
/// real commands, names no request directory and leaves the shared caches alone.
fn simulation_arguments(selected: &store::AptPackage) -> Vec<String> {
    selection_arguments(
        vec![
            "-o".into(),
            "Dir::Cache::pkgcache=".into(),
            "-o".into(),
            "Dir::Cache::srcpkgcache=".into(),
        ],
        "--simulate",
        selected,
    )
}

/// Refuses a simulated plan that takes software away. The replies are fixed
/// and name no package or path.
fn check_simulation(output: &[u8]) -> Result<(), String> {
    let unreadable = || "APT simulation did not return a readable plan".to_string();
    let text = std::str::from_utf8(output).map_err(|_| unreadable())?;
    if text.trim().is_empty() {
        return Err(unreadable());
    }
    if text
        .lines()
        .any(|line| matches!(line.split_whitespace().next(), Some("Remv" | "Purg")))
    {
        return Err("Installing this App would remove other software".into());
    }
    Ok(())
}

/// The one exact-candidate request shared by simulation, download and
/// installation. Only `leading` and `mode` differ between them.
fn selection_arguments(
    leading: Vec<String>,
    mode: &str,
    selected: &store::AptPackage,
) -> Vec<String> {
    let mut args = leading;
    args.extend([
        "-o".into(),
        "APT::Sandbox::User=root".into(),
        "-o".into(),
        "APT::Get::AllowUnauthenticated=false".into(),
        "-o".into(),
        "Acquire::AllowInsecureRepositories=false".into(),
        "-o".into(),
        "Acquire::AllowDowngradeToInsecureRepositories=false".into(),
        "-o".into(),
        "Acquire::AllowWeakRepositories=false".into(),
        "-o".into(),
        "Acquire::Check-Valid-Until=true".into(),
        "install".into(),
        "--yes".into(),
        "--no-remove".into(),
        "--no-install-recommends".into(),
        "--reinstall".into(),
        mode.into(),
    ]);
    args.push("--".into());
    args.push(if selected.architecture == "all" {
        format!("{}={}", selected.package, selected.version)
    } else {
        format!(
            "{}:{}={}",
            selected.package, selected.architecture, selected.version
        )
    });
    args
}

pub(crate) async fn identity(path: &Path) -> Result<DeliveryPackage, String> {
    let output = run(
        "/usr/bin/dpkg-deb",
        vec![
            "--field".into(),
            path.to_string_lossy().into_owned(),
            "Package".into(),
            "Version".into(),
            "Architecture".into(),
        ],
        None,
        None,
    )
    .await?;
    let text = std::str::from_utf8(&output.stdout).map_err(|_| "Invalid Debian identity text")?;
    let field = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(&format!("{name}: ")))
            .map(str::to_string)
            .ok_or_else(|| format!("Debian package has no {name} field"))
    };
    let identity = DeliveryPackage {
        package: field("Package")?,
        version: field("Version")?,
        architecture: field("Architecture")?,
    };
    crate::yuosd::packages::validate_package_name(&identity.package)?;
    crate::update::debver::Version::parse(&identity.version)?;
    crate::yuosd::packages::validate_package_name(&format!("fixture:{}", identity.architecture))?;
    Ok(identity)
}

pub(crate) fn status_digest() -> Result<String, String> {
    debian::file_binding(Path::new("/var/lib/dpkg/status")).map(|(_, digest)| digest)
}

fn review_space(root: &Path) -> Result<u64, String> {
    use std::os::unix::ffi::OsStrExt;
    let path =
        std::ffi::CString::new(root.as_os_str().as_bytes()).map_err(|error| error.to_string())?;
    let mut information = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(path.as_ptr(), information.as_mut_ptr()) } != 0 {
        return Err("OS package staging space is unavailable".into());
    }
    let information = unsafe { information.assume_init() };
    let available = information.f_bavail.saturating_mul(information.f_frsize);
    let budget = (available.saturating_sub(64 * 1024 * 1024) / 2).min(2 * 1024 * 1024 * 1024);
    if budget == 0 {
        return Err("Insufficient space for authenticated review and package installation".into());
    }
    Ok(budget)
}

pub(crate) fn download_budget(text: &str) -> Result<u64, String> {
    let mut total = 0_u64;
    let mut count = 0;
    for line in text.lines().filter(|line| line.starts_with('\'')) {
        let fields = line.split_whitespace().collect::<Vec<_>>();
        // apt prints only MD5Sum in the fourth column; repositories without MD5 omit it.
        if !(3..=4).contains(&fields.len()) || !fields[0].ends_with('\'') {
            return Err("APT download-size plan has an unsupported shape".into());
        }
        let size = fields[2]
            .parse::<u64>()
            .map_err(|_| "APT omitted a concrete archive size")?;
        total = total
            .checked_add(size)
            .ok_or("APT download-size overflow")?;
        count += 1;
    }
    if count == 0 || count > 512 || total == 0 || total > 1024 * 1024 * 1024 {
        return Err("APT dependencies exceed the verified transaction download limit".into());
    }
    Ok(total)
}

pub(crate) async fn authenticated_sources(packages: &[Package]) -> Result<Vec<bool>, String> {
    let input = packages
        .iter()
        .map(|package| {
            json!({
                "package": package.identity.package,
                "version": package.identity.version,
                "architecture": package.identity.architecture,
                "sha256": package.sha256,
            })
        })
        .collect::<Vec<_>>();
    let output = run(
        "/usr/bin/python3",
        vec!["-I".into(), "/usr/lib/yuos/app-apt-metadata.py".into()],
        None,
        Some(serde_json::to_vec(&input).map_err(|error| error.to_string())?),
    )
    .await?;
    let metadata: Vec<Value> = serde_json::from_slice(&output.stdout)
        .map_err(|_| "Authenticated APT metadata has an invalid shape")?;
    if metadata.len() != input.len() {
        return Err("Authenticated APT metadata omits a prepared package".into());
    }
    input
        .iter()
        .zip(metadata)
        .map(|(expected, actual)| {
            if ["package", "version", "architecture", "sha256"]
                .iter()
                .any(|field| actual.get(field) != expected.get(field))
                || !actual.get("app_source").is_some_and(Value::is_boolean)
            {
                return Err(
                    "Authenticated APT metadata differs from the concrete package plan".into(),
                );
            }
            actual
                .get("os_source")
                .and_then(Value::as_bool)
                .ok_or_else(|| "APT metadata omits its authenticated source class".into())
        })
        .collect()
}

pub(super) async fn prepare(
    owner: u32,
    id: &str,
    record: &store::Record,
    catalog: &store::Catalog,
) -> Result<Plan, String> {
    let _transaction = TRANSACTION
        .try_lock()
        .map_err(|_| "Another App package transaction is active")?;
    require_finished_packages().await?;
    let before = status_digest()?;
    let selected = catalog.apt_package(record)?;
    let current = super::super::packages::query_package_state(&selected.package).await?;
    if let Some(version) = current.version.as_deref() {
        use crate::update::debver::Version;
        if Version::parse(version)? > Version::parse(&selected.version)? {
            return Err("The selected App release is older than the installed package".into());
        }
    }
    let root = directory(id)?;
    let simulated = run("/usr/bin/apt-get", simulation_arguments(selected), None, None).await?;
    check_simulation(&simulated.stdout)?;
    if status_digest()? != before {
        return Err("Installed packages changed during preparation; prepare the App again".into());
    }
    with_staging(&root, async {
    secure_directory(&root, 0o755)?;
    let cache = root.join("archives");
    secure_directory(&cache, 0o700)?;
    secure_directory(&cache.join("partial"), 0o700)?;
    let mut planning = arguments(&cache, selected, false);
    planning.insert(0, "--print-uris".into());
    let planned = run("/usr/bin/apt-get", planning, None, None).await?;
    download_budget(&planned.stdout_string())?;
    run(
        "/usr/bin/apt-get",
        arguments(&cache, selected, false),
        None,
        None,
    )
    .await?;
    if status_digest()? != before {
        return Err("Installed packages changed during preparation; prepare the App again".into());
    }
    let mut files = std::fs::read_dir(&cache)
        .map_err(|error| error.to_string())?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| error.to_string())?;
    files.retain(|path| path.extension().is_some_and(|extension| extension == "deb"));
    files.sort();
    if files.is_empty() || files.len() > 512 {
        return Err("APT did not prepare a bounded concrete package transaction".into());
    }
    prepare_packages(owner, id, Some(record), catalog, before, files, DeliveryContext::WebStore).await
    })
    .await
}

/// Starts every reply for a request directory that could not be created or
/// could not be removed again. It names no path.
const STAGING_UNAVAILABLE: &str = "App Store request staging is unavailable";

/// Whether `prepare` failed in the request directory itself rather than in the
/// work done inside it. Such a failure is a service fault, not a refusal.
pub(super) fn staging_unavailable(error: &str) -> bool {
    error.starts_with(STAGING_UNAVAILABLE)
}

/// The failure reason with the request directory and its request name taken
/// out, so a reply locates nothing in protected state.
fn without_staging_path(root: &Path, error: &str) -> String {
    let mut reason = error.to_string();
    let hidden = [
        (Some(root.to_string_lossy()), "<staging>"),
        (root.file_name().map(|name| name.to_string_lossy()), "<request>"),
    ];
    for (text, label) in hidden {
        if let Some(text) = text.filter(|text| !text.is_empty()) {
            reason = reason.replace(text.as_ref(), label);
        }
    }
    reason
}

/// Runs `work` inside a request directory made by this call alone. Anything
/// already at `root`, a symbolic link included, is refused untouched and `work`
/// never starts. A failure of `work` removes the directory again; success keeps
/// it for review. A removal that fails is reported together with the failure
/// that caused it.
async fn with_staging<T>(
    root: &Path,
    work: impl std::future::Future<Output = Result<T, String>>,
) -> Result<T, String> {
    use std::os::unix::fs::DirBuilderExt;
    // `mkdir` neither follows a final symbolic link nor adopts an existing object.
    std::fs::DirBuilder::new()
        .mode(0o755)
        .create(root)
        .map_err(|error| format!("{STAGING_UNAVAILABLE}: {}", error.kind()))?;
    let error = match work.await {
        Ok(value) => return Ok(value),
        Err(error) => without_staging_path(root, &error),
    };
    match std::fs::remove_dir_all(root) {
        Ok(()) => Err(error),
        Err(cleanup) => Err(format!(
            "{STAGING_UNAVAILABLE}: {error}; cleanup failed: {}",
            cleanup.kind()
        )),
    }
}

pub(crate) async fn prepare_packages(
    owner: u32,
    id: &str,
    record: Option<&store::Record>,
    catalog: &store::Catalog,
    before: String,
    files: Vec<PathBuf>,
    context: DeliveryContext<'_>,
) -> Result<Plan, String> {
    if files.len() > 512 || record.is_some() && files.is_empty() {
        return Err("APT did not prepare a bounded concrete package transaction".into());
    }
    let official_store = matches!(&context, DeliveryContext::Transaction { official_store: true, .. });
    let root = directory(id)?;
    let selected = record.map(|record| catalog.apt_package(record)).transpose()?;
    let mut packages = Vec::new();
    let mut apps = Vec::new();
    let mut all_apps = false;
    let mut identities = BTreeSet::new();
    let mut found = record.is_none();
    let inspected = root.join("inspect");
    secure_directory(&inspected, 0o755)?;
    let mut expansion_budget = if files.is_empty() || catalog.packages.is_empty() { 0 }
        else { review_space(&inspected)? };
    for path in &files {
        let identity = identity(path).await?;
        let (size, sha256) = debian::file_binding(path)?;
        packages.push(Package {
            file: path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or("Invalid APT archive name")?
                .into(),
            identity,
            size,
            sha256,
            inventory: None,
        });
    }
    let trusted_os = if packages.is_empty() { Vec::new() }
        else { authenticated_sources(&packages).await? };
    if packages
        .iter()
        .try_fold(0_u64, |total, package| total.checked_add(package.size))
        .is_none_or(|total| total > 1024 * 1024 * 1024)
    {
        return Err("APT changed or exceeded its bounded archive plan".into());
    }
    for (index, path) in files.iter().enumerate() {
        let identity = packages[index].identity.clone();
        if !identities.insert((identity.package.clone(), identity.architecture.clone())) {
            return Err("APT prepared duplicate package identities".into());
        }
        let official = catalog.packages.iter().find(|candidate| {
            candidate.package == identity.package
                && candidate.version == identity.version
                && candidate.architecture == identity.architecture
        });
        if record.is_some() && official.is_none() && identity.package.starts_with("yuos-") {
            return Err(
                "Update the OS Agent/services separately before installing this App".into(),
            );
        }
        if official.is_none()
            && catalog
                .packages
                .iter()
                .any(|candidate| candidate.package == identity.package)
        {
            return Err(
                "An App dependency is absent from the authenticated package inventory".into(),
            );
        }
        if official.is_none() && !trusted_os[index] {
            return Err(
                "An App-source dependency is absent from the authenticated Store inventory".into(),
            );
        }
        if let Some(official) = official {
            packages[index].inventory = Some(official.clone());
            let destination = inspected.join(index.to_string());
            let path = path.clone();
            let expected = official.clone();
            let extract = destination.clone();
            let budget = expansion_budget;
            let expanded = tokio::task::spawn_blocking(move || {
                debian::inspect(&path, &expected, &extract, budget)
            })
            .await
            .map_err(|error| error.to_string())??;
            expansion_budget = expansion_budget
                .checked_sub(expanded)
                .ok_or("App payloads exceed the shared review expansion budget")?;
            let discovery = crate::apps::discover_all(&destination.join("usr/lib/yuos/apps"));
            if !discovery.quarantined.is_empty()
                || discovery.verified.keys().cloned().collect::<Vec<_>>() != official.apps
            {
                return Err(
                    "Debian App identities or signatures differ from the authenticated inventory"
                        .into(),
                );
            }
            debian::validate_exports(&destination, &discovery.verified)?;
            for (_, app) in discovery.verified {
                let package = app.require_verified()?;
                if package.audit_facts().get("trust").and_then(Value::as_str) != Some("publisher") {
                    return Err("Official Debian Apps require ordinary publisher provenance".into());
                }
                if record.is_some_and(|record| app.manifest.id == record.app_id) {
                    let record = record.ok_or("Missing selected App record")?;
                    record.verify_package(package)?;
                    if official.sha256 != selected.ok_or("Missing selected App package")?.sha256 {
                        return Err("Selected App belongs to a different Debian package".into());
                    }
                    found = true;
                }
                apps.push((
                    app.manifest.id.clone(),
                    app.dir.clone(),
                    PackageRef::of(package),
                ));
            }
            all_apps |= official.apps.is_empty();
        } else {
            all_apps = true;
        }
    }
    if !found {
        return Err("APT did not download the authenticated selected App package".into());
    }
    let digest = store::sha256(&match &context {
        DeliveryContext::Transaction { actions, official_store } =>
            serde_json::to_vec(&(&before, &packages, actions, official_store)),
        DeliveryContext::WebStore => serde_json::to_vec(&(&before, &packages)),
    }.map_err(|error| error.to_string())?);
    let delivery = DeliveryReview {
        digest: digest.clone(),
        packages: packages
            .iter()
            .map(|package| package.identity.clone())
            .collect(),
    };
    let mut reviews = Vec::new();
    for (app_id, source, package_ref) in apps {
        let package = crate::provenance::verify::verify_package(
            &source,
            &crate::provenance::VerifyOptions::new(crate::provenance::PackageKind::App),
            &crate::provenance::trust_store(),
        )
        .map_err(|error| error.to_string())?;
        let review = if official_store {
            reviews::submit_confirmed_official_install(
                owner, &package, format!("Official Store selection {id}"), delivery.clone(),
            )?
        } else {
            let requester = match &context {
                DeliveryContext::Transaction { .. } => "Root system package transaction",
                DeliveryContext::WebStore => "Official APT Store install",
            };
            reviews::submit_delivery(owner, &package, format!("{requester} {id}"), delivery.clone())?
        };
        reviews.push(AppReview {
            app_id,
            review_id: review.id,
            source,
            package: package_ref,
        });
    }
    let mut affected: BTreeSet<_> = reviews.iter().map(|review| review.app_id.clone()).collect();
    if all_apps {
        affected.extend(crate::apps::discover_all(&apps_root()).verified.into_keys());
        affected.extend(
            crate::apps::discover_all(&apps_root())
                .quarantined
                .into_keys(),
        );
    }
    Ok(Plan {
        digest,
        status_sha256: before,
        packages,
        reviews,
        affected_apps: affected.into_iter().collect(),
        hook_consumed: false,
    })
}

pub(super) async fn publish(
    state: &crate::yuosd::state::DaemonState,
    pending: &Prepared,
    catalog: &store::Catalog,
) -> Result<Value, String> {
    let _publication = super::PUBLICATION.lock().await;
    let plan = pending
        .apt
        .as_ref()
        .ok_or("Prepare a current authenticated APT installation first")?;
    let selected = catalog.apt_package(&pending.record)?;
    for package in &plan.packages {
        if package
            .inventory
            .as_ref()
            .is_some_and(|expected| !catalog.packages.contains(expected))
        {
            return Err(
                "An App package changed or disappeared from the authenticated catalog".into(),
            );
        }
    }
    let mut fences: Vec<MutationFence> = Vec::new();
    for app in &plan.affected_apps {
        let fence = std::sync::Arc::new(crate::yuosd::app_mutation::fence(app).await?);
        if crate::yuosd::app_install::pending(app)? {
            return Err("Recover the pending Root directory installation before official App delivery".into());
        }
        super::retire_installed(state, app, fence.clone()).await?;
        fences.push(fence);
    }
    let _transaction = TRANSACTION.try_lock()
        .map_err(|_| "Another package provider is still active")?;
    if status_digest()? != plan.status_sha256 {
        return Err(
            "Installed package state changed after review; prepare a new delivery plan".into(),
        );
    }
    let result = run(
        "/usr/bin/apt-get",
        arguments(
            &directory(&pending.request_id)?.join("archives"),
            selected,
            true,
        ),
        Some(pending.request_id.clone()),
        None,
    )
    .await;
    let current = super::prepared(&pending.request_id, pending.owner_uid)?;
    let consumed = current.apt.as_ref().is_some_and(|plan| plan.hook_consumed);
    if result.is_err() || !consumed {
        return Err(format!(
            "APT installation is not confirmed; checked recovery is required: {}",
            result
                .err()
                .unwrap_or_else(|| "the protected pre-install hook did not run".into())
        ));
    }
    let app = verify_installed(&current).await?;
    drop(fences);
    Ok(app)
}

pub(super) async fn verify_installed(pending: &Prepared) -> Result<Value, String> {
    let plan = pending
        .apt
        .as_ref()
        .ok_or("Missing protected APT installation plan")?;
    if !plan.hook_consumed {
        return Err("No protected APT dispatch receipt exists for this request".into());
    }
    for package in &plan.packages {
        let selected = if package.identity.architecture == "all" {
            package.identity.package.clone()
        } else {
            format!(
                "{}:{}",
                package.identity.package, package.identity.architecture
            )
        };
        let output = run(
            "/usr/bin/dpkg-query",
            vec![
                "--show".into(),
                "--showformat=${Status}\\t${Version}\\t${Architecture}".into(),
                "--".into(),
                selected,
            ],
            None,
            None,
        )
        .await?;
        if output.stdout_string()
            != format!(
                "install ok installed\t{}\t{}",
                package.identity.version, package.identity.architecture
            )
        {
            return Err("APT did not confirm the exact reviewed installed package state".into());
        }
    }
    for review in &plan.reviews {
        let app = crate::yuosd::app_sessions::installed_app(&review.app_id)?;
        if PackageRef::of(app.require_verified()?) != review.package {
            return Err("Installed App bytes differ from the protected delivery review".into());
        }
    }
    let app = crate::yuosd::app_sessions::installed_app(&pending.record.app_id)?;
    pending.record.verify_package(app.require_verified()?)?;
    store::web_metadata(app.require_verified()?)
}

pub async fn hook(params: Value, client: &ClientIdentity) -> Result<Value, BrokerError> {
    if client.require_uid().map_err(BrokerError::authorization)? != 0 {
        return Err(BrokerError::authorization(
            "APT hooks require the protected OS helper",
        ));
    }
    let id = crate::yuosd::permissions::required_string(&params, "request_id")?;
    let files: Vec<String> =
        serde_json::from_value(params.get("files").cloned().unwrap_or(Value::Null))
            .map_err(|_| BrokerError::authorization("Invalid APT archive list"))?;
    let context = hooks()
        .lock()
        .map_err(|_| BrokerError::unavailable("APT hook registry is unavailable"))?
        .get(&id)
        .cloned()
        .ok_or_else(|| BrokerError::authorization("No owned APT transaction matches this hook"))?;
    let pid = client
        .pid
        .ok_or_else(|| BrokerError::authorization("APT helper pid is unavailable"))?;
    let status = std::fs::read_to_string(format!("/proc/{pid}/status"))
        .map_err(|error| BrokerError::authorization(error.to_string()))?;
    let parent = status
        .lines()
        .find_map(|line| line.strip_prefix("PPid:"))
        .and_then(|value| value.trim().parse::<u32>().ok());
    let executable = std::fs::read_link(format!("/proc/{pid}/exe"))
        .map_err(|error| BrokerError::authorization(error.to_string()))?;
    if parent != Some(context.pid)
        || crate::proc::read_start_time_ticks_pub(context.pid) != Some(context.start)
        || executable != Path::new(HOOK)
    {
        return Err(BrokerError::authorization(
            "APT helper is not the tracked protected transaction child",
        ));
    }
    if crate::yuosd::package_transactions::owns(&id).map_err(BrokerError::authorization)? {
        return crate::yuosd::package_transactions::hook(&id, files, &context).await;
    }
    if files.is_empty() || files.len() > 512 {
        return Err(BrokerError::authorization("APT archive list exceeds its bound"));
    }
    let mut pending: Prepared =
        super::read_json(&super::request_path(&id).map_err(BrokerError::authorization)?)
            .map_err(BrokerError::authorization)?;
    let plan = pending
        .apt
        .as_ref()
        .ok_or_else(|| BrokerError::authorization("Missing APT plan"))?;
    if pending.phase != "committing"
        || plan.hook_consumed
        || status_digest().map_err(BrokerError::authorization)? != plan.status_sha256
    {
        return Err(BrokerError::authorization(
            "APT state or protected delivery phase changed",
        ));
    }
    let trusted_os = authenticated_sources(&plan.packages)
        .await
        .map_err(BrokerError::authorization)?;
    if plan
        .packages
        .iter()
        .zip(trusted_os)
        .any(|(package, trusted)| package.inventory.is_none() && !trusted)
    {
        return Err(BrokerError::authorization(
            "APT dependency no longer has authenticated OS package ownership",
        ));
    }
    let archives = directory(&id)
        .map_err(BrokerError::authorization)?
        .join("archives");
    let actual: BTreeSet<_> = files
        .iter()
        .map(|file| PathBuf::from(file).canonicalize())
        .collect::<Result<_, _>>()
        .map_err(|error| BrokerError::authorization(error.to_string()))?;
    let expected: BTreeSet<_> = plan
        .packages
        .iter()
        .map(|package| archives.join(&package.file))
        .collect();
    if actual.len() != files.len() || actual != expected {
        return Err(BrokerError::authorization(
            "APT changed the reviewed package transaction",
        ));
    }
    for package in &plan.packages {
        if debian::file_binding(&archives.join(&package.file))
            .map_err(BrokerError::authorization)?
            != (package.size, package.sha256.clone())
        {
            return Err(BrokerError::authorization(
                "APT archive changed after owner review",
            ));
        }
    }
    for review in &plan.reviews {
        let package = verify_source(review).map_err(BrokerError::authorization)?;
        reviews::consume_delivery(pending.owner_uid, &review.review_id, &package, &plan.digest)
            .map_err(BrokerError::authorization)?;
    }
    pending.apt.as_mut().unwrap().hook_consumed = true;
    pending.phase = "installing".into();
    super::write_json(
        &super::request_path(&id).map_err(BrokerError::indeterminate)?,
        &pending,
    )
    .map_err(BrokerError::indeterminate)?;
    Ok(json!({"proceed": true}))
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/app_store/apt.rs"
    ));
}

#[cfg(test)]
mod simulation_tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/app_store/simulate.rs"
    ));
}

#[cfg(test)]
mod staging_tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/app_store/staging.rs"
    ));
}

#[cfg(test)]
mod readiness_tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/app_store/unfinished.rs"
    ));
}
