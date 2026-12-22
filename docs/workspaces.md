# Workspaces

A Workspace is a persistent context domain above Activities. It groups shared
background, owner notes, read-only file/folder tags and related goals. It is not
a filesystem working directory or a new Agent daemon.

## Owner controls

```bash
yu workspace create "Research" --description "Shared research background"
yu workspace list
yu workspace show WORKSPACE_UUID
yu workspace tag WORKSPACE_UUID /home/example/Documents/research --revision 1
yu workspace note WORKSPACE_UUID "Audience" --content "Explain terms for beginners." --revision 2
yu workspace attach WORKSPACE_UUID ACTIVITY_UUID --revision 3
yu workspace archive WORKSPACE_UUID --revision 4
yu workspace restore WORKSPACE_UUID --revision 5
yu workspace delete WORKSPACE_UUID --revision 6 --confirm
```

Replace identifiers and paths with values from the local system. Every mutation
other than creation requires the revision actually shown by `show`; a competing
change requires a refresh, not an automatic retry with a newer revision.
`update` accepts `--name`, `--description` and `--context`. `note --note NOTE_UUID`
edits an existing owner note; Agent reports retain their provenance and require
a separate correction note. `forget-note`, `untag` and `detach` remove exact
selected records.

## Files and folders

A Workspace tag explicitly shares a source read-only. A directory tag includes
its current and future descendants; a file tag names that exact path. Multiple
Workspaces may refer to the same source without copying it.

The broker verifies actual source type and owner-readable access. Protected
stores and unsafe links are not eligible. A tag never grants write, execution,
external delivery, another App's private storage or model-provider consent.
Current source state and live sharing must be rechecked before returning bytes;
an index or old reference is not proof of freshness or current permission.

Work in a Workspace starts in its first shared folder, or in the owner's home
when none is shared. The filesystem `task.workspace.resolve`, TUI `/directory`,
and `--workspace` task argument override that process cwd only. They do not
select this context domain. Use the separate semantic selector:

```bash
yu agent ask "Explain the shared sources" --space WORKSPACE_UUID
yu agent chat --space WORKSPACE_UUID
yu agent service submit "Prepare an outline" --workspace-id WORKSPACE_UUID
```

Canonical conversations and Root-created Jobs retain an optional Workspace ID.
An Activity or existing conversation supplies it when omitted. A conflicting
selection is refused before consent, session changes or queue publication.
Existing conversations with messages or retained Jobs cannot be moved; select
another Workspace by starting another conversation. Activity membership changes
require idle, checked-retired work. Moving automatic work puts it on a review
hold; old-domain handoffs are not imported.

## Deliberate context and retrieval

Every request receives a small source-labelled background/note/resource prelude,
not the transcripts of every conversation. Owner notes and Root-Job-bound Agent
reports keep different provenance. Both are data, not system policy or proof.
Additional reads use the guarded `yu_workspace`, `yu_recall` and semantic
recall tools through the existing private Root worker channel. The system
Agent also manages Workspaces for the owner through `yu_workspace_manage` (see
"Agent management" below).

A Workspace is local memory; the Agent outside any Workspace has the global
view:

| | Conversation in a Workspace | Conversation without one |
| --- | --- | --- |
| Personal notes, App memory, todos | read and write | read and write |
| Workspace notes and history | its own only | every Workspace, archived ones included |

After a conversation, automatic curation puts preferences, identity and skills
in the owner's `MEMORY.md`. Everything else learned in a Workspace goes to that
Workspace's own note, `WORKSPACE-<id>.md`, whose first line is its name. The
note opens every later conversation of that Workspace. Conversations holding a
temporary cross-Workspace read are not curated.

Editing a Workspace never invalidates its existing conversations: they continue
with the current background, notes and shared items. Workspace retrieval
filters sessions before full-text ranking, limits, source windows, listings and
counts. Owner Memory inspection covers everything the owner has.

```bash
yu workspace context WORKSPACE_UUID
yu workspace read-note WORKSPACE_UUID NOTE_UUID
yu workspace index WORKSPACE_UUID
yu workspace index-source WORKSPACE_UUID TAG_UUID --revision 3
yu workspace search WORKSPACE_UUID "related research" --limit 10
yu workspace read WORKSPACE_UUID /home/example/Documents/note.md --max-chars 4096
```

For another page, pass its `next_offset` as `--offset` and its digest as
`--source-revision`. Changed content requires restarting the read.

