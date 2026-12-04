//! Native counterparts of the Agent Web pages: Apps, System Events,
//! Inbox, Approvals and Settings.

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use cosmic::app::Task;
use cosmic::iced::{Alignment, Background, Border, Color, Font, Length, Shadow, Vector};
use cosmic::widget::{Column, Row, button, container, scrollable, text};
use cosmic::{Element, Theme, theme, widget};
use serde_json::{Value, json};

use crate::bridge::{self, BridgeEndpoint};
use crate::icons::{self, lucide};
use crate::styles::{self, Btn};
use crate::views::{colored, medium, muted, semibold};
use crate::{Message as AppMessage, Page};

const MODALITIES: [(&str, &str); 5] = [
    ("text", "Text"),
    ("embed", "Embeddings"),
    ("tts", "Text → speech"),
    ("stt", "Speech → text"),
    ("imagegen", "Image gen"),
];

#[derive(Debug, Clone)]
pub enum Message {
    Apps(Result<Value, String>),
    OpenApp(String),
    RefreshEvents,
    Events(Result<Value, String>),
    ToggleEvent(usize),
    Inbox(Result<Value, String>),
    UnreadOnly(bool),
    Notify(&'static str, Option<String>),
    Notified(Result<Value, String>),
    ToggleNotice(String),
    HoverNotice(Option<String>),
    NoticeMenu(Option<String>),
    RecentApprovals(bool),
    Approvals(Result<Value, String>),
    ToggleApproval(String),
    Authorize,
    Deny(String),
    Denied(Result<Value, String>),
    SettingsTab(&'static str),
    Setup(Result<(Value, Value), String>),
    OpenSelect(Option<&'static str>),
    Provider(String),
    Models(Result<Value, String>),
    Model(String),
    ApiKey(String),
    Extra(String, String),
    Apply(bool),
    Applied(bool, Result<Value, String>),
    Verify,
    Verified(Result<Value, String>),
    Reset,
    ResetDone(Result<Value, String>),
    OAuthStart,
    OAuthStarted(Result<Value, String>),
    OAuthPolled(Result<Value, String>),
    OAuthModels(Result<Value, String>),
    OAuthApplied(String, Result<Value, String>),
}

#[derive(Default)]
struct Settings {
    tab: &'static str,
    status: Option<Value>,
    providers: Vec<Value>,
    provider: String,
    model: String,
    models: Vec<String>,
    api_key: String,
    extras: BTreeMap<String, String>,
    msg: Option<(bool, String)>,
    busy: bool,
    loading: bool,
    select: Option<&'static str>,
    device: Option<Value>,
    oauth_signed_in: bool,
}

#[derive(Default)]
pub struct Pages {
    apps: Option<Result<Vec<Value>, String>>,
    events: Option<Result<Vec<Value>, String>>,
    open_events: HashSet<usize>,
    inbox: Option<Result<Value, String>>,
    unread_only: bool,
    toggled_notices: HashSet<String>,
    notice_menu: Option<String>,
    hovered_notice: Option<String>,
    inbox_feedback: Option<String>,
    recent: bool,
    approvals: Option<Result<Vec<Value>, String>>,
    open_approvals: HashSet<String>,
    approval_msg: Option<String>,
    settings: Settings,
}

fn task<T: Send + 'static>(
    future: impl std::future::Future<Output = anyhow::Result<T>> + Send + 'static,
    map: impl Fn(Result<T, String>) -> Message + Send + 'static,
) -> Task<AppMessage> {
    Task::perform(async move { future.await.map_err(|e| format!("{e:#}")) }, move |r| {
        cosmic::Action::App(AppMessage::Pages(map(r)))
    })
}

fn system(
    endpoint: Option<BridgeEndpoint>,
    command: &'static str,
    body: Value,
    map: impl Fn(Result<Value, String>) -> Message + Send + 'static,
) -> Task<AppMessage> {
    match endpoint {
        Some(endpoint) => task(bridge::system_request(endpoint, command, body), map),
        None => Task::none(),
    }
}

async fn setup(args: Vec<String>) -> anyhow::Result<Value> {
    let output = tokio::process::Command::new("yu")
        // Model setup uses the owner's data directory, not the launching App's.
        .env_remove("YUOS_DATA_DIR")
        .args(["--json", "agent", "setup"])
        .args(&args)
        .output()
        .await?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let value = serde_json::from_str::<Value>(stdout.trim())
        .or_else(|_| serde_json::from_str::<Value>(stderr.trim()));
    match value {
        Ok(value) if output.status.success() => Ok(value),
        Ok(value) => Err(anyhow::anyhow!(error_text(&value))),
        Err(_) if output.status.success() => Ok(Value::Null),
        Err(_) => Err(anyhow::anyhow!("{}", stderr.trim())),
    }
}

fn setup_task(args: Vec<String>, map: impl Fn(Result<Value, String>) -> Message + Send + 'static) -> Task<AppMessage> {
    task(setup(args), map)
}

fn error_text(value: &Value) -> String {
    for key in ["error", "message", "details"] {
        if let Some(text) = value.get(key).and_then(Value::as_str) {
            return text.to_string();
        }
    }
    value.to_string()
}

fn str_of<'a>(value: &'a Value, keys: &[&str]) -> &'a str {
    keys.iter().find_map(|k| value.get(*k).and_then(Value::as_str).filter(|s| !s.is_empty())).unwrap_or("")
}

fn list(value: &Value, key: &str) -> Vec<Value> {
    value.get(key).and_then(Value::as_array).cloned().unwrap_or_default()
}

fn provider_id(p: &Value) -> String {
    str_of(p, &["id", "key", "name", "label"]).to_string()
}

fn provider_label(p: &Value) -> String {
    let id = provider_id(p);
    if id == "copilot" {
        return "GitHub Copilot".into();
    }
    let label = str_of(p, &["label", "display", "name"]);
    if label.is_empty() { id } else { label.to_string() }
}

fn is_oauth(p: Option<&Value>) -> bool {
    p.and_then(|p| p.get("auth_kind")).and_then(Value::as_str) == Some("oauth_device")
}

fn uses_api_key(p: Option<&Value>) -> bool {
    !is_oauth(p)
        && p.and_then(|p| p.get("needs_credential"))
            .and_then(Value::as_bool)
            == Some(true)
}

fn model_ids(value: &Value) -> Vec<String> {
    let items = value.as_array().cloned().unwrap_or_else(|| list(value, "models"));
    items
        .iter()
        .filter_map(|m| m.as_str().map(str::to_string).or_else(|| {
            let id = str_of(m, &["id", "name"]);
            (!id.is_empty()).then(|| id.to_string())
        }))
        .collect()
}

fn extract_providers(value: &Value) -> Vec<Value> {
    if let Some(items) = value.as_array() {
        return items.clone();
    }
    if let Some(items) = value.get("providers").and_then(Value::as_array) {
        return items.clone();
    }
    value
        .as_object()
        .map(|map| {
            map.iter()
                .map(|(k, v)| {
                    let mut v = v.clone();
                    if let Some(o) = v.as_object_mut() {
                        o.entry("id").or_insert_with(|| json!(k));
                    }
                    v
                })
                .collect()
        })
        .unwrap_or_default()
}

// ---------- colours ----------

fn emerald(dark: bool) -> Color {
    if dark { Color::from_rgb8(0x34, 0xd3, 0x99) } else { Color::from_rgb8(0x05, 0x96, 0x69) }
}
fn amber(dark: bool) -> Color {
    if dark { Color::from_rgb8(0xfb, 0xbf, 0x24) } else { Color::from_rgb8(0xd9, 0x77, 0x06) }
}
const EMERALD_500: Color = Color { r: 0x10 as f32 / 255.0, g: 0xb9 as f32 / 255.0, b: 0x81 as f32 / 255.0, a: 1.0 };
const AMBER_500: Color = Color { r: 0xf5 as f32 / 255.0, g: 0x9e as f32 / 255.0, b: 0x0b as f32 / 255.0, a: 1.0 };
const YELLOW_500: Color = Color { r: 0xea as f32 / 255.0, g: 0xb3 as f32 / 255.0, b: 0x08 as f32 / 255.0, a: 1.0 };

pub(crate) fn boxed(fill: Option<Color>, fg: Color, border: Option<Color>, radius: f32) -> container::Style {
    container::Style {
        text_color: Some(fg),
        background: fill.map(Background::Color),
        border: Border { radius: radius.into(), width: if border.is_some() { 1.0 } else { 0.0 }, color: border.unwrap_or(Color::TRANSPARENT) },
        shadow: Shadow::default(),
        icon_color: Some(fg),
        snap: true,
    }
}

