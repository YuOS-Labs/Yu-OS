# Desktop Agent UI Module

## Purpose

`desktop/agent/ui/` is the native libcosmic Agent client. It presents the
versioned desktop Agent protocol without importing yuosd or core models.
Its package is `yuos-core`, not `yuos-desktop`. The ordinary window has
Wayland/X11 build support and XDG integration; private layer overlays retain
their distinct compositor requirements. Startup refuses a missing graphical
display. The bridge is an on-demand user service with a standard graphical
session lifetime, not a Yu-desktop prerequisite.

## State ownership

| Module | Ownership |
| --- | --- |
| `src/main.rs` | Application assembly, top-level message routing, subscriptions, startup, bounded image selection, streamed voice reply playback, and the heard prefix of a barged-in reply |
| `src/phone_connect.rs`, `src/phone_connect/pairing.rs` | Connect phone via local network QR (`yu cloud pair --lan`), one-time HTTPS server code (`yu cloud pair --code`), cloud pairing or `authorize-phone`. The UI scopes events to each attempt and signals the CLI on cancellation or page exit. Only a successful CLI exit with `authorized` confirms the connection. |
| `src/voice_text.rs` | Pipecat-style sentence aggregation of streamed reply text for TTS (sentencex boundaries with one-word lookahead) |
| `src/turn.rs` | Pipecat turn detection for Live Voice: Silero VAD waits 600 ms before reporting a pause to Smart Turn v3 (3 s silence fallback); models vendored in `resources/turn/` (see its NOTICE), run on the sherpa-onnx engine's ONNX Runtime |
| `src/activities.rs` | Activity list/detail and shared attention widgets, unsaved metadata/work/object forms, and generation-aware reduction of fetched responses; no lifecycle authority or persistence |
| `src/activities/continuity.rs` | Exact bounded continuity-v1 export/import presentation, broker-revalidated copy, paste validation and explicit local-placement confirmation; no filesystem, persistence, sync, authority or proof restoration |
| `src/activities/object_state.rs` | Fixed Object state section, bounded caller-report drafts, resource selection, receipt links and immutable history presentation inside the Activity reducer |
| `src/activities/execution_limits.rs` | Fixed execution-constraints card, explicit refresh, lifetime-counter/status presentation, and revision-bound configuration/toggle handling; no authority or execution |
| `src/activities/monetary_budget.rs` | Fixed configured-accounting card, exact-CAS create/update/toggles, and spent/reserved/remaining presentation; no pricing, invoice, ledger or policy authority |
| `src/activities/automatic_work.rs` | Shared automatic-work state, explicit scheduler-authorized start/stop, stopped configuration and revision-bound reviewed resumption; no local execution loop or progress authority |
| `src/activities/progress.rs` | Progress, parent/subtask dependencies, pending edits and inspected per-step retry controls, plus history grouped by exact Job identity; no local scheduling or inferred receipt links |
| `src/activities/capability_policy.rs` | Fixed typed capability rule/scope controls, owner-scoped snapshots and CAS-bound edits/toggles; no grants, approval decisions or resource resolution |
| `src/session.rs` | Canonical/legacy session projection, nested agent conversation paths, verified Job-bound history reconstruction, presentation controls, retry branches, broker user-turn addressing for rewind and fork-from-response, and transcript models |
| `src/stream_state.rs` | Generation-aware stream reduction, viewer detachment, terminal states, explicit cancellation, and stale-event rejection |
| `src/bridge_state.rs` | Bridge connection, model availability, failure, and reconnect state |
| `src/effects.rs` | Async bridge, history, new/existing Job streams, durable follow-up, cancellation, and pipelined voice reply (synthesize the next sentence while the current one plays, recording each fully played sentence) effects that emit typed UI messages |
| `src/voice.rs` | Live chunk transcription for Agent voice, whole-recording cursor dictation, processing lifecycle, and stale completion rejection |
| `src/live_voice.rs` | Hands-free Live Voice: always-on capture from the echo-cancelled `yuos-echo-cancel-source` (Desktop PipeWire config), Pipecat turn detection, and barge-in: the spoken reply waits while the user speaks, but the task goes on. What they say reaches the running task at its next step (`task.say`) and the model decides what it changes; only "stop" ends it, and "mm-hm" is ignored; "clear it" removes what the Agent drew on the desktop without a model turn. "Open <App> and …" opens the App while the user is still speaking, and a sentence that only says "open <App>" opens it as soon as it ends, without a task; the Agent is told with the next message. What is said asks the model for little thought (`quick`); what is typed does not |
| `src/wake/` | "Hey <name>" voice wake: Settings enrollment keeps one microphone session for five phrases, ends each where the user pauses (streaming recognizer endpointing), takes "Hey <name>" from it to learn the name's pronunciations and computes its CAM++ speaker embedding on a worker thread while the next phrase is recorded; owner-only `~/.config/yuos/agent-wake.json`; the resident overlay's always-on listener spots the learned phrase with sherpa-onnx zh-en KWS, verifies the owner (mean cosine ≥ 0.45) and opens Live Voice; models vendored in `resources/wake/` (see its NOTICE), run through the sherpa-onnx engine's C API |
| `src/dictation.rs` | Unicode cursor insertion through the desktop clipboard and `ydotool` paste chord; no Agent submission |
| `src/memory_center.rs` | Generation-safe fetched memory sources, checked note drafts and explicit learned-entry forgetting; no local memory store or authority |
| `src/workspace_share.rs` | Validates and encodes the App-to-Workspaces-page path hand-off (`workspace_share` Ask Yu intent and the private `workspace-share` control line); suggestions only pre-fill the sharing form, with no authority, broker call or persistence |
| `src/workspaces.rs`, `src/bridge/workspaces.rs` | Workspace records for the sidebar, the Workspace page (chats, files, memory, instructions) and its create/rename/delete dialogs, with exact revisions over shared DTOs |
| `src/presented.rs` | Replays `yu_clarify` question cards and `yu_todo` task lists from transcript tool inputs: the pending question, its answering prompt, the docked list and per-message task changes; no tool execution or persistence |
| `src/queue_panel.rs` | Fetched per-Job follow-up cards with steer, edit, reorder, delete and Send all actions, individual cancellation and exact selected-list confirmation; no local queue or cancellation authority |
| `src/overlay.rs` | Deferred context submission, file-picker focus, and layer-surface lifecycle; activation type is owned by `yuos-runtime` |
| `src/live_stage.rs` | Live Voice with a chosen character: a transparent layer over the whole screen that takes input only around the character, so the desktop stays usable. The user drags the character anywhere (saved as `live_avatar_x`/`live_avatar_y` screen fractions in `~/.config/yuos/agent-ui.json`) and clicks it to pause or resume listening; what it hears, its working step and its answer show in a bubble beside it, which fades 20 seconds after the reply |
| `src/views.rs` | Read-only widget composition for reasoning summaries, cumulative usage, collaboration tool cards and agent mail, nested session navigation, safe tool status/metrics, selected-image metadata, and other presentation state |
| `src/styles.rs` | Presentation styles |
| `src/localize.rs`, `i18n/` | `fl!` and the English and Simplified Chinese texts; the window follows the system language and has no language setting |
| `src/agent_mark.rs` | Everything that moves while the Agent works, drawn on canvases: the speaking mark (the same bar animation as the Web and terminal clients), a dot orb for each kind of tool activity, the waiting arc and the light round the composer. All of them stop asking for frames when they have nothing to show; the light stays off when the user reduces motion |
| `src/bridge.rs`, `src/sse.rs`, `src/recorder.rs` | Protocol transport, SSE decoding, and audio capture/upload adapters |

