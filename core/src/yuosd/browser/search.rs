//! Isolated headless Helium web and image search managed by yuosd.
//!
//! Keeps one warm bubblewrap-contained Helium instance per owner UID (reaped
//! automatically after 60s idle) so cookies persist within a session and
//! searches complete in ~0.7–1.5s without touching the user's Helium profile
//! or requiring third-party search API keys.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::process::Stdio;
use std::sync::OnceLock;
use std::time::Duration;

use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::Mutex as AsyncMutex;
use url::Url;

use crate::caps::{Cap, Scope, Verb};
use crate::extension_host::spawn::{attach_current_process, ResourceGroup};
use crate::yuosd::authority::Decision;
use crate::yuosd::protocol::BrokerError;
use crate::yuosd::state::DaemonState;
use crate::yuosd::wire::requests::BrowserSearch;

const HELIUM: &str = "/opt/helium/helium";
const BWRAP: &str = "/usr/bin/bwrap";
const MAX_FRAME: usize = 8 * 1024 * 1024;
const IDLE_TTL: Duration = Duration::from_secs(60);
const DEFAULT_MAX_RESULTS: u8 = 5;
const MAX_RESULTS_LIMIT: u8 = 10;
const DEFAULT_TIMEOUT_SECS: u16 = 20;
const CHROME_UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/136.0.0.0 Safari/537.36";

const START_SEARCH_HELIUM: &str = r#"
import os
os.dup2(0, 3)
os.dup2(1, 4)
null = os.open("/dev/null", os.O_RDWR | os.O_CLOEXEC)
os.dup2(null, 0)
os.dup2(null, 1)
binary = "/opt/helium/helium"
os.execv(binary, [
    binary,
    "--headless=new",
    "--remote-debugging-pipe",
    "--user-data-dir=/tmp/helium",
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-blink-features=AutomationControlled",
    "--disable-crash-reporter",
    "--disable-dev-shm-usage",
    "--disable-extensions",
    "--disable-sync",
    "--metrics-recording-only",
    "--window-size=1280,900",
    "--lang=en-US",
    "--user-agent=Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/136.0.0.0 Safari/537.36",
    "--disable-gpu",
    "about:blank",
])
"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SearchKind {
    Web,
    Image,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EngineKind {
    Google,
    DuckDuckGo,
    Bing,
}

impl EngineKind {
    const fn name(self) -> &'static str {
        match self {
            Self::Google => "google",
            Self::DuckDuckGo => "duckduckgo",
            Self::Bing => "bing",
        }
    }

    const fn host(self) -> &'static str {
        match self {
            Self::Google => "www.google.com",
            Self::DuckDuckGo => "duckduckgo.com",
            Self::Bing => "www.bing.com",
        }
    }

    fn search_url(self, kind: SearchKind, query: &str, max_results: u8) -> String {
        let encoded: String = url::form_urlencoded::byte_serialize(query.as_bytes()).collect();
        match (self, kind) {
            (Self::Google, SearchKind::Web) => {
                let num = max_results.saturating_add(4).min(15);
                format!("https://www.google.com/search?q={encoded}&udm=14&hl=en&num={num}")
            }
            (Self::Google, SearchKind::Image) => {
                format!("https://www.google.com/search?q={encoded}&udm=2&hl=en")
            }
            (Self::DuckDuckGo, SearchKind::Web) => {
                format!("https://duckduckgo.com/?q={encoded}&ia=web")
            }
            (Self::DuckDuckGo, SearchKind::Image) => {
                format!("https://duckduckgo.com/?q={encoded}&iax=images&ia=images")
            }
            (Self::Bing, SearchKind::Web) => {
                format!("https://www.bing.com/search?q={encoded}")
            }
            (Self::Bing, SearchKind::Image) => {
                format!("https://www.bing.com/images/search?q={encoded}")
            }
        }
    }
}

struct WarmBrowser {
    cdp: SearchCdp,
    generation: u64,
}

