# Authenticated GUI Host

`gui/` owns the Root-supervised lifetime of one verified App window in the
worker sandbox. Third-party Apps run this way. Official Apps normally start
directly as the signed-in person, without an instance here: see
`launch_host_official` in [`bridge/gui.rs`](../../bridge/gui.rs) and the display
supervisor. The Host does not introduce a permission store or treat a native
executable, App ID, desktop label or Panel presentation as authority.

## Contracts

Registration uses the existing App session authority. A window has the rights of
its App: its own data folder and the other defaults in `always_allowed_caps`,
plus the `permissions` the manifest declares and the owner allows. GUI entries
have no permissions of their own. A privacy permission that the owner has not
decided yet is asked before the window starts; one the owner refused is left out
and the window starts without it. A signature or GUI declaration alone grants
nothing. The rights are fixed at start: a later approval never widens a running
window, and changing one of the App's permissions closes it.

The installed system desktop shell is started by the authenticated Root
display supervisor, not by an ordinary App launcher. Only its direct launcher
and Root-verified OS release's fixed default entry qualify for the fixed desktop
startup policy. The [update contract](../../../../docs/updating.md) binds its
complete installed tree to the authorized release. That policy covers the
declared panel, window controls, notification presentation and current-display
lock, plus supported optional device controls.
It still checks App denials, package trust and instance lifetime. It grants no
power, App-launch or Agent capability. The signed system menu dispatches an
explicit owner click through its private endpoint, pinned display and exact
launch target or logind provider. The default vendor-signed `yuos-launcher`
window started by that supervisor may submit a selected desktop entry
through the same gate; it cannot start the Agent, issue power actions, or
spawn itself. Its overlay still requires its own `ui.panel` admission.
Selections owned by a Yu OS App always require its verified signed target.
An ordinary Linux desktop entry selected by either system launcher goes to
the same display supervisor as an entry ID only. It receives no App session,
managed capabilities or privileged process environment. Other GUIs retain
exact per-action reviews for signed Apps only; sleep still requires an
acknowledged native lock.

