//! The phone connector: the outbound relay connection and the local network
//! listener, a Noise IK responder per phone connection and in-process dispatch
//! of decrypted requests to the agent web Router.

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::Request;
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio::sync::{mpsc, Mutex, OwnedSemaphorePermit, Semaphore};
use tokio::task::{AbortHandle, JoinHandle, JoinSet};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, WebSocketConfig};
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
pub(super) const LAN_PORT: u16 = 47913;
const MAX_LAN_ADDRESSES: usize = 4;
/// Interfaces of containers and virtual machines, which no phone can reach.
const VIRTUAL_INTERFACES: &[&str] =
    &["docker", "br-", "veth", "virbr", "vnet", "vmnet", "vboxnet", "lxc", "lxdbr", "podman", "cni", "flannel"];
/// The largest Noise message, and so the largest WebSocket message of a phone.
pub(super) const MAX_NOISE_MESSAGE: usize = 65535;
/// From the connection to the first Noise message.
pub(super) const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
/// Direct connections that have not completed the handshake.
pub(super) const MAX_UNAUTHORIZED: usize = 32;
/// Together with the send timeouts, closes a removed phone within 5 seconds.
const AUTHORIZATION_CHECK: Duration = Duration::from_secs(2);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);
const CONNECTOR_TICK: Duration = Duration::from_secs(2);
const CLEANUP_INTERVAL: Duration = Duration::from_secs(3600);
const RESTART_DELAY: Duration = Duration::from_secs(30);
const UNAUTHORIZED: &str = "phone_authorization_required";
const DROPPED_HEADERS: &[&str] = &[
    "authorization", "cookie", "host", "origin", "content-length", "connection", "keep-alive",
    "proxy-authorization", "proxy-connection", "te", "trailer", "transfer-encoding", "upgrade",
];

/// What a phone connection needs of this computer, over any transport.
#[derive(Clone)]
pub(super) struct Host {
    router: axum::Router,
    owner_uid: u32,
    private_key: Arc<[u8]>,
    /// Set where the handshake tells phones the addresses to connect directly.
    lan_port: Option<u16>,
}

impl Host {
    fn new(private_key: &str, router: axum::Router, owner_uid: u32, lan_port: Option<u16>) -> Result<Self, String> {
        let private_key = unb64(private_key).ok_or("this computer's identity has an invalid private key")?;
        Ok(Self { router, owner_uid, private_key: private_key.into(), lan_port })
    }
}

pub(super) struct Ctx {
    pub config: Config,
    host: Host,
}

impl Ctx {
    pub(super) fn new(
        config: Config,
        router: axum::Router,
        owner_uid: u32,
        lan_port: Option<u16>,
    ) -> Result<Self, String> {
        let host = Host::new(&config.private_key, router, owner_uid, lan_port)?;
        Ok(Self { config, host })
    }
}

impl From<Arc<Ctx>> for Host {
    fn from(ctx: Arc<Ctx>) -> Self {
        ctx.host.clone()
    }
}

/// Serves phones that connect directly, with whatever identity this computer
/// has at that moment.
#[derive(Clone)]
pub(super) struct Direct {
    router: axum::Router,
    owner_uid: u32,
    lan_port: Option<u16>,
    waiting: Arc<Semaphore>,
}

impl Direct {
    pub(super) fn new(router: axum::Router, owner_uid: u32, lan_port: Option<u16>) -> Self {
        Self { router, owner_uid, lan_port, waiting: Arc::new(Semaphore::new(MAX_UNAUTHORIZED)) }
    }

    /// A place for one connection until its handshake, if one is free.
    pub(super) fn reserve(&self) -> Option<OwnedSemaphorePermit> {
        self.waiting.clone().try_acquire_owned().ok()
    }

    fn host(&self) -> Result<Host, String> {
        let identity = binding::load_identity()?.ok_or("this computer has no identity")?;
        Host::new(&identity.private_key, self.router.clone(), self.owner_uid, self.lan_port)
    }

