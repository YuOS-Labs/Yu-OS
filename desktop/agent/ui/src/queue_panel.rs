use crate::icons::{self, lucide};
use crate::styles::{self, Btn};
use crate::views::{icon_button, muted, text_button};
use crate::{Message as AppMessage, bridge, fl};
use cosmic::{
    Element,
    app::Task,
    iced::widget::text::Wrapping,
    iced::{Alignment, Length},
    theme,
    widget::{Column, Row, container, text},
};
use yuos_agent_protocol::{BridgeEndpoint, FollowUp, FollowUpQueue};

#[derive(Clone, Debug)]
pub enum Message {
    Poll(Option<String>),
    Loaded(u64, Result<FollowUpQueue, String>),
    Cancel(String),
    AskAll,
    KeepAll,
    CancelAll,
    Cancelled(u64, Result<(), String>),
}
#[derive(Default)]
pub struct QueuePanel {
    task_id: Option<String>,
    generation: u64,
    queue: Option<FollowUpQueue>,
    loading: bool,
    cancelling: bool,
    selection: Option<Vec<FollowUp>>,
    error: Option<String>,
}
impl QueuePanel {
    pub fn tail_task_id(&self) -> Option<String> {
        self.queue
            .as_ref()
            .and_then(|q| q.tasks.last())
            .map(|t| t.id.clone())
    }

    pub fn count(&self) -> usize {
        self.queue.as_ref().map_or(0, |q| q.tasks.len())
    }

    pub fn tasks(&self) -> &[FollowUp] {
        self.queue.as_ref().map_or(&[], |q| q.tasks.as_slice())
    }

    pub fn is_busy(&self) -> bool {
        self.cancelling
    }

    pub fn update(
        &mut self,
        message: Message,
        endpoint: Option<BridgeEndpoint>,
    ) -> Task<AppMessage> {
        match message {
            Message::Poll(id) => {
                if self.task_id != id {
                    self.task_id = id;
                    self.queue = None;
                    self.loading = false;
                    self.cancelling = false;
                    self.error = None;
                    self.selection = None;
                    self.generation = self.generation.wrapping_add(1);
                }
                if self.loading || self.cancelling {
                    return Task::none();
                }
                let (Some(id), Some(endpoint)) = (self.task_id.clone(), endpoint) else {
                    return Task::none();
                };
                self.loading = true;
                self.generation = self.generation.wrapping_add(1);
                let generation = self.generation;
                Task::perform(
                    async move {
                        bridge::fetch_followups(endpoint, &id)
                            .await
                            .map_err(|error| format!("{error:#}"))
                    },
                    move |result| {
                        cosmic::Action::App(AppMessage::Queue(Message::Loaded(generation, result)))
                    },
                )
            }
            Message::Loaded(generation, result) if generation == self.generation => {
                self.loading = false;
                match result {
                    Ok(queue) => {
                        self.queue = Some(queue);
                        self.error = None
                    }
                    Err(error) => {
                        self.queue = None;
                        self.error = Some(error)
                    }
                }
                Task::none()
            }
            Message::AskAll => {
                self.selection = self.queue.as_ref().map(|queue| queue.tasks.clone());
                Task::none()
            }
            Message::KeepAll => {
                self.selection = None;
                Task::none()
            }
            Message::Cancel(id) => self.cancel(vec![id], endpoint),
            Message::CancelAll if self.selection.is_some() => {
                let ids = self
                    .selection
                    .as_ref()
                    .map(|tasks| tasks.iter().map(|task| task.id.clone()).collect())
                    .unwrap_or_default();
                self.cancel(ids, endpoint)
            }
            Message::Cancelled(generation, result) if generation == self.generation => {
                self.cancelling = false;
                match result {
                    Ok(()) => {
                        self.selection = None;
                        self.loading = false;
                        self.update(Message::Poll(self.task_id.clone()), endpoint)
                    }
                    Err(error) => {
                        self.error = Some(error);
                        Task::none()
                    }
                }
            }
            _ => Task::none(),
        }
    }
    fn cancel(&mut self, ids: Vec<String>, endpoint: Option<BridgeEndpoint>) -> Task<AppMessage> {
        if self.cancelling {
            return Task::none();
        }
        let Some(endpoint) = endpoint else {
            self.error = Some(fl!("bridge-offline"));
            return Task::none();
        };
        if ids.iter().any(|id| Some(id) == self.task_id.as_ref()) {
            self.error = Some(fl!("queue-current-excluded"));
            return Task::none();
        }
        if ids.iter().any(|id| {
            !self
                .queue
                .as_ref()
                .is_some_and(|queue| queue.tasks.iter().any(|task| &task.id == id))
        }) {
            self.error = Some(fl!("queue-invalid-selection"));
            return Task::none();
        }
        self.cancelling = true;
        self.loading = false;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        Task::perform(
            async move {
                for id in ids.into_iter().rev() {
                    bridge::cancel_followup(endpoint.clone(), &id)
                        .await
                        .map_err(|error| format!("{error:#}"))?;
                }
                Ok(())
            },
            move |result| {
                cosmic::Action::App(AppMessage::Queue(Message::Cancelled(generation, result)))
            },
        )
    }