pub(crate) fn style(f: impl Fn(&styles::Palette) -> container::Style + 'static) -> theme::Container<'static> {
    theme::Container::custom(move |t: &Theme| f(&styles::palette(t)))
}

pub(crate) fn hrule<'a>() -> Element<'a, AppMessage> {
    container(widget::Space::new().height(Length::Fixed(1.0)))
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .class(theme::Container::custom(styles::rule))
        .into()
}

fn vrule<'a>() -> Element<'a, AppMessage> {
    container(widget::Space::new().width(Length::Fixed(1.0)))
        .width(Length::Fixed(1.0))
        .height(Length::Fill)
        .class(theme::Container::custom(styles::rule))
        .into()
}

fn pages(message: Message) -> Option<AppMessage> {
    Some(AppMessage::Pages(message))
}

pub(crate) fn title<'a>(label: impl Into<std::borrow::Cow<'a, str>> + 'a) -> widget::Text<'a, Theme> {
    text(label).size(20.0).font(semibold())
}

fn mono() -> Font {
    Font::MONOSPACE
}

/// `sm`-sized shadcn button (h-8, px-3, text-sm).
pub(crate) fn sm_button<'a>(icon: Option<&'static [u8]>, label: &'a str, kind: Btn, on: Option<AppMessage>) -> Element<'a, AppMessage> {
    let mut row = Row::new().spacing(6).align_y(Alignment::Center);
    if let Some(icon) = icon {
        row = row.push(lucide(icon, 14));
    }
    row = row.push(text(label).size(14.0).font(medium()));
    button::custom(container(row).center_y(Length::Fill))
        .height(Length::Fixed(32.0))
        .padding([0, 12])
        .class(styles::btn(kind))
        .on_press_maybe(on)
        .into()
}

/// Default shadcn button (h-9, px-4, text-sm).
pub(crate) fn md_button<'a>(icon: Option<&'static [u8]>, label: &'a str, kind: Btn, on: Option<AppMessage>) -> button::Button<'a, AppMessage> {
    let mut row = Row::new().spacing(8).align_y(Alignment::Center);
    if let Some(icon) = icon {
        row = row.push(lucide(icon, 16));
    }
    row = row.push(text(label).size(14.0).font(medium()));
    button::custom(container(row).center_y(Length::Fill))
        .height(Length::Fixed(36.0))
        .padding([0, 16])
        .class(styles::btn(kind))
        .on_press_maybe(on)
}

/// Web page header: `text-xl font-semibold` title, `text-xs` muted subtitle, optional right action.
pub(crate) fn page_header<'a>(heading: &'a str, subtitle: Option<&'a str>, right: Option<Element<'a, AppMessage>>) -> Element<'a, AppMessage> {
    let mut left = Column::new().push(title(heading)).width(Length::Fill);
    if let Some(subtitle) = subtitle {
        left = left.push(muted(subtitle, 12.0));
    }
    let mut row = Row::new().push(left).align_y(Alignment::Center);
    if let Some(right) = right {
        row = row.push(right);
    }
    row.into()
}

/// shadcn `Input` (h-9, px-3, text-sm).
pub(crate) fn text_field<'a>(placeholder: impl Into<String>, value: &'a str) -> widget::TextInput<'a, AppMessage> {
    widget::text_input(placeholder.into(), value).size(14.0).padding([8, 12]).style(styles::input())
}
// ---------- time formatting ----------

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

pub(crate) fn civil(ms: i64) -> (i64, u32, u32, i64) {
    let days = ms.div_euclid(86_400_000);
    let secs = ms.rem_euclid(86_400_000) / 1000;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d, secs)
}

fn relative(ms: i64) -> String {
    let delta = (crate::session::now_ms() - ms).max(0) / 1000;
    if delta < 60 {
        "Just now".into()
    } else if delta < 3600 {
        format!("{}m", delta / 60)
    } else if delta < 86_400 {
        format!("{}h", delta / 3600)
    } else {
        let (_, m, d, _) = civil(ms);
        format!("{} {d}", MONTHS[m as usize - 1])
    }
}