    /// Runs one connected WebSocket until either side ends it.
    pub(super) async fn serve<W, R, E>(
        self,
        sink: W,
        stream: R,
        deadline: Instant,
        place: OwnedSemaphorePermit,
    ) where
        W: Sink<Message> + Unpin + Send + 'static,
        W::Error: Send,
        R: Stream<Item = Result<Message, E>> + Unpin + Send + 'static,
        E: Send,
    {
        match self.host() {
            Ok(host) => direct_phone(host, sink, stream, deadline, place).await,
            Err(error) => eprintln!("yu cloud: refused a direct connection ({error})"),
        }
    }
}

/// A background task that ends with its owner.
struct Task(JoinHandle<()>);

impl Drop for Task {
    fn drop(&mut self) {
        self.0.abort();
    }
}

enum End {
    Retry(String),
    Unclaimed,
    Revoked,
}

/// Loads what requests need. Needed once this computer has an identity.
fn agent_router() -> Result<(axum::Router, u32), String> {
    crate::crypto::install_tls_provider();
    let owner_uid = state::current_owner_uid()?;
    state::validate_owner_storage(owner_uid)?;
    auth::load_or_generate_token()?;
    auth::ensure_signing_key()?;
    let agent = crate::config::current_snapshot().agent.clone();
    let state = state::AppState::new_with_locality(agent, owner_uid, false);
    Ok((server::build_app(state), owner_uid))
}

/// The local network listener, announced to the pairing command.
struct Lan {
    _task: Task,
    _presence: binding::Presence,
}

async fn listen(direct: Direct) -> Result<Lan, String> {
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::UNSPECIFIED, LAN_PORT))
        .await
        .map_err(|error| format!("TCP port {LAN_PORT}: {error}"))?;
    let presence = binding::announce_lan()?;
    Ok(Lan { _task: Task(tokio::spawn(serve_lan(direct, listener))), _presence: presence })
}

/// One cloud binding on the relay.
struct Bound {
    device_id: String,
    public_key: String,
    task: Task,
}

fn bind(config: Config, router: axum::Router, owner_uid: u32) -> Result<Bound, String> {
    let (device_id, public_key) = (config.device_id.clone(), config.public_key.clone());
    let ctx = Arc::new(Ctx::new(config, router, owner_uid, Some(LAN_PORT))?);
    let task = Task(tokio::spawn(async move {
        let _push = Task(tokio::spawn(super::push::run(ctx.clone())));
        if let Err(error) = stay_connected(&ctx).await {
            eprintln!("yu cloud: {error}");
            tokio::time::sleep(RESTART_DELAY).await;
        }
    }));
    Ok(Bound { device_id, public_key, task })
}

/// Follows the stored state: listens on the local network while this computer
/// has an identity, and stays on the relay while it is bound to an account.
pub(super) async fn run() -> Result<Value, String> {
    let mut agent = None;
    let mut lan: Option<Lan> = None;
    let mut cloud: Option<Bound> = None;
    let mut problem = String::new();
    let mut cleanup_at = Instant::now();
    loop {
        if Instant::now() >= cleanup_at {
            cleanup_at = Instant::now() + CLEANUP_INTERVAL;
            tokio::spawn(async {
                if let Err(error) = super::delete_ended_bindings().await {
                    eprintln!("yu cloud: remove ended bindings: {error}");
                }
            });
        }
        let current = binding::load_identity().and_then(|identity| Ok((identity, binding::load_config()?)));
        let mut failure = String::new();
        match current {
            // Open connections end by themselves once their phone is unknown.
            Ok((None, _)) => {
                (lan, cloud) = (None, None);
                if binding::is_legacy().unwrap_or(false) {
                    failure = super::LEGACY_PAIRING.into();
                }
            }
            Ok((Some(_), config)) => {
                let (router, owner_uid) = match &agent {
                    Some(agent) => agent,
                    None => agent.insert(agent_router()?),
                };
                if lan.is_none() {
                    match listen(Direct::new(router.clone(), *owner_uid, Some(LAN_PORT))).await {
                        Ok(listener) => lan = Some(listener),
                        Err(error) => failure = format!("direct Wi-Fi access is unavailable ({error})"),
                    }
                }
                if cloud.as_ref().is_some_and(|bound| {
                    bound.task.0.is_finished()
                        || config.as_ref().is_none_or(|config| {
                            config.device_id != bound.device_id || config.public_key != bound.public_key
                        })
                }) {
                    cloud = None;
                }
                if let (None, Some(config)) = (&cloud, config) {
                    cloud = Some(bind(config, router.clone(), *owner_uid)?);
                }
            }
            Err(error) => failure = error,
        }
        if failure != problem {
            if !failure.is_empty() {
                eprintln!("yu cloud: {failure}");
            }
            problem = failure;
        }
        tokio::time::sleep(CONNECTOR_TICK).await;
    }
}

