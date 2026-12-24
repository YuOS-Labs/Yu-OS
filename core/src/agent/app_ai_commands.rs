use serde_json::{json, Value};

/// `yu agent budget` — inspect per-app AI spend.
///
/// Subcommands:
///   show <app>          Current period usage.
///   reset <app>         Clear per-App committed usage, not the owner total.
///   history <app>       List past periods.
///
/// The system agent's usage is rolled up under the pseudo-app id
/// `system.agent`.
pub(super) fn budget_cmd(args: &[String]) -> Result<Value, String> {
    use crate::ai::{budget, user_budget};

    let sub = args.first().map(String::as_str).unwrap_or("");
    match sub {
        "show" => {
            let app = args
                .get(1)
                .ok_or_else(|| "usage: yu agent budget show <app>".to_string())?;
            let store = budget::Store::open()?;
            let snap = store.current(app).map_err(|e| e.to_string())?;
            Ok(json!({
                "app": app,
                "period": snap.period,
                "units_used": snap.units_used,
            }))
        }
        "reset" => {
            let app = args
                .get(1)
                .ok_or_else(|| "usage: yu agent budget reset <app>".to_string())?;
            budget::Store::open()?.reset(app).map_err(|e| e.to_string())?;
            Ok(json!({"app": app, "reset": true}))
        }
        "history" => {
            let app = args
                .get(1)
                .ok_or_else(|| "usage: yu agent budget history <app>".to_string())?;
            let store = budget::Store::open()?;
            let rows = store.history(app).map_err(|e| e.to_string())?;
            Ok(json!({"app": app, "history": rows}))
        }
        "user" => {
            // `yu agent budget user <show|path>` — inspect the per-user
            // aggregate cap. Writes go through the system Settings window,
            // not the CLI; this is read-only.
            let user_sub = args.get(1).map(String::as_str).unwrap_or("show");
            match user_sub {
                "show" | "" => {
                    let status = user_budget::status()?;
                    let cap = status.monthly_units;
                    let used = status.units_used;
                    let available = if cap == 0 {
                        None
                    } else if used >= cap {
                        Some(0u64)
                    } else {
                        Some(cap - used)
                    };
                    Ok(json!({
                        "scope": "user",
                        "path": user_budget::config_path().display().to_string(),
                        "period": status.period,
                        "units_used": used,
                        "units_cap": cap,
                        "unlimited": cap == 0,
                        "units_available": available,
                    }))
                }
                "path" => Ok(json!({
                    "scope": "user",
                    "path": user_budget::config_path().display().to_string(),
                })),
                other => Err(format!(
                    "unknown subcommand: yu agent budget user {other}. try: show | path"
                )),
            }
        }
        _ => Err("usage: yu agent budget <show|reset|history> <app>  |  \
             yu agent budget user <show|path>"
            .to_string()),
    }
}

/// `yu agent override <show|path> <app>` — read-only inspection of the
/// owner's AI limit for one App at `$HOME/.config/yuos/apps/<app>.json`.
pub(super) fn override_cmd(args: &[String]) -> Result<Value, String> {
    use crate::ai::overrides;

    let sub = args.first().map(String::as_str).unwrap_or("");
    match sub {
        "show" => {
            let app = args
                .get(1)
                .ok_or_else(|| "usage: yu agent override show <app>".to_string())?;
            let ovr = overrides::load(app)?;
            Ok(json!({
                "app": app,
                "path": overrides::override_path(app).display().to_string(),
                "present": ovr.is_some(),
                "override": ovr,
            }))
        }
        "path" => {
            let app = args
                .get(1)
                .ok_or_else(|| "usage: yu agent override path <app>".to_string())?;
            Ok(json!({
                "app": app,
                "path": overrides::override_path(app).display().to_string(),
            }))
        }
        _ => Err("usage: yu agent override <show|path> <app>".to_string()),
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/agent/app_ai_commands.rs"
    ));
}
