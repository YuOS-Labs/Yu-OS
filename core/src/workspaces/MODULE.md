# Workspaces Module

## Purpose

Workspaces are owner-scoped, durable context domains above Activities. They are
not task working directories, App private stores, or execution grants.

## Responsibilities

- Define shared context, sourced notes, recursive read-only resource tags,
  exact revisions, archive and deletion semantics.
- Reuse the Activity SQLite provider and its owner boundary.
- Keep user goals and execution evidence after Workspace deletion.
- Route human management through the authenticated broker.

## Key Files

| Path | Role |
| --- | --- |
| `mod.rs` | Workspace service definition and shared client DTO exports |
| `cli.rs` | Human `yu workspace` commands |
| `association.rs` | Optional Root conversation/Job domains, pre-effect admission and live claim checks |
| `context_access.rs` | Closed temporary-context replay constraints; original evidence remains |
| `boundary.rs` | Read-source constraints carried through worker gates and attenuated Root App grants |
| `gateway.rs` | Bounded task-local context/recall/report operations with no owner or domain selector |
| `../../../crates/yuosd-client/src/workspaces.rs` | Closed shared wire definitions and input bounds |
| `../activities/sqlite/workspaces.rs` | Schema-10 transactional provider in `activities.db` |
| `../yuosd/workspaces.rs` | Owner management, source validation and deletion coordination |
| `../yuosd/app_workspaces.rs` | Capability-gated App access (`workspace.observe`/`workspace.manage`) that reuses the owner implementation for create, update, archive, share and unshare only |
| `../yuosd/owner_files.rs` | Shared no-symlink descriptor traversal |
| `../yuosd/workspaces/reads.rs` | Root live-tag/source reads, scoped memory gateway, local file search and index diagnostics |
| `../agent/terminal/workspaces.rs`, `../agent/terminal/plain.rs` | TUI center and plain chat over the same durable Root backend |
| `../agent/web/routes/workspaces.rs`, `../agent/web/ui/src/pages/workspaces.tsx` | Authenticated Web adapter and exact-revision human forms |

## Authority

Workspace metadata is partitioned by the kernel-authenticated owner. Management
refuses Root, Apps and isolated Agent workers. The one App path is
`system.workspace.control`: official Apps holding the system permissions
`workspace.observe` and `workspace.manage` may create, update, archive, share
and unshare. Neither is in any Agent baseline, delete/notes/Activity/temporary
reads remain owner-only, and a grant still returns metadata, never file bytes. Tagging is an explicit owner
read-sharing action, not filesystem write, execution, network, AI consent or
permission to use another App.

Folder tags describe a recursive scope including future descendants. Source
reads must independently check the live tag, owner filesystem identity, pinned
no-symlink path and protected-store exclusion. A directory prefix is not proof
that a source is readable or fresh.

Every metadata change uses the exact displayed Workspace revision. Deletion
durably removes shared notes and tags, pauses member goals and coordinates
automatic-work shutdown and task cancellation. `cleanup_pending` must not be
presented as checked worker retirement. Queries do not cancel work.

Editing a Workspace leaves its conversations usable; archiving makes them
read-only. Root conversations retain bounded temporary-read constraints in
their existing state. These constrain future model
projection, not human inspection or capability authority. New conversations
are required after a used temporary read is revoked; forks retain constraints rather than
turning scoped evidence into portable context. Job-only reads do not pass to
later Jobs. Temporary-context work cannot create automatic shared findings.

A Workspace is local memory and work outside one is global. Workspace work
reads personal notes, App memory and todos but only its own conversations and
its own learned note (`WORKSPACE-<id>.md`, scoped by `NotesStore::in_workspace`);
work without a Workspace recalls every conversation and note of its owner.

`manage.rs` is the one definition of what may be managed without the owner's own
surface, shared by official Apps (`system.workspace.control`) and the Agent's
`yu_workspace_manage` private exchange. Its views carry no note bodies; Root adds
them for the Agent only when it works outside any Workspace.

Private worker protocol v20 adds the correlated, count/byte/cancellation-bounded
context exchange and a Root check before each Workspace model turn. Its paired
release-security policy and compiled protocol constant must agree. Normal
App/filesystem read grants retain Workspace constraints through attenuation;
tags never supply write, execution or App permission.

File search consumes the independent owner-default personal-file corpus and
the pinned local embedder. Namespace/key eligibility precedes index text,
vector validation and top-K. Current source digests and live rights are
rechecked before disclosure. Explicit source registration uses the existing
owner indexer, not a second database or daemon.

Search resolves protected Workspace/session sharing metadata at Root before
entering the owner filesystem identity. The pre-ranking predicate uses that
bounded scope snapshot, and Root rechecks live rights before returning hits;
owner-I/O failures must not masquerade as missing Root metadata.

Human linked note/file previews carry a closed outer Job/conversation target.
Root resolves that exact live same-owner record and retains temporary-context
replay constraints; a conversation selector never widens Job-only access.
The private `WorkspaceRead` and worker exchange remain selector-free. Preview
pagination preserves the link, target and displayed content revision.

## Validation

```bash
cargo test -p yu activities::sqlite::workspaces:: -- --test-threads=1
cargo test -p yuosd-client --lib --locked
```
