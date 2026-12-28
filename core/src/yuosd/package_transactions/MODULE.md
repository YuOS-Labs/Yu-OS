# Retained Package Transactions

This module coordinates generic Critical `sys.package` payload effects. It
does not provide another installer, App entitlement, trust root or SDK.
The Store's exact archive inspector, authenticated APT-source classifier,
publisher verifier, protected delivery reviews, tracked APT child and
pre-dpkg helper remain the Debian delivery boundary. Flatpak uses libflatpak
for deployments into configured user or system installations and never
enters the Debian dispatch path.

## Contract

- `packages::{install,control,restore}` accept payload work only after the
  authenticated peer owner and live session authorize the exact package
  capability. Upgrade-all requires wildcard authority; an install batch
  spends all exact named requirements together, once.
- A standard account installs and updates Apps (App packages and Flatpaks) on
  its own. Any other package change, including a rollback, first asks for an
  administrator's password on its desktop.
- Removing an App never removes anything else: one that another installed
  package needs, such as the desktop, stays.
- A retained `ensure-packages` intent uses that same one exact authorization.
  Its Root-owned preflight separates already-present targets from missing
  targets under the APT plan's installed-state digest. Only missing explicit
  targets reach install simulation/download/dispatch; existing dependencies
  retain ordinary resolver behavior. The frozen partition appears in plan
  status. Acceptance, including an eventual no-op, remains asynchronous and
  never substitutes package authority for a general metadata-read grant.
- Acceptance saves an owner/session/grant/invocation-bound Root record before
  starting an independent Root controller. `accepted` is not `applied`.
  The original ordinary/GUI provider and outer MCP call do not wait for the
  controller that may retire them; the caller can lose its receipt in transit.
  Package providers use the ordinary App proxy, and the proxy authenticates
  Root at the protected relay exchange. Owner status/recovery queries always
  authenticate Root directly; a proxy receipt is not completion evidence. A cached exact
  invocation acknowledges its protected receipt without issuing another
  authorization proof or spending another use.
  Payload requests require a canonical invocation ID; the client creates it
  before dispatch. Missing IDs never fall back to an operation hash that
  could confuse a later independent action with an earlier receipt.
- Root package publication is serialized separately from APT provider work.
  The generic controller holds neither the APT mutex nor the dpkg database
  lock while waiting for App providers.
  Metadata providers already queued on that mutex can therefore drain.
  Directory publication and official Store publication share the publication
  reservation; database ownership is checked again after retirement.
- Catalog verification has its own private mutex inside `catalog()`.
  `package_catalog()` takes neither the Store serializer nor an APT lock.
  Catalog metadata/network I/O never enters APT, avoiding the Store
  serializer/publication/APT lock-order inversion.
- A concrete resolver plan binds versions, architectures, archives and
  removals. Official App-channel bytes require the existing signed inventory
  and every contained App's protected delivery record. General package
  permission never substitutes for App delivery confirmation.
- Plans changing the package that owns the active controller executable are
  refused before payload dispatch. Stopping `yuosd` would kill its APT child;
  self-controller mutation needs an independently retained OS updater, not
  App-stop consent or an inferred completion after restart.
- Before payload effects, Root derives the concrete App-payload/package
  dependency impact and retires only that closure, across owners. The caller
  is included only when affected. Every other App keeps running, whatever the
  package's install scripts or shared files are: a running program keeps the
  files it opened. Missing managers or unchecked legacy custody cannot
  authorize dpkg.
- An App that a request stops or changes cannot start until that request ends.
  However it ends, the App can start again and later requests are accepted.
  The publication reservation runs one request's effects at a time.
- The newest 200 settled requests by acceptance time stay listed. Running and
  unsettled requests stay listed without counting toward that limit. The list
  can grow between maintenance rounds. Downloads are deleted when a request ends.
- The tracked Root helper checks APT v3 install/configure/removal actions,
  exact archive bytes, fresh authenticated sources, current App-channel
  inventory and one-use App delivery confirmations before dpkg.
