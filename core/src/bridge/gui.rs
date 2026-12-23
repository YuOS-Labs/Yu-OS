use std::collections::BTreeMap;
use std::path::Path;

use yuos_display_control::{Epoch, InstanceId};

use crate::caps::{manifest::Runtime, CapSet};
use crate::yuosd::gui::inputs::Presentation;
use crate::worker::{StdioPlan, WorkerLaunch};

use super::{gui_args, AppLaunch, LaunchBindingRef};

pub(crate) fn launch(
    launch: &AppLaunch,
    gui_entry: Option<&str>,
    selector: &str,
    args: &[String],
    data_dir: &str,
) -> Result<(), String> {
    let selected = launch.manifest().gui_entry(gui_entry)?;
    if selected.exec != selector {
        return Err("GUI selector differs from the verified desktop declaration".into());
    }
    let prepared_args = gui_args::prepare(launch.manifest().runtime, selector, args)?;
    #[cfg(target_os = "linux")]
    if (launch.is_official() || launch.app_id() == "yuos-settings")
        && std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        && std::env::var_os("HOME").is_some_and(|h| Path::new(&h).starts_with("/home/"))
    {
        return launch_host_official(launch, gui_entry, selector, args, &prepared_args);
    }
    if !super::use_yuosd_app_session_backend()? {
        return Err("GUI launch requires an authenticated login and Root GUI custody; local execution is unavailable".to_string());
    }
    let mut presentation = read_presentation()?;
    #[cfg(target_os = "linux")]
    if let Some(language) = app_language(launch.app_id()) {
        presentation.insert(
            crate::yuosd::gui::inputs::PresentationKey::Language,
            crate::yuosd::wire::bounded::Text::parse(&language)
                .map_err(|error| format!("invalid App language: {error}"))?,
        );
    }
    let session =
        super::AppIdentitySession::for_gui_entry(launch, launch.app_id(), gui_entry, selector)?;
    run_session(session, args, presentation, launch.app_id(), Some(data_dir))
}

#[cfg(target_os = "linux")]
fn app_language(app_id: &str) -> Option<String> {
    let home = std::env::var_os("HOME")?;
    yuos_display_control::locale::app_language(Path::new(&home), app_id)
}

