//! Automations page — grounded in mature desktop/AI scheduling patterns:
//! - Things 3 Upcoming: calm borderless chronological agenda with bold date headers
//!   and quiet in-place row expansion.
//! - Apple Calendar / Fantastical: persistent right-rail monthly mini-calendar with
//!   month navigation, solid-blue today circle, and scheduled-day indicator dots.
//! - ChatGPT Scheduled Tasks / Codex Automations: inline pill toggle switches,
//!   chat-to-automation shared store, and clean `+ New` creator sheet.

use std::collections::HashSet;

use chrono::{Datelike, Duration, Local, NaiveDate, Timelike};
use cosmic::app::Task;
use cosmic::iced::{Alignment, Background, Border, Color, Font, Length, Shadow, Vector};
use cosmic::widget::{Column, Row, button, container, scrollable, text, text_input};
use cosmic::{Element, theme, widget};
use serde_json::{Value, json};

use crate::Message as AppMessage;
use crate::bridge::{self, BridgeEndpoint};
use crate::fl;
use crate::icons::{self, lucide};
use crate::pages::{month_day, nth_name};
use crate::styles::{self, Btn};
use crate::views::{colored, medium as medium_font, muted, semibold as semibold_font};

const EMERALD: Color = Color::from_rgb(0.10, 0.53, 0.33);
const AMBER: Color = Color::from_rgb(0.75, 0.44, 0.05);

fn semibold<'a>(
    label: impl Into<std::borrow::Cow<'a, str>> + 'a,
    size: f32,
) -> widget::Text<'a, cosmic::Theme> {
    text(label).size(size).font(semibold_font())
}