- Root saves each mutation child's PID/start identity and normal-exit status.
  Only exit zero is successful completion. Timeout, failed or signal termination,
  missing completion or registry
  absence is not success. Installed package versions alone cannot replace
  child-completion evidence.
- Completion verifies the complete package/hold outcome, installed App
  signatures and the pre-dispatch App inventory. Unexpected App publication,
  removal or quarantine changes remain indeterminate.
- A GUI Flatpak install or update retains the exact remote, app ref, current
  commit and resolved deployment graph in its Critical review. The execution
  provider compares that graph before libflatpak starts deployments and
  refuses unrelated apps, removals, rebases and new remotes. A refusal before
  dispatch allows a new reviewed intent. After dispatch, success requires a
  tracked normal exit and matching installed commits as seen by the requesting
  user. The system Flatpak helper uses the standard shared-installation umask
  without changing the daemon's private-state umask. Recovery only verifies
  retained evidence; it does not replay or roll back a deployment.

`system.package.status` and `system.package.recover` derive the owner from the
authenticated peer, not request selectors. They expose only that owner's
records. Request/invocation IDs correlate records; they confer no authority.
`yu package-transactions [id]`, `--invocation <id>` and `--recover <id>` work
outside an affected App and do not require an Agent UI or model.

Recovery checks outcomes without rerunning APT. It cannot clear missing child
completion or interrupted checked cleanup merely because processes or local
registry rows disappeared. Such records keep their unknown outcome and hold
nothing back. A stop before any cleanup/dispatch can be reported as not-applied
from the durable phase evidence.

### Snapshot publication and removal

Root checks explicit removal targets against the built-in package list before
choosing snapshot or APT removal. Snapshot downloads and validation stay in
planning. After retirement, the first writer saves Dispatching before changing
permissions or files. An interrupted batch then stays indeterminate without
replay or rollback. The owner can refresh the list and try a new request.

For a Debian package with snapshot launchers, Root records their identities
in memory under the publication lock. Only verified APT success permits
cleanup. It checks dpkg ownership again, removes the receipt last and reports
changed files or cleanup failures in completion without reversing the verified
package result. Recovery has no cleanup list and never regenerates one.

### Component expectations

A plan that installs, upgrades or reinstalls `yuos-core`, `yuos-base`,
`yuos-desktop` or `yuos-desktop-ubuntu` also updates the component record in
`/var/lib/yuos/lifecycle`:

- Under the publication, APT and dpkg locks, `execute` saves the request with
  its App baseline, checks the plan a last time, records the components as
  expected and only then saves `Dispatching`. If any step fails, APT is not
  started. Other plans never read or write the component record.
- After the child, hook receipt and outcome checks pass, the component entry is
  finished with its protection kept. If that fails, the request becomes
  `Indeterminate`, not `Applied`.
- Recovery decides from the request re-read under the locks and finishes only the
  entry with the same request ID, at most once. It restores the earlier marks
  only if the saved phase proves that APT was never started. After a dispatch it
  first repeats the full completion check and always keeps the protection.
- A request that failed before dispatch is `NotApplied`, but its component entry
  can still be unfinished. Recovering that request finishes it and removes the
  App baseline from its saved plan, which marks it as settled.
- Recovery saves a request as settled or `Applied` only after the component
  record is durable. If the entry is already gone, it still syncs the component
  directory first, because an earlier save can be visible but not yet durable. If
  that sync fails, the request stays as it was and can be recovered again.
- History pruning runs independently of acceptance on the Root system service,
  first after ten minutes and then about every ten minutes. It skips busy rounds
  and excludes recovery while it runs. New package requests that need admission
  are refused immediately with the same retry-later response as during a
  component check. Flatpak requests do not need admission.
  Only `Applied` or `NotApplied` requests
  with no cleanup in flight and no possible unfinished component entry count
  as settled. Maintenance rechecks each candidate from its saved request file
  before deletion without reading the component record.