State modules do not call one another through a service locator or global
mutable state. `main.rs` composes their typed transitions and dispatches
effects. The stream reducer is the only owner of active, terminal, cancelled,
and stale stream-event handling.

Agent Settings covers Appearance, Voice wake, Archived and About. Model providers and local
model downloads are configured in the system Settings App.

Voice wake names the Agent and opens Live Voice when the owner says "Hey
<name>" (English "Hey" or 嘿). Like "Hey Siri", enrollment asks for "Hey
<name>" and then four "Hey <name>, <request>" phrases. A phrase counts once
the user pauses after it; a ring around the microphone fills one segment per
phrase, and a phrase without "Hey <name>" asks the user to say it again. The
first phrase sets how the name is pronounced, so the name can be arbitrary
and needs no dictionary entry; later phrases that sound close to it add
pronunciation variants, and all five build the voice profile.
Changing the displayed name turns wake off until it is enrolled
again. While on, the resident overlay keeps the
echo-cancelled microphone open except when voice input already uses it.
Audio stays in a 4-second memory ring buffer; a phrase from another speaker is
ignored. The Settings window tells the overlay to reload through its control
socket (`wake-reload`).

On Yu Desktop, press **left Ctrl + left Alt** (either press order) once to start
cursor dictation and press the chord again to stop. Dictation transcribes the full
recording, including pauses within sentences, then pastes the result once at
the focused application's cursor.
The non-focusable recording overlay is a small microphone near the bottom
center whose halo follows the input level (a spinning arc while
transcribing). It reuses the configured STT and never
submits an Agent task. **Super + Shift + A** still speaks to the Agent. Agent
voice displays completed chunks live, bounds continuous speech to 12-second
chunks with a short overlap, and submits the combined transcript after stopping.
The voice shortcut also plays the final successful reply through the user's
configured TTS. Typed chats, draft dictation and cursor dictation do not trigger
playback.
Dictation uses its own `yuos-dictation-overlay.sock` and on-demand overlay
instance, so it remains independent of an Agent conversation or recording.
The transcript is pasted as text, bypassing input-method composition, and
remains on the clipboard. The desktop's `ydotool.service` supplies the input
socket; a missing clipboard/input service is an explicit insertion error.
Dictation errors open the chat overlay; an insertion failure retains
the transcript for recovery instead of replaying the keystrokes.

