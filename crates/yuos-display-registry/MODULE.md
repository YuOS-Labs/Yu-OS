# Root Display Session

## Boundary

The [OS PAM module](../yuos-display-login/MODULE.md) activates the
display before greetd drops into the user's startup shell. The authenticated
PAM account must match the real kernel audit login UID/session. A protected
Root channel registers the exact Root supervisor child, its pidfd and its
parent/start identity; the request has no owner, session, epoch or executable
fields. The broker generates a fresh epoch and retains the workload guard
before the compositor can dispatch protocols.

`host.rs` starts the protected `/usr/libexec/yuos-hyprland/Hyprland` with the
authenticated account's credentials and a cleared environment. The inherited
control descriptor precedes Wayland dispatch. Bounded locale values come from
the PAM handle, not a loader environment; the compositor and downstream
session share the canonical logind user bus. Neither presentation metadata
nor that bus authorizes a GUI instance.

| File | Responsibility |
| --- | --- |
| `registry.rs` | Root activation admission, epochs, heartbeat and correlated GUI/desktop exchanges |
| `../../desktop/display-session/src/host.rs` | Owned compositor process, private control, login subscriptions, system shell startup and display teardown |
| `../../desktop/display-session/src/locker.rs` | One protected PAM-only native locker, private Wayland descriptor and checked readiness |
| `../../desktop/display-session/src/session.rs` | The login's logind session: lock requests, whether it is on screen, and its reported lock state |
| `containment.rs` | Exact Root login/workload cgroups, pre-exec membership and checked cleanup |
| `creator.rs` | One Root security-context creator per GUI instance, refresh and retirement |
| `runtime.rs` | Root-created instance sockets; protected backend versus traversable credential-checking fronts |
| `../../desktop/display-session/src/client.rs` | Unprivileged `--watch`, `--exec`, and installed `--desktop` attachment |

The desktop attachment starts the graphical OS review presenter in the PAM
login. On a fresh local desktop VM, the wizard creates the account before this
PAM login and submits the just-entered password to greetd once. Installer
profiles with an account already provisioned can run post-login setup first.
The installed PAM session client then requests one fixed system shell launch.
The Root supervisor starts the launcher as the account and starts it again
after any exit but status 10, the user's choice to log out, which it reports
back to the client. The [GUI Host](../../core/src/yuosd/gui/MODULE.md)
retains signature, capability and lifetime checks. The presenter independently
reads broker reviews for other actions. Confirmation uses polkit; denial
uses the owner-only cancellation route at the displayed revision.

The shared closed protocol is
[`yuos-display-control`](../yuos-display-control/MODULE.md), an
unpublished OS dependency, not public SDK 1.0.0. GUI rights and supervised App
execution belong to [`yuosd/gui`](../../core/src/yuosd/gui/MODULE.md).

Closed native desktop requests use the same live epoch/owner channel, not an
owner-selected compositor socket. The supervisor retains actual per-message
credentials and forwards the sealed response descriptor; the broker reads it
only after checking its exact correlation and compositor-owner binding.
These Root service effects never acquire a GUI instance lifetime from their
correlation IDs. The public window provider selects this owner/kernel-login
binding and projects opaque identifiers containing the display epoch. A
mutation is sent once; read-only queries distinguish a requested focus/close
from an observed outcome. The compositor sends coalesced window-state changes
on this same channel after the Shell's first authenticated Observe request.
The broker wakes only subscribers of that epoch; the signal carries no
window data or rights. Desktop launch and shared owner helpers also take
their Wayland name from the selected Root display, not caller variables or
owner socket enumeration. The Desktop source path has no old compositor fallback.

Desktop-menu effects go from the broker to its authenticated Root display
supervisor on the same epoch. The live system shell can submit owner
clicks directly; the OS-started Yu OS Launcher can only submit App selections.
Other callers require their normal authorization for signed App launches.
The supervisor pins the publisher and content digest for `yu app <id> --gui`.
For genuinely unmanaged Linux entries it starts the fixed `gtk4-launch`
with a desktop-entry ID instead. In both cases it launches as the logged-in
user inside the display workload. Native XDG activation uses the ordinary
user bus and cannot inherit any managed App grant. The
reserved Yu OS AI menu entry instead opens the protected `yuos-agent-ui` with no
arguments in that display as the same owner. It does not record audio or send
an Agent request. Submission does not prove a window appeared.