### Retiring a component

After the packages of a component are removed, its protection stays until an
administrator ends it with `yu lifecycle retire-component <core|base|desktop>`.
The command sends one `system.component.retire` request to the Root broker. It
only marks the component as retired: it removes no package or file. A valid
saved record keeps the entries of the other components exactly as they were,
including unfinished transactions; the background check updates those. If the
record is new or damaged, the complete result of the check is saved instead.

- The route accepts a direct local peer. Requests from an App, including an
  official one, or through a delegated host are refused before the confirmation,
  the locks and any read. The peer uid proves an account, not a program or a
  person.
- `administrator::authorize` with `Change::Software` then decides once, as for a
  hold: a standard account needs an administrator's password, while Root, an
  administrator account and an installation without desktop accounts are not
  asked again.
- The publication, APT and dpkg locks are taken without waiting and held while
  the state is read, checked and saved. A component that is present,
  half-installed, in an unfinished transaction or never installed is refused.
- Success returns `component` and `retired`. A refused confirmation is
  `not_authorized`. A lock that cannot be held or a state that cannot be read is
  `unavailable`, and a component that does not qualify is `execution_failed`;
  none of these saved anything.
- `indeterminate` means that saving failed, possibly after the new record was
  written. The same applies when the client loses the connection after sending.
  Do not repeat the command blindly: the component may already be retired.
  The message is fixed, also when the journal cannot record the unknown result;
  the operation ID and storage errors are not returned.

Remaining limits: a dispatched request without complete child, hook and outcome
evidence stays unknown and listed. Its components stay expected, and its entry
refuses later installations of the same components, until a checked way to
resolve it exists.
If the component record is not ready, recovery of a request that needs it fails
and changes nothing; the check at service start rebuilds the record. Store,
Flatpak and App snapshot installs do not use this record, and complete plan
checking is not part of it.

Index update and hold/unhold remain synchronous metadata operations. A
payload-capable inverse always uses this controller, even when its concrete
plan needs only hold metadata. Session rollback stops at an accepted inverse,
keeps its uncertain marker and records it as rolled back only after an
authenticated Root completion; later inverses cannot overtake it.

## Source integration and checks

Native package GUIs propose exact actions through the Root-held private
`gui.package.intent` endpoint. Public/ordinary/MCP dispatch is refused.
Root binds the signed selected GUI, live process, owner/session, canonical
action/targets and invocation; a manifest is eligibility, not consent.
Protected Critical decisions are consumed as one exact set for one retained
controller acceptance, without widening the GUI grant or borrowing App-delivery
reviews. Review-only resumption cannot spend decisions or replay effects.
Read-only recovery is retained before responding so it cannot wait on
publication while its own GUI provider blocks checked retirement.
Per-window quotas and private review identities survive partial creation;
all decisions carry the exact operation digest. After-death retirement fences
creation, retires decisions outside the proposal lock and retains custody on
unconfirmed cleanup. Exact install/remove/purge/only-upgrade batches reuse the
existing APT plan, signature, quarantine, impact, child and outcome gates.

In an authorized owner's authenticated Yu OS Store window, **Install** or
**Update** of an exact official release is the install confirmation. Root
accepts it for that operation only. It checks the complete resolver plan, signed
catalog, archives and publishers before recording delivery confirmations.
The click permits no removals or downgrades and creates no standing permissions.

The common retained-binding inventory and initialized custody managers are
mandatory.

Focused existing Rust coverage is selected with:

```text
cargo test -p yu --lib -- yuosd::packages:: session::rollback::tests:: --test-threads=1
```

Existing metadata and `pkg` Python tests use synthetic public fixtures.
Syntax/metadata checks and these Python tests are not proof of actual Root
APT, ordinary/GUI/MCP self-retirement or installed-system acceptance. Linux
native/process fixtures remain required before publication.