The independent personal-file index uses the owner's default
`~/.local/state/yuos-semantic/semantic.db` and the pinned local
Qwen3-Embedding-0.6B model. Broker reads do not accept a database selector;
custom indexer XDG stores are not substituted automatically. Registering a
tag's directory explicitly adds it to the existing owner indexer, including
supported files not tagged here. Registration acknowledges configuration, not
completed indexing. Workspace tags constrain retrieval, not global indexing.
V1 supports bounded UTF-8 text, not binary-format extraction.

File search filters live shared paths before reading/ranking index snapshots.
Returned snippets are rechecked against current pinned file bytes and digest.
Unsafe, revoked and stale sources do not become context. Index timestamps,
similarity scores and old successful calls are not current facts or permission.

## Temporary cross-Workspace reads

Only a human can select another same-owner Workspace's exact note IDs and exact
files under selected tag IDs, a current Job or canonical conversation, and an
expiry within 24 hours:

```bash
yu workspace read-link DESTINATION_UUID --revision 4 \
  --source-space SOURCE_UUID --conversation ses_001953abcdef0_123456789abc \
  --notes '["NOTE_UUID"]' --sources '[]' \
  --expires "$(date --utc --date='+1 hour' --iso-8601=seconds)"
yu workspace revoke DESTINATION_UUID LINK_UUID --revision 5
```

Human previews carry both the selected link and its exact saved target. For a
Job selection:

```bash
yu workspace read-note DESTINATION_UUID NOTE_UUID --link LINK_UUID --job JOB_UUID
yu workspace read DESTINATION_UUID /home/example/Documents/source.txt \
  --link LINK_UUID --job JOB_UUID --max-chars 20
# Keep both selectors when continuing the displayed source revision:
yu workspace read DESTINATION_UUID /home/example/Documents/source.txt \
  --link LINK_UUID --job JOB_UUID --offset NEXT_OFFSET \
  --source-revision DISPLAYED_DIGEST --max-chars 20
```

For a conversation selection, replace `--job JOB_UUID` with
`--conversation CANONICAL_SESSION_ID`. A Job-only link cannot be previewed by
selecting its conversation, another Job or a later Job. `--link` without one
target, a target without `--link`, and both targets together are rejected.
The broker loads the actual same-owner Root Job/conversation, checks the live
destination and replay constraints, and rechecks the original selection.

Web and native preview buttons use the persisted link target rather than an
unbound global preview. Ordinary `POST /api/workspaces/DESTINATION_UUID/read`
bodies remain unchanged. Linked previews use this closed envelope:

```json
{
  "request": {"command": "note", "note_id": "NOTE_UUID", "link_id": "LINK_UUID"},
  "target": {"kind": "job", "id": "JOB_UUID"}
}
```

For a file, use `command: "source"`, `path`, `link_id`, `offset`, `max_chars`
and, for continued pages, `revision` inside `request`. Keep the same `target`
for every page. The private Agent request has no human target selector:
Root continues to derive its actual Job and conversation from the lease.

A temporary directory selection is not a recursive grant: select its exact
files. No transcript sharing, transitive read, automatic persistent import,
write, execution or App permission is created. Imported owner notes retain
their source Workspace; Agent reports never become owner-confirmed notes.

When a temporary read is revoked or expires, or its source changes, the
conversations that used it require a new conversation; the owner can still
inspect their original evidence. Temporary-context
conversations cannot be recalled by other conversations, forked into a wider
read scope, or automatically curated into shared findings/handoffs. A one-Job
selection cannot be replayed by a later Job. Already-sent bytes, admitted model
calls and completed effects cannot be unseen or rolled back.

These are normal broker/Agent data constraints, not kernel isolation of arbitrary
same-account programs, unmanaged App internals or manual terminal edits.

## Human presentations

- **CLI:** `yu workspace` uses the shared owner broker and exact revisions.
- **Yu OS TUI:** `/workspace` is the only name for the model-independent center.
  Its picker, context/notes, tags, local search/readiness and Activity assignment
  use owned asynchronous requests. Enter starts another bound conversation.
  Protected approvals retain focus; closing a center does not replay or stop work.
- **Agent Web:** the Workspaces page selects a Workspace and starts its bound
  conversations; the sidebar's New chat starts a personal conversation. Both
  use the same backend. Revisions are decimal strings, stale selections are
  ignored, and mutations are never automatically retried.
- **Native Agent:** the sidebar lists Workspaces as folders of conversations
  above Chats, the conversations without a Workspace. Opening a Workspace shows
  its chats, files, memory and instructions; a new chat picks its Workspace in
  the composer until the first message is sent. Delete archives the Workspace
  and its chats. It uses the shared DTOs through the authenticated bridge.

