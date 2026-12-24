//! Root owns the window binding and the one-use observation in the task lease.
//! The system Agent holds `desktop.window` by default, so no per-window review runs.

use crate::agent::service::{Job, Store};
use crate::agent::tools::desktop_vision::{Operation, Reply};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Longest pause for one spoken interruption, in case the voice window never lets go.
const HOLD_LIMIT: Duration = Duration::from_secs(30);

/// Tasks the user is talking over, and when each pause ends by itself.
static HELD: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

pub(crate) fn hold(task: &str, held: bool) {
    let mut tasks = HELD.lock().unwrap_or_else(|error| error.into_inner());
    let tasks = tasks.get_or_insert_default();
    tasks.retain(|id, until| id != task && *until > Instant::now());
    if held {
        tasks.insert(task.to_owned(), Instant::now() + HOLD_LIMIT);
    }
}

fn is_held(task: &str) -> bool {
    let tasks = HELD.lock().unwrap_or_else(|error| error.into_inner());
    tasks
        .as_ref()
        .and_then(|tasks| tasks.get(task))
        .is_some_and(|until| *until > Instant::now())
}

pub(super) struct State {
    #[cfg(target_os = "linux")]
    inner: linux::WindowSession,
}

impl State {
    pub(super) fn for_job(_job: &Job, owner: u32, pid: u32) -> Option<Self> {
        #[cfg(target_os = "linux")]
        {
            let control = yuos_display_registry::registry::Registry::get()
                .and_then(|registry| registry.owner_control(owner, pid))
                .ok()?;
            Some(Self {
                inner: linux::WindowSession::new(control),
            })
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (owner, pid);
            None
        }
    }

