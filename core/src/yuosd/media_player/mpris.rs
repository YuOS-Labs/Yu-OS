use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use serde_json::{json, Value};
use zbus::fdo::DBusProxy;
use zbus::names::BusName;
use zbus::zvariant::OwnedValue;
use zbus::{Connection, Proxy};

use super::{remaining, MediaPlayerAction, MAX_OUTPUT};

const PREFIX: &str = "org.mpris.MediaPlayer2.com.yuos.Player.";
const OBJECT: &str = "/org/mpris/MediaPlayer2";
const INTERFACE: &str = "org.mpris.MediaPlayer2.Player";

pub(super) struct Executable {
    path: PathBuf,
    dev: u64,
    ino: u64,
}

impl Executable {
    pub(super) fn installed(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref();
        crate::provenance::fsec::require_secure_location(path, &[0])
            .map_err(|error| format!("Media Player executable is not trusted: {error}"))?;
        let meta = fs::symlink_metadata(path).map_err(|error| error.to_string())?;
        if !meta.is_file() || meta.mode() & 0o111 == 0 {
            return Err("Media Player executable must be an installed regular executable".into());
        }
        Ok(Self {
            path: path.into(),
            dev: meta.dev(),
            ino: meta.ino(),
        })
    }

    fn process(&self, uid: u32, pid: u32) -> Result<u64, String> {
        let start = crate::proc::read_start_time_ticks_pub(pid)
            .ok_or("Media Player process disappeared")?;
        let status = fs::read_to_string(format!("/proc/{pid}/status"))
            .map_err(|_| "Media Player process identity unavailable")?;
        let ids = status
            .lines()
            .find_map(|line| line.strip_prefix("Uid:"))
            .ok_or("Media Player process has no UID")?
            .split_whitespace()
            .map(str::parse::<u32>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "invalid Media Player process UID")?;
        if ids.len() != 4 || ids.iter().any(|value| *value != uid) {
            return Err("Media Player process owner mismatch".into());
        }
        let proc_exe = format!("/proc/{pid}/exe");
        let meta =
            fs::metadata(&proc_exe).map_err(|_| "Media Player process executable unavailable")?;
        if (meta.dev(), meta.ino()) != (self.dev, self.ino)
            || fs::read_link(&proc_exe).map_err(|_| "Media Player executable unavailable")?
                != self.path
            || crate::proc::read_start_time_ticks_pub(pid) != Some(start)
        {
            return Err("Media Player endpoint is not the installed native product".into());
        }
        Ok(start)
    }
}

fn select(names: impl IntoIterator<Item = String>) -> Result<(String, u32), String> {
    let candidates = names
        .into_iter()
        .filter(|name| name.starts_with(PREFIX))
        .collect::<Vec<_>>();
    let name = match candidates.as_slice() {
        [] => return Err("no native Media Player is running for this owner".into()),
        [name] => name,
        _ => {
            return Err(
                "multiple native Media Player instances are running; selection is ambiguous".into(),
            )
        }
    };
    let suffix = name
        .strip_prefix(PREFIX)
        .and_then(|value| value.strip_prefix("pid"))
        .ok_or("invalid native Media Player endpoint name")?;
    let pid = suffix
        .parse::<u32>()
        .map_err(|_| "invalid native Media Player endpoint pid")?;
    if pid == 0 || suffix != pid.to_string() {
        return Err("invalid native Media Player endpoint pid".into());
    }
    Ok((name.clone(), pid))
}

