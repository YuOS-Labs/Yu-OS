use crate::{Message as AppMessage, bridge, fl};
use yuos_agent_protocol::{BridgeEndpoint, nearby::*};
use cosmic::{
    Element,
    app::Task,
    iced::{Alignment, Length, widget::text::LineHeight},
    theme,
    widget::{self, Column, Row, Space, container, scrollable, text},
};
use crate::pages::{hrule, md_button, text_field};
use crate::styles::{self, Btn};
use crate::views::{colored, medium, muted, semibold};

#[derive(Debug, Clone)]
pub enum Message {
    Show,
    Close,
    Refresh,
    Poll,
    PickFile,
    ClearFiles,
    ToggleDisruption,
    Seconds(String),
    Peer(String),
    Open(bool),
    Send,
    Action(NearbyAction),
    RemoveFile(String),
    Upload(String),
    FileChosen(u64, Result<Option<String>, String>),
    Fetched(u64, Result<Box<NearbyView>, String>),
}

pub struct Nearby {
    visible: bool,
    generation: u64,
    busy: bool,
    error: Option<String>,
    view: Option<NearbyView>,
    seconds: String,
    disruption: bool,
    files: Vec<String>,
    uploads: Vec<String>,
    peer: Option<String>,
}
impl Default for Nearby {
    fn default() -> Self {
        Self {
            visible: false,
            generation: 0,
            busy: false,
            error: None,
            view: None,
            seconds: "300".into(),
            disruption: false,
            files: Vec::new(),
            uploads: Vec::new(),
            peer: None,
        }
    }
}
impl Nearby {
    pub fn show(&mut self) {
        self.visible = true;
    }
    pub fn is_visible(&self) -> bool {
        self.visible
    }
    pub fn hide(&mut self) {
        self.visible = false;
        self.generation = self.generation.wrapping_add(1);
        self.busy = false;
    }
    pub fn update(
        &mut self,
        message: Message,
        endpoint: Option<BridgeEndpoint>,
    ) -> Task<AppMessage> {
        match message {
            Message::Close => {
                self.hide();
                return Task::none();
            }
            Message::Show => {
                self.visible = true;
                return self.update(Message::Refresh, endpoint);
            }
            Message::Fetched(generation, result) if generation == self.generation => {
                self.busy = false;
                match result {
                    Ok(view) => {
                        if self
                            .view
                            .as_ref()
                            .is_none_or(|old| old.probe.mode != view.probe.mode)
                            || view.session.as_ref().is_some_and(|session| {
                                matches!(
                                    session.phase,
                                    SessionPhase::Ended
                                        | SessionPhase::Failed
                                        | SessionPhase::Interrupted
                                )
                            })
                        {
                            self.disruption = false;
                        }
                        if self
                            .view
                            .as_ref()
                            .and_then(|old| old.session.as_ref())
                            .map(|s| &s.id)
                            != view.session.as_ref().map(|s| &s.id)
                        {
                            self.peer = None;
                        }
                        self.uploads.retain(|id| view.uploads.iter().any(|item| &item.id == id && item.ready));
                        self.view = Some(*view);
                        self.error = None;
                    }
                    Err(error) => self.error = Some(error),
                }
                return Task::none();
            }
            Message::FileChosen(generation, result) if generation == self.generation => {
                self.busy = false;
                match result {
                    Ok(Some(path))
                        if self.files.len() < MAX_FILES && !self.files.contains(&path) =>
                    {
                        self.files.push(path)
                    }
                    Ok(_) => {}
                    Err(error) => self.error = Some(error),
                }
                return Task::none();
            }
            Message::Seconds(value) if !self.busy => {
                self.seconds = value;
                return Task::none();
            }
            Message::ToggleDisruption if !self.busy => {
                self.disruption = !self.disruption;
                return Task::none();
            }
            Message::ClearFiles if !self.busy => {
                self.files.clear();
                return Task::none();
            }
            Message::RemoveFile(path) if !self.busy => {
                self.files.retain(|file| file != &path);
                return Task::none();
            }
            Message::Upload(id) if !self.busy => {
                if let Some(index) = self.uploads.iter().position(|item| item == &id) {
                    self.uploads.remove(index);
                } else {
                    self.uploads.push(id);
                }
                return Task::none();
            }
            Message::Peer(id) if !self.busy => {
                self.peer = Some(id);
                return Task::none();
            }
            Message::Poll if !self.visible || self.busy || self.error.is_some() => {
                return Task::none();
            }
            Message::PickFile if !self.busy => {
                if self.files.len() >= MAX_FILES {
                    self.error = Some(fl!("nearby-limits"));
                    return Task::none();
                }
                self.busy = true;
                self.generation = self.generation.wrapping_add(1);
                let generation = self.generation;
                return Task::perform(
                    async {
                        match cosmic::dialog::file_chooser::open::Dialog::new()
                            .title(fl!("nearby-pick"))
                            .open_file()
                            .await
                        {
                            Ok(response) => response
                                .url()
                                .to_file_path()
                                .map_err(|_| fl!("nearby-file-error"))?
                                .into_os_string()
                                .into_string()
                                .map(Some)
                                .map_err(|_| fl!("nearby-file-error")),
                            Err(cosmic::dialog::file_chooser::Error::Cancelled) => Ok(None),
                            Err(error) => Err(error.to_string()),
                        }
                    },
                    move |result| {
                        cosmic::Action::App(AppMessage::Nearby(Message::FileChosen(
                            generation, result,
                        )))
                    },
                );
            }
            Message::Refresh
            | Message::Poll
            | Message::Open(_)
            | Message::Send
            | Message::Action(_)
                if !self.busy => {}
            _ => return Task::none(),
        }
        let action = match message {
            Message::Refresh | Message::Poll => None,
            Message::Open(receive) => {
                let Some(view) = &self.view else {
                    return Task::none();
                };
                let Some(mode) = view.probe.mode.filter(|_| view.probe.available) else {
                    self.error = Some(fl!("nearby-unavailable"));
                    return Task::none();
                };
                if mode.disrupts_wifi() && !self.disruption {
                    self.error = Some(fl!("nearby-disruption"));
                    return Task::none();
                }
                let seconds = match self.seconds.parse::<u32>() {
                    Ok(seconds) => seconds,
                    Err(_) => {
                        self.error = Some(fl!("nearby-duration"));
                        return Task::none();
                    }
                };
                Some(NearbyAction::Open {
                    duration_secs: seconds,
                    receive,
                    expected_mode: mode,
                    allow_disruption: self.disruption,
                })
            }
            Message::Send => {
                let Some(session) = self.view.as_ref().and_then(|view| view.session.as_ref())
                else {
                    return Task::none();
                };
                let Some(peer) = &self.peer else {
                    return Task::none();
                };
                Some(NearbyAction::Send {
                    session_id: session.id.clone(),
                    peer_id: peer.clone(),
                    paths: if self.uploads.is_empty() { self.files.clone() } else { Vec::new() },
                    uploads: self.uploads.clone(),
                })
            }
            Message::Action(action) => Some(action),
            _ => return Task::none(),
        };
        if let Some(action) = &action
            && let Err(error) = action.validate()
        {
            self.error = Some(error);
            return Task::none();
        }
        let Some(endpoint) = endpoint else {
            self.error = Some(fl!("bridge-offline"));
            return Task::none();
        };
        self.busy = true;
        self.error = None;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        Task::perform(
            async move {
                bridge::nearby_request(endpoint, action)
                    .await
                    .map(Box::new)
                    .map_err(|error| format!("{error:#}"))
            },
            move |result| {
                cosmic::Action::App(AppMessage::Nearby(Message::Fetched(generation, result)))
            },
        )
    }