fn medium<'a>(
    label: impl Into<std::borrow::Cow<'a, str>> + 'a,
    size: f32,
) -> widget::Text<'a, cosmic::Theme> {
    text(label).size(size).font(medium_font())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ViewTab {
    #[default]
    Upcoming,
    All,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusFilter {
    Active,
    Past,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Cadence {
    #[default]
    Daily,
    Weekdays,
    Weekly,
    Interval,
    Once,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActionKind {
    #[default]
    Reminder,
    Agent,
    Shell,
}

#[derive(Debug, Clone)]
pub enum Message {
    Refresh,
    Loaded(Result<Value, String>),
    Tab(ViewTab),
    FilterStatus(StatusFilter),
    ClearStatusFilter,
    SelectDate(NaiveDate),
    ClearDateFilter,
    PrevMonth,
    NextMonth,
    JumpToday,
    ToggleExpand(String),
    ToggleCreator,
    TitleChanged(String),
    BodyChanged(String),
    ActionKind(ActionKind),
    Cadence(Cadence),
    HourChanged(String),
    MinuteChanged(String),
    ToggleWeekday(u8),
    IntervalMins(u32),
    OnceDate(NaiveDate),
    CustomCronChanged(String),
    SubmitCreate,
    ActionDone(Result<Value, String>),
    RunNow(String),
    ToggleEnabled(String, bool),
    Delete(String),
}

#[derive(Debug, Clone)]
struct Automation {
    id: String,
    title: String,
    schedule: String,
    notify: Option<String>,
    prompt: Option<String>,
    command: String,
    one_shot: bool,
    enabled: bool,
    next_run: Option<String>,
    until: Option<chrono::DateTime<Local>>,
    last_status: Option<String>,
    last_finished: Option<String>,
    last_output: Option<String>,
}

impl Automation {
    fn from_value(v: &Value) -> Self {
        let id = v.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let title = v
            .get("title")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                v.get("description")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or(&id)
            .to_string();
        let schedule = v
            .get("schedule")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let notify = v
            .get("notify")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let prompt = v
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let command = v
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let one_shot = v.get("one_shot").and_then(Value::as_bool).unwrap_or(false);
        let enabled = v.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let next_run = v
            .get("next_run")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let until = v
            .get("until")
            .and_then(Value::as_str)
            .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok())
            .map(|until| until.with_timezone(&Local));
        let last_run = v.get("last_run");
        let last_status = last_run
            .and_then(|lr| lr.get("status"))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let last_finished = last_run
            .and_then(|lr| lr.get("finished_at").or_else(|| lr.get("started_at")))
            .and_then(Value::as_str)
            .map(ToOwned::to_owned);
        let last_output = last_run.and_then(|lr| {
            let err = lr.get("stderr_tail").and_then(Value::as_str).unwrap_or("").trim();
            let out = lr.get("stdout_tail").and_then(Value::as_str).unwrap_or("").trim();
            match (out.is_empty(), err.is_empty()) {
                (false, false) => Some(format!("{out}\n{err}")),
                (false, true) => Some(out.to_string()),
                (true, false) => Some(err.to_string()),
                (true, true) => None,
            }
        });
        Self {
            id,
            title,
            schedule,
            notify,
            prompt,
            command,
            one_shot,
            enabled,
            next_run,
            until,
            last_status,
            last_finished,
            last_output,
        }
    }

    fn is_reminder(&self) -> bool {
        self.notify.is_some()
    }

    fn is_agent(&self) -> bool {
        self.prompt.is_some() && self.notify.is_none()
    }

    fn is_shell(&self) -> bool {
        self.notify.is_none() && self.prompt.is_none() && !self.command.trim().is_empty()
    }

    fn is_past(&self) -> bool {
        !self.enabled && self.one_shot && self.last_finished.is_some()
    }

    fn is_paused(&self) -> bool {
        !self.enabled && !self.is_past()
    }

    fn last_session_id(&self) -> Option<&str> {
        let out = self.last_output.as_deref()?;
        let start = out.find("(session ")?;
        let rest = &out[start + 9..];
        let end = rest.find(')')?;
        let sid = rest[..end].trim();
        (!sid.is_empty()).then_some(sid)
    }

    fn preview(&self) -> &str {
        self.notify
            .as_deref()
            .or(self.prompt.as_deref())
            .unwrap_or(&self.command)
    }

    /// Evaluate all local-time slots `(HH:MM)` this automation runs on `date`.
    /// High-frequency schedules (>4 runs/day) collapse to a single summary slot
    /// so `*/15 * * * *` never spams the daily agenda.
    fn slots_on_date(&self, date: NaiveDate, today: NaiveDate) -> Vec<DaySlot> {
        if !self.enabled {
            return Vec::new();
        }
        if self.one_shot {
            if let Some(next_raw) = self.next_run.as_deref() {
                if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(next_raw) {
                    let local = dt.with_timezone(&Local);
                    if local.date_naive() == date {
                        return vec![DaySlot {
                            sort_key: local.hour() * 60 + local.minute(),
                            time_label: format!("{:02}:{:02}", local.hour(), local.minute()),
                        }];
                    }
                }
            }
            return Vec::new();
        }
        let mut times = cron_times_on_date(&self.schedule, date);
        if let Some(until) = self.until {
            if date > until.date_naive() {
                return Vec::new();
            }
            if date == until.date_naive() {
                times.retain(|&(h, m)| h * 60 + m <= until.hour() * 60 + until.minute());
            }
        }
        if times.is_empty() {
            return Vec::new();
        }
        if times.len() > 4 {
            let now_min = if date == today {
                let n = Local::now();
                n.hour() * 60 + n.minute()
            } else {
                0
            };
            let first = times
                .iter()
                .copied()
                .find(|&(h, m)| h * 60 + m >= now_min)
                .unwrap_or(times[0]);
            return vec![DaySlot {
                sort_key: first.0 * 60 + first.1,
                time_label: short_cadence_badge(&self.schedule, false),
            }];
        }
        times
            .into_iter()
            .map(|(h, m)| DaySlot {
                sort_key: h * 60 + m,
                time_label: format!("{h:02}:{m:02}"),
            })
            .collect()
    }
}

#[derive(Debug, Clone)]
struct DaySlot {
    sort_key: u32,
    time_label: String,
}

struct Draft {
    title: String,
    body: String,
    kind: ActionKind,
    cadence: Cadence,
    hour: String,
    minute: String,
    weekdays: [bool; 7],
    interval_mins: u32,
    once_date: NaiveDate,
    custom_cron: String,
}

impl Draft {
    fn new(default_date: NaiveDate) -> Self {
        let now = Local::now();
        let next_hour = (now.hour() + 1) % 24;
        let mut weekdays = [false; 7];
        weekdays[1] = true;
        Self {
            title: String::new(),
            body: String::new(),
            kind: ActionKind::Reminder,
            cadence: Cadence::Daily,
            hour: format!("{next_hour:02}"),
            minute: "00".to_string(),
            weekdays,
            interval_mins: 30,
            once_date: default_date,
            custom_cron: "0 9 * * 1-5".to_string(),
        }
    }

    fn parsed_hm(&self) -> Option<(u32, u32)> {
        let h = self.hour.trim().parse::<u32>().ok()?;
        let m = self.minute.trim().parse::<u32>().ok()?;
        (h <= 23 && m <= 59).then_some((h, m))
    }

    fn build_cron(&self) -> Result<(String, bool), String> {
        match self.cadence {
            Cadence::Daily => {
                let (h, m) = self.parsed_hm().ok_or_else(|| fl!("automation-time-invalid"))?;
                Ok((format!("{m} {h} * * *"), false))
            }
            Cadence::Weekdays => {
                let (h, m) = self.parsed_hm().ok_or_else(|| fl!("automation-time-invalid"))?;
                Ok((format!("{m} {h} * * 1-5"), false))
            }
            Cadence::Weekly => {
                let (h, m) = self.parsed_hm().ok_or_else(|| fl!("automation-time-invalid"))?;
                let days: Vec<String> = self
                    .weekdays
                    .iter()
                    .enumerate()
                    .filter_map(|(i, on)| on.then(|| i.to_string()))
                    .collect();
                if days.is_empty() {
                    return Err(fl!("automation-weekday-required"));
                }
                Ok((format!("{m} {h} * * {}", days.join(",")), false))
            }
            Cadence::Interval => {
                let expr = match self.interval_mins {
                    15 => "*/15 * * * *".to_string(),
                    30 => "*/30 * * * *".to_string(),
                    60 => "0 * * * *".to_string(),
                    120 => "0 */2 * * *".to_string(),
                    360 => "0 */6 * * *".to_string(),
                    n if n > 0 && n < 60 => format!("*/{n} * * * *"),
                    n => format!("0 */{} * * *", (n / 60).max(1)),
                };
                Ok((expr, false))
            }
            Cadence::Once => {
                let (h, m) = self.parsed_hm().ok_or_else(|| fl!("automation-time-invalid"))?;
                Ok((format!("{m} {h} {} {} *", self.once_date.day(), self.once_date.month()), true))
            }
            Cadence::Custom => {
                let expr = self.custom_cron.trim().to_string();
                if expr.split_whitespace().count() != 5 {
                    return Err(fl!("automation-cron-invalid"));
                }
                Ok((expr, false))
            }
        }
    }

    fn summary(&self) -> String {
        match self.build_cron() {
            Ok((expr, once)) => human_schedule(&expr, once),
            Err(e) => e,
        }
    }
}

pub struct Automations {
    jobs: Option<Result<Vec<Automation>, String>>,
    tab: ViewTab,
    status_filter: Option<StatusFilter>,
    /// Calendar month currently shown in the right rail (`(year, month 1..=12)`).
    cal_ym: (i32, u32),
    /// When set, filters the left Upcoming pane to that exact date.
    selected_date: Option<NaiveDate>,
    expanded: HashSet<String>,
    creating: bool,
    busy: bool,
    feedback: Option<(bool, String)>,
    draft: Draft,
}

impl Default for Automations {
    fn default() -> Self {
        let today = Local::now().date_naive();
        Self {
            jobs: None,
            tab: ViewTab::Upcoming,
            status_filter: None,
            cal_ym: (today.year(), today.month()),
            selected_date: None,
            expanded: HashSet::new(),
            creating: false,
            busy: false,
            feedback: None,
            draft: Draft::new(today),
        }
    }
}

fn wrap(m: Message) -> AppMessage {
    AppMessage::Automations(m)
}

fn call_cron(
    endpoint: Option<BridgeEndpoint>,
    command: &'static str,
    args: Vec<String>,
    map: impl Fn(Result<Value, String>) -> Message + Send + 'static,
) -> Task<AppMessage> {
    let Some(endpoint) = endpoint else {
        return Task::none();
    };
    Task::perform(
        async move {
            bridge::system_request(
                endpoint,
                "scheduler.run",
                json!({
                    "subsystem": "cron",
                    "command": command,
                    "args": args,
                }),
            )
            .await
            .map_err(|e| format!("{e:#}"))
        },
        move |r| cosmic::Action::App(wrap(map(r))),
    )
}

impl Automations {
    pub fn load(&mut self, endpoint: Option<BridgeEndpoint>) -> Task<AppMessage> {
        call_cron(endpoint, "list", Vec::new(), Message::Loaded)
    }

    pub fn focus_job(
        &mut self,
        job_id: Option<String>,
        endpoint: Option<BridgeEndpoint>,
    ) -> Task<AppMessage> {
        self.selected_date = None;
        self.status_filter = None;
        self.creating = false;
        if let Some(id) = job_id.filter(|s| !s.trim().is_empty()) {
            self.tab = ViewTab::All;
            self.expanded.insert(format!("all:{id}"));
        }
        self.load(endpoint)
    }

    pub fn update(
        &mut self,
        msg: Message,
        endpoint: Option<BridgeEndpoint>,
    ) -> Task<AppMessage> {
        match msg {
            Message::Refresh => {
                self.feedback = None;
                return self.load(endpoint);
            }
            Message::Loaded(r) => {
                self.busy = false;
                self.jobs = Some(r.map(|v| {
                    v.get("jobs")
                        .and_then(Value::as_array)
                        .map(|arr| arr.iter().map(Automation::from_value).collect())
                        .unwrap_or_default()
                }));
            }
            Message::Tab(tab) => {
                self.tab = tab;
                if tab == ViewTab::Upcoming {
                    self.status_filter = None;
                }
            }
            Message::FilterStatus(filter) => {
                if self.tab == ViewTab::All && self.status_filter == Some(filter) {
                    self.status_filter = None;
                } else {
                    self.tab = ViewTab::All;
                    self.selected_date = None;
                    self.status_filter = Some(filter);
                }
            }
            Message::ClearStatusFilter => self.status_filter = None,
            Message::SelectDate(date) => {
                if self.selected_date == Some(date) {
                    self.selected_date = None;
                } else {
                    self.selected_date = Some(date);
                    self.cal_ym = (date.year(), date.month());
                    self.tab = ViewTab::Upcoming;
                }
            }
            Message::ClearDateFilter => self.selected_date = None,
            Message::PrevMonth => {
                let (y, m) = self.cal_ym;
                self.cal_ym = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
            }
            Message::NextMonth => {
                let (y, m) = self.cal_ym;
                self.cal_ym = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
            }
            Message::JumpToday => {
                let today = Local::now().date_naive();
                self.cal_ym = (today.year(), today.month());
                self.selected_date = None;
            }
            Message::ToggleExpand(key) => {
                if !self.expanded.remove(&key) {
                    self.expanded.insert(key);
                }
            }
            Message::ToggleCreator => {
                self.creating = !self.creating;
                self.feedback = None;
                if self.creating {
                    let default_date = self.selected_date.unwrap_or_else(|| Local::now().date_naive());
                    self.draft = Draft::new(default_date);
                }
            }
            Message::TitleChanged(s) => self.draft.title = s,
            Message::BodyChanged(s) => self.draft.body = s,
            Message::ActionKind(k) => self.draft.kind = k,
            Message::Cadence(c) => self.draft.cadence = c,
            Message::HourChanged(s) => {
                self.draft.hour = s.chars().filter(|c| c.is_ascii_digit()).take(2).collect();
            }
            Message::MinuteChanged(s) => {
                self.draft.minute = s.chars().filter(|c| c.is_ascii_digit()).take(2).collect();
            }
            Message::ToggleWeekday(d) => {
                if let Some(slot) = self.draft.weekdays.get_mut(d as usize) {
                    *slot = !*slot;
                }
            }
            Message::IntervalMins(m) => self.draft.interval_mins = m,
            Message::OnceDate(d) => self.draft.once_date = d,
            Message::CustomCronChanged(s) => self.draft.custom_cron = s,
            Message::SubmitCreate => {
                let title = self.draft.title.trim().to_string();
                let body = self.draft.body.trim().to_string();
                if body.is_empty() {
                    self.feedback = Some((
                        false,
                        match self.draft.kind {
                            ActionKind::Reminder => fl!("automation-reminder-required"),
                            ActionKind::Agent => fl!("automation-agent-required"),
                            ActionKind::Shell => fl!("automation-shell-required"),
                        },
                    ));
                    return Task::none();
                }
                let (schedule, one_shot) = match self.draft.build_cron() {
                    Ok(v) => v,
                    Err(e) => {
                        self.feedback = Some((false, e));
                        return Task::none();
                    }
                };
                let effective_title = if title.is_empty() {
                    truncate_chars(&body, 40)
                } else {
                    title
                };
                let id = make_unique_slug(
                    &effective_title,
                    self.jobs
                        .as_ref()
                        .and_then(|r| r.as_ref().ok())
                        .map(Vec::as_slice)
                        .unwrap_or(&[]),
                );
                let mut args = vec![
                    id,
                    "--title".to_string(),
                    effective_title,
                    "--schedule".to_string(),
                    schedule,
                ];
                match self.draft.kind {
                    ActionKind::Reminder => {
                        args.push("--notify".to_string());
                        args.push(body);
                    }
                    ActionKind::Agent => {
                        args.push("--prompt".to_string());
                        args.push(body);
                    }
                    ActionKind::Shell => {
                        args.push("--command".to_string());
                        args.push(body);
                    }
                }
                if one_shot {
                    args.push("--once".to_string());
                }
                self.busy = true;
                self.feedback = None;
                return call_cron(endpoint, "add", args, Message::ActionDone);
            }
            Message::ActionDone(Ok(_)) => {
                self.creating = false;
                self.busy = false;
                self.feedback = None;
                return self.load(endpoint);
            }
            Message::ActionDone(Err(e)) => {
                self.busy = false;
                self.feedback = Some((false, e));
            }
            Message::RunNow(id) => {
                self.busy = true;
                self.feedback = Some((true, fl!("tools-running", name = id.as_str())));
                return call_cron(endpoint, "run", vec![id], Message::ActionDone);
            }
            Message::ToggleEnabled(id, currently_enabled) => {
                self.busy = true;
                let cmd = if currently_enabled { "disable" } else { "enable" };
                return call_cron(endpoint, cmd, vec![id], Message::ActionDone);
            }
            Message::Delete(id) => {
                self.busy = true;
                return call_cron(endpoint, "remove", vec![id], Message::ActionDone);
            }
        }
        Task::none()
    }

    pub fn view(&self) -> Element<'_, AppMessage> {
        let p = styles::active();

        let tab_bar = container(
            Row::new()
                .spacing(2)
                .push(seg_btn(
                    fl!("automations-upcoming"),
                    self.tab == ViewTab::Upcoming,
                    wrap(Message::Tab(ViewTab::Upcoming)),
                ))
                .push(seg_btn(
                    fl!("activity-all"),
                    self.tab == ViewTab::All,
                    wrap(Message::Tab(ViewTab::All)),
                )),
        )
        .padding(3)
        .class(theme::Container::custom(move |t| {
            let p = styles::palette(t);
            cosmic::widget::container::Style {
                background: Some(Background::Color(p.secondary)),
                border: Border {
                    radius: 8.0.into(),
                    width: 1.0,
                    color: p.border,
                },
                ..Default::default()
            }
        }));

        let new_btn = button::custom(
            Row::new()
                .spacing(6)
                .align_y(Alignment::Center)
                .push(lucide(if self.creating { icons::X } else { icons::PLUS }, 14))
                .push(medium(if self.creating { fl!("close") } else { fl!("new") }, 13.0)),
        )
        .padding([6, 13])
        .class(styles::btn(if self.creating { Btn::Outline } else { Btn::Primary }))
        .on_press(wrap(Message::ToggleCreator));

        let refresh_btn = button::custom(lucide(icons::REFRESH_CW, 14))
            .padding([7, 9])
            .class(styles::btn(Btn::Ghost))
            .on_press(wrap(Message::Refresh));

        let header = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(semibold(fl!("automations"), 20.0).width(Length::Fill))
            .push(tab_bar)
            .push(refresh_btn)
            .push(new_btn);

        let mut left = Column::new().spacing(18).width(Length::Fill);

        if let Some((ok, msg)) = &self.feedback {
            let color = if *ok { p.ring } else { p.destructive };
            left = left.push(
                container(colored(msg.as_str(), 12.5, color))
                    .padding([8, 12])
                    .width(Length::Fill)
                    .class(theme::Container::custom(move |_| cosmic::widget::container::Style {
                        background: Some(Background::Color(styles::alpha(color, 0.08))),
                        border: Border {
                            radius: 8.0.into(),
                            width: 1.0,
                            color: styles::alpha(color, 0.25),
                        },
                        ..Default::default()
                    })),
            );
        }

        if self.creating {
            left = left.push(self.creator_card());
        }

        let jobs_slice: &[Automation] = match &self.jobs {
            Some(Ok(list)) => list.as_slice(),
            _ => &[],
        };

        match &self.jobs {
            None => {
                left = left.push(
                    container(muted(fl!("loading"), 13.5))
                        .center_x(Length::Fill)
                        .padding([40, 0]),
                );
            }
            Some(Err(e)) => {
                left = left.push(colored(e.as_str(), 13.5, p.destructive));
            }
            Some(Ok(jobs)) => match self.tab {
                ViewTab::Upcoming => left = left.push(self.upcoming_view(jobs)),
                ViewTab::All => left = left.push(self.all_view(jobs)),
            },
        }

        let right_rail = Column::new()
            .spacing(14)
            .width(Length::Fixed(264.0))
            .push(self.mini_calendar(jobs_slice))
            .push(self.summary_rail_card(jobs_slice));

        let workspace = Row::new()
            .spacing(28)
            .align_y(Alignment::Start)
            .push(left)
            .push(right_rail);

        let shell = Column::new()
            .spacing(20)
            .max_width(1040)
            .push(header)
            .push(workspace);

        scrollable(
            container(shell)
                .padding([24, 28])
                .center_x(Length::Fill)
                .width(Length::Fill),
        )
        .height(Length::Fill)
        .into()
    }

    /// Apple Calendar / Fantastical right-rail monthly mini-calendar.
    fn mini_calendar<'a>(&'a self, jobs: &'a [Automation]) -> Element<'a, AppMessage> {
        let p = styles::active();
        let today = Local::now().date_naive();
        let (year, month) = self.cal_ym;
        let first_of_month = NaiveDate::from_ymd_opt(year, month, 1).unwrap_or(today);
        let month_label = fl!(
            "date-month-year",
            month = nth_name(&fl!("months-long"), first_of_month.month0()),
            year = first_of_month.year().to_string()
        );

        let cal_head = Row::new()
            .spacing(4)
            .align_y(Alignment::Center)
            .push(semibold(month_label, 13.5).width(Length::Fill))
            .push(
                button::custom(medium(fl!("today"), 11.0))
                    .padding([3, 7])
                    .class(styles::btn(Btn::Ghost))
                    .on_press(wrap(Message::JumpToday)),
            )
            .push(
                button::custom(lucide(icons::ARROW_LEFT, 13))
                    .padding([4, 5])
                    .class(styles::btn(Btn::Ghost))
                    .on_press(wrap(Message::PrevMonth)),
            )
            .push(
                button::custom(lucide(icons::CHEVRON_RIGHT, 13))
                    .padding([4, 5])
                    .class(styles::btn(Btn::Ghost))
                    .on_press(wrap(Message::NextMonth)),
            );

        // Weekday letters (Sun..Sat)
        let mut dow_row = Row::new().spacing(2).width(Length::Fill);
        for lbl in fl!("weekdays-narrow").split(' ') {
            dow_row = dow_row.push(
                container(colored(lbl.to_string(), 10.5, p.muted_foreground))
                    .width(Length::FillPortion(1))
                    .center_x(Length::Fill),
            );
        }

        let start_offset = first_of_month.weekday().num_days_from_sunday() as i64;
        let grid_start = first_of_month - Duration::days(start_offset);

        let mut grid = Column::new().spacing(4).width(Length::Fill);
        for week in 0..6 {
            let mut row = Row::new().spacing(2).width(Length::Fill);
            for dow in 0..7 {
                let date = grid_start + Duration::days(week * 7 + dow);
                let in_month = date.month() == month && date.year() == year;
                let is_today = date == today;
                let is_selected = self.selected_date == Some(date);
                let has_runs = jobs.iter().any(|j| !j.slots_on_date(date, today).is_empty());

                let num_color = if is_today {
                    Color::WHITE
                } else if is_selected {
                    p.ring
                } else if in_month {
                    p.foreground
                } else {
                    styles::alpha(p.muted_foreground, 0.38)
                };

                let dot_color = if has_runs {
                    if is_today {
                        styles::alpha(Color::WHITE, 0.9)
                    } else if in_month {
                        p.ring
                    } else {
                        styles::alpha(p.ring, 0.35)
                    }
                } else {
                    Color::TRANSPARENT
                };

                let cell_inner = Column::new()
                    .spacing(2)
                    .align_x(Alignment::Center)
                    .push(colored(date.day().to_string(), 12.0, num_color))
                    .push(
                        container(widget::Space::new())
                            .width(Length::Fixed(4.0))
                            .height(Length::Fixed(4.0))
                            .class(theme::Container::custom(move |_| {
                                cosmic::widget::container::Style {
                                    background: Some(Background::Color(dot_color)),
                                    border: Border {
                                        radius: 999.0.into(),
                                        ..Default::default()
                                    },
                                    ..Default::default()
                                }
                            })),
                    );

                let btn = button::custom(container(cell_inner).center_x(Length::Fill))
                    .padding([4, 0])
                    .width(Length::FillPortion(1))
                    .class(theme::Button::Custom {
                        active: Box::new(move |_, t| {
                            let p = styles::palette(t);
                            button::Style {
                                background: if is_today {
                                    Some(Background::Color(p.ring))
                                } else if is_selected {
                                    Some(Background::Color(styles::alpha(
                                        p.ring,
                                        if p.dark { 0.22 } else { 0.12 },
                                    )))
                                } else {
                                    None
                                },
                                text_color: Some(num_color),
                                icon_color: Some(num_color),
                                border_radius: 8.0.into(),
                                border_width: if is_selected && !is_today { 1.0 } else { 0.0 },
                                border_color: p.ring,
                                ..Default::default()
                            }
                        }),
                        hovered: Box::new(move |_, t| {
                            let p = styles::palette(t);
                            button::Style {
                                background: Some(Background::Color(if is_today {
                                    p.ring
                                } else {
                                    p.accent
                                })),
                                text_color: Some(num_color),
                                icon_color: Some(num_color),
                                border_radius: 8.0.into(),
                                border_width: if is_selected && !is_today { 1.0 } else { 0.0 },
                                border_color: p.ring,
                                ..Default::default()
                            }
                        }),
                        pressed: Box::new(move |_, t| {
                            let p = styles::palette(t);
                            button::Style {
                                background: Some(Background::Color(styles::alpha(p.ring, 0.20))),
                                text_color: Some(p.ring),
                                icon_color: Some(p.ring),
                                border_radius: 8.0.into(),
                                ..Default::default()
                            }
                        }),
                        disabled: Box::new(|_| button::Style::default()),
                    })
                    .on_press(wrap(Message::SelectDate(date)));

                row = row.push(btn);
            }
            grid = grid.push(row);
        }

        container(
            Column::new()
                .spacing(10)
                .push(cal_head)
                .push(dow_row)
                .push(grid),
        )
        .padding(14)
        .width(Length::Fill)
        .class(theme::Container::custom(styles::card))
        .into()
    }

    fn summary_rail_card<'a>(&'a self, jobs: &'a [Automation]) -> Element<'a, AppMessage> {
        let p = styles::active();
        let active_count = jobs.iter().filter(|j| j.enabled).count();
        let past_count = jobs.iter().filter(|j| j.is_past()).count();
        let paused_count = jobs.iter().filter(|j| j.is_paused()).count();

        let next_job = jobs
            .iter()
            .filter(|j| j.enabled)
            .filter_map(|j| {
                let ts = j.next_run.as_deref()?;
                let dt = chrono::DateTime::parse_from_rfc3339(ts).ok()?;
                Some((dt.timestamp(), j))
            })
            .min_by_key(|(ts, _)| *ts);

        let stat_row = |label: String, count: usize, filter: StatusFilter| {
            let selected = self.tab == ViewTab::All && self.status_filter == Some(filter);
            let fg = if selected { p.ring } else { p.muted_foreground };
            button::custom(
                Row::new()
                    .align_y(Alignment::Center)
                    .push(colored(label, 12.5, fg).width(Length::Fill))
                    .push(if selected {
                        colored(count.to_string(), 13.0, p.ring)
                    } else {
                        semibold(count.to_string(), 13.0)
                    }),
            )
            .padding([6, 8])
            .width(Length::Fill)
            .class(styles::btn(if selected { Btn::Secondary } else { Btn::Ghost }))
            .on_press(wrap(Message::FilterStatus(filter)))
        };

        let mut col = Column::new()
            .spacing(2)
            .push(stat_row(fl!("automations-active"), active_count, StatusFilter::Active));
        if past_count > 0 {
            col = col.push(stat_row(fl!("automations-past"), past_count, StatusFilter::Past));
        }
        if paused_count > 0 {
            col = col.push(stat_row(fl!("activity-paused"), paused_count, StatusFilter::Paused));
        }
        if let Some((_, job)) = next_job {
            let when = job
                .next_run
                .as_deref()
                .and_then(format_local_iso)
                .unwrap_or_default();
            col = col
                .push(container(hairline()).padding([6, 0]))
                .push(container(colored(fl!("automations-next-up"), 11.0, p.muted_foreground)).padding([0, 8]))
                .push(container(medium(truncate_chars(&job.title, 32), 13.0)).padding([0, 8]))
                .push(container(colored(when, 12.0, p.ring)).padding([0, 8]));
        }

        container(col)
            .padding([8, 6])
            .width(Length::Fill)
            .class(theme::Container::custom(styles::card))
            .into()
    }

    /// Things 3 Upcoming-inspired borderless chronological schedule.
    fn upcoming_view<'a>(&'a self, jobs: &'a [Automation]) -> Element<'a, AppMessage> {
        let p = styles::active();
        let today = Local::now().date_naive();

        let target_dates: Vec<NaiveDate> = match self.selected_date {
            Some(d) => vec![d],
            None => (0..7).map(|i| today + Duration::days(i)).collect(),
        };

        let mut col = Column::new().spacing(20).width(Length::Fill);

        if let Some(d) = self.selected_date {
            let banner = Row::new()
                .spacing(8)
                .align_y(Alignment::Center)
                .push(colored(
                    fl!(
                        "date-full",
                        weekday = weekday_name(d),
                        month = nth_name(&fl!("months-long"), d.month0()),
                        day = d.day(),
                        year = d.year().to_string()
                    ),
                    12.5,
                    p.muted_foreground,
                ))
                .push(
                    button::custom(colored(fl!("automations-show-upcoming"), 12.0, p.ring))
                        .padding([2, 6])
                        .class(styles::btn(Btn::Ghost))
                        .on_press(wrap(Message::ClearDateFilter)),
                );
            col = col.push(banner);
        }

        let mut rendered_any = false;
        for date in target_dates {
            let mut entries: Vec<(u32, String, &'a Automation)> = Vec::new();
            for job in jobs {
                for slot in job.slots_on_date(date, today) {
                    entries.push((slot.sort_key, slot.time_label, job));
                }
            }
            entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.title.cmp(&b.2.title)));

            if entries.is_empty() && self.selected_date.is_none() {
                continue;
            }
            rendered_any = true;

            let day_num = date.day().to_string();
            let weekday = weekday_name(date);
            let day_label = if date == today {
                format!("{} · {weekday}", fl!("today"))
            } else if date == today + Duration::days(1) {
                format!("{} · {weekday}", fl!("tomorrow"))
            } else {
                format!("{weekday} · {}", month_day(date.month(), date.day()))
            };

            let day_header = Column::new()
                .spacing(6)
                .push(
                    Row::new()
                        .spacing(10)
                        .align_y(Alignment::End)
                        .push(colored(
                            day_num,
                            20.0,
                            if date == today { p.ring } else { p.foreground },
                        ))
                        .push(colored(day_label, 13.5, p.muted_foreground)),
                )
                .push(hairline());

            let mut day_section = Column::new().spacing(2).push(day_header);

            if entries.is_empty() {
                day_section = day_section.push(
                    container(muted(fl!("automations-nothing"), 13.0))
                        .padding([18, 4]),
                );
            } else {
                for (_, time_label, job) in entries {
                    let expand_key = format!("{}:{}:{}", date.format("%Y%m%d"), time_label, job.id);
                    day_section = day_section.push(self.agenda_row(
                        expand_key,
                        Some(time_label),
                        job,
                    ));
                }
            }

            col = col.push(day_section);
        }

        if !rendered_any {
            let mut actions = Row::new().spacing(8).align_y(Alignment::Center).push(
                button::custom(
                    Row::new()
                        .spacing(5)
                        .align_y(Alignment::Center)
                        .push(lucide(icons::PLUS, 13))
                        .push(medium(fl!("automation-new"), 12.5)),
                )
                .padding([6, 12])
                .class(styles::btn(Btn::Outline))
                .on_press(wrap(Message::ToggleCreator)),
            );
            if !jobs.is_empty() {
                actions = actions.push(
                    button::custom(medium(count_label(fl!("automations-view-all"), jobs.len()), 12.5))
                        .padding([6, 12])
                        .class(styles::btn(Btn::Ghost))
                        .on_press(wrap(Message::Tab(ViewTab::All))),
                );
            }
            let empty_inner = Column::new()
                .spacing(10)
                .align_x(Alignment::Center)
                .push(lucide(icons::CLOCK, 22))
                .push(muted(fl!("automations-none-upcoming"), 13.5))
                .push(actions);
            col = col.push(
                container(empty_inner)
                    .center_x(Length::Fill)
                    .padding([48, 16])
                    .width(Length::Fill),
            );
        }

        col.into()
    }

    /// ChatGPT Scheduled Tasks / Codex App Automations list view.
    fn all_view<'a>(&'a self, jobs: &'a [Automation]) -> Element<'a, AppMessage> {
        let p = styles::active();
        if jobs.is_empty() {
            let empty_inner = Column::new()
                .spacing(10)
                .align_x(Alignment::Center)
                .push(lucide(icons::CLOCK, 24))
                .push(muted(fl!("automations-empty"), 14.0))
                .push(
                    button::custom(
                        Row::new()
                            .spacing(5)
                            .align_y(Alignment::Center)
                            .push(lucide(icons::PLUS, 13))
                            .push(medium(fl!("automation-new"), 13.0)),
                    )
                    .padding([7, 14])
                    .class(styles::btn(Btn::Primary))
                    .on_press(wrap(Message::ToggleCreator)),
                );
            return container(empty_inner)
                .center_x(Length::Fill)
                .padding([48, 16])
                .width(Length::Fill)
                .into();
        }

        let active: Vec<&Automation> = jobs.iter().filter(|j| j.enabled).collect();
        let past: Vec<&Automation> = jobs.iter().filter(|j| j.is_past()).collect();
        let paused: Vec<&Automation> = jobs.iter().filter(|j| j.is_paused()).collect();

        let mut col = Column::new().spacing(22).width(Length::Fill);

        if let Some(filter) = self.status_filter {
            let name = match filter {
                StatusFilter::Active => fl!("automations-active"),
                StatusFilter::Past => fl!("automations-past"),
                StatusFilter::Paused => fl!("activity-paused"),
            };
            col = col.push(
                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(colored(name, 12.5, p.muted_foreground))
                    .push(
                        button::custom(colored(fl!("automations-show-all"), 12.0, p.ring))
                            .padding([2, 6])
                            .class(styles::btn(Btn::Ghost))
                            .on_press(wrap(Message::ClearStatusFilter)),
                    ),
            );
        }

        let show_active = matches!(self.status_filter, None | Some(StatusFilter::Active));
        let show_past = matches!(self.status_filter, None | Some(StatusFilter::Past));
        let show_paused = matches!(self.status_filter, None | Some(StatusFilter::Paused));

        let mut shown = false;
        if show_active && !active.is_empty() {
            shown = true;
            let mut sec = Column::new().spacing(2).push(
                Column::new()
                    .spacing(6)
                    .push(colored(count_label(fl!("automations-active"), active.len()), 12.0, p.muted_foreground))
                    .push(hairline()),
            );
            for job in active {
                sec = sec.push(self.agenda_row(format!("all:{}", job.id), None, job));
            }
            col = col.push(sec);
        }

        if show_past && !past.is_empty() {
            shown = true;
            let mut sec = Column::new().spacing(2).push(
                Column::new()
                    .spacing(6)
                    .push(colored(count_label(fl!("automations-past"), past.len()), 12.0, p.muted_foreground))
                    .push(hairline()),
            );
            for job in past {
                sec = sec.push(self.agenda_row(format!("all:{}", job.id), None, job));
            }
            col = col.push(sec);
        }

        if show_paused && !paused.is_empty() {
            shown = true;
            let mut sec = Column::new().spacing(2).push(
                Column::new()
                    .spacing(6)
                    .push(colored(count_label(fl!("activity-paused"), paused.len()), 12.0, p.muted_foreground))
                    .push(hairline()),
            );
            for job in paused {
                sec = sec.push(self.agenda_row(format!("all:{}", job.id), None, job));
            }
            col = col.push(sec);
        }

        if !shown {
            let label = match self.status_filter {
                Some(StatusFilter::Active) => fl!("automations-none-active"),
                Some(StatusFilter::Past) => fl!("automations-none-past"),
                Some(StatusFilter::Paused) => fl!("automations-none-paused"),
                None => fl!("automations-empty"),
            };
            col = col.push(
                container(muted(label, 13.5))
                    .center_x(Length::Fill)
                    .padding([36, 16])
                    .width(Length::Fill),
            );
        }

        col.into()
    }

    /// Quiet borderless row that expands cleanly in place when clicked.
    fn agenda_row<'a>(
        &'a self,
        expand_key: String,
        time_slot: Option<String>,
        job: &'a Automation,
    ) -> Element<'a, AppMessage> {
        let p = styles::active();
        let open = self.expanded.contains(&expand_key);

        let dot_color = if !job.enabled {
            p.muted_foreground
        } else if job.last_status.as_deref() == Some("failed") {
            p.destructive
        } else if job.is_reminder() {
            AMBER
        } else if job.is_agent() {
            p.ring
        } else {
            EMERALD
        };

        let dot = container(widget::Space::new())
            .width(Length::Fixed(7.0))
            .height(Length::Fixed(7.0))
            .class(theme::Container::custom(move |_| cosmic::widget::container::Style {
                background: Some(Background::Color(dot_color)),
                border: Border { radius: 999.0.into(), ..Default::default() },
                ..Default::default()
            }));

        let mut row = Row::new().spacing(12).align_y(Alignment::Center);

        if let Some(time_str) = time_slot {
            row = row.push(
                container(
                    text(time_str)
                        .size(13.0)
                        .font(Font {
                            family: cosmic::iced::font::Family::Monospace,
                            weight: cosmic::iced::font::Weight::Medium,
                            ..Font::DEFAULT
                        })
                        .class(theme::Text::Color(p.muted_foreground)),
                )
                .width(Length::Fixed(64.0)),
            );
        }

        let subtitle = if open {
            human_schedule(&job.schedule, job.one_shot)
        } else {
            let sched = human_schedule(&job.schedule, job.one_shot);
            let prev = truncate_chars(job.preview(), 78);
            if !sched.is_empty() {
                format!("{sched} · {prev}")
            } else {
                prev
            }
        };

        let title_col = Column::new()
            .spacing(2)
            .width(Length::Fill)
            .push(medium(job.title.as_str(), 14.0))
            .push(muted(subtitle, 12.0));

        let click_main = button::custom(
            Row::new()
                .spacing(10)
                .align_y(Alignment::Center)
                .width(Length::Fill)
                .push(dot)
                .push(title_col),
        )
        .padding([8, 4])
        .width(Length::Fill)
        .class(styles::btn(Btn::Ghost))
        .on_press(wrap(Message::ToggleExpand(expand_key)));

        row = row
            .push(click_main)
            .push(toggle_switch(
                job.enabled,
                wrap(Message::ToggleEnabled(job.id.clone(), job.enabled)),
            ));

        if !open {
            return Column::new()
                .push(container(row).padding([2, 4]).width(Length::Fill))
                .push(hairline())
                .into();
        }

        // In-place expanded card (Things 3 style)
        let mut detail = Column::new().spacing(10).push(row);

        detail = detail.push(
            container(text(job.preview()).size(13.0))
                .padding([8, 12])
                .width(Length::Fill)
                .class(theme::Container::custom(move |t| {
                    let p = styles::palette(t);
                    cosmic::widget::container::Style {
                        background: Some(Background::Color(p.secondary)),
                        border: Border { radius: 8.0.into(), ..Default::default() },
                        ..Default::default()
                    }
                })),
        );

        let mut meta_parts = Vec::new();
        if job.enabled {
            if let Some(next) = job.next_run.as_deref().and_then(format_local_iso) {
                meta_parts.push(fl!("automation-next", time = next));
            }
        }
        if let Some(status) = job.last_status.as_deref() {
            let when = job
                .last_finished
                .as_deref()
                .and_then(format_local_iso)
                .unwrap_or_default();
            let label = match status {
                "success" => if when.is_empty() { fl!("activity-completed") } else { fl!("automation-ran", time = when) },
                "failed" => if when.is_empty() { fl!("automation-failed") } else { fl!("automation-failed-at", time = when) },
                "timeout" => if when.is_empty() { fl!("automation-timed-out") } else { fl!("automation-timed-out-at", time = when) },
                other => if when.is_empty() { other.to_string() } else { format!("{other} · {when}") },
            };
            meta_parts.push(label);
        }

        let meta_color = if matches!(job.last_status.as_deref(), Some("failed" | "timeout")) {
            AMBER
        } else {
            p.muted_foreground
        };

        let mut footer = Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(colored(meta_parts.join(" · "), 12.0, meta_color).width(Length::Fill));
        if let Some(sid) = job.last_session_id() {
            footer = footer.push(
                button::custom(
                    Row::new()
                        .spacing(5)
                        .align_y(Alignment::Center)
                        .push(medium(fl!("automation-view-result"), 12.0))
                        .push(lucide(icons::EXTERNAL_LINK, 11)),
                )
                .padding([5, 10])
                .class(styles::btn(Btn::Outline))
                .on_press(AppMessage::AppControl(crate::overlay::AppCommand::OpenSession(
                    Some(sid.to_string()),
                ))),
            );
        }
        footer = footer
            .push(
                button::custom(
                    Row::new()
                        .spacing(5)
                        .align_y(Alignment::Center)
                        .push(lucide(icons::PLAY, 12))
                        .push(medium(fl!("automation-run-now"), 12.0)),
                )
                .padding([5, 10])
                .class(styles::btn(Btn::Outline))
                .on_press(wrap(Message::RunNow(job.id.clone()))),
            )
            .push(
                button::custom(lucide(icons::TRASH_2, 13))
                    .padding([6, 8])
                    .class(styles::btn(Btn::Ghost))
                    .on_press(wrap(Message::Delete(job.id.clone()))),
            );
        detail = detail.push(footer);

        // Hide internal agent queue/session IDs from users; only show raw
        // output for failures or shell command stdout/stderr.
        let show_output = matches!(job.last_status.as_deref(), Some("failed" | "timeout"))
            || job.is_shell();
        if show_output && let Some(out) = &job.last_output {
            detail = detail.push(
                container(text(out.as_str()).size(11.5).font(Font::MONOSPACE))
                    .padding([8, 10])
                    .width(Length::Fill)
                    .class(theme::Container::custom(styles::code_block)),
            );
        }

        container(
            container(detail)
                .padding([10, 14])
                .width(Length::Fill)
                .class(theme::Container::custom(styles::card)),
        )
        .padding([6, 0])
        .width(Length::Fill)
        .into()
    }

    fn creator_card(&self) -> Element<'_, AppMessage> {
        let p = styles::active();

        let kind_bar = Row::new()
            .spacing(4)
            .push(pill_btn(
                fl!("automation-reminder"),
                self.draft.kind == ActionKind::Reminder,
                wrap(Message::ActionKind(ActionKind::Reminder)),
            ))
            .push(pill_btn(
                "Yu Agent".to_string(),
                self.draft.kind == ActionKind::Agent,
                wrap(Message::ActionKind(ActionKind::Agent)),
            ))
            .push(pill_btn(
                fl!("automation-shell"),
                self.draft.kind == ActionKind::Shell,
                wrap(Message::ActionKind(ActionKind::Shell)),
            ));

        let title_input = text_input::text_input(fl!("name"), &self.draft.title)
            .on_input(|s| wrap(Message::TitleChanged(s)))
            .size(13.5)
            .padding([8, 12])
            .style(styles::input());

        let body_placeholder = match self.draft.kind {
            ActionKind::Reminder => fl!("automation-reminder-placeholder"),
            ActionKind::Agent => fl!("automation-agent-placeholder"),
            ActionKind::Shell => fl!("automation-shell-placeholder"),
        };
        let body_input = text_input::text_input(body_placeholder, &self.draft.body)
            .on_input(|s| wrap(Message::BodyChanged(s)))
            .on_submit(|_| wrap(Message::SubmitCreate))
            .size(13.5)
            .padding([8, 12])
            .style(styles::input());

        let cadence_row = Row::new()
            .spacing(6)
            .push(pill_btn(fl!("cadence-daily"), self.draft.cadence == Cadence::Daily, wrap(Message::Cadence(Cadence::Daily))))
            .push(pill_btn(fl!("cadence-weekdays"), self.draft.cadence == Cadence::Weekdays, wrap(Message::Cadence(Cadence::Weekdays))))
            .push(pill_btn(fl!("cadence-weekly"), self.draft.cadence == Cadence::Weekly, wrap(Message::Cadence(Cadence::Weekly))))
            .push(pill_btn(fl!("cadence-interval"), self.draft.cadence == Cadence::Interval, wrap(Message::Cadence(Cadence::Interval))))
            .push(pill_btn(fl!("cadence-once"), self.draft.cadence == Cadence::Once, wrap(Message::Cadence(Cadence::Once))))
            .push(pill_btn(fl!("cadence-custom"), self.draft.cadence == Cadence::Custom, wrap(Message::Cadence(Cadence::Custom))));

        let time_picker = Row::new()
            .spacing(6)
            .align_y(Alignment::Center)
            .push(lucide(icons::CLOCK, 14))
            .push(
                text_input::text_input("09", &self.draft.hour)
                    .on_input(|s| wrap(Message::HourChanged(s)))
                    .size(13.5)
                    .padding([6, 8])
                    .width(Length::Fixed(46.0))
                    .style(styles::input()),
            )
            .push(semibold(":", 14.0))
            .push(
                text_input::text_input("00", &self.draft.minute)
                    .on_input(|s| wrap(Message::MinuteChanged(s)))
                    .size(13.5)
                    .padding([6, 8])
                    .width(Length::Fixed(46.0))
                    .style(styles::input()),
            );

        let schedule_controls: Element<'_, AppMessage> = match self.draft.cadence {
            Cadence::Daily | Cadence::Weekdays => time_picker.into(),
            Cadence::Weekly => {
                let mut days = Row::new().spacing(4);
                for (i, lbl) in fl!("weekdays-short").split(' ').enumerate() {
                    days = days.push(pill_btn(
                        lbl.to_string(),
                        self.draft.weekdays[i],
                        wrap(Message::ToggleWeekday(i as u8)),
                    ));
                }
                Row::new()
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .push(days)
                    .push(time_picker)
                    .into()
            }
            Cadence::Interval => Row::new()
                .spacing(6)
                .push(pill_btn(fl!("duration-minutes", count = 15), self.draft.interval_mins == 15, wrap(Message::IntervalMins(15))))
                .push(pill_btn(fl!("duration-minutes", count = 30), self.draft.interval_mins == 30, wrap(Message::IntervalMins(30))))
                .push(pill_btn(fl!("duration-hours", count = 1), self.draft.interval_mins == 60, wrap(Message::IntervalMins(60))))
                .push(pill_btn(fl!("duration-hours", count = 2), self.draft.interval_mins == 120, wrap(Message::IntervalMins(120))))
                .push(pill_btn(fl!("duration-hours", count = 6), self.draft.interval_mins == 360, wrap(Message::IntervalMins(360))))
                .into(),
            Cadence::Once => {
                let today = Local::now().date_naive();
                let mut days = Row::new().spacing(4);
                for offset in 0..4i64 {
                    let d = today + Duration::days(offset);
                    let lbl = match offset {
                        0 => fl!("today"),
                        1 => fl!("tomorrow"),
                        _ => fl!(
                            "date-weekday-day",
                            weekday = nth_name(
                                &fl!("weekdays-short"),
                                d.weekday().num_days_from_sunday()
                            ),
                            day = d.day()
                        ),
                    };
                    days = days.push(pill_btn(
                        lbl,
                        self.draft.once_date == d,
                        wrap(Message::OnceDate(d)),
                    ));
                }
                Row::new()
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .push(days)
                    .push(time_picker)
                    .into()
            }
            Cadence::Custom => text_input::text_input("0 9 * * 1-5", &self.draft.custom_cron)
                .on_input(|s| wrap(Message::CustomCronChanged(s)))
                .size(13.0)
                .padding([7, 10])
                .width(Length::Fixed(220.0))
                .style(styles::input())
                .into(),
        };

        let footer = Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(colored(self.draft.summary(), 12.5, p.muted_foreground).width(Length::Fill))
            .push(
                button::custom(medium(fl!("cancel"), 13.0))
                    .padding([6, 12])
                    .class(styles::btn(Btn::Ghost))
                    .on_press(wrap(Message::ToggleCreator)),
            )
            .push(
                button::custom(medium(if self.busy { fl!("creating") } else { fl!("create") }, 13.0))
                    .padding([6, 14])
                    .class(styles::btn(Btn::Primary))
                    .on_press_maybe((!self.busy).then(|| wrap(Message::SubmitCreate))),
            );

        let body = Column::new()
            .spacing(12)
            .push(
                Row::new()
                    .align_y(Alignment::Center)
                    .push(semibold(fl!("automation-new"), 15.0).width(Length::Fill))
                    .push(kind_bar),
            )
            .push(title_input)
            .push(body_input)
            .push(cadence_row)
            .push(schedule_controls)
            .push(footer);

        container(body)
            .padding(18)
            .width(Length::Fill)
            .class(theme::Container::custom(move |t| {
                let p = styles::palette(t);
                cosmic::widget::container::Style {
                    background: Some(Background::Color(p.card)),
                    border: Border {
                        radius: 12.0.into(),
                        width: 1.0,
                        color: styles::alpha(p.ring, 0.40),
                    },
                    shadow: Shadow {
                        color: Color { r: 0.0, g: 0.0, b: 0.0, a: if p.dark { 0.25 } else { 0.06 } },
                        offset: Vector::new(0.0, 2.0),
                        blur_radius: 10.0,
                    },
                    ..Default::default()
                }
            }))
            .into()
    }
}

