//! Root owns the window binding and the one-use observation in the task lease.
//! The system Agent holds `desktop.window` by default, so no per-window review runs.

use crate::agent::service::{Job, Store};
use crate::agent::tools::desktop_vision::{Operation, Reply};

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
mod linux {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use yuos_display_control::desktop::{
        valid_keys, valid_observation, Command, PixelRegion, MAX_RESPONSE_BYTES, MAX_VISUAL_EDGE,
        MAX_WINDOW_EDGE, VISUAL_FRAME_TTL_MS,
    };
    use serde::Deserialize;
    use serde_json::{json, Value};
    use std::time::{Duration, Instant};

    use super::{Job, Operation, Reply, Store};
    use crate::agent::tools::desktop_vision::{Image, REQUEST_LIMIT};
    use crate::caps::{Cap, Scope, Verb};
    use crate::yuosd::a11y_tree::{self, Element, Node};
    use crate::yuosd::desktop::{parse_window_identifier, window_snapshot};
    use yuos_display_registry::registry::GuiControl;

    const NATIVE_TIMEOUT: Duration = Duration::from_secs(2);
    const CURSOR_GLIDE_MS: u64 = 160;
    const USER_TAKEOVER_MSG: &str =
        "User took control of the desktop; stop visual automation and ask the user how to proceed";

    pub(super) struct WindowSession {
        display: GuiControl,
        request_count: u32,
        access: Option<u64>,
        observed: Option<Observation>,
        tree: Option<Tree>,
        taken_over: bool,
    }

    struct Tree {
        window: u64,
        pid: i64,
        elements: Vec<Element>,
    }

    struct Observation {
        id: String,
        window: u64,
        width: u32,
        height: u32,
        window_width: u32,
        window_height: u32,
        origin_x: u32,
        origin_y: u32,
        native_clickable: bool,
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
        clickable: bool,
    }

    impl WindowSession {
        pub(super) fn new(display: GuiControl) -> Self {
            Self {
                display,
                request_count: 0,
                access: None,
                observed: None,
                tree: None,
                taken_over: false,
            }
        }