struct BrowserPool {
    sessions: HashMap<u32, WarmBrowser>,
    next_gen: u64,
}

static POOL: OnceLock<AsyncMutex<BrowserPool>> = OnceLock::new();

fn pool() -> &'static AsyncMutex<BrowserPool> {
    POOL.get_or_init(|| {
        AsyncMutex::new(BrowserPool {
            sessions: HashMap::new(),
            next_gen: 1,
        })
    })
}

async fn take_warm(owner: u32) -> Option<SearchCdp> {
    let mut guard = pool().lock().await;
    guard.sessions.remove(&owner).map(|w| w.cdp)
}

async fn put_warm(owner: u32, cdp: SearchCdp) {
    let expected_gen = {
        let mut guard = pool().lock().await;
        let generation = guard.next_gen;
        guard.next_gen = guard.next_gen.wrapping_add(1).max(1);
        guard.sessions.insert(owner, WarmBrowser { cdp, generation });
        generation
    };
    tokio::spawn(async move {
        tokio::time::sleep(IDLE_TTL).await;
        let mut guard = pool().lock().await;
        if guard
            .sessions
            .get(&owner)
            .is_some_and(|w| w.generation == expected_gen)
        {
            guard.sessions.remove(&owner);
        }
    });
}

pub(super) async fn search(
    params: Value,
    authority: &Decision,
    state: &DaemonState,
) -> Result<Value, BrokerError> {
    let request: BrowserSearch = serde_json::from_value(params).map_err(|error| {
        BrokerError::execution(format!("invalid browser search request: {error}"))
    })?;
    let query = request.query.as_str().trim();
    if query.is_empty() {
        return Err(BrokerError::execution("search query must not be empty"));
    }
    let kind = match request.kind.as_ref().map(|v| v.as_str()).unwrap_or("web") {
        "web" => SearchKind::Web,
        "image" => SearchKind::Image,
        _ => return Err(BrokerError::execution("search kind must be web or image")),
    };
    let engines: &[EngineKind] = match request.engine.as_ref().map(|v| v.as_str()).unwrap_or("auto") {
        "auto" => &[EngineKind::Google, EngineKind::DuckDuckGo, EngineKind::Bing],
        "google" => &[EngineKind::Google],
        "duckduckgo" | "ddg" => &[EngineKind::DuckDuckGo],
        "bing" => &[EngineKind::Bing],
        _ => {
            return Err(BrokerError::execution(
                "search engine must be auto, google, duckduckgo, or bing",
            ))
        }
    };
    let max_results = request
        .max_results
        .unwrap_or(DEFAULT_MAX_RESULTS)
        .clamp(1, MAX_RESULTS_LIMIT);
    let timeout_secs = request.timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS);
    if !(1..=55).contains(&timeout_secs) {
        return Err(BrokerError::execution("invalid browser search timeout"));
    }

    if authority.owner_uid() == 0 || unsafe { libc::geteuid() } != 0 {
        return Err(BrokerError::authorization(
            "headless search requires a non-root session on yuosd",
        ));
    }

    for engine in engines {
        let _authorized = authority
            .require(Cap::new(Verb::NET_DIAL, Scope::host(engine.host())))
            .map_err(BrokerError::authorization)?;
    }

    let owner = authority.owner_uid();
    let total_budget = Duration::from_secs(timeout_secs.into());
    let query_owned = query.to_string();

    tokio::time::timeout(total_budget, async {
        let mut cdp = match take_warm(owner).await {
            Some(existing) => existing,
            None => start_and_attach(owner, state).await?,
        };

        let mut last_error = String::new();
        for (idx, &engine) in engines.iter().enumerate() {
            authority.ensure_current().map_err(BrokerError::authorization)?;
            let per_engine_budget = if engines.len() > 1 && idx + 1 < engines.len() {
                Duration::from_secs(7)
            } else {
                Duration::from_secs(12)
            };
            match run_engine(&mut cdp, engine, kind, &query_owned, max_results, per_engine_budget).await {
                Ok(mut items) if !items.is_empty() => {
                    if engine == EngineKind::Google && kind == SearchKind::Web {
                        resolve_google_redirects(&mut items).await;
                    }
                    let _ = cdp.call("Page.navigate", json!({"url": "about:blank"})).await;
                    put_warm(owner, cdp).await;
                    let count = items.len();
                    return Ok(json!({
                        "query": query_owned,
                        "engine": engine.name(),
                        "results": items,
                        "count": count,
                    }));
                }
                Ok(_) => {
                    last_error = format!("{} returned no results", engine.name());
                }
                Err(EngineError::Blocked(reason)) => {
                    last_error = format!("{} blocked request: {reason}", engine.name());
                }
                Err(EngineError::PipeBroken(reason)) => {
                    last_error = format!("{} browser pipe failed: {reason}", engine.name());
                    if idx + 1 < engines.len() {
                        cdp = start_and_attach(owner, state).await?;
                    } else {
                        return Err(BrokerError::execution(last_error));
                    }
                }
            }
        }
        put_warm(owner, cdp).await;
        Err(BrokerError::execution(if last_error.is_empty() {
            "web search returned no results".to_string()
        } else {
            last_error
        }))
    })
    .await
    .map_err(|_| BrokerError::execution("headless browser search timed out"))?
}