/// Crisp iOS / ChatGPT Tasks pill toggle switch.
pub(crate) fn toggle_switch<'a>(on: bool, msg: AppMessage) -> Element<'a, AppMessage> {
    let knob = container(widget::Space::new())
        .width(Length::Fixed(14.0))
        .height(Length::Fixed(14.0))
        .class(theme::Container::custom(|_| cosmic::widget::container::Style {
            background: Some(Background::Color(Color::WHITE)),
            border: Border { radius: 999.0.into(), ..Default::default() },
            shadow: Shadow {
                color: Color { r: 0.0, g: 0.0, b: 0.0, a: 0.18 },
                offset: Vector::new(0.0, 1.0),
                blur_radius: 2.0,
            },
            ..Default::default()
        }));

    let mut track = Row::new()
        .width(Length::Fixed(34.0))
        .height(Length::Fixed(18.0))
        .align_y(Alignment::Center);
    if on {
        track = track.push(widget::Space::new().width(Length::Fill)).push(knob);
    } else {
        track = track.push(knob).push(widget::Space::new().width(Length::Fill));
    }

    button::custom(container(track).padding([0, 2]))
        .padding(0)
        .class(theme::Button::Custom {
            active: Box::new(move |_, t| {
                let p = styles::palette(t);
                button::Style {
                    background: Some(Background::Color(if on {
                        p.ring
                    } else {
                        styles::alpha(p.muted_foreground, if p.dark { 0.35 } else { 0.28 })
                    })),
                    border_radius: 999.0.into(),
                    ..Default::default()
                }
            }),
            hovered: Box::new(move |_, t| {
                let p = styles::palette(t);
                button::Style {
                    background: Some(Background::Color(if on {
                        styles::alpha(p.ring, 0.9)
                    } else {
                        styles::alpha(p.muted_foreground, 0.42)
                    })),
                    border_radius: 999.0.into(),
                    ..Default::default()
                }
            }),
            pressed: Box::new(move |_, t| {
                let p = styles::palette(t);
                button::Style {
                    background: Some(Background::Color(p.ring)),
                    border_radius: 999.0.into(),
                    ..Default::default()
                }
            }),
            disabled: Box::new(|_| button::Style::default()),
        })
        .on_press(msg)
        .into()
}