        pub(super) async fn request(
            &mut self,
            store: &Store,
            job: &Job,
            operation: Operation,
        ) -> Result<Reply, String> {
            self.request_count += 1;
            live(store, job)?;
            if self.taken_over {
                return Err(USER_TAKEOVER_MSG.into());
            }
            if self.request_count > REQUEST_LIMIT || job.owner_uid != Some(self.display.owner_uid) {
                return Err("Desktop visual task budget or owner binding is unavailable".into());
            }
            let outcome = self.dispatch(store, job, operation).await;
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
                    Reply::Data {
                        value: json!({"windows": available}),
                    }
                }
                Operation::Observe { window, region } => {
                    let region = region.map(|region| PixelRegion {
                        x: region.x,
                        y: region.y,
                        width: region.width,
                        height: region.height,
                    });
                    if region.is_some_and(|region| !region.valid()) {
                        return Err("Use a bounded native-pixel crop of at most 640 by 640".into());
                    }
                    self.observe(store, job, window.as_deref(), region).await?
                }
                Operation::Click {
                    observation_id,
                    x,
                    y,
                } => self.click(store, job, observation_id.as_deref(), x, y).await?,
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
                Operation::Type { text, window } => {
                    self.type_text(store, job, window.as_deref(), text).await?
                }
                Operation::Focus { window } => {
                    let (epoch, native) = parse_window_identifier(&window)?;
                    if epoch != self.display.epoch {
                        return Err("The desktop window belongs to another login".into());
                    }
                    exchange(&self.display, Command::Focus { identifier: native }).await?;
                    Reply::Data {
                        value: json!({"focused": window}),
                    }
                }
            })
        }

        async fn observe(
            &mut self,
            store: &Store,
            job: &Job,
            selected: Option<&str>,
            region: Option<PixelRegion>,
        ) -> Result<Reply, String> {
            let (window, native, _) = self.ensure_access(store, job, selected).await?;
            let window = window.as_str();
            self.observed = None;
            let observation = uuid::Uuid::new_v4().simple().to_string();
            live(store, job)?;
            let frame: Frame = serde_json::from_value(
                exchange(
                    &self.display,
                    Command::VisualCapture {
                        identifier: native,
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
                "clickable": true,
            });
            record(
                store,
                job,
                json!({
                    "action": "observe", "window": window,
                    "width": frame.width, "height": frame.height, "clickable": true,
                    "bytes": bytes, "sha256": sha256,
                }),
            )?;
            self.observed = Some(Observation {
                id: observation,
                window: native,
                width: frame.width,
                height: frame.height,
                window_width: frame.window_width,
                window_height: frame.window_height,
                origin_x: frame.origin_x,
                origin_y: frame.origin_y,
                native_clickable: frame.clickable,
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
            let (window, native, target) = self.ensure_access(store, job, selected).await?;
            let pid = target["pid"]
                .as_i64()
                .filter(|pid| *pid > 0)
                .ok_or("The installed compositor does not report the window process")?;
            self.tree = None;
            record(store, job, json!({"action": "snapshot", "window": window}))?;
            live(store, job)?;
            let result =
                a11y_tree::run(self.display.owner_uid, &a11y_tree::Request::Snapshot { pid })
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
            record(
                store,
                job,
                json!({"action": "element_sent", "window": label, "operation": action}),
            )?;
            Ok(Reply::Data {
                value: json!({"done": true, "verified_effect": false, "next": "snapshot"}),
            })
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
            let (window, native, _) = self.ensure_access(store, job, selected).await?;
            record(
                store,
                job,
                json!({"action": "key_requested", "window": window, "keys": keys}),
            )?;
            live(store, job)?;
            let result = exchange(
                &self.display,
                Command::VisualKey {
                    identifier: native,
                    keys: keys.clone(),
                },
            )
            .await?;
            if result["pressed"] != true {
                return Err(
                    "The key press is unconfirmed; snapshot again and do not replay it".into(),
                );
            }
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
            let (window, native, _) = self.ensure_access(store, job, selected).await?;
            record(
                store,
                job,
                json!({"action": "type_requested", "window": window, "bytes": text.len()}),
            )?;
            live(store, job)?;
            set_owner_clipboard(&self.display, &text).await?;
            tokio::time::sleep(Duration::from_millis(30)).await;
            let result = exchange(
                &self.display,
                Command::VisualKey {
                    identifier: native,
                    keys: "ctrl+v".into(),
                },
            )
            .await?;
            if result["pressed"] != true {
                return Err("Could not paste typed text into the focused window".into());
            }
            record(
                store,
                job,
                json!({"action": "type_sent", "window": window, "bytes": text.len()}),
            )?;
            Ok(Reply::Data {
                value: json!({"typed": true, "bytes": text.len(), "verified_effect": false, "next": "observe"}),
            })
        }

        /// Resolves the foreground window and binds the session to it.
        /// If `selected` names a listed window that is not yet active, focuses it first.
        async fn ensure_access(
            &mut self,
            store: &Store,
            job: &Job,
            selected: Option<&str>,
        ) -> Result<(String, u64, Value), String> {
            let mut snapshot = window_snapshot(&self.display, false).await?;
            let already_active = snapshot["windows"].as_array().is_some_and(|windows| {
                windows.iter().any(|window| {
                    active(window) && selected.is_none_or(|id| window["identifier"] == id)
                })
            });
            if !already_active {
                if let Some(id) = selected {
                    if let Ok((epoch, native)) = parse_window_identifier(id) {
                        if epoch == self.display.epoch {
                            let _ = exchange(&self.display, Command::Focus { identifier: native }).await;
                            tokio::time::sleep(Duration::from_millis(120)).await;
                            snapshot = window_snapshot(&self.display, false).await?;
                        }
                    }
                }
            }
            let target = snapshot["windows"]
                .as_array()
                .and_then(|windows| {
                    windows.iter().find(|window| {
                        active(window) && selected.is_none_or(|id| window["identifier"] == id)
                    })
                })
                .ok_or("Bring the intended window to the foreground first")?;
            // Older compositors must never receive an unrecognized control command.
            if !has_state(target, "visual-ready") {
                return Err("The foreground window is protected or the installed compositor does not support desktop vision".into());
            }
            let window = target["identifier"]
                .as_str()
                .ok_or("Invalid foreground window")?;
            let (epoch, native) = parse_window_identifier(window)?;
            if epoch != self.display.epoch {
                return Err("The desktop window belongs to another login".into());
            }
            crate::workspaces::boundary::task_capability(job, &capability(window))?;
            if self.access != Some(native) {
                self.observed = None;
                self.tree = None;
                let app = display_app(target)?;
                record(store, job, json!({"action": "window_bound", "window": window, "app": app}))?;
                self.access = Some(native);
            }
            Ok((window.to_string(), native, target.clone()))
        }

        async fn click(
            &mut self,
            store: &Store,
            job: &Job,
            id: Option<&str>,
            x: u32,
            y: u32,
        ) -> Result<Reply, String> {
            let observed = self.observed.take().filter(|frame| {
                id.is_none_or(|wanted| valid_observation(wanted) && frame.id == wanted)
                    && frame.expires > Instant::now()
                    && x < frame.width
                    && y < frame.height
            }).ok_or("No active observation, or coordinates are outside its image bounds; call observe first")?;
            self.authorized(job, observed.window)?;
            let window = format!("{}:{}", self.display.epoch.label(), observed.window);
            store.append_stream_progress(&job.id, json!({
                "kind": "desktop_visual", "action": "click_requested", "window": window, "x": x, "y": y,
            })).map_err(|_| "Could not record the desktop click request")?;
            live(store, job)?;
            let (phys_x, phys_y) = if observed.native_clickable {
                (observed.origin_x + x, observed.origin_y + y)
            } else {
                let px = (((x as f64 + 0.5) * observed.window_width as f64)
                    / observed.width as f64)
                    .floor() as u32;
                let py = (((y as f64 + 0.5) * observed.window_height as f64)
                    / observed.height as f64)
                    .floor() as u32;
                (
                    px.min(observed.window_width.saturating_sub(1)),
                    py.min(observed.window_height.saturating_sub(1)),
                )
            };
            let direct = if observed.native_clickable {
                exchange(
                    &self.display,
                    Command::VisualClick {
                        identifier: observed.window,
                        observation: observed.id,
                        x,
                        y,
                    },
                )
                .await
            } else {
                Err("scaled_preview".into())
            };
            let result = match direct {
                Ok(val) => val,
                Err(err)
                    if !observed.native_clickable
                        || err.contains("The selected pixels changed") =>
                {
                    // Resolve full-window scaled preview (or recover from a blinking cursor
                    // elsewhere in a wide crop) with a tight 16x16 native patch at the click point.
                    let patch = 16_u32.min(observed.window_width).min(observed.window_height).max(1);
                    let crop_x = phys_x
                        .saturating_sub(patch / 2)
                        .min(observed.window_width.saturating_sub(patch));
                    let crop_y = phys_y
                        .saturating_sub(patch / 2)
                        .min(observed.window_height.saturating_sub(patch));
                    let local_obs = uuid::Uuid::new_v4().simple().to_string();
                    let _ = exchange(
                        &self.display,
                        Command::VisualCapture {
                            identifier: observed.window,
                            observation: local_obs.clone(),
                            region: Some(PixelRegion {
                                x: crop_x,
                                y: crop_y,
                                width: patch,
                                height: patch,
                            }),
                        },
                    )
                    .await?;
                    // Brief glide window so the visible cursor reaches the target and the
                    // user can move the physical mouse to cancel before the click lands.
                    tokio::time::sleep(Duration::from_millis(CURSOR_GLIDE_MS)).await;
                    live(store, job)?;
                    exchange(
                        &self.display,
                        Command::VisualClick {
                            identifier: observed.window,
                            observation: local_obs,
                            x: phys_x - crop_x,
                            y: phys_y - crop_y,
                        },
                    )
                    .await?
                }
                Err(err) => return Err(err),
            };
            if result["clicked"] != true {
                return Err(
                    "The click outcome is unconfirmed; observe again and do not replay it".into(),
                );
            }
            store.append_stream_progress(&job.id, json!({
                "kind": "desktop_visual", "action": "click_sent", "window": window, "x": x, "y": y,
            })).map_err(|_| "The click was sent, but its audit acknowledgement was lost; observe again")?;
            Ok(Reply::Data {
                value: json!({"clicked": true, "verified_effect": false, "next": "observe"}),
            })
        }

        fn authorized(&self, job: &Job, window: u64) -> Result<(), String> {
            let identifier = format!("{}:{window}", self.display.epoch.label());
            crate::workspaces::boundary::task_capability(job, &capability(&identifier))?;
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
                        !self.clickable
                            || self.origin_x != crop.x
                            || self.origin_y != crop.y
                            || self.width != crop.width
                            || self.height != crop.height
                            || crop.x + crop.width > self.window_width
                            || crop.y + crop.height > self.window_height
                    }
                    None => {
                        self.origin_x != 0
                            || self.origin_y != 0
                            || self.width > self.window_width
                            || self.height > self.window_height
                            || self.clickable
                                != (self.width == self.window_width
                                    && self.height == self.window_height)
                    }
                }
            {
                return Err("The image dimensions do not match the desktop observation".into());
            }
            let png = STANDARD
                .decode(&self.image)
                .map_err(|_| "Invalid window image encoding")?;
            if !png.starts_with(b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR")
                || png.get(16..20) != Some(&self.width.to_be_bytes())
                || png.get(20..24) != Some(&self.height.to_be_bytes())
            {
                return Err("The window image does not match its PNG dimensions".into());
            }
            Ok((png.len(), crate::crypto::sha256_hex(&png)))
        }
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
            .ok_or("The foreground window has no stable application identity")?;
        Ok(name.into())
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