pub(crate) fn locale(ms: i64) -> String {
    let (y, m, d, secs) = civil(ms);
    let (h, min, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    let (h12, ampm) = match h { 0 => (12, "AM"), 1..=11 => (h, "AM"), 12 => (12, "PM"), _ => (h - 12, "PM") };
    format!("{m}/{d}/{y}, {h12}:{min:02}:{s:02} {ampm}")
}

fn parse_time(value: &Value) -> Option<i64> {
    if let Some(n) = value.as_i64() {
        return Some(if n < 100_000_000_000 { n * 1000 } else { n });
    }
    let s = value.as_str()?;
    let num = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (num(0, 4)?, num(5, 7)?, num(8, 10)?, num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(((days * 86_400) + h * 3600 + mi * 60 + se) * 1000)
}

impl Pages {
    pub fn load(&mut self, page: Page, endpoint: Option<BridgeEndpoint>) -> Task<AppMessage> {
        self.notice_menu = None;
        self.settings.select = None;
        match page {
            Page::Apps => system(endpoint, "app_store.installed", json!({}), Message::Apps),
            Page::Events => system(endpoint, "context.event.query", json!({"order": "desc", "limit": 100}), Message::Events),
            Page::Inbox => system(endpoint, "notification.list", json!({"include_dismissed": false, "limit": 100}), Message::Inbox),
            Page::Approvals => self.load_approvals(endpoint),
            Page::Settings => {
                if self.settings.tab.is_empty() {
                    self.settings.tab = "text";
                }
                self.load_settings(false)
            }
            Page::Chat => Task::none(),
        }
    }

    fn load_approvals(&self, endpoint: Option<BridgeEndpoint>) -> Task<AppMessage> {
        let command = if self.recent { "permission.recent" } else { "permission.pending" };
        system(endpoint, command, json!({"limit": 100}), Message::Approvals)
    }

    fn load_settings(&mut self, preserve: bool) -> Task<AppMessage> {
        let m = self.settings.tab;
        if m == "about" {
            return Task::none();
        }
        self.settings.loading = true;
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let (status, providers) = (args(&[m, "--status"]), args(&["providers", m]));
        task(
            async move {
                let (st, pv) = tokio::join!(setup(status), setup(providers));
                Ok((st?, pv?))
            },
            move |r| match r {
                Ok(v) if preserve => Message::Setup(Ok((json!({"__preserve": true, "status": v.0}), v.1))),
                r => Message::Setup(r),
            },
        )
    }

    fn provider_entry(&self) -> Option<&Value> {
        self.settings.providers.iter().find(|p| provider_id(p) == self.settings.provider)
    }

    fn load_models(&mut self) -> Task<AppMessage> {
        let s = &self.settings;
        if s.provider.is_empty() {
            return Task::none();
        }
        let entry = self.provider_entry();
        if let Some(models) = entry.and_then(|p| p.get("models")).and_then(Value::as_array).filter(|m| !m.is_empty()) {
            self.settings.models = model_ids(&Value::Array(models.clone()));
            return Task::none();
        }
        let status = s.status.clone().unwrap_or_default();
        if is_oauth(entry) && (str_of(&status, &["provider"]) != s.provider || status.get("ready") != Some(&json!(true))) {
            self.settings.models.clear();
            return Task::none();
        }
        let args = vec!["models".into(), s.tab.into(), "--provider".into(), s.provider.clone()];
        setup_task(args, Message::Models)
    }

    fn apply_args(&self, verify: bool) -> Vec<String> {
        let s = &self.settings;
        let mut args = vec!["apply".to_string(), s.tab.into(), "--provider".into(), s.provider.clone()];
        if !s.model.is_empty() {
            args.extend(["--model".into(), s.model.clone()]);
        }
        if uses_api_key(self.provider_entry()) && !s.api_key.is_empty() {
            args.extend(["--api-key".into(), s.api_key.clone()]);
        }
        if let Some(v) = s.extras.get("base_url").filter(|v| !v.is_empty()) {
            args.extend(["--base-url".into(), v.clone()]);
        }
        if let Some(v) = s.extras.get("api_version").filter(|v| !v.is_empty()) {
            args.extend(["--api-version".into(), v.clone()]);
        }
        if !verify {
            args.push("--no-verify".into());
        }
        args
    }

    pub fn update(&mut self, message: Message, endpoint: Option<BridgeEndpoint>) -> Task<AppMessage> {
        match message {
            Message::Apps(r) => {
                self.apps = Some(r.map(|v| {
                    list(&v, "apps").into_iter().filter(|a| str_of(a, &["state"]) == "installed").collect()
                }));
            }
            Message::OpenApp(id) => {
                let _ = std::process::Command::new("yu").args(["__desktop-menu", "run", &id]).spawn();
            }
            Message::RefreshEvents => return self.load(Page::Events, endpoint),
            Message::Events(r) => {
                self.open_events.clear();
                self.events = Some(r.map(|v| list(&v, "events")));
            }
            Message::ToggleEvent(i) => {
                if !self.open_events.remove(&i) {
                    self.open_events.insert(i);
                }
            }
            Message::Inbox(r) => self.inbox = Some(r),
            Message::UnreadOnly(v) => self.unread_only = v,
            Message::Notify(command, id) => {
                self.notice_menu = None;
                let body = id.map_or_else(|| json!({}), |id| json!({"id": id}));
                return system(endpoint, command, body, Message::Notified);
            }
            Message::Notified(r) => {
                self.inbox_feedback = r.err();
                return self.load(Page::Inbox, endpoint);
            }
            Message::ToggleNotice(id) => {
                if !self.toggled_notices.remove(&id) {
                    self.toggled_notices.insert(id);
                }
            }
            Message::NoticeMenu(id) => self.notice_menu = id,
            Message::HoverNotice(id) => self.hovered_notice = id,
            Message::RecentApprovals(recent) => {
                self.recent = recent;
                self.approvals = None;
                self.approval_msg = None;
                return self.load_approvals(endpoint);
            }
            Message::Approvals(r) => {
                self.approvals = Some(r.map(|v| list(&v, "requests")));
            }
            Message::ToggleApproval(id) => {
                if !self.open_approvals.remove(&id) {
                    self.open_approvals.insert(id);
                }
            }
            Message::Authorize => {
                self.approval_msg = Some("Authorizing requires the OS review dialog. Run `yu review` in a terminal to confirm this request.".into());
            }
            Message::Deny(id) => {
                return system(endpoint, "permission.decide", json!({"id": id, "decision": "deny"}), Message::Denied);
            }
            Message::Denied(r) => {
                self.approval_msg = r.err();
                return self.load_approvals(endpoint);
            }
            other => return self.update_settings(other),
        }
        Task::none()
    }

    fn update_settings(&mut self, message: Message) -> Task<AppMessage> {
        let s = &mut self.settings;
        match message {
            Message::SettingsTab(tab) => {
                *s = Settings { tab, ..Settings::default() };
                return self.load_settings(false);
            }
            Message::Setup(Ok((st, pv))) => {
                s.loading = false;
                s.providers = extract_providers(&pv);
                if st.get("__preserve").is_some() {
                    s.status = st.get("status").cloned();
                } else {
                    let first = s.providers.first().map(provider_id).unwrap_or_default();
                    let cur = str_of(&st, &["provider", "current"]);
                    s.provider = if cur.is_empty() { first } else { cur.to_string() };
                    s.model = str_of(&st, &["model", "current_model"]).to_string();
                    s.extras = ["base_url", "api_version", "endpoint"]
                        .iter()
                        .filter_map(|k| st.get(*k).and_then(Value::as_str).map(|v| (k.to_string(), v.to_string())))
                        .collect();
                    s.status = Some(st);
                }
                return self.load_models();
            }
            Message::Setup(Err(e)) => {
                s.loading = false;
                s.msg = Some((false, e));
            }
            Message::OpenSelect(which) => s.select = which,
            Message::Provider(id) => {
                s.select = None;
                if s.provider != id {
                    s.api_key.clear();
                }
                s.provider = id;
                s.device = None;
                s.msg = None;
                return self.load_models();
            }
            Message::Models(r) => {
                s.models = r.as_ref().map(model_ids).unwrap_or_default();
            }
            Message::Model(m) => {
                s.select = None;
                s.model = m;
            }
            Message::ApiKey(k) => s.api_key = k,
            Message::Extra(k, v) => {
                s.extras.insert(k, v);
            }
            Message::Apply(verify) => {
                s.busy = true;
                s.msg = None;
                return setup_task(self.apply_args(verify), move |r| Message::Applied(verify, r));
            }
            Message::Applied(verify, r) => match r {
                Ok(_) if verify => {
                    s.api_key.clear();
                    return setup_task(vec![s.tab.into(), "--verify-only".into()], |r| {
                        Message::Verified(r.map(|v| json!({"after_apply": true, "result": v})))
                    });
                }
                Ok(_) => {
                    s.busy = false;
                    s.api_key.clear();
                    s.msg = Some((true, "Applied.".into()));
                    return self.load_settings(false);
                }
                Err(e) => {
                    s.busy = false;
                    s.msg = Some((false, e));
                }
            },
            Message::Verify => {
                s.busy = true;
                s.msg = None;
                return setup_task(vec![s.tab.into(), "--verify-only".into()], Message::Verified);
            }
            Message::Verified(r) => {
                s.busy = false;
                let after = r.as_ref().is_ok_and(|v| v.get("after_apply").is_some());
                let r = r.map(|v| if after { v["result"].clone() } else { v });
                s.msg = Some(match r {
                    Ok(v) if v.get("ok") == Some(&json!(true)) => {
                        let text = str_of(&v, &["message", "kind"]).to_string();
                        let text = if !text.is_empty() {
                            text
                        } else if v.get("attempted") == Some(&json!(false)) {
                            "Configured; no live model request was made.".into()
                        } else {
                            "Verified.".into()
                        };
                        (true, if after { format!("Settings saved. {text}") } else { text })
                    }
                    Ok(v) => {
                        let probe = v.pointer("/probe/error_message").and_then(Value::as_str).unwrap_or("Provider verification failed.");
                        (false, if after { format!("Settings saved, but verification failed: {probe}") } else { probe.to_string() })
                    }
                    Err(e) => (false, if after { format!("Settings saved, but verification failed: {e}") } else { e }),
                });
                return self.load_settings(after);
            }
            Message::Reset => {
                s.busy = true;
                s.msg = None;
                return setup_task(vec![s.tab.into(), "--reset".into()], Message::ResetDone);
            }
            Message::ResetDone(r) => {
                let tab = s.tab;
                *s = Settings { tab, ..Settings::default() };
                s.msg = Some(match r {
                    Ok(_) => (true, "Reset.".into()),
                    Err(e) => (false, e),
                });
                return self.load_settings(false);
            }
            Message::OAuthStart => {
                s.busy = true;
                s.msg = None;
                if s.oauth_signed_in {
                    return self.oauth_finalize();
                }
                let args = vec!["oauth-start".into(), s.tab.into(), "--provider".into(), s.provider.clone()];
                return setup_task(args, Message::OAuthStarted);
            }
            Message::OAuthStarted(Ok(v)) if v.get("device_code").is_some() => {
                s.device = Some(v);
                return self.oauth_step("pending".into());
            }
            Message::OAuthPolled(Ok(v)) if v.get("status").is_some() => {
                let status = str_of(&v, &["status"]).to_string();
                return self.oauth_step(status);
            }
            Message::OAuthStarted(r) | Message::OAuthPolled(r) => {
                s.busy = false;
                s.device = None;
                s.msg = Some((false, r.err().unwrap_or_else(|| "GitHub sign-in failed.".into())));
            }
            Message::OAuthModels(r) => match r {
                Ok(v) => {
                    let ids = model_ids(&v);
                    s.models = ids.clone();
                    let preferred = self.provider_entry().map(|p| str_of(p, &["default_model"]).to_string()).unwrap_or_default();
                    let s = &mut self.settings;
                    let Some(pick) = (if ids.contains(&preferred) { Some(preferred) } else { ids.first().cloned() }) else {
                        s.busy = false;
                        s.msg = Some((false, "Copilot returned no selectable chat models. Check Copilot access or enter a model manually and click Apply.".into()));
                        return Task::none();
                    };
                    s.model = pick.clone();
                    let args = vec!["apply".into(), s.tab.into(), "--provider".into(), s.provider.clone(), "--model".into(), pick.clone()];
                    return setup_task(args, move |r| Message::OAuthApplied(pick.clone(), r));
                }
                Err(e) => {
                    s.busy = false;
                    s.msg = Some((false, e));
                }
            },
            Message::OAuthApplied(pick, r) => {
                s.busy = false;
                s.device = None;
                s.msg = Some(match r {
                    Ok(_) => (true, format!("Copilot configured with {pick}.")),
                    Err(e) => (false, e),
                });
                return self.load_settings(false);
            }
            _ => {}
        }
        Task::none()
    }

    fn oauth_step(&mut self, status: String) -> Task<AppMessage> {
        let s = &mut self.settings;
        let Some(device) = s.device.clone() else { return Task::none() };
        match status.as_str() {
            "ok" => {
                s.oauth_signed_in = true;
                s.device = None;
                self.oauth_finalize()
            }
            "expired" | "denied" => {
                s.busy = false;
                s.device = None;
                s.msg = Some((false, format!("GitHub sign-in {status}.")));
                Task::none()
            }
            _ => {
                let interval = device.get("interval").and_then(Value::as_u64).unwrap_or(5).max(1);
                let interval = if status == "slow_down" { interval + 5 } else { interval };
                let args = vec![
                    "oauth-poll".into(), s.tab.into(), "--provider".into(), s.provider.clone(),
                    "--device-code".into(), str_of(&device, &["device_code"]).into(),
                ];
                task(
                    async move {
                        tokio::time::sleep(Duration::from_secs(interval)).await;
                        setup(args).await
                    },
                    Message::OAuthPolled,
                )
            }
        }
    }

    fn oauth_finalize(&mut self) -> Task<AppMessage> {
        let s = &mut self.settings;
        s.msg = Some((true, "Signed in. Configuring Copilot…".into()));
        let args = vec!["models".into(), s.tab.into(), "--provider".into(), s.provider.clone()];
        setup_task(args, Message::OAuthModels)
    }
}

// ---------- views ----------

impl Pages {
    pub fn view(
        &self,
        page: Page,
        provider: &str,
        model: &str,
        hostname: &str,
        chat_font_size: f32,
    ) -> Element<'_, AppMessage> {
        match page {
            Page::Apps => self.apps_view(),
            Page::Events => self.events_view(),
            Page::Inbox => self.inbox_view(),
            Page::Approvals => self.approvals_view(),
            Page::Settings => self.settings_view(provider, model, hostname, chat_font_size),
            Page::Chat => widget::Space::new().into(),
        }
    }

    fn apps_view(&self) -> Element<'_, AppMessage> {
        let p = styles::active();
        let mut page = Column::new()
            .push(title("Apps"))
            .push(container(muted("Installed Yu OS Web Apps. Ordinary operations do not require an AI task.", 14.0)).padding([4, 0, 0, 0]));
        match &self.apps {
            None => {}
            Some(Err(e)) => page = page.push(container(colored(e.as_str(), 14.0, p.destructive)).padding([20, 0, 0, 0])),
            Some(Ok(apps)) if apps.is_empty() => {
                page = page.push(
                    container(
                        container(muted("No Apps are installed. Choose a signed release in Yu OS Store.", 14.0))
                            .center_x(Length::Fill)
                            .padding(32)
                            .class(style(|p| boxed(None, p.foreground, Some(p.border), 10.0))),
                    )
                    .padding([32, 0, 0, 0]),
                );
            }
            Some(Ok(apps)) => {
                let mut grid = Column::new().spacing(16);
                for chunk in apps.chunks(3) {
                    let mut row = Row::new().spacing(16);
                    for app in chunk {
                        row = row.push(app_card(app));
                    }
                    for _ in chunk.len()..3 {
                        row = row.push(widget::Space::new().width(Length::Fill));
                    }
                    grid = grid.push(row);
                }
                page = page.push(container(grid).padding([20, 0, 0, 0]));
            }
        }
        scrollable(container(page).padding(24).width(Length::Fill)).height(Length::Fill).into()
    }

    fn events_view(&self) -> Element<'_, AppMessage> {
        let p = styles::active();
        let header = Row::new()
            .push(
                Column::new()
                    .push(title("System Events"))
                    .push(muted("Raw context-event diagnostics from the last 256 KB of the journal.", 12.0))
                    .width(Length::Fill),
            )
            .push(sm_button(None, "Refresh", Btn::Outline, pages(Message::RefreshEvents)))
            .align_y(Alignment::Center);
        let mut page = Column::new().spacing(16).push(header);
        match &self.events {
            None => {}
            Some(Err(e)) => page = page.push(colored(e.as_str(), 14.0, p.destructive)),
            Some(Ok(events)) if events.is_empty() => {
                page = page.push(container(muted("No events.", 14.0)).center_x(Length::Fill).padding([24, 0]));
            }
            Some(Ok(events)) => {
                let mut list = Column::new().spacing(8);
                for (i, event) in events.iter().enumerate() {
                    list = list.push(self.event_row(i, event));
                }
                page = page.push(list);
            }
        }
        scrollable(container(page).padding(24).width(Length::Fill)).height(Length::Fill).into()
    }

    fn event_row<'a>(&'a self, i: usize, event: &'a Value) -> Element<'a, AppMessage> {
        let p = styles::active();
        let source = str_of(event, &["source", "kind", "type"]);
        let event_type = str_of(event, &["event_type"]);
        let payload = event.get("payload");
        let payload_msg = payload
            .map(|pl| str_of(pl, &["message", "summary", "title", "reason", "body", "text"]))
            .unwrap_or("");
        let top_msg = str_of(event, &["summary", "message", "title", "body", "text"]);
        let summary = if !payload_msg.is_empty() {
            payload_msg.to_string()
        } else if !top_msg.is_empty() {
            top_msg.to_string()
        } else if !event_type.is_empty() {
            event_type.replace(['_', '.'], " ")
        } else {
            "System event".to_string()
        };
        let severity = payload
            .map(|pl| str_of(pl, &["severity", "level"]))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| str_of(event, &["severity", "level"]));
        let dot_color = match severity.to_ascii_lowercase().as_str() {
            "critical" | "error" | "fatal" => p.destructive,
            "warning" | "warn" => AMBER_500,
            "info" | "ok" | "recovered" => EMERALD_500,
            _ if event_type.contains("recovered") || event_type.contains("ok") => EMERALD_500,
            _ if event_type.contains("critical") || event_type.contains("error") => p.destructive,
            _ if event_type.contains("warn") || event_type.contains("low") => AMBER_500,
            _ => p.muted_foreground,
        };
        let meta = match (source.is_empty(), event_type.is_empty()) {
            (false, false) => format!("{source} · {event_type}"),
            (false, true) => source.to_string(),
            (true, false) => event_type.to_string(),
            (true, true) => "event".to_string(),
        };
        let ts = ["timestamp", "time", "ts"]
            .iter()
            .find_map(|k| event.get(*k))
            .map(|v| parse_time(v).map(locale).unwrap_or_else(|| v.as_str().unwrap_or_default().to_string()))
            .unwrap_or_default();
        let dot = container(widget::Space::new())
            .width(Length::Fixed(7.0))
            .height(Length::Fixed(7.0))
            .class(theme::Container::custom(move |_| cosmic::widget::container::Style {
                background: Some(Background::Color(dot_color)),
                border: Border {
                    radius: 999.0.into(),
                    ..Border::default()
                },
                ..Default::default()
            }));
        let main_col = Column::new()
            .push(text(summary).size(13.0).font(medium()).width(Length::Fill))
            .push(muted(meta, 11.5))
            .spacing(3)
            .width(Length::Fill);
        let row = Row::new()
            .push(container(dot).padding([5, 0, 0, 0]))
            .push(main_col)
            .push(muted(ts, 11.0))
            .spacing(10)
            .align_y(Alignment::Start);
        let mut body = Column::new().push(
            button::custom(row)
                .padding(0)
                .width(Length::Fill)
                .class(styles::btn(Btn::Subtle))
                .on_press(AppMessage::Pages(Message::ToggleEvent(i))),
        );
        if self.open_events.contains(&i) {
            body = body.push(
                container(
                    container(text(serde_json::to_string_pretty(event).unwrap_or_default()).size(11.5).font(mono()))
                        .padding([8, 10])
                        .width(Length::Fill)
                        .class(theme::Container::custom(styles::code_block)),
                )
                .padding([8, 0, 0, 0]),
            );
        }
        container(body)
            .padding([12, 16])
            .width(Length::Fill)
            .class(theme::Container::custom(styles::card))
            .into()
    }

    fn inbox_view(&self) -> Element<'_, AppMessage> {
        let p = styles::active();
        let (notices, unread) = match &self.inbox {
            Some(Ok(v)) => (list(v, "notifications"), v.get("unread").and_then(Value::as_u64).unwrap_or(0)),
            _ => (Vec::new(), 0),
        };
        let header = Row::new()
            .push(text("Inbox").size(20.0).font(semibold()))
            .push(
                container(muted(format!("{unread} unread"), 11.0))
                    .padding([2, 8])
                    .class(style(|p| boxed(Some(p.secondary), p.muted_foreground, None, 999.0))),
            )
            .push(widget::Space::new().width(Length::Fill))
            .push(
                Row::new()
                    .push(container(widget::Space::new().width(Length::Fixed(6.0)).height(Length::Fixed(6.0))).class(theme::Container::custom(styles::green_dot)))
                    .push(muted("Live", 11.0))
                    .spacing(6)
                    .align_y(Alignment::Center),
            )
            .push(crate::views::icon_button(icons::SETTINGS_2, 16, 32.0, Btn::Ghost, Some(AppMessage::Navigate(Page::Settings))))
            .spacing(12)
            .align_y(Alignment::Center);
        let mut page = Column::new().spacing(24).push(header);
        if let Some(text) = self.inbox_feedback.as_deref().or(match &self.inbox {
            Some(Err(e)) => Some(e.as_str()),
            _ => None,
        }) {
            page = page.push(
                container(colored(text, 12.0, p.destructive))
                    .padding([8, 12])
                    .width(Length::Fill)
                    .class(style(|p| boxed(None, p.foreground, Some(p.border), 10.0))),
            );
        }
        let segment = |label: &'static str, active: bool, on: bool| -> Element<'static, AppMessage> {
            let label = text(label).size(12.0).font(medium());
            button::custom(label)
                .padding([4, 12])
                .class(theme::Button::Custom {
                    active: Box::new(move |_, t| segment_style(t, active)),
                    disabled: Box::new(move |t| segment_style(t, active)),
                    hovered: Box::new(move |_, t| segment_style(t, active)),
                    pressed: Box::new(move |_, t| segment_style(t, active)),
                })
                .on_press(AppMessage::Pages(Message::UnreadOnly(on)))
                .into()
        };
        let controls = Row::new()
            .push(
                container(Row::new().push(segment("All", !self.unread_only, false)).push(segment("Unread", self.unread_only, true)))
                    .padding(4)
                    .class(style(|p| boxed(Some(styles::alpha(p.secondary, 0.6)), p.foreground, None, 10.0))),
            )
            .push(widget::Space::new().width(Length::Fill))
            .push(sm_button(Some(icons::CHECK_CHECK), "Mark all read", Btn::Ghost, (unread > 0).then(|| AppMessage::Pages(Message::Notify("notification.read_all", None)))))
            .align_y(Alignment::Center);
        page = page.push(controls);
        let shown: Vec<&Value> = notices.iter().filter(|n| !self.unread_only || str_of(n, &["state"]) == "unread").collect();
        if shown.is_empty() {
            let empty = Column::new()
                .push(
                    container(lucide(icons::INBOX, 20))
                        .center_x(Length::Fixed(48.0))
                        .center_y(Length::Fixed(48.0))
                        .class(style(|p| boxed(Some(styles::alpha(p.secondary, 0.5)), p.muted_foreground, None, 16.0))),
                )
                .push(container(text(if self.unread_only { "Nothing unread" } else { "You're all caught up" }).size(14.0).font(medium())).padding([12, 0, 0, 0]))
                .push(container(muted("New alerts will appear here.", 12.0)).padding([4, 0, 0, 0]))
                .align_x(Alignment::Center);
            page = page.push(
                container(empty)
                    .center_x(Length::Fill)
                    .padding([64, 24])
                    .class(style(|p| boxed(None, p.foreground, Some(p.border), 14.0))),
            );
        } else {
            let mut rows = Column::new();
            for (i, notice) in shown.into_iter().enumerate() {
                if i > 0 {
                    rows = rows.push(hrule());
                }
                rows = rows.push(self.notice_row(notice.clone()));
            }
            page = page.push(
                container(rows)
                    .width(Length::Fill)
                    .class(style(|p| boxed(Some(styles::alpha(p.card, 0.3)), p.foreground, Some(p.border), 14.0))),
            );
        }
        scrollable(container(container(page).max_width(896.0).padding([24, 24])).center_x(Length::Fill))
            .height(Length::Fill)
            .into()
    }

    fn notice_row(&self, n: Value) -> Element<'static, AppMessage> {
        let p = styles::active();
        let id = str_of(&n, &["id"]).to_string();
        let severity = str_of(&n, &["severity"]).to_string();
        let unread = str_of(&n, &["state"]) == "unread";
        let critical = matches!(severity.as_str(), "critical" | "error");
        let expanded = critical != self.toggled_notices.contains(&id);
        let (glyph, fg, bg) = if critical {
            (icons::CIRCLE_ALERT, p.destructive, styles::alpha(p.destructive, 0.1))
        } else if severity == "warning" {
            (icons::TRIANGLE_ALERT, amber(p.dark), styles::alpha(AMBER_500, 0.1))
        } else {
            (icons::BELL, p.muted_foreground, p.secondary)
        };
        let icon_box = container(lucide(glyph, 16))
            .center_x(Length::Fixed(32.0))
            .center_y(Length::Fixed(32.0))
            .class(style(move |_| boxed(Some(bg), fg, None, 10.0)));
        let mut left = Row::new().spacing(8).width(Length::Fill);
        if unread {
            left = left.push(container(container(widget::Space::new().width(Length::Fixed(6.0)).height(Length::Fixed(6.0))).class(style(|p| boxed(Some(p.primary), p.primary, None, 999.0)))).padding([7, 0, 0, 0]));
            left = left.push(text(str_of(&n, &["title"]).to_string()).size(14.0).font(semibold()).width(Length::Fill));
        } else {
            left = left.push(muted(str_of(&n, &["title"]).to_string(), 14.0).font(medium()).width(Length::Fill));
        }
        let mut right = Row::new().spacing(8).align_y(Alignment::Center);
        if let Some(ms) = n.get("updated_at_ms").and_then(Value::as_i64) {
            right = right.push(muted(relative(ms), 11.0));
        }
        if unread {
            right = right.push(
                button::custom(Row::new().push(lucide(icons::MAIL_OPEN, 14)).push(text("Mark read").size(14.0).font(medium())).spacing(6).align_y(Alignment::Center))
                    .height(Length::Fixed(32.0))
                    .padding([0, 8])
                    .class(styles::btn(Btn::Ghost))
                    .on_press(AppMessage::Pages(Message::Notify("notification.read", Some(id.clone())))),
            );
        }
        let more = crate::views::icon_button(icons::ELLIPSIS, 16, 32.0, Btn::Ghost, Some(AppMessage::Pages(Message::NoticeMenu(Some(id.clone())))));
        let more: Element<'static, AppMessage> = if self.notice_menu.as_deref() == Some(id.as_str()) {
            let mut menu = Column::new().spacing(2);
            if str_of(&n, &["state"]) != "acknowledged" {
                menu = menu.push(menu_item(icons::BELL_OFF, "Acknowledge", None, Message::Notify("notification.acknowledge", Some(id.clone()))));
                menu = menu.push(container(hrule()).padding([4, 0]));
            }
            menu = menu.push(menu_item(icons::X, "Dismiss", None, Message::Notify("notification.dismiss", Some(id.clone()))));
            widget::popover(more)
                .popup(container(menu).width(Length::Fixed(176.0)).padding(4).class(theme::Container::custom(styles::card)))
                .position(widget::popover::Position::Bottom)
                .on_close(AppMessage::Pages(Message::NoticeMenu(None)))
                .into()
        } else if self.hovered_notice.as_deref() == Some(id.as_str()) {
            more
        } else {
            widget::Space::new().width(Length::Fixed(32.0)).height(Length::Fixed(32.0)).into()
        };
        right = right.push(more);
        let mut body = Column::new().push(Row::new().push(left).push(right).spacing(12));
        let text_body = str_of(&n, &["body"]).to_string();
        if !text_body.is_empty() {
            body = body.push(container(muted(text_body, 14.0).line_height(1.625)).padding([4, 0, 0, 0]));
        }
        body = body.push(
            container(
                button::custom(Row::new().push(muted("Details", 11.0)).push(lucide(if expanded { icons::CHEVRON_UP } else { icons::CHEVRON_DOWN }, 12)).spacing(4).align_y(Alignment::Center))
                    .padding(0)
                    .class(styles::btn(Btn::Subtle))
                    .on_press(AppMessage::Pages(Message::ToggleNotice(id.clone()))),
            )
            .padding([8, 0, 0, 0]),
        );
        if expanded {
            let mut meta = format!("{} · {}", str_of(&n, &["source"]), str_of(&n, &["kind"]));
            if let Some(count) = n.get("occurrences").and_then(Value::as_u64).filter(|c| *c > 1) {
                meta.push_str(&format!(" · {count} updates"));
            }
            body = body.push(container(muted(meta, 11.0)).padding([8, 0, 0, 0]));
        }
        let hovered = self.hovered_notice.as_deref() == Some(id.as_str());
        let row = container(Row::new().push(container(icon_box).padding([2, 0, 0, 0])).push(body.width(Length::Fill)).spacing(12))
            .padding(16)
            .width(Length::Fill)
            .class(style(move |p| boxed(hovered.then(|| styles::alpha(p.secondary, 0.2)), p.foreground, None, 0.0)));
        widget::mouse_area(row)
            .on_enter(AppMessage::Pages(Message::HoverNotice(Some(id.clone()))))
            .on_exit(AppMessage::Pages(Message::HoverNotice(None)))
            .into()
    }

    fn approvals_view(&self) -> Element<'_, AppMessage> {
        let p = styles::active();
        let tab = |label: &'static str, active: bool, recent: bool| -> Element<'static, AppMessage> {
            button::custom(container(text(label).size(14.0).font(medium())).center_y(Length::Fill))
                .height(Length::Fill)
                .padding([0, 8])
                .class(theme::Button::Custom {
                    active: Box::new(move |_, t| tab_style(t, active)),
                    disabled: Box::new(move |t| tab_style(t, active)),
                    hovered: Box::new(move |_, t| tab_style(t, active)),
                    pressed: Box::new(move |_, t| tab_style(t, active)),
                })
                .on_press(AppMessage::Pages(Message::RecentApprovals(recent)))
                .into()
        };
        let tabs = container(Row::new().push(tab("Pending", !self.recent, false)).push(tab("Recent", self.recent, true)))
            .height(Length::Fixed(36.0))
            .padding(3)
            .class(style(|p| boxed(Some(p.secondary), p.muted_foreground, None, 10.0)));
        let mut page = Column::new().spacing(16).push(title("Approvals")).push(tabs);
        if let Some(msg) = &self.approval_msg {
            page = page.push(colored(msg.as_str(), 12.0, p.destructive));
        }
        match &self.approvals {
            None => page = page.push(muted("Loading OS approvals...", 14.0)),
            Some(Err(e)) => page = page.push(colored(e.as_str(), 12.0, p.destructive)),
            Some(Ok(items)) if items.is_empty() => page = page.push(muted("No approval records in this view.", 14.0)),
            Some(Ok(items)) => {
                let mut rows = Column::new();
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        rows = rows.push(hrule());
                    }
                    rows = rows.push(self.approval_row(item));
                }
                page = page.push(container(rows).width(Length::Fill).class(style(|p| boxed(None, p.foreground, Some(p.border), 10.0))));
            }
        }
        scrollable(container(page).padding(24).width(Length::Fill)).height(Length::Fill).into()
    }

    fn approval_row<'a>(&'a self, r: &'a Value) -> Element<'a, AppMessage> {
        let p = styles::active();
        let id = str_of(r, &["id"]).to_string();
        let open = self.open_approvals.contains(&id);
        let risk = { let v = str_of(r, &["risk"]); if v.is_empty() { "normal" } else { v } };
        let high = matches!(risk, "high" | "critical");
        let (status, color) = match r.pointer("/decision/outcome").and_then(Value::as_str) {
            None => ("Pending", amber(p.dark)),
            Some("approved") => ("Authorized", emerald(p.dark)),
            Some("denied") => ("Denied", p.muted_foreground),
            Some("expired") => ("Expired", p.muted_foreground),
            Some(_) => ("Failed", p.destructive),
        };
        let pending = status == "Pending";
        let mut target = r.pointer("/scope/value").and_then(Value::as_str).unwrap_or_default().to_string();
        let requester = str_of(r, &["requester"]);
        if !requester.is_empty() {
            target = format!("{target} · {requester}");
        }
        let mut summary = Row::new()
            .push(lucide(if open { icons::CHEVRON_DOWN } else { icons::CHEVRON_RIGHT }, 16).class(theme::Svg::Custom(std::rc::Rc::new(|t: &Theme| cosmic::iced::widget::svg::Style { color: Some(styles::palette(t).muted_foreground) }))))
            .push(Column::new().push(text(str_of(r, &["verb"]).to_string()).size(14.0).font(medium())).push(muted(target, 12.0)).width(Length::Fill))
            .spacing(12)
            .align_y(Alignment::Center);
        if pending || high {
            summary = summary.push(
                container(text(risk.to_string()).size(11.0))
                    .padding([2, 6])
                    .class(style(move |p| if high { boxed(Some(styles::alpha(p.destructive, 0.1)), p.destructive, None, 4.0) } else { boxed(Some(p.secondary), p.muted_foreground, None, 4.0) })),
            );
        }
        summary = summary.push(colored(status, 12.0, color));
        let mut details = Column::new().push(
            button::custom(summary)
                .padding(0)
                .height(Length::Fixed(32.0))
                .width(Length::Fill)
                .class(styles::btn(Btn::Subtle))
                .on_press(AppMessage::Pages(Message::ToggleApproval(id.clone()))),
        );
        if open {
            let scope = format!(
                "{}: {}",
                r.pointer("/scope/kind").and_then(Value::as_str).unwrap_or_default(),
                r.pointer("/scope/value").and_then(Value::as_str).unwrap_or_default()
            );
            let mut fields: Vec<(&str, String)> = Vec::new();
            let reason = str_of(r, &["reason"]);
            if !reason.is_empty() {
                fields.push(("Agent reason", reason.into()));
            }
            fields.push(("Permission", str_of(r, &["verb"]).into()));
            fields.push(("Risk", risk.into()));
            fields.push(("Scope", scope));
            fields.push(("Request", id.clone()));
            let mut dl = Column::new().spacing(8);
            for (label, value) in fields {
                dl = dl.push(Row::new().push(muted(label, 12.0).width(Length::Fixed(144.0))).push(text(value).size(12.0).width(Length::Fill)).spacing(12));
            }
            details = details.push(container(Column::new().push(hrule()).push(container(dl).padding([12, 0, 0, 0]))).padding([12, 0, 0, 28]));
        }
        let mut row = Row::new().push(details.width(Length::Fill)).spacing(16);
        if pending && !self.recent {
            row = row.push(
                Row::new()
                    .push(sm_button(None, "Authorize once", Btn::Primary, pages(Message::Authorize)))
                    .push(sm_button(None, "Deny", Btn::Ghost, pages(Message::Deny(id))))
                    .spacing(8),
            );
        }
        container(row).padding([12, 16]).width(Length::Fill).into()
    }

    fn settings_view(
        &self,
        provider: &str,
        model: &str,
        hostname: &str,
        chat_font_size: f32,
    ) -> Element<'_, AppMessage> {
        let s = &self.settings;
        let mut nav = Column::new().spacing(2).push(
            container(text("SETTINGS").size(12.0).font(semibold()).class(theme::Text::Color(styles::active().muted_foreground))).padding([0, 8, 8, 8]),
        );
        let item = |key: &'static str, label: &'static str| -> Element<'static, AppMessage> {
            let active = s.tab == key;
            button::custom(text(label).size(14.0))
                .width(Length::Fill)
                .padding([6, 8])
                .class(theme::Button::Custom {
                    active: Box::new(move |_, t| nav_style(t, active, false)),
                    disabled: Box::new(move |t| nav_style(t, active, false)),
                    hovered: Box::new(move |_, t| nav_style(t, active, true)),
                    pressed: Box::new(move |_, t| nav_style(t, active, true)),
                })
                .on_press(AppMessage::Pages(Message::SettingsTab(key)))
                .into()
        };
        for (key, label) in MODALITIES {
            nav = nav.push(item(key, label));
        }
        nav = nav
            .push(container(hrule()).padding([8, 0]))
            .push(item("appearance", "Appearance"))
            .push(item("about", "About"));
        let panel = match s.tab {
            "appearance" => self.appearance_view(chat_font_size),
            "about" => self.about_view(provider, model, hostname),
            _ => self.modality_view(),
        };
        Row::new()
            .push(container(nav).width(Length::Fixed(224.0)).height(Length::Fill).padding(12))
            .push(vrule())
            .push(scrollable(panel).height(Length::Fill).width(Length::Fill))
            .into()
    }

    fn appearance_view(&self, chat_font_size: f32) -> Element<'_, AppMessage> {
        let px = chat_font_size.round() as u32;

        let mut header_row = Row::new()
            .push(text("Chat font size").size(14.0).font(medium()))
            .push(widget::space::horizontal())
            .push(muted(format!("{px} px"), 12.5))
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill);
        if px != 14 {
            header_row = header_row.push(crate::views::icon_button(
                icons::ROTATE_CCW,
                13,
                26.0,
                Btn::Ghost,
                Some(AppMessage::ResetChatFontSize),
            ));
        }

        let slider_row = Row::new()
            .push(crate::views::icon_button(
                icons::MINUS,
                14,
                28.0,
                Btn::Outline,
                (px > 11).then_some(AppMessage::AdjustChatFontSize(-1.0)),
            ))
            .push(
                widget::slider(11..=24, px, |v| {
                    AppMessage::SetChatFontSize(v as f32)
                })
                .class(styles::slider())
                .width(Length::Fill),
            )
            .push(crate::views::icon_button(
                icons::PLUS,
                14,
                28.0,
                Btn::Outline,
                (px < 24).then_some(AppMessage::AdjustChatFontSize(1.0)),
            ))
            .spacing(12)
            .align_y(Alignment::Center)
            .width(Length::Fill);

        let preview = container(
            Column::new()
                .push(text("The quick brown fox jumps over the lazy dog.").size(chat_font_size))
                .push(
                    text(format!("let font_size = {px};"))
                        .size((chat_font_size - 1.5).max(10.5))
                        .font(mono()),
                )
                .spacing(6),
        )
        .padding([12, 16])
        .width(Length::Fill)
        .class(theme::Container::custom(styles::code_block));

        let card = Column::new()
            .spacing(14)
            .push(header_row)
            .push(slider_row)
            .push(preview);

        container(
            container(
                Column::new()
                    .push(title("Appearance"))
                    .push(
                        container(
                            container(card)
                                .padding(20)
                                .width(Length::Fill)
                                .class(theme::Container::custom(styles::card)),
                        )
                        .padding([16, 0, 0, 0]),
                    ),
            )
            .max_width(640.0)
            .width(Length::Fill)
            .padding(24),
        )
        .center_x(Length::Fill)
        .width(Length::Fill)
        .into()
    }

    fn about_view<'a>(&'a self, provider: &str, model: &str, hostname: &str) -> Element<'a, AppMessage> {
        let row = |label: &'static str, value: String| -> Element<'static, AppMessage> {
            Row::new()
                .push(muted(label, 14.0).width(Length::Fixed(120.0)))
                .push(text(if value.is_empty() { "—".to_string() } else { value }).size(14.0).font(mono()))
                .into()
        };
        let card = Column::new()
            .spacing(8)
            .push(row("Version", env!("CARGO_PKG_VERSION").to_string()))
            .push(row("Hostname", hostname.to_string()))
            .push(row("Provider", provider.to_string()))
            .push(row("Model", model.to_string()));
        container(
            Column::new()
                .push(title("About"))
                .push(container(muted("yu agent web — running locally, served by yu agent serve", 12.0)).padding([4, 0, 0, 0]))
                .push(container(container(card).padding(20).width(Length::Fill).class(theme::Container::custom(styles::card))).padding([16, 0, 0, 0])),
        )
        .padding(24)
        .width(Length::Fill)
        .into()
    }

    fn modality_view(&self) -> Element<'_, AppMessage> {
        let s = &self.settings;
        let p = styles::active();
        let st = s.status.clone().unwrap_or_default();
        let cur = str_of(&st, &["provider", "current"]);
        let configured = st.get("configured").and_then(Value::as_bool).unwrap_or(!matches!(cur, "" | "none" | "mock"));
        let ready = st.get("ready") == Some(&json!(true));
        let reason = match st.get("reason") {
            Some(Value::String(r)) => r.clone(),
            Some(r @ Value::Object(_)) => ["error", "details", "fix"].iter().filter_map(|k| r.get(*k).and_then(Value::as_str)).collect::<Vec<_>>().join(" "),
            _ => String::new(),
        };
        let (glyph, label, color) = if ready {
            (icons::CIRCLE_CHECK, "configured", EMERALD_500)
        } else if configured {
            (icons::TRIANGLE_ALERT, "configured · needs attention", AMBER_500)
        } else {
            (icons::CIRCLE_X, "not configured", YELLOW_500)
        };
        let badge = Row::new()
            .push(lucide(glyph, 14).class(theme::Svg::Custom(std::rc::Rc::new(move |_| cosmic::iced::widget::svg::Style { color: Some(color) }))))
            .push(colored(label, 12.0, color))
            .spacing(4)
            .align_y(Alignment::Center);
        let name = MODALITIES.iter().find(|(k, _)| *k == s.tab).map_or(s.tab, |(k, _)| k);
        let mut cap = name.to_string();
        if let Some(first) = cap.get_mut(0..1) {
            first.make_ascii_uppercase();
        }
        let header = Row::new()
            .push(Column::new().push(title(cap)).push(muted(format!("Configure the {name} provider for yu agent."), 12.0)).width(Length::Fill))
            .push(badge)
            .align_y(Alignment::Center);
        let mut page = Column::new().push(header);
        if s.loading && s.status.is_none() {
            page = page.push(
                container(Row::new().push(lucide(icons::LOADER_CIRCLE, 16)).push(muted("Loading…", 14.0)).spacing(8).align_y(Alignment::Center)).padding([16, 0, 0, 0]),
            );
            return container(container(page).max_width(672.0).padding(24)).center_x(Length::Fill).into();
        }
        let entry = self.provider_entry();
        let oauth = is_oauth(entry);
        let authed = s.oauth_signed_in || (cur == s.provider && ready);
        let provider_options: Vec<(String, String)> = s
            .providers
            .iter()
            .map(|p| (provider_id(p), format!("{}{}", provider_label(p), if is_oauth(Some(p)) { " · OAuth" } else { "" })))
            .collect();
        let current_label = provider_options.iter().find(|(id, _)| *id == s.provider).map(|(_, l)| l.clone());
        let mut card = Column::new().spacing(14).push(field(
            "Provider",
            false,
            select("provider", current_label, "Choose…", provider_options, s.select == Some("provider"), !s.busy, Message::Provider),
        ));
        if oauth {
            let label = entry.map(provider_label).unwrap_or_else(|| s.provider.clone());
            let mut block = Column::new()
                .spacing(12)
                .push(
                    Column::new()
                        .spacing(4)
                        .push(text(format!("{label} sign-in")).size(14.0).font(medium()))
                        .push(muted(
                            format!("{label} uses GitHub device-flow authorization — no API key.{}", if authed { " A GitHub sign-in is saved." } else { "" }),
                            12.0,
                        )),
                );
            if let Some(device) = &s.device {
                block = block.push(
                    container(
                        Column::new()
                            .spacing(4)
                            .push(muted("Open this URL on any device, then enter the code:", 12.0))
                            .push(text(str_of(device, &["verification_uri"]).to_string()).size(12.0).font(mono()))
                            .push(text(str_of(device, &["user_code"]).to_string()).size(18.0).font(Font { weight: cosmic::iced::font::Weight::Semibold, ..Font::MONOSPACE })),
                    )
                    .padding(12)
                    .width(Length::Fill)
                    .class(style(|p| boxed(Some(p.background), p.foreground, Some(p.border), 8.0))),
                );
            }
            let label = if s.device.is_some() {
                "Waiting for GitHub approval…"
            } else if s.busy {
                "Completing Copilot setup…"
            } else if authed {
                "Sign in again"
            } else {
                "Sign in with GitHub"
            };
            block = block.push(md_button(None, label, Btn::Primary, (!s.busy).then(|| AppMessage::Pages(Message::OAuthStart))));
            card = card.push(
                container(block)
                    .padding(16)
                    .width(Length::Fill)
                    .class(style(|p| boxed(Some(styles::alpha(p.secondary, 0.3)), p.foreground, Some(p.border), 8.0))),
            );
        } else {
            for f in entry.map(|e| list(e, "extra_fields")).unwrap_or_default() {
                let key = str_of(&f, &["key"]).to_string();
                let label = { let l = str_of(&f, &["label"]); if l.is_empty() { key.clone() } else { l.to_string() } };
                let value = s.extras.get(&key).cloned().unwrap_or_default();
                let mut input = widget::text_input(str_of(&f, &["placeholder"]).to_string(), value)
                    .size(14.0)
                    .padding([8, 12])
                    .style(styles::input())
                    .on_input({ let key = key.clone(); move |v| AppMessage::Pages(Message::Extra(key.clone(), v)) });
                if f.get("secret") == Some(&json!(true)) {
                    input = input.password();
                }
                let mut col = Column::new().spacing(6).push(field_label(label, f.get("required") == Some(&json!(true)))).push(input);
                let help = str_of(&f, &["help"]);
                if !help.is_empty() {
                    col = col.push(muted(help.to_string(), 11.0));
                }
                card = card.push(col);
            }
            if uses_api_key(entry) {
                let default_env = entry.map(|e| str_of(e, &["default_env"])).unwrap_or_default();
                let placeholder = if default_env.is_empty() {
                    "Paste an API key".to_string()
                } else {
                    format!("from env {default_env}, or paste here")
                };
                card = card.push(field(
                    "API key",
                    false,
                    widget::text_input(placeholder, s.api_key.as_str())
                        .password()
                        .size(14.0)
                        .padding([8, 12])
                        .style(styles::input())
                        .on_input(|v| AppMessage::Pages(Message::ApiKey(v)))
                        .into(),
                ));
            }
        }
        if configured && !ready && !reason.is_empty() {
            let fg = if p.dark { Color::from_rgb8(0xfc, 0xd3, 0x4d) } else { Color::from_rgb8(0xb4, 0x53, 0x09) };
            card = card.push(
                container(text(reason).size(12.0))
                    .padding([8, 12])
                    .width(Length::Fill)
                    .class(style(move |_| boxed(Some(styles::alpha(AMBER_500, 0.05)), fg, Some(styles::alpha(AMBER_500, 0.3)), 8.0))),
            );
        }
        if let Some((ok, msg)) = &s.msg {
            card = card.push(colored(msg.as_str(), 14.0, if *ok { EMERALD_500 } else { p.destructive }));
        }
        let model_field: Element<'_, AppMessage> = if s.models.is_empty() {
            let input = widget::text_input(if oauth && !authed { "Sign in first to fetch the model list" } else { "model id" }, s.model.as_str())
                .size(14.0)
                .padding([8, 12])
                .style(styles::input());
            if s.busy { input.into() } else { input.on_input(|v| AppMessage::Pages(Message::Model(v))).into() }
        } else {
            let current = (!s.model.is_empty()).then(|| s.model.clone());
            select("model", current, "Choose model…", s.models.iter().map(|m| (m.clone(), m.clone())).collect(), s.select == Some("model"), !s.busy, Message::Model)
        };
        card = card.push(field("Model", false, model_field));
        let can_apply = !s.busy && !s.provider.is_empty() && (!oauth || authed);
        let reset = button::custom(
            container(Row::new().push(lucide(icons::ROTATE_CCW, 16)).push(text("Reset").size(14.0).font(medium())).spacing(8).align_y(Alignment::Center)).center_y(Length::Fill),
        )
        .height(Length::Fixed(36.0))
        .padding([0, 16])
        .class(theme::Button::Custom {
            active: Box::new(|_, t| destructive_ghost(t, false)),
            disabled: Box::new(|t| destructive_ghost(t, false)),
            hovered: Box::new(|_, t| destructive_ghost(t, true)),
            pressed: Box::new(|_, t| destructive_ghost(t, true)),
        })
        .on_press_maybe((!s.busy).then(|| AppMessage::Pages(Message::Reset)));
        card = card.push(
            Row::new()
                .push(md_button(None, "Apply & verify", Btn::Primary, can_apply.then(|| AppMessage::Pages(Message::Apply(true)))))
                .push(md_button(None, "Apply", Btn::Outline, can_apply.then(|| AppMessage::Pages(Message::Apply(false)))))
                .push(md_button(None, "Verify", Btn::Outline, (!s.busy && ready).then(|| AppMessage::Pages(Message::Verify))))
                .push(widget::Space::new().width(Length::Fill))
                .push(reset)
                .spacing(8),
        );
        page = page.push(container(container(card).padding(20).width(Length::Fill).class(theme::Container::custom(styles::card))).padding([16, 0, 0, 0]));
        container(container(page).max_width(672.0).padding(24)).center_x(Length::Fill).into()
    }
}