The OS-started Settings instance can request closed machine settings actions
through `gui.system-settings`. No other GUI, Agent or ordinary broker endpoint
can dispatch them. Root resolves the active local desktop and uses fresh
administrator authentication for account changes, boot-login changes and
update mutations. Account passwords travel only over the private request and
helper stdin, not in CLI arguments or audit fields. They are handled by the
system password policy, separate from the administrator's polkit challenge.
Notification preferences use the same private route, are scoped to the
authenticated owner, and are validated and audited by the OS service.
Battery charge limit controls (`battery-charge-status` and mode mutations) use
the same route to read and persist hardware charge policy across standard Linux
`power_supply` thresholds and Microsoft Surface SSAM Smart Charging.
Surface firmware without a timed Unlimited mode reports 100% from the saved
policy; `yuosd` enforces it by releasing the Smart Charging hold.
The check-in switch (`check-in-status`, `enable-check-in` and
`disable-check-in`) uses the same route to create or remove
`/etc/yuos/no-check-in`, and the crash report switch (`crash-reports-status`,
`enable-crash-reports` and `disable-crash-reports`) `/etc/yuos/crash-reports`.
The Users list authenticates Debian's system bus by the kernel credentials of
the connected socket. It still checks the exact Root-owned AccountsService
owner for account details.
The [Desktop updater](../../../../docs/updating.md#system-updates-in-settings)
owns the APT transaction outside the GUI and `yuosd` lifetimes.

The private `gui.desktop.events` connection sends the system Shell one initial
window/workspace snapshot, then a new snapshot when the compositor or GUI Host
reports a change. Only the live Shell with `sys.observe:desktop` can see this
view. Running Dock entries come from managed GUI instances and their verified
desktop-entry resources on the same display epoch, not from a window count.
Other GUI clients of this connection receive only their own `reopen` event.
The host Shell has no private endpoint, so it opens the same stream on the main
`yuosd` socket. It gets the same frames, with the Apps that own a window added
to its running Dock entries. One connection is one audit record, written when
it closes, however many updates it carried.
A Dock click can ask an already running, listening default GUI of the exact
signed target to reopen; it cannot start a second copy, send arguments to
that instance, or carry authority into a different session.

The default GUI uses `desktop.entry`, falling back to top-level `entry` and the
runtime default. Neither override changes ordinary operations or `mcp.entry`.
Additional entries require a package-relative `entry`, literal `exec` and
localized `name`. Names match `[a-z][a-z0-9_-]*`, at most 64 ASCII
bytes; there are at most 64 additional entries. Only
`yu app <id> --gui:<name> [literal args...]` selects one. Default `--gui` and the
exact existing `desktop.exec` remain supported. No user-supplied path or
executable is interpreted.
Default and named launchers without `YUOS_SESSION` use the existing authenticated Root
registration directly, not an Admin/bootstrap parent. Root independently
retains their actual registered ancestry or bounded unregistered-launcher
policy; unsetting an environment variable cannot erase App ownership.

A window has network access only through the App's `network` permission. Root makes
its connections, see [GUI transport](../../worker/gui_transport/MODULE.md) and
[worker networking](../../worker/MODULE.md#networking).

Root retains the selected name, package snapshot, entry and selector before
authorization and checks the same binding at launch. Every selected target
uses the generic signed regular-file/executable admission and descriptor-pinned
sandbox path. The launch request cannot change its GUI/MCP/entry/runtime.
The ordinary GUI CLI can wait for the broker's exact activation and capability
reviews, then retry registration as the same caller. It cannot confirm either.
All surfaces keep the same App/data/audit identity and per-App mutation fence.
The protected review lists every target and the App's permissions. New fields
enter its comparison digest, not approval authority.

For Binary, Node and Shell runtimes, [argument preparation](../../bridge/gui_args.rs)
appends `[selected.exec, ...user_args]` after any interpreter/script arguments.
The selector must equal the selected verified declaration's `exec`; it is not
rewritten, split as a shell command or required to name an operation key.
Python loads the selected signed file through its existing `run(selector, args)`
wrapper instead of receiving native argv.
The environment contains `YUOS_APP_GUI=1`, `YUOS_COMMAND=selected.exec` and
`YUOS_ARGS_JSON` encoding **only** the user arguments. Empty user arguments,
spaces, quotes and metacharacters remain literal.

Selectors are limited to 1024 UTF-8 bytes, must not be whitespace-only and
cannot contain control characters. There are at most 128 user arguments, each
at most 4096 bytes under the broker's bounded Text rules; their encoded JSON
must fit 64 KiB. The launcher checks these bounds before session authorization.
Root validates the selector during registration and independently checks user
argument bounds when decoding the launch request, before authorization.

Locale categories and `LANGUAGE` remain presentation. GUI execution does not
retain the tool worker's forced `LC_ALL` when the launcher left it unset;
stdio workers keep their existing deterministic environment.
The existing Iced renderer preference `ICED_BACKEND` is also closed presentation:
only `wgpu` and `tiny-skia` are accepted from the launcher and independently
decoded by Root. Unset retains the product's normal renderer selection.
This hint neither grants a renderer device nor changes filesystem, display,
content, Panel or other authority; other toolkits may ignore it.

Root exposes the verified package's read-only `resources/` as
`YUOS_APP_RESOURCE_DIR`. Its `usr/share` precedes standard system data roots in
`XDG_DATA_DIRS`, so toolkit schema/icon lookup does not depend on global App
resource activation. `YUOS_OWNER_HOME` supplies the authenticated owner path
for UI choices; `HOME` and App state remain private. Neither environment path
grants filesystem access, defeats protected-store checks or supplies a user bus.

### Interactive Capture

`capture::gui` retains at most one correlated request per private GUI endpoint
and eight outstanding requests across the broker. The closed
`gui.capture.control` request/status/cancel route uses ordinary typed admission,
capability-authority middleware and audit; public dispatch and MCP/Host relays
cannot install its Root-only endpoint context. Every call proves the actual
instance process/cgroup and current GUI grant, and Root spends the held
`desktop.capture:screen` capability, which comes from the App's `screen`
permission.

The fixed `yuosd --capture-gui-helper` authenticates its private pre-fork Root
parent and dispatch byte, then contacts only the authenticated owner's portal
as that non-root owner with `no_new_privs`. No App receives the user bus.
The helper pins the portal's unique bus owner, subscribes before Screenshot and
checks the exact generated handle. A replacement bus-name owner cannot
acknowledge the old request's Close.
Human region, destination and clipboard decisions remain in the OS portal.
Saved paths are bounded metadata only, never App filesystem grants or mounts;
clipboard success and user cancellation remain distinct.

Start/status calls return promptly; retries keep the same data-only correlation
and immutable modal choice without replaying the portal. The human Response has
no 20-second screenshot timeout. Root clips it to the original live GUI lease
and checks grant/package/display lifetime through ordinary instance supervision.
Stop, revocation, logout and explicit cancel request bounded portal Close.
Quiescence requires the real Close acknowledgement (or a terminal correlated
portal Response) **and** checked helper exit. A killed helper, missing report,
unavailable Close or uncertain dispatch cannot acknowledge retirement: the GUI
remains pending under Root custody. Cleanup may outlive a controller's bounded
wait; retries do not turn an absent process into portal-retirement proof.

The non-interactive `system.screenshot.capture` path remains separate: no
interactive/clipboard requests, exact output-directory write authority and the
existing non-overwriting durable filesystem journal. Capture notifications use
the generic owner/source-bound Notification Service under independent
`ui.notify`, not a business-name entitlement. These source/fixture contracts do
not establish physical-display or installed-image acceptance.

PNG data uses closed `image`/`read_image` actions: one bounded image per window,
at most 64 MiB retained, 128-KiB byte chunks and the same eight-request custody
ceiling. Every chunk rechecks the live exact GUI authority. The image attempt has
the non-interactive deadline; human interactive decisions still do not.
Stop/revocation clears retained bytes and the original checked portal/helper
barrier remains mandatory. Interactive saved-path results continue to grant
neither content nor output access.

### Notification presentation

Only official windows can receive another source's leased display projection: it
takes `ipc.subscribe:notifications.presentation` and `ui.panel`, which no
third-party App can hold. Own-source `data.inbox.read` and publication
`ui.notify` remain unchanged.

`gui.notification.exchange` runs only inside this instance's authenticated
private broker context. Root keeps one presenter per owner, the existing
desktop delivery leases/DND/retry policy, and bounded connection-local handles
with fresh per-delivery tickets. It exports no owner/source selector, database,
global inbox, bus endpoint or capability. Renderer acceptance is not user
acknowledgement. Only exact active handles admit dismiss/default-ack actions;
ordinary expiry, eviction and checked retirement never acknowledge.

`gui.notification.wait` answers once an exchange has something to do, or after
a minute so that an abandoned wait ends. It is a query: it carries no
notification data, changes nothing and leaves no journal record. An exchange
is a journalled mutation, so the Shell makes one only when it has feedback to
send or the wait says so.

The existing shell descriptor terminates in the Agent-owned
`yuos-notification-panel`, which proxies public cards and App-owned popup mute,
not private product libraries or owner configuration. The actual original
Layer Shell App remains under the common Host. Retirement fences exchanges,
checks process/cgroup and compositor teardown, then releases presenter custody;
failed cleanup cannot silently admit a replacement. No Agent task/UI is needed.

### Human file picker

`gui.file.picker` presents the installed OS GTK file chooser for one live
authenticated GUI and returns one human-selected local URI as metadata.
Ordinary live authority checks spend the window's `ui.prompt` capability, not a
filesystem permission. Public and MCP callers cannot install its
private instance context. An App-supplied filename or URI is never permission.

Open/status/cancel retain immutable options and correlation, the original
GUI lease, eight bounded portal slots and the shared protected installed
`yuosd` helper. Completion requires correlated portal completion or checked
Close plus observed helper exit; uncertain cleanup remains under Root custody.
The helper pins the GTK chooser's bus identity and installed executable.
The chooser does not wait for screenshot or screencast backends. Cancel and
closing the dialog end the request without a selection. Folder and Save
selections do not supply content authority. No App receives an owner-bus
connection.

System **Open** for a signed App is an authenticated GUI action, not a manifest
permission. `file_picker_open.rs` accepts only the protected GTK chooser's
retired selection of one regular file in the owner's Home folder. The window
gets a bounded read-only snapshot through its own mount, never the raw URI, a
descriptor or a sibling path. Every snapshot read checks the live instance
cgroup and the exact Root-held file lease. The snapshot does not change the
window's rights.

### Owner confirmation

`gui.owner.confirm` asks whoever is at the computer for their sign-in password,
on behalf of any App, and answers whether they gave it. It needs no permission,
grants nothing, and an App that wants it needs no change to the OS. Root names
the App from its package: the instance's own on a private endpoint, or the
installed App whose program the caller descends from. The reason comes from the
App, as text. polkit and PAM check the password, which the App never receives;
an answer is never kept for the next question.

The desktop Shell uses it to open an App that is locked, and shows that App in the
prompt. `app_lock.rs` asks the same way when Yu calls a tool of an App that is locked
on the desktop. The password then counts for five minutes, and the Shell opens the App
as well, so its window does not ask again. The compositor's
`~/.cache/yuos/locked-apps` says what is locked. Schedules, triggers and automatic
Activity work are not asked about.

### Display lease

The Root [display registry](../../../../crates/yuos-display-registry/MODULE.md) supplies the
authenticated owner and display epoch. The Host creates the instance ID, holds
the actual launch-gated child pidfd and mandatory cgroup, and installs one
creator lease before releasing App execution. The authority alias/revision,
expiry and rights come from the bound live grant, not App JSON or Wayland
security-context strings.

`clipboard.read:selection` and `clipboard.write:selection` are independent
checks. Every App may write the selection; reading it takes the `clipboard`
permission. History, display and Panel metadata imply neither. Layer-shell is a
separate lease field derived only from `ui.panel:Wild` in the same bound live
grant. No third-party App can hold that right, so a third-party GUI that declares
a Panel gets an ordinary window. The launch reply and bound audit event retain
the actual installed right.

The lease is not renewed. The window closes when its session, App permission,
approval generation, package trust, display or launcher is withdrawn, or when its
process exits. Every broker request rechecks package/instance validity, process
identity, the App grant and the owner's App permissions.

## Code and teardown

| File | Responsibility |
| --- | --- |
| `inputs.rs` | Closed launch/wait/stop shapes and presentation-only keys |
| `manager.rs` | Reservation, exact launcher ownership, results and checked retirement barriers |
| `supervision.rs` | Sandbox/cgroup preparation, binding, creator installation and cleanup |
| `file_picker.rs`, `file_picker_open.rs` | The OS file chooser and the read-only snapshot of a selected file |
| `owner.rs` | The owner's answer to an App that asks whether it is them |
| `desktop_review.rs`, `desktop_events.rs`, `system_settings.rs` | One-shot desktop effects, the window/workspace event stream and closed machine settings |
| `broker.rs` | Instance-local authenticated provider relay into ordinary broker authorization |
| `package_audit.rs` | Records private GUI package requests in the broker audit log and system journal using the public route's audit fields |
| `../capture/gui.rs`, `../capture/portal/interactive.rs` | One correlated interactive request, live screen spend and checked OS portal/helper retirement |
| `transport.rs` | Kernel syscall notification handling and the fixed connection targets |
| `proxy.rs` | Per-segment kernel writer/cgroup checks, bounded bytes/connections/descriptors |
| `output.rs` | Bounded output draining after actual process retirement |
| `retirement.rs` | Absolute-deadline blocking barriers and exact approval owner/session matching |

The socket proxy drains each direction independently. `POLLHUP` is not EOF:
only a zero-byte receive proves that direction has drained. Partial writes
and downstream backpressure retain pending bytes and `SCM_RIGHTS`; the
destination's write half closes only after draining, leaving reverse traffic
active. Real connection errors and checked retirement still end the relay.

`retire_app`, `retire_session`, `retire_owner` and `retire_epoch` return a
process-local Root broker completion result. They retire listeners/clients and confirm process/cgroup,
provider, proxy, transport and output cleanup. The App permission and Root
approval-revocation controllers await these barriers before returning success.
A session barrier also matches the Root-derived launcher grant session.
Internal grant cleanup must not recursively wait on the same job.

`desktop_review.rs` accepts one pending desktop effect per private GUI
endpoint. A GUI declares eligibility without acquiring an effect grant.
Root resolves the desktop ID through a publisher-signed installed `.desktop`
resource and asks the existing review controller for a one-use decision.
The decision binds the live source instance, display epoch, target publisher
and content digest. Expired, denied, changed, and retired requests cannot
dispatch. The Root display supervisor submits only the normal managed GUI
launch; the target's own activation review and capabilities still apply.
Power actions use the same review window with an exact power verb and action
instead of an App target. The OS Power Manager checks logind availability,
rechecks the live confirmation, and journals the action and review ID before
sending the effect. It keeps the authenticated D-Bus caller connected for
logind's reply; lost acknowledgements are not retried. Consent and submission
are not completion. Neither
the Shell nor a caller claiming a review ID inherits `sys.power`.
Reviewed desktop sleep actions wait for a confirmed native lock of the
requesting display and recheck the same one-use decision before dispatch.
If the lock or review is no longer valid, no sleep effect is sent. This gate
does not change headless power commands or external logind sleep triggers.

The private `gui.desktop.lock` route separately requires the live named
`ipc.invoke:desktop.session.lock` right. It can only request lock of the bound
display; protected display custody, password entry and PAM unlock never
enter App transport.

When logind removes the cgroup subtree first, final cleanup uses the kernel
removal result from the instance's pinned `cgroup.events` descriptor. Process
death, provider joins, and the remaining custody checks are still required.

Providers may observe the owned child's normal exit before the supervisor's
next poll. A health error therefore rechecks that exact child: an observed
exit retains its real status, while a still-running child retains the error.
Neither path skips checked retirement or turns a nonzero exit into success.

The approval `None` owner is the distinct system bucket, not every user or
UID 0. GUI instances are owner-bound, so only `Some(uid)` can match them.
Session approval-cache revocation also checks that exact owner, not just the
session string. Once an App denial is durable, a failed audit write does not
skip resource retirement; audit and incomplete-teardown errors are both
reported without rolling back the denial.

The asynchronous controller captures an absolute deadline before queuing
blocking retirement. Queue time counts toward it. A timeout is an incomplete
acknowledgement, not cancellation of the cleanup retaining custody.
Retries still enter the checked barrier when the App is already denied or
there are no remaining grants to withdraw; neither condition proves retirement.

These functions are not a standalone installer RPC. `MANAGER` is process-local,
and its absence in a standalone `yu` process says nothing about instances held
by the Root broker. Root Store commits now require this actual manager and
retire the App across all owners under the shared per-App admission fence,
alongside checked ordinary and MCP custody. Signed directory installation and
the public provenance App rollback frontend reuse that fence and retirement
through the Root directory controller, not this process-local manager.
Trust-revoke completion and independent OS-package mutation still need their
own Root coordination. Directory delivery refuses dpkg-owned replacement rather
than inventing an ownership transfer. Provenance has no `yuosd` dependency.

`Scope::kill` and
`LaunchResources::kill_all` remain best-effort APIs for their other callers;
they are not evidence of GUI retirement. Failed barriers remain explicit
pending/error outcomes and can be retried.

See [GUI transport](../../worker/gui_transport/MODULE.md) for syscall and raw
socket containment. Named private IPC, unsupported descriptor kinds, X11,
Clipboard history, legacy ordinary-display providers and producer
permission acquisition are not silently made available by this Host.

## Focused checks

From the OS repository root on Linux:

```bash
cargo test -p yu --lib -- --test-threads=1 \
  caps::manifest apps::permission_review yuosd::app_sessions \
  yuosd::capture \
  yuosd::system_review::presentation yuosd::wire::requests \
  bridge::gui_args yuosd::gui::inputs yuosd::gui::output yuosd::gui::proxy \
  yuosd::gui::retirement yuosd::app_permissions yuosd::authority::store::tests::approval \
  worker::gui_transport worker::seccomp::gui
cargo test -p yuos-display-registry --lib -- --test-threads=1 registry::tests::spontaneous
cargo clippy -p yu --lib --bin yuos-gui-runner -- -D warnings
cargo clippy -p yuos-display-session --bins -- -D warnings
```

The proxy regressions execute the production relay with real pidfd/cgroup
bindings, not an authorization bypass. They require a non-Root test process
in a protected non-root cgroup with unset kernel login identity, and cover
96-KiB producer-close draining, backpressured descriptor forwarding, both
half-close directions, credential/descriptor refusals and checked stop.

The authenticated PAM/App/compositor fixture and its inputs are described in the
[display guide](../../../../crates/yuos-display-registry/MODULE.md). It runs
third-party windows, exercises the clipboard rights separately, revokes them in
several ways and checks that the window, its processes and its cgroup are gone.