enum EngineError {
    Blocked(String),
    PipeBroken(String),
}

async fn start_and_attach(owner: u32, state: &DaemonState) -> Result<SearchCdp, BrokerError> {
    let group = state
        .app_service_manager()
        .ok_or_else(|| BrokerError::execution("browser process containment is unavailable"))?
        .browser_render_group()
        .map_err(BrokerError::execution)?;
    let mut cdp = SearchCdp::start(owner, group).map_err(BrokerError::execution)?;
    cdp.init_session().await.map_err(BrokerError::execution)?;
    Ok(cdp)
}

async fn run_engine(
    cdp: &mut SearchCdp,
    engine: EngineKind,
    kind: SearchKind,
    query: &str,
    max_results: u8,
    budget: Duration,
) -> Result<Vec<Value>, EngineError> {
    let url = engine.search_url(kind, query, max_results);
    cdp.call("Page.navigate", json!({"url": url}))
        .await
        .map_err(EngineError::PipeBroken)?;

    let extractor = extractor_js(engine, kind, max_results);
    let deadline = tokio::time::Instant::now() + budget;

    while tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(120)).await;
        let eval = cdp
            .evaluate(&extractor)
            .await
            .map_err(EngineError::PipeBroken)?;
        if eval.get("blocked").and_then(Value::as_bool) == Some(true) {
            let reason = eval
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or("captcha or anti-bot challenge");
            return Err(EngineError::Blocked(reason.to_string()));
        }
        if let Some(items) = eval.get("items").and_then(Value::as_array) {
            if !items.is_empty() {
                let mut cleaned = Vec::with_capacity(items.len());
                for item in items {
                    if let Some(normalized) = normalize_item(item, engine, kind) {
                        cleaned.push(normalized);
                        if cleaned.len() >= usize::from(max_results) {
                            break;
                        }
                    }
                }
                if !cleaned.is_empty() {
                    return Ok(cleaned);
                }
            }
        }
    }
    Ok(Vec::new())
}

fn normalize_item(item: &Value, engine: EngineKind, kind: SearchKind) -> Option<Value> {
    let title = item.get("title")?.as_str()?.trim();
    let raw_url = item.get("url")?.as_str()?.trim();
    if title.is_empty() || raw_url.is_empty() {
        return None;
    }
    let url = clean_result_url(raw_url, engine);
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return None;
    }
    match kind {
        SearchKind::Web => {
            let snippet = item
                .get("snippet")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            Some(json!({
                "title": truncate_chars(title, 240),
                "url": url,
                "snippet": truncate_chars(snippet, 500),
            }))
        }
        SearchKind::Image => {
            let thumbnail = item
                .get("thumbnail")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let width = item.get("width").and_then(Value::as_u64).unwrap_or(0);
            let height = item.get("height").and_then(Value::as_u64).unwrap_or(0);
            let source = item
                .get("source")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            Some(json!({
                "title": truncate_chars(title, 240),
                "url": url,
                "thumbnail": thumbnail,
                "width": width,
                "height": height,
                "source": truncate_chars(source, 120),
            }))
        }
    }
}