fn app_card(app: &Value) -> Element<'static, AppMessage> {
    let id = str_of(app, &["id"]).to_string();
    let name = { let n = str_of(app, &["name"]); if n.is_empty() { id.clone() } else { n.to_string() } };
    let info = Row::new()
        .push(lucide(icons::PACKAGE, 28).class(theme::Svg::Custom(std::rc::Rc::new(|t: &Theme| cosmic::iced::widget::svg::Style { color: Some(styles::palette(t).primary) }))))
        .push(
            Column::new()
                .push(text(name).size(16.0).font(medium()))
                .push(muted(format!("{id} · {}", str_of(app, &["version"])), 12.0))
                .width(Length::Fill),
        )
        .spacing(12)
        .align_y(Alignment::Start);
    let open = button::custom(
        container(
            Row::new()
                .push(lucide(icons::EXTERNAL_LINK, 16))
                .push(text("Open App").size(14.0).font(medium()))
                .spacing(8)
                .align_y(Alignment::Center),
        )
        .center(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fixed(36.0))
    .class(styles::btn(Btn::Outline))
    .on_press(AppMessage::Pages(Message::OpenApp(id)));
    container(Column::new().push(info).push(container(open).padding([40, 0, 0, 0])))
        .padding(17)
        .width(Length::Fill)
        .class(theme::Container::custom(styles::card))
        .into()
}