    pub fn view(&self) -> Element<'_, AppMessage> {
        let on = |message: Message, enabled: bool| enabled.then_some(AppMessage::Nearby(message));
        let sm = |value: String| -> Element<'_, AppMessage> { text(value).size(14.0).into() };
        let xs = |value: &'static str| -> Element<'_, AppMessage> { muted(value, 12.0).into() };
        let mut content = Column::new()
            .spacing(16)
            .max_width(896)
            .push(
                Row::new()
                    .align_y(Alignment::Center)
                    .push(text("Nearby Sharing").size(20.0).font(semibold()))
                    .push(widget::space::horizontal())
                    .push(md_button(None, "Refresh nearby sharing", Btn::Outline, on(Message::Refresh, !self.busy))),
            )
            .push(muted("AirDrop files with an iPhone using its built-in share sheet. No phone App, Agent task or Activity is needed. Set the iPhone to Everyone for 10 minutes.", 14.0))
            .push(xs("Device names are unverified. Files and names are untrusted; receiving never opens, executes or uploads them to a model. Interrupted sends are not automatically retried."));
        if let Some(error) = &self.error {
            content = content.push(colored(format!("{error} Permission requests can be reviewed in Approvals; retry only the action you intend."), 16.0, styles::active().destructive));
        }
        let Some(view) = &self.view else {
            return page(content.push(text("Loading nearby sharing...").size(16.0)));
        };
        let session = view.session.as_ref();
        let active = session.is_some_and(|s| matches!(s.phase, SessionPhase::Starting | SessionPhase::Ready | SessionPhase::Stopping));
        let ready = session.is_some_and(|s| s.phase == SessionPhase::Ready);
        let disabled = self.busy || self.error.is_some();
        let disruptive = view.probe.mode.is_some_and(|mode| mode != RadioMode::Shared);
        let can_open = view.probe.available
            && !active
            && (!disruptive || self.disruption)
            && self.seconds.parse::<u32>().is_ok_and(|s| (30..=600).contains(&s));

