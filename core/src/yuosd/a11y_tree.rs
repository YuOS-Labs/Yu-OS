//! AT-SPI reader and actor for one approved desktop window.
//!
//! Root runs `yuosd --a11y-helper` as the window owner; the helper re-checks the
//! element's process, role and name before every read or action.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedObjectPath;

const ACCESSIBLE: &str = "org.a11y.atspi.Accessible";
const COMPONENT: &str = "org.a11y.atspi.Component";
const REGISTRY: &str = "org.a11y.atspi.Registry";
const ROOT: &str = "/org/a11y/atspi/accessible/root";
const MAX_NODES: usize = 400;
const MAX_DEPTH: usize = 40;
const NAME_LIMIT: usize = 120;
const TEXT_LIMIT: usize = 20_000;
const HELPER_TIMEOUT: Duration = Duration::from_secs(10);

const STATES: &[(u32, &str)] = &[
    (1, "active"),
    (4, "checked"),
    (5, "collapsed"),
    (7, "editable"),
    (9, "expandable"),
    (10, "expanded"),
    (12, "focused"),
    (23, "selected"),
    (32, "indeterminate"),
    (33, "required"),
];
const ENABLED: u32 = 8;
const SENSITIVE: u32 = 24;
const SHOWING: u32 = 25;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Element {
    pub bus: String,
    pub path: String,
    pub role: String,
    pub name: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Node {
    pub depth: usize,
    pub element: Element,
    pub states: Vec<String>,
    pub actions: Vec<String>,
    pub editable: bool,
    pub value: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Snapshot {
        pid: i64,
        title: String,
    },
    Get {
        pid: i64,
        element: Element,
    },
    Bounds {
        pid: i64,
        root: Element,
        element: Element,
    },
    Act {
        pid: i64,
        element: Element,
        action: String,
        #[serde(default)]
        text: Option<String>,
    },
}

/// Root side: run one helper request as the window owner.
pub async fn run(uid: u32, request: &Request) -> Result<Value, String> {
    let (gid, home) = passwd(uid)?;
    let request = serde_json::to_string(request).map_err(|error| error.to_string())?;
    let runtime_dir = format!("/run/user/{uid}");
    let bus_address = format!("unix:path={runtime_dir}/bus");
    let mut cmd = tokio::process::Command::new("/proc/self/exe");
    cmd.args(["--a11y-helper", &request])
        .env_clear()
        .env("HOME", &home)
        .env("XDG_RUNTIME_DIR", &runtime_dir)
        .env("DBUS_SESSION_BUS_ADDRESS", &bus_address)
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .stdin( std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .uid(uid)
        .gid(gid);
    let output = tokio::time::timeout(HELPER_TIMEOUT, cmd.output())
        .await
        .map_err(|_| "accessibility helper timed out".to_string())?
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().chars().take(400).collect());
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|_| "The accessibility helper returned invalid data".into())
}

/// User side: the hidden `--a11y-helper` entry point.
pub fn helper(args: &[String]) -> Result<Value, String> {
    if unsafe { libc::geteuid() } == 0 {
        return Err("The accessibility helper must run as the window owner".into());
    }
    if unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) } != 0 {
        return Err("Could not harden the accessibility helper".into());
    }
    let request: Request = serde_json::from_str(args.first().ok_or("Missing request")?)
        .map_err(|_| "Invalid accessibility request")?;
    let bus = a11y_bus()?;
    match request {
        Request::Snapshot { pid, title } => snapshot(&bus, pid, &title),
        Request::Get { pid, element } => get(&bus, pid, &element),
        Request::Bounds { pid, root, element } => bounds(&bus, pid, &root, &element),
        Request::Act {
            pid,
            element,
            action,
            text,
        } => act(&bus, pid, &element, &action, text.as_deref()),
    }
}

fn a11y_bus() -> Result<Connection, String> {
    let session = Connection::session().map_err(|error| format!("session bus: {error}"))?;
    let address: String = Proxy::new(&session, "org.a11y.Bus", "/org/a11y/bus", "org.a11y.Bus")
        .and_then(|proxy| proxy.call("GetAddress", &()))
        .map_err(|_| "The desktop accessibility bus is unavailable")?;
    zbus::blocking::connection::Builder::address(address.as_str())
        .and_then(|builder| builder.build())
        .map_err(|error| format!("accessibility bus: {error}"))
}