The standalone sidebar exposes Activities without changing the private
chat/voice overlay. Activity requests go through the same owner-scoped broker
service used by `yu activity`, via the bridge's versioned presentation DTOs.
Activity work uses durable `activity.run`, never the cancel-on-disconnect chat
stream. Job results cannot change goal state locally; explicit completion
requires the user's confirmation note. Pending approvals link to associated
sessions and remain decisions for the existing Approval Gate. Resource
references are displayed as inert text, and boundaries grant no capabilities.

The sidebar lists Workspaces as folders of their conversations, then Chats, the
conversations without an active Workspace; both sections collapse. A Workspace
page's composer starts a new chat in it, and an unsent chat can still pick
another Workspace. Deleting a Workspace archives it and its conversations.

The session sidebar consumes canonical conversation summaries through the
bridge and offers search plus broker-backed rename, archive/restore and fork
controls. Search matches titles/IDs locally and, after a 250 ms pause, message
text through `agent.conversation.search`; results are one flat list sorted by
Most relevant (title match, then matching message count) or Newest, with the
newest matching message shown under each content hit. Conversations whose
summary `parent_id` names a visible conversation nest under it as a
collapsible branch.
Legacy memory-only sessions remain read-only. The UI keeps only drafts,
selection and branch-collapse state; presentation IDs, lineage, archive state,
idle-session locking and history remain broker-owned.

Every chat is independent: New chat and other chats stay available while Yu
replies, and leaving or closing detaches only the viewer once the task exists.
A click before that is repeated when it does. Leaving a temporary chat cancels
its task and discards it. Reopening fetches the
broker's bounded Job/message projection, refuses incomplete task bindings, and
replays the existing task from cursor zero without resubmission. Stop remains
an explicit `task.cancel`. While busy, Enter steers (interrupts the running
turn) and Ctrl+Enter or Queue creates durable `after_task_id` follow-ups through
a bridge route that derives the session from the owner-checked predecessor; UI
queue counts are presentation state only. Steer, edit, reorder and Send all
re-chain the queue: cancel queued Jobs tail-first, then queue the new order
after the running Job; steering with a non-empty queue stops only the running
Job instead of interrupting (which would cancel every queued Job).
Web/native queue controls cancel only explicitly listed Jobs through the
existing task cancellation route. Stopping current work keeps its successors.
Selected-list confirmations freeze their task ids and exclude later arrivals;
failures disclose partial cancellation rather than retrying mutations.

Completed history folds retained Job presentation into exact task-bound rows:
reasoning, aggregate usage and tool metrics appear once, and the outer user
message carries image metadata only. Active tasks replay rather than applying
the same totals twice. Source gaps and bounded-read failures stay visible;
Desktop owns neither a presentation store nor the retained stream files.
The native Memory center consumes `memory.inspect/read/update/forget` through
the versioned bridge. Source references, provenance and record/index times stay
distinct from current OS truth. Note edits/deletes carry the read revision;
reported-source corrections are new owner notes. Conversation evidence stays
read-only, and background tasks prevent mutations rather than being cancelled.
Provider tool announcements mean Preparing; only runtime `tool_start` means
Running. Missing results, transport loss and detachment cannot infer completion.