        let mut radio = Column::new().push(sm(format!(
            "Backend: {} · Mode: {} · Driver: {}",
            if view.probe.available { "available" } else { "unavailable" },
            view.probe.mode.map_or("unsupported", mode_label),
            view.probe.driver.as_deref().unwrap_or("unknown")
        )));
        for diagnostic in &view.probe.diagnostics {
            radio = radio.push(sm(diagnostic.clone()));
        }
        if disruptive {
            radio = radio.push(colored("This radio mode can disconnect Wi-Fi and interrupt remote access or cloud model requests.", 14.0, cosmic::iced::Color::from_rgb8(0xd9, 0x77, 0x06)));
        }
        let mut acknowledge = widget::checkbox(self.disruption).label("I acknowledge possible Wi-Fi interruption").size(13.0).text_size(14.0);
        if !self.busy && !active {
            acknowledge = acknowledge.on_toggle(|_| AppMessage::Nearby(Message::ToggleDisruption));
        }
        let mut seconds = text_field("", &self.seconds).width(Length::Fill);
        if !self.busy && !active {
            seconds = seconds.on_input(|value| AppMessage::Nearby(Message::Seconds(value)));
        }
        let mut buttons = Row::new()
            .spacing(8)
            .push(md_button(None, "Open send window", Btn::Primary, on(Message::Open(false), !disabled && can_open)))
            .push(md_button(None, "Receive files for this window", Btn::Primary, on(Message::Open(true), !disabled && can_open)));
        if let Some(session) = session.filter(|_| active) {
            buttons = buttons.push(md_button(None, "Stop sharing and restore radio", Btn::Outline, on(Message::Action(NearbyAction::Stop { session_id: session.id.clone() }), !self.busy && session.phase != SessionPhase::Stopping)));
        }
        radio = radio
            .push(acknowledge)
            .push(Column::new().spacing(4).push(text("Window duration in seconds (30-600)").size(14.0)).push(seconds))
            .push(buttons);
        if let Some(session) = session {
            radio = radio.push(sm(format!(
                "Window {} · expires {}{}",
                session_label(session.phase),
                session.expires_at,
                if session.receive { " · receiving with per-offer confirmation" } else { "" }
            )));
            if let Some(message) = &session.message {
                radio = radio.push(sm(message.clone()));
            }
        }
        content = content.push(card("Radio and receive window", radio));

