//! What `yu agent serve` offers phones at an address the owner enters: a
//! one-time code is exchanged for this computer's key, then a WebSocket carries
//! the same Noise channel as the local network. Both authenticate the phone
//! themselves, so they stay outside the Web token check.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::ws::{CloseFrame, Message as WebMessage, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::sync::Semaphore;
use tokio_tungstenite::tungstenite::Message;

use super::relay::{Direct, HANDSHAKE_TIMEOUT, MAX_NOISE_MESSAGE};
use super::state::{self, Redemption};
use crate::agent::web::{server, state::AppState};
use crate::config::AgentConfig;

const VERSION: u64 = 1;
const MAX_REQUEST: usize = 4 * 1024;
const MAX_CONCURRENT: usize = 8;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Slows down guessing; the place stays taken even if the phone hangs up.
const WRONG_CODE_DELAY: Duration = Duration::from_secs(1);
const PURGE_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone)]
struct Phones {
    direct: Direct,
    pairing: Arc<Semaphore>,
}

/// Adds the phone endpoints to the Web `app`. Everything else, including
/// unknown paths, keeps going through `app` and its token check.
pub(crate) fn with_phones(app: Router, agent: AgentConfig, owner_uid: u32) -> Router {
    // Phones are remote, even where the Web UI is served to this computer only.
    let requests = server::build_app(AppState::new_with_locality(agent, owner_uid, false));
    tokio::spawn(async {
        loop {
            tokio::time::sleep(PURGE_INTERVAL).await;
            if let Err(error) = state::purge_manual_code() {
                eprintln!("yu cloud: remove an old pairing code: {error}");
            }
        }
    });
    Router::new()
        .route("/api/phone-pairing", get(supported).post(redeem))
        .route("/api/phone-link", get(connect))
        .with_state(Phones {
            direct: Direct::new(requests, owner_uid, None),
            pairing: Arc::new(Semaphore::new(MAX_CONCURRENT)),
        })
        .merge(app)
}

async fn supported() -> Response {
    reply(StatusCode::OK, json!({ "phone_pairing": VERSION }))
}

async fn redeem(State(phones): State<Phones>, body: Body) -> Response {
    let Ok(place) = phones.pairing.try_acquire_owned() else {
        return busy();
    };
    let body = tokio::time::timeout(REQUEST_TIMEOUT, axum::body::to_bytes(body, MAX_REQUEST)).await;
    let Some(request) = body
        .ok()
        .and_then(Result::ok)
        .and_then(|body| serde_json::from_slice::<Value>(&body).ok())
        .filter(Value::is_object)
    else {
        return refuse(StatusCode::BAD_REQUEST, "invalid_request", "请求无效，请更新 App");
    };
    if request["version"].as_u64() != Some(VERSION) {
        return refuse(StatusCode::UPGRADE_REQUIRED, "version_mismatch", "请更新 App 或电脑");
    }
    let (Some(code), Some(secret_sha256)) = (
        request["code"].as_str().filter(|code| state::is_manual_code(code)),
        request["secret_sha256"].as_str().filter(|digest| is_sha256(digest)),
    ) else {
        return refuse(StatusCode::BAD_REQUEST, "invalid_request", "请检查配对码");
    };
    match state::redeem_manual_code(code, secret_sha256) {
        Ok(Redemption::Accepted { name, public_key, expires_at }) => reply(
            StatusCode::OK,
            json!({
                "version": VERSION,
                "name": name,
                "pc_public_key": public_key,
                "expires_at": expires_at,
            }),
        ),
        Ok(Redemption::InvalidCode) => {
            let delay = tokio::spawn(async move {
                tokio::time::sleep(WRONG_CODE_DELAY).await;
                drop(place);
            });
            let _ = delay.await;
            refuse(StatusCode::FORBIDDEN, "invalid_code", "配对码不正确或已失效，请检查或重新生成")
        }
        Ok(Redemption::CodeUsed) => {
            refuse(StatusCode::CONFLICT, "code_used", "配对码已使用，请重新生成")
        }
        Ok(Redemption::CodeExpired) => {
            refuse(StatusCode::GONE, "code_expired", "配对码已过期，请重新生成")
        }
        Ok(Redemption::PhoneLimit) => {
            refuse(StatusCode::CONFLICT, "phone_limit", "请先在电脑上移除一部手机")
        }
        Err(error) => {
            eprintln!("yu cloud: redeem a pairing code: {error}");
            refuse(StatusCode::INTERNAL_SERVER_ERROR, "internal_error", "电脑暂时无法处理，请重试")
        }
    }
}

async fn connect(State(phones): State<Phones>, upgrade: WebSocketUpgrade) -> Response {
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    let Some(place) = phones.direct.reserve() else {
        return busy();
    };
    upgrade
        .max_message_size(MAX_NOISE_MESSAGE)
        .max_frame_size(MAX_NOISE_MESSAGE)
        .on_upgrade(move |socket| async move {
            let (sink, stream) = socket.split();
            let sink = sink.with(|message| std::future::ready(Ok::<_, axum::Error>(to_web(message))));
            let stream = stream.map(|message| message.map(from_web));
            phones.direct.serve(sink, stream, deadline, place).await;
        })
}

// axum and the relay client use different releases of the same library.

fn to_web(message: Message) -> WebMessage {
    match message {
        Message::Binary(data) => WebMessage::Binary(data),
        Message::Close(frame) => WebMessage::Close(frame.map(|frame| CloseFrame {
            code: frame.code.into(),
            reason: frame.reason.as_str().into(),
        })),
        // The connection itself sends nothing else.
        _ => WebMessage::Ping(Default::default()),
    }
}

fn from_web(message: WebMessage) -> Message {
    match message {
        WebMessage::Binary(data) => Message::Binary(data),
        WebMessage::Close(_) => Message::Close(None),
        // Only shows that the phone is still there.
        _ => Message::Pong(Default::default()),
    }
}

fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn busy() -> Response {
    refuse(StatusCode::TOO_MANY_REQUESTS, "busy", "服务器忙，请稍后再试")
}

fn refuse(status: StatusCode, code: &str, error: &str) -> Response {
    reply(status, json!({ "error": error, "code": code }))
}

fn reply(status: StatusCode, body: Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}
