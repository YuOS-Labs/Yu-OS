//! OpenAI OSS public client. The browser authorizes Yu OS itself.
//! https://developers.openai.com/siwc/token-sharing-open-source/sign-in
use crate::agent::llm::{
    self,
    providers::chatgpt::{Session, API, CREDENTIAL},
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use jsonwebtoken::{decode, decode_header, jwk::JwkSet, Algorithm, DecodingKey, Validation};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::timeout,
};
use url::Url;

const ISSUER: &str = "https://auth.openai.com";
const TOKEN: &str = "https://auth.openai.com/api/accounts/oauth/token";
const SCOPE: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const NEW: &str = "dynamic_agent_client";

fn random() -> Result<String, String> {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut bytes = [0; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| "OAuth randomness unavailable")?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

#[derive(Deserialize)]
struct Identity {
    sub: String,
    email: Option<String>,
    nonce: String,
}

fn verify(
    jwt: &str,
    keys: &JwkSet,
    client: &str,
    nonce: &str,
    previous: &str,
) -> Result<Identity, String> {
    let bad = "Invalid ChatGPT identity";
    let header = decode_header(jwt).map_err(|_| bad)?;
    let jwk = keys.find(&header.kid.ok_or(bad)?).ok_or(bad)?;
    let key = DecodingKey::from_jwk(jwk).map_err(|_| bad)?;
    let mut policy = Validation::new(Algorithm::RS256);
    policy.set_issuer(&[ISSUER]);
    policy.set_audience(&[client]);
    policy.set_required_spec_claims(&["exp", "iss", "aud", "sub"]);
    policy.leeway = 0;
    let id = decode::<Identity>(jwt, &key, &policy)
        .map_err(|_| bad)?
        .claims;
    if id.nonce != nonce || id.sub.is_empty() || (!previous.is_empty() && id.sub != previous) {
        return Err(bad.into());
    }
    Ok(id)
}

fn callback(
    line: &str,
    redirect: &str,
    state: &str,
    client: &str,
) -> Result<(String, String), String> {
    let bad = "Invalid ChatGPT callback";
    let path = line
        .strip_prefix("GET ")
        .and_then(|v| v.split_once(' '))
        .map(|p| p.0)
        .filter(|p| p.starts_with("/auth/callback?"))
        .ok_or(bad)?;
    let url = Url::parse(redirect)
        .and_then(|base| base.join(path))
        .map_err(|_| bad)?;
    let mut values = std::collections::HashMap::new();
    for (k, v) in url.query_pairs() {
        if values.insert(k.into_owned(), v.into_owned()).is_some() {
            return Err(bad.into());
        }
    }
    if values.get("state").map(String::as_str) != Some(state) || values.contains_key("error") {
        return Err("ChatGPT sign-in cancelled or invalid state".into());
    }
    let issued = values
        .remove("client_id")
        .unwrap_or_else(|| client.to_string());
    if issued.is_empty() || issued == NEW || (client != NEW && issued != client) {
        return Err(bad.into());
    }
    Ok((
        values.remove("code").filter(|c| !c.is_empty()).ok_or(bad)?,
        issued,
    ))
}

async fn receive(
    listener: TcpListener,
    redirect: &str,
    state: &str,
    client: &str,
) -> Result<(String, String), String> {
    let bad = "ChatGPT callback failed";
    let (mut socket, _) = listener.accept().await.map_err(|_| bad)?;
    let mut input = Vec::new();
    let mut chunk = [0; 1024];
    while input.len() < 16384 && !input.windows(4).any(|p| p == b"\r\n\r\n") {
        let n = socket.read(&mut chunk).await.map_err(|_| bad)?;
        if n == 0 {
            return Err(bad.into());
        }
        input.extend_from_slice(&chunk[..n]);
    }
    let headers = std::str::from_utf8(&input).map_err(|_| bad)?;
    let expected = format!(
        "host: 127.0.0.1:{}",
        listener.local_addr().map_err(|_| bad)?.port()
    );
    if !headers.lines().any(|h| h.eq_ignore_ascii_case(&expected)) {
        return Err(bad.into());
    }
    let result = callback(headers.lines().next().ok_or(bad)?, redirect, state, client);
    let response=b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\nReturn to Yu OS Settings to check sign-in.";
    socket.write_all(response).await.map_err(|_| bad)?;
    result
}

async fn fetch(request: reqwest::RequestBuilder) -> Result<Value, String> {
    let response = request
        .send()
        .await
        .map_err(|_| "OpenAI connection failed")?;
    if !response.status().is_success() {
        return Err(format!(
            "OpenAI returned HTTP {}",
            response.status().as_u16()
        ));
    }
    let bytes = llm::read_body_capped(response, 2 * 1024 * 1024)
        .await
        .map_err(|_| "Invalid OpenAI response")?;
    serde_json::from_slice(&bytes).map_err(|_| "Invalid OpenAI JSON".into())
}

fn install_tokens(session: &mut Session, reply: &Value, initial: bool) -> Result<(), String> {
    let scopes = reply["scope"].as_str();
    if (initial || scopes.is_some())
        && !scopes
            .unwrap_or_default()
            .split_ascii_whitespace()
            .any(|v| v == "chatgpt.tokens.use.direct")
    {
        return Err("ChatGPT plan usage was not granted".into());
    }
    let token = reply["access_token"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or("Missing access token")?;
    let ttl = reply["expires_in"]
        .as_u64()
        .filter(|v| *v > 30)
        .ok_or("Invalid token lifetime")?;
    session.expires = jsonwebtoken::get_current_timestamp()
        .checked_add(ttl)
        .ok_or("Invalid expiry")?;
    session.access = token.into();
    if initial || reply.get("refresh_token").is_some() {
        session.refresh = reply["refresh_token"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from);
    }
    Ok(())
}

fn open_browser(url: Url) -> Result<(), String> {
    let mut browser = tokio::process::Command::new("/usr/bin/xdg-open")
        .arg(url.as_str())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Could not open the browser")?;
    tokio::spawn(async move {
        let _ = browser.wait().await;
    });
    Ok(())
}

async fn login(
    http: &reqwest::Client,
    session: &mut Session,
    open: impl FnOnce(Url) -> Result<(), String>,
    token_url: &str,
    jwks_url: &str,
) -> Result<(), String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|_| "Cannot start OAuth callback")?;
    let redirect = format!(
        "http://{}/auth/callback",
        listener
            .local_addr()
            .map_err(|_| "No OAuth callback address")?
    );
    let (state, nonce, verifier) = (random()?, random()?, random()?);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = Url::parse("https://auth.openai.com/api/accounts/authorize").expect("fixed URL");
    url.query_pairs_mut().extend_pairs([
        ("client_id", session.client.as_str()),
        ("response_type", "code"),
        ("ext_agent_host_id", &session.host),
        ("redirect_uri", &redirect),
        ("resource", API),
        ("scope", SCOPE),
        ("state", &state),
        ("nonce", &nonce),
        ("code_challenge_method", "S256"),
        ("code_challenge", &challenge),
    ]);
    if session.client == NEW {
        url.query_pairs_mut()
            .append_pair("agent_name_hint", "Yu OS");
    }
    open(url)?;
    let (code, client) = timeout(
        Duration::from_secs(180),
        receive(listener, &redirect, &state, &session.client),
    )
    .await
    .map_err(|_| "ChatGPT sign-in timed out")??;
    let reply = fetch(http.post(token_url).form(&[
        ("grant_type", "authorization_code"),
        ("code", &code),
        ("code_verifier", &verifier),
        ("redirect_uri", &redirect),
        ("client_id", &client),
        ("resource", API),
    ]))
    .await?;
    let jwt = reply["id_token"].as_str().ok_or("Missing ID token")?;
    let keys = serde_json::from_value(fetch(http.get(jwks_url)).await?)
        .map_err(|_| "Invalid OpenAI signing keys")?;
    let identity = verify(jwt, &keys, &client, &nonce, &session.subject)?;
    install_tokens(session, &reply, true)?;
    session.client = client;
    session.subject = identity.sub;
    session.email = identity.email;
    Ok(())
}

