//! Outbound relay connection: Noise IK responder per phone connection and
//! in-process dispatch of decrypted requests to the agent web Router.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::Request;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::{mpsc, Mutex};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

use super::state::{self as binding, Channel};
use super::{b64, noise_params, unb64, Config, NOISE_IK};
use crate::agent::web::{auth, server, state};

const OPEN: u8 = 1;
const DATA: u8 = 2;
const CLOSE: u8 = 3;

const REQ_HEAD: u8 = 1;
const REQ_BODY: u8 = 2;
const REQ_END: u8 = 3;
const RES_HEAD: u8 = 4;
const RES_BODY: u8 = 5;
const RES_END: u8 = 6;
const CANCEL: u8 = 7;

const MAX_PLAINTEXT: usize = 60 * 1024;
const MAX_REQUEST_BODY: usize = 64 * 1024 * 1024;
const CLOUD_HOST: &str = "yu-cloud";
/// Phones on the same network connect here directly, with the same Noise channel.
const LAN_PORT: u16 = 47913;
const DROPPED_HEADERS: &[&str] = &[
    "authorization", "cookie", "host", "origin", "content-length", "connection", "keep-alive",
    "proxy-authorization", "proxy-connection", "te", "trailer", "transfer-encoding", "upgrade",
];

pub(super) struct Ctx {
    pub config: Config,
    router: axum::Router,
    owner_uid: u32,
    private_key: Vec<u8>,
    lan_port: Option<u16>,
}

impl Ctx {
    pub(super) fn new(
        config: Config,
        router: axum::Router,
        owner_uid: u32,
        lan_port: Option<u16>,
    ) -> Result<Self, String> {
        let private_key = unb64(&config.private_key).ok_or("this computer's identity has an invalid private key")?;
        Ok(Self { config, router, owner_uid, private_key, lan_port })
    }
}

enum End {
    Retry(String),
    Unclaimed,
    Revoked,
}

pub(super) async fn run(config: Config) -> Result<Value, String> {
    crate::crypto::install_tls_provider();
    let owner_uid = state::current_owner_uid()?;
    state::validate_owner_storage(owner_uid)?;
    auth::load_or_generate_token()?;
    auth::ensure_signing_key()?;
    let agent = crate::config::current_snapshot().agent.clone();
    let router = server::build_app(state::AppState::new_with_locality(agent, owner_uid, false));
    let lan = tokio::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, LAN_PORT)).await;
    if let Err(error) = &lan {
        eprintln!("yu cloud: direct Wi-Fi access is unavailable ({error})");
    }
    let lan_port = lan.as_ref().ok().map(|_| LAN_PORT);
    let ctx = Arc::new(Ctx::new(config, router, owner_uid, lan_port)?);
    let push = tokio::spawn(super::push::run(ctx.clone()));
    let lan = lan.ok().map(|listener| tokio::spawn(serve_lan(ctx.clone(), listener)));
    let result = stay_connected(&ctx).await;
    push.abort();
    if let Some(lan) = lan {
        lan.abort();
    }
    result
}

