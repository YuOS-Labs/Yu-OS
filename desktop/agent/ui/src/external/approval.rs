//! Permission requests of external agents: checking the operation a card
//! shows, and binding every read and answer to that exact card.

use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use reqwest::Method;
use serde::Deserialize;
use serde_json::Value;
use yuos_agent_protocol::{
    BridgeEndpoint, ErrorCode, ErrorEnvelope, ExternalPermissionDetails, ExternalPermissionOption,
    ExternalPermissionRequest, ExternalReview, ExternalReviewReason, external_operation_sha256,
};

use super::{ExternalState, permission_decision};
use crate::bridge::{bridge_url, validate_response_protocol, versioned_request};
use crate::fl;

const MAX_COMPUTER_BYTES: usize = 1024 * 1024;
const MAX_PHONE_BYTES: usize = 32 * 1024;
const MAX_PHONE_FIELDS: usize = 256;
const MAX_PHONE_ID_BYTES: usize = 256;
const MAX_PHONE_KIND_BYTES: usize = 64;
const MAX_TITLE_BYTES: usize = 1024;
/// A card that just appeared, changed or moved cannot be allowed yet, so the
/// second click of a double click never allows what took the first one's place.
const SETTLE: Duration = Duration::from_millis(400);

static SERIAL: AtomicU64 = AtomicU64::new(1);

/// One version of one request's card. A changed or replayed request gets a new
/// serial, so whatever was meant for the earlier card no longer matches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    pub(crate) session: String,
    pub(crate) request_id: String,
    /// Zero asks about a request whose card is gone.
    pub(crate) serial: u64,
}

/// What a button of a card sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub(crate) card: Card,
    /// `None` declines the request.
    pub(crate) option_id: Option<String>,
    /// The operation the user saw; a refusal needs none.
    pub(crate) operation_sha256: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Retry(Card),
    Loaded(Card, Result<ExternalPermissionDetails, Failure>),
    Answered(Card, Result<(), Failure>),
    Dismiss(String),
}

