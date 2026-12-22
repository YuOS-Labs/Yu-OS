# Workflows Module

## Purpose

`.github/workflows/` defines the pull-request test pipeline plus manually
dispatched and reusable test/publication pipelines.

## Responsibilities

- Run core/browser/Python validation, including resolved App-main source staging and
  preservation of the package-owned runtime during rootfs registration.
- Fetch current App main and prepare an immutable snapshot before cross-repository Rust tests,
  retaining real App/broker coverage without a second local implementation.
- Run OS SDK/runtime and pinned staging/MCP fixtures, not the removed
  OS `apps/` tests. Process fixtures receive the required
  `python3-idna` runtime dependency and OpenSSL for private HTTPS certificates.
- Exercise the public App data codec/client, independent OS provider library and
  executable, exact export/ELF guards, and private real-kernel fixtures whose
  clients remain non-Root. No GUI/Clipboard admission or release gate is relaxed.
- Build the internal display control/PAM crates with `libpam0g-dev`, and run
  the actual Root-authenticated GUI/session fixture with a private `dbus-daemon`.
  Private namespace cases cover startup-failure exit and deferred retirement
  reclamation as well as normal lifecycle. Desktop staging builds and packages
  the PAM library for GNU/glibc; Framework/Agent packaging does not require PAM
  build inputs. Agent packaging scans its own native GUI runtime dependencies.
- Keep actual Editor, Files and Terminal native acceptance visible as separate
  display-matrix modes. Terminal uses the original published-platform build,
  empty GUI authority and the common Host's existing private PTY/sandbox;
  unsupported default-shell resources are failures, not injected privileges.
- Keep Settings startup visible as its own native display-matrix mode, using
  original resources and public XKB data with empty mandatory capabilities
  and every optional right ungranted. This is not system-settings mutation or
  hardware acceptance.
- Run egress retirement cases against private listener queues and stalled DNS,
  with synthetic NSS configuration confined to a private mount/network namespace.
  Real lookup children must be reaped before the retirement acknowledgement.
- Exercise App-service data views with real sandboxed MCP/SQLite writes across
  distinct execution UIDs and mount lifetimes, retaining owner file identity
  and refusing foreign roots, aliases, submounts and replaced bindings.
- Exercise task-host ordinary App registration and persistent SQLite writes
  through authenticated private broker messages, across Host namespace/UID
  replacement, without exposing caller-selected data roots.
- Exercise checked App-service retirement with a real Host/cgroup, retained
  mount failures, cancellation and owner/identity/capacity fencing; cleanup
  failure must not become a successful stop or replacement.
- Exercise ordinary App bind-gated startup with the real runner and sandbox,
  including refused/delayed binding, exact stdin limits, raw bytes and EOF.
- Exercise real staged Calendar MCP writes and public SDK reads through the
  owner-scoped broker and standalone reader, including live WAL visibility,
  wrong scopes, single-use grants and physical read-only mounts.
- Exercise the real OS capture helper as an unprivileged owner against a private
  portal, retaining Root dispatch authentication, bounded PNG and cancellation
  without an App executable or live display.
- Exercise the independent nearby transport's actual TLS loopback, private
  D-Bus lease/failed-retirement cases and Root-only temporary-file/sandbox
  boundaries without acquiring wireless hardware; see `scripts/ci/test-boundaries.sh nearby`.
- Build and verify Core, Base and Desktop packages for one signed APT release.
- Publish marketing website changes independently while preserving the signed
  OS APT files on the shared Pages site.

## Key Files

| Path | Role |
| --- | --- |
| `test.yml` | Pull-request, manual, and reusable test/clippy workflow |
| `release.yml` | Manual OS release on `main`; publishes the signed Core, Base and Desktop updates together |
| `publish-drivers.yml` | Manual N1x kernel and driver build; publishes the signed [`drivers-n1x` source](../../packaging/README.md#n1x-driver-source) on `main` |
| `publish-website.yml` | Automatic (`web/**` on `main`) and manual static website publication, independent of App and OS builds |
| `publish-sdk-release.yml` | GitHub SDK artifacts and synchronized language tags |
| `../actionlint.yaml` | Compatibility with GitHub's queued concurrency |
| `../../scripts/ci/` | Release planning, signing-key import, package checks and installed Agent/privileged test scripts |

`release.yml` freezes one
[date-based package version](../../packaging/README.md#independent-publication)
and one App-main snapshot for the whole run. It calls `test.yml` with that
snapshot before building the packages. Desktop builds the Shell from OS source
inside its rootfs build and checks the resulting signed tree inventory.
The pinned Qt build has its own Release cache, keyed by `qt.lock.json` and
`build-qt.py`, so Cargo or staging changes reuse it; the Qt builder keeps only
the installed prefix and sources.
Its package jobs use native GitHub-hosted
amd64/arm64 runners and remove only
unused Android, .NET and GHC toolchains from those disposable machines before
the existing disk-space preflight.

The Core matrix installs and reinstalls the exact `yuos-core`/`yuos-base` pair in one
APT transaction and verifies the installed floor before uploading the packages.
Before Core upload, the amd64 runner also installs the actual official
signed App Store KV/DB bundle for a fresh synthetic owner through protected
displayed-revision review, then runs the existing real product browser/MCP
driver against the installed Web server. This is public-origin delivery
acceptance, not a source-fixture or physical-device claim.
The publisher compares every package's declared protocols with both the new
pool and authenticated previous manifests before Pages deployment.

Release runs queue without cancelling one another. All packages are merged
with the authenticated existing pool and signed. Both workflows share the
`yuos-apt-pages` deployment lock, and each preserves the other publisher's
live files from its inventory. Website-only publication verifies the signed
APT inventory with the OS archive key and does not renew or sign any files.
See [Website publication](../../web/MODULE.md#publication) for first use.
Non-expiring indexes need no scheduled refresh. The OS release also
builds amd64 and arm64 WSL images from the same-run Core, Base and frozen App
packages and uploads them to the `wsl` GitHub prerelease, so the download links
stay fixed. It does not build installer or Docker images; `build-platform-iso.yml`
(manual) builds a platform installer ISO, such as `aarch64-n1x`, from the published
arm64 packages as a workflow artifact. For N1x it also takes the kernel and drivers
that `publish-drivers.yml` published last, so that workflow has to run first.

SDK publication uploads the language packages, source archive and checksums
to GitHub Releases. It does not publish App packages. `release.yml` consumes
the separately published signed App APT repository; it cannot create that index.

## Dependencies

Workflow commands call repository scripts that remain the implementation source
of truth. Long privileged test steps live in `scripts/ci/test-boundaries.sh`;
the workflow keeps their original names and order, and the packaging contract
checks both the invocation and the extracted implementation.
Secrets are referenced by name only. Package publication requires the
signing key and never produces an unsigned fallback. Trigger documentation
must match each `on:` block.

## Tests

Run `actionlint` when available, parse YAML, and run the exact changed shell
commands in the narrowest safe environment.