        let chosen = match self.files.len() {
            0 => "No file chosen".to_string(),
            1 => self.files[0].rsplit('/').next().unwrap_or_default().to_string(),
            count => format!("{count} files"),
        };
        let picker = widget::button::custom(
            container(
                Row::new()
                    .spacing(4)
                    .align_y(Alignment::Center)
                    .push(text("Choose Files").size(14.0).font(medium()))
                    .push(text(chosen).size(14.0)),
            )
            .center_y(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fixed(36.0))
        .padding([0, 12])
        .class(styles::btn(Btn::Outline))
        .on_press_maybe(on(Message::PickFile, !self.busy));
        let mut stage = Column::new()
            .push(xs("Up to 16 regular files, 128 MiB each and 512 MiB total. Directories and automatic link opening are not supported."))
            .push(picker);
        for path in &self.files {
            stage = stage.push(
                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(sm(path.clone()))
                    .push(owned(format!("Remove {}", path.rsplit('/').next().unwrap_or_default()), Btn::Ghost, on(Message::RemoveFile(path.clone()), !self.busy))),
            );
        }
        for item in &view.uploads {
            let mut check = widget::checkbox(self.uploads.contains(&item.id))
                .label(format!("{} · {}/{} bytes · {}", item.name, item.written, item.bytes, if item.ready { "ready" } else { "partial" }))
                .size(13.0)
                .text_size(14.0);
            if !self.busy && item.ready {
                let id = item.id.clone();
                check = check.on_toggle(move |_| AppMessage::Nearby(Message::Upload(id.clone())));
            }
            stage = stage.push(
                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(check)
                    .push(owned(format!("Delete staged {}", item.name), Btn::Ghost, on(Message::Action(NearbyAction::UploadDelete { upload_id: item.id.clone() }), !self.busy))),
            );
        }
        content = content.push(card("Stage files before activating a disruptive radio", stage));

        let mut receivers = Column::new().push(owned(
            if session.is_some_and(|s| s.discovering) { "Discovering receivers...".into() } else { "Discover nearby receivers".into() },
            Btn::Outline,
            session.and_then(|s| on(Message::Action(NearbyAction::Discover { session_id: s.id.clone() }), !disabled && ready && !s.discovering)),
        ));
        let selected = !self.uploads.is_empty() || !self.files.is_empty();
        for peer in session.map(|s| s.peers.as_slice()).unwrap_or_default() {
            let checked = self.peer.as_ref() == Some(&peer.id);
            let dot = container(if checked { container(Space::new()).width(7).height(7).class(theme::Container::custom(styles::radio_dot)) } else { container(Space::new()) })
                .center(Length::Fixed(13.0))
                .class(theme::Container::custom(styles::radio_ring));
            receivers = receivers.push(
                widget::mouse_area(
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(dot)
                        .push(sm(peer.name.clone()))
                        .push(text(peer.id.clone()).size(12.0).font(cosmic::iced::Font::MONOSPACE)),
                )
                .on_press(AppMessage::Nearby(Message::Peer(peer.id.clone()))),
            );
        }
        let peer_ok = session.is_some_and(|s| self.peer.as_ref().is_some_and(|id| s.peers.iter().any(|peer| &peer.id == id)));
        receivers = receivers.push(owned("Send selected files to selected device".into(), Btn::Primary, on(Message::Send, !disabled && ready && peer_ok && selected)));
        content = content.push(card("Nearby receivers", receivers));

        let mut offers = Column::new().push(xs("Confirm each exact offer before its protocol deadline. Timeout declines it; no auto-accept preference exists."));
        if let Some(session) = session {
            for offer in &session.offers {
                let mut block = Column::new().spacing(8).push(sm(format!("{} · {} · expires {}", offer.sender, transfer_label(offer.phase), offer.expires_at)));
                for file in &offer.files {
                    block = block.push(sm(format!("{} · {} bytes", file.name, file.bytes.map_or("unknown".into(), |b| b.to_string()))));
                }
                let pending = offer.phase == TransferPhase::Offered;
                let decide = |accept| Message::Action(NearbyAction::Decide { session_id: session.id.clone(), offer_id: offer.id.clone(), accept });
                block = block.push(
                    Row::new()
                        .spacing(8)
                        .push(owned(format!("Accept from {}", offer.sender), Btn::Primary, on(decide(true), !disabled && ready && pending)))
                        .push(owned(format!("Decline from {}", offer.sender), Btn::Outline, on(decide(false), !self.busy && pending))),
                );
                offers = offers.push(Column::new().spacing(8).push(hrule()).push(block));
            }
        }
        content = content.push(card("Incoming offers", offers));

        let mut transfers = Column::new().push(
            Row::new()
                .push(muted("Inbox: ", 12.0))
                .push(text(view.inbox.clone()).size(12.0).font(cosmic::iced::Font::MONOSPACE).class(theme::Text::Custom(|t| cosmic::iced::widget::text::Style { color: Some(styles::palette(t).muted_foreground) })))
                .push(muted(". Delivered means protocol acknowledgement, not proof a person read the file.", 12.0)),
        );
        if let Some(session) = session {
            for transfer in &session.transfers {
                let mut block = Column::new().spacing(4).push(sm(format!(
                    "{} {} · {} · {}/{} {}",
                    if transfer.incoming { "From" } else { "To" },
                    transfer.peer,
                    transfer_label(transfer.phase),
                    transfer.bytes,
                    transfer.total_bytes.map_or("unknown".into(), |b| b.to_string()),
                    if transfer.incoming { "persisted file bytes (live receive progress unavailable)" } else { "wire bytes" }
                )));
                for file in &transfer.files {
                    block = block.push(sm(file.name.clone()));
                }
                for path in &transfer.received_paths {
                    block = block.push(text(path.clone()).size(14.0).font(cosmic::iced::Font::MONOSPACE));
                }
                if let Some(message) = &transfer.message {
                    block = block.push(sm(message.clone()));
                }
                if !transfer.incoming && transfer.phase == TransferPhase::Sending {
                    block = block.push(owned(
                        format!("Interrupt send to {}", transfer.peer),
                        Btn::Outline,
                        on(Message::Action(NearbyAction::Cancel { session_id: session.id.clone(), transfer_id: transfer.id.clone() }), !self.busy && ready),
                    ));
                }
                transfers = transfers.push(Column::new().spacing(8).push(hrule()).push(block));
            }
        }
        content = content.push(card("Transfers", transfers));
        page(content)
    }
}

