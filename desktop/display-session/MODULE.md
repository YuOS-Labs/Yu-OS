# Desktop Display Session

## Purpose

Own the `yuos-desktop`-only implementation and process entry points for
authenticated display supervision (`host.rs`, `locker.rs`), session subscription
(`client.rs`), and the unprivileged `FileManager1` URI intent facade, keeping
`core/` (`yu`) free of desktop-only session/compositor/locker orchestration.

## Key Files

| Path | Role |
| --- | --- |
| `src/lib.rs`, `src/host.rs`, `src/locker.rs` | Root-supervised compositor process, native PAM locker custody, login subscriptions, and display teardown; software GL for processes on `yuos-remote-desktop` seats |
| `src/client.rs` | Unprivileged `--watch`, `--exec`, and `--desktop` session attachment |
| `src/bin/yuos-display-host.rs` | Root-supervised display activation entry point (`/usr/lib/yuos/bin/yuos-display-host`) |
| `src/bin/yuos-display-session.rs` | Authenticated display session subscriber (`/usr/local/bin/yuos-display-session`) |
| `src/bin/yuos-file-manager.rs` | Unprivileged `org.freedesktop.FileManager1` URI intent facade (`/usr/lib/yuos/bin/yuos-file-manager`) |
| `test/unit/bin/yuos-file-manager.rs` | Private D-Bus and URI-validation unit tests for `yuos-file-manager` |

## Tests

```bash
cargo test -p yuos-display-session --bin yuos-file-manager --locked -- --test-threads=1
```