pub(super) async fn execute(
    connection: &Connection,
    uid: u32,
    executable: &Executable,
    action: MediaPlayerAction,
    deadline: u64,
    permission: impl std::future::Future<Output = Result<(), String>>,
) -> Result<Value, String> {
    remaining(deadline)?;
    let dbus = DBusProxy::new(connection)
        .await
        .map_err(|error| error.to_string())?;
    let names = dbus.list_names().await.map_err(|error| error.to_string())?;
    let (name, expected_pid) = select(names.into_iter().map(|value| value.to_string()))?;
    let name = BusName::try_from(name.as_str()).map_err(|error| error.to_string())?;
    let unique = dbus
        .get_name_owner(name.clone())
        .await
        .map_err(|_| "Media Player endpoint disappeared")?;
    let unique_name = BusName::from(unique.clone());
    let owner = dbus
        .get_connection_unix_user(unique_name.clone())
        .await
        .map_err(|error| error.to_string())?;
    let pid = dbus
        .get_connection_unix_process_id(unique_name)
        .await
        .map_err(|error| error.to_string())?;
    if owner != uid || pid != expected_pid {
        return Err("Media Player endpoint owner or pid mismatch".into());
    }
    let start = executable.process(uid, pid)?;
    let root = Proxy::new(
        connection,
        unique.as_str(),
        OBJECT,
        "org.mpris.MediaPlayer2",
    )
    .await
    .map_err(|error| error.to_string())?;
    let desktop: String = root
        .get_property("DesktopEntry")
        .await
        .map_err(|error| error.to_string())?;
    if desktop != "com.yuos.Player" {
        return Err("Media Player endpoint has the wrong desktop identity".into());
    }
    if dbus
        .get_name_owner(name)
        .await
        .map_err(|_| "Media Player endpoint disappeared")?
        != unique
        || executable.process(uid, pid)? != start
    {
        return Err("Media Player endpoint changed before dispatch".into());
    }
    remaining(deadline)?;
    permission.await?;
    remaining(deadline)?;
    // Always address the authenticated unique connection, never the mutable
    // well-known name (and never another player when that connection exits).
    let player = Proxy::new(connection, unique.as_str(), OBJECT, INTERFACE)
        .await
        .map_err(|error| error.to_string())?;
    let value = match action {
        MediaPlayerAction::Status => {
            let status: String = player
                .get_property("PlaybackStatus")
                .await
                .map_err(|error| error.to_string())?;
            let metadata: HashMap<String, OwnedValue> = player
                .get_property("Metadata")
                .await
                .map_err(|error| error.to_string())?;
            status_value(status, metadata)?
        }
        _ => {
            let method = match action {
                MediaPlayerAction::Play => "Play",
                MediaPlayerAction::Pause => "Pause",
                MediaPlayerAction::Stop => "Stop",
                MediaPlayerAction::Next => "Next",
                MediaPlayerAction::Previous => "Previous",
                MediaPlayerAction::Toggle => "PlayPause",
                MediaPlayerAction::Status => unreachable!(),
            };
            player
                .call::<_, _, ()>(method, &())
                .await
                .map_err(|error| format!("Media Player {method}: {error}"))?;
            json!({"ok": true})
        }
    };
    if value.to_string().len() > MAX_OUTPUT {
        return Err("Media Player metadata exceeds the limit".into());
    }
    Ok(value)
}

fn status_value(
    status: String,
    mut metadata: HashMap<String, OwnedValue>,
) -> Result<Value, String> {
    if !matches!(status.as_str(), "Playing" | "Paused" | "Stopped") {
        return Err("invalid native Media Player playback status".into());
    }
    fn text(
        metadata: &mut HashMap<String, OwnedValue>,
        name: &str,
    ) -> Result<Option<String>, String> {
        metadata
            .remove(name)
            .map(String::try_from)
            .transpose()
            .map_err(|_| format!("invalid Media Player {name} metadata"))
    }
    Ok(json!({
        "status": status,
        "title": text(&mut metadata, "xesam:title")?,
        "album": text(&mut metadata, "xesam:album")?,
        "url": text(&mut metadata, "xesam:url")?,
        "artist": metadata.remove("xesam:artist").map(Vec::<String>::try_from).transpose()
            .map_err(|_| "invalid Media Player artist metadata")?.unwrap_or_default(),
        "length_micros": metadata.remove("mpris:length").map(i64::try_from).transpose()
            .map_err(|_| "invalid Media Player length metadata")?,
    }))
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/yuosd/media_player/mpris.rs"
    ));
}
