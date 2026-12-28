# Desktop Shell

## Responsibility

Own the complete, locally editable Caelestia desktop presentation and its
source-level CLI and Material shape dependencies. Keep QML layout, visuals,
native UI extensions, its bundled Quickshell engine and presentation resources
together. The engine is not an OS shared runtime.

The OS builds the native payload into `yuos-desktop` and binds its complete
inventory to the signed OS release. The authenticated display supervisor
starts it through the common GUI Host. Its GUI declaration describes the
entrypoint and capabilities, not an independently installable App.
`native/qt.lock.json` pins Qt 6.12.0 and
its published corrections. The unified CMake build compiles those sources
against the build host's ABI and uses them for every native child. Release
payloads must be built on Debian 13, not the Ubuntu preview environment.
The pinned Qt runtime is private to the Shell; Debian backports supply the Wayland
scanner and protocol XML needed to build Quickshell's background effects.
Do not treat an upstream installer or direct executable launch as completed
Yu OS runtime integration.
The greeter, first-run flow and installer use this same bundled Quickshell
engine and private Qt runtime; they must not depend on a distribution
`quickshell` or `qs` binary.

## Key files

| Path | Purpose |
| --- | --- |
| `upstream.lock.json` | Exact imported source trees and matching Quickshell dependency |
| `PROVENANCE.md` | Origins, revisions and license obligations |
| `native/caelestia/CMakeLists.txt` | Original shell and native-plugin build |
| `native/CMakeLists.txt` | Single staged ELF/resource assembly from all three native builds |
| `native/build-qt.py`, `native/qt.lock.json` | Verified Qt source build and private runtime staging |
| `apps/desktop-shell/app.json` | Fixed GUI entry and its machine-checked capability declaration |
| `native/caelestia/services/Hypr.qml` | Broker-backed window, workspace and output presentation |
| `native/caelestia/services/Quiet.qml` | Shared light/dark palette, Dock window projection and private presentation preferences |
| `native/caelestia/services/WidgetHub.qml` | Unified catalog, live sensor/timer streams and App widget snapshot cache shared by Desktop cards and Dock pills |
| `native/caelestia/components/{Glass,Spring,Glide}.qml`, `services/Motion.qml` | The glass of everything that floats, the spring that moves it, the highlight that glides through a list, and the Reduce motion setting |
| `native/caelestia/modules/drawers/{TopBar,DockTip,DockWidgets,QuietMenu}.qml` | Per-output reserved edge, floating Dock, unified live Dock widget pills and locally anchored Quiet panels |
| `native/caelestia/components/containers/{Sheet,Prompt}.qml`, `components/{PromptButton,Segments}.qml` | Glass in the middle of the screen, for the widget gallery and clock editor; `Prompt` is its question, shared by permissions, administrator passwords, Apps that stop responding and AirDrop |
| `native/caelestia/components/containers/PointerMenu.qml`, `components/{MenuRow,MenuLine}.qml` | The menu that opens at the pointer, for the desktop, its widgets and notifications; its rows are those of QuietMenu |
| `native/caelestia/modules/drawers/{QuietPopup,NotificationPopup,NotificationMenu}.qml` | Popups that open where QuietMenu does; notification popups, and the menu that mutes the app of one |
| `native/caelestia/modules/drawers/{LiveIsland,IslandWindow}.qml` | Volume, brightness, microphone, input method, next track, charging, file transfer, the Agent at work and toast messages, in one piece of glass that drops out of the Dock |
| `native/caelestia/modules/drawers/UpdatePrompt.qml`, `native/caelestia/services/UpdateRestart.qml` | Restart prompt for prepared or installed updates, with a scheduled restart and snooze |
| `native/caelestia/modules/theme/ThemeReveal.qml` | Changes light and dark behind a picture of the desktop, which then opens in a circle from the pointer. While the appearance in Settings is automatic, it is light from sunrise to sunset (07:00 to 19:00 without weather) |
| `native/caelestia/modules/background/WidgetCanvas.qml` | Per-display layout, editing and Unified Widget Gallery for Desktop widget cards |
| `native/caelestia/modules/background/widgets/` | `WidgetCard` and one face per widget, shared by the desktop, the gallery and the clock editor |
| `native/caelestia/services/AppLock.qml` | Apps that open only with the sign-in password: which ones, when they lock again, and asking. Previews, notifications and widgets ask it what to hide. An App asks for a lock with `X-YuOS-Locked` in its desktop entry's `Categories`; the owner's choices are in `~/.config/yuos/app-locks.json`. The compositor config keeps their windows hidden |
| `native/caelestia/services/WorldClock.qml`, `utils/scripts/world_zones.py` | Cities, UTC offsets, styles and colours of the clock widgets |
| `native/caelestia/plugin/` | Original native C++ QML extensions |
| `native/caelestia/plugin/src/Caelestia/I18n/` | `Tr` translation service; UI text is English source strings in `Tr.*` calls, with Simplified Chinese in `trs/zh_CN.po` |
| `native/caelestia/plugin/cmake/libcava.cmake` | Build adapter for the pinned waveform DSP core |
| `native/caelestia/plugin/3rdparty/libcava/` | Complete MIT libcava 1.0.0 source and notices |
| `native/caelestia-cli/` | Complete upstream CLI source |
| `native/m3shapes/` | Complete upstream Material shape source |
| `native/quickshell/` | Complete LGPL engine source bundled with the Shell |
| `native/quickshell/src/main.cpp` | Common-Host GUI selector and read-only resource adapter |
| `native/caelestia/utils/scripts/desktop_control.py` | Closed desktop state and actions through the published SDK/kernel transport |
| `native/caelestia/utils/scripts/desktop_review.py` | One reviewed menu selection or power action through the private GUI broker |
| `native/caelestia/modules/review/PermissionReview.qml`, `utils/scripts/system_review.py` | Plain-language OS review prompt, fed by `yu review watch`; the first decision of a login goes through `pkexec` and the OS approval helpers, later Yu Agent decisions use `yu review decide`. It names what a permission covers and how long it lasts, as the OS enforces it. A standard account's root command shows its exact text and always asks for an administrator's password |
| `native/caelestia/modules/textaction/TextAction.qml`, `utils/scripts/text_action.py` | Long right press on selected text: translate or rewrite it beside the cursor through the shell's own AI gate access (no Agent) |