/// Keeps this binding on the relay until it ends.
pub(super) async fn stay_connected(ctx: &Arc<Ctx>) -> Result<Value, String> {
    let device_id = &ctx.config.device_id;
    let mut backoff = 1;
    loop {
        match session(ctx, &mut backoff).await {
            End::Revoked => {
                // Direct authorizations and a newer binding stay.
                eprintln!("yu cloud: {}", revoked_message(binding::unbind_cloud(device_id)?));
                return Ok(json!({ "status": "unbound" }));
            }
            // The pairing waits for the account to scan, and the phone connects
            // right after the claim, so poll briefly instead of backing off.
            End::Unclaimed => {
                if binding::load_config()?.is_none_or(|current| current.device_id != *device_id) {
                    return Ok(json!({ "status": "unbound" }));
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            End::Retry(reason) => {
                eprintln!("yu cloud: relay disconnected ({reason}); retrying in {backoff}s");
                tokio::time::sleep(Duration::from_secs(backoff)).await;
                backoff = (backoff * 2).min(30);
            }
        }
    }
}

/// `unbound` is false when the rejected binding was no longer the current one.
pub(super) fn revoked_message(unbound: bool) -> &'static str {
    if unbound {
        "this computer was unbound from its account; run `yu cloud pair` to bind it again"
    } else {
        "the connection of an earlier binding ended"
    }
}

async fn session(ctx: &Arc<Ctx>, backoff: &mut u64) -> End {
    let url = format!(
        "{}/v1/relay/device",
        ctx.config.server.replacen("https://", "wss://", 1).replacen("http://", "ws://", 1)
    );
    let mut request = match url.into_client_request() {
        Ok(request) => request,
        Err(error) => return End::Retry(error.to_string()),
    };
    match ctx.config.authorization().parse() {
        Ok(value) => request.headers_mut().insert("authorization", value),
        Err(_) => return End::Revoked,
    };
    let socket = match tokio_tungstenite::connect_async(request).await {
        Ok((socket, _)) => socket,
        Err(WsError::Http(response)) if response.status() == 401 => return End::Revoked,
        Err(WsError::Http(response)) if response.status() == 403 => return End::Unclaimed,
        Err(error) => return End::Retry(error.to_string()),
    };
    *backoff = 1;
    eprintln!("yu cloud: connected to {}", ctx.config.server);

    let (mut sink, mut stream) = socket.split();
    let (out, mut outgoing) = mpsc::channel::<Message>(64);
    let writer = tokio::spawn(async move {
        while let Some(message) = outgoing.recv().await {
            if sink.send(message).await.is_err() {
                break;
            }
        }
    });
    let mut phones: HashMap<u32, mpsc::Sender<Vec<u8>>> = HashMap::new();
    let reason = loop {
        let message = match tokio::time::timeout(Duration::from_secs(70), stream.next()).await {
            Ok(Some(Ok(message))) => message,
            Ok(Some(Err(error))) => break error.to_string(),
            Ok(None) => break "closed".to_string(),
            Err(_) => break "timed out".to_string(),
        };
        let data = match message {
            Message::Binary(data) if data.len() >= 5 => data,
            Message::Close(_) => break "closed by server".to_string(),
            _ => continue,
        };
        let channel = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
        let payload = data[5..].to_vec();
        match data[4] {
            OPEN => {
                let (tx, rx) = mpsc::channel(64);
                phones.insert(channel, tx);
                tokio::spawn(phone(ctx.clone(), Some(channel), rx, out.clone()));
            }
            DATA => {
                if let Some(tx) = phones.get(&channel) {
                    if tx.send(payload).await.is_err() {
                        phones.remove(&channel);
                    }
                }
            }
            CLOSE => {
                phones.remove(&channel);
            }
            _ => {}
        }
    };
    writer.abort();
    End::Retry(reason)
}

fn frame(channel: u32, kind: u8, payload: &[u8]) -> Message {
    let mut data = Vec::with_capacity(payload.len() + 5);
    data.extend_from_slice(&channel.to_be_bytes());
    data.push(kind);
    data.extend_from_slice(payload);
    Message::Binary(data.into())
}

/// A relay channel carries the channel header; a LAN socket is the channel
/// itself, and closes with the code the relay uses for a computer's reason.
fn wrap(channel: Option<u32>, kind: u8, payload: &[u8]) -> Message {
    match channel {
        Some(channel) => frame(channel, kind, payload),
        None if kind == DATA => Message::Binary(payload.to_vec().into()),
        None => Message::Close(Some(CloseFrame {
            code: CloseCode::from(4403),
            reason: String::from_utf8_lossy(payload).into_owned().into(),
        })),
    }
}

/// Accepts phones on the local network; anything else is dropped unanswered.
async fn serve_lan(ctx: Arc<Ctx>, listener: tokio::net::TcpListener) {
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(_) => {
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        if !matches!(peer.ip(), IpAddr::V4(ip) if ip.is_private() || ip.is_link_local()) {
            continue;
        }
        let ctx = ctx.clone();
        tokio::spawn(async move {
            if let Ok(socket) = tokio_tungstenite::accept_async(stream).await {
                lan_phone(ctx, socket).await;
            }
        });
    }
}

async fn lan_phone(ctx: Arc<Ctx>, socket: tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>) {
    let (mut sink, mut stream) = socket.split();
    let (out, mut outgoing) = mpsc::channel::<Message>(64);
    let (tx, rx) = mpsc::channel::<Vec<u8>>(64);
    let writer = tokio::spawn(async move {
        while let Some(message) = outgoing.recv().await {
            let close = matches!(message, Message::Close(_));
            if sink.send(message).await.is_err() || close {
                break;
            }
        }
    });
    let pinger = out.clone();
    let reader = tokio::spawn(async move {
        let mut ping = tokio::time::interval(Duration::from_secs(25));
        let mut heard = Instant::now();
        loop {
            tokio::select! {
                _ = ping.tick() => {
                    if heard.elapsed() > Duration::from_secs(70)
                        || pinger.send(Message::Ping(Default::default())).await.is_err()
                    {
                        break;
                    }
                }
                message = stream.next() => match message {
                    Some(Ok(Message::Binary(data))) => {
                        heard = Instant::now();
                        if tx.send(data.to_vec()).await.is_err() {
                            break;
                        }
                    }
                    Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                    Some(Ok(_)) => heard = Instant::now(),
                },
            }
        }
    });
    phone(ctx, None, rx, out).await;
    reader.abort();
    let _ = writer.await;
}

/// This computer's address on the local network, if it has one.
fn lan_address(ctx: &Ctx) -> Option<String> {
    let port = ctx.lan_port?;
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    // Connecting a UDP socket only selects the route; nothing is sent.
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if ip.is_private() || ip.is_link_local() => Some(format!("{ip}:{port}")),
        _ => None,
    }
}

