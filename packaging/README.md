# Yu OS packaging

This directory produces the **`.deb` packages** that make up an installed
Yu OS system, and the **apt repository** that lets users `apt upgrade`
to newer versions.

## Layout

```
packaging/
├── deb/                       Debian package definitions
│   ├── build-debs.sh          Build Agent, Base, or both into build/debs/
│   ├── build-desktop-deb.sh   Wrap a staged desktop root into a .deb
│   ├── yuos-agent/         Reusable headless Agent for Debian/Ubuntu
│   ├── yuos-base/          Yu OS distribution integration
│   ├── yuos-desktop/       Optional graphical desktop metadata
│   └── common/                Shared downgrade-protection preinst, APT hook
├── release-security/
│   ├── policy.json            Security epoch, ABI, protocols, tracked components
│   ├── make-manifest.py       Canonical, signed per-package release manifest
│   ├── gpg-sign.sh            Sign without putting the passphrase in argv
│   ├── sign-manifest.sh       Fail-closed key resolution and manifest signing
│   ├── verify-package-manifest.sh Bind a built .deb to its embedded manifest
│   └── render-preinst.sh      Embed that manifest into the shared preinst
└── apt-repo/
    ├── sync-existing-packages.sh  Merge local and signed candidates safely
    ├── verify-release-security.sh Refuse a regressing or incoherent release set
    ├── check-index-freshness.py   Check signed dates and any declared expiry
    ├── build-repo.sh              Assemble build/apt-repo/ from build/debs/
    └── tests/
        ├── test-sync-existing-packages.sh      Package merge and first-publication cases
        └── test-release-security-publication.sh Publication regression cases
```

## Packages

| Package | Contains | Architecture | Depends |
|---|---|---|---|
| `yuos-framework` | Platform: `yu` with the Yu OS-owned TUI, `yuosd`, `yuos-extension-host`, browser provider, semantic binaries, SDK/runtime, approval/audit/session services, App host and isolation, trust roots, system/user units and App channel configuration; no App payloads | `amd64`, `arm64` | Debian/Ubuntu runtime libraries, `systemd`, and `pkexec`; recommends `yuos-apps-agent` and Helium; never the Agent |
| `yuos-agent` | Optional official Yu Agent: `yuos-agentd`, skills and the graphical Agent (Agent UI, bridge, Ask launcher, browser chat host and XDG launcher entry) | `amd64`, `arm64` | `yuos-framework` of the same version and its own scanned native/display runtime libraries; no Desktop dependency |
| `yuos-base` | `yuos-init`, managed agent-home setup, Yu OS boot/service policy, and model-specific udev/libinput rules | `all` | `yuos-framework` |
| `yuos-desktop` | Protected Hyprland, Root PAM/display activation, lockscreen, graphical login, system services, and the OS-owned Desktop Shell (Quickshell, Caelestia and private Qt) | `amd64`, `arm64` | `yuos-base`, Framework interfaces, every individual graphical Yu OS App package and the Thunderbird integration; provides `yuos-display-session-v3` |

Framework, Base and Desktop never depend on or recommend the Agent. Images
select `yuos-agent` explicitly and install it by default, including desktop
images; `YUOS_AGENT=0` builds a headless or desktop image without it. With a
graphical login the XDG autostart entry starts the bridge, not a chat window.
The ordinary XDG application entry opens the Agent window and starts its bridge
on demand. The bridge belongs to `graphical-session.target`, not a Yu-specific
session. On a headless system no GUI is automatically started, and the UI
refuses launch without `WAYLAND_DISPLAY` or `DISPLAY`; Agent tasks remain
headless. Other desktop environments need a working user systemd manager and
compatible Wayland/X11 rendering. Cross-desktop runtime acceptance has not
been established, and private overlays or managed App GUI resources do not
gain an alternative authority path. Without the Agent, Agent tasks, triggers, Activity
and Agent memory report `Yu Agent is not installed`, and opening the Desktop's
Agent entry fails explicitly, while Apps, App permissions and platform
services keep working. Upgrading from a
pre-split `yuos-agent` installs `yuos-framework` through the Agent's
dependency. The retired `yuos-agent-desktop` package is replaced by
`yuos-agent`, which `Breaks`/`Replaces` it; `apt full-upgrade` and System
Updates remove it, while plain `apt upgrade` holds the Agent back.