impl Message {
    pub(crate) fn session(&self) -> &str {
        match self {
            Self::Retry(card) | Self::Loaded(card, _) | Self::Answered(card, _) => &card.session,
            Self::Dismiss(session) => session,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// Answered elsewhere, cancelled, or the bridge restarted.
    NotPending,
    /// The bridge now describes a different operation.
    Changed,
    TooLong,
    /// The bridge refused the request for another reason.
    Rejected(String),
    /// No usable reply, so the bridge may or may not have acted.
    Unknown(String),
}

impl Failure {
    fn text(self) -> String {
        match self {
            Self::NotPending => fl!("external-approval-handled"),
            Self::Changed => fl!("external-approval-changed"),
            Self::TooLong => fl!("external-approval-too-long"),
            Self::Rejected(error) | Self::Unknown(error) => error,
        }
    }
}

/// A checked operation as the card shows it, control characters made visible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Operation {
    pub(crate) tool_call_id: String,
    pub(crate) kind: String,
    pub(crate) title: String,
    /// Names and values in the order of the description.
    pub(crate) fields: Vec<(String, String)>,
    /// The agent left out, or sent in an unknown form, part of the operation.
    pub(crate) incomplete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Body {
    /// To be read from the bridge.
    Unread,
    Reading,
    /// Not read, or not what the request describes. It can be read again.
    Failed(String),
    TooLong,
    Shown(Operation),
}

#[derive(Debug, Clone)]
pub(crate) struct PendingPermission {
    session: String,
    pub(crate) request_id: String,
    serial: u64,
    pub(crate) title: String,
    /// As the agent offers them; it may offer no refusal.
    pub(crate) options: Vec<ExternalPermissionOption>,
    review: ExternalReview,
    review_reason: Vec<ExternalReviewReason>,
    operation_sha256: String,
    pub(crate) body: Body,
    /// An answer is on its way.
    pub(crate) sending: bool,
    /// An answer was sent but its result is unknown.
    unconfirmed: bool,
    /// Why the last answer did not settle the request.
    pub(crate) problem: Option<String>,
    settled: Instant,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Field {
    name: String,
    value: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Description {
    tool_call_id: String,
    kind: String,
    title: String,
    fields: Vec<Field>,
}

/// `text` with control and bidirectional formatting characters written out, so
/// they cannot hide or reorder what the user reads. Newlines and tabs stay.
pub(crate) fn visible(text: &str) -> Cow<'_, str> {
    let hidden = |ch: char| {
        (ch.is_control() && !matches!(ch, '\n' | '\t'))
            || matches!(ch, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    if !text.chars().any(hidden) {
        return text.into();
    }
    let mut shown = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        if hidden(ch) {
            shown.push_str(&format!("\\u{{{:04X}}}", u32::from(ch)));
        } else {
            shown.push(ch);
        }
    }
    shown.into()
}

/// Whether an event's `preview` of a title may stand for the full `title`.
fn previews(preview: &str, title: &str) -> bool {
    preview == title
        || (title.len() > MAX_TITLE_BYTES && preview.strip_suffix('…').is_some_and(|start| title.starts_with(start)))
}

impl PendingPermission {
    fn new(session: &str, request: ExternalPermissionRequest) -> Self {
        let mut permission = Self {
            session: session.to_string(),
            request_id: request.request_id,
            serial: SERIAL.fetch_add(1, Ordering::Relaxed),
            title: request.title,
            options: request.options,
            review: request.review,
            review_reason: request.review_reason,
            operation_sha256: request.operation_sha256,
            body: Body::Unread,
            sending: false,
            unconfirmed: false,
            problem: None,
            settled: Instant::now(),
        };
        permission.body = match permission.review {
            ExternalReview::Phone => permission.check(request.operation_json.as_deref()),
            ExternalReview::Computer => Body::Unread,
            ExternalReview::None => Body::TooLong,
        };
        permission
    }

    pub(crate) fn serial(&self) -> u64 {
        self.serial
    }

    /// The whole title once it is known; an event may shorten it.
    pub(crate) fn heading(&self) -> Cow<'_, str> {
        match &self.body {
            Body::Shown(operation) => operation.title.as_str().into(),
            _ => visible(&self.title),
        }
    }

    pub(crate) fn card(&self) -> Card {
        Card { session: self.session.clone(), request_id: self.request_id.clone(), serial: self.serial }
    }

    /// The operation in `json` if it is exactly the one this request names and
    /// the card can show all of it.
    fn check(&self, json: Option<&str>) -> Body {
        json.and_then(|json| self.operation(json))
            .map_or_else(|| Body::Failed(fl!("external-approval-unverified")), Body::Shown)
    }

    fn operation(&self, json: &str) -> Option<Operation> {
        if json.len() > MAX_COMPUTER_BYTES || external_operation_sha256(json) != self.operation_sha256 {
            return None;
        }
        let raw: Description = serde_json::from_str(json).ok()?;
        let incomplete = raw.tool_call_id.is_empty()
            || raw.fields.is_empty()
            || raw.fields.iter().any(|field| field.name == "content.other")
            || self.review_reason.iter().any(|reason| *reason != ExternalReviewReason::TooLong);
        let agrees = match self.review {
            ExternalReview::Phone => {
                raw.title == self.title
                    && !incomplete
                    && self.review_reason.is_empty()
                    && json.len() <= MAX_PHONE_BYTES
                    && raw.fields.len() <= MAX_PHONE_FIELDS
                    && raw.tool_call_id.len() <= MAX_PHONE_ID_BYTES
                    && raw.kind.len() <= MAX_PHONE_KIND_BYTES
                    && raw.title.len() <= MAX_TITLE_BYTES
            }
            ExternalReview::Computer => previews(&self.title, &raw.title),
            ExternalReview::None => false,
        };
        let shown = |text: &str| visible(text).into_owned();
        agrees.then(|| Operation {
            tool_call_id: shown(&raw.tool_call_id),
            kind: shown(&raw.kind),
            title: shown(&raw.title),
            fields: raw.fields.iter().map(|field| (shown(&field.name), shown(&field.value))).collect(),
            incomplete,
        })
    }

    fn read(&mut self, details: ExternalPermissionDetails) {
        self.body = if details.request_id != self.request_id
            || details.review != self.review
            || details.review_reason != self.review_reason
            || details.operation_sha256 != self.operation_sha256
        {
            // The event that describes the new operation replaces this card.
            Body::Failed(fl!("external-approval-unverified"))
        } else if self.review == ExternalReview::None {
            Body::TooLong
        } else {
            self.check(details.operation_json.as_deref())
        };
        self.settled = Instant::now();
    }

    /// Whether `option` refuses. The bridge looks at every option with the ID.
    fn refuses(&self, option: &ExternalPermissionOption) -> bool {
        self.options.iter().filter(|other| other.id == option.id).all(|other| other.kind.starts_with("reject"))
    }

    pub(crate) fn offers_refusal(&self) -> bool {
        self.options.iter().any(|option| self.refuses(option))
    }

    /// The options the user may pick now: refusals always, the others only for
    /// an operation that the card shows whole.
    pub(crate) fn choices(&self) -> impl Iterator<Item = &ExternalPermissionOption> {
        self.options.iter().filter(|option| self.refuses(option) || matches!(self.body, Body::Shown(_)))
    }

    pub(crate) fn answer(&self, option: Option<&ExternalPermissionOption>) -> Answer {
        Answer {
            card: self.card(),
            option_id: option.map(|option| option.id.clone()),
            operation_sha256: option
                .filter(|option| !self.refuses(option))
                .map(|_| self.operation_sha256.clone()),
        }
    }

    /// Whether `answer` is one that this card offers now.
    fn accepts(&self, answer: &Answer) -> bool {
        let offered = match &answer.option_id {
            None => answer.operation_sha256.is_none(),
            Some(id) => self
                .choices()
                .any(|option| option.id == *id && self.answer(Some(option)) == *answer),
        };
        offered && !self.sending && (answer.operation_sha256.is_none() || self.settled.elapsed() >= SETTLE)
    }

    #[cfg(test)]
    pub(crate) fn settle(&mut self) {
        self.settled -= SETTLE;
    }
}

impl ExternalState {
    fn permission(&mut self, card: &Card) -> Option<&mut PendingPermission> {
        self.permissions
            .iter_mut()
            .find(|permission| permission.serial == card.serial && permission.request_id == card.request_id)
    }

    /// Show `request`, in place of the earlier card if it has one.
    pub(super) fn request_permission(&mut self, request: ExternalPermissionRequest) {
        let permission = PendingPermission::new(&self.id, request);
        match self.permissions.iter_mut().find(|existing| existing.request_id == permission.request_id) {
            Some(existing) => *existing = permission,
            None => self.permissions.push(permission),
        }
    }

    fn remove_permission(&mut self, request_id: &str) {
        if let Some(index) = self.permissions.iter().position(|permission| permission.request_id == request_id) {
            self.permissions.remove(index);
            for moved in &mut self.permissions[index..] {
                moved.settled = Instant::now();
            }
        }
    }

    /// The request is over, whoever answered it.
    pub(super) fn permission_resolved(&mut self, request_id: &str) {
        if self.permissions.iter().any(|permission| permission.request_id == request_id && permission.unconfirmed) {
            self.notice = Some(fl!("external-approval-handled"));
        }
        self.remove_permission(request_id);
    }

    /// What outlives a new event log: the notice, and the requests to ask about
    /// because an answer to them was not confirmed.
    pub(super) fn carry_approvals(&mut self, fresh: &mut Self) {
        fresh.notice = self.notice.take();
        fresh.unconfirmed = std::mem::take(&mut self.unconfirmed);
        let open = self.permissions.iter().filter(|permission| permission.unconfirmed);
        fresh.unconfirmed.extend(open.map(|permission| permission.request_id.clone()));
    }

    /// The operations to read from the bridge now. Each is returned once.
    pub(crate) fn approvals_to_read(&mut self) -> Vec<Card> {
        let session = self.id.clone();
        let mut cards: Vec<Card> = self
            .unconfirmed
            .drain(..)
            .map(|request_id| Card { session: session.clone(), request_id, serial: 0 })
            .collect();
        for permission in self.permissions.iter_mut().filter(|permission| permission.body == Body::Unread) {
            permission.body = Body::Reading;
            cards.push(permission.card());
        }
        cards
    }

    /// The request body for `answer`, or `None` if its card has since changed,
    /// is already being answered, or does not offer it.
    pub(crate) fn decide(&mut self, answer: &Answer) -> Option<Value> {
        let permission = self.permission(&answer.card).filter(|permission| permission.accepts(answer))?;
        permission.sending = true;
        permission.problem = None;
        self.notice = None;
        Some(permission_decision(
            &answer.card.request_id,
            answer.option_id.as_deref(),
            answer.operation_sha256.as_deref(),
        ))
    }

    pub(crate) fn update_approval(&mut self, message: Message) {
        match message {
            Message::Retry(card) => {
                if let Some(permission) = self.permission(&card)
                    && matches!(permission.body, Body::Failed(_))
                {
                    permission.body = Body::Unread;
                }
            }
            Message::Loaded(card, result) => self.loaded(&card, result),
            Message::Answered(card, result) => self.answered(&card, result),
            Message::Dismiss(_) => self.notice = None,
        }
    }

    fn loaded(&mut self, card: &Card, result: Result<ExternalPermissionDetails, Failure>) {
        let gone = card.serial == 0;
        match result {
            Err(Failure::NotPending) if gone || self.permission(card).is_some() => {
                self.remove_permission(&card.request_id);
                self.notice = Some(fl!("external-approval-handled"));
            }
            Err(_) if gone => self.notice = Some(fl!("external-approval-unconfirmed")),
            result => {
                let Some(permission) = self.permission(card) else {
                    return;
                };
                match result {
                    Ok(details) => {
                        // The request still waits, so an unconfirmed answer did not settle it.
                        permission.unconfirmed = false;
                        permission.read(details);
                    }
                    Err(failure) => {
                        permission.body =
                            Body::Failed(fl!("external-approval-load-failed", error = failure.text()));
                    }
                }
            }
        }
    }

    fn answered(&mut self, card: &Card, result: Result<(), Failure>) {
        match result {
            Ok(()) => self.remove_permission(&card.request_id),
            Err(Failure::NotPending) => {
                self.remove_permission(&card.request_id);
                self.notice = Some(fl!("external-approval-handled"));
            }
            Err(failure) => {
                let Some(permission) = self.permission(card) else {
                    if matches!(failure, Failure::Unknown(_)) {
                        self.unconfirmed.push(card.request_id.clone());
                    }
                    return;
                };
                permission.sending = false;
                match failure {
                    Failure::TooLong => permission.body = Body::TooLong,
                    Failure::Changed => {
                        permission.body = Body::Unread;
                        permission.problem = Some(fl!("external-approval-changed"));
                    }
                    // Only read whether the request still waits; never send the answer again.
                    Failure::Unknown(_) => {
                        permission.body = Body::Unread;
                        permission.unconfirmed = true;
                        permission.problem = Some(fl!("external-approval-unconfirmed"));
                    }
                    failure => {
                        permission.problem = Some(fl!("external-approval-failed", error = failure.text()));
                    }
                }
            }
        }
    }
}

// ------------------------------------------------------------------ HTTP

async fn send(
    endpoint: &BridgeEndpoint,
    method: Method,
    path: &[&str],
    body: Option<&Value>,
) -> Result<Vec<u8>, Failure> {
    let unknown = |error: anyhow::Error| Failure::Unknown(format!("{error:#}"));
    let rejected = |error: anyhow::Error| Failure::Rejected(format!("{error:#}"));
    let mut url = url::Url::parse(&bridge_url(endpoint, "/api/external-agents/sessions"))
        .map_err(|error| rejected(error.into()))?;
    if let Ok(mut segments) = url.path_segments_mut() {
        segments.extend(path);
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|error| rejected(error.into()))?;
    let (mut request, selected) = versioned_request(client.request(method, url), endpoint).map_err(rejected)?;
    request = request.bearer_auth(&endpoint.token);
    if let Some(body) = body {
        request = request.json(body);
    }
    let response = request.send().await.map_err(|error| unknown(error.into()))?;
    validate_response_protocol(&response, selected).map_err(unknown)?;
    let status = response.status();
    let bytes = response.bytes().await.map_err(|error| unknown(error.into()))?;
    if status.is_success() {
        return Ok(bytes.to_vec());
    }
    let envelope = serde_json::from_slice::<ErrorEnvelope>(&bytes).ok();
    Err(match envelope {
        Some(ErrorEnvelope { code: ErrorCode::ApprovalNotPending, .. }) => Failure::NotPending,
        Some(ErrorEnvelope { code: ErrorCode::ApprovalChanged, .. }) => Failure::Changed,
        Some(ErrorEnvelope { code: ErrorCode::ApprovalTooLong, .. }) => Failure::TooLong,
        _ if status.is_server_error() => Failure::Unknown(status.to_string()),
        Some(envelope) => Failure::Rejected(envelope.error),
        None => Failure::Rejected(status.to_string()),
    })
}

/// Read the whole operation behind `card` from the local bridge.
pub(crate) async fn load(endpoint: BridgeEndpoint, card: Card) -> Message {
    let path = [card.session.as_str(), "permissions", &card.request_id];
    let result = send(&endpoint, Method::GET, &path, None).await.and_then(|bytes| {
        serde_json::from_slice(&bytes).map_err(|_| Failure::Unknown(fl!("bridge-decode-failed")))
    });
    Message::Loaded(card, result)
}

/// Send one decision, once.
pub(crate) async fn submit(endpoint: BridgeEndpoint, card: Card, decision: Value) -> Message {
    let result = send(&endpoint, Method::POST, &[&card.session, "permission"], Some(&decision)).await;
    Message::Answered(card, result.map(|_| ()))
}