    pub(super) async fn request(
        &mut self,
        store: &Store,
        job: &Job,
        operation: Operation,
    ) -> Reply {
        #[cfg(target_os = "linux")]
        {
            return self
                .inner
                .request(store, job, operation)
                .await
                .unwrap_or_else(|message| Reply::Refused { message });
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (store, job, operation);
            Reply::Refused {
                message: "Desktop vision requires Linux".into(),
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod canvas {
    use std::time::Duration;

    const SHELL: &str = "/usr/lib/yuos/system-desktop/bin/yuos-desktop-shell";
    const SHELL_CONFIG: &str =
        "/usr/lib/yuos/system-desktop/resources/usr/share/yuos-desktop-shell/shell.qml";

    /// Calls the owner's running Desktop Shell, which draws the canvas, as that user. The
    /// argument is an object: the Shell's command line splits one that starts with `[`.
    pub(super) async fn call(
        display: &yuos_display_registry::registry::GuiControl,
        function: &str,
        argument: &serde_json::Value,
    ) -> Result<(), String> {
        let uid = display.owner_uid;
        let (gid, home) = crate::yuosd::a11y_tree::passwd(uid)?;
        let output = tokio::process::Command::new(SHELL)
            .args(["ipc", "-p", SHELL_CONFIG, "call", "--"])
            .args(["agentCanvas", function, &argument.to_string()])
            .env_clear()
            .env("HOME", home)
            .env("XDG_RUNTIME_DIR", format!("/run/user/{uid}"))
            .env("WAYLAND_DISPLAY", &display.wayland_display)
            .env("LANG", "C.UTF-8")
            .stdin(std::process::Stdio::null())
            .kill_on_drop(true)
            .uid(uid)
            .gid(gid)
            .output();
        let output = tokio::time::timeout(Duration::from_secs(5), output)
            .await
            .map_err(|_| "The Desktop Shell did not answer")?
            .map_err(|error| error.to_string())?;
        // It also exits with success when the Shell has no such function yet.
        if output.stdout.trim_ascii() == b"ok" {
            Ok(())
        } else {
            Err("The Desktop Shell cannot draw right now".into())
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use yuos_display_control::desktop::{
        valid_keys, valid_observation, Command, MarkPlace, MouseAct, MouseButton, PixelRegion,
        PointerTarget,
        MAX_CLICKS, MAX_NOTCHES, MAX_RESPONSE_BYTES, MAX_VISUAL_EDGE, MAX_WINDOW_EDGE,
        VISUAL_FRAME_TTL_MS,
    };
    use serde::Deserialize;
    use serde_json::{json, Value};
    use std::time::{Duration, Instant};

    use super::{canvas, is_held, Job, Operation, Reply, Store};
    use crate::agent::tools::desktop_vision::{
        Button, Drawing, Image, MAX_DRAWINGS, REQUEST_LIMIT,
    };
    use crate::caps::{Cap, Scope, Verb};
    use crate::yuosd::a11y_tree::{self, Element, Node};
    use crate::yuosd::desktop::{
        parse_window_identifier, point, point_pixel, point_window, use_mouse, window_snapshot,
    };
    use yuos_display_registry::registry::GuiControl;

    const NATIVE_TIMEOUT: Duration = Duration::from_secs(2);
    /// Stands for the whole screen where a window ID is expected.
    const SCREEN: u64 = 0;
    const REVEAL_TIMEOUT: Duration = Duration::from_millis(1500);
    /// Time for an App to show what an action did.
    const RESULT_SETTLE: Duration = Duration::from_millis(300);
    const USER_TAKEOVER_MSG: &str =
        "User took control of the desktop; stop visual automation and ask the user how to proceed";

    pub(super) struct WindowSession {
        display: GuiControl,
        request_count: u32,
        access: Option<u64>,
        /// The bound window held keyboard focus, so losing it means the user moved elsewhere.
        focused: bool,
        observed: Option<Observation>,
        tree: Option<Tree>,
        taken_over: bool,
        /// The model looks at pictures, so an action answers with one of its result.
        sees: bool,
        /// The output of the last whole-screen picture; empty is the focused one.
        output: String,
        /// The windows there were at the last picture.
        windows: Vec<String>,
    }

    struct Tree {
        window: u64,
        pid: i64,
        root: Element,
        elements: Vec<Element>,
    }

    struct Observation {
        id: String,
        window: u64,
        width: u32,
        height: u32,
        expires: Instant,
    }

    #[derive(Deserialize)]
    struct Frame {
        image: String,
        width: u32,
        height: u32,
        window_width: u32,
        window_height: u32,
        origin_x: u32,
        origin_y: u32,
        #[serde(default)]
        user_x: Option<i32>,
        #[serde(default)]
        user_y: Option<i32>,
    }

    impl WindowSession {
        pub(super) fn new(display: GuiControl) -> Self {
            Self {
                display,
                request_count: 0,
                access: None,
                focused: false,
                observed: None,
                tree: None,
                taken_over: false,
                sees: false,
                output: String::new(),
                windows: Vec::new(),
            }
        }

        pub(super) async fn request(
            &mut self,
            store: &Store,
            job: &Job,
            operation: Operation,
        ) -> Result<Reply, String> {
            if !matches!(operation, Operation::Active | Operation::Reveal { .. }) {
                self.request_count += 1;
            }
            if !operation.only_looks() {
                while is_held(&job.id) {
                    live(store, job)?;
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
            }
            live(store, job)?;
            if self.taken_over {
                return Err(USER_TAKEOVER_MSG.into());
            }
            if self.request_count > REQUEST_LIMIT || job.owner_uid != Some(self.display.owner_uid) {
                return Err("Desktop visual task budget or owner binding is unavailable".into());
            }
            let changes_screen = operation.changes_screen();
            let mut outcome = self.dispatch(store, job, operation).await;
            if let (true, true, Ok(Reply::Data { value })) = (self.sees, changes_screen, &mut outcome) {
                let done = std::mem::take(value);
                outcome = Ok(self.with_result(store, job, done).await);
            }
            if let Err(err) = &outcome {
                if err.contains("User took control") {
                    self.taken_over = true;
                    self.observed = None;
                    let _ = record(store, job, json!({"action": "user_takeover"}));
                }
            }
            let outcome = outcome?;
            live(store, job)?;
            Ok(outcome)
        }

        async fn dispatch(
            &mut self,
            store: &Store,
            job: &Job,
            operation: Operation,
        ) -> Result<Reply, String> {
            Ok(match operation {
                Operation::List => {
                    let snapshot = window_snapshot(&self.display, false).await?;
                    let windows = snapshot["windows"]
                        .as_array()
                        .ok_or("Invalid window list")?;
                    let available = windows
                        .iter()
                        .take(96)
                        .map(|window| {
                            json!({
                                "window": window["identifier"],
                                "app_id": window["app_id"].as_str().unwrap_or_default().chars()
                                    .filter(|c| !c.is_control()).take(128).collect::<String>(),
                                "active": active(window),
                                "visual_ready": has_state(window, "visual-ready"),
                            })
                        })
                        .collect::<Vec<_>>();
                    let screens = snapshot["outputs"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|output| json!({"screen": output["name"], "active": output["focused"]}))
                        .collect::<Vec<_>>();
                    Reply::Data {
                        value: json!({"windows": available, "screens": screens}),
                    }
                }
                Operation::Observe {
                    window,
                    screen,
                    region,
                } => {
                    let region = region.map(|region| PixelRegion {
                        x: region.x,
                        y: region.y,
                        width: region.width,
                        height: region.height,
                    });
                    if region.is_some_and(|region| !region.valid()) {
                        return Err(format!(
                            "Use a native-pixel crop of at most {MAX_VISUAL_EDGE} by {MAX_VISUAL_EDGE}"
                        ));
                    }
                    self.observe(store, job, window.as_deref(), screen, region)
                        .await?
                }
                Operation::Click {
                    observation_id,
                    x,
                    y,
                    button,
                    count,
                } => {
                    let count = count.unwrap_or(1);
                    if !(1..=MAX_CLICKS).contains(&count) {
                        return Err(format!("Click once to {MAX_CLICKS} times"));
                    }
                    let act = MouseAct::Click {
                        button: match button {
                            Button::Left => MouseButton::Left,
                            Button::Right => MouseButton::Right,
                            Button::Middle => MouseButton::Middle,
                        },
                        count,
                    };
                    self.mouse(store, job, observation_id, (x, y), Some(act))
                        .await?
                }
                Operation::Hover {
                    observation_id,
                    x,
                    y,
                } => {
                    self.mouse(store, job, observation_id, (x, y), None)
                        .await?
                }
                Operation::Drag {
                    observation_id,
                    x,
                    y,
                    to_x,
                    to_y,
                } => {
                    let act = MouseAct::Drag { x: to_x, y: to_y };
                    self.mouse(store, job, observation_id, (x, y), Some(act))
                        .await?
                }
                Operation::Scroll {
                    observation_id,
                    x,
                    y,
                    right,
                    down,
                } => {
                    let notches = |amount: Option<i32>| {
                        amount.unwrap_or(0).clamp(-MAX_NOTCHES, MAX_NOTCHES)
                    };
                    let (right, down) = (notches(right), notches(down));
                    if (right, down) == (0, 0) {
                        return Err("Scroll needs `down` or `right` in wheel notches".into());
                    }
                    let act = MouseAct::Scroll { x: right, y: down };
                    self.mouse(store, job, observation_id, (x, y), Some(act))
                        .await?
                }
                Operation::Snapshot { window } => {
                    self.snapshot(store, job, window.as_deref()).await?
                }
                Operation::Get { element } => self.get(store, job, &element).await?,
                Operation::Act {
                    element,
                    operation,
                    text,
                } => self.act(store, job, &element, operation, text).await?,
                Operation::Press { keys, window } => {
                    self.press(store, job, window.as_deref(), keys).await?
                }
                Operation::Type {
                    text,
                    window,
                    x,
                    y,
                    then,
                } => {
                    if then.as_deref().is_some_and(|keys| !valid_keys(keys)) {
                        return Err("`then` is a key chord such as Return or ctrl+s".into());
                    }
                    if let Some(place) = x.zip(y) {
                        let click = MouseAct::Click {
                            button: MouseButton::Left,
                            count: 1,
                        };
                        self.mouse(store, job, None, place, Some(click)).await?;
                        tokio::time::sleep(Duration::from_millis(120)).await;
                    }
                    let typed = self.type_text(store, job, window.as_deref(), text).await?;
                    match then {
                        Some(keys) => {
                            tokio::time::sleep(Duration::from_millis(120)).await;
                            self.press(store, job, window.as_deref(), keys).await?
                        }
                        None => typed,
                    }
                }
                Operation::Focus { window } => {
                    let native = self.native(&window)?;
                    exchange(&self.display, Command::Focus { identifier: native }).await?;
                    point_window(&self.display, &window, PointerTarget::Title).await?;
                    Reply::Data {
                        value: json!({"focused": window}),
                    }
                }
                Operation::Close { window } => {
                    let native = self.native(&window)?;
                    self.manage(store, job, &window, PointerTarget::Close, Command::Close {
                        identifier: native,
                    })
                    .await?
                }
                Operation::Move { window, workspace } => {
                    let native = self.native(&window)?;
                    self.manage(store, job, &window, PointerTarget::Title, Command::MoveWindow {
                        identifier: native,
                        workspace,
                    })
                    .await?
                }
                Operation::Workspace { workspace } => {
                    exchange(&self.display, Command::FocusWorkspace { workspace }).await?;
                    self.reveal(None).await?
                }
                Operation::Draw { drawings } => self.draw(store, job, drawings).await?,
                Operation::Erase { name } => {
                    canvas::call(&self.display, "erase", &json!({"name": name})).await?;
                    Reply::Data {
                        value: json!({"erased": true}),
                    }
                }
                Operation::Active => Reply::Data {
                    value: json!({"window": self.active_window().await?}),
                },
                Operation::Reveal { after } => self.reveal(after).await?,
            })
        }

        fn native(&self, window: &str) -> Result<u64, String> {
            let (epoch, native) = parse_window_identifier(window)?;
            if epoch != self.display.epoch {
                return Err("The desktop window belongs to another login".into());
            }
            Ok(native)
        }

        async fn active_window(&self) -> Result<Option<String>, String> {
            let snapshot = window_snapshot(&self.display, false).await?;
            Ok(snapshot["windows"]
                .as_array()
                .and_then(|windows| windows.iter().find(|window| active(window)))
                .and_then(|window| window["identifier"].as_str())
                .map(str::to_owned))
        }

        /// Closes or moves a window after the pointer reached its title bar.
        async fn manage(
            &mut self,
            store: &Store,
            job: &Job,
            window: &str,
            target: PointerTarget,
            command: Command,
        ) -> Result<Reply, String> {
            crate::workspaces::boundary::task_capability(job, &capability(window))?;
            record(store, job, json!({"action": "window_requested", "window": window}))?;
            point_window(&self.display, window, target).await?;
            live(store, job)?;
            exchange(&self.display, command).await?;
            Ok(Reply::Data {
                value: json!({"requested": true, "verified_effect": false, "next": "list"}),
            })
        }

        /// Brings the pointer to the window an earlier step opened or raised. `after` is the
        /// window that was active before that step; a slow App is not waited for any longer.
        async fn reveal(&mut self, after: Option<String>) -> Result<Reply, String> {
            let deadline = Instant::now() + REVEAL_TIMEOUT;
            let mut window = self.active_window().await?;
            while after.is_some() && window.as_deref().unwrap_or_default() == after.as_deref().unwrap_or_default()
                && Instant::now() < deadline
            {
                tokio::time::sleep(Duration::from_millis(100)).await;
                window = self.active_window().await?;
            }
            if let Some(window) = &window {
                point_window(&self.display, window, PointerTarget::Title).await?;
            }
            Ok(Reply::Data {
                value: json!({"window": window}),
            })
        }

        /// Answers an action with a picture of what came of it: the same window, or the whole
        /// screen when that window closed or another one opened.
        async fn with_result(&mut self, store: &Store, job: &Job, mut done: Value) -> Reply {
            tokio::time::sleep(RESULT_SETTLE).await;
            let known = std::mem::take(&mut self.windows);
            let now = self.window_ids().await.unwrap_or_default();
            let here = self.access.map(|window| self.label(window));
            let whole = self.access == Some(SCREEN)
                || now.iter().any(|window| !known.contains(window))
                || here.is_some_and(|window| !now.contains(&window));
            let screen = whole.then(|| self.output.clone());
            match self.observe(store, job, None, screen, None).await {
                Ok(Reply::Frame { mut value, image }) => {
                    if let (Some(value), Some(done)) = (value.as_object_mut(), done.as_object_mut()) {
                        done.remove("next");
                        value.append(done);
                    }
                    Reply::Frame { value, image }
                }
                _ => Reply::Data { value: done },
            }
        }

        async fn window_ids(&self) -> Result<Vec<String>, String> {
            let snapshot = window_snapshot(&self.display, false).await?;
            Ok(snapshot["windows"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|window| window["identifier"].as_str().map(str::to_owned))
                .collect())
        }

        async fn observe(
            &mut self,
            store: &Store,
            job: &Job,
            selected: Option<&str>,
            screen: Option<String>,
            region: Option<PixelRegion>,
        ) -> Result<Reply, String> {
            let stays = selected.is_none() && self.access == Some(SCREEN);
            let (window, native) = if screen.is_some() || stays {
                if let Some(name) = screen {
                    self.output = if name == "active" { String::new() } else { name };
                }
                (self.look_at_screen(store, job).await?, SCREEN)
            } else {
                let (window, native, _) = self.ensure_access(store, job, selected, false).await?;
                (window, native)
            };
            let window = window.as_str();
            self.observed = None;
            let observation = uuid::Uuid::new_v4().simple().to_string();
            live(store, job)?;
            let frame: Frame = serde_json::from_value(
                exchange(
                    &self.display,
                    Command::VisualCapture {
                        identifier: native,
                        output: if native == SCREEN { self.output.clone() } else { String::new() },
                        observation: observation.clone(),
                        region,
                    },
                )
                .await?,
            )
            .map_err(|_| "The compositor returned an invalid window image")?;
            live(store, job)?;
            self.authorized(job, native)?;
            let (bytes, sha256) = frame.validate(region)?;
            let expires = Instant::now() + Duration::from_millis(VISUAL_FRAME_TTL_MS);
            let value = json!({
                "window": window,
                "observation_id": observation.clone(),
                "width": frame.width, "height": frame.height,
                "window_width": frame.window_width, "window_height": frame.window_height,
                "origin_x": frame.origin_x, "origin_y": frame.origin_y,
                "user_pointer": frame.user_x.zip(frame.user_y).filter(|(x, _)| *x >= 0),
            });
            record(
                store,
                job,
                json!({
                    "action": "observe", "window": window,
                    "width": frame.width, "height": frame.height,
                    "bytes": bytes, "sha256": sha256,
                }),
            )?;
            self.sees = true;
            self.windows = self.window_ids().await?;
            self.observed = Some(Observation {
                id: observation,
                window: native,
                width: frame.width,
                height: frame.height,
                expires,
            });
            Ok(Reply::Frame {
                value,
                image: Image(frame.image),
            })
        }

        async fn snapshot(
            &mut self,
            store: &Store,
            job: &Job,
            selected: Option<&str>,
        ) -> Result<Reply, String> {
            let (window, native, target) = self.ensure_access(store, job, selected, false).await?;
            let pid = target["pid"]
                .as_i64()
                .filter(|pid| *pid > 0)
                .ok_or("The installed compositor does not report the window process")?;
            self.tree = None;
            record(store, job, json!({"action": "snapshot", "window": window}))?;
            live(store, job)?;
            let title = target["title"].as_str().unwrap_or_default().to_owned();
            let result = a11y_tree::run(
                self.display.owner_uid,
                &a11y_tree::Request::Snapshot { pid, title },
            )
            .await?;
            self.authorized(job, native)?;
            let nodes: Vec<Node> = serde_json::from_value(result["nodes"].clone())
                .map_err(|_| "The accessibility helper returned an invalid tree")?;
            let mut lines = String::new();
            for (index, node) in nodes.iter().enumerate() {
                let mut tags = node.states.clone();
                tags.extend(node.editable.then(|| "editable-text".to_string()));
                tags.extend(node.value.then(|| "value".to_string()));
                tags.extend(node.actions.iter().take(4).map(|name| format!("action:{name}")));
                lines.push_str(&format!(
                    "{}{} {:?} @e{}{}\n",
                    "  ".repeat(node.depth),
                    node.element.role,
                    node.element.name,
                    index + 1,
                    if tags.is_empty() {
                        String::new()
                    } else {
                        format!(" [{}]", tags.join(","))
                    },
                ));
            }
            self.tree = Some(Tree {
                window: native,
                pid,
                root: serde_json::from_value(result["root"].clone())
                    .map_err(|_| "The accessibility helper returned an invalid tree")?,
                elements: nodes.into_iter().map(|node| node.element).collect(),
            });
            Ok(Reply::Data {
                value: json!({"window": window, "tree": lines, "truncated": result["truncated"]}),
            })
        }

        fn element(&self, job: &Job, reference: &str) -> Result<(u64, i64, Element), String> {
            let tree = self
                .tree
                .as_ref()
                .ok_or("Take a snapshot before using element refs")?;
            let element = reference
                .strip_prefix("@e")
                .and_then(|index| index.parse::<usize>().ok())
                .and_then(|index| index.checked_sub(1))
                .and_then(|index| tree.elements.get(index))
                .ok_or("Unknown element ref; take a new snapshot")?;
            self.authorized(job, tree.window)?;
            Ok((tree.window, tree.pid, element.clone()))
        }

        async fn get(&mut self, store: &Store, job: &Job, reference: &str) -> Result<Reply, String> {
            let (window, pid, element) = self.element(job, reference)?;
            live(store, job)?;
            let value =
                a11y_tree::run(self.display.owner_uid, &a11y_tree::Request::Get { pid, element })
                    .await?;
            self.authorized(job, window)?;
            Ok(Reply::Data { value })
        }

        async fn act(
            &mut self,
            store: &Store,
            job: &Job,
            reference: &str,
            action: String,
            text: Option<String>,
        ) -> Result<Reply, String> {
            if text.as_ref().is_some_and(|text| text.chars().count() > 4000) {
                return Err("Text is limited to 4000 characters".into());
            }
            let (window, pid, element) = self.element(job, reference)?;
            let label = format!("{}:{window}", self.display.epoch.label());
            record(
                store,
                job,
                json!({
                    "action": "element_requested", "window": label, "operation": action,
                    "role": element.role, "name": element.name,
                }),
            )?;
            live(store, job)?;
            let left = MouseButton::Left;
            let press = match action.as_str() {
                "click" | "toggle" | "set_text" | "append_text" => Some((left, 1)),
                "double_click" => Some((left, 2)),
                "right_click" => Some((MouseButton::Right, 1)),
                _ => None,
            };
            let writes = matches!(action.as_str(), "set_text" | "append_text");
            let place = self.place(window, pid, &element).await;
            let exact = place.is_some_and(|(_, exact)| exact);
            // A press goes to the middle; in a field the mouse stays clear of the text.
            let target = place.map_or(PointerTarget::Caret, |(area, _)| PointerTarget::Box {
                area,
                point: (press.is_some() && !writes)
                    .then_some((area.x + area.width / 2, area.y + area.height / 2)),
            });
            let step = point(&self.display, window, target).await?;
            live(store, job)?;

            let mut pressed = false;
            if let Some((button, count)) = press.filter(|_| exact) {
                let act = MouseAct::Click { button, count };
                match use_mouse(&self.display, window, &step, act).await {
                    Ok(()) => pressed = true,
                    Err(error) if error.contains("User took control") => return Err(error),
                    // Covered or out of reach for a mouse; the App's own action still works.
                    Err(_) => {}
                }
            }
            let mouse_only = matches!(action.as_str(), "double_click" | "right_click");
            if mouse_only && !pressed {
                return Err("The mouse cannot reach this control; observe and click it instead".into());
            }
            if !mouse_only && !(pressed && matches!(action.as_str(), "click" | "toggle")) {
                live(store, job)?;
                a11y_tree::run(
                    self.display.owner_uid,
                    &a11y_tree::Request::Act {
                        pid,
                        element,
                        action: action.clone(),
                        text,
                    },
                )
                .await?;
            }
            record(
                store,
                job,
                json!({"action": "element_sent", "window": label, "operation": action}),
            )?;
            Ok(Reply::Data {
                value: json!({"done": true, "verified_effect": false, "next": "snapshot"}),
            })
        }

        /// Where an element is in its window, and whether that is certain enough for a real press.
        async fn place(
            &self,
            window: u64,
            pid: i64,
            element: &Element,
        ) -> Option<(PixelRegion, bool)> {
            let root = self.tree.as_ref()?.root.clone();
            let request = a11y_tree::Request::Bounds {
                pid,
                root,
                element: element.clone(),
            };
            let found = a11y_tree::run(self.display.owner_uid, &request).await.ok()?;
            let [x, y, width, height]: [i64; 4] =
                serde_json::from_value(found["window"].clone()).ok()?;
            let snapshot = window_snapshot(&self.display, false).await.ok()?;
            let identifier = format!("{}:{window}", self.display.epoch.label());
            let shown = snapshot["windows"]
                .as_array()?
                .iter()
                .find(|item| item["identifier"] == identifier.as_str())?;
            let real = |side: &str| Some(shown["geometry"][0][side].as_f64()?.round() as i64);
            // The shadow an App draws around its window counts in its coordinates.
            let shadow = (width - real("width")?) / 2;
            let below = (height - real("height")?) / 2;
            let fits = (x, y) == (0, 0) && (0..=64).contains(&shadow) && shadow.abs_diff(below) <= 1;
            let area = pointer_target(&found["bounds"], if fits { shadow } else { 0 })?;
            Some((area, fits && found["hit"] == true))
        }

        async fn press(
            &mut self,
            store: &Store,
            job: &Job,
            selected: Option<&str>,
            keys: String,
        ) -> Result<Reply, String> {
            if !valid_keys(&keys) {
                return Err("Use a key chord such as Return, ctrl+s or shift+Tab".into());
            }
            let (window, native, _) = self.ensure_access(store, job, selected, true).await?;
            record(
                store,
                job,
                json!({"action": "key_requested", "window": window, "keys": keys}),
            )?;
            if native != SCREEN {
                point(&self.display, native, PointerTarget::Caret).await?;
            }
            live(store, job)?;
            exchange(
                &self.display,
                Command::VisualKey {
                    identifier: native,
                    keys: keys.clone(),
                },
            )
            .await?;
            record(
                store,
                job,
                json!({"action": "key_sent", "window": window, "keys": keys}),
            )?;
            Ok(Reply::Data {
                value: json!({"pressed": true, "verified_effect": false, "next": "snapshot"}),
            })
        }

        async fn type_text(
            &mut self,
            store: &Store,
            job: &Job,
            selected: Option<&str>,
            text: String,
        ) -> Result<Reply, String> {
            if text.is_empty() || text.len() > 4000 {
                return Err("Text must be 1 to 4000 bytes".into());
            }
            let (window, native, _) = self.ensure_access(store, job, selected, true).await?;
            record(
                store,
                job,
                json!({"action": "type_requested", "window": window, "bytes": text.len()}),
            )?;
            if native != SCREEN {
                point(&self.display, native, PointerTarget::Caret).await?;
            }
            live(store, job)?;
            set_owner_clipboard(&self.display, &text).await?;
            tokio::time::sleep(Duration::from_millis(30)).await;
            exchange(
                &self.display,
                Command::VisualKey {
                    identifier: native,
                    keys: "ctrl+v".into(),
                },
            )
            .await?;
            record(
                store,
                job,
                json!({"action": "type_sent", "window": window, "bytes": text.len()}),
            )?;
            Ok(Reply::Data {
                value: json!({"typed": true, "bytes": text.len(), "verified_effect": false, "next": "observe"}),
            })
        }

        /// Resolves the target window and binds the session to it. Without `selected` this is
        /// the bound window, or the active one for a new session; the user may be elsewhere.
        /// Only `keyboard` input needs focus, and it never takes focus back from the user.
        async fn ensure_access(
            &mut self,
            store: &Store,
            job: &Job,
            selected: Option<&str>,
            keyboard: bool,
        ) -> Result<(String, u64, Value), String> {
            if keyboard && selected.is_none() && self.access == Some(SCREEN) {
                self.authorized(job, SCREEN)?;
                return Ok((self.label(SCREEN), SCREEN, Value::Null));
            }
            let bound = self
                .access
                .filter(|window| *window != SCREEN)
                .map(|native| format!("{}:{native}", self.display.epoch.label()));
            let wanted = selected.map(str::to_owned).or_else(|| bound.clone());
            let find = |snapshot: &Value| {
                snapshot["windows"].as_array().and_then(|windows| {
                    windows
                        .iter()
                        .find(|window| match &wanted {
                            Some(id) => window["identifier"] == id.as_str(),
                            None => active(window),
                        })
                        .cloned()
                })
            };
            let usable =
                |window: &Value| has_state(window, "visual-ready") && (!keyboard || active(window));
            let snapshot = window_snapshot(&self.display, false).await?;
            current(&snapshot)?;
            let mut target = find(&snapshot)
                .ok_or("The window is unavailable; list windows and choose one")?;
            if !usable(&target) {
                if keyboard && self.focused && bound == wanted {
                    return Err("The user moved to another window, so no keys were sent; fill fields with act set_text, or ask the user".into());
                }
                let (epoch, native) =
                    parse_window_identifier(target["identifier"].as_str().unwrap_or_default())?;
                if epoch == self.display.epoch {
                    let _ = exchange(&self.display, Command::Focus { identifier: native }).await;
                    tokio::time::sleep(Duration::from_millis(120)).await;
                    target = find(&window_snapshot(&self.display, false).await?)
                        .ok_or("The window is unavailable; list windows and choose one")?;
                }
            }
            if !usable(&target) {
                return Err("The window is protected or hidden".into());
            }
            let window = target["identifier"]
                .as_str()
                .ok_or("Invalid desktop window")?;
            let (epoch, native) = parse_window_identifier(window)?;
            if epoch != self.display.epoch {
                return Err("The desktop window belongs to another login".into());
            }
            crate::workspaces::boundary::task_capability(job, &capability(window))?;
            if self.access != Some(native) {
                self.observed = None;
                self.tree = None;
                self.focused = false;
                let app = display_app(&target)?;
                record(store, job, json!({"action": "window_bound", "window": window, "app": app}))?;
                self.access = Some(native);
            }
            self.focused |= active(&target);
            Ok((window.to_string(), native, target.clone()))
        }

        /// Binds the session to the whole screen: every window, the bar, menus and the desktop.
        async fn look_at_screen(&mut self, store: &Store, job: &Job) -> Result<String, String> {
            current(&window_snapshot(&self.display, false).await?)?;
            let screen = self.label(SCREEN);
            crate::workspaces::boundary::task_capability(job, &capability(&screen))?;
            if self.access != Some(SCREEN) {
                self.tree = None;
                self.focused = false;
                record(store, job, json!({"action": "screen_bound", "window": screen}))?;
                self.access = Some(SCREEN);
            }
            Ok(screen)
        }

        fn label(&self, window: u64) -> String {
            if window == SCREEN {
                "screen".into()
            } else {
                format!("{}:{window}", self.display.epoch.label())
            }
        }

        /// Moves the mouse to a pixel of the last picture, then uses it there.
        async fn mouse(
            &mut self,
            store: &Store,
            job: &Job,
            id: Option<String>,
            (x, y): (u32, u32),
            act: Option<MouseAct>,
        ) -> Result<Reply, String> {
            let id = id.as_deref();
            let observed = self.observed.take().filter(|frame| {
                let inside = |x: u32, y: u32| x < frame.width && y < frame.height;
                id.is_none_or(|wanted| valid_observation(wanted) && frame.id == wanted)
                    && frame.expires > Instant::now()
                    && inside(x, y)
                    && !matches!(act, Some(MouseAct::Drag { x, y }) if !inside(x, y))
            }).ok_or("No active observation, or coordinates are outside its image bounds; call observe first")?;
            self.authorized(job, observed.window)?;
            let window = self.label(observed.window);
            record(
                store,
                job,
                json!({"action": "mouse_requested", "window": window, "x": x, "y": y, "act": act}),
            )?;
            live(store, job)?;
            point_pixel(&self.display, observed.window, &observed.id, (x, y)).await?;
            live(store, job)?;
            if let Some(act) = act {
                use_mouse(&self.display, observed.window, &observed.id, act).await?;
            }
            record(
                store,
                job,
                json!({"action": "mouse_sent", "window": window, "x": x, "y": y, "act": act}),
            )?;
            Ok(Reply::Data {
                value: json!({"done": true, "verified_effect": false, "next": "observe"}),
            })
        }

        /// Ties each drawing to what it is about, then hands them to the Desktop Shell. The
        /// picture stays good for the next action.
        async fn draw(
            &mut self,
            store: &Store,
            job: &Job,
            drawings: Vec<Drawing>,
        ) -> Result<Reply, String> {
            if drawings.is_empty() || drawings.len() > MAX_DRAWINGS {
                return Err(format!("Draw 1 to {MAX_DRAWINGS} things at once"));
            }
            if window_snapshot(&self.display, false).await?["agent_canvas"] != true {
                return Err("Drawing needs a new sign-in to finish the last update; tell the user".into());
            }
            let mut shown = Vec::new();
            let mut covered = 0;
            for drawing in drawings {
                drawing.validate()?;
                let (identifier, place) = if let Some(reference) = &drawing.element {
                    let (window, pid, element) = self.element(job, reference)?;
                    let (area, _) = self
                        .place(window, pid, &element)
                        .await
                        .ok_or("This element has no place on screen; use a picture and `area`")?;
                    (window, MarkPlace::Window(area))
                } else if let Some(area) = drawing.area {
                    let observed = self
                        .observed
                        .as_ref()
                        .filter(|frame| frame.expires > Instant::now())
                        .ok_or("No active picture for `area`; call observe first")?;
                    self.authorized(job, observed.window)?;
                    let area = PixelRegion {
                        x: area.x,
                        y: area.y,
                        width: area.width,
                        height: area.height,
                    };
                    let observation = observed.id.clone();
                    (observed.window, MarkPlace::Picture { observation, area })
                } else {
                    (SCREEN, MarkPlace::Output)
                };
                live(store, job)?;
                let output = drawing.screen.clone().filter(|name| name != "active");
                let mark = exchange(
                    &self.display,
                    Command::VisualMark {
                        identifier,
                        output: output.unwrap_or_default(),
                        place,
                    },
                )
                .await?;
                covered += usize::from(mark["shown"] == false);
                shown.push(json!({"drawing": drawing, "mark": mark}));
            }
            record(store, job, json!({"action": "draw", "count": shown.len()}))?;
            canvas::call(&self.display, "draw", &json!({"drawings": shown})).await?;
            Ok(Reply::Data {
                value: json!({"drawn": shown.len(), "hidden_behind_another_window": covered}),
            })
        }

        fn authorized(&self, job: &Job, window: u64) -> Result<(), String> {
            crate::workspaces::boundary::task_capability(job, &capability(&self.label(window)))?;
            if self.access != Some(window) {
                return Err("The desktop window changed; observe again".into());
            }
            Ok(())
        }
    }

    impl Frame {
        fn validate(&self, region: Option<PixelRegion>) -> Result<(usize, String), String> {
            if !(1..=MAX_VISUAL_EDGE).contains(&self.width)
                || !(1..=MAX_VISUAL_EDGE).contains(&self.height)
                || !(1..=MAX_WINDOW_EDGE).contains(&self.window_width)
                || !(1..=MAX_WINDOW_EDGE).contains(&self.window_height)
                || self.image.len() > MAX_RESPONSE_BYTES
                || match region {
                    Some(crop) => {
                        self.origin_x != crop.x
                            || self.origin_y != crop.y
                            || self.width > crop.width
                            || self.height > crop.height
                            || crop.x + crop.width > self.window_width
                            || crop.y + crop.height > self.window_height
                    }
                    None => {
                        self.origin_x != 0
                            || self.origin_y != 0
                            || self.width > self.window_width
                            || self.height > self.window_height
                    }
                }
            {
                return Err("The image dimensions do not match the desktop observation".into());
            }
            let image = STANDARD
                .decode(&self.image)
                .map_err(|_| "Invalid window image encoding")?;
            if !image.starts_with(b"\xff\xd8\xff") && !image.starts_with(b"\x89PNG\r\n") {
                return Err("The compositor returned an unknown image format".into());
            }
            Ok((image.len(), crate::crypto::sha256_hex(&image)))
        }
    }

    /// The compositor keeps running through an update until the user signs out.
    fn current(snapshot: &Value) -> Result<(), String> {
        if snapshot["agent_mouse"] == true {
            return Ok(());
        }
        Err("Desktop control needs a new sign-in to finish the last update; tell the user".into())
    }

    fn active(window: &Value) -> bool {
        has_state(window, "activated")
    }

    fn has_state(window: &Value, state: &str) -> bool {
        window["states"]
            .as_array()
            .is_some_and(|states| states.iter().any(|value| value == state))
    }

    fn display_app(target: &Value) -> Result<String, String> {
        let name = target["app_id"]
            .as_str()
            .filter(|name| {
                !name.is_empty() && name.len() <= 255 && !name.chars().any(char::is_control)
            })
            .ok_or("The window has no stable application identity")?;
        Ok(name.into())
    }

    /// Clips an AT-SPI box to the window's top-left edge; an element without a size has no pointer.
    fn pointer_target(bounds: &Value, shadow: i64) -> Option<PixelRegion> {
        let [x, y, width, height]: [i64; 4] = serde_json::from_value(bounds.clone()).ok()?;
        let edge = |start: i64, size: i64| {
            let end = (start + size).min(MAX_WINDOW_EDGE.into());
            let start = start.max(0);
            (end > start).then_some((start as u32, (end - start) as u32))
        };
        let (x, width) = edge(x - shadow, width)?;
        let (y, height) = edge(y - shadow, height)?;
        Some(PixelRegion {
            x,
            y,
            width,
            height,
        })
    }

    fn capability(window: &str) -> Cap {
        Cap::new(
            Verb::DESKTOP_WINDOW,
            Scope::name(format!("visual:{window}")),
        )
    }

    fn record(store: &Store, job: &Job, mut event: Value) -> Result<(), String> {
        event["kind"] = json!("desktop_visual");
        store
            .append_stream_progress(&job.id, event)
            .map_err(|_| "Could not record the desktop action".into())
    }

    fn live(store: &Store, job: &Job) -> Result<(), String> {
        if store
            .cancellation_requested(&job.id)
            .map_err(|_| "Could not check desktop task cancellation")?
        {
            return Err("Desktop visual task was cancelled".into());
        }
        crate::workspaces::association::check_job(job)
    }

    async fn exchange(display: &GuiControl, command: Command) -> Result<Value, String> {
        let display = display.clone();
        let deadline = Instant::now() + NATIVE_TIMEOUT;
        let result = tokio::task::spawn_blocking(move || display.desktop(command, deadline))
            .await
            .map_err(|_| "Native visual exchange failed; observe again before any new click")?
            .map_err(|error| {
                format!("Native visual exchange was not confirmed: {error}. Do not replay a click.")
            })?;
        if result["ok"] != true {
            return Err(result["error"]
                .as_str()
                .unwrap_or("Native visual action was refused")
                .into());
        }
        Ok(result)
    }

    async fn set_owner_clipboard(display: &GuiControl, text: &str) -> Result<(), String> {
        let display = display.clone();
        let bytes = text.as_bytes().to_vec();
        let payload = yuos_display_control::selection::Payload {
            entries: vec![
                yuos_display_control::selection::Entry {
                    mime: "text/plain;charset=utf-8".to_string(),
                    data: bytes.clone(),
                },
                yuos_display_control::selection::Entry {
                    mime: "text/plain".to_string(),
                    data: bytes,
                },
            ],
        };
        let deadline = Instant::now() + Duration::from_secs(2);
        let ok = tokio::task::spawn_blocking(move || display.set_selection(&payload, deadline))
            .await
            .map_err(|_| "Clipboard worker panicked".to_string())?
            .map_err(|error| format!("Could not set desktop clipboard: {error}"))?;
        if !ok {
            return Err("Compositor refused desktop clipboard update".into());
        }
        Ok(())
    }
}