fn proxy<'a>(bus: &'a Connection, element: &'a Element, interface: &'a str) -> Result<Proxy<'a>, String> {
    Proxy::new(bus, element.bus.as_str(), element.path.as_str(), interface)
        .map_err(|error| format!("accessibility element: {error}"))
}

fn call<R: serde::de::DeserializeOwned + zbus::zvariant::Type>(
    bus: &Connection,
    element: &Element,
    interface: &str,
    method: &str,
    body: &(impl Serialize + zbus::zvariant::DynamicType),
) -> Result<R, String> {
    proxy(bus, element, interface)?
        .call(method, body)
        .map_err(|error| format!("{method}: {error}"))
}

fn children(bus: &Connection, element: &Element) -> Result<Vec<Element>, String> {
    let list: Vec<(String, OwnedObjectPath)> = call(bus, element, ACCESSIBLE, "GetChildren", &())?;
    Ok(list
        .into_iter()
        .map(|(bus, path)| Element {
            bus,
            path: path.as_str().into(),
            role: String::new(),
            name: String::new(),
        })
        .collect())
}

fn describe(bus: &Connection, mut element: Element) -> Result<Element, String> {
    element.role = call(bus, &element, ACCESSIBLE, "GetRoleName", &())?;
    let name = proxy(bus, &element, ACCESSIBLE)?
        .get_property::<String>("Name")
        .unwrap_or_default();
    element.name = clip(&name, NAME_LIMIT);
    Ok(element)
}

fn state(bus: &Connection, element: &Element) -> Result<u64, String> {
    let words: Vec<u32> = call(bus, element, ACCESSIBLE, "GetState", &())?;
    Ok(words
        .iter()
        .take(2)
        .enumerate()
        .fold(0, |bits, (index, word)| bits | (u64::from(*word) << (32 * index))))
}

fn interfaces(bus: &Connection, element: &Element) -> Result<Vec<String>, String> {
    call(bus, element, ACCESSIBLE, "GetInterfaces", &())
}