Keep the [hardware workarounds](../docs/image-architecture.md#hardware-enablement) in `deb/yuos-base/hardware/`. Base stages the system udev and libinput data; Desktop stages the same libinput quirk source into Hyprland's private libinput database. Both packages use the existing signed release path.

Desktop also stages the [System Updates controller](../docs/updating.md#system-updates-in-settings)
and its offline boot service. [First-run setup](../docs/updating.md#first-run-system-update)
uses the same signed OS channel. Source pushes alone do not supply packages to it.

### Coordinated 0.2.1 source ownership cutover

The approved source boundary is **`1:0.2.1`**, not `1:0.3.0`. App packages
bound `Breaks`/`Replaces` to the former Agent/Desktop owners strictly below
that boundary. For the 61 retained App identities (50 headless and 11 native),
installed paths, data and grants are unchanged. No updater, identity migration
or new privilege is introduced.

The separately signed App channel owns product/capability packages, native
ELFs/resources, Browser assets, Mail's XPI, `yuos-app-support` and named Python
libraries. Support provides `yuos-app-support-v1`; Files alone provides
`yuos-app-python-yuos-files-v1`. App packages cannot provide OS/package/authority
ABIs. Agent retains `yuos_sdk`, toolkit/system services and Root helpers.
`scripts/app_packages.py runtime-version` uses the Rust SDK's base version for
`yuos-app-runtime-v1`. A dated SDK build such as `0.1.0-dev.2026112401`
still provides runtime version `0.1.0` in the Debian package metadata.

`scripts/app_packages.py prepare` authenticates the official App APT release,
bounded freshness and package index, downloads the selected dependency closure,
then verifies final Debian bytes and one dpkg owner per payload path. Exact
native/headless product dependencies can select retained matching versions.
Release jobs retain those public APT inputs, reverify them before assembly and
refuse any OS/App file overlap. Missing, stale, incomplete or changed inputs
fail closed; there is no production source fallback. Images install the same
checked independent `.deb` files in the ordinary APT transaction.

Desktop builds its OS-owned Shell natively on Debian 13 and installs it at
`/usr/lib/yuos/system-desktop`. Its release manifest binds a complete inventory
of the fixed tree, including file content, modes and directories. Root requires
the exact installed Desktop release, authorized signer, private security floor
and a fresh tree match before admitting the fixed supervisor launch through the
common GUI Host. Ordinary Apps retain their separate signed App identity and
permission checks. The 61 retained App identities and Mail's Thunderbird
integration are separately owned packages
required by Desktop, not an installed `yuos-apps-desktop` metapackage.
The historical immutable metapackage remains in the App archive for retention.

Bootstrap publishes the approved SDK and independent App APT packages first,
then the OS packages. Desktop does not need a separate Shell publication.
Agent only *recommends* the headless set, so App runtime dependencies create
no circular hard dependency and Agent-only
Ubuntu/WSL installs do not require the full Desktop. Configure both signed
channels before a default install; Agent also ships `yuos-apps.sources` and
the public key. An existing minimal `--no-install-recommends` Agent can run
`apt update` and explicitly select `yuos-apps-agent`, native App packages or
the protected Store later. Maintainer scripts do not run nested APT installs.

Framework also owns the shared `Cosmic` icon theme used by the public toolkit.
Native Apps installed on standalone Ubuntu/WSL must not require the Desktop
package just to draw standard controls. `deb/native_runtime_assets.py` stages
the original theme and its CC-BY-SA attribution/licenses; Desktop retains
its additional Tela theme but cannot package another copy of `Cosmic`.
The original theme paths remain unchanged. This data-only ownership grants no
display, clipboard, filesystem or other App capability.

Framework also supplies the unprivileged Yu Launcher backend, its original
declared plugin manifests/scripts and MPL/GPL attribution through
`yuos-launcher-backend-v2 (= 1)`. It builds the actual OS-owned backend;
neither an App nor an OS package embeds a second frontend or installed App
identity. The executable is `/usr/lib/yuos/launcher/pop-launcher`, with
distribution plugins/scripts under `/usr/lib/yuos/launcher`. The client uses
that fixed path, never PATH or an upstream fallback. Framework neither
provides nor conflicts with upstream `pop-launcher` and does not own
`/usr/bin/pop-launcher` or `/usr/lib/pop-launcher`.
The v1 interface is withdrawn: APT cannot keep a v1-dependent Launcher with
the new Framework; install the rebuilt v2 Launcher in the same upgrade.
Existing user and administrator plugins, script settings and history remain
at their original locations; no user data is migrated or deleted.
This is runtime availability only, not catalog/history sharing,
launch permission, service activation or GUI acceptance. App sandboxes and
ordinary owner reviews still control those resources.

#### Preinstalled App defaults

Agent and Desktop each ship a Root-owned list of the exact signed App
envelopes selected from their authenticated APT inputs. Agent owns the
headless selection; Desktop owns the additional GUI Apps. Yu OS's system Shell
retains its fixed startup policy. The broker still verifies the installed App
and binds the selected entry. An App ID, publisher, installation path or
manifest flag alone cannot opt an App into this policy.

For these exact builds, direct local launches use supported declared
permissions by default. Filesystem defaults are limited to the caller's Home
and still use the existing protected file and window providers. Owner denials
win. Agent and scheduled calls, credentials, protected system changes and
other decisions such as App Store transactions keep their own authorization.
An independent App update that changes the signed envelope needs a matching
new OS selection to keep these defaults.

**Desktop source links are cut over:** Calendar and Clipboard
binaries, desktop entries, translations/icons and common-Host launchers are
App-owned; the OS retains their panel layout IDs without linking product UI
or installing duplicate aliases. Notifications uses the existing public SDK
presentation records/proxy/FD constants instead of private config/util or
direct product preference writes. Grouping, styles, actions, bounded decoded
icons and confirmed popup mute are retained without merging renderer graphs.
`native-boundary` still rejects reintroduced App source links.
Native acceptance fixtures use the resolved App source snapshot; production
does not mount native App sources or copy their manifests.
Actual Linux native builds and installed native/GUI acceptance remain
required. Publishing the [SDK](https://github.com/xiaoyu-work/Yu-OS/releases)
does not publish the separate App APT packages or verify an installed desktop.

The Desktop source also installs `/usr/libexec/yuos-applet-provider` and
provides `yuos-applet-services-v1 (= 1)`. Assembly refuses a missing,
non-regular, non-executable, truncated or wrong-architecture helper before
declaring that ABI. The [public client contract](../yuos-sdk/wire/v1/applet-services.md)
enters a later SDK release; provider implementation stays in the OS package.

Calendar reads use Agent's `yuos-calendar-read-v1` service and the separately
built `/usr/lib/yuos/bin/yuos-calendar-reader`. Its query code is GPL-3.0-only,
with `calendar-reader.LICENSE` installed in Agent's documentation directory.
The binary is part of the signed component inventory and is measured before
launch. Desktop retains the public Applet helper and requires this service;
neither package availability nor a consumer name grants Calendar access.
This source wiring does not cut over existing App payloads, change grants or
clear GUI/Clipboard resource-admission gates; see [updating](../docs/updating.md).

### Pre-cutover compatibility history (not production 0.2.1 ownership)

The source-composition descriptions below record the earlier bundled layout.
The ownership graph and guarded APT consumers above supersede those delivery
claims; their source staging is retained only for explicit fixtures.

`yuos-agent` was the exact same package on Ubuntu and Yu OS. It included
`yuos-browser`, the per-task App/MCP extension host, and all command-style apps.
It also owns the Mail XPI at
`/usr/lib/thunderbird/distribution/extensions/yu-mail-ai@yuos.io.xpi`, built
reproducibly by the Mail product in
[`xiaoyu-work/yuos-app`](https://github.com/xiaoyu-work/yuos-app/tree/main/products/mail).
This small UI protocol adapter
must upgrade with its native host and Python implementation, not wait for an
independent desktop release. It adds no Thunderbird runtime dependency;
desktop/rootfs registration enables it when Thunderbird is installed.

[`apps.lock.json`](apps.lock.json) selects the App repository's `main` branch,
business `products`, optional shared-client `capabilities`, and the exact
installed App IDs. Its version-2 selection has no manually maintained commit
pin. `scripts/app_sources.py` queries `main` on each fresh preparation, fetches
the resolved commit into an immutable `build/app-sources/<sha>` cache, and
records `build/app-sources/resolved.json`. Failed branch resolution never
falls back to an older cache.

Each package build freezes that selection once. Agent packaging uses
`--write-lock` and passes the resulting snapshot through `YUOS_APP_SOURCE_LOCK`
to all later staging steps. Desktop packaging consumes the snapshot captured
when its native sources were prepared, not a newer manifest fetched after
compilation. Both packages retain the selection and exact SHA in
`/usr/share/doc/<package>/app-sources.json`. Explicit version-1 snapshots
remain readable for reproducing a build; they are not the repository's default
source policy. Modified caches, mismatched selections and unexpected App IDs
remain errors.

The OS still owns capability enforcement, native launch authority and package
signing. New builds consume new App `main` commits without a pin-edit commit;
installed changes still arrive through signed packages, never runtime Git
downloads. The separate SDK/runtime/toolkit artifact pin is unchanged.

Common App support comes from the same build snapshot's `shared/python`. The OS wrapper
`python3 scripts/app_sources.py --stage-shared <root>` invokes the public
`tools/stage.py --shared --root <root>` contract once, separately from product
staging and OS SDK/runtime. It installs the three owned names `_shared`,
`gateway` and `canonical_argv.py` under `usr/lib/yuos/python`; exact identical
co-staging is reusable, while conflicting bytes, modes, symlinks or extra files
fail before copying any common library. Tests, vectors and bytecode are excluded.
No OS `apps/` source tree or duplicate support under `usr/lib/yuos/apps` remains.
Agent keeps its `python3-idna (>= 3.3), python3-idna (<< 4)` dependency.

This is the existing compatibility delivery: `yuos-agent` still
owns the installed common files. Independent App APT/common packages must replace
that delivery in a separately coordinated ownership cutover. This checkpoint
adds neither a permanent new source-build dependency for that cutover nor an
installed Git updater.

A compatible App business change needs no OS core implementation change.
The remaining coupling is explicit source composition and release delivery:
package metadata and the staging CLI are build contracts, development selects
the versioned SDK/runtime/toolkit platform artifact, and
installed changes still require a package release here. Bundled
`yuos_sdk` is not an independently published third-party SDK. Paired
migration commits are cutover choreography, not a requirement to edit both
implementations for every future feature. Pins alone do not prove complete
decoupling.

Native Files is composed under `build/native-apps/yuos-files`, preserving
both executables and resources in the desktop package. Files also exports the
shared `yuos_files.document` parsing/conversion library into the Agent package;
the Document Engine client and native Files use this one implementation.
The native executable embeds its product helpers and uses installed OS
SDK/runtime libraries, not mutable App entrypoints.

Document Engine's complete legacy `doc` source lives at the pinned
`capabilities/document-engine/apps/doc`, with `kind: "shared-capability-client"`
package metadata. This is not a Documents business product or a new runtime
identity. The group's declared dependency selects Files' named `yuos_files`
export for tests and staging, including Doc-only staging without Files Apps.
Co-staging never merges conflicting library trees. Agent still owns
`/usr/lib/yuos/apps/doc`, `/usr/lib/yuos/python/yuos_files`, SDK/runtime and the
canonical argument module. All six operations, manifest needs/AI declarations,
outputs, memory identity and user state remain unchanged. The source lock now
selects 61 retained identities after the original 75-identity source relocation:
23 business products plus four capability groups, with 50 Agent and 11 desktop
identities. The retired connectors, Email Gateway and Widget Rail are not fallbacks.
Native preparation stays product-only.

Storage SDK supplies independent `db` and `kv` clients from
`capabilities/storage-sdk/apps/<id>`, not from the distinct Storage business
product. DB's original manifest, SQLite
implementation and MCP server install unchanged at `/usr/lib/yuos/apps/db`.
Five MCP/CLI tools retain their exact read/write needs and 1,000-returned-row
bound. Existing files stay at `$YUOS_DATA_DIR/db/<name>.db` within the same
owner/App partition; no KV or Agent-memory state is read, imported or merged.
No SDK/provider or native source is added to the capability payload. The
installed Agent package still has 63 identities, all from the external App pin;
Desktop still has 12. Normal signed package updates remain the only installed
update path; source relocation adds no data transition.
KV's manifest and MCP-only data implementation install at `/usr/lib/yuos/apps/kv`;
its string map remains at `$YUOS_DATA_DIR/kv.json` in the independent `kv`
partition. No `main.py` is invented. App common support supplies `_shared.atomic`
alongside the separately owned OS SDK/runtime. KV fixes stale caches, lost
concurrent updates, failed-write cache publication and non-private replacement.
List/dump now require fixed whole-store read authority instead of borrowing
named-key grants; get/set/delete keep separate exact-key needs and no stored
grant changes. See [the update contract](../docs/updating.md#app-data-moves-into-per-app-directories).

HTTP supplies `net` from `capabilities/http/apps/net` at the same immutable pin.
Its original manifest, HTTP implementation and MCP server install at
`/usr/lib/yuos/apps/net`; App common support supplies `_shared.safe_http`, while
OS supplies SDK/runtime, policy, egress enforcement and worker isolation. Existing two
MCP/CLI contracts, exact endpoint/output grants, size bounds and atomic download
behavior are unchanged. No provider, user data, additional identity or runtime
source-fetch/update mechanism moves into this capability group.

AI Helpers supplies the complete `summarize` client from
`capabilities/ai-helpers/apps/summarize`, installed at `/usr/lib/yuos/apps/summarize`
in Agent only. The OS supplies SDK AI and bundled policy/memory exports, not
copied providers. Its strict external-content AI policy, monthly budget,
request cap, result shape and `self:summarize` memory namespace remain unchanged.
The manifest's fixed wildcard AI binding now matches its existing runtime
check; [the update note](../docs/updating.md#summarize-source-and-ai-scope-binding)
explains this correction without rewriting grants or AI consent.
No App production or helper source remains under OS `apps/`. Source completion does not establish
full boot/upgrade acceptance or complete backend/state/identity consolidation.

DB/KV/Net/Summarize integration fixtures compare the entire staged runtime payload, including
bytes, modes and symlinks, with the pinned source's declared staging exclusions.
They execute the manifest-selected MCP entrypoint over stdio with installed
OS libraries, rather than importing private App modules or the SDK dispatcher.
Signed worker fixtures stage that same complete payload; adding a private
module or changing the declared entrypoint does not require an OS filename list.
Summarize's real Agent build-block fixture exercises public MCP and SDK wire
with synthetic AI/policy/memory responses, including denied consent/budgets,
safety and memory failures. It does not contact a model or mount owner state.

Native Store is composed under `build/native-apps/yuos-store`, including its
original default-feature graph and flathub-stats workspace. The desktop package
retains the Store descriptor, executable and resources; pkg remains in the
Agent package with its own transaction grants. The native read-only catalog
embeds shared product logic and imports only installed OS support libraries.

Native Settings is composed under `build/native-apps/yuos-settings`, retaining
the full nested workspace, all original default pages and toolkit patches.
The desktop package keeps its native manifest/binary, page entries, translations,
icons, polkit resources and config defaults. Its eleven management Apps remain
separate Agent-package identities; source relocation does not move user settings
or copy settings-daemon/provider authority into the product.
Permission-management UI/MCP requires the `yuos-app-permissions-v1`
virtual service dependency. The Agent package provides it; the Desktop package
requires it so independent publication cannot silently pair the new UI with
an old broker. Permission overrides stay in the existing root-owned approval
generation state and durable approval receipts, outside App data and signed
manifests. Until-revoked restoration does not extend ordinary execution-grant
lifetimes. Native activation requires the existing owner user-systemd/session
bus, never removing `NoNewPrivileges` from system services. The compiled
permission and fixed-launch clients use the packaged `/usr/local/bin/yu`
explicitly.

Native Capture is composed under `build/native-apps/yuos-screenshot` with
its original independent portal-client graph. The desktop package retains
`/usr/bin/yuos-screenshot`, its descriptor, desktop entry and all icons.
It depends on Agent's `yuos-capture-v1`: non-interactive capture requires
separate screen and exact-directory write grants, not a worker session bus.
The shared interactive portal and installed screenshots/configuration remain
OS/user-owned. No Capture binary or native resources enter the headless Agent
payload, and normal signed package updates remain the only installed update path.

Media Player is composed at `build/native-apps/yuos-player` with its full
native source and original locked renderer. Desktop owns `/usr/bin/yuos-player`,
the `com.yuos.Player` resources/thumbnailer and the seven-tool descriptor;
Agent provides the required `yuos-media-player-v1` adapter. Observation and
control require separate exact grants and operate only this owner's installed
native Player. There is no worker bus or second playback state. Replace the
signed manifest and matching packages together; binary-only hot-swap is refused.
No Player binary/resources or test-fixture executable enter the headless payload.

Notifications is composed at `build/native-apps/yuos-notifications`, including
the full original daemon, config/util crates and standalone default/optional
graph. Desktop owns `/usr/bin/yuos-notifications` and its MCP descriptor;
its panel/applets retain their existing links to the component's private
config/util sources. Those inputs are still composed with the whole native
component, but are no longer declared `native_libraries` exports; the source
stager does not invent exports to preserve these legacy links.
Agent provides `yuos-notifications-v1`, preserving authoritative SQLite,
owner/source validation, DND/preferences, audit and delivery leases/retries.
MCP 0.2 uses durable strings instead of desktop integer IDs and explicitly
rejects icon paths/URLs; popup timeout/transient metadata does not bypass
durability. Update the signed desktop payload and compatible Agent together,
then restart the desktop; binary-only hot-swap is refused. No fixture binary,
new user-data store or legacy `notify` JSON import enters either payload.
The complete `notify` Python facade now comes from the same product revision,
but `/usr/lib/yuos/apps/notify` belongs only to Agent. Its separate send/list
grants address `app:notify` through the OS service and installed Python SDK.
There is no dependency on calling the native App, no new storage directory,
and no historical-data import. See [the explicit compatibility decision](../docs/updating.md#legacy-notify-service-transition).

It also creates the empty root-owned `/usr/lib/yuos/extensions` registry.
Executable Agent extension packages placed there remain inactive until their
signed id is selected in user configuration; see
[`docs/extension-provenance.md`](../docs/extension-provenance.md) and
[`docs/extension-abi.md`](../docs/extension-abi.md).
Fresh installs create `yuos-extension` at GID `60999`; safe upgrades may retain
the prior package's arbitrary sysusers GID only after proving it has no
unrelated ownership, membership, user, or process semantics. Supervised
workers keep the task uid, while hosted extensions use an exclusive
package-created locked account from `yuos-ext-00..63` (`61000..61063`) plus
that primary gid. This blocks process injection
into the task owner or another extension domain. `yuosd.service` also
delegates its cgroup-v2 subtree and pins `KillMode=control-group`; dynamic
extension execution fails closed unless per-task CPU, memory, pids, and
`cgroup.kill` containment plus private tmpfs mounts can be verified. Cleanup
failures retain a durable per-uid quarantine record until restart recovery
proves process, mount, task-state, and routed-ACL residue is gone.
`preinst` stops `yuosd` for upgrades. Identity provisioning checks exact
name/UID/GID/NSS, shadow, systemd-homed, subordinate-ID and live-process
collisions. It does not crawl host filesystem trees or enumerate mounts:
WSL, container, network and removable mount topologies are not
package-installation prerequisites. Numeric identity is not filesystem
authority; extension access remains governed by the worker sandbox and
capability-bound mounts.
Partial attempts are rolled back, and `postinst` writes the exact root-owned
runtime reservation manifest. Purge removes only
accounts recorded as package-created, still matching policy, and owning no
live process or runtime/quarantine state; preexisting correct accounts or
changed records are retained.
The systemd service runs with primary group `root`, so managed runtime/state
roots are `root:root`; `yuosd.sock` is independently assigned `root:sudo`
mode `0660`.
Legacy subordinate-GID validation covers the union of the fixed UID pool and
the exact retained GID, including values in `61064..61183`, with
overflow-safe endpoint, interior, and covering-range checks.
`yuos-base` adds only behavior
that intentionally turns a Debian-family rootfs into a Yu OS system.
When `yuos-base` is removed, its maintainer script first snapshots the
visible managed home, unmounts OverlayFS, and materializes that merged view in
the underlying home. A migration or unmount failure blocks package removal and
retains the overlay/recovery data; see
[`docs/updating.md`](../docs/updating.md#removing-the-yuos-integration-package).

## Authenticated desktop runtime

The unpublished authenticated desktop runtime adds the OS-only
`yuos-display-session-v3` interface, now provided by Desktop itself.
Desktop owns `/usr/lib/yuos/bin/yuos-display-host`,
`/usr/local/bin/yuos-display-session` and
`/usr/lib/<GNU-multiarch>/security/pam_yuos_display.so`; Framework retains
the common `/usr/local/bin/yuos-gui-runner` and broker authority. The executables install
as `0755`, PAM as `0644`, with Root ownership and protected ancestors. Desktop
owns the compositor/session and the greetd/PAM activation policy. Its bounded
`Breaks`/`Replaces` against older Framework versions transfers the activation
files without allowing an old Framework to remain their owner.
It packages the Quickshell greeter, first-run assets, and the fixed local
owner-creation helper. Only a fresh local desktop image enables that helper;
installing the package does not enable account creation on an existing system.

Build the PAM crate for GNU/glibc with `libpam0g-dev`; runtime requires
`libpam0g`. The Agent workflow builds that native library explicitly, separately
from musl core binaries. Neither the interface nor package installation grants
an App GUI resources. Coordinate the package set and
[logout/re-login](../docs/updating.md#root-managed-desktop-session-lifetime);
the private fixture does not establish a full Debian transaction or image
acceptance. No release or version change is implied by this source wiring.

### File-manager desktop intents

Agent provides `yuos-file-manager-v1 (= 1)` and installs the unprivileged
`/usr/lib/yuos/bin/yuos-file-manager` (`0755`). Desktop requires that public OS
interface. The authenticated `yuos-display-session --desktop` starts the
helper directly and checks its retirement at logout. It does not depend on
XDG autostart or start under the user's systemd manager.
Agent-only Ubuntu/WSL installs no activation file, user service, autostart or
GNOME/Nautilus override and never starts or claims this desktop interface.

The helper owns `org.freedesktop.FileManager1` at
`/org/freedesktop/FileManager1` without replacing or queuing behind another
owner. `ShowFolders`, `ShowItems` and `ShowItemProperties` accept URI arrays
and StartupID. Each authenticates `header.sender()` with the bus daemon's
`GetConnectionUnixUser` and requires the helper's kernel-derived non-root UID.
The three methods forward the literal URIs through only
`/usr/local/bin/yu app <configured-id> --gui [URIs...]`; they do not supply
method-specific executable flags. StartupID retains the existing ignored
presentation semantics. No shell, legacy executable, owner/session/socket
selector or new installed App identity is involved.

`--app <canonical-id>` selects the OS routing preference, defaulting to
`yuos-files`, not an exclusive App entitlement. CLI management namespaces
cannot be targets. Normal Root admission still
verifies that target's signed GUI, actual ancestry and delegation, owner,
PAM/kernel login, protected review, capabilities, sandbox and managed lifetime.
The helper starts with a cleared environment and forwards only an explicit
allowlist of owner and presentation settings, without runtime authority or overrides.
Apps still have no raw user bus, FileManager1 bridge or weakened IPC sandbox.

Each request permits at most 128 URLs, 4096 UTF-8 bytes per URL and 64 KiB of
JSON-encoded GUI arguments; URLs and the bounded StartupID reject controls.
Eight pending/running launcher children retain capacity through `wait`.
Shutdown cancels queued intents and kills/waits owned CLI children; parent
session death signals the facade, and facade death also kills those CLIs.
Root, not the facade, owns actual GUI retirement.
No intent is automatically retried. Diagnostics report only launcher status,
never URIs, StartupIDs, credentials or captured App output.

A successful D-Bus method means **intent accepted**, not GUI started or
completed. The ordinary `yu --gui` child awaits Root's real checked outcome;
process creation alone is not that evidence. The private core bin tests use
their own bus and an explicit test-only fake executable, never installed
`yu`, a live GUI, real PAM, accounts or clipboard. Run on Linux:

```bash
cargo test -p yu --bin yuos-file-manager -- --test-threads=1
```

Real authenticated GUI acceptance with the installed Files App is a separate
check.
The existing GUI CLI audit in `core/src/router.rs::launch_app_gui` still passes
raw GUI arguments to `audit::log_entry`; its parent-owned privacy projection
must be corrected before this transport is installed. Discarding child output
does not sanitize that durable log, and the facade does not bypass OS auditing.
This source wiring changes no release, App pin, security floor or update gate.

## Extension trust roots

`yuos-agent` creates two root-owned publisher trust roots:

| Path | Mode | Purpose |
|---|---|---|
| `/usr/lib/yuos/trust/publishers.d/` | `0755`, files `0644` | Vendor keys shipped by the package |
| `/etc/yuos/trust/publishers.d/` | `0755`, empty | Operator-managed keys; never shipped |
| `/etc/yuos/trust/state.json` | `0644` | Combined generation recorded during Agent package configuration |

Content for the vendor root comes from
`packaging/deb/yuos-framework/trust/publishers.d/`. The build fails if a
file there contains a `private_key` field, so signing keys can never be
shipped by accident. Both roots — and every ancestor up to `/` — must be
root-owned, non-symlink and free of group/world write bits; the loader
refuses a root that fails those checks and reports it as a diagnostic.

Apps and skills installed under `/usr/lib/yuos` inherit package-manager
(vendor) trust: their content digest is pinned on first use, and a
later change rotates the pin with a `provenance.vendor_pin_rotated`
audit record. Everything a user installs needs a publisher signature.
See [`../docs/extension-provenance.md`](../docs/extension-provenance.md).

## Update downgrade protection

A repository signature proves who published an artifact, not that the artifact
is current. Every package therefore also carries release-security metadata that
lets an installed system refuse a *superseded* release even though it is still
validly signed.

`packaging/release-security/policy.json` is the source of truth for the security
epoch, the ABI generation, the protocol epochs, the minimum mutually compatible
versions, and the components whose content is tracked. `core/src/update/`
mirrors those constants and a unit test fails if the two disagree.

At package build time:

| Artifact | Path in the package |
|---|---|
| Canonical release manifest | `/usr/lib/yuos/release-security/<package>/manifest.json` |
| Detached signature | `/usr/lib/yuos/release-security/<package>/manifest.json.asc` |
| Verifier used by maintainer scripts | `/usr/lib/yuos/bin/yuos-security-floor` |
| APT pre-install hook (single executable token) | `/usr/lib/yuos/apt/security-floor-hook` |
| APT hook configuration (conffile) | `/etc/apt/apt.conf.d/50yuos-security-floor` |

Each package owns its **own** manifest subdirectory. Two packages must never
own the same regular file: dpkg would let whichever unpacked last decide what
the others' maintainer scripts read.

The manifest is generated by `release-security/make-manifest.py` and embedded
verbatim into the shared `preinst` by `release-security/render-preinst.sh`,
because a `preinst` runs before any of its own package's files exist. The
control file also exposes `XB-YuOS-Security-Epoch`, `XB-YuOS-Abi` and
`Provides: yuos-abi-<N>`, so the merge job and APT's own solver can see the
epoch and ABI generation without unpacking anything.

Signing happens during the package build, since the manifest travels inside the
`.deb`. Set `YUOS_RELEASE_SECURITY_KEY_ID` (or `GPG_KEY_ID`) with the secret
key available; the publication workflows import
`YUOS_APT_SIGNING_PRIVATE_KEY` for exactly this.

`release-security/sign-manifest.sh` makes that decision for both package
builds, and it fails closed. Requesting *no* key is an explicitly announced
unsigned local build: it still produces a manifest, an installed system never
treats an unsigned one as verified, and `verify-release-security.sh` refuses to
publish it. Requesting a key that cannot be used — missing secret key, failed
signing, or a signature that does not verify — is a hard error that removes the
partial manifest, because clearing the key id and continuing would emit an
unsigned artifact under a name a publication workflow is about to upload.

Each publication workflow exports the public half of exactly the key it
imported and runs `release-security/verify-package-manifest.sh` with
`--require-signature --keyring <that key>` before uploading the artifact, so an
unsigned or foreign-signed package cannot reach the repository.

The installed-system behaviour, the recovery workflow and the threat boundary
are documented in [`../docs/updating.md`](../docs/updating.md#downgrade-protection).

## Build

The .debs are built **from already-compiled binaries** — `dpkg-deb --build`
just assembles staging trees. CI builds `yu` and the separate native
helpers first. Helium comes from its signed upstream APT channel; the OS
and Browser App do not redistribute the upstream binary.

Standalone builds without a frozen release version still use
`<epoch>:<semver>+git<commit-count>.g<sha>`. Pull-request artifacts use a
lower-sorting `~pr...` suffix. Local dirty trees must set
`YUOS_PACKAGE_VERSION` explicitly to avoid reusing a stale package filename.

```bash
# Build binaries for the host architecture (amd64 shown here).
cargo build --release -p yu --target x86_64-unknown-linux-musl

# Build only the reusable Agent
python3 scripts/app_packages.py prepare --variant agent --architecture amd64
./packaging/deb/build-debs.sh agent
# -> build/debs/yuos-agent_<version>_amd64.deb

# Build only the architecture-independent Yu OS integration
./packaging/deb/build-debs.sh base
# -> build/debs/yuos-base_<version>_all.deb

# Rootfs composition can still build Agent + Base together:
./packaging/deb/build-debs.sh all

# The desktop rootfs feature builds Desktop independently:
# -> build/debs/yuos-desktop_<version>_amd64.deb

# Assemble the signed APT repository
GPG_KEY_ID=<signing-key-fingerprint> ./packaging/apt-repo/build-repo.sh
# -> build/apt-repo/dists/trixie/main/binary-amd64/Packages.gz
# -> build/apt-repo/dists/trixie/main/binary-arm64/Packages.gz
# -> build/apt-repo/pool/main/c/yuos-{agent,base,desktop}/*.deb
```

Build from a Linux-filesystem checkout. Windows-mounted WSL directories may
report mode `0777`, which cannot preserve Debian control permissions or native
source modes; they are not supported native build/staging roots.

The terminal renderer is part of the musl-built `yu` binary. Packaging has no
separate TUI source acquisition, executable, runtime dependency or update
channel.

## Independent publication

Before a signed release, add the existing OS archive's armored GPG private key
and passphrase to the repository Actions secrets `YUOS_APT_SIGNING_PRIVATE_KEY`
and `YUOS_APT_SIGNING_PASSPHRASE`. Reuse the trusted archive key; these settings
do not rotate it. The bundled Shell uses the signed OS release manifest, not
an App publisher signing key.

Run **Release Yu OS** (`release.yml`) on `main` to publish `yuos-agent`,
`yuos-base` and `yuos-desktop` together. After the shared tests, CI builds Agent
and Desktop for amd64 and arm64 and one architecture-independent Base package.
It publishes those updates to the signed APT source, not a GitHub Release or
an installer, Docker or WSL download.

Website changes use [Publish Website](../web/MODULE.md#publication) instead.
Both workflows keep the other publisher's live files on the shared Pages
site, so neither one updates the other by accident.

Each run freezes one version for all OS packages and architectures,
for example `1:0.1.0+r20261121.01`. The date is the UTC dispatch date. Each new
dispatch reserves the next daily number (`.01`, `.02`, …), even if it fails;
rerunning the same workflow run reuses its number. The `+r`
suffix sorts after the former `+git` versions at the same base version and
Debian epoch. Standalone App versions are independent.

The workflow freezes the authenticated App APT package closure for both
architectures and one App main commit for the shared test fixtures. The
Desktop package builds its Shell from [`desktop/desktop-shell/`](../desktop/desktop-shell/)
on Debian 13 and binds its complete inventory to the signed OS release
manifest. Package checks reverify official App APT evidence and reject
ordinary App payloads or libraries inside the OS packages before upload.

One publisher gathers the packages from this run, preserves the published
website, and compares each package and architecture against the authenticated current
repository. Only a strictly newer package version replaces
the existing candidate; equal or older artifacts are discarded before the
indexes are regenerated, signed, and deployed to Pages. A build that carries a
*lower security epoch* is refused outright, even when its Debian version sorts
higher. A non-cancelling release queue serializes publication runs; architecture
and component builds within a run remain parallel.

Before the indexes are signed, `apt-repo/verify-release-security.sh` checks the
whole pool: every Yu OS package must carry a canonical release manifest that
describes exactly that package, version and architecture, signed by the key the
repository publishes; the set must be mutually compatible; and nothing may
regress the epoch, the version, or the bytes of a version already published.
Protocol generations are compared against the maximum across the candidate
pool and authenticated previous package manifests. A newer package version
cannot lower that floor. Publishing the OS packages together ensures that
compatible protocol changes are available in the same update.

Publication is anchored to a **signed baseline marker**. Once a repository has
published `dists/<suite>/release-security/baseline.json` and advertised
`YuOS-Release-Security-Baseline: 1` in its signed `Release`, every later
publication must retrieve and verify that marker and every published
per-package manifest. A `curl` failure, a non-200 status, a missing manifest or
a signature failure is fatal — never "there is no repository yet". Establishing
the baseline for a repository that predates downgrade protection is a
deliberate, one-time migration: dispatch `release.yml` with
`release_security_bootstrap` enabled. It is rejected once the marker
exists, and no ordinary build can set it.

The marker is never advertised without the artifact behind it.
`verify-release-security.sh` writes a structured status describing what it
actually produced, and `build-repo.sh` emits
`YuOS-Release-Security-Baseline: 1` only when that status says a signed
baseline was written and verified. A pool that still carries no
release-security metadata publishes honestly *without* the field, and only
under the explicit migration input — so the repository can never end up in a
signed state that claims a guarantee no artifact backs.

The published `Release` intentionally omits `Valid-Until`, so an infrequently
updated repository needs no scheduled re-signing. It advertises
`Acquire-By-Hash`, and indexes are mirrored under `by-hash/SHA256/` to retrieve
the exact index named by a signed snapshot. `Release` also lists
the SHA-256 of every `release-security/` file, which binds that metadata to the
snapshot it was published with: the next publication cross-checks what it
downloads against the signed index, so an origin cannot pair a current index
with an older, separately signed manifest.

Before trusting the current `InRelease`, the publisher verifies its signature,
refuses an index dated in the future or past any declared `Valid-Until`, and fetches
everything with cache-busting, no-cache requests. An attacker who controls the
whole origin can indefinitely replay a consistent, correctly signed
non-expiring index. This maintenance tradeoff is documented in
`docs/updating.md`: the per-machine floor prevents observed-state regression,
not withholding an update the machine has never seen. Indexes have no maximum
age; signing keys and package release-security manifests retain their
independent validity rules.

The signing passphrase is never placed on a command line. Every signing path
goes through `release-security/gpg-sign.sh`, which hands it to `gpg` on a pipe
under `--passphrase-fd 0`, so it cannot be read out of `/proc` by another local
process.

Artifacts are downloaded from the same workflow run, never selected from an
older successful run. The one-time bootstrap remains an explicit package
publication input. A missing repository is treated automatically as first publication.
Desktop publication uses `ubuntu-24.04` and `ubuntu-24.04-arm`.
The workflow removes unused Android, .NET and GHC toolchains only on these
disposable hosted runners before the existing 30 GB free-space preflight.
Never apply this CI-only cleanup to a developer host.

## Apt repo URL

CI publishes the repo to GitHub Pages. The default URL hard-coded in the
`apt-source` rootfs feature is `https://xiaoyu-work.github.io/Yu-OS/apt`.

End-user setup on a non-Yu OS-OS Debian/Ubuntu machine:

```bash
curl -fsSL https://xiaoyu-work.github.io/Yu-OS/apt/yuos-archive-keyring.gpg \
  | sudo tee /usr/share/keyrings/yuos-archive-keyring.gpg >/dev/null
echo "deb [signed-by=/usr/share/keyrings/yuos-archive-keyring.gpg check-valid-until=yes allow-insecure=no allow-weak=no allow-downgrade-to-insecure=no by-hash=yes] https://xiaoyu-work.github.io/Yu-OS/apt trixie main" \
  | sudo tee /etc/apt/sources.list.d/yuos.list
sudo apt update
sudo apt install yuos-agent
```

That one package installs and enables `yuosd.service`. It does not install
Yu OS home overlays, boot policy, or desktop integration. To turn a composed
rootfs into Yu OS, install `yuos-base`; its runtime dependency pulls in
`yuos-agent`.

Repository builds require `GPG_KEY_ID` and refuse to emit unsigned metadata.
GitHub Actions imports the private key from the
`YUOS_APT_SIGNING_PRIVATE_KEY` secret; the corresponding public key is
embedded in Yu OS images and published beside the repository.
Local rootfs builds should set `YUOS_APT_PUBLIC_KEY_FILE` to a trusted
binary export of that public key. Download fallback is available only when
`YUOS_APT_PUBLIC_KEY_FINGERPRINT` is supplied explicitly.

The release workflow requires `YUOS_APT_SIGNING_PRIVATE_KEY` and cannot publish
without it. A local image using `apt-source` must use the trusted archive key.

OAuth client registration and end-user authorization are runtime concerns.
Agent packages and publication workflows never accept or embed Google or
Microsoft client identities. Apps or users configure provider clients through
the Yu OS credential store or runtime environment before starting OAuth
login.
## Nearby transport package boundary

Agent builds [`yuos-nearby`](../crates/yuos-nearby/MODULE.md) through its own
manifest and lock with `--locked`, then installs the two fixed binaries,
Root-only D-Bus policy, D-Bus activation service, NetworkManager device section
and awdl0 link policy. `yuos-nearby-v1` is a service-presence contract, not
hardware certification. Desktop depends on it for its sharing center.

The radio alone receives raw/network-admin privileges; `yuosd.service` is not
broadened. The unsigned/active-user upstream radio policy is not installed.
The required optional physical-radio tools remain explicit for headless users,
without automatically replacing their network manager. Rootfs profiles and
targets consume this package rather than duplicating its payload.

The limited MIT lease-service fork and notices are described in
[`../crates/yuos-nearby/PROVENANCE.md`](../crates/yuos-nearby/PROVENANCE.md).
[`docs/updating.md`](../docs/updating.md#nearby-sharing-updates) covers checked
retirement and interrupted-window behavior.