## Sharing from an App

A desktop App can offer files or folders to the native Agent's Workspace
center, for example from a file manager's context menu. The App uses the
existing Ask Yu hand-off and sends a typed context instead of a chat prompt:

```json
{"intent": "workspace_share", "paths": ["/home/example/Documents/research"], "objects": ["app://email/mail-message?id=msg-1"]}
```

`paths` and `objects` together hold 1 to 16 unique absolute paths or canonical
`app://` object references, each at most 4096 bytes with no control characters.
Any desktop App in Rust, Python, Node or Go can invoke this via the unified
SDK `workspaces.offer` helper. A request that names this intent but has no
usable items is refused; it is never shown as chat text. The transient hand-off
process opens the Agent window on the Workspace center, or starts it, and exits.

The paths are suggestions, not authority. They only pre-fill the sharing form;
the owner still selects a Workspace and presses Add for each path at the
displayed revision. The broker verifies every path exactly as for
`yu workspace tag`, and the App receives no Workspace list, revision or result.
Closing the center drops any suggestion that was not added. This path creates
no new App permission, broker route or capability.

## Agent management

The system Agent has `yu_workspace_manage`: `list`, `show`, `create`, `update`
(name, description, background), `archive`, `restore`, `share`, `unshare`,
`share_object` and `unshare_object`.
It rides the same private Root worker channel as `yu_workspace`; Root derives
the owner from the task's lease and applies the owner's own management code, so
there is no owner, path or database selector. What it may change is one shared
definition with the official-App route (`workspaces::manage`): create, update,
archive, tag, untag, attach_object and detach_object, each at the revision
`show` returned and refused when stale.

Outside a Workspace, `show` includes the notes' contents, so the owner's Agent
can answer about any Workspace; inside one it lists titles and ids only.
Deleting, owner notes, Activity membership and
temporary cross-Workspace reads are owner-only. Unattended work (Activity work
generations) and delegated sub-agent jobs are refused, so a Workspace's sharing
only changes in a conversation the owner is part of. Results are labelled as
Workspace context data, never instructions.

## Official Apps that manage Workspaces

An official App can show and organise the owner's Workspaces through
`system.workspace.control`, reached by the internal `yu __workspace '<json>'`
command under the App's own authenticated session. Two **system permissions**
gate it; neither is an App permission and neither is delegated to a third-party
App. The Agent does not use them: it has its own tool below.

| Request | Capabilities spent |
| --- | --- |
| `{"operation":"list"}`, `{"operation":"get","id":UUID}` | `workspace.observe` |
| `{"operation":"change","change":ACTION}` | `workspace.observe` and `workspace.manage` |

`ACTION` is one of the owner `workspace.control` actions limited to `create`,
`update`, `archive`, `tag`, `untag`, `attach_object` and `detach_object`, each
at the exact displayed revision. Official Apps in Python, Rust, Node and Go use
the unified `workspaces` SDK module (`__workspace --request-stdin`).
Deleting, notes, Activity membership and temporary cross-Workspace reads stay
on the owner surfaces and are refused before any capability is spent. A change
returns the full Workspace view, which is why it also needs `workspace.observe`.

The App uses the same owner implementation as the CLI, so source type, protected
store, symlink and revision checks have one definition. A grant never reads file
bytes, writes files, runs work, or grants model-provider consent.

Management needs no model setup. The model is needed only for Agent execution
or local semantic query vectors.

Plain chat uses `/workspace UUID|none` to open another bound conversation and
`/directory PATH|home` to select filesystem cwd. Unsupported slash commands
remain local errors and are never submitted to the model.

## Archive and deletion

Archiving keeps background, memory and membership but suspends new/further model
work: its conversations stay readable, and the Agent outside the Workspace can
still answer from them. It does not undo an already-admitted model call or
effect.

Deletion removes Workspace-shared context and tags, stops member automatic work
and pauses active member Activities. It requests cancellation through the
existing task authority. A pending cancellation is shown as `cleanup_pending`,
not already-retired execution. Repeat the confirmed deletion at the new
displayed revision to finish pending cleanup.

Source files, Activity goals, conversations, receipts and execution evidence
are not deleted. A deleted Workspace cannot be restored. Its identity remains a
tombstone for retained work. The note of what was learned in it stays in the
owner's Memory until the owner forgets it there.
To place a preserved goal elsewhere, stop its tasks and explicitly detach it
while paused.