The fixed Shell launch uses a separate OS release identity, not an App
publisher. Root verifies the installed Desktop package, private release floor,
authorized signature and complete fixed Shell tree, and holds dpkg admission
locks through startup or checked failed-start retirement. The locks do not
remain held for the desktop session.

Lock requests carry no executable, password or owner selector. The supervisor
links the fixed native locker to its compositor by a Root-held Wayland
descriptor and reports lock only after compositor admission and native ready.
Only the dedicated locker role receives the session-lock global; no GUI lease
or normal login peer does. A locker reports a PAM unlock, acknowledged by the
compositor, with its own exit status. Any other exit while locked leaves the
compositor locked and starts the locker again; one before the lock is confirmed
retires the display, not its input guard.

The supervisor also locks on logind's `Lock` signal and whenever its session
leaves the screen, so nobody can switch back to an open desktop. It reports a
confirmed lock as logind's `LockedHint`, which user switching waits for. It
ignores logind's `Unlock`, which any local account may send.

Locale projection currently preserves only the bounded PAM environment.
There is no AccountsService `Language` or locale1 startup resolver here.
The compositor receives that snapshot before the downstream user login shell
can customize its own environment. Owner preference precedence, installed-locale
selection and the larger language-list bounds still need coordinated startup
work; regional persistence/readback does not establish startup consumption.

## Installation and lifecycle

| Installed path | OS package |
| --- | --- |
| `/usr/lib/yuos/bin/yuos-display-host` | Desktop |
| `/usr/local/bin/yuos-display-session` | Desktop |
| `/usr/lib/yuos/bin/yuos-file-manager` | Desktop |
| `/usr/local/bin/yuos-gui-runner` | Core |
| `/usr/lib/<GNU-multiarch>/security/pam_yuos_display.so` | Desktop |
| `/usr/libexec/yuos-hyprland/Hyprland` | Desktop |
| `/etc/pam.d/yuos-desktop` and greetd startup integration | Desktop |

`yuos-desktop` owns the display host, session subscriber, PAM module and
FileManager1 facade directly without intermediate virtual packages; `yuos-core`
retains the broker and common GUI runner. Desktop's bounded `Breaks`/`Replaces` transfers
activation and FileManager1 files from older Framework and Agent packages.
The graphical Agent in `yuos-core` does not own or require this desktop activation. The PAM library is
built for the GNU target and requires the system PAM
development library. Package assembly takes real architecture-checked ELF
inputs, never an App payload or a source-only substitute.

Normal PAM logout allows a bounded compositor shutdown, then confirms the
owned workload is empty and waits for GUI resource retirement. The supervisor
discards queued GUI effects without extending authority once the workload is
dead. The PAM wait includes the broker's bounded cleanup and supervisor's
acknowledgement; it must outlast the inner deadlines. Control loss,
expired authority and crashes fail closed and can report a PAM/session error
even after emergency containment succeeds. An interrupted `--exec` child is
not a successful session command. Existing disclosed bytes cannot be recalled.
The Root supervisor logs the first running-session failure to syslog before
cleanup, so it remains visible if greetd clears the graphical console.
Its control packets have a bounded I/O budget that never extends the existing
display lease. The running supervisor multiplexes control sockets, child
pidfds, native-lock readiness and logind sleep events with `poll(2)` instead
of periodically waking. Brief scheduling delays do not shorten the lease;
expired or unresponsive peers still fail closed.
Ordinary login-leaf background processes remain logind-owned; they are not
killed or moved by UID inference.

An incomplete final cleanup remains owned by its existing authority thread.
The display is unavailable, but its registration, capacity slot and workload
reference remain quarantined until checked GUI cleanup succeeds. Retries back
off from 250 ms to 2 seconds; the 16-registration ceiling also bounds these
retirement owners. Verified workload retirement is monotonic: a retry does not
reopen an empty cgroup that PAM has already removed. Only the matching
registration is released, so a stale completion cannot remove another display.
An in-flight bounded egress connect can outlast an individual retirement
deadline; that is pending cleanup, not permission to abandon its owner.