fn clean_result_url(raw: &str, engine: EngineKind) -> String {
    let Ok(parsed) = Url::parse(raw) else {
        return raw.to_string();
    };
    if engine == EngineKind::Bing
        && parsed.host_str().is_some_and(|h| h.ends_with("bing.com"))
        && parsed.path().starts_with("/ck/a")
    {
        for (k, v) in parsed.query_pairs() {
            if k == "u" {
                if let Some(encoded) = v.strip_prefix("a1") {
                    if let Ok(bytes) = URL_SAFE_NO_PAD
                        .decode(encoded)
                        .or_else(|_| URL_SAFE.decode(encoded))
                    {
                        if let Ok(decoded) = String::from_utf8(bytes) {
                            if decoded.starts_with("http://") || decoded.starts_with("https://") {
                                return decoded;
                            }
                        }
                    }
                }
            }
        }
    }
    if engine == EngineKind::Google
        && parsed.host_str().is_some_and(|h| h.ends_with("google.com"))
        && parsed.path() == "/url"
    {
        for (k, v) in parsed.query_pairs() {
            if (k == "q" || k == "url")
                && (v.starts_with("http://") || v.starts_with("https://"))
            {
                return v.into_owned();
            }
        }
    }
    raw.to_string()
}

/// Best-effort parallel resolution for Google's `/goto?url=CAES...` redirect
/// links so callers receive direct destination URLs ready for `web.read`.
async fn resolve_google_redirects(items: &mut [Value]) {
    let indices: Vec<(usize, String)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            let u = item.get("url").and_then(Value::as_str)?;
            if u.starts_with("https://www.google.com/goto?") {
                Some((i, u.to_string()))
            } else {
                None
            }
        })
        .collect();
    if indices.is_empty() {
        return;
    }
    let Ok(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(CHROME_UA)
        .timeout(Duration::from_secs(3))
        .build()
    else {
        return;
    };
    let mut handles = Vec::with_capacity(indices.len());
    for (idx, goto_url) in indices {
        let client = client.clone();
        handles.push(tokio::spawn(async move {
            let resolved = client
                .get(&goto_url)
                .send()
                .await
                .ok()
                .and_then(|resp| {
                    resp.headers()
                        .get(reqwest::header::LOCATION)
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_string)
                })
                .filter(|loc| loc.starts_with("http://") || loc.starts_with("https://"));
            (idx, resolved)
        }));
    }
    for handle in handles {
        if let Ok((idx, Some(dest))) = handle.await {
            if let Some(obj) = items.get_mut(idx).and_then(Value::as_object_mut) {
                obj.insert("url".to_string(), Value::String(dest));
            }
        }
    }
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    let normalized: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.chars().count() <= max_chars {
        normalized
    } else {
        normalized.chars().take(max_chars).collect()
    }
}

