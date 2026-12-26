# App lifecycle P0 baseline

Offline replay input for Yu-OS#84 and yuos-app#5: Settings lists Helium twice,
and APT's read-only simulation shows that removing `helium-bin` also removes
`yuos-desktop`. `p0_baseline.json` holds the two launchers and four removal cases.
`list_cases.json` covers application listings and `plan_cases.json` covers
transaction plans. Nothing here reads a
package database, runs `apt-get` or `dpkg`, or uninstalls anything.

## Pinned sources

- Yu-OS#84, Packages, P0: https://github.com/YuOS-Labs/Yu-OS/issues/84
- yuos-app#5, Settings duplicate row, P1: https://github.com/YuOS-Labs/yuos-app/issues/5
- Reported environment: `yuos-desktop 1:0.1.0+r20261225.02`, `helium-bin 0.23.4.1-1`.
  The UI reproduction used the Settings test build yuos-app `4768c8f`
  (`4768c8f6ebc2523014e8a99dca78c31651db6cd8`).
- Design reading baseline: Yu-OS `5be9c5ee3`
  (`5be9c5ee3a99cf70e9a4188f5b87f31c6c8b4284`, "agent: let every model see the
  screen") and yuos-app `c7e048d2`
  (`c7e048d296045e1dd39563419f15c0104c0285ad`, "Clipboard: everything that was
  copied, to be copied again").
- Upstream when this P0 work started: Yu-OS `5e607d5d3`
  (`5e607d5d38d9c1caf1c890460292994c7d656b2a`, "desktop: Input Method Settings
  opens Settings") and yuos-app `1e724fed`
  (`1e724feda346fcffaba46d783663a0466147dd8e`, "browser: rich replies in the side
  panel, like the Agent App").

Both issues link Yu-OS source at `6f9b4cb2`. The dependency line and the removal
guard named below read the same at `5be9c5ee3`.

## Two entries

Both launchers have the Desktop Entry ID `helium.desktop`. The `/usr/local` file
comes first: it is the Yu OS custom launcher, which takes precedence on the
reporting machine (yuos-app#5).

| Path | Owner | `Exec` |
| --- | --- | --- |
| `/usr/local/share/applications/helium.desktop` | `yuos-desktop` | `/usr/local/bin/yuos-open-browser %U` |
| `/usr/share/applications/helium.desktop` | `helium-bin` | `helium %U` |

- The custom launcher is `desktop/hyprland-yuos/session/helium.desktop` with
  `yuos-open-browser` beside it. `desktop/hyprland-yuos/stage-desktop.sh` installs
  both under `/usr/local`.
- Helium dependency: `packaging/deb/yuos-desktop/control` and
  `packaging/deb/yuos-desktop-ubuntu/control` declare `helium-bin (>= 0.22.1.1-1)`
  in `Depends`. On the reporting machine the plan for `helium-bin` therefore
  removes `yuos-desktop` as well.
- Entry versus management target: the entry is the row the list shows, and its
  owner `yuos-desktop` is the desktop package. The browser installation is
  `helium-bin`. `yuos-open-browser` starts a browser binary at run time
  (`/opt/helium/helium`, `/usr/bin/helium`, then the `yuos-browser` App); on the
  reporting machine that was the `helium-bin` browser (yuos-app#5). A Helium row
  must never pass `yuos-desktop` to uninstall (yuos-app#5), and `helium-bin` is
  not an ordinary removable App there either (Yu-OS#84).

## Cases

`expectedProtected` says whether removing `target` from this `installed` set is
expected to be refused as a protected component.

| Case | Kind | Target | Plan removes | Expected |
| --- | --- | --- | --- | --- |
| `desktop-direct` | reported-simulation | `yuos-desktop` | `yuos-desktop` | protected: the target is the desktop |
| `desktop-indirect` | reported-simulation | `helium-bin` | `helium-bin`, `yuos-app-browser`, `yuos-apps-agent`, `yuos-desktop` | protected: the plan removes the desktop |
| `independent` | synthetic | `fixture-editor` | `fixture-editor` | not protected; the unrelated desktop stays installed |
| `headless` | synthetic | `helium-bin` | `helium-bin` | not protected; only `yuos-core` and `helium-bin` installed |

A `reported-simulation` case transcribes the target and the removal set from the
issues' read-only `apt-get --simulate` table. A `synthetic` case is invented:
`independent` is a desktop machine plus one unrelated package, and `headless` has
`yuos-core` and `helium-bin` only, borrowing the reported `helium-bin` version.

The two protected cases need separate decisions. `desktop-indirect` and
`headless` share a target and differ only in the installed set and so in the
resolved plan: the same package name has to be judged from the plan, not from a
name list. `desktop-direct` has no collateral removal, so a plan check alone
cannot refuse it: the desktop itself has to be marked as protected (Yu-OS#84).

## Replay

Run these checks from the repository root on Linux or WSL.

```sh
node core/tests/fixtures/app_lifecycle/checks/p0-baseline.mjs
node core/tests/fixtures/app_lifecycle/checks/p0-list.mjs
node core/tests/fixtures/app_lifecycle/checks/p0-plans.mjs
python3 -B core/tests/fixtures/app_lifecycle/checks/p0-inventory.py
python3 -B -m unittest discover -s packaging/deb/tests -p test_helium_desktop.py -v
cargo test --locked -p yu --test app_lifecycle_fixtures -- --test-threads=1
cargo test --locked -p yu --lib -- p0_removal --test-threads=1
```

The scripts validate the offline cases and synthetic inventory. The Rust
fixture tests use a package service double that returns `aptLines` in
place of `apt-get --simulate` output. Each line is `Remv <package> [<version>]`,
the form `simulation()` in `core/src/yuosd/package_transactions/backend.rs`
parses. `remove` and `aptLines` name the same packages in the same order.
`installed` lists the packages relevant to the case, not a full `dpkg` inventory.
The existing removal guard is in `prepare()` of that file, behind
`Operation::removes_apps()`. This baseline does not exercise it.

## Boundaries

- `aptLines` are rebuilt from each issue's result table. They are not captured
  terminal output, and no version is invented: the lines for `yuos-app-browser`,
  `yuos-apps-agent` and `fixture-editor` carry none.
- No uninstall was run and the Yu OS backend was not asked to decide; both
  issues say so. The expectations above are inputs for later tests, not results.
- The two reported plans are one machine's resolver output. The issues do not
  say which declared edge pulls `yuos-app-browser` and `yuos-apps-agent` into the
  `helium-bin` plan, and another machine can resolve differently. Eligibility
  follows the plan resolved on that machine, not a name list frozen from this one.
- `fixture-editor` is not a real package.
