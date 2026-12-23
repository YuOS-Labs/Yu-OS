//! Ephemeral copy/paste continuity presentation with explicit local placement.

use yuos_agent_protocol::{
    ActivityContinuityDocument, ActivityContinuityImportAcknowledgement,
    ActivityContinuityImportRequest, ActivityExecutionPlacement,
    MAX_ACTIVITY_CONTINUITY_DOCUMENT_BYTES,
};

use super::{
    Action, Activities, ActivityDetailResponse, AppMessage, Column, Element, Length,
    Message as ActivityMessage, Request, Row, container, fl, styles, text, theme, widget,
};
use cosmic::iced::Alignment;
use crate::icons::{self, lucide};
use crate::pages::{md_button, sm_button};
use crate::styles::Btn;
use crate::views::{colored, medium, muted};

#[derive(Debug, Clone)]
pub enum Message {
    TogglePanel,
    Export,
    ImportText(String),
    SelectLocalPlacement,
    ClearPlacement,
    Import,
    ClearImport,
    File(Result<(String, String), String>),
    PlacementMenu(bool),
    Confirm(bool),
}

#[derive(Debug, Default)]
pub(super) struct State {
    panel_open: bool,
    exported: Option<Exported>,
    import_text: String,
    placement: Option<ActivityExecutionPlacement>,
    input_error: Option<String>,
    file_name: String,
    confirmed: bool,
    placement_open: bool,
}

#[derive(Debug)]
struct Exported {
    activity_id: String,
    document: ActivityContinuityDocument,
}

impl State {
    pub(super) fn is_editing(&self) -> bool {
        !self.import_text.is_empty() || self.placement.is_some()
    }

    pub(super) fn is_panel_open(&self) -> bool {
        self.panel_open
            || self.is_editing()
            || !self.file_name.is_empty()
            || self.input_error.is_some()
    }
}

impl Activities {
    pub(super) fn update_continuity(
        &mut self,
        message: Message,
        connected: bool,
    ) -> Option<Request> {
        if !self.visible
            || self.pending.is_some()
            || self.form.is_some()
            || self.object_form.is_some()
            || self.object_state.form.is_some()
            || self.execution_limits.form.is_some()
            || self.monetary_budget.form.is_some()
            || self.scheduling_priority.form.is_some()
            || self.capability_policy.form.is_some()
        {
            return None;
        }
        match message {
            Message::TogglePanel => {
                if self.continuity.is_panel_open() {
                    self.continuity = State::default();
                } else {
                    self.continuity.panel_open = true;
                }
                None
            }
            Message::Export => {
                let id = self.selected.clone()?;
                let detail = self.detail.as_ref()?;
                if detail.activity.id != id {
                    self.error = Some(fl!("activity-continuity-invalid-response"));
                    return None;
                }
                self.continuity.exported = None;
                self.begin(Action::ExportContinuity(id), connected)
            }
            Message::ImportText(value) => {
                self.continuity.placement = None;
                if value.len() > MAX_ACTIVITY_CONTINUITY_DOCUMENT_BYTES {
                    self.continuity.input_error = Some(fl!(
                        "activity-continuity-too-large",
                        bytes = MAX_ACTIVITY_CONTINUITY_DOCUMENT_BYTES.to_string()
                    ));
                } else {
                    self.continuity.import_text = value;
                    self.continuity.input_error = None;
                }
                None
            }
            Message::SelectLocalPlacement => {
                self.continuity.placement_open = false;
                self.continuity.confirmed = false;
                if !self.continuity.import_text.trim().is_empty() {
                    self.continuity.placement = Some(ActivityExecutionPlacement::Local);
                    self.continuity.input_error = None;
                }
                None
            }
            Message::ClearPlacement => {
                self.continuity.placement_open = false;
                self.continuity.confirmed = false;
                self.continuity.placement = None;
                None
            }
            Message::PlacementMenu(open) => {
                self.continuity.placement_open = open;
                None
            }
            Message::Confirm(confirmed) => {
                self.continuity.confirmed = confirmed;
                None
            }
            Message::File(result) => {
                self.continuity = State {
                    panel_open: true,
                    ..State::default()
                };
                match result {
                    Ok((name, content)) => {
                        self.continuity.file_name = name;
                        if content.len() > MAX_ACTIVITY_CONTINUITY_DOCUMENT_BYTES {
                            self.continuity.input_error = Some(fl!(
                                "activity-continuity-file-too-large",
                                bytes = MAX_ACTIVITY_CONTINUITY_DOCUMENT_BYTES.to_string()
                            ));
                        } else if let Err(error) = ActivityContinuityDocument::from_json(content.as_bytes()) {
                            self.continuity.input_error = Some(error);
                        } else {
                            self.continuity.import_text = content;
                            self.notice = Some(fl!("activity-continuity-validated"));
                        }
                    }
                    Err(error) => self.continuity.input_error = Some(error),
                }
                None
            }
            Message::Import => self.import_continuity(connected),
            Message::ClearImport => {
                self.continuity = State::default();
                self.error = None;
                None
            }
        }
    }