fn hairline<'a>() -> Element<'a, AppMessage> {
    container(widget::Space::new())
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .class(theme::Container::custom(styles::rule))
        .into()
}

fn seg_btn<'a>(label: String, active: bool, msg: AppMessage) -> Element<'a, AppMessage> {
    button::custom(medium(label, 12.5))
        .padding([5, 12])
        .class(theme::Button::Custom {
            active: Box::new(move |_, t| {
                let p = styles::palette(t);
                let tc = if active { p.foreground } else { p.muted_foreground };
                button::Style {
                    background: active.then_some(Background::Color(p.card)),
                    text_color: Some(tc),
                    icon_color: Some(tc),
                    border_radius: 6.0.into(),
                    ..Default::default()
                }
            }),
            hovered: Box::new(move |_, t| {
                let p = styles::palette(t);
                button::Style {
                    background: Some(Background::Color(if active { p.card } else { p.accent })),
                    text_color: Some(p.foreground),
                    icon_color: Some(p.foreground),
                    border_radius: 6.0.into(),
                    ..Default::default()
                }
            }),
            pressed: Box::new(|_, t| {
                let p = styles::palette(t);
                button::Style {
                    background: Some(Background::Color(p.card)),
                    text_color: Some(p.foreground),
                    icon_color: Some(p.foreground),
                    border_radius: 6.0.into(),
                    ..Default::default()
                }
            }),
            disabled: Box::new(|t| {
                let tc = styles::palette(t).muted_foreground;
                button::Style {
                    text_color: Some(tc),
                    icon_color: Some(tc),
                    ..Default::default()
                }
            }),
        })
        .on_press(msg)
        .into()
}