/// Keeps this binding on the relay until it ends.
pub(super) async fn stay_connected(ctx: &Arc<Ctx>) -> Result<Value, String> {
    let device_id = &ctx.config.device_id;
    let mut backoff = 1;
    loop {
        match session(ctx, &mut backoff).await {
            End::Revoked => {
                eprintln!("yu cloud: {}", super::end_rejected_binding(device_id)?);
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
    let _writer = Task(tokio::spawn(async move {
        while let Some(message) = outgoing.recv().await {
            if sink.send(message).await.is_err() {
                break;
            }
        }
    }));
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
async fn serve_lan(direct: Direct, listener: tokio::net::TcpListener) {
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(_) => {
                tokio::time::sleep(Duration::from_secs(1)).await;
                continue;
            }
        };
        if !matches!(peer.ip(), IpAddr::V4(ip) if is_local(ip)) {
            continue;
        }
        let Some(place) = direct.reserve() else { continue };
        let direct = direct.clone();
        tokio::spawn(async move {
            let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
            let limits = WebSocketConfig::default()
                .max_message_size(Some(MAX_NOISE_MESSAGE))
                .max_frame_size(Some(MAX_NOISE_MESSAGE));
            let accept = tokio_tungstenite::accept_async_with_config(stream, Some(limits));
            if let Ok(Ok(socket)) = tokio::time::timeout_at(deadline.into(), accept).await {
                let (sink, stream) = socket.split();
                direct.serve(sink, stream, deadline, place).await;
            }
        });
    }
}

/// A phone whose WebSocket is the channel itself.
async fn direct_phone<W, R, E>(
    host: Host,
    mut sink: W,
    mut stream: R,
    deadline: Instant,
    place: OwnedSemaphorePermit,
) where
    W: Sink<Message> + Unpin + Send + 'static,
    W::Error: Send,
    R: Stream<Item = Result<Message, E>> + Unpin + Send + 'static,
    E: Send,
{
    let (out, mut outgoing) = mpsc::channel::<Message>(64);
    let (tx, rx) = mpsc::channel::<Vec<u8>>(64);
    let mut writer = Task(tokio::spawn(async move {
        while let Some(message) = outgoing.recv().await {
            let close = matches!(message, Message::Close(_));
            if sink.send(message).await.is_err() || close {
                break;
            }
        }
    }));
    let pinger = out.clone();
    let reader = Task(tokio::spawn(async move {
        let mut ping = tokio::time::interval(Duration::from_secs(25));
        let mut heard = Instant::now();
        loop {
            tokio::select! {
                _ = ping.tick() => {
                    // A full queue already carries traffic.
                    let sent = pinger.try_send(Message::Ping(Default::default()));
                    if heard.elapsed() > Duration::from_secs(70)
                        || matches!(sent, Err(mpsc::error::TrySendError::Closed(_)))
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
    }));
    connection(host, None, rx, out, deadline, Some(place)).await;
    drop(reader);
    // The close message may still be on its way; a stalled phone is cut off.
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, &mut writer.0).await;
}

fn is_local(ip: Ipv4Addr) -> bool {
    ip.is_private() || ip.is_link_local()
}

/// Up to four addresses of this computer on local networks, the one of the
/// default route first.
pub(super) fn lan_addresses(port: u16) -> Vec<String> {
    let mut found: Vec<Ipv4Addr> = default_route_address().into_iter().collect();
    found.extend(interface_addresses());
    let mut addresses: Vec<String> = Vec::new();
    for ip in found.into_iter().filter(|ip| is_local(*ip)) {
        let address = format!("{ip}:{port}");
        if !addresses.contains(&address) {
            addresses.push(address);
        }
    }
    addresses.truncate(MAX_LAN_ADDRESSES);
    addresses
}

fn default_route_address() -> Option<Ipv4Addr> {
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    // Connecting a UDP socket only selects the route; nothing is sent.
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    match socket.local_addr().ok()?.ip() {
        IpAddr::V4(ip) => Some(ip),
        IpAddr::V6(_) => None,
    }
}

/// IPv4 addresses of the active network interfaces.
fn interface_addresses() -> Vec<Ipv4Addr> {
    let mut list: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut list) } != 0 {
        return Vec::new();
    }
    let mut addresses = Vec::new();
    let mut next = list;
    // SAFETY: the list and everything it points to stay valid until
    // `freeifaddrs`; an AF_INET address is a `sockaddr_in`.
    while let Some(entry) = unsafe { next.as_ref() } {
        next = entry.ifa_next;
        let flags = entry.ifa_flags as libc::c_int;
        let active = libc::IFF_UP | libc::IFF_RUNNING;
        if flags & active != active
            || flags & (libc::IFF_LOOPBACK | libc::IFF_POINTOPOINT) != 0
            || entry.ifa_addr.is_null()
            || i32::from(unsafe { (*entry.ifa_addr).sa_family }) != libc::AF_INET
        {
            continue;
        }
        let name = unsafe { std::ffi::CStr::from_ptr(entry.ifa_name) }.to_string_lossy();
        if VIRTUAL_INTERFACES.iter().any(|prefix| name.starts_with(prefix)) {
            continue;
        }
        let address = unsafe { std::ptr::read_unaligned(entry.ifa_addr.cast::<libc::sockaddr_in>()) };
        addresses.push(Ipv4Addr::from(u32::from_be(address.sin_addr.s_addr)));
    }
    unsafe { libc::freeifaddrs(list) };
    addresses
}

struct Link {
    channel: Option<u32>,
    /// Public key the handshake authenticated.
    phone: String,
    source: Channel,
    out: mpsc::Sender<Message>,
    noise: Mutex<snow::TransportState>,
    /// One owner token per phone connection: Web App views are bound to the
    /// token that opened them, so later calls from the same phone must reuse it.
    token: std::sync::Mutex<Option<(String, u64)>>,
}

impl Link {
    fn token(&self, host: &Host) -> Result<String, String> {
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
        let issued = auth::exchange_bootstrap_token(&bootstrap, host.owner_uid, Some(300))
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

    async fn send_json(&self, id: u32, status: u16, body: &Value) {
        let headers = json!({ "content-type": "application/json", "cache-control": "no-store" });
        self.send_head(&json!({ "id": id, "status": status, "headers": headers })).await;
        self.send(RES_BODY, id, body.to_string().as_bytes()).await;
        self.send(RES_END, id, &[]).await;
    }

    /// The phone's channels while it may use this connection. State that
    /// cannot be read ends the connection as well; the phone may try again.
    fn authorized(&self) -> Result<Vec<Channel>, &'static str> {
        match binding::connected_phone(&self.phone, self.source) {
            Ok(via) => via.ok_or(UNAUTHORIZED),
            Err(error) => {
                eprintln!("yu cloud: cannot check a phone's authorization ({error})");
                Err("")
            }
        }
    }

    /// Returns once the phone may no longer use this connection.
    async fn revoked(&self) -> &'static str {
        loop {
            tokio::time::sleep(AUTHORIZATION_CHECK).await;
            if let Err(reason) = self.authorized() {
                return reason;
            }
        }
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
    host: impl Into<Host>,
    channel: Option<u32>,
    incoming: mpsc::Receiver<Vec<u8>>,
    out: mpsc::Sender<Message>,
) {
    let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
    connection(host.into(), channel, incoming, out, deadline, None).await;
}

/// `place` is given back once the phone is authorized.
async fn connection(
    host: Host,
    channel: Option<u32>,
    mut incoming: mpsc::Receiver<Vec<u8>>,
    out: mpsc::Sender<Message>,
    deadline: Instant,
    place: Option<OwnedSemaphorePermit>,
) {
    let source = if channel.is_some() { Channel::Cloud } else { Channel::Direct };
    let first = match tokio::time::timeout_at(deadline.into(), incoming.recv()).await {
        Ok(Some(first)) => Ok(first),
        Ok(None) => return,
        Err(_) => Err("handshake_failed"),
    };
    let (transport, reply, phone) = match first.and_then(|first| handshake(&host, &first, source)) {
        Ok(result) => result,
        Err(reason) => {
            let _ = out.send(wrap(channel, CLOSE, reason.as_bytes())).await;
            return;
        }
    };
    drop(place);
    if out.send(wrap(channel, DATA, &reply)).await.is_err() {
        return;
    }
    let link = Arc::new(Link {
        channel,
        phone,
        source,
        out,
        noise: Mutex::new(transport),
        token: std::sync::Mutex::new(None),
    });
    // Leaving `requests` also stops the requests that are still running.
    let reason = tokio::select! {
        reason = requests(&host, &link, incoming) => reason,
        reason = link.revoked() => reason,
    };
    let close = link.out.send(wrap(channel, CLOSE, reason.as_bytes()));
    let _ = tokio::time::timeout(CLOSE_TIMEOUT, close).await;
}

/// Runs the phone's requests until the connection ends and returns why.
async fn requests(host: &Host, link: &Arc<Link>, mut incoming: mpsc::Receiver<Vec<u8>>) -> &'static str {
    let mut pending: HashMap<u32, (Head, Vec<u8>)> = HashMap::new();
    let mut running: HashMap<u32, AbortHandle> = HashMap::new();
    let mut tasks = JoinSet::new();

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
                let via = match link.authorized() {
                    Ok(via) => via,
                    Err(reason) => return reason,
                };
                while tasks.try_join_next().is_some() {}
                running.retain(|_, task| !task.is_finished());
                running.insert(id, tasks.spawn(dispatch(host.clone(), link.clone(), via, head, body)));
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
    ""
}

/// Returns the transport, the reply and the phone's public key.
fn handshake(
    host: &Host,
    message: &[u8],
    source: Channel,
) -> Result<(snow::TransportState, Vec<u8>, String), &'static str> {
    let failed = "handshake_failed";
    let mut noise = snow::Builder::new(noise_params(NOISE_IK))
        .local_private_key(&host.private_key)
        .and_then(|builder| builder.build_responder())
        .map_err(|_| failed)?;
    let mut buffer = vec![0u8; MAX_NOISE_MESSAGE];
    let len = noise.read_message(message, &mut buffer).map_err(|_| failed)?;
    let phone = b64(noise.get_remote_static().ok_or(failed)?);
    if !binding::authorize_phone_key(&phone, &buffer[..len], source).map_err(|_| failed)? {
        return Err(UNAUTHORIZED);
    }
    // The reply tells the phone where to reach this computer directly.
    let addresses = match host.lan_port {
        Some(port) if binding::lan_is_announced().unwrap_or(false) => lan_addresses(port),
        _ => Vec::new(),
    };
    let hint = (!addresses.is_empty()).then(|| json!({ "lan": addresses }).to_string());
    let len = noise
        .write_message(hint.as_deref().unwrap_or_default().as_bytes(), &mut buffer)
        .map_err(|_| failed)?;
    let transport = noise.into_transport_mode().map_err(|_| failed)?;
    Ok((transport, buffer[..len].to_vec(), phone))
}

async fn dispatch(host: Host, link: Arc<Link>, via: Vec<Channel>, head: Head, body: Vec<u8>) {
    let id = head.id;
    // Answered here, because only this connection knows which phone is asking.
    if head.method == "GET" && head.path.split('?').next() == Some("/api/phone-binding") {
        link.send_json(id, 200, &json!({ "via": via })).await;
        return;
    }
    let response = match link.token(&host).and_then(|token| build_request(&token, head, body)) {
        Ok(request) => match tower::ServiceExt::oneshot(host.router.clone(), request).await {
            Ok(response) => response,
            Err(never) => match never {},
        },
        Err(error) => {
            link.send_json(id, 400, &json!({ "error": error })).await;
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