fn menu_item(icon: &'static [u8], label: &'static str, _shortcut: Option<&str>, message: Message) -> Element<'static, AppMessage> {
    button::custom(Row::new().push(lucide(icon, 16)).push(text(label).size(14.0)).spacing(8).align_y(Alignment::Center))
        .width(Length::Fill)
        .padding([6, 8])
        .class(styles::btn(Btn::Ghost))
        .on_press(AppMessage::Pages(message))
        .into()
}

fn field_label(label: String, required: bool) -> Element<'static, AppMessage> {
    let mut row = Row::new().push(text(label).size(14.0).font(medium()));
    if required {
        row = row.push(colored(" *", 14.0, styles::active().destructive));
    }
    row.into()
}

fn field<'a>(label: &'static str, required: bool, input: Element<'a, AppMessage>) -> Element<'a, AppMessage> {
    Column::new().spacing(2).push(field_label(label.into(), required)).push(input).into()
}

fn select<'a>(
    key: &'static str,
    current: Option<String>,
    placeholder: &'static str,
    options: Vec<(String, String)>,
    open: bool,
    enabled: bool,
    on: fn(String) -> Message,
) -> Element<'a, AppMessage> {
    dropdown(
        current,
        placeholder,
        options.into_iter().map(|(value, label)| (label, AppMessage::Pages(on(value)))).collect(),
        open,
        enabled.then(|| AppMessage::Pages(Message::OpenSelect(if open { None } else { Some(key) }))),
        AppMessage::Pages(Message::OpenSelect(None)),
        576.0,
        false,
    )
}