The system file picker's list and grid follow the macOS panel context menus.
Right-clicking an item offers Open, Move to Trash, Rename (inline), Duplicate
and Show in Files (Ctrl+Backspace, Ctrl+D and Ctrl+R also work). Right-clicking
empty space offers New Folder (Ctrl+Shift+N), Sort By and Show Hidden Files
(Ctrl+Shift+.). File operations run in the portal (`mkdir`/`fileop`) and
surface filesystem errors in the picker. Recent files cannot gain new folders.

Managed GUI mode accepts only `--gui` and requires the Host's absolute
`YUOS_APP_RESOURCE_DIR`. It selects the bundled shell and QML modules there,
not the working directory, an ambient Quickshell config or caller-supplied
CLI paths. `YUOS_APP_GUI` chooses parsing behavior, never identity or authority;
Root still owns the authenticated launch and its whole lifetime.
Outside GUI mode, the original CLI remains available for source development.

## Boundaries

The OS retains the Agent, authenticated display/session lifetime, compositor
enforcement, App Host, capability decisions and authoritative system state.
The bundled Quickshell binary does not link a C++ polkit agent; `modules/polkit`
presents session authentication prompts backed by `utils/scripts/polkit_agent.py`
while PAM verification remains in `polkit-agent-helper-1`.
Replacing the visual shell must not replace those services with upstream
notification history, raw system commands or a second permission mechanism.
Ordinary Apps do not need to be rewritten in QML.

The desktop uses the OS-owned `/usr/share/backgrounds/yuos/yuos-default.jpg`
as its default wallpaper, shared with the boot and login screens. The common
Host exposes it read-only under `/usr`. The Shell migrates only the exact
saved path to its retired bundled default; custom selections still take
precedence. The wallpaper fills each display with an aspect-preserving crop.
The main display has a picture for each desktop and every other display one of
its own, both in `~/.cache/yuos/space-wallpapers.json`. Settings sets them with
the `wallpaper setForDisplay` IPC call. An App that writes `path.txt` changes the
main display, whose picture that file always holds.
Mission Control and Launchpad draw a video wallpaper as the frame it starts on,
which `first_frame.py` saves in `~/.cache/yuos/first-frames` when it is chosen.