    fn import_continuity(&mut self, connected: bool) -> Option<Request> {
        if self.continuity.placement != Some(ActivityExecutionPlacement::Local) || !self.continuity.confirmed {
            self.continuity.input_error = Some(fl!("activity-continuity-placement-required"));
            return None;
        }
        let document =
            match ActivityContinuityDocument::from_json(self.continuity.import_text.as_bytes()) {
                Ok(document) => document,
                Err(error) => {
                    self.continuity.input_error = Some(error);
                    return None;
                }
            };
        let canonical = match document.to_json() {
            Ok(canonical) => canonical,
            Err(error) => {
                self.continuity.input_error = Some(error);
                return None;
            }
        };
        let request = ActivityContinuityImportRequest {
            placement: ActivityExecutionPlacement::Local,
            document: canonical,
        };
        self.continuity.input_error = None;
        self.begin(
            Action::ImportContinuity {
                request,
                document: Box::new(document),
            },
            connected,
        )
    }

    pub(super) fn continuity_exported(
        &mut self,
        activity_id: &str,
        document: ActivityContinuityDocument,
    ) {
        if self.visible
            && self.selected.as_deref() == Some(activity_id)
            && document.validate().is_ok()
        {
            self.continuity.exported = Some(Exported {
                activity_id: activity_id.into(),
                document,
            });
            self.notice = Some(fl!("activity-continuity-exported"));
        } else {
            self.error = Some(fl!("activity-continuity-invalid-response"));
        }
    }

    pub(crate) fn continuity_copy_text(&self) -> Option<String> {
        let exported = self.continuity.exported.as_ref()?;
        if !self.visible || self.selected.as_deref() != Some(exported.activity_id.as_str()) {
            return None;
        }
        exported.document.to_json().ok()
    }

    pub(super) fn continuity_imported(
        &mut self,
        request: &ActivityContinuityImportRequest,
        document: &ActivityContinuityDocument,
        acknowledgement: ActivityContinuityImportAcknowledgement,
        connected: bool,
    ) -> Option<Request> {
        let current = ActivityContinuityDocument::from_json(self.continuity.import_text.as_bytes());
        if !self.visible
            || self.continuity.placement != Some(ActivityExecutionPlacement::Local)
            || request.placement != ActivityExecutionPlacement::Local
            || request.validated_document().as_ref() != Ok(document)
            || current.as_ref() != Ok(document)
            || !acknowledgement.matches(document, request.placement)
            || self
                .list
                .iter()
                .any(|activity| activity.id == acknowledgement.activity.id)
        {
            self.error = Some(fl!("activity-continuity-invalid-ack"));
            return None;
        }
        let activity_id = acknowledgement.activity.id;
        self.continuity = State::default();
        self.selected = Some(activity_id.clone());
        self.detail = None;
        self.notice = Some(fl!(
            "activity-continuity-imported",
            id = activity_id.clone(),
            revision = acknowledgement.continuity_revision.to_string()
        ));
        self.begin(Action::Get(activity_id), connected)
    }