Replacing/restarting the authority or compositor retires the affected display
epoch. Agent/Desktop activation changes therefore need coordinated package
installation and logout/re-login, not a hot owner-socket registration. Package
update controllers must surface that interruption. Independent App replacement
would need App-scoped retirement through authenticated Root mutation
coordination and admission fencing. That installer/rollback path is not wired:
calling a process-local GUI manager from standalone `yu` is not a checked
retirement of the Root broker's instances.
See the installed update contract in [updating](../../docs/updating.md).

The coordinated 0.2.1 Agent/Desktop compatibility floor also covers the private
Root selection command and sealed MIME descriptor. An old compositor must not
be paired with a broker issuing that command; Base remains compatible from
0.2.0. This changes neither the public App SDK pin nor the security epoch and
does not publish either OS package.

## Validation and limits

The private process fixture is
`yuosd::server::gui_fixture::private_authenticated_gui`. Its maintained
[runner](../yuos-display-login/test/fixtures/bootstrap.sh) requires
Root in private mount/network/IPC/UTS namespaces. It installs actual built
runtime binaries and PAM, authenticates a disposable NSS account, creates real
kernel login identities and supervises signed synthetic native Apps. No real
desktop, user selection/history, provider model or account data is used.

Inputs, in order, are the core libtest executable, display host, private
compositor, PAM library, compiled PAM C fixture, private scratch directory,
`yu`, GUI runner, App runner, native protocol probe, display-session client
and `yuos-file-manager`. The fixture also requires `dbus-daemon`.
The separate six-input activation-only mode remains available. Build commands
and the private fixture entry points are documented in the
[PAM module guide](../yuos-display-login/MODULE.md).

The fixture covers authentication/installation/locale failures, duplicate and
inherited PAM handles, subscriber reuse, forged display environment, descriptor
custody, independent selection rights, actual write-only payloads/clears, DnD,
socket aliases, parent/permission revocation, helper/transfer FD teardown,
supervisor death and expiry. Revocation cases distinguish the system bucket,
UID 0 and other owners, and force an audit-write failure after a durable App
denial through the actual owner CLI. Checked teardown must finish before that
CLI reports its audit error. This does not add a capability-acquisition path.
The startup-unwind case keeps an authenticated display subscription and private
bus alive while a missing entrypoint makes the authenticated subscriber fail; both that
session and PAM must exit within bounds, retaining the original diagnostic.
It is not a real greetd/logind/KMS login or an installed-image acceptance test.

`yuosd::server::gui_fixture::private_file_manager_session` is the isolated
FileManager1 acceptance selection (`--file-manager-only` on the twelve-input
runner); the full GUI selection includes it. It runs actual PAM, display
attachment, the session-child facade and protected yu through
ordinary signed zero-needs GUI hosting. Literal URIs, successful and failed
checked outcomes, exact kernel login ancestry, no borrowed parent grants,
cross-UID facade refusal before fork/vfork, raw App bus denial, private logs
and live-GUI/descendant/session/PAM teardown are asserted. The disposable
session starts the facade with the exact signed test App. This uses authenticated
attachment, not a complete signed desktop or Files product acceptance.

The separate ignored
`registry::tests::private_deferred_retirement_reclaims_the_exact_slot_and_workload`
case requires Root and cgroup v2. It confines only its own test process and
sleeping fixture children to a fresh cgroup, defers checked completion past
the original attempts, and verifies quarantine, retry pacing, exact workload
reference/capacity reclamation and unaffected displays. Run that exact case
with `--ignored --test-threads=1`; it never uses a real login or GUI.

Headless/no-display systems retain CLI operation and explicitly refuse GUI
launches. GUI execution additionally requires the kernel facilities documented
by [its transport](../worker/gui_transport/MODULE.md); no rlimit or X11 fallback
replaces missing containment.