fn card<'a>(heading: &'static str, body: Column<'a, AppMessage, cosmic::Theme>) -> Element<'a, AppMessage> {
    container(Column::new().spacing(12).push(text(heading).size(16.0).font(medium()).line_height(LineHeight::Absolute(24.0.into()))).push(body.spacing(12)))
        .padding(16)
        .width(Length::Fill)
        .class(theme::Container::custom(styles::card))
        .into()
}

fn page(content: Column<'_, AppMessage, cosmic::Theme>) -> Element<'_, AppMessage> {
    scrollable(container(content).padding(16).center_x(Length::Fill)).into()
}

fn owned<'a>(label: String, kind: Btn, on: Option<AppMessage>) -> Element<'a, AppMessage> {
    widget::button::custom(container(text(label).size(14.0).font(medium())).center_y(Length::Fill))
        .height(Length::Fixed(36.0))
        .padding([0, 16])
        .class(styles::btn(kind))
        .on_press_maybe(on)
        .into()
}
#[cfg(test)]
mod tests {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/test/unit/nearby.rs"));
}

fn mode_label(mode: RadioMode) -> &'static str {
    match mode {
        RadioMode::Shared => "shared",
        RadioMode::Exclusive => "exclusive",
        RadioMode::ActiveMonitor => "active_monitor",
    }
}

fn session_label(phase: SessionPhase) -> &'static str {
    match phase {
        SessionPhase::Starting => "starting",
        SessionPhase::Ready => "ready",
        SessionPhase::Stopping => "stopping",
        SessionPhase::Ended => "ended",
        SessionPhase::Failed => "failed",
        SessionPhase::Interrupted => "interrupted",
    }
}

fn transfer_label(phase: TransferPhase) -> &'static str {
    match phase {
        TransferPhase::Offered => "offered",
        TransferPhase::Accepted => "accepted",
        TransferPhase::Sending => "sending",
        TransferPhase::Received => "received",
        TransferPhase::Delivered => "delivered",
        TransferPhase::Declined => "declined",
        TransferPhase::Failed => "failed",
        TransferPhase::Expired => "expired",
        TransferPhase::Interrupted => "interrupted",
    }
}