struct Link {
    channel: Option<u32>,
    out: mpsc::Sender<Message>,
    noise: Mutex<snow::TransportState>,
    /// One owner token per phone connection: Web App views are bound to the
    /// token that opened them, so later calls from the same phone must reuse it.
    token: std::sync::Mutex<Option<(String, u64)>>,
}

impl Link {
    fn token(&self, ctx: &Ctx) -> Result<String, String> {
        let mut token = self.token.lock().map_err(|_| "relay token is unavailable".to_string())?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| error.to_string())?
            .as_secs();
        if let Some((value, expires_at)) = token.as_ref() {
            if *expires_at > now + 60 {
                return Ok(value.clone());
            }
        }
        let bootstrap = auth::load_or_generate_token()?;
        let issued = auth::exchange_bootstrap_token(&bootstrap, ctx.owner_uid, Some(300))
            .map_err(|error| error.to_string())?;
        *token = Some((issued.access_token.clone(), issued.expires_at));
        Ok(issued.access_token)
    }

    async fn send(&self, kind: u8, id: u32, data: &[u8]) -> bool {
        let mut plain = vec![kind];
        plain.extend_from_slice(&id.to_be_bytes());
        plain.extend_from_slice(data);
        self.encrypt(plain).await
    }

    async fn send_head(&self, head: &Value) -> bool {
        let mut plain = vec![RES_HEAD];
        plain.extend_from_slice(head.to_string().as_bytes());
        self.encrypt(plain).await
    }

    async fn encrypt(&self, plain: Vec<u8>) -> bool {
        let mut noise = self.noise.lock().await;
        let mut buffer = vec![0u8; plain.len() + 16];
        let Ok(len) = noise.write_message(&plain, &mut buffer) else {
            return false;
        };
        buffer.truncate(len);
        self.out.send(wrap(self.channel, DATA, &buffer)).await.is_ok()
    }
}

#[derive(Deserialize)]
struct Head {
    id: u32,
    method: String,
    path: String,
    #[serde(default)]
    headers: HashMap<String, String>,
}

/// One phone connection: handshake, then multiplexed requests.
pub(super) async fn phone(
    ctx: Arc<Ctx>,
    channel: Option<u32>,
    mut incoming: mpsc::Receiver<Vec<u8>>,
    out: mpsc::Sender<Message>,
) {
    let Some(first) = incoming.recv().await else { return };
    let source = if channel.is_some() { Channel::Cloud } else { Channel::Direct };
    let (transport, reply) = match handshake(&ctx, &first, source) {
        Ok(result) => result,
        Err(reason) => {
            let _ = out.send(wrap(channel, CLOSE, reason.as_bytes())).await;
            return;
        }
    };
    if out.send(wrap(channel, DATA, &reply)).await.is_err() {
        return;
    }
    let link = Arc::new(Link { channel, out, noise: Mutex::new(transport), token: std::sync::Mutex::new(None) });
    let mut pending: HashMap<u32, (Head, Vec<u8>)> = HashMap::new();
    let mut running: HashMap<u32, tokio::task::JoinHandle<()>> = HashMap::new();

    while let Some(ciphertext) = incoming.recv().await {
        let mut plain = vec![0u8; ciphertext.len()];
        let len = match link.noise.lock().await.read_message(&ciphertext, &mut plain) {
            Ok(len) => len,
            Err(_) => break,
        };
        plain.truncate(len);
        let Some((&kind, rest)) = plain.split_first() else { break };
        if kind == REQ_HEAD {
            let Ok(head) = serde_json::from_slice::<Head>(rest) else { break };
            pending.insert(head.id, (head, Vec::new()));
            continue;
        }
        if rest.len() < 4 {
            break;
        }
        let id = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]);
        match kind {
            REQ_BODY => {
                let Some((_, body)) = pending.get_mut(&id) else { continue };
                if body.len() + rest.len() - 4 > MAX_REQUEST_BODY {
                    break;
                }
                body.extend_from_slice(&rest[4..]);
            }
            REQ_END => {
                let Some((head, body)) = pending.remove(&id) else { continue };
                let task = tokio::spawn(dispatch(ctx.clone(), link.clone(), head, body));
                running.retain(|_, task| !task.is_finished());
                running.insert(id, task);
            }
            CANCEL => {
                pending.remove(&id);
                if let Some(task) = running.remove(&id) {
                    task.abort();
                }
            }
            _ => break,
        }
    }
    for task in running.values() {
        task.abort();
    }
    let _ = link.out.send(wrap(channel, CLOSE, &[])).await;
}

