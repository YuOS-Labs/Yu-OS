# Agent Web App Store

`yu agent serve --open` provides **App Store** and **Apps** navigation on the
existing authenticated Agent Web UI. It does not use the static marketing
desktop. Ordinary App controls use `yuosd` App services without creating an
Agent task or contacting a model.

The Agent Web UI and the App pages in it follow the system language, English or
Simplified Chinese, and have no language setting of their own. Reload the page
after a change.

Only released Yu OS Apps with authenticated Web interfaces are offered there.
The Linux package browser and native application launcher belong to the
desktop and are not Web Store entries, even if older releases shipped Web
helpers for them. Use the [desktop App Store](updating.md#desktop-app-store)
for native and Linux software. A Yu OS App with its own Web interface can
appear in both stores. Removing a listing neither uninstalls it nor revokes
its existing Agent tools.

The signed release catalog can also contain APT-bound native Apps. Those
records omit `web_ui` and remain available to the desktop App Store; the Agent
Web Store accepts the catalog but never lists or installs those entries.

The Store reads the separately signed, freshness-bounded
`https://yuos-labs.github.io/yuos-app/store/index.json` catalog. Artifact
names bind SHA256 and downloads stay on the declared official HTTPS release
hosts. The compiled archive key authenticates catalog metadata; each extracted
App also passes the ordinary Ed25519 provenance, complete-tree, lint and
package-relative entry checks. Catalog availability, architecture, dependency
availability, installation review and runtime capability authority are
separate facts.

Installation is prepared in OS-owned bounded staging and disclosed through
the shared protected App-review contract. The existing owner-bound polkit
dialog confirms each App's exact displayed revision, transported losslessly
as a decimal string for both individual and bundled reviews. Official delivery
uses the signed APT transaction service and requires separate confirmation for
every App in its authenticated dependency plan.
It changes no owner/App data partition and grants no capability or AI consent.
Pending operations remain inspectable after navigation; ambiguous publication
is never automatically retried.

Product interfaces and a signed `web-ui.json` descriptor belong to the App
release, not the OS frontend. The Host authenticates each served resource and
isolates scripts without same-origin privilege. Its view nonce binds the App,
owner, browser session and package. Messages can call only that App's declared
MCP tools; the existing service manager owns lifetime, scope checks, provenance,
revocation and audit. Updating a package invalidates the old view. App code
cannot obtain the Agent Web token, submit a task, call another App or confirm
its own permissions through the browser transport.

An App ships the [translations of its page](app-development.md#translating-your-app)
in `web/locales/<language>.json` and the Host picks the language: the system
language if the signed package has that file, otherwise English. The Host hands
`language` and `strings` to the page in its `init` message, and an invalid file
is an error rather than a silent switch to English.

Ubuntu and WSL2 users can use the same `yuos-core` runtime without
`yuos-base`, COSMIC or a full OS image. Required OS services, libraries,
hardware, account setup and exact permissions still apply.

This source feature does not publish Apps, adopt a platform pin or clear the
App repository's integration/publication gate. Before the owner approves a
release, a missing official Store index remains an explicit unavailable state;
there is no runtime Git checkout, bundled-source download fallback or unsigned
catalog override. Existing signed installed Apps remain usable offline.