#[cfg(target_os = "linux")]
fn launch_host_official(
    launch: &AppLaunch,
    gui_entry: Option<&str>,
    selector: &str,
    args: &[String],
    prepared_args: &gui_args::GuiArguments,
) -> Result<(), String> {
    let entry_path = launch.gui_entrypoint(gui_entry)?;
    let runtime = launch.manifest().runtime;
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
    let app_data_dir = home.join(".local/share/yuos/apps").join(launch.app_id());
    let _ = std::fs::create_dir_all(&app_data_dir);
    let owner_theme = home.join(".config/cosmic/com.yuos.Theme.Mode/v1/is_dark");
    if let Ok(is_dark) = std::fs::read_to_string(&owner_theme) {
        let target_theme = app_data_dir.join(".config/cosmic/com.yuos.Theme.Mode/v1/is_dark");
        if let Some(parent) = target_theme.parent() {
            let _ = std::fs::create_dir_all(parent);
            let _ = std::fs::write(&target_theme, is_dark);
        }
    }
    let (program, mut argv) = if matches!(runtime, Runtime::Python) {
        let data = crate::paths::user_data_dir();
        let apps = launch
            .dir()
            .parent()
            .ok_or("GUI package has no parent directory")?;
        let wrapper = super::python_wrapper(
            &entry_path,
            selector,
            args,
            data.to_str().ok_or("GUI data directory is not UTF-8")?,
            apps.to_str().ok_or("GUI package parent is not UTF-8")?,
        )?;
        (
            super::interpreter_path("python3")?,
            vec!["-c".to_string(), wrapper],
        )
    } else {
        super::session_program(runtime, &entry_path)?
    };
    argv.extend(prepared_args.entry_argv.iter().cloned());
    let mut cmd = std::process::Command::new(&program);
    cmd.args(&argv)
        .env("YUOS_PERMS_MODE", "permissive")
        .env("YUOS_APP_ID", launch.app_id())
        .env("YUOS_APP_GUI", "1")
        .env("YUOS_APP_OPTIONAL_NEEDS_UNGRANTED_JSON", "[]")
        .env("YUOS_COMMAND", selector)
        .env("YUOS_ARGS_JSON", &prepared_args.user_args_json)
        .env("YUOS_SESSION", format!("host-{}", launch.app_id()))
        .env("YUOS_DATA_DIR", &app_data_dir)
        .env("YUOS_OWNER_HOME", &home)
        .env("YUOS_USER_CONFIG_DIR", home.join(".config/yuos"))
        .env("YUOS_CREDENTIALS_DIR", home.join(".local/share/yuos/credentials"))
        .env("YUOS_APP_MANIFEST", manifest_path(launch));
    if let Some(language) = app_language(launch.app_id()) {
        cmd.env("LANGUAGE", language);
    }
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        if let Ok(runtime) = std::env::var("XDG_RUNTIME_DIR") {
            cmd.env("DBUS_SESSION_BUS_ADDRESS", format!("unix:path={runtime}/bus"));
        }
    }
    let resources_dir = launch.dir().join("resources");
    if resources_dir.is_dir() {
        cmd.env("YUOS_APP_RESOURCE_DIR", &resources_dir);
        let share_dir = resources_dir.join("usr/share");
        if share_dir.is_dir() {
            let existing = std::env::var("XDG_DATA_DIRS")
                .unwrap_or_else(|_| "/usr/local/share:/usr/share".to_string());
            cmd.env("XDG_DATA_DIRS", format!("{}:{existing}", share_dir.display()));
        }
    }
    let status = cmd
        .status()
        .map_err(|error| format!("spawn host GUI `{}`: {error}", launch.app_id()))?;
    if !status.success() {
        return Err(format!(
            "GUI `{}` exited without success ({:?})",
            launch.app_id(),
            status.code()
        ));
    }
    Ok(())
}

pub(crate) fn launch_system_desktop() -> Result<(), String> {
    #[cfg(target_os = "linux")]
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        && std::env::var_os("HOME").is_some_and(|h| Path::new(&h).starts_with("/home/"))
    {
        let app = crate::yuosd::app_sessions::installed_system_desktop()?;
        let launch = AppLaunch::new(std::sync::Arc::clone(app.require_verified()?))?;
        let prepared = gui_args::prepare(launch.manifest().runtime, "--gui", &[])?;
        return launch_host_official(&launch, None, "--gui", &[], &prepared);
    }
    if !super::use_yuosd_app_session_backend()? {
        return Err("system desktop requires Root GUI custody".into());
    }
    let presentation = read_presentation()?;
    let session = super::AppIdentitySession::for_system_desktop()?;
    run_session(session, &[], presentation, "desktop-shell", None)
}

/// `app.json` as the App sees it; the SDK finds the App's `locales/` beside it.
fn manifest_path(launch: &AppLaunch) -> std::path::PathBuf {
    launch.dir().join(launch.package().manifest_path())
}

fn read_presentation() -> Result<Presentation, String> {
    use crate::yuosd::gui::inputs::PresentationKey;

    let mut presentation = Presentation::new();
    for key in PresentationKey::ALL {
        match std::env::var(key.as_str()) {
            Ok(value) => {
                key.validate_value(&value)
                    .map_err(|error| format!("invalid GUI presentation value: {error}"))?;
                let value = crate::yuosd::wire::bounded::Text::parse(&value)
                    .map_err(|error| format!("invalid GUI presentation value: {error}"))?;
                presentation.insert(key, value);
            }
            Err(std::env::VarError::NotPresent) => {}
            Err(std::env::VarError::NotUnicode(_)) => {
                return Err("GUI presentation must be UTF-8".to_string())
            }
        }
    }
    Ok(presentation)
}

