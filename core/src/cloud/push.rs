//! Follows the owner's notifications and pushes each one, sealed to the static
//! key of every phone authorized through the cloud and authenticated with this
//! computer's key, through yuos-cloud to APNs. Logs never contain notification
//! content, credentials, envelopes or server responses.

use std::sync::Arc;
use std::time::Duration;

use reqwest::StatusCode;
use serde_json::{json, Value};

use super::relay::Ctx;
use super::{b64, noise_params, now, unb64};
use crate::yuosd::protocol::Request;
use crate::yuosd::routes::Command;

const NOISE_X: &str = "Noise_X_25519_ChaChaPoly_SHA256";
const PROLOGUE: &[u8] = b"yuos-push-v2";
const VERSION: u8 = 2;
/// Version byte, ephemeral key, encrypted static key with tag, payload tag.
const ENVELOPE_OVERHEAD: usize = 1 + 32 + 48 + 16;
const MAX_ITEMS: usize = 20;
const MAX_PLAIN: usize = 2200;
const LIFETIME_SECS: u64 = 86_400;
/// Covers one whole request, from connecting to the end of the response.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const RETRY_DELAY: Duration = Duration::from_secs(2);

pub(super) async fn run(ctx: Arc<Ctx>) {
    let client = reqwest::Client::new();
    let mut cursor = loop {
        match rpc(Command::NotificationList, json!({ "limit": 1 })).await {
            Ok(result) => break result["cursor"].as_u64().unwrap_or(0),
            Err(_) => tokio::time::sleep(Duration::from_secs(10)).await,
        }
    };
    loop {
        let result = match rpc(
            Command::NotificationSubscribe,
            json!({ "cursor": cursor, "limit": 50, "timeout_ms": 25_000 }),
        )
        .await
        {
            Ok(result) => result,
            Err(error) => {
                eprintln!("yu cloud: notifications unavailable ({error})");
                tokio::time::sleep(Duration::from_secs(10)).await;
                continue;
            }
        };
        cursor = result["cursor"].as_u64().unwrap_or(cursor);
        let phones = super::state::cloud_phones().unwrap_or_else(|error| {
            eprintln!("yu cloud: cannot read the authorized phones ({error})");
            Vec::new()
        });
        let mut items = Vec::new();
        for notification in result["changes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|change| matches!(change["change"].as_str(), Some("created" | "updated")))
            .map(|change| &change["notification"])
            .filter(|n| n["state"] == "unread" && n["delivery_policy"] == "immediate")
        {
            for phone in &phones {
                match item(&ctx.config.private_key, phone, notification) {
                    Ok(item) => items.push(item),
                    Err(reason) => {
                        let id = truncate(notification["id"].as_str().unwrap_or_default(), 128);
                        eprintln!("yu cloud: notification {id:?} not pushed ({reason})");
                    }
                }
            }
        }
        for batch in items.chunks(MAX_ITEMS) {
            push(&client, &ctx, batch).await;
        }
    }
}

/// One entry of a push request: a new message for one phone.
fn item(private_key: &str, phone: &str, notification: &Value) -> Result<Value, &'static str> {
    let mut random = [0u8; 16];
    crate::credential::os_random_bytes(&mut random).map_err(|_| "no random message id")?;
    let message_id = hex::encode(random);
    let plain = plaintext(notification, &message_id, now())?;
    let ciphertext = seal(private_key, phone, plain.as_bytes()).ok_or("cannot encrypt")?;
    Ok(json!({ "phone_public_key": phone, "message_id": message_id, "ciphertext": ciphertext }))
}

/// The JSON a phone decrypts. JSON escapes can lengthen the text, so the body
/// and then the title are shortened until the encoded form fits.
fn plaintext(n: &Value, message_id: &str, sent_at: u64) -> Result<String, &'static str> {
    let id = n["id"]
        .as_str()
        .filter(|id| (1..=128).contains(&id.len()))
        .ok_or("invalid notification id")?;
    let kind = n["kind"].as_str().filter(|kind| kind.len() <= 64).ok_or("invalid kind")?;
    let mut title = truncate(n["title"].as_str().unwrap_or_default(), 200);
    let mut body = truncate(n["body"].as_str().unwrap_or_default(), 1500);
    let encode = |title: &str, body: &str| {
        json!({
            "v": VERSION,
            "message_id": message_id,
            "notification_id": id,
            "kind": kind,
            "sent_at": sent_at,
            "expires_at": sent_at + LIFETIME_SECS,
            "title": title,
            "body": body,
        })
        .to_string()
    };
    let mut plain = encode(title, body);
    for shorten_title in [false, true] {
        let excess = plain.len().saturating_sub(MAX_PLAIN);
        if excess == 0 {
            break;
        }
        let text = if shorten_title { &mut title } else { &mut body };
        *text = shorten(text, excess);
        plain = encode(title, body);
    }
    if plain.len() > MAX_PLAIN {
        return Err("too long");
    }
    Ok(plain)
}

/// Drops the fewest characters from the end that save `excess` encoded bytes.
fn shorten(text: &str, excess: usize) -> &str {
    let mut saved = 0;
    for (start, character) in text.char_indices().rev() {
        saved += json!(character).to_string().len() - 2; // without the quotes
        if saved >= excess {
            return &text[..start];
        }
    }
    ""
}