fn pill_btn<'a>(label: String, active: bool, msg: AppMessage) -> Element<'a, AppMessage> {
    button::custom(medium(label, 12.0))
        .padding([5, 10])
        .class(theme::Button::Custom {
            active: Box::new(move |_, t| {
                let p = styles::palette(t);
                let tc = if active { p.ring } else { p.muted_foreground };
                button::Style {
                    background: Some(Background::Color(if active {
                        styles::alpha(p.ring, if p.dark { 0.22 } else { 0.12 })
                    } else {
                        p.secondary
                    })),
                    text_color: Some(tc),
                    icon_color: Some(tc),
                    border_radius: 7.0.into(),
                    border_width: 1.0,
                    border_color: if active { p.ring } else { p.border },
                    ..Default::default()
                }
            }),
            hovered: Box::new(move |_, t| {
                let p = styles::palette(t);
                let tc = if active { p.ring } else { p.foreground };
                button::Style {
                    background: Some(Background::Color(if active {
                        styles::alpha(p.ring, 0.22)
                    } else {
                        p.accent
                    })),
                    text_color: Some(tc),
                    icon_color: Some(tc),
                    border_radius: 7.0.into(),
                    border_width: 1.0,
                    border_color: if active { p.ring } else { p.border },
                    ..Default::default()
                }
            }),
            pressed: Box::new(|_, t| {
                let p = styles::palette(t);
                button::Style {
                    background: Some(Background::Color(styles::alpha(p.ring, 0.18))),
                    text_color: Some(p.ring),
                    icon_color: Some(p.ring),
                    border_radius: 7.0.into(),
                    border_width: 1.0,
                    border_color: p.ring,
                    ..Default::default()
                }
            }),
            disabled: Box::new(|t| {
                let tc = styles::palette(t).muted_foreground;
                button::Style {
                    text_color: Some(tc),
                    icon_color: Some(tc),
                    ..Default::default()
                }
            }),
        })
        .on_press(msg)
        .into()
}

