//! Follows the owner's notifications and pushes each one, sealed to the static
//! key of every phone authorized through the cloud, through yuos-cloud to APNs.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};

use super::relay::Ctx;
use super::{b64, noise_params, unb64};
use crate::yuosd::protocol::Request;
use crate::yuosd::routes::Command;

const NOISE_N: &str = "Noise_N_25519_ChaChaPoly_SHA256";
const ENVELOPE_VERSION: u8 = 1;
const MAX_ITEMS: usize = 20;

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
        let phones = super::state::cloud_phones().unwrap_or_default();
        let items: Vec<Value> = result["changes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|change| matches!(change["change"].as_str(), Some("created" | "updated")))
            .map(|change| &change["notification"])
            .filter(|n| n["state"] == "unread" && n["delivery_policy"] == "immediate")
            .flat_map(|n| {
                let plain = json!({
                    "id": n["id"],
                    "kind": n["kind"],
                    "title": truncate(n["title"].as_str().unwrap_or_default(), 200),
                    "body": truncate(n["body"].as_str().unwrap_or_default(), 1500),
                })
                .to_string();
                phones.iter().filter_map(move |phone| {
                    Some(json!({ "phone_public_key": phone, "ciphertext": seal(phone, plain.as_bytes())? }))
                })
            })
            .collect();
        for batch in items.chunks(MAX_ITEMS) {
            let response = client
                .post(format!("{}/v1/push", ctx.config.server))
                .header("authorization", ctx.config.authorization())
                .json(&json!({ "items": batch }))
                .send()
                .await;
            if let Err(error) = response.and_then(|response| response.error_for_status()) {
                eprintln!("yu cloud: push failed ({error})");
            }
        }
    }
}

/// `0x01 || Noise_N message` sealed to the phone's static X25519 key.
fn seal(phone: &str, plain: &[u8]) -> Option<String> {
    let key = unb64(phone)?;
    let mut noise = snow::Builder::new(noise_params(NOISE_N))
        .remote_public_key(&key)
        .and_then(|builder| builder.build_initiator())
        .ok()?;
    let mut envelope = vec![0u8; plain.len() + 64];
    envelope[0] = ENVELOPE_VERSION;
    let len = noise.write_message(plain, &mut envelope[1..]).ok()?;
    envelope.truncate(len + 1);
    Some(b64(&envelope))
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
