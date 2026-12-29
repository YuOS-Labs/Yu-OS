# Cloud Module

## Purpose

`core/src/cloud/` lets the owner's phones reach this computer from any network
through the yuos-cloud relay, end-to-end encrypted, without running
`yu agent serve`. On the same network the phone connects directly instead.

## Responsibilities

- `yu cloud pair|authorize-phone|status|unpair|run` (`mod.rs`); pairing can
  emit JSONL QR and claim events for the desktop Agent (`--json-events`).
- Owner-only state in `~/.local/share/yuos/cloud/` (the user data directory,
  not an App's `YUOS_DATA_DIR`): `config.json` (server, device credentials,
  static X25519 key), `phones.json` (authorized phone keys) and
  `pending.json` (one-time bind secrets, 10 minutes).
- `yuos-cloud.service` is enabled globally and runs `yu cloud run` with every
  user manager. It idles until `config.json` exists, then stays on the relay;
  the user never starts or configures it. Pairing enables lingering for the
  calling uid (logind allows this for oneself without a session or password),
  so the computer is online from boot with nobody signed in; the `yuos-core`
  postinst does the same for computers bound before an upgrade.
- The server URL is built in from `YUOS_CLOUD_SERVER` (a release secret);
  builds without it need `yu cloud pair --server URL`.
- Relay connector (`relay.rs`): one outbound WebSocket to
  `/v1/relay/device`, a `Noise_IK_25519_ChaChaPoly_SHA256` responder per phone
  connection, and multiplexed HTTP requests dispatched in-process to the agent
  web Router.
- Direct Wi-Fi (`relay.rs`): a WebSocket listener on TCP 47913 that accepts
  only private and link-local IPv4 peers and runs the same Noise responder and
  dispatch, one connection per socket without the channel header. The
  handshake reply payload is `{"lan":["ip:47913"]}` (the default-route private
  address), so a phone learns where to connect over the encrypted channel.
- Push (`push.rs`): follows owner notifications through yuosd and posts each
  unread `immediate` notification to `/v1/push` (request `version` 2, at most
  20 items) for every phone authorized through the cloud. Each item has its own
  random `message_id` and the envelope
  `0x02 || Noise_X_25519_ChaChaPoly_SHA256` message (prologue `yuos-push-v2`),
  which authenticates this computer's static key. The JSON inside is at most
  2200 bytes and expires after 24 hours; the body, then the title, is shortened
  to fit. A request is limited to 30 seconds. A 503, another 5xx, a timeout or
  an incomplete response is retried once after 2 seconds with the same bytes;
  4xx and rejected items are not. `accepted` means accepted by the server, not
  delivered. Logs give the reason for a failure, never content, credentials,
  envelopes or responses.

## Invariants

- A phone is accepted only if its static key is in `phones.json`, or its first
  handshake payload carries a pending bind secret; the secret is consumed and
  the key added only after the handshake succeeds. Others are closed with
  `phone_authorization_required` before any request is dispatched.
- Every request still passes `require_token`: the connector drops the phone's
  `Authorization`, `Cookie`, `Host` and `Origin`, uses one 5-minute owner token
  per phone connection minted from the local bootstrap secret (renewed a minute
  before expiry, so Web App views opened by that phone stay bound to it), and
  uses a remote (`local_only = false`)
  Router state with origin `https://yu-cloud`.
- The server never sees the bind secret, request content or notification
  content. A 401 from the relay means the computer was unbound: the connector
  deletes its state and goes idle until the computer is bound again. A 403
  means the pairing is not claimed yet; the connector polls every 2 seconds.

## Wire format

Inside the Noise transport each message is `kind (u8) || payload` and at most
60 KiB: `REQ_HEAD` JSON `{id, method, path, headers}`, `REQ_BODY`/`REQ_END`/
`CANCEL` `u32 id || bytes`, `RES_HEAD` JSON `{id, status, headers}`,
`RES_BODY`/`RES_END` `u32 id || bytes`. See
`docs/cloud-access.md` for operations. File transfers are ordinary chunked
requests (`/api/transfers/*`), so the relay stays a stateless forwarder and a
transfer resumes from the last confirmed offset after any reconnect.