fn save(session: &Session) -> Result<(), String> {
    let value = serde_json::to_string(session).map_err(|_| "Cannot encode session")?;
    crate::credential::run(
        "store",
        &[
            CREDENTIAL.into(),
            value,
            "--namespace".into(),
            "agent".into(),
            "--agent-access".into(),
            "deny".into(),
        ],
    )
    .map(|_| ())
}

pub(super) fn load() -> Result<Option<Session>, String> {
    crate::credential::try_load(CREDENTIAL, "agent")?
        .map(|v| serde_json::from_str(&v).map_err(|_| "Invalid ChatGPT registration".into()))
        .transpose()
}

fn models(value: &Value) -> Result<Vec<Value>, String> {
    let list = value["models"]
        .as_array()
        .ok_or("Missing ChatGPT model catalog")?;
    let models: Vec<_> = list
        .iter()
        .filter(|m| m["visibility"] == "list")
        .filter_map(|m| {
            let name = m["slug"].as_str().filter(|s| {
                !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_whitespace)
            })?;
            Some(json!({"name":name,"label":m["display_name"].as_str().unwrap_or(name)}))
        })
        .collect();
    if models.is_empty() {
        return Err("No available ChatGPT models".into());
    }
    Ok(models)
}

pub(super) async fn command(action: &str) -> Result<Value, String> {
    // A rotated refresh token must never race a second exchange or logout.
    // Keep this lock separate from the credential store's atomic write lock.
    let dir = crate::paths::user_credentials_dir();
    if !dir.exists() && action != "chatgpt-login" {
        return Ok(json!({"status":"signed_out"}));
    }
    let _guard = crate::caps::bootstrap::desktop_model_credential_session(CREDENTIAL)?;
    use crate::caps::{require_or_json, Scope, Verb};
    require_or_json(
        Verb::SECRET_WRITE,
        Scope::name(format!("agent/{CREDENTIAL}")),
    )
    .map_err(|_| "ChatGPT setup requires desktop model authorization")?;
    crate::credential::ensure_master_key()?;
    std::fs::create_dir_all(&dir).map_err(|_| "Credential directory unavailable")?;
    let lock = std::fs::File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join(".chatgpt-session.lock"))
        .map_err(|_| "Cannot lock ChatGPT registration")?;
    lock.try_lock()
        .map_err(|_| "Another ChatGPT operation is in progress")?;
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|_| "OpenAI client unavailable")?;
    let mut session = match load()? {
        Some(s) => s,
        None if action == "chatgpt-login" => {
            let s = Session {
                host: uuid::Uuid::new_v4().urn().to_string(),
                client: NEW.into(),
                subject: String::new(),
                access: String::new(),
                email: None,
                expires: 0,
                refresh: None,
            };
            save(&s)?;
            s
        }
        None => return Ok(json!({"status":"signed_out"})),
    };
    if action == "chatgpt-logout" {
        let revoked = if let Some(token) = session.refresh.take() {
            http.post("https://auth.openai.com/api/accounts/oauth/revoke")
                .form(&[
                    ("token", token.as_str()),
                    ("token_type_hint", "refresh_token"),
                    ("client_id", &session.client),
                ])
                .send()
                .await
                .is_ok_and(|r| r.status().is_success())
        } else {
            true
        };
        session.access.clear();
        session.expires = 0;
        save(&session)?;
        return Ok(json!({"status":"signed_out","revoked":revoked}));
    }
    if action == "chatgpt-login" {
        login(
            &http,
            &mut session,
            open_browser,
            TOKEN,
            "https://auth.openai.com/.well-known/jwks.json",
        )
        .await?;
        save(&session)?;
    } else if !session.valid() {
        let Some(refresh) = session.refresh.as_ref() else {
            return Ok(json!({"status":"signed_out"}));
        };
        let reply = fetch(http.post(TOKEN).form(&[
            ("grant_type", "refresh_token"),
            ("client_id", &session.client),
            ("refresh_token", refresh),
            ("resource", API),
        ]))
        .await?;
        install_tokens(&mut session, &reply, false)?;
        save(&session)?;
    }
    catalog(&http, &session, API).await
}

async fn catalog(http: &reqwest::Client, session: &Session, api: &str) -> Result<Value, String> {
    let catalog = fetch(
        http.get(format!("{api}/models"))
            .bearer_auth(&session.access),
    )
    .await?;
    Ok(json!({"status":"signed_in","email":session.email,"models":models(&catalog)?}))
}

#[cfg(test)]
mod tests {
    include!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/test/unit/agent/setup/chatgpt.rs"
    ));
}