/// Native `<select>` look-alike: bordered trigger with a chevron and a card popup.
pub(crate) fn dropdown<'a>(
    current: Option<String>,
    placeholder: &'a str,
    options: Vec<(String, AppMessage)>,
    open: bool,
    toggle: Option<AppMessage>,
    close: AppMessage,
    width: f32,
    fill: bool,
) -> Element<'a, AppMessage> {
    let label: Element<'a, AppMessage> = match &current {
        Some(l) => text(l.clone()).size(14.0).width(if fill { Length::Fill } else { Length::Shrink }).into(),
        None if fill => text(placeholder).size(14.0).width(Length::Fill).into(),
        None => muted(placeholder, 14.0).into(),
    };
    let trigger = button::custom(
        Row::new()
            .push(label)
            .push(lucide(icons::CHEVRON_DOWN, 16).class(theme::Svg::Custom(std::rc::Rc::new(|t: &Theme| cosmic::iced::widget::svg::Style { color: Some(styles::alpha(styles::palette(t).foreground, 0.5)) }))))
            .spacing(8)
            .height(Length::Fill)
            .align_y(Alignment::Center),
    )
    .height(Length::Fixed(if fill { 37.0 } else { 36.0 }))
    .width(if fill { Length::Fill } else { Length::Shrink })
    .padding([0, 12])
    .class(theme::Button::Custom {
        active: Box::new(move |_, t| field_style(t, fill)),
        disabled: Box::new(move |t| field_style(t, fill)),
        hovered: Box::new(move |_, t| field_style(t, fill)),
        pressed: Box::new(move |_, t| field_style(t, fill)),
    })
    .on_press_maybe(toggle);
    if !open {
        return trigger.into();
    }
    let mut menu = Column::new().spacing(2);
    for (label, message) in options {
        let active = current.as_deref() == Some(label.as_str());
        let mut row = Row::new().push(text(label).size(14.0).width(Length::Fill)).align_y(Alignment::Center);
        if active {
            row = row.push(lucide(icons::CHECK, 16));
        }
        menu = menu.push(button::custom(row).width(Length::Fill).padding([6, 8]).class(styles::btn(Btn::Ghost)).on_press(message));
    }
    widget::popover(trigger)
        .popup(container(scrollable(menu).height(Length::Shrink)).max_height(320.0).width(Length::Fixed(width)).padding(4).class(theme::Container::custom(styles::card)))
        .position(widget::popover::Position::Bottom)
        .on_close(close)
        .into()
}
fn field_style(t: &Theme, fill: bool) -> button::Style {
    if fill {
        let p = styles::palette(t);
        button_from(Some(p.background), p.foreground, Some(p.input), 6.0, false)
    } else {
        select_style(t)
    }
}

