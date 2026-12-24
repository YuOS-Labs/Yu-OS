# Capabilities Module

## Purpose

`caps/` defines the verbs, scopes, manifests, and enforcement decisions that
separate description from system authority.

## Responsibilities

- Maintain the capability catalog and risk metadata.
- Parse, normalize, and compare scopes.
- Validate human-facing operations and MCP-first App services, then derive
  exact per-tool capability needs.
- Enforce permissions for sessions, tools, apps, and broker requests.
- Route denied Agent capabilities into attended, exact-scope consent
  without turning approval into ambient session authority.
- Apply task-local attenuating ceilings to extension-originated actions so a
  capability reference cannot spend or request approval outside its manifest.

## Key Files

| Path | Role |
| --- | --- |
| `catalog.rs` | Known capability verbs and metadata; the App permission list |
| `permissions.rs` | Coarse App permissions across 3 tiers (Entitlement, Privacy/TCC, Settings-Only) and `CapSet` expansion |
| `consent.rs` | Attended versus unattended consent context |
| `scope.rs` | Scope kinds, normalization, containment |
| `manifest.rs` | `app.json` schema and validation |
| `manifest/objects.rs` | Optional App object types and self-contained resolver argument contracts |
| `manifest/effects.rs` | Optional App-declared effects; never authorization or observed outcomes |
| `../../test/unit/caps/manifest.rs` | Manifest parsing, need binding, AI/MCP/desktop tests |
| `enforcement.rs` | Permission decision path |
| `activity_boundary.rs` | Shared-service consumer for pinned Activity policy revisions, exact confirmation needs and non-serialized grant bindings |
| `mod.rs` | Shared capability types and exports |

## Dependencies

Capability definitions are stable inputs to `yuosd`, app discovery, sessions,
and agent tools. Validation occurs before side effects. Consumers request the
narrowest scope and do not reinterpret scope strings independently.
`Scope::human_target` is a shared presentation-only summary. It performs no
resolution, containment check or authorization and does not replace canonical
scope data.

Labels, descriptions, risk levels and roles have an English and a Simplified
Chinese text ([`../i18n/MODULE.md`](../i18n/MODULE.md)). `request_reason` words
what an approval asks for, the same way for every producer. Denials and their
hints are English: logs, the command line and the model read them.

Activity boundaries consume `ActivityService` and pin an execution's owner,
session and policy revision. They are constraints, not capabilities: deny
prevents consent escalation, and required confirmation precedes the standing
capability shortcut. Brokered App plans settle all confirmation at root;
their non-serialized grant binding is rechecked before effects. See
[`docs/activity-capability-policies.md`](../../../docs/activity-capability-policies.md).

Policy and confirmation checks reuse the same pure whole-scope matcher.
Executable Path checks additionally require ordinary symlink-aware
`Scope::covers` containment in that same scope, including a missing leaf
under an existing ancestor. A lexical in-scope alias cannot therefore reach
outside the Activity subtree. This runtime check does not add filesystem I/O
to policy validation or pure matching, or promise a filesystem transaction.

`caps/` is the *vocabulary*, not the authority. A `CapSet` describes what some
principal may do; it never establishes that they may do it. The thing that
decides is `yuosd::authority`, which holds grants bound to an authenticated
process and hands each broker route one decision. A serialized `CapSet` found on
disk, in a request body, or in a session row is a description to be re-derived
and clamped — never promoted.

`catalog::APP_PERMISSIONS` is the one list of App permissions: the privacy,
device and everyday App capabilities macOS and Windows let any App request,
plus an App publishing its own events. Every other verb is a system
permission. `provenance::Ceiling::requires_administrator` applies the split:
official packages keep system permissions, and any other package needs an
administrator-authenticated approval for each use. An Agent command that runs
as root (`sys.root-exec`) needs one too, unless it only looks at names, sizes
and dates or an administrator allowed the conversation. Like sudo,
`yuosd/administrator.rs` lets the same owner reuse that authentication from
one terminal session for five minutes.

For Agent consent, `caps::require` receives the exact verb and canonical scope
only after the owning operation validates its arguments. A primitive may also
bind consent to a validated operation digest when executable arguments carry
authority beyond the capability scope. Attended denials may create a bounded
approval request; unattended denials never prompt. A worker approval is
redeemed through `yuosd::authority` at the final gate. A Yu Agent "Allow for
Session" choice is remembered by `yuosd::login_session` until the owner's
desktop login ends, and each later attended worker use still mints a one-use
authority grant at that gate.

`ui.panel` is the high-risk, resourceless desktop overlay capability, with
canonical `Scope::Wild`. It is separate from ordinary `ui.window`, global
`ui.input`, clipboard selection/history and capture rights. The system Agent
baseline, unregistered launcher policy and non-administrative role bundles
deny it; developer/unsigned content cannot hold it. An explicit authorized
delegation or exact protected owner approval may grant it to a signed App's
GUI. App names, origins and Panel presentation metadata never grant it.

The fixed named IPC resource `notifications.presentation` separates
cross-source notification display (`ipc.subscribe`) from exact presentation
actions/private popup mute (`ipc.invoke`). Only an explicit selected signed
GUI declaration and live grant bind it. The provider exports leased display
projections, never a global inbox or raw bus. `ui.panel` only permits the
surface; `ui.notify` and `data.inbox.read` retain their existing producer and
own-source meanings. See the [GUI resource contract](../yuosd/gui/MODULE.md#notification-presentation).

`calendar-invitations` maps only to `data.calendar.invitation:local`, not
Calendar database access or generic IPC. The broker requires the exact
signed Email MCP call and a separate, operation-bound owner decision.

## Tests

```bash
cargo test -p yu caps:: -- --test-threads=1
```

Changes require containment/normalization tests plus an end-to-end consumer or
enforcement test.

Media Player's status and six playback controls use separate
`desktop.media.observe` / `desktop.media.control` name scopes, fixed to
`yuos-player`. Neither is ambient authority or session-bus access.

A broker-authenticated, identity-matched non-App task scope checks its granted
capabilities without opening the extension runtime's protected write lock.
This does not create authority or skip capability containment. App and MCP
identities still require their provenance/liveness checks; a forged environment
session name cannot create a trusted task-local scope.

Non-interactive desktop model setup checks Polkit against its real process
identity before registering a short-lived local CLI scope for one named
`secret.write`. It cannot add rights to an existing session, or bootstrap
from an App, MCP server, or restricted worker. The normal credential gate
still checks and audits the write.