// ---------------------------------------------------------------------------
// Local 5-field cron evaluator for the monthly calendar & upcoming timeline
// ---------------------------------------------------------------------------

fn cron_times_on_date(schedule: &str, date: NaiveDate) -> Vec<(u32, u32)> {
    let fields: Vec<&str> = schedule.split_whitespace().collect();
    if fields.len() != 5 {
        return Vec::new();
    }
    if !field_matches(fields[3], date.month(), 1, 12) {
        return Vec::new();
    }
    let dom_wild = fields[2] == "*";
    let dow_wild = fields[4] == "*";
    let dom_ok = field_matches(fields[2], date.day(), 1, 31);
    let dow_ok = field_matches(fields[4], date.weekday().num_days_from_sunday(), 0, 6);
    let day_ok = match (dom_wild, dow_wild) {
        (true, true) => true,
        (false, true) => dom_ok,
        (true, false) => dow_ok,
        (false, false) => dom_ok || dow_ok,
    };
    if !day_ok {
        return Vec::new();
    }
    let hours: Vec<u32> = (0..24)
        .filter(|&h| field_matches(fields[1], h, 0, 23))
        .collect();
    let mins: Vec<u32> = (0..60)
        .filter(|&m| field_matches(fields[0], m, 0, 59))
        .collect();
    let mut out = Vec::new();
    for h in hours {
        for &m in &mins {
            out.push((h, m));
            if out.len() > 5 {
                return out;
            }
        }
    }
    out
}