Progress prioritizes pending decisions and blockers; History retains the other
attention records and groups evidence by Job. Settings holds policy and
automatic-work controls. These views render the same broker-owned projection used by
terminal and Agent Web clients: retained Job counts, exact decision records,
prioritized issues, and task-linked notifications with durable grouped
occurrence counts. Approved/denied entries are historical consent evidence
rather than current authority or execution proof; notification acknowledgement
never decides a permission. The desktop bridge fetches and validates this
projection with Activity detail and owns no parallel attention store or
delivery queue.

The reducer keeps at most one request for the current generation. Navigation
invalidates stale responses without cancelling backend work. Visible views
poll every five seconds; edits, in-flight requests and visible request errors
suspend automatic refresh. Async calls remain in `effects.rs` and `bridge.rs`.

App object attachment sends typed components to the broker; this UI never
parses or formats their URIs. Declaration lookup is explicit and refreshed
after attachment or changes to inspected resources, not on every job poll.
The read-only results distinguish authenticated declarations from unavailable
or invalid references. A declaration proves neither object existence nor
readability. Normal operation details can be copied as labeled fields with
JSON argv, but never executed or resolved by the UI. Ordinary resources and
terminal Activity edit restrictions remain unchanged.

Effect previews use a declared object's existing invocation, not a new command
form. The shared broker owns manifest interpretation and argument binding.
Only returned metadata is displayed: App-declared effects, non-guaranteed
recovery, requested (not canonical) targets, unresolved arguments and notes.
Absent declarations mean unknown effects. Authorization, execution and effect
confirmation must remain explicitly false.

The preview is fetched only on a button press. Its Activity, object reference,
invocation snapshot and generation must still match when the reply arrives.
Metadata/object drafts and navigation invalidate it; no result starts a job
or becomes an approval. Preview response DTOs contain no raw non-resource argv.

Activity receipts have an explicit read-only refresh and use the same shared
broker ledger as headless clients. Closed source/outcome/result enums prevent
caller reports from being relabeled as OS-confirmed or applied effects. The UI
shows recording time, reported bytes/digests, bounded result/error text,
truncation and optional matched declarations without parsing result markup.
Declaration snapshots were authenticated at recording time, not against
current App validity. Even with a snapshot, execution remains caller-reported;
historical metadata and recovery hints are not evidence or guarantees.
Reading receipts remains available for terminal Activities and
never changes jobs, goal state, object previews or permissions. There is no
receipt authoring/execution endpoint or local persistence.

The fixed Object state section reads and records annotations through
`activity.object_state.list/record`, never through a desktop store. Reads are
explicit and bounded to 100 entries, with an optional exact-reference filter.
History, including superseded/retracted entries and detached subjects, remains
visible for every Activity lifecycle state. All classifications are caller
reports; within-window validity is not truth or verified freshness.

Authoring selects existing App resource strings without constructing URIs.
Statements, inferences, receipt links and planning relations use closed protocol
variants. Receipt links reuse the existing inert bounded report renderer and
remain `caller_reported`, not evidence that a result concerns the subject.
Corrections/retractions append a fresh UUID with a fixed subject and predecessor;
the broker owns membership, same-owner/Activity/App receipt binding and
single-successor conflicts. Retracted entries cannot be corrected.

An unchanged retry retains the submission UUID; editing after an attempted
submission starts a new UUID. Pending writes freeze the form and never replay
on reconnect. Selection generations, filter snapshots and acknowledged draft
identity reject stale or mismatched replies. Success refetches shared history
without locally changing Activity, task, receipt or approval state. Acknowledgements
allow the broker's outer-text trimming, UUID canonicalization and UTC timestamp
normalization, but reject changed identity, references, content, predecessor or
instants. The protocol uses UUID/Chrono parsers for that comparison without
rewriting the retry payload. RFC3339 inputs remain text; admission, canonical
URI semantics and lifecycle authority remain broker-owned.

Execution limits are a separate fixed card and separate typed get/set/enabled
routes, not a new permission system. Reads are explicit, and missing/invalid
data never becomes an unconfigured-policy success. The card shows bounded
attempt/turn constraints, lifetime usage, remaining attempts, local-clock
expiry status and revision, while the broker alone admits and stops attempts.
First configuration is enabled at revision 1; edits preserve enabled state and
lifetime usage. Disabling prevents delegated work instead of restoring
unlimited execution. There is no reset/delete control.