fn button_from(bg: Option<Color>, fg: Color, border: Option<Color>, radius: f32, shadow: bool) -> button::Style {
    button::Style {
        shadow_offset: if shadow { Vector::new(0.0, 1.0) } else { Vector::ZERO },
        background: bg.map(Background::Color),
        overlay: None,
        border_radius: radius.into(),
        border_width: if border.is_some() { 1.0 } else { 0.0 },
        border_color: border.unwrap_or(Color::TRANSPARENT),
        outline_width: 0.0,
        outline_color: Color::TRANSPARENT,
        icon_color: Some(fg),
        text_color: Some(fg),
    }
}

fn segment_style(t: &Theme, active: bool) -> button::Style {
    let p = styles::palette(t);
    if active {
        button_from(Some(p.background), p.foreground, None, 8.0, true)
    } else {
        button_from(None, p.muted_foreground, None, 8.0, false)
    }
}

fn tab_style(t: &Theme, active: bool) -> button::Style {
    let p = styles::palette(t);
    if !active {
        return button_from(None, p.muted_foreground, None, 8.0, false);
    }
    if p.dark {
        button_from(Some(styles::alpha(p.input, 0.3)), p.foreground, Some(p.input), 8.0, false)
    } else {
        button_from(Some(p.background), p.foreground, None, 8.0, true)
    }
}

fn nav_style(t: &Theme, active: bool, hovered: bool) -> button::Style {
    let p = styles::palette(t);
    let fg = if active { p.foreground } else { styles::alpha(p.foreground, 0.8) };
    let bg = if active { Some(p.sidebar_accent) } else if hovered { Some(styles::alpha(p.sidebar_accent, 0.6)) } else { None };
    button_from(bg, fg, None, 8.0, false)
}

fn select_style(t: &Theme) -> button::Style {
    let p = styles::palette(t);
    button_from(Some(if p.dark { styles::alpha(p.input, 0.3) } else { Color::TRANSPARENT }), p.foreground, Some(p.input), 8.0, false)
}

fn destructive_ghost(t: &Theme, hovered: bool) -> button::Style {
    let p = styles::palette(t);
    button_from(hovered.then_some(p.accent), p.destructive, None, 8.0, false)
}