fn field_matches(field: &str, value: u32, min: u32, max: u32) -> bool {
    field.split(',').any(|item| item_matches(item, value, min, max))
}

fn item_matches(item: &str, value: u32, min: u32, max: u32) -> bool {
    if item == "*" {
        return true;
    }
    if let Some((range_part, step_str)) = item.split_once('/') {
        let Ok(step) = step_str.parse::<u32>() else { return false };
        if step == 0 {
            return false;
        }
        let (start, end) = if range_part == "*" {
            (min, max)
        } else if let Some((lo, hi)) = range_part.split_once('-') {
            match (lo.parse::<u32>(), hi.parse::<u32>()) {
                (Ok(l), Ok(h)) => (l, h),
                _ => return false,
            }
        } else {
            match range_part.parse::<u32>() {
                Ok(s) => (s, max),
                _ => return false,
            }
        };
        return value >= start && value <= end && (value - start).is_multiple_of(step);
    }
    if let Some((lo, hi)) = item.split_once('-') {
        return match (lo.parse::<u32>(), hi.parse::<u32>()) {
            (Ok(l), Ok(h)) => value >= l && value <= h,
            _ => false,
        };
    }
    item.parse::<u32>().ok() == Some(value)
}

fn weekday_name(date: NaiveDate) -> String {
    nth_name(&fl!("weekdays-long"), date.weekday().num_days_from_sunday())
}