fn pid_of(bus: &Connection, name: &str) -> Result<i64, String> {
    let pid: u32 = Proxy::new(bus, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus")
        .and_then(|proxy| proxy.call("GetConnectionUnixProcessID", &(name,)))
        .map_err(|error| format!("accessibility process: {error}"))?;
    Ok(pid.into())
}

/// Whether the process that owns a window also owns this bus connection. A Flatpak App
/// connects through `xdg-dbus-proxy`, which runs in the App's own scope.
fn owned_by(bus: &Connection, name: &str, pid: i64) -> Result<bool, String> {
    let owner = pid_of(bus, name)?;
    Ok(owner == pid || flatpak_scope(owner).is_some_and(|scope| flatpak_scope(pid) == Some(scope)))
}

fn flatpak_scope(pid: i64) -> Option<String> {
    let cgroup = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    let scope = cgroup.trim_end().rsplit('/').next()?;
    (scope.starts_with("app-flatpak-") && scope.ends_with(".scope")).then(|| scope.to_string())
}

fn window_root(bus: &Connection, pid: i64, title: &str) -> Result<Element, String> {
    let registry = Element {
        bus: REGISTRY.into(),
        path: ROOT.into(),
        role: String::new(),
        name: String::new(),
    };
    let app = children(bus, &registry)?
        .into_iter()
        .find(|app| owned_by(bus, &app.bus, pid).unwrap_or(false))
        .ok_or("This window does not expose an accessibility tree")?;
    let frames = children(bus, &app)?
        .into_iter()
        .map(|frame| describe(bus, frame))
        .collect::<Result<Vec<_>, _>>()?;
    // The window may be in the background, so its title identifies it before the active state does.
    frames
        .iter()
        .find(|frame| !title.is_empty() && frame.name == clip(title, NAME_LIMIT))
        .or_else(|| {
            frames
                .iter()
                .find(|frame| state(bus, frame).is_ok_and(|bits| bits & (1 << 1) != 0))
        })
        .or(frames.first())
        .cloned()
        .ok_or_else(|| "This window has no accessible content".into())
}

/// Boxes of an element and its window as the App reports them, for the Agent's mouse. Toolkits
/// may be off by the paddings around an element, so `hit` says if the App finds it there.
fn bounds(bus: &Connection, pid: i64, root: &Element, element: &Element) -> Result<Value, String> {
    verify(bus, pid, element)?;
    let extents = |element: &Element| -> Result<(i32, i32, i32, i32), String> {
        call(bus, element, COMPONENT, "GetExtents", &(1_u32,))
    };
    let area = extents(element)?;
    let middle = (area.0 + area.2 / 2, area.1 + area.3 / 2);
    Ok(json!({
        "bounds": area,
        "window": extents(root)?,
        "hit": hits(bus, root, element, middle),
    }))
}

/// Asks the App what is at a point of its window, level by level.
fn hits(bus: &Connection, root: &Element, wanted: &Element, (x, y): (i32, i32)) -> bool {
    let mut path = root.path.clone();
    for _ in 0..MAX_DEPTH {
        let at = Element {
            path: path.clone(),
            ..root.clone()
        };
        let found: Result<(String, OwnedObjectPath), _> =
            call(bus, &at, COMPONENT, "GetAccessibleAtPoint", &(x, y, 1_u32));
        match found {
            Ok((_, next)) if next.as_str() != path => path = next.as_str().into(),
            _ => return false,
        }
        // The answer may be a label inside of the button.
        let mut inside = path.clone();
        for _ in 0..4 {
            if inside == wanted.path {
                return true;
            }
            let element = Element {
                path: inside,
                ..root.clone()
            };
            let parent: Option<(String, OwnedObjectPath)> = proxy(bus, &element, ACCESSIBLE)
                .ok()
                .and_then(|proxy| proxy.get_property("Parent").ok());
            let Some((_, parent)) = parent else {
                break;
            };
            inside = parent.as_str().into();
        }
    }
    false
}

fn snapshot(bus: &Connection, pid: i64, title: &str) -> Result<Value, String> {
    let root = window_root(bus, pid, title)?;
    let mut nodes = Vec::new();
    let mut stack = vec![(0, root.clone())];
    while let Some((depth, element)) = stack.pop() {
        if nodes.len() >= MAX_NODES {
            break;
        }
        let Ok(element) = describe(bus, element) else {
            continue;
        };
        let bits = state(bus, &element)?;
        if depth > 0 && bits & (1 << SHOWING) == 0 {
            continue;
        }
        let kinds = interfaces(bus, &element)?;
        let actions = if kinds.iter().any(|kind| kind == "org.a11y.atspi.Action") {
            action_names(bus, &element)?
        } else {
            Vec::new()
        };
        let editable = kinds.iter().any(|kind| kind == "org.a11y.atspi.EditableText");
        let value = kinds.iter().any(|kind| kind == "org.a11y.atspi.Value");
        let mut states: Vec<String> = STATES
            .iter()
            .filter(|(bit, _)| bits & (1 << bit) != 0)
            .map(|(_, name)| (*name).into())
            .collect();
        if bits & (1 << ENABLED) == 0 || bits & (1 << SENSITIVE) == 0 {
            states.push("disabled".into());
        }
        if depth < MAX_DEPTH {
            let next = children(bus, &element)?;
            stack.extend(next.into_iter().rev().map(|child| (depth + 1, child)));
        }
        if !element.name.is_empty() || !actions.is_empty() || editable || value {
            nodes.push(Node {
                depth,
                element,
                states,
                actions,
                editable,
                value,
            });
        }
    }
    Ok(json!({ "root": root, "nodes": nodes, "truncated": !stack.is_empty() }))
}

fn action_names(bus: &Connection, element: &Element) -> Result<Vec<String>, String> {
    let actions: Vec<(String, String, String)> =
        call(bus, element, "org.a11y.atspi.Action", "GetActions", &())?;
    Ok(actions.into_iter().map(|(name, _, _)| name).collect())
}

fn verify(bus: &Connection, pid: i64, element: &Element) -> Result<(), String> {
    let current = describe(bus, element.clone())?;
    if !owned_by(bus, &element.bus, pid)?
        || current.role != element.role
        || current.name != element.name
    {
        return Err("The element changed; take a new snapshot".into());
    }
    Ok(())
}

fn get(bus: &Connection, pid: i64, element: &Element) -> Result<Value, String> {
    verify(bus, pid, element)?;
    let kinds = interfaces(bus, element)?;
    let description = proxy(bus, element, ACCESSIBLE)?
        .get_property::<String>("Description")
        .unwrap_or_default();
    let mut value = json!({
        "role": element.role,
        "name": element.name,
        "description": clip(&description, NAME_LIMIT * 4),
    });
    if kinds.iter().any(|kind| kind == "org.a11y.atspi.Text") {
        let count: i32 = proxy(bus, element, "org.a11y.atspi.Text")?
            .get_property("CharacterCount")
            .map_err(|error| format!("CharacterCount: {error}"))?;
        let text: String = call(
            bus,
            element,
            "org.a11y.atspi.Text",
            "GetText",
            &(0_i32, count.min(TEXT_LIMIT as i32)),
        )?;
        value["text"] = json!(text);
    }
    if kinds.iter().any(|kind| kind == "org.a11y.atspi.Value") {
        let current: f64 = proxy(bus, element, "org.a11y.atspi.Value")?
            .get_property("CurrentValue")
            .map_err(|error| format!("CurrentValue: {error}"))?;
        value["value"] = json!(current);
    }
    Ok(value)
}

fn act(
    bus: &Connection,
    pid: i64,
    element: &Element,
    action: &str,
    text: Option<&str>,
) -> Result<Value, String> {
    verify(bus, pid, element)?;
    let done = match action {
        "click" | "toggle" | "expand" | "collapse" => {
            let names = action_names(bus, element)?;
            let wanted: &[&str] = match action {
                "click" => &["click", "press", "activate", "jump", "open"],
                "toggle" => &["toggle", "click", "press", "activate"],
                _ => &["expand or contract", "expand", "collapse", "activate", "click"],
            };
            let index = wanted
                .iter()
                .find_map(|want| names.iter().position(|name| name.eq_ignore_ascii_case(want)))
                .ok_or("This element has no matching action")?;
            call::<bool>(bus, element, "org.a11y.atspi.Action", "DoAction", &(index as i32,))?
        }
        "focus" => call::<bool>(bus, element, "org.a11y.atspi.Component", "GrabFocus", &())?,
        "scroll_to" => call::<bool>(bus, element, "org.a11y.atspi.Component", "ScrollTo", &(4_u32,))?,
        "set_text" => call::<bool>(
            bus,
            element,
            "org.a11y.atspi.EditableText",
            "SetTextContents",
            &(text.ok_or("set_text needs text")?,),
        )?,
        "append_text" => {
            let text = text.ok_or("append_text needs text")?;
            let count: i32 = proxy(bus, element, "org.a11y.atspi.Text")?
                .get_property("CharacterCount")
                .map_err(|error| format!("CharacterCount: {error}"))?;
            call::<bool>(
                bus,
                element,
                "org.a11y.atspi.EditableText",
                "InsertText",
                &(count, text, text.chars().count() as i32),
            )?
        }
        "set_value" => {
            let value: f64 = text
                .ok_or("set_value needs text")?
                .trim()
                .parse()
                .map_err(|_| "set_value needs a number")?;
            proxy(bus, element, "org.a11y.atspi.Value")?
                .set_property("CurrentValue", value)
                .map_err(|error| format!("CurrentValue: {error}"))?;
            true
        }
        _ => return Err("Unknown element action".into()),
    };
    if !done {
        return Err("The application refused the action".into());
    }
    Ok(json!({ "done": true }))
}

fn clip(value: &str, limit: usize) -> String {
    value
        .chars()
        .filter(|c| !c.is_control())
        .take(limit)
        .collect()
}

pub(crate) fn passwd(uid: u32) -> Result<(u32, PathBuf), String> {
    use std::ffi::CStr;
    let mut buffer = vec![0 as libc::c_char; 16 * 1024];
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut result = std::ptr::null_mut();
    let rc = unsafe { libc::getpwuid_r(uid, &mut entry, buffer.as_mut_ptr(), buffer.len(), &mut result) };
    if rc != 0 || result.is_null() || entry.pw_dir.is_null() {
        return Err(format!("passwd entry is unavailable for uid {uid}"));
    }
    let home = unsafe { CStr::from_ptr(entry.pw_dir) }
        .to_str()
        .map_err(|_| "home directory is not UTF-8")?;
    Ok((entry.pw_gid, PathBuf::from(home)))
}