fn run_session(
    mut session: super::AppIdentitySession,
    args: &[String],
    presentation: Presentation,
    app_id: &str,
    data_dir: Option<&str>,
) -> Result<(), String> {
    use crate::yuosd::gui::inputs::{LaunchReply, StopReply, WaitReply};
    use std::io::Write;

    let result = (|| {
        let expected = session
            .gui_data_dir
            .as_ref()
            .ok_or("OS broker did not bind a GUI data directory")?;
        if data_dir.is_some_and(|data_dir| Path::new(data_dir) != expected) {
            return Err("GUI data directory differs from the OS owner binding; caller-owned path overrides are not supported".to_string());
        }
        let super::AppSessionBackend::Yuosd { handle, .. } = &session.backend else {
            return Err("GUI launch has no authenticated Root registration".to_string());
        };
        let parameters = serde_json::json!({
            "session_id": session.id(), "handle": handle, "args": args, "presentation": presentation,
        });
        let deadline = std::time::Instant::now() + super::gui_approval_wait(app_id);
        let mut waited = std::collections::BTreeSet::new();
        let started = loop {
            match super::yuosd_request(super::YuosdCommand::AppGuiLaunch, parameters.clone()) {
                Ok(started) => break started,
                Err(error) => {
                    let ids = super::approval_requests(&error);
                    if ids.is_empty() || !waited.insert(ids.clone()) {
                        return Err(String::from(error));
                    }
                    super::wait_for_approvals_until(&ids, deadline)
                        .map_err(|context| String::from(error.with_context(&context)))?;
                }
            }
        };
        let started: LaunchReply = serde_json::from_value(started)
            .map_err(|error| format!("invalid GUI launch response: {error}"))?;
        if !started.started {
            return Err("Root GUI launch was not acknowledged".to_string());
        }
        loop {
            let response = super::yuosd_request(
                super::YuosdCommand::AppGuiWait,
                serde_json::json!({ "session_id": session.id() }),
            )
            .map_err(String::from)?;
            let response: WaitReply = serde_json::from_value(response)
                .map_err(|error| format!("invalid GUI lifecycle response: {error}"))?;
            if response.finished {
                let outcome = response
                    .outcome
                    .ok_or("GUI completion omitted its checked outcome")?;
                session.gui_retired = true;
                std::io::stdout()
                    .write_all(outcome.stdout.text.as_bytes())
                    .map_err(|error| format!("write GUI output: {error}"))?;
                std::io::stderr()
                    .write_all(outcome.stderr.text.as_bytes())
                    .map_err(|error| format!("write GUI diagnostics: {error}"))?;
                if outcome.stdout.truncated || outcome.stderr.truncated {
                    eprintln!("GUI diagnostics retained only the last 64 KiB per stream");
                }
                if let Some(error) = outcome.error {
                    return Err(error);
                }
                if outcome.exit_code != Some(0) {
                    return Err(format!(
                        "GUI `{}` exited without success ({:?})",
                        app_id,
                        outcome.exit_code
                    ));
                }
                return Ok(());
            }
            if response.retiring == Some(true) {
                if let Some(error) = response.retirement_error {
                    return Err(format!("GUI retirement is incomplete: {error}"));
                }
            }
        }
    })();
    if !session.gui_retired {
        let cleanup = super::yuosd_request(
            super::YuosdCommand::AppGuiStop,
            serde_json::json!({ "session_id": session.id() }),
        )
        .map_err(String::from)
        .and_then(|value| {
            serde_json::from_value::<StopReply>(value)
                .map_err(|error| format!("invalid GUI retirement response: {error}"))
        })
        .and_then(|reply| {
            if reply.retired {
                Ok(())
            } else {
                Err("GUI retirement was not confirmed".to_string())
            }
        });
        match cleanup {
            Ok(()) => session.gui_retired = true,
            Err(error) => {
                return Err(format!(
                    "{}; {error}",
                    result
                        .err()
                        .unwrap_or_else(|| "GUI launch stopped".to_string())
                ))
            }
        }
    }
    result
}