The configuration form captures the fetched revision; neither refresh, errors,
nor edits rebase it. Set/toggle acknowledgements require exact revision
progression, matching Activity/owner, unchanged lifetime identity and
nondecreasing usage, while permitting normalized UTC expiry. The authenticated
bridge validates owner UID using its existing process-identity inspection;
the UI additionally compares existing snapshots. Initial creation accepts no
owner/counter/result selectors. Successful replies trigger a fresh get rather
than locally changing a counter, policy state or goal. Generation checks and
form exclusion preserve the existing Activity/receipt/object-state flows.

Only active/paused Activities can be configured or enabled. Disabling and
inspection remain available for terminal Activities. User-facing caveats
explain pre-worker durable charging, startup/crash consumption, fresh retry/
recovery attempts, actual model-turn enforcement, normal cancellation/lease
cleanup on expiry/disable/revision change and no promise to undo already-admitted
privileged mutations. These constraints never grant capabilities or approvals,
execute an App/model or transition a goal.

Monetary budgets are another fixed card over the shared
`activity.monetary_budget.get/set/enabled` service. Closed DTOs preserve `u64`
micro-USD values and revisions exactly. Forms capture the fetched revision,
creation uses an absent revision, and acknowledgements must preserve Activity,
owner, creation identity, configured rates and exact revision progression.
Spent/reserved accounting may advance concurrently and is always refetched.
The UI labels totals and rates as configured accounting rather than provider
pricing, invoice data or billing reconciliation, and owns no ledger or policy.

Capability policies use the same generation-aware Activity reducer and normal
authenticated bridge. The fixed editor uses verb text and closed mode/scope
types rather than model-generated controls or a copied catalogue. Catalogue
membership and scope compatibility remain broker validations. Normal follows
existing permissions; Ask adds exact one-shot confirmation even for held
permission; Deny blocks the entire verb and consent escalation. Scope ceilings
deny requests outside the listed scopes, and empty/missing rules grant nothing.
Disabling the policy blocks controlled capability use.

Forms capture the fetched revision and never rebase or replay after conflicts.
Set/toggle acknowledgements verify Activity/owner, exact revision progression,
preserved creation identity and enabled state, and submitted rule meaning.
Rule matching permits only ASCII host lowercasing, scope deduplication and
ordering from the shared storage contract; all other scope values and verb
spelling remain exact. It does not run scope matching, filesystem resolution
or App code. Successful mutations refetch the backend state.

Creation/editing/enabling require an active or paused Activity; terminal
inspection/disabling remain available. Messages explain live old-policy
attempt cancellation, no undo of admitted effects, no universal sandbox
guarantee, and that `fs.delete` denial is not protection from equivalent
effects via other allowed verbs. There is no grant/approval-decision endpoint
or local policy persistence, and other Activity forms exclude this editor.

Portable continuity is another fixed Activity surface over
`activity.continuity.export/import`. Desktop-owned closed DTOs validate the
complete version-1 document independently of core models, including digest,
UUID, canonical App references, exact `u64` revision and every size/count/depth
bound. Unknown or duplicate fields and owner/authority selectors fail visibly.
The bridge derives the process owner and forwards only the canonical validated
document plus explicit `local` placement.

There is no vetted continuity file dialog in this component. The UI therefore
uses bounded JSON copy/paste, clearly discloses the contents and non-goals, and
never touches the filesystem. Copy serializes only a broker-returned document.
Import needs a separate local-placement confirmation, creates a new paused
Activity, and accepts only an acknowledgement matching the new UUID,
lineage/revision, portable intent/references and local placement. It does not
persist UI state, access the database, change the source Activity, start work,
live-sync, or restore owner, capabilities, approvals, credentials, monetary
state, execution state, authority or proof. Generations reject navigation-late
responses; conflicts and validation failures keep the exact bounded draft
visible.

## Dependencies

The UI consumes DTOs from `../protocol/` through `src/bridge.rs`. Views may
read composed application state and emit messages, but transport orchestration
belongs to `src/effects.rs` and lifecycle owners.

Image selection reads one explicit file into the bounded protocol-v3
`ChatAttachment`; the shared protocol checks magic/MIME and aggregate limits.
The bridge and core broker revalidate it. Selected paths are never sent, shown
as prompt instructions or treated as authority, and accepted attachments are
cleared only after the durable task identity is observed.
The aggregate decoded limit is 20 MiB across at most four originals, with no
mandatory recompression. The chooser bounds the actual read as well as file
metadata, and Chat/follow-up HTTP frames allow 32 MiB for encoded transport.

