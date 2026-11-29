# Mail Bridge Crate

## Purpose

Own all Mail-specific and Thunderbird-specific protocol validation, Unix socket
framing (`/run/user/<uid>/yuos-thunderbird.sock`), Native Messaging multiplexing,
and the `/usr/lib/yuos/yuos-mail-ai-host` launcher binary outside `core/`.

## Key Files

| Path | Role |
| --- | --- |
| `src/lib.rs` | Shared Mail package identity, protocol version, and Thunderbird constants |
| `src/native.rs` | Root-peer-only Native Messaging multiplexer between Thunderbird and the AI-only App host |
| `src/exchange.rs` | Mail action/account/reference/attachment validation, private protocol marker check, and Thunderbird socket exchange |
| `src/launcher.rs` | Root-owned `yuos-mail-ai-host` and parent Thunderbird executable verification |
| `host/` | Standalone `yuos-mail-ai-host` binary crate packaged at `/usr/lib/yuos/yuos-mail-ai-host` |

## Tests

```bash
cargo test -p yuos-mail-bridge -p yuos-mail-ai-host --locked -- --test-threads=1
```