    pub(super) fn continuity_export_view<'a>(
        &'a self,
        detail: &'a ActivityDetailResponse,
        available: bool,
    ) -> Element<'a, AppMessage> {
        let exported = self
            .continuity
            .exported
            .as_ref()
            .filter(|exported| exported.activity_id == detail.activity.id);
        let mut row = Row::new()
            .spacing(8)
            .align_y(Alignment::Center)
            .push(text(fl!("export")).size(13.5).font(medium()).width(Length::Fill))
            .push(sm_button(
                None,
                if matches!(self.pending, Some(super::Action::ExportContinuity(_))) {
                    fl!("exporting")
                } else {
                    fl!("export-json")
                },
                Btn::Outline,
                available.then_some(cont(Message::Export)),
            ));
        if exported.is_some() {
            row = row.push(sm_button(
                Some(icons::COPY),
                fl!("copy-json"),
                Btn::Outline,
                available.then_some(AppMessage::CopyActivityContinuity),
            ));
        }
        let mut card = Column::new().spacing(6).push(row);
        if let Some(exported) = exported {
            card = card.push(muted(
                fl!(
                    "activity-continuity-ready",
                    revision = exported.document.lineage.revision.to_string(),
                    id = exported.document.lineage.id.as_str()
                ),
                12.0,
            ));
        }
        container(card)
            .padding([10, 14])
            .width(Length::Fill)
            .class(theme::Container::custom(styles::card))
            .into()
    }

    pub(super) fn continuity_import_view(&self, available: bool) -> Element<'_, AppMessage> {
        let state = &self.continuity;
        let document = ActivityContinuityDocument::from_json(state.import_text.as_bytes()).ok();
        let local = state.placement == Some(ActivityExecutionPlacement::Local);
        let enabled = available && document.is_some();

        let picker = widget::button::custom(
            Row::new()
                .spacing(6)
                .align_y(Alignment::Center)
                .push(lucide(icons::FILE_TEXT, 13))
                .push(
                    text(if state.file_name.is_empty() {
                        fl!("activity-continuity-choose")
                    } else {
                        state.file_name.clone()
                    })
                    .size(13.0)
                    .font(medium()),
                ),
        )
        .padding([6, 12])
        .class(styles::btn(Btn::Outline))
        .on_press_maybe(available.then_some(AppMessage::PickActivityContinuityFile));

        let mut card = Column::new()
            .spacing(12)
            .push(
                Row::new()
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .push(text(fl!("activity-continuity-import")).size(15.0).font(medium()).width(Length::Fill))
                    .push(
                        widget::button::custom(lucide(icons::X, 14))
                            .padding([4, 6])
                            .class(styles::btn(Btn::Ghost))
                            .on_press(cont(Message::ClearImport)),
                    ),
            )
            .push(Row::new().spacing(8).align_y(Alignment::Center).push(picker));

        if let Some(document) = &document {
            let mut confirm = widget::checkbox(state.confirmed)
                .label(fl!("activity-continuity-import-paused"))
                .size(13.0)
                .text_size(13.0);
            if enabled && local {
                confirm = confirm.on_toggle(|value| cont(Message::Confirm(value)));
            }
            card = card
                .push(
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(text(document.intent.title.clone()).size(13.5).font(medium()))
                        .push(muted(
                            fl!("revision", revision = document.lineage.revision.to_string()),
                            12.0,
                        )),
                )
                .push(
                    Row::new()
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .push(sm_button(
                            None,
                            fl!("activity-continuity-local"),
                            if local { Btn::Secondary } else { Btn::Outline },
                            enabled.then_some(cont(if local {
                                Message::ClearPlacement
                            } else {
                                Message::SelectLocalPlacement
                            })),
                        ))
                        .push(confirm),
                );
        }

        if let Some(error) = &state.input_error {
            card = card.push(colored(error.as_str(), 12.5, styles::active().destructive));
        }

        let footer = Row::new()
            .spacing(8)
            .push(widget::space::horizontal())
            .push(sm_button(None, fl!("cancel"), Btn::Ghost, Some(cont(Message::ClearImport))))
            .push(md_button(
                None,
                if matches!(self.pending, Some(super::Action::ImportContinuity { .. })) {
                    fl!("importing")
                } else {
                    fl!("import")
                },
                Btn::Primary,
                (enabled && local && state.confirmed).then_some(cont(Message::Import)),
            ));
        card = card.push(footer);

        container(card)
            .padding(16)
            .width(Length::Fill)
            .class(theme::Container::custom(styles::card))
            .into()
    }
}

fn cont(message: Message) -> AppMessage {
    AppMessage::Activities(ActivityMessage::Continuity(message))
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/activities/continuity.rs"
    ));
}
