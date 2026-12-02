//! Ephemeral copy/paste continuity presentation with explicit local placement.

use yuos_agent_protocol::{
    ActivityContinuityDocument, ActivityContinuityImportAcknowledgement,
    ActivityContinuityImportRequest, ActivityExecutionPlacement,
    MAX_ACTIVITY_CONTINUITY_DOCUMENT_BYTES,
};

use super::{
    Action, Activities, ActivityDetailResponse, AppMessage, Column, Element, Length,
    Message as ActivityMessage, Request, Row, container, control, fl, styles, text, theme, widget,
};
use cosmic::iced::{Alignment, widget::text::LineHeight};
use crate::pages::{dropdown, hrule, md_button, sm_button};
use crate::styles::Btn;
use crate::views::{colored, medium, muted};

#[derive(Debug, Clone)]
pub enum Message {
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
                self.continuity = State::default();
                match result {
                    Ok((name, content)) => {
                        self.continuity.file_name = name;
                        if content.len() > MAX_ACTIVITY_CONTINUITY_DOCUMENT_BYTES {
                            self.continuity.input_error = Some(format!(
                                "Activity continuity file exceeds {MAX_ACTIVITY_CONTINUITY_DOCUMENT_BYTES} bytes."
                            ));
                        } else if let Err(error) = ActivityContinuityDocument::from_json(content.as_bytes()) {
                            self.continuity.input_error = Some(error);
                        } else {
                            self.continuity.import_text = content;
                            self.notice = Some("Continuity v1 document validated. Choose and confirm placement before import.".into());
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
        let mut card =
            Column::new()
                .spacing(8)
                .push(text(fl!("activity-continuity")).size(18.0))
                .push(text(fl!("activity-continuity-safe-contents")).size(12.0))
                .push(text(fl!("activity-continuity-non-goals")).size(12.0))
                .push(text(fl!("activity-continuity-copy-paste-only")).size(12.0))
                .push(
                    Row::new()
                        .spacing(8)
                        .push(continuity_control(
                            fl!("activity-continuity-export"),
                            Message::Export,
                            available,
                        ))
                        .push(copy_control(
                            fl!("activity-continuity-copy"),
                            available
                                && self.continuity.exported.as_ref().is_some_and(|exported| {
                                    exported.activity_id == detail.activity.id
                                }),
                        )),
                );
        if let Some(exported) = self
            .continuity
            .exported
            .as_ref()
            .filter(|exported| exported.activity_id == detail.activity.id)
        {
            card = card
                .push(
                    text(fl!(
                        "activity-continuity-lineage",
                        id = exported.document.lineage.id.clone(),
                        revision = exported.document.lineage.revision.to_string()
                    ))
                    .size(12.0),
                )
                .push(
                    text(fl!(
                        "activity-continuity-snapshot",
                        digest = exported.document.snapshot.clone()
                    ))
                    .size(12.0),
                );
        }
        container(card)
            .padding(12)
            .width(Length::Fill)
            .class(theme::Container::custom(styles::tool_card))
            .into()
    }

    pub(super) fn continuity_import_view(&self, available: bool) -> Element<'_, AppMessage> {
        let state = &self.continuity;
        let document = ActivityContinuityDocument::from_json(state.import_text.as_bytes()).ok();
        let local = state.placement == Some(ActivityExecutionPlacement::Local);
        let exported = self.continuity.exported.as_ref().filter(|exported| {
            self.detail.as_ref().is_some_and(|detail| detail.activity.id == exported.activity_id)
        });
        let mut actions = Row::new().spacing(8).align_y(Alignment::Center);
        if exported.is_some() {
            actions = actions.push(sm_button(None, "Copy JSON", Btn::Outline, available.then_some(AppMessage::CopyActivityContinuity)));
        }
        actions = actions.push(sm_button(
            None,
            if matches!(self.pending, Some(super::Action::ExportContinuity(_))) { "Exporting…" } else { "Export selected Activity" },
            Btn::Outline,
            (available && self.detail.is_some()).then_some(cont(Message::Export)),
        ));
        let mut card = Column::new()
            .spacing(12)
            .push(
                Row::new()
                    .spacing(12)
                    .align_y(Alignment::Center)
                    .push(
                        Column::new()
                            .width(Length::Fill)
                            .push(text("Portable Activity continuity").size(14.0).font(medium()).line_height(LineHeight::Absolute(20.0.into())))
                            .push(muted("Explicitly export the selected Activity or import a bounded JSON file.", 12.0)),
                    )
                    .push(actions),
            )
            .push(muted("Continuity preserves only intent, semantic references, safe finite rules, and scheduling preference. It is not live sync or backup/restore. Imports create a new paused Activity and start no work. Credentials, grants, approvals, capability policy, monetary settings or ledger, Jobs, Sessions, receipts, effects, results, object state or history, audit evidence, and execution proof do not migrate.", 12.0).line_height(LineHeight::Absolute(16.0.into())));
        if self.selected.is_none() {
            card = card.push(muted("Select an Activity before exporting. Export never changes the source Activity or its work.", 12.0));
        }
        if let Some(exported) = exported {
            card = card.push(muted(
                format!(
                    "Exported continuity v1 revision {}. Lineage {} · snapshot {}",
                    exported.document.lineage.revision, exported.document.lineage.id, exported.document.snapshot
                ),
                12.0,
            ));
        }
        let picker = widget::button::custom(
            Row::new()
                .spacing(4)
                .push(text("Choose File").size(14.0))
                .push(text(if state.file_name.is_empty() { "No file chosen" } else { state.file_name.as_str() }).size(14.0)),
        )
        .padding(0)
        .class(styles::btn(Btn::Ghost))
        .on_press_maybe(available.then_some(AppMessage::PickActivityContinuityFile));
        let mut import = Column::new()
            .spacing(12)
            .push(Column::new().spacing(6).push(text("Continuity JSON file").size(14.0)).push(picker))
            .push(muted(
                format!("Yu Agent reads one local file of at most {MAX_ACTIVITY_CONTINUITY_DOCUMENT_BYTES} bytes. No server path is accepted or sent."),
                12.0,
            ));
        if !state.file_name.is_empty() {
            import = import.push(muted(format!("Selected file: {}", state.file_name), 12.0));
        }
        if let Some(document) = &document {
            import = import.push(
                Column::new()
                    .spacing(4)
                    .push(Row::new().push(text("Validated title: ").size(14.0).font(medium())).push(text(document.intent.title.clone()).size(14.0)))
                    .push(Row::new().push(text("Lineage: ").size(14.0).font(medium())).push(text(document.lineage.id.clone()).size(13.0).font(cosmic::iced::Font::MONOSPACE)))
                    .push(Row::new().push(text("Revision: ").size(14.0).font(medium())).push(text(document.lineage.revision.to_string()).size(14.0))),
            );
        }
        let enabled = available && document.is_some();
        let placement = dropdown(
            local.then(|| "Local machine".to_string()),
            "Choose placement…",
            vec![
                ("Choose placement…".to_string(), cont(Message::ClearPlacement)),
                ("Local machine".to_string(), cont(Message::SelectLocalPlacement)),
            ],
            state.placement_open,
            enabled.then_some(cont(Message::PlacementMenu(!state.placement_open))),
            cont(Message::PlacementMenu(false)),
            400.0,
            true,
        );
        let mut confirm = widget::checkbox(state.confirmed)
            .label("I confirm local placement. Import creates a new paused Activity and starts no work; destination capability, approval, budget, and worker controls remain authoritative.")
            .size(13.0)
            .text_size(14.0);
        if enabled && local {
            confirm = confirm.on_toggle(|value| cont(Message::Confirm(value)));
        }
        import = import
            .push(Column::new().spacing(6).push(text("Execution placement").size(14.0)).push(placement))
            .push(confirm)
            .push(md_button(
                None,
                if matches!(self.pending, Some(super::Action::ImportContinuity { .. })) { "Importing…" } else { "Import paused Activity" },
                Btn::Primary,
                (enabled && local && state.confirmed).then_some(cont(Message::Import)),
            ));
        card = card.push(hrule()).push(import);
        if let Some(error) = &state.input_error {
            card = card.push(colored(error.as_str(), 14.0, styles::active().destructive));
        }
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
fn continuity_control(
    label: String,
    message: Message,
    enabled: bool,
) -> Element<'static, AppMessage> {
    control(label, ActivityMessage::Continuity(message), enabled)
}

fn copy_control(label: String, enabled: bool) -> Element<'static, AppMessage> {
    let mut button = widget::button::text(label);
    if enabled {
        button = button.on_press(AppMessage::CopyActivityContinuity);
    }
    button.into()
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/activities/continuity.rs"
    ));
}