fn extractor_js(engine: EngineKind, kind: SearchKind, max_results: u8) -> String {
    let limit = max_results.saturating_add(4);
    match (engine, kind) {
        (EngineKind::Google, SearchKind::Web) => format!(
            r#"(() => {{
  const href = location.href || '';
  const body = document.body ? (document.body.innerText || '') : '';
  if (location.pathname.startsWith('/sorry') || document.querySelector('#captcha-form') || body.includes('unusual traffic')) {{
    return {{blocked: true, reason: 'Google captcha challenge'}};
  }}
  const root = document.querySelector('#search') || document.body;
  if (!root) return {{items: []}};
  const items = [];
  const seen = new Set();
  for (const h3 of root.querySelectorAll('a h3')) {{
    const a = h3.closest('a');
    if (!a || !a.href) continue;
    const title = (h3.innerText || '').trim();
    const url = a.href;
    if (!title || !url || seen.has(url)) continue;
    seen.add(url);
    let cur = a, card = null;
    for (let i = 0; i < 8 && cur && cur !== root; i++) {{
      if (cur.querySelectorAll('a h3').length > 1) break;
      card = cur;
      cur = cur.parentElement;
    }}
    let snippet = '';
    if (card) {{
      const sEl = card.querySelector('.VwiC3b, [data-sncf], .lEBKkf');
      if (sEl) {{
        snippet = (sEl.innerText || '').trim();
      }} else {{
        const cite = (card.querySelector('cite')?.innerText || '').trim();
        const lines = (card.innerText || '').split('\n').map(l => l.trim()).filter(Boolean);
        snippet = lines.filter(l => l !== title && l !== cite && !l.startsWith('http')).slice(1).join(' ');
      }}
    }}
    items.push({{title, url, snippet}});
    if (items.length >= {limit}) break;
  }}
  return {{items}};
}})()"#
        ),
        (EngineKind::DuckDuckGo, SearchKind::Web) => format!(
            r#"(() => {{
  const body = document.body ? (document.body.innerText || '') : '';
  if (location.hostname.startsWith('html.') || body.includes('anomaly') || body.includes('bots use DuckDuckGo')) {{
    return {{blocked: true, reason: 'DuckDuckGo challenge'}};
  }}
  const items = [];
  for (const art of document.querySelectorAll('article[data-testid="result"]')) {{
    const a = art.querySelector('a[data-testid="result-title-a"]');
    if (!a || !a.href) continue;
    const title = (a.innerText || '').trim();
    const snippet = (art.querySelector('[data-result="snippet"]')?.innerText || '').trim();
    if (title) items.push({{title, url: a.href, snippet}});
    if (items.length >= {limit}) break;
  }}
  return {{items}};
}})()"#
        ),
        (EngineKind::Bing, SearchKind::Web) => format!(
            r#"(() => {{
  const items = [];
  for (const li of document.querySelectorAll('li.b_algo')) {{
    const a = li.querySelector('h2 a');
    if (!a || !a.href) continue;
    const title = (a.innerText || '').trim();
    const p = li.querySelector('.b_caption p, p');
    const snippet = (p ? p.innerText : '').trim();
    if (title) items.push({{title, url: a.href, snippet}});
    if (items.length >= {limit}) break;
  }}
  return {{items}};
}})()"#
        ),
        (EngineKind::Google, SearchKind::Image) => format!(
            r#"(() => {{
  const body = document.body ? (document.body.innerText || '') : '';
  if (location.pathname.startsWith('/sorry') || document.querySelector('#captcha-form') || body.includes('unusual traffic')) {{
    return {{blocked: true, reason: 'Google captcha challenge'}};
  }}
  const items = [];
  const seen = new Set();
  for (const img of document.querySelectorAll('#search img, #rso img')) {{
    const src = img.getAttribute('src') || '';
    if (!src || src.startsWith('data:image/gif') || img.naturalWidth < 60) continue;
    const a = img.closest('a');
    const url = (a && a.href) ? a.href : src;
    if (seen.has(url)) continue;
    seen.add(url);
    const title = (img.getAttribute('alt') || a?.innerText || 'Image').trim();
    items.push({{title, url, thumbnail: src, width: img.naturalWidth || 0, height: img.naturalHeight || 0, source: 'google'}});
    if (items.length >= {limit}) break;
  }}
  return {{items}};
}})()"#
        ),
        (EngineKind::DuckDuckGo, SearchKind::Image) => format!(
            r#"(() => {{
  const items = [];
  const seen = new Set();
  for (const img of document.querySelectorAll('.tile--img img, figure img')) {{
    const src = img.currentSrc || img.getAttribute('src') || '';
    if (!src || !src.startsWith('http')) continue;
    const a = img.closest('a');
    const url = (a && a.href && a.href.startsWith('http')) ? a.href : src;
    if (seen.has(url)) continue;
    seen.add(url);
    const title = (img.getAttribute('alt') || 'Image').trim();
    items.push({{title, url, thumbnail: src, width: img.naturalWidth || 0, height: img.naturalHeight || 0, source: 'duckduckgo'}});
    if (items.length >= {limit}) break;
  }}
  return {{items}};
}})()"#
        ),
        (EngineKind::Bing, SearchKind::Image) => format!(
            r#"(() => {{
  const items = [];
  for (const a of document.querySelectorAll('a.iusc')) {{
    try {{
      const m = JSON.parse(a.getAttribute('m') || '{{}}');
      if (!m.murl) continue;
      items.push({{
        title: (m.t || 'Image').trim(),
        url: m.murl,
        thumbnail: m.turl || m.murl,
        width: 0,
        height: 0,
        source: m.purl || 'bing',
      }});
      if (items.length >= {limit}) break;
    }} catch (_) {{}}
  }}
  return {{items}};
}})()"#
        ),
    }
}