fn count_label(label: String, count: usize) -> String {
    fl!("label-count", label = label, count = count)
}

fn truncate_chars(s: &str, max: usize) -> String {
    let single = s.replace('\n', " ");
    let mut chars = single.chars();
    let head: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

fn make_unique_slug(title: &str, existing: &[Automation]) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in title.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
        if slug.len() >= 28 {
            break;
        }
    }
    let base = slug.trim_matches('-').to_string();
    let base = if base.is_empty() {
        format!("auto-{}", &uuid::Uuid::new_v4().simple().to_string()[..6])
    } else {
        base
    };
    if !existing.iter().any(|j| j.id == base) {
        return base;
    }
    for n in 2..99 {
        let candidate = format!("{base}-{n}");
        if !existing.iter().any(|j| j.id == candidate) {
            return candidate;
        }
    }
    format!("{base}-{}", &uuid::Uuid::new_v4().simple().to_string()[..4])
}

fn human_schedule(expr: &str, one_shot: bool) -> String {
    let parts: Vec<&str> = expr.split_whitespace().collect();
    if parts.len() != 5 {
        return expr.to_string();
    }
    let (min, hour, dom, mon, dow) = (parts[0], parts[1], parts[2], parts[3], parts[4]);
    if let (Ok(m), Ok(h)) = (min.parse::<u32>(), hour.parse::<u32>()) {
        let hm = format!("{h:02}:{m:02}");
        if one_shot && dom != "*" && mon != "*" {
            return fl!("schedule-once", month = mon, day = dom, time = hm);
        }
        if dom == "*" && mon == "*" {
            return fl!("schedule-days", days = cadence_days(dow), time = hm);
        }
        if dow == "*" && mon == "*" {
            return fl!("schedule-monthly", day = dom, time = hm);
        }
    }
    if let Some(step) = min.strip_prefix("*/") {
        if hour == "*" && dom == "*" && mon == "*" && dow == "*" {
            return fl!("schedule-minutes", count = step);
        }
    }
    if min == "0" && dom == "*" && mon == "*" && dow == "*" {
        if hour == "*" {
            return fl!("schedule-hours", count = 1);
        }
        if let Some(step) = hour.strip_prefix("*/").and_then(|step| step.parse::<u32>().ok()) {
            return fl!("schedule-hours", count = step);
        }
    }
    expr.to_string()
}

fn short_cadence_badge(expr: &str, one_shot: bool) -> String {
    if one_shot {
        return fl!("cadence-once");
    }
    let parts: Vec<&str> = expr.split_whitespace().collect();
    if parts.len() != 5 {
        return expr.to_string();
    }
    let (min, hour, dom, mon, dow) = (parts[0], parts[1], parts[2], parts[3], parts[4]);
    if let Some(step) = min.strip_prefix("*/") {
        if hour == "*" && dom == "*" && mon == "*" && dow == "*" {
            return fl!("cadence-minutes", count = step);
        }
    }
    if min == "0" && dom == "*" && mon == "*" && dow == "*" {
        if hour == "*" {
            return fl!("cadence-hourly");
        }
        if let Some(step) = hour.strip_prefix("*/") {
            return fl!("cadence-hours", count = step);
        }
    }
    if dom == "*" && mon == "*" {
        return cadence_days(dow);
    }
    fl!("cadence-scheduled")
}

fn cadence_days(dow: &str) -> String {
    match dow {
        "*" => fl!("cadence-daily"),
        "1-5" => fl!("cadence-weekdays"),
        "0,6" | "6,0" => fl!("cadence-weekends"),
        days => format_weekdays(days),
    }
}

fn format_weekdays(raw: &str) -> String {
    let names = fl!("weekdays-short");
    let mut out = Vec::new();
    for tok in raw.split(',') {
        if let Ok(n) = tok.parse::<u32>() {
            out.push(nth_name(&names, n % 7));
        } else {
            return raw.to_string();
        }
    }
    if out.is_empty() {
        raw.to_string()
    } else {
        out.join(fl!("list-separator").as_str())
    }
}

fn format_local_iso(raw: &str) -> Option<String> {
    let dt = chrono::DateTime::parse_from_rfc3339(raw).ok()?;
    let local = dt.with_timezone(&Local);
    let today = Local::now().date_naive();
    let d = local.date_naive();
    let day = if d == today {
        fl!("today")
    } else if d == today + Duration::days(1) {
        fl!("tomorrow")
    } else {
        month_day(d.month(), d.day())
    };
    Some(format!("{day} {}", local.format("%H:%M")))
}
