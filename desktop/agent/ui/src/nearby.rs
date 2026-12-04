use crate::{Message as AppMessage, bridge, fl};
use yuos_agent_protocol::{BridgeEndpoint, nearby::*};
use cosmic::{
    Element,
    app::Task,
    iced::{Alignment, Length, widget::text::LineHeight},
    theme,
    widget::{self, Column, Row, Space, container, scrollable, text},
};
use crate::icons::{self, lucide};
use crate::pages::{hrule, md_button};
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
        let p = styles::active();

        let refresh_btn = widget::button::custom(lucide(icons::REFRESH_CW, 14))
            .padding([7, 9])
            .class(styles::btn(Btn::Ghost))
            .on_press_maybe(on(Message::Refresh, !self.busy));

        let header = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(text("Nearby Sharing").size(20.0).font(semibold()))
            .push(widget::space::horizontal())
            .push(refresh_btn);

        let mut content = Column::new()
            .spacing(18)
            .max_width(880)
            .push(header);

        if let Some(error) = &self.error {
            content = content.push(
                container(colored(error, 13.0, p.destructive))
                    .padding([10, 14])
                    .width(Length::Fill)
                    .class(theme::Container::custom(move |_| cosmic::widget::container::Style {
                        background: Some(cosmic::iced::Background::Color(styles::alpha(p.destructive, 0.08))),
                        border: cosmic::iced::Border {
                            radius: 8.0.into(),
                            width: 1.0,
                            color: styles::alpha(p.destructive, 0.25),
                        },
                        ..Default::default()
                    })),
            );
        }

        let Some(view) = &self.view else {
            let loading = Column::new()
                .spacing(10)
                .align_x(Alignment::Center)
                .push(lucide(icons::WIFI, 24))
                .push(muted("Checking nearby radio…", 13.5));
            return page(
                content.push(
                    container(loading)
                        .center_x(Length::Fill)
                        .padding([52, 16])
                        .width(Length::Fill)
                        .class(theme::Container::custom(styles::card)),
                ),
            );
        };

        let session = view.session.as_ref();
        let active = session.is_some_and(|s| {
            matches!(
                s.phase,
                SessionPhase::Starting | SessionPhase::Ready | SessionPhase::Stopping
            )
        });
        let ready = session.is_some_and(|s| s.phase == SessionPhase::Ready);
        let disabled = self.busy || self.error.is_some();
        let disruptive = view.probe.mode.is_some_and(|mode| mode != RadioMode::Shared);
        let can_open = view.probe.available
            && !active
            && (!disruptive || self.disruption)
            && self.seconds.parse::<u32>().is_ok_and(|s| (30..=600).contains(&s));

        // 1. AirDrop / LocalSend top status & action bar
        let status_color = if active {
            cosmic::iced::Color::from_rgb(0.10, 0.53, 0.33)
        } else if view.probe.available {
            p.ring
        } else {
            p.muted_foreground
        };
        let status_dot = container(Space::new())
            .width(Length::Fixed(8.0))
            .height(Length::Fixed(8.0))
            .class(theme::Container::custom(move |_| cosmic::widget::container::Style {
                background: Some(cosmic::iced::Background::Color(status_color)),
                border: cosmic::iced::Border { radius: 999.0.into(), ..Default::default() },
                ..Default::default()
            }));

        let status_label = if let Some(s) = session.filter(|_| active) {
            if s.receive {
                "Receiving"
            } else {
                "Ready to send"
            }
        } else if view.probe.available {
            "Ready"
        } else {
            "Unavailable"
        };

        let mut duration_pills = Row::new().spacing(4).align_y(Alignment::Center);
        for (secs, label) in [("60", "1m"), ("300", "5m"), ("600", "10m")] {
            let selected = self.seconds == secs;
            duration_pills = duration_pills.push(pill_btn(
                label,
                selected,
                on(Message::Seconds(secs.to_string()), !self.busy && !active),
            ));
        }

        let mut status_row = Row::new()
            .spacing(10)
            .align_y(Alignment::Center)
            .push(status_dot)
            .push(text(status_label).size(15.0).font(medium()));
        if let Some(mode) = view.probe.mode {
            status_row = status_row.push(muted(mode_label(mode), 12.0));
        }
        if let Some(driver) = view.probe.driver.as_deref() {
            status_row = status_row.push(muted(format!("· {driver}"), 12.0));
        }
        status_row = status_row
            .push(widget::space::horizontal())
            .push(duration_pills);

        let mut actions = Row::new().spacing(8).align_y(Alignment::Center);
        if let Some(session) = session.filter(|_| active) {
            actions = actions.push(md_button(
                Some(icons::SQUARE),
                "Stop",
                Btn::Outline,
                on(
                    Message::Action(NearbyAction::Stop {
                        session_id: session.id.clone(),
                    }),
                    !self.busy && session.phase != SessionPhase::Stopping,
                ),
            ));
            actions = actions.push(muted(
                format!("{} · until {}", session_label(session.phase), session.expires_at),
                12.0,
            ));
        } else {
            actions = actions
                .push(md_button(
                    Some(icons::SEND),
                    "Send",
                    Btn::Primary,
                    on(Message::Open(false), !disabled && can_open),
                ))
                .push(md_button(
                    Some(icons::DOWNLOAD),
                    "Receive",
                    Btn::Outline,
                    on(Message::Open(true), !disabled && can_open),
                ));
        }

        let mut hero = Column::new()
            .spacing(12)
            .push(status_row)
            .push(actions);

        if disruptive && !active {
            let mut ack = widget::checkbox(self.disruption)
                .label("Allow temporary Wi-Fi pause")
                .size(13.0)
                .text_size(13.0);
            if !self.busy {
                ack = ack.on_toggle(|_| AppMessage::Nearby(Message::ToggleDisruption));
            }
            hero = hero.push(ack);
        }
        if !view.probe.available {
            if let Some(first_diag) = view.probe.diagnostics.first() {
                hero = hero.push(muted(first_diag.as_str(), 12.5));
            }
        }
        if let Some(msg) = session.and_then(|s| s.message.as_deref()) {
            hero = hero.push(muted(msg, 12.5));
        }

        content = content.push(
            container(hero)
                .padding(16)
                .width(Length::Fill)
                .class(theme::Container::custom(styles::card)),
        );

        // 2. LocalSend-inspired 2-column Files + Devices split
        let mut files_col = Column::new().spacing(10).push(
            Row::new()
                .align_y(Alignment::Center)
                .push(text("Files").size(14.0).font(semibold()))
                .push(widget::space::horizontal())
                .push(
                    widget::button::custom(
                        Row::new()
                            .spacing(5)
                            .align_y(Alignment::Center)
                            .push(lucide(icons::PLUS, 13))
                            .push(text("Add").size(12.5).font(medium())),
                    )
                    .padding([5, 10])
                    .class(styles::btn(Btn::Outline))
                    .on_press_maybe(on(Message::PickFile, !self.busy)),
                ),
        );

        if self.files.is_empty() && view.uploads.is_empty() {
            files_col = files_col.push(
                container(muted("No files selected", 13.0))
                    .padding([20, 0])
                    .center_x(Length::Fill)
                    .width(Length::Fill),
            );
        } else {
            for path in &self.files {
                let name = path.rsplit('/').next().unwrap_or(path);
                files_col = files_col.push(
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(lucide(icons::FILE_TEXT, 14))
                        .push(text(name).size(13.0).width(Length::Fill))
                        .push(
                            widget::button::custom(lucide(icons::X, 13))
                                .padding([4, 6])
                                .class(styles::btn(Btn::Ghost))
                                .on_press_maybe(on(Message::RemoveFile(path.clone()), !self.busy)),
                        ),
                );
            }
            for item in &view.uploads {
                let mut check = widget::checkbox(self.uploads.contains(&item.id))
                    .label(item.name.clone())
                    .size(13.0)
                    .text_size(13.0);
                if !self.busy && item.ready {
                    let id = item.id.clone();
                    check = check.on_toggle(move |_| AppMessage::Nearby(Message::Upload(id.clone())));
                }
                files_col = files_col.push(
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(check)
                        .push(widget::space::horizontal())
                        .push(
                            widget::button::custom(lucide(icons::TRASH_2, 13))
                                .padding([4, 6])
                                .class(styles::btn(Btn::Ghost))
                                .on_press_maybe(on(
                                    Message::Action(NearbyAction::UploadDelete {
                                        upload_id: item.id.clone(),
                                    }),
                                    !self.busy,
                                )),
                        ),
                );
            }
        }

        let mut devices_col = Column::new().spacing(10).push(
            Row::new()
                .align_y(Alignment::Center)
                .push(text("Devices").size(14.0).font(semibold()))
                .push(widget::space::horizontal())
                .push(
                    widget::button::custom(
                        Row::new()
                            .spacing(5)
                            .align_y(Alignment::Center)
                            .push(lucide(icons::WIFI, 13))
                            .push(
                                text(if session.is_some_and(|s| s.discovering) {
                                    "Scanning…"
                                } else {
                                    "Scan"
                                })
                                .size(12.5)
                                .font(medium()),
                            ),
                    )
                    .padding([5, 10])
                    .class(styles::btn(Btn::Outline))
                    .on_press_maybe(session.and_then(|s| {
                        on(
                            Message::Action(NearbyAction::Discover {
                                session_id: s.id.clone(),
                            }),
                            !disabled && ready && !s.discovering,
                        )
                    })),
                ),
        );

        let peers = session.map(|s| s.peers.as_slice()).unwrap_or_default();
        if peers.is_empty() {
            devices_col = devices_col.push(
                container(muted("No nearby devices", 13.0))
                    .padding([20, 0])
                    .center_x(Length::Fill)
                    .width(Length::Fill),
            );
        } else {
            for peer in peers {
                let checked = self.peer.as_ref() == Some(&peer.id);
                let dot = container(if checked {
                    container(Space::new())
                        .width(7)
                        .height(7)
                        .class(theme::Container::custom(styles::radio_dot))
                } else {
                    container(Space::new())
                })
                .center(Length::Fixed(13.0))
                .class(theme::Container::custom(styles::radio_ring));
                devices_col = devices_col.push(
                    widget::button::custom(
                        Row::new()
                            .spacing(10)
                            .align_y(Alignment::Center)
                            .push(dot)
                            .push(text(peer.name.clone()).size(13.5).font(medium())),
                    )
                    .width(Length::Fill)
                    .padding([8, 10])
                    .class(styles::btn(if checked { Btn::Secondary } else { Btn::Ghost }))
                    .on_press(AppMessage::Nearby(Message::Peer(peer.id.clone()))),
                );
            }
        }

        let selected = !self.uploads.is_empty() || !self.files.is_empty();
        let peer_ok = session.is_some_and(|s| {
            self.peer
                .as_ref()
                .is_some_and(|id| s.peers.iter().any(|peer| &peer.id == id))
        });
        if peer_ok && selected && ready {
            devices_col = devices_col.push(md_button(
                Some(icons::SEND),
                "Send files",
                Btn::Primary,
                on(Message::Send, !disabled),
            ));
        }

        let split = Row::new()
            .spacing(14)
            .align_y(Alignment::Start)
            .push(
                container(files_col)
                    .padding(16)
                    .width(Length::FillPortion(1))
                    .class(theme::Container::custom(styles::card)),
            )
            .push(
                container(devices_col)
                    .padding(16)
                    .width(Length::FillPortion(1))
                    .class(theme::Container::custom(styles::card)),
            );
        content = content.push(split);

        // 3. Incoming offers (shown only when present)
        if let Some(session) = session {
            if !session.offers.is_empty() {
                let mut offers = Column::new().spacing(10);
                for offer in &session.offers {
                    let pending = offer.phase == TransferPhase::Offered;
                    let decide = |accept| {
                        Message::Action(NearbyAction::Decide {
                            session_id: session.id.clone(),
                            offer_id: offer.id.clone(),
                            accept,
                        })
                    };
                    let names: Vec<&str> = offer.files.iter().map(|f| f.name.as_str()).collect();
                    let row = Row::new()
                        .spacing(10)
                        .align_y(Alignment::Center)
                        .push(
                            Column::new()
                                .spacing(2)
                                .width(Length::Fill)
                                .push(text(offer.sender.clone()).size(14.0).font(medium()))
                                .push(muted(names.join(", "), 12.5)),
                        )
                        .push(md_button(
                            None,
                            "Accept",
                            Btn::Primary,
                            on(decide(true), !disabled && ready && pending),
                        ))
                        .push(md_button(
                            None,
                            "Decline",
                            Btn::Outline,
                            on(decide(false), !self.busy && pending),
                        ));
                    offers = offers.push(row);
                }
                content = content.push(card("Incoming", offers));
            }

            if !session.transfers.is_empty() {
                let mut transfers = Column::new().spacing(10);
                for transfer in &session.transfers {
                    let mut block = Column::new().spacing(4).push(
                        Row::new()
                            .spacing(8)
                            .align_y(Alignment::Center)
                            .push(
                                text(format!(
                                    "{} {}",
                                    if transfer.incoming { "From" } else { "To" },
                                    transfer.peer
                                ))
                                .size(13.5)
                                .font(medium())
                                .width(Length::Fill),
                            )
                            .push(muted(transfer_label(transfer.phase), 12.0)),
                    );
                    let names: Vec<&str> = transfer.files.iter().map(|f| f.name.as_str()).collect();
                    if !names.is_empty() {
                        block = block.push(muted(names.join(", "), 12.0));
                    }
                    if !transfer.incoming && transfer.phase == TransferPhase::Sending {
                        block = block.push(md_button(
                            None,
                            "Cancel",
                            Btn::Outline,
                            on(
                                Message::Action(NearbyAction::Cancel {
                                    session_id: session.id.clone(),
                                    transfer_id: transfer.id.clone(),
                                }),
                                !self.busy && ready,
                            ),
                        ));
                    }
                    transfers = transfers.push(block).push(hrule());
                }
                content = content.push(card("Transfers", transfers));
            }
        }

        content = content.push(
            Row::new()
                .spacing(6)
                .align_y(Alignment::Center)
                .push(lucide(icons::FOLDER, 13))
                .push(muted(view.inbox.as_str(), 12.0)),
        );

        page(content)
    }
}

fn pill_btn<'a>(label: &'a str, active: bool, on: Option<AppMessage>) -> Element<'a, AppMessage> {
    widget::button::custom(text(label).size(12.0).font(medium()))
        .padding([4, 9])
        .class(styles::btn(if active { Btn::Secondary } else { Btn::Ghost }))
        .on_press_maybe(on)
        .into()
}

fn card<'a>(heading: &'static str, body: Column<'a, AppMessage, cosmic::Theme>) -> Element<'a, AppMessage> {
    container(
        Column::new()
            .spacing(12)
            .push(text(heading).size(14.0).font(semibold()).line_height(LineHeight::Absolute(20.0.into())))
            .push(body.spacing(10)),
    )
    .padding(16)
    .width(Length::Fill)
    .class(theme::Container::custom(styles::card))
    .into()
}

fn page(content: Column<'_, AppMessage, cosmic::Theme>) -> Element<'_, AppMessage> {
    scrollable(container(content).padding([24, 28]).center_x(Length::Fill).width(Length::Fill))
        .height(Length::Fill)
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