fn start_search_browser(owner: u32, group: &ResourceGroup) -> Result<Child, String> {
    use std::os::unix::process::CommandExt;

    for path in [HELIUM, BWRAP, "/usr/bin/python3"] {
        let path = Path::new(path);
        let canonical = path.canonicalize().map_err(|_| {
            "Helium search prerequisites are missing; install helium-bin and bubblewrap".to_string()
        })?;
        let metadata = crate::provenance::fsec::require_secure_location(&canonical, &[0])
            .map_err(|error| format!("untrusted browser search prerequisite: {error}"))?;
        if !metadata.is_file || metadata.mode & 0o111 == 0 {
            return Err("browser search prerequisite is not an executable file".into());
        }
    }
    let identity = crate::agentd::spawn::resolve_identity(owner)?;
    let mut command = std::process::Command::new(BWRAP);
    let cgroup = group.procs_fd();
    command
        .args([
            "--unshare-user",
            "--unshare-pid",
            "--unshare-ipc",
            "--unshare-uts",
            "--die-with-parent",
            "--new-session",
            "--clearenv",
            "--ro-bind",
            "/usr",
            "/usr",
            "--ro-bind",
            "/lib",
            "/lib",
            "--ro-bind-try",
            "/lib64",
            "/lib64",
            "--ro-bind",
            "/opt/helium",
            "/opt/helium",
            "--ro-bind-try",
            "/etc/fonts",
            "/etc/fonts",
            "--ro-bind",
            "/etc/resolv.conf",
            "/etc/resolv.conf",
            "--ro-bind-try",
            "/etc/hosts",
            "/etc/hosts",
            "--ro-bind-try",
            "/etc/nsswitch.conf",
            "/etc/nsswitch.conf",
            "--ro-bind-try",
            "/etc/ssl",
            "/etc/ssl",
            "--ro-bind-try",
            "/etc/ca-certificates",
            "/etc/ca-certificates",
            "--ro-bind-try",
            "/usr/share/ca-certificates",
            "/usr/share/ca-certificates",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
            "--dir",
            "/home/browser",
            "--chdir",
            "/home/browser",
            "--setenv",
            "HOME",
            "/home/browser",
            "--setenv",
            "PATH",
            "/usr/bin",
            "--",
            "/usr/bin/python3",
            "-I",
            "-S",
            "-c",
            START_SEARCH_HELIUM,
        ])
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    unsafe {
        command.pre_exec(move || {
            attach_current_process(cgroup)?;
            if libc::setgroups(0, std::ptr::null()) != 0
                || libc::setresgid(identity.gid, identity.gid, identity.gid) != 0
                || libc::setresuid(owner, owner, owner) != 0
                || libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Command::from(command)
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| format!("cannot start isolated Helium search: {error}"))
}

struct SearchCdp {
    _child: Child,
    _group: ResourceGroup,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    sequence: u32,
    session: Option<String>,
}

impl SearchCdp {
    fn start(owner: u32, group: ResourceGroup) -> Result<Self, String> {
        let mut child = start_search_browser(owner, &group)?;
        Ok(Self {
            input: child.stdin.take().ok_or("missing Helium request pipe")?,
            output: BufReader::new(child.stdout.take().ok_or("missing Helium response pipe")?),
            _child: child,
            _group: group,
            sequence: 0,
            session: None,
        })
    }

    async fn init_session(&mut self) -> Result<(), String> {
        let target = self
            .call("Target.createTarget", json!({"url": "about:blank"}))
            .await?;
        let target_id = target["targetId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("Helium response omitted targetId")?;
        let attached = self
            .call(
                "Target.attachToTarget",
                json!({"targetId": target_id, "flatten": true}),
            )
            .await?;
        let session_id = attached["sessionId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("Helium response omitted sessionId")?;
        self.session = Some(session_id.to_string());
        // Override Client Hints metadata so Sec-CH-UA does not expose HeadlessChrome.
        self.call(
            "Emulation.setUserAgentOverride",
            json!({
                "userAgent": CHROME_UA,
                "acceptLanguage": "en-US,en;q=0.9",
                "platform": "Linux x86_64",
                "userAgentMetadata": {
                    "brands": [
                        {"brand": "Chromium", "version": "136"},
                        {"brand": "Google Chrome", "version": "136"},
                        {"brand": "Not.A/Brand", "version": "99"},
                    ],
                    "fullVersionList": [
                        {"brand": "Chromium", "version": "136.0.0.0"},
                        {"brand": "Google Chrome", "version": "136.0.0.0"},
                        {"brand": "Not.A/Brand", "version": "99.0.0.0"},
                    ],
                    "platform": "Linux",
                    "platformVersion": "6.12.0",
                    "architecture": "x86",
                    "model": "",
                    "mobile": false,
                },
            }),
        )
        .await?;
        Ok(())
    }

    async fn send(&mut self, method: &str, params: Value) -> Result<u32, String> {
        self.sequence = self
            .sequence
            .checked_add(1)
            .ok_or("Helium request limit exceeded")?;
        let mut frame = json!({"id": self.sequence, "method": method, "params": params});
        if let Some(session) = &self.session {
            frame["sessionId"] = json!(session);
        }
        let mut data = serde_json::to_vec(&frame).map_err(|error| error.to_string())?;
        data.push(0);
        self.input
            .write_all(&data)
            .await
            .map_err(|error| format!("isolated Helium search pipe: {error}"))?;
        Ok(self.sequence)
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.send(method, params).await?;
        loop {
            let mut frame = Vec::new();
            (&mut self.output)
                .take((MAX_FRAME + 1) as u64)
                .read_until(0, &mut frame)
                .await
                .map_err(|error| format!("isolated Helium search pipe: {error}"))?;
            if frame.len() > MAX_FRAME || frame.pop() != Some(0) {
                return Err("Helium closed its CDP pipe or returned an oversized frame".into());
            }
            let event: Value =
                serde_json::from_slice(&frame).map_err(|_| "invalid Helium CDP frame")?;
            if event["id"].as_u64() == Some(id.into()) {
                if !event["error"].is_null() {
                    return Err(format!("Helium refused {method}"));
                }
                return Ok(event["result"].clone());
            }
        }
    }

    async fn evaluate(&mut self, expression: &str) -> Result<Value, String> {
        let result = self
            .call(
                "Runtime.evaluate",
                json!({
                    "expression": expression,
                    "returnByValue": true,
                    "awaitPromise": true,
                }),
            )
            .await?;
        if result.get("exceptionDetails").is_some() {
            return Err("search page extraction failed".into());
        }
        Ok(result["result"]["value"].clone())
    }
}