    #[allow(dead_code)]
    pub fn view(&self) -> Element<'_, AppMessage> {
        self.view_with_local(&[], false)
            .unwrap_or_else(|| Column::new().into())
    }

    /// Orca's queued-message cards: steer, edit, reorder or delete each one,
    /// or send them all as one turn. `rebuilding` blocks edits while the
    /// App re-chains the queue.
    pub fn view_with_local(
        &self,
        local_pending: &[String],
        rebuilding: bool,
    ) -> Option<Element<'_, AppMessage>> {
        let server_tasks: &[FollowUp] = self
            .selection
            .as_deref()
            .or_else(|| self.queue.as_ref().map(|q| q.tasks.as_slice()))
            .unwrap_or(&[]);
        let truncated = self.queue.as_ref().is_some_and(|q| q.truncated);
        let has_items = !server_tasks.is_empty() || !local_pending.is_empty() || truncated;
        if !has_items && self.error.is_none() {
            return None;
        }

        let mut rows = Column::new().spacing(4).width(Length::Fill);

        if let Some(error) = &self.error {
            rows = rows.push(
                Row::new()
                    .push(
                        text(error)
                            .size(11.5)
                            .class(theme::Text::Color(styles::active().destructive))
                            .width(Length::Fill),
                    )
                    .push(icon_button(
                        icons::REFRESH_CW,
                        12,
                        22.0,
                        Btn::Ghost,
                        Some(AppMessage::Queue(Message::Poll(self.task_id.clone()))),
                    ))
                    .spacing(6)
                    .align_y(Alignment::Center),
            );
        }

        let editable = !self.cancelling
            && !rebuilding
            && self.selection.is_none()
            && self.queue.as_ref().is_some_and(|q| !q.tasks.is_empty());
        let last = server_tasks.len().saturating_sub(1);
        for (index, task) in server_tasks.iter().enumerate() {
            let preview = task.prompt.lines().next().unwrap_or(&task.prompt).trim();
            let action = |message: AppMessage| editable.then_some(message);
            let cancel_msg = (!self.cancelling
                && self.queue.as_ref().is_some_and(|q| !q.tasks.is_empty()))
            .then_some(AppMessage::Queue(Message::Cancel(task.id.clone())));
            rows = rows.push(
                Row::new()
                    .push(lucide(icons::CLOCK, 12))
                    .push(
                        text(preview)
                            .size(12.5)
                            .wrapping(Wrapping::None)
                            .width(Length::Fill),
                    )
                    .push(icon_button(
                        icons::CHEVRON_UP,
                        12,
                        22.0,
                        Btn::Ghost,
                        (index > 0).then(|| action(AppMessage::QueueMove(task.id.clone(), true))).flatten(),
                    ))
                    .push(icon_button(
                        icons::CHEVRON_DOWN,
                        12,
                        22.0,
                        Btn::Ghost,
                        (index < last).then(|| action(AppMessage::QueueMove(task.id.clone(), false))).flatten(),
                    ))
                    .push(icon_button(
                        icons::ZAP,
                        12,
                        22.0,
                        Btn::Ghost,
                        action(AppMessage::QueueSteer(task.id.clone())),
                    ))
                    .push(icon_button(
                        icons::PENCIL,
                        12,
                        22.0,
                        Btn::Ghost,
                        action(AppMessage::QueueEdit(task.id.clone())),
                    ))
                    .push(icon_button(icons::X, 12, 22.0, Btn::Ghost, cancel_msg))
                    .spacing(4)
                    .align_y(Alignment::Center),
            );
        }

        for prompt in local_pending {
            let preview = prompt.lines().next().unwrap_or(prompt).trim();
            rows = rows.push(
                Row::new()
                    .push(crate::agent_mark::waiting(13.0))
                    .push(
                        muted(preview.to_string(), 12.5)
                            .wrapping(Wrapping::None)
                            .width(Length::Fill),
                    )
                    .spacing(8)
                    .align_y(Alignment::Center),
            );
        }

        if server_tasks.len() > 1 && !self.cancelling {
            let mut footer = Row::new()
                .push(cosmic::widget::space::horizontal())
                .spacing(6)
                .align_y(Alignment::Center);
            if self.selection.is_some() {
                footer = footer
                    .push(text_button(
                        None,
                        fl!("queue-keep"),
                        Btn::Ghost,
                        24.0,
                        Some(AppMessage::Queue(Message::KeepAll)),
                    ))
                    .push(text_button(
                        None,
                        fl!("queue-confirm-all"),
                        Btn::Destructive,
                        24.0,
                        Some(AppMessage::Queue(Message::CancelAll)),
                    ));
            } else {
                footer = footer
                    .push(text_button(
                        None,
                        fl!("clear"),
                        Btn::Ghost,
                        22.0,
                        Some(AppMessage::Queue(Message::AskAll)),
                    ))
                    .push(text_button(
                        Some(icons::SEND),
                        fl!("send-all"),
                        Btn::Outline,
                        22.0,
                        editable.then_some(AppMessage::QueueSendAll),
                    ));
            }
            rows = rows.push(footer);
        }

        Some(
            container(rows)
                .padding([8, 12])
                .width(Length::Fill)
                .class(theme::Container::custom(styles::queue_tray))
                .into(),
        )
    }
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/queue_panel.rs"
    ));
}
