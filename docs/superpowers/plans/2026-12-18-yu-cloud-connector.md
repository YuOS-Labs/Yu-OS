# Yu OS Cloud Connector Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let a Yu OS owner bind multiple computers to a Yu account, maintain an outbound encrypted relay connection, and invoke the existing owner-scoped agent web API without running `yu agent serve`.

**Architecture:** Add a `yu cloud` command and owner-run connector under `core/src/cloud/`. The connector authenticates to yuos-cloud, uses Noise IK to accept only phones explicitly paired by QR, and dispatches decrypted HTTP requests to the existing agent Router in-process. Preserve the Router's existing authorization middleware and remote-request security checks.

**Tech Stack:** Existing Rust CLI/runtime, Tokio, Axum, `snow` Noise, Tokio WebSockets, X25519/ChaChaPoly, serde, QR rendering already used by the CLI if available.

---

## File map

- Modify `core/src/main.rs` and command dispatch module: route `yu cloud {pair,authorize-phone,status,unpair,run}`.
- Create `core/src/cloud/mod.rs`, `config.rs`, `pairing.rs`: secure owner-only state and pairing lifecycle.
- Create `core/src/cloud/relay.rs`, `noise.rs`, `request_dispatch.rs`: outbound reconnecting socket, handshake, multiplexing and Router invocation.
- Read `core/src/agent/web/auth.rs`; retain `require_token` and use the existing token exchange with the local bootstrap token.
- Create `core/src/cloud/MODULE.md` and `docs/cloud-access.md` for module ownership, account pairing and operations.

## Task 1: Define command and secure state

**Files:**
- Create: `core/src/cloud/mod.rs`
- Create: `core/src/cloud/config.rs`
- Modify: `core/src/main.rs`

- [ ] Add command variants `pair { --server }`, `status`, `unpair`, and `run`. Keep pair/status/unpair owner-scoped; reject root execution using the existing owner UID/storage helpers.
- [ ] Persist `config.json`, `pc.key`, and `phones.json` under `$YUOS_DATA_DIR/cloud/`. Create the directory owner-only; write files atomically using the repository's existing private-storage helper. Never log device secrets or private keys.
- [ ] Run `cargo check -p yuos-core` (or repository-supported core check command from `CONTRIBUTING.md`). Expected: exit 0; existing CLI commands remain available.

## Task 2: Create and claim a pairing

**Files:**
- Create: `core/src/cloud/pairing.rs`
- Modify: `core/src/cloud/mod.rs`

- [ ] Generate/load a persistent X25519 static keypair and a one-time 32-byte bind secret. Register `{name, pc_public_key, bind_secret_hash: SHA256(bind_secret)}` with `POST /v1/pairings`; render `yuos://bind?s=...&p=...&k=...&t=...` using the repository's existing QR helper, or print the exact URI if no helper exists.
- [ ] Poll the authenticated pairing endpoint until claimed or the 10-minute deadline; then store device ID/secret, clear the bind secret, and start the connector service. On timeout, remove temporary local pairing state and report that the owner can retry.
- [ ] Verify `status` reports server, device ID, relay status and allowed phone fingerprints without revealing secrets; `unpair` removes credentials and authorized phone keys.
- [ ] Implement `yu cloud authorize-phone` for an already-bound computer. It creates a new 10-minute single-use secret, sends only its hash to `POST /v1/devices/{id}/pairings`, and displays a QR for a new phone without changing the account owner.

## Task 3: Establish an authenticated Noise relay

**Files:**
- Create: `core/src/cloud/noise.rs`
- Create: `core/src/cloud/relay.rs`
- Modify: `core/Cargo.toml`

- [ ] Add the smallest required `snow` features and use the exact protocol `Noise_IK_25519_ChaChaPoly_SHA256`. Persist the static key only in `pc.key`; use OS cryptographic randomness for ephemeral material.
- [ ] Connect outbound to `/v1/relay/device` with device authorization. Reconnect with exponential backoff capped at 30 seconds; do not retry permanent 401 errors. Implement the spec's bounded OPEN/DATA/CLOSE channels and reject malformed or oversized frames. Close unauthenticated phone handshakes with reason `phone_authorization_required` without invoking the Router.
- [ ] Accept only previously authorized phone static keys, except during first binding when the one-time bind secret is valid. Add the phone key only after successful handshake; persist the allowlist atomically.
- [ ] Verify Rust Noise responder interoperability against the JS initiator vector from the mobile plan. A bad key, replayed bind secret, wrong protocol name, or malformed frame must close without invoking the Router.

## Task 4: Invoke the existing agent API in-process

**Files:**
- Create: `core/src/cloud/request_dispatch.rs`
- Modify: `core/src/agent/web/auth.rs` only if needed
- Read/modify: `core/src/agent/web/server.rs`, `state.rs`

- [ ] Reuse `AppState::new_with_locality` and `server::build_app`. Dispatch each authenticated phone's decrypted HTTP method/path/headers/body into the Router; collect response headers and stream body chunks back as `RES_HEAD`, `RES_BODY`, `RES_END`, supporting cancellation and SSE without buffering the full response. Drop inbound `Authorization`, `Cookie`, `Host`, `Origin`, and hop-by-hop headers; inject only the connector-minted local owner bearer token and a server-controlled origin.
- [ ] Preserve `require_token` and all OS authorization gates. Initialize the existing web bootstrap/signing key and call `exchange_bootstrap_token` with the local bootstrap token to obtain a short-lived owner token; do not weaken middleware, bypass authorization, or reuse the account/device secret as a web token.
- [ ] Set the state locality flag to remote (`false`) for cloud requests so operations that require HTTPS continue to reject insecure origins. Confirm local-only authorization paths do not accidentally become available over the relay.
- [ ] Exercise `/api/meta`, a normal JSON endpoint, and `/api/chat` SSE through an in-process Router. Compare status/body behavior with `yu agent serve`; confirm an unauthorized phone never reaches route handlers.

## Task 5: Run as a user service and document operations

**Files:**
- Create: `rootfs/features/systemd/overlay/usr/lib/systemd/user/yu-cloud.service` (match the existing user-unit convention)
- Create: `core/src/cloud/MODULE.md`
- Create: `docs/cloud-access.md`

- [ ] Add a per-user systemd unit under `rootfs/features/systemd/overlay/usr/lib/systemd/user/yu-cloud.service`; enable/start it after successful pairing as the desktop owner, with restart-on-failure and no root privileges. Do not open a listening port on the computer.
- [ ] Document pairing, status, unpair, account/device removal, logs, network requirements, and the fact that `yu agent serve` is not required for cloud mode.
- [ ] Verify an owner can pair two separate Yu OS machines to one account and see both in the mobile computer list; the existing LAN pairing flow remains unchanged.

## Completion criteria

- Cloud mode runs without `yu agent serve` and opens no inbound port.
- Pairing binds several computers to one account and authorizes only the scanning phone.
- Relay uses the specified Noise protocol and bounded streaming frames.
- All API requests still pass the existing Router middleware and owner authorization.

## Follow-up: optional Yu Account link in System Settings

The current Yu OS OOBE, local users, greetd and PAM remain the sign-in authority
for this plan. A later Settings integration may sign the current local user
into the same Yu Account used by the mobile app. It must not replace the local
password, create an OS account implicitly, or enable remote access by itself;
phone QR authorization remains an independent step. The Settings UI is owned
by the `YuOS-Labs/yuos-app` repository and should be planned there as a separate
change after this relay foundation is established.