pub(crate) struct PreparedPlan {
    pub launch: WorkerLaunch,
    pub binding: LaunchBindingRef,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn plan(
    launch: &AppLaunch,
    gui_entry: Option<&str>,
    selector: &str,
    args: &[String],
    presentation: &Presentation,
    session: &str,
    caps: &CapSet,
    instance: InstanceId,
    display: &Path,
    owner_public_egress: bool,
) -> Result<PreparedPlan, String> {
    let manifest = launch.manifest();
    let selected = manifest.gui_entry(gui_entry)?;
    if selected.exec != selector {
        return Err("GUI selector differs from the registered manifest entry".into());
    }
    let runtime = manifest.runtime;
    let arguments = gui_args::prepare(runtime, selector, args)?;
    let entry_path = launch.gui_entrypoint(gui_entry)?;
    let entry = selected.entry.to_string();
    let binding = launch.bind(std::slice::from_ref(&entry))?;
    let data = crate::paths::user_data_dir();
    let apps = launch
        .dir()
        .parent()
        .ok_or("GUI package has no parent directory")?;
    let data = data.to_str().ok_or("GUI data directory is not UTF-8")?;
    let apps = apps.to_str().ok_or("GUI package parent is not UTF-8")?;
    let (program, mut argv) = if matches!(runtime, Runtime::Python) {
        let wrapper = super::python_wrapper(&entry_path, selector, args, data, apps)?;
        (
            super::interpreter_path("python3")?,
            vec!["-c".to_string(), wrapper],
        )
    } else {
        super::session_program(runtime, &entry_path)?
    };
    argv.extend(arguments.entry_argv);
    let app_runner = super::app_runner_path();
    let runner = app_runner.with_file_name("yuos-gui-runner");
    for executable in [&runner, &app_runner] {
        yuos_display_registry::protected_executable(
            executable.to_str().ok_or("GUI runner path is not UTF-8")?,
        )
        .map_err(|error| error.to_string())?;
    }
    let mut gated = vec![
        "--launch-gate".to_string(),
        Epoch(instance.0).label(),
        "--".to_string(),
        program
            .to_str()
            .ok_or("GUI program path is not UTF-8")?
            .to_string(),
    ];
    gated.extend(argv);
    let panel = selected.panel_applet;
    let mut environment = BTreeMap::from([
        ("YUOS_APP_GUI".to_string(), "1".to_string()),
        ("YUOS_COMMAND".to_string(), selector.to_string()),
        ("YUOS_ARGS_JSON".to_string(), arguments.user_args_json),
        (
            "YUOS_APP_MANIFEST".to_string(),
            manifest_path(launch).to_string_lossy().into_owned(),
        ),
    ]);
    for (key, value) in presentation {
        if panel || !key.is_panel() {
            environment.insert(key.as_str().to_string(), value.as_str().to_string());
        }
    }
    let mut policy = crate::worker::derive::gui_operation(
        crate::worker::derive::AppOperationInput {
            app_id: launch.app_id(),
            app_dir: launch.dir(),
            operation: selector,
            program: runner,
            argv: gated,
            caps,
            session_id: session,
            data_dir: data,
            apps_dir: apps,
            extra_env: environment,
            stdio: StdioPlan::Captured,
            desktop: false,
            package_identity: binding.dir_identity(),
            pinned_entries: binding.entries(),
            developer: binding.is_developer(),
        },
        display,
        &program,
        owner_public_egress,
    )?;
    if !presentation.contains_key(&crate::yuosd::gui::inputs::PresentationKey::LocaleAll) {
        policy.env.remove("LC_ALL");
    }
    policy
        .mounts
        .extend(crate::worker::derive::program_mount(&app_runner));
    Ok(PreparedPlan {
        launch: WorkerLaunch::new(policy),
        binding,
    })
}