The desktop background can host Shell-owned widgets such as Clock, World Clock,
Weather and Now Playing, plus App widgets from the verified Root catalog. Their position and
presence are persisted per display in the Shell's private preferences; edit
mode supports moving, resizing declared sizes, and removing them. App
providers/actions run only through the Root-controlled App Host route and
return bounded declarative data (text, rows, gauges, switches and calendar
days), which `AppWidget.qml` draws; the Shell never loads App QML, HTML, or
executable content. System and third-party Apps use the same
[SDK widget declaration](../../yuos-sdk/wire/v1/README.md#desktop-widget-declarations).

Cards share one grid: small is 172×172, medium 360×172 and large 360×360, with
16 between them. A new card takes the first free spot and a dropped one lines up
with its neighbours. A World Clock shows up to four cities; each clock keeps its
own style and colour, and the card its background, in that card's layout entry.
Clicking a city on the card changes it. `Face.qml` holds the one padding every
card uses.
QML's JavaScript has no time zone database, so `world_zones.py` supplies a year
of UTC offsets once at startup.

The top Dock reads public desktop entries for labels and artwork, and shows an
App's new icon as soon as an update has installed it. Only the Browser's blue
compass, Launchpad and Office have artwork of their own in the Shell's private
`assets/dock/`; `files.svg` there is the folder of the file picker. The Shell
uses Adwaita for themed icons, including the generic executable icon, with
application artwork available through the hicolor fallback.
Website shortcuts that a Chromium-family browser saves with its logo badge get
the website's own icon: the Shell downloads the largest icon the site publishes
and points the shortcut's `Icon=` at it.
Qt loads artwork for the output's pixel ratio and the largest hover scale
without cropping or changing the click or scroll geometry. The Agent button
follows the same hover magnification as App icons and redraws its pixel avatar
at the enlarged size. The name of the App under the pointer appears beside the
Dock in one line and lets clicks through; if the App has windows, the same piece
of glass (`DockTip`) then grows into their previews. The Shell renders text with the platform's native glyph
rasterizer rather than Qt's distance-field text.

The Dock updates its model by desktop ID without resetting unchanged rows.
A muted dot shows a running App; only a window reported as focused on that
output gets a solid accent mark and selected background. The Dock has one such
mark, which slides from App to App; status buttons share their highlights the
same way through `Glide`. A hollow mark
indicates that a focus or launch request is still in progress. It clears when
the request settles, not when a window is assumed to have opened.
The bar and Quiet panels share light/dark surfaces and rounded controls.
Menus, panels, prompts, notifications, labels, the widget gallery and the window switcher are all `Glass`, which draws the glass
and its shadow; the window blurs what lies behind it by giving the same
rectangle to its blur region. QuietMenu's window covers the free area of the
screen and never moves: the panel inside it changes place, size and page, and
the input region follows only where the panel comes to rest. Closing a panel
fades its last page out while immediately releasing keyboard focus and pointer input.
Animate with `Spring` or a duration from `Motion.ms()`, so that Reduce motion
in Settings applies.

`Quiet.shownPreset` is the palette in view; `ThemeReveal` sets it once it holds a
picture of the old one. Settings writes `theme-switch` in the Shell's data
directory about 150 ms before it changes the Apps' theme, so that the picture
shows them all in their old colours. A new wallpaper uses the transition chosen in
Settings; switching to a desktop with another one only fades.

What the system says in passing goes through `LiveIsland`: levels arrive through
`ShellState.osdRequested`, messages through `Toaster`. It has one piece of glass,
so something new takes the place of what is there and the glass changes shape. A
file on its way stays until it has arrived. Over a fullscreen window it moves to
the overlay layer, because that window covers everything below. The compositor
leaves it out of the Agent's pictures.

`modules/agentcursor/AgentBeam.qml` draws a light round each window the Agent
looked at in the last 12 seconds. The compositor names the window in the `active`
event; the light leaves out the windows on top of it.

The Shell starts one `yu __desktop-events` connection, with an
initial snapshot and subsequent updates only on relevant changes. The Root
GUI Host reports managed Apps independently of window count. The Dock focuses
an existing epoch-bound window, otherwise it asks Root to reopen the
running App or start it if absent. Apps without reopen support do not get a
second copy when they are already running. A visible unmanaged window can
still be focused, but it does not establish a managed App lifetime.
While a desktop action is in flight, only the latest absolute window or
workspace focus request waits to be sent. Clicking the still-active workspace
during a switch requests a return to it. Relative navigation, toggles, close and
other mutations are not queued. The Shell does not retry sent requests.
Right-clicking an App pins it in the Shell's private data. The default pins are in
`Quiet.qml` only. Launchpad is always in the Dock: it can be moved, not unpinned.
`services/AppProgress.qml` draws how far a copy or a download is round the App's
icon. Apps report it with the session bus signal
`com.canonical.Unity.LauncherEntry.Update`, which other Linux docks read too.
Dragging a local `.desktop` file from Files or the desktop onto the Dock also
pins that App, using the existing desktop-entry identity and pin limit.
The permanent Launcher entry opens the independent
`yuos-launcher` GUI; the Shell contains no launcher search.
`services/DesktopMenu.qml` sends one desktop entry ID to `desktop_review.py`,
never an Exec string. Apps that Yu OS signed start directly. Any other App goes
through the GUI broker, which has the desktop start it in its sandbox; denial or
uncertainty has no raw-execution fallback or automatic repeat. The Yu OS mark
opens the Agent window. This does not start recording or send a model request.
A submission does not prove a window appeared.

The notification drawer and popups consume the common Host's leased
`notifications.presentation` resource through the fixed SDK client. Between
notifications the Shell only keeps `yu __notification-wait` running, which exits
when the Host has something to show; it does not poll. For
ordinary Linux apps the Shell is also the session's
`org.freedesktop.Notifications` server; those notifications share the drawer
and popups, live only as long as the Shell and never reach the broker. Popups
open where the bar's menus do and pile up under the latest one; pointing at
them fans them out. Clicking one runs the app's default action, or focuses the
app if it has none. One whose app gave it something to copy, such as a sign-in
code, has a Copy button. Dragging or swiping one off the edge of the screen
dismisses it, here and in the drawer.
The drawer's History page also shows dismissed notifications. It reads the
Host's records with `yu __notification-history` when opened; closed
notifications of ordinary Linux apps are only kept in memory. Error toasts of
the Shell itself are stored with `yu __error-notify --silent`, so they appear
there without a second popup. Agent activity that never popped up is left out.
A notification from the Agent or an app is dismissed at once while its own
window is focused; reminders, automations and system notifications never are.
Every app that notifies is remembered in `quiet-desktop.json`
(`notificationApps`); Settings lists them under Notifications and turning one
off adds it to `mutedNotificationApps`, whose notifications are dismissed
without appearing. The menu of a notification (right-click, or its `…`) does the
same, or mutes the app for an hour or until midnight. Until then, kept as
`mutedUntil` in the app's entry (milliseconds since 1970), its notifications only
go to the drawer: no popup, no sound and not on the lock screen. Critical ones
still pop up.
Dismiss and default acknowledgement are separate broker effects; hiding a
popup does not acknowledge the OS notification. Popup mute is a presentation
preference separate from the OS delivery policy.

Launchpad keeps the order of its apps in `launchpad-order` under
`YUOS_DATA_DIR`, one desktop id a line. New apps are added at the end, holding
an icon moves it, and an app that is gone keeps its place.

The workspace bar and window controls consume Root's closed desktop channel.
Window mutations use its epoch-bound IDs, never native addresses. The bundled
engine does not build Hyprland's raw IPC client; Layer Shell and focus grab
remain separate, live capability-gated Wayland protocols. Capture opens the
existing signed Capture App, and window information uses icons and metadata
rather than a screen-capture grant.

Audio controls observe and change the default input and output through the
existing OS audio provider. Device routing, volume and microphone mutations
remain independent optional permissions. The stream list is read-only and
the shell does not open the owner PipeWire socket for visualizers.

Brightness uses independent optional display observation and control rights.
The shell displays and changes a backlight only when the OS reports one
unambiguous output and backlight. It does not open DDC, I²C or backlight
devices, or guess which device belongs to an external monitor.

Audio and brightness skip observation without the corresponding optional
permission and leave unapproved controls disabled. `services/ShellState.qml`
uses the Host's startup projection in the order of `desktop.optional_needs`
in the signed manifest. This affects presentation only: Root still checks
live authorization for every request.

**Switch user** lists the other accounts that can sign in at this screen,
checks the ones already signed in and offers the login screen. It starts the
OS's [`yuos-switch-user@.service`](../hyprland-yuos/MODULE.md#switching-users),
which locks this desktop and leaves it running. The row is hidden without
another account and on a remote desktop. `services/UserSwitch.qml` also
follows whether this desktop is on screen: off screen, media pauses and the
idle actions stop, so it never turns off the display or sleeps the computer
under someone else.

**Log out** asks the user to save work before confirming. It exits this shell
with status 10, the only exit after which the display host does not start the
Shell again. The authenticated OS
session subscriber observes that exit and lets PAM retire the exact display
session. The Shell does not need authority to terminate a Linux user.

`daemons/IdleMonitors.qml` turns the displays off, locks and sleeps at the times
in `~/.config/cosmic/com.yuos.Idle/v1/`, or the system defaults in
`/usr/share/cosmic/`. It follows each file, so a change from Settings or `yuosd`
applies at once. Keep no other copy of these times.

The Lock button and idle lock request use `ipc.invoke:desktop.session.lock`
through the private broker. The Shell no longer contains a lock renderer,
PAM conversation or unlock command. The OS owns the native lock for this
display and records acknowledgement after it has taken control. The OS
confirms that lock before dispatching sleep requested from the desktop menu.

The OS-started system menu sends the selected launch or power action to the
private GUI broker without a second confirmation. The broker binds each
request to the authenticated display and installed target. This does not
give the Shell a reusable `sys.power` or App-invocation grant. The Shell
reports failure, not completed shutdown or sleep.
The lock screen offers no power actions, and the battery monitor warns
without sending automatic hibernation requests.

The Shell retains the common GUI Host and versioned OS interfaces. Its own
release authentication does not change the packaging or signature checks
for ordinary Apps. Keep original source licenses, notices and resources.

## Validation

The native source baseline is recorded in
[`upstream.lock.json`](upstream.lock.json). Keep those import identifiers
when intentionally changing Yu OS code. Native compilation and authenticated
login acceptance are separate checks.

The native plugin requires Qt 6.9 or newer, libqalculate, PipeWire, Aubio,
FFTW and lm-sensors development files, plus `msgfmt` from `gettext`. The pinned libcava DSP core is built
in-tree; the unrelated distribution `cava` terminal program is not a library
substitute or a runtime dependency. Its build adapter does not authorize audio
capture or bypass the OS resource boundary.
The pinned Qt stage includes the SQLite, Wayland platform, JPEG, and WebP
plugins and upstream notices. The JPEG plugin decodes the OS wallpaper; WebP
uses Debian's `libwebp`. The ELF search paths are package-relative: Caelestia's
QML plugins find their backing libraries in `Caelestia/lib` and share the
Shell's private Qt. Qt's installed test modules and static object files are
excluded. No distribution Qt package or ambient plugin directory supplies
the managed runtime. The Material Symbols font is a signed private resource,
not a system font dependency.

After changing a `Tr.*` string, update `trs/zh_CN.po` in the same change and run
`python3 scripts/trs-check.py` from `native/caelestia`.

For a native build without assembling the rest of the OS, run from a
Linux-filesystem checkout on Debian 13 with the desktop build dependencies.
Use a fresh staging destination:

```sh
cmake -S desktop/desktop-shell/native -B build/desktop-shell -G Ninja \
  -DCMAKE_BUILD_TYPE=Release -DGIT_REVISION="$(git rev-parse HEAD)"
cmake --build build/desktop-shell --parallel 3
DESTDIR="$PWD/build/desktop-shell-installer" \
  cmake --install build/desktop-shell --prefix /usr
```

This stages the native ELF, private QML and resources. It does not install
the OS package or activate the session. For the full packaging and login
flow, see [building Yu OS Desktop](../../docs/building-desktop.md).

Engine dependencies follow the vendored Quickshell CMake files, including Qt
Wayland/private headers, Wayland 1.25+, protocols 1.47+, CLI11, jemalloc, libunwind
and zstd. The source-pinned crash libraries build inside the engine.
The Debian 13 build with private Qt 6.12.0 produces the native installer tree.
An earlier Ubuntu preview loaded Caelestia and Material Shapes without global
resource activation; that preview used the Ubuntu ABI and is not the Debian
artifact. Before the move into Yu OS, a locally signed Shell App rendered
inside the ordinary GUI Host after actual greetd/PAM login and owner review.
The guest rendered the bundled icons, ran a separately signed Editor via an
owner shortcut, and confirmed checked Logout with both Apps open. With no
power grant, clicking Shutdown sent no request. The default launcher,
authorized power effects and release acceptance remain unverified.
Each native component owns a freshly cleared build-staging directory, so an
incremental build cannot retain deleted presentation resources or helpers.