The broker client also serves the separate
[OS system-review presenter](../../../crates/yuosd-client/MODULE.md).
Activity additions must retain its root-peer checks and displayed-revision
semantics, plus the mainline notification consumer's acknowledge/dismiss
inventory. Neither Activity views nor policy settings replace review decisions,
display authority or connection-bound notification presentation.

Initial CLI arguments and subsequent single-instance D-Bus activation use
`yuos_runtime::ask_yu::{UiArguments, Activation}`. Keep executable names,
overlay flags, and context serialization out of the UI and host apps. Shared
launches carry one bounded length-prefixed activation over an inherited Unix
socket only when `--context-socket --activation-fd` is explicit; the new
process becomes non-dumpable, signals readiness, then reads and validates it
before starting a dedicated transient overlay. Context-bearing activation never uses
the unauthenticated well-known D-Bus name; only context-free overlays retain
single-instance forwarding. Payload-bearing `--context` and `--query` are
rejected; the inherited socket descriptor is the only
private activation path.

The install target and runtime launch target are both fixed at
`/usr/local/bin/yuos-agent-ui`. The same recipe installs
`/usr/local/bin/yuos-ask-launcher` for public SDK bindings.

## Tests

Private-access unit tests mirror production modules under `test/unit/`.

```bash
cargo test --manifest-path desktop/agent/Cargo.toml -p yuos-agent-ui activit -- --test-threads=1
cargo test --manifest-path desktop/agent/Cargo.toml -p yuosd-client review -- --test-threads=1
cargo test --manifest-path desktop/agent/Cargo.toml -p yuos-agent-bridge notifications -- --test-threads=1
cargo test --manifest-path desktop/agent/Cargo.toml -p yuos-agent-ui activation -- --test-threads=1
cargo test --manifest-path desktop/agent/Cargo.toml -p yuos-agent-protocol -p yuos-agent-bridge -p yuos-agent-ui execution_limits -- --test-threads=1
cargo test --manifest-path desktop/agent/Cargo.toml -p yuos-agent-protocol -p yuos-agent-bridge -p yuos-agent-ui capability_policy -- --test-threads=1
cargo test --manifest-path desktop/agent/Cargo.toml -p yuos-agent-protocol -p yuos-agent-bridge -p yuos-agent-ui continuity -- --test-threads=1
cargo test --manifest-path desktop/agent/Cargo.toml -p yuos-agent-ui
cargo clippy --manifest-path desktop/agent/Cargo.toml -p yuos-agent-ui -- -D warnings
```

The matching `../protocol/` and `../bridge/` Activity tests cover additive v1
DTO defaults, owner-input rejection, schema translation, pending-approval
scoping, authenticated routes and explicit broker errors. Object regressions
also cover opaque components, retained diagnostics, no local attachment or
completion inference, stale lookup/attachment responses, terminal restrictions,
and inert operation details. Preview coverage includes metadata-only flags,
requested-target preservation, non-resource argument redaction, missing effect
declarations, selection/draft guards and unchanged Activity/job state.
Receipt coverage adds strict source/claim decoding, declaration absence and
diagnostics, inert output, stale selection, terminal reads and GET-only routing.
Object-state coverage under `test/unit/activities/object_state.rs` adds every
content/relation/validity variant, immutable correction/retraction history,
UTF-8 bounds, fixed resource selection, retry identities, detached/terminal
reads and stale read/write rejection. Protocol, bridge translation, route and
UI transport tests cover the matching list/record contract and owner/source
input rejection.
Execution-limit coverage under `test/unit/activities/execution_limits.rs` adds
unloaded/unconfigured/failed reads, enabled/expired/exhausted status, initial
null CAS, normalized expiry, lifetime usage and disabled-state preservation,
stale conflicts without rebasing, terminal-state rules, owner/revision
acknowledgements and stale selection. Matching protocol/translation/route/
transport tests cover required-nullable fields, selector rejection, bounded
inputs, authenticated owner scope and the absence of reset/delete endpoints.
Capability-policy coverage under `test/unit/activities/capability_policy.rs`
adds all fixed modes/scope kinds, required-nullable snapshots, empty and
disabled policies, scoped editor bounds, CAS conflicts, canonical rule
acknowledgements, terminal rules and stale get/set/toggle rejection. Transport
tests live in `test/unit/bridge/capability_policy.rs` as a nested test module
with module-level test functions. Matching protocol/translation/route and
independent client inventory tests cover strict shapes, byte limits, identity,
normalization and the absence of grant/approval-decision routes.