fn handshake(
    ctx: &Ctx,
    message: &[u8],
    source: Channel,
) -> Result<(snow::TransportState, Vec<u8>), &'static str> {
    let failed = "handshake_failed";
    let mut noise = snow::Builder::new(noise_params(NOISE_IK))
        .local_private_key(&ctx.private_key)
        .and_then(|builder| builder.build_responder())
        .map_err(|_| failed)?;
    let mut buffer = vec![0u8; 65535];
    let len = noise.read_message(message, &mut buffer).map_err(|_| failed)?;
    let phone = b64(noise.get_remote_static().ok_or(failed)?);
    if !binding::authorize_phone_key(&phone, &buffer[..len], source).map_err(|_| failed)? {
        return Err("phone_authorization_required");
    }
    // The reply tells the phone where to reach this computer directly.
    let hint = lan_address(ctx).map(|address| json!({ "lan": [address] }).to_string());
    let len = noise
        .write_message(hint.as_deref().unwrap_or_default().as_bytes(), &mut buffer)
        .map_err(|_| failed)?;
    let transport = noise.into_transport_mode().map_err(|_| failed)?;
    Ok((transport, buffer[..len].to_vec()))
}

async fn dispatch(ctx: Arc<Ctx>, link: Arc<Link>, head: Head, body: Vec<u8>) {
    let id = head.id;
    let response = match link.token(&ctx).and_then(|token| build_request(&token, head, body)) {
        Ok(request) => match tower::ServiceExt::oneshot(ctx.router.clone(), request).await {
            Ok(response) => response,
            Err(never) => match never {},
        },
        Err(error) => {
            let body = json!({ "error": error }).to_string();
            link.send_head(&json!({ "id": id, "status": 400, "headers": { "content-type": "application/json" } }))
                .await;
            link.send(RES_BODY, id, body.as_bytes()).await;
            link.send(RES_END, id, &[]).await;
            return;
        }
    };
    let (parts, body) = response.into_parts();
    let headers: serde_json::Map<String, Value> = parts
        .headers
        .iter()
        .filter(|(name, _)| !DROPPED_HEADERS.contains(&name.as_str()))
        .filter_map(|(name, value)| Some((name.to_string(), Value::from(value.to_str().ok()?))))
        .collect();
    if !link.send_head(&json!({ "id": id, "status": parts.status.as_u16(), "headers": headers })).await {
        return;
    }
    let mut stream = body.into_data_stream();
    while let Some(Ok(chunk)) = stream.next().await {
        for piece in chunk.chunks(MAX_PLAINTEXT - 5) {
            if !link.send(RES_BODY, id, piece).await {
                return;
            }
        }
    }
    link.send(RES_END, id, &[]).await;
}

fn build_request(token: &str, head: Head, body: Vec<u8>) -> Result<Request<Body>, String> {
    if !head.path.starts_with('/') || head.path.starts_with("//") {
        return Err("invalid request path".into());
    }
    let mut builder = Request::builder().method(head.method.as_str()).uri(&head.path);
    for (name, value) in &head.headers {
        let name = name.to_ascii_lowercase();
        if !DROPPED_HEADERS.contains(&name.as_str()) {
            builder = builder.header(name, value);
        }
    }
    builder
        .header("authorization", format!("Bearer {token}"))
        .header("host", CLOUD_HOST)
        .header("origin", format!("https://{CLOUD_HOST}"))
        .body(Body::from(body))
        .map_err(|error| error.to_string())
}