/// `0x02 || Noise_X message` from this computer's to the phone's static key.
fn seal(private_key: &str, phone: &str, plain: &[u8]) -> Option<String> {
    let (private_key, phone) = (unb64(private_key)?, unb64(phone)?);
    if private_key.len() != 32 || phone.len() != 32 {
        return None;
    }
    let mut noise = snow::Builder::new(noise_params(NOISE_X))
        .prologue(PROLOGUE)
        .and_then(|builder| builder.local_private_key(&private_key))
        .and_then(|builder| builder.remote_public_key(&phone))
        .and_then(|builder| builder.build_initiator())
        .ok()?;
    let mut envelope = vec![0u8; ENVELOPE_OVERHEAD + plain.len()];
    envelope[0] = VERSION;
    let len = noise.write_message(plain, &mut envelope[1..]).ok()?;
    envelope.truncate(len + 1);
    Some(b64(&envelope))
}

/// How the server answered one request.
enum Outcome {
    /// Accepted by the server, which says nothing about delivery, or rejected
    /// for the given reason. One entry per item.
    Answered(Vec<Option<&'static str>>),
    /// The whole batch was refused; sending it again cannot help.
    Refused(String),
    /// Nothing was forwarded, or that is unknown.
    Retry(String),
}

/// Sends one batch, and once more, unchanged, if it may not have arrived.
async fn push(client: &reqwest::Client, ctx: &Ctx, batch: &[Value]) {
    let request = bytes::Bytes::from(json!({ "version": VERSION, "items": batch }).to_string());
    for last in [false, true] {
        match post(client, ctx, request.clone(), batch.len()).await {
            Outcome::Answered(results) => {
                for reason in results.into_iter().flatten() {
                    eprintln!("yu cloud: push not accepted for a phone ({reason})");
                }
                return;
            }
            Outcome::Refused(reason) => {
                eprintln!("yu cloud: push refused ({reason})");
                return;
            }
            Outcome::Retry(reason) if last => {
                eprintln!("yu cloud: push retry failed, giving up ({reason})");
            }
            Outcome::Retry(reason) => {
                eprintln!("yu cloud: push failed, retrying once ({reason})");
                tokio::time::sleep(RETRY_DELAY).await;
            }
        }
    }
}

async fn post(client: &reqwest::Client, ctx: &Ctx, request: bytes::Bytes, count: usize) -> Outcome {
    let response = client
        .post(format!("{}/v1/push", ctx.config.server))
        .header("authorization", ctx.config.authorization())
        .header("content-type", "application/json")
        .timeout(REQUEST_TIMEOUT)
        .body(request)
        .send()
        .await;
    let response = match response {
        Ok(response) => response,
        Err(error) => return Outcome::Retry(unknown(&error)),
    };
    let status = response.status();
    if status == StatusCode::UNAUTHORIZED {
        // The connector stops pushing once the binding is gone.
        return Outcome::Refused(match super::end_rejected_binding(&ctx.config.device_id) {
            Ok(message) => message.into(),
            Err(error) => error,
        });
    }
    let body = response.json::<Value>().await;
    if status.is_client_error() {
        let code = body.as_ref().ok().and_then(|body| body["code"].as_str());
        return Outcome::Refused(match (status, code) {
            (StatusCode::UPGRADE_REQUIRED, _) => "update Yu cloud or this computer".into(),
            (StatusCode::FORBIDDEN, Some("push_not_allowed")) => {
                "this computer has no push permission".into()
            }
            _ => format!("HTTP {}", status.as_u16()),
        });
    }
    match body {
        Ok(body) if status == StatusCode::OK => match results(&body, count) {
            Some(results) => Outcome::Answered(results),
            None => Outcome::Retry("result unknown: incomplete response".into()),
        },
        Ok(body)
            if status == StatusCode::SERVICE_UNAVAILABLE && body["code"] == "push_unavailable" =>
        {
            Outcome::Retry("push service unavailable, nothing forwarded".into())
        }
        Err(error) if status == StatusCode::OK => Outcome::Retry(unknown(&error)),
        _ => Outcome::Retry(format!("result unknown: HTTP {}", status.as_u16())),
    }
}

/// The rejection reason of each item, `None` if accepted. Fails as a whole
/// unless every item has a valid result.
fn results(body: &Value, count: usize) -> Option<Vec<Option<&'static str>>> {
    let results = body["results"].as_array().filter(|results| results.len() == count)?;
    results
        .iter()
        .map(|result| match (result["status"].as_str()?, result["code"].as_str()) {
            ("accepted", _) => Some(None),
            ("rejected", Some(code)) => Some(Some(match code {
                "no_push_token" => "open Yu on the phone to register it again",
                "unknown_phone" => "the phone is not registered with this account",
                "invalid_message_id" => "invalid message id",
                "invalid_item" => "invalid item",
                _ => "unrecognized reason",
            })),
            _ => None,
        })
        .collect()
}

/// Error texts can quote the request URL or response, so only the kind is kept.
fn unknown(error: &reqwest::Error) -> String {
    let kind = if error.is_timeout() {
        "timed out"
    } else if error.is_connect() {
        "cannot connect"
    } else {
        "no complete response"
    };
    format!("result unknown: {kind}")
}

fn truncate(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub(super) async fn rpc(command: Command, params: Value) -> Result<Value, String> {
    let response = crate::yuosd::client::request(
        crate::yuosd::config::socket_path(),
        Request::build(command, params),
    )
    .await
    .map_err(|error| error.to_string())?;
    if response.ok {
        response.result.ok_or_else(|| "yuosd returned no result".to_string())
    } else {
        Err(response.error.map(|error| error.message).unwrap_or_default())
    }
}
