# Hyprland Integration

## Responsibility

Own the Yu OS-specific integration boundary around the complete
[Hyprland source](../hyprland/). The replacement stack uses Hyprland and the
OS-owned [Quickshell/Caelestia frontend](../desktop-shell/MODULE.md).
It does not replace the system Agent.

Desktop source builds select only the Root-integrated Hyprland executable.
Installed acceptance requires the release-authenticated Desktop Shell,
`yuos-core` and a real authenticated graphical session.

Desktop staging also owns the Root display supervisor, session client,
`yuos-file-manager` and native PAM library. `yuos-core` retains common GUI
hosting and broker authority.
The Agent's normal XDG window and display-library dependencies in `yuos-core` are
not part of this desktop; private display operations keep this authenticated
implementation and its checked teardown.

## Source ownership

[`hyprland-source.lock.json`](../hyprland-source.lock.json) records the exact
upstream commit and original Git tree. Its two pinned Git submodules are
expanded into complete ordinary source directories under `subprojects/`.
No nested Git repository or runtime submodule download is required.
Upstream code, file modes, licenses and notices are retained; existing
upstream whitespace is not reformatted during import.

Yu OS-specific integration belongs here or in the owning OS definition/provider,
not in the App repository. Any hooks added to upstream compositor files
must remain narrow and preserve the original source license.

The [native authority bridge](../../crates/yuos-compositor/MODULE.md) now
provides a GPL-3.0-only static library and the C ABI in
`include/yuos_compositor.h`. `YuOs.cpp` implements the native Wayland client
watcher, Root-origin assignment, standard-global filtering, lease dispatch and
actual client/listener retirement callbacks. The compositor links this adapter
unconditionally and authenticates its Root control descriptor before creating
the display.
The standalone `CMakeLists.txt` builds this adapter and its actual C++ ABI
test without requiring the complete renderer. It requires the built private
Rust static library through `YUOS_COMPOSITOR_LIBRARY`; there is no
unauthenticated or no-authority build mode.
Linking that bridge requires preserving its GPL terms alongside the original
Hyprland and dependency notices; it does not change the Agent's license.

`Selection.cpp` retains Root-owned sealed selection payloads independently of
the calling GUI. Narrow hooks in Hyprland cover client creation, security-context
listeners, standard/primary/data-control selections, layer-shell, focus grabs
and checked shutdown. Selection and drag-and-drop offers retain distinct roles.
A window of an App that Yu OS keeps in its sandbox sees only ordinary window
protocols. Panels and background clipboard reading need the matching permission,
and screen recording, input control and session lock stay hidden from it.
XWayland focus never supplies a selection grant: its unleased clipboard bridge
is refused, independently of drag-and-drop and window rendering.
XWayland modal dialogs block focus and pointer hits on their parent, just like
Wayland dialogs. Managed modal and transient dialogs stay within the reserved
work area even after client configure requests; oversized floating windows are
resized when fully-on-screen placement is requested. Override-redirect menus
retain their client-owned coordinates.
A second input method waits for the registered one to exit instead of being
refused, so replacing or restarting Fcitx keeps input working.
Ordinary XWayland windows and Wayland windows that ask for server-side XDG
decorations receive a compositor title bar with minimize, maximize/restore and
close controls; double-clicking its title area toggles maximize and restore.
XDG clients that do not ask for server-side decorations get
client-side mode and keep their own title bar, as Yu OS (Craft) apps draw one
even with `CRAFT_TITLEBAR=system`. Legacy KDE decoration clients get the
compositor title bar unless they request client-side or no decorations.
Hyprland reports real maximize state instead of marking every Wayland window
maximized. Popup, override-redirect, explicit no-border and fullscreen windows
omit the title bar. Wayland clients that do not use either decoration protocol
retain their own frame. The title bar follows the system light/dark theme
through `decoration:titlebar_dark`, which yuosd writes into the user
`hyprland.lua` when the theme changes. The title bar and the client surface
share one rounded outline: the surface's rounding box extends up through the
title bar, so only the outer corners are rounded and the seam is square.
Caption buttons follow Windows 11 metrics (46x32 buttons, 10px vector glyphs,
hover fill, red close hover, restore glyph while maximized).
`TouchpadScroll.cpp` decides how far a touchpad scrolls, so that every window
moves by the same distance, as on macOS. [`MacScroll.hpp`](MacScroll.hpp) has the
acceleration and momentum of macOS and the curves of Apple's own trackpads.
`input:touchpad:scroll_factor` is the speed from Settings; 1 is the default of
macOS. After the fingers lift, one event for each frame of the display carries the
scroll on until it comes to rest or the fingers return. Some toolkits multiply the
distance. They are recognized by the files their process has mapped and get it
divided first; `TOOLKITS` lists them. Chromium, Firefox and GTK start inertia of
their own from the last events before the stop, so they are shown a short rest first.
Sideways swipes in them and in the Shell end when the fingers lift, because going back,
turning a page and dismissing a notification wait for that. Chromium's own inertia then
goes much further than that of macOS, so its last events carry the speed that takes it
as far.
[Apps](../../docs/app-development.md#touchpad-scrolling) scroll by the distance as it is.
`Desktop.cpp` handles the closed Root list/observe/focus/close operations
against native stable window IDs. On native window, workspace and output
events it marks the view as changed, without opening a second socket.
`DesktopVision.cpp` uses that same channel to capture an exact visible
window in an isolated GL framebuffer. On click it re-renders the crop,
checks the window and frame, then uses the compositor's normal hit test
before delivering one button pair to the target surface.
The Agent has its own mouse. `DesktopVision.cpp` moves it every 8 ms along a
slightly curved path and `CSeatManager::agentPointerMotion` sends the client
below it real enter, motion and leave events through that client's own
`wl_pointer`; a press is released 60 ms later. The physical pointer, its focus
and the keyboard focus do not move. While the Agent's mouse travels or presses,
the target client gets no physical motion; at rest it makes way for the physical
mouse. Other clients that the physical mouse is in are skipped on the way. A
popup or panel opened by an Agent click gets no seat grab and closes when the
Agent presses elsewhere. Drag and drop, and moving or resizing a window, follow
the mouse that pressed: `CWLDataDeviceProtocol::agentDndMotion` and the
`agentWindowDrag` event never involve the physical pointer. A request without a
window is about a whole output, drawn by `renderVisualMonitor`; what
`hiddenFromAgent` names is left out there. Permission, password and screen
sharing dialogs also refuse presses and keys. The Agent's own interface
(`agentUi`: its window, the Live Voice panel and the island) does not: the
Agent's mouse goes through it to what the picture shows behind it. Cursor
images a client sets in answer to the Agent's mouse are ignored, so the user's
cursor keeps its shape. Without a named window, keys go where the Agent clicked
last or to the window that click brought up. Frames, activity and user
takeover are per window. `yuos-agent-cursor` events on the Hyprland event socket
(`at`, `press`, `gone` with a mouse ID, and `key`, `active` with the window,
`takeover`)
let the Desktop Shell's `modules/agentcursor/AgentCursor.qml` draw it where it is. What the
Agent draws for the user (text cards, circles, arrows, pictures) is laid out by
`AgentCanvas.qml` beside it, in a click-through layer that is left out of the
Agent's pictures. `YUOS_DESKTOP_VISUAL_MARK` ties a drawing to a part of a window:
`yuos-agent-canvas` events move it with that window (`at`), hide it while
something covers it (`hide`) and remove it when the content under it changes
(`gone`); Esc removes everything (`clear`). A key chord is sent
only when the approved window already holds keyboard focus and no physical key
or seat grab is active; the previous modifier state is restored afterwards. No temporary
capture file or global input interface is created.
The Agent uses the same windows behind the lock screen. The seat's keyboard then
stays with the lock surface, whoever calls `CSeatManager::setKeyboardFocus`, and the
Agent's keys take `setAgentKeyboardFocus` and `sendAgentKey`: the `wl_keyboard` of
the target client, so what a person types and what the Agent types never meet. Only
the Agent's pictures (`m_agentCapture`) draw the windows; a display draws the lock
screen. Windows draw when their display has shown the last frame, which does not
happen behind a lock screen or on a display that is off, so `keepDrawing` stands in
for it until 90 seconds after the Agent's last request. The first picture after a
pause is marked `stale`, and `core/src/agentd/visual.rs` takes it again. Buttons and
keys at the lock screen are no takeover.
Neither the App nor the Agent receives a raw
Hyprland control socket. The existing display supervisor forwards authenticated
response descriptors without interpreting them as grants. The
[public window provider](../../core/src/yuosd/desktop/windows.rs) uses this
channel, binds opaque IDs to the display epoch and observes effects without
replaying mutations. It provides the native workspace, output and keyboard
presentation model without an App-side Hyprland IPC client.

[`session/`](session/) contains the Quickshell first-run wizard, greeter and
user target. On a fresh local desktop image, `_greetd` runs the wizard in
Cage before sign-in. Only an active local greeter can call the fixed
polkit helper, and it can create only the first owner of a profile carrying
the Root-owned setup marker. The helper uses the system password stack,
then consumes the marker. The wizard uses the just-entered password once
in the normal greetd/PAM conversation for the fixed Hyprland session. It
does not store a password or enable persistent auto-login. Later logins
and pre-provisioned profiles use the account picker.
The first owner can choose a bundled animal or cartoon avatar. The helper
stores the selection through AccountsService; sign-in and lock only load
bundled PNGs from the system avatar directory and otherwise use the Yu OS mark.
Settings → Sign-in can opt the current account into greetd's once-per-boot
initial session after administrator authentication. The Root configuration
snapshot refuses an ineligible account and still runs the ordinary PAM
account/session stack. It records no password. A normal logout always goes
back to the greeter; the separate lock PAM service is unchanged.
On Desktop, Yu OS's User Manager gives new users the supplemental
`yuos-desktop-users` group. Standard users do not need `sudo`. The socket's
additional ACL admits the desktop App lifecycle and a closed set of providers;
normal Root/owner/App checks still apply. Machine settings require the exact
OS-started Settings instance and a separate administrator decision.
An administrator's own desktop makes everyday changes without a prompt:
networks, language, updates, software, printers and mounting disks.
Accounts, automatic login, system services, software sources, packages from
outside them and erasing internal disks ask even an administrator; a standard
account's desktop asks for an administrator's password for all of these.
[`49-yuos-desktop.rules`](session/49-yuos-desktop.rules) is the only file that
removes such prompts, and actions it does not list keep their upstream default.
An App can also ask whether it is the owner who sits there
(`org.yuos.desktop.confirm-owner`): everyone, administrators too, then enters
their own sign-in password, each time. The action is the same for every App; the
prompt shows the App's name and icon and what the App says it is for.
Debian also blocks changing the language and keyboard layout on D-Bus, before
polkit is asked; [`org.yuos.desktop.locale.conf`](session/org.yuos.desktop.locale.conf)
lifts that for `SetLocale` and `SetX11Keyboard` only. localed saves the layout in
`/etc/vconsole.conf`, which the greeter and remote desktop read. The desktop
itself reads the layout, Num Lock and focus choices Settings keeps in
`~/.config/cosmic/com.yuos.Comp/v1`.
Standard accounts still install
and update Apps, join Wi-Fi networks, set the date, time and time zone, change
their own password by entering the current one, and sleep, restart or shut down
on their own.
Settings → Date & time can set the time zone from the computer's location. The
switch is the file `/etc/yuos/automatic-timezone`.
[`yuos-automatic-timezone`](session/yuos-automatic-timezone) then runs when the
switch turns on, when a network connects, and when a remote desktop client shares
its location. GeoClue finds the place from nearby Wi-Fi networks through
beaconDB, or from the Internet address unless a VPN moves it elsewhere; the KDE
locale data gives the zone offline. Near a border the zone stays as it is.
GeoClue holds every request until the account has an agent, so each desktop
starts GeoClue's own in `yuos-location-agent.service`.
Settings Users can create a standard or administrator account with a
password, or reset the password of a selected local account. The OS keeps
that input out of the App credential store and process arguments.
The first-run wizard uses the approved 04 design's two-column layout,
controls, and appearance artwork. It stacks the columns on narrow displays.
The login screen and the lock screen are one interface: [`SignIn.qml`](session/oobe/SignIn.qml)
holds the shared state and [`SignInScene.qml`](session/oobe/SignInScene.qml) draws
it once per display. [`greeter.qml`](session/oobe/greeter.qml) checks passwords
through greetd; [`lock.qml`](session/oobe/lock.qml) checks them through PAM and
holds the session lock. Change what people see only in the shared files.
Both show the account's lock screen picture, with a scrim and light captions, or
the light Yu OS wallpaper with dark captions. The login screen runs before anyone
can open a home folder, so [`yuos-sign-in-profile`](session/yuos-sign-in-profile)
publishes what it shows to `/var/lib/yuos/sign-in/<uid>/`, which each account owns:
the picture chosen in Settings (`~/.config/cosmic/com.yuos.LockScreen/v1/wallpaper`)
or else the desktop wallpaper, and `profile.json` with the clock format and the
password hint shown after three wrong passwords. A user path unit runs it when a choice changes. Both screens read only
that folder and the system language in `/etc/locale.conf`. [`zh_CN.js`](session/oobe/zh_CN.js) translates these screens, setup and
the installer, keyed by the English text. The top right shows the battery, the network and, on a lock
screen with several keyboard layouts, the one in use.
Hyprland starts [`welcome.qml`](session/oobe/welcome.qml) first: it keeps the same
picture on screen until the Shell's wallpaper fades in over it.
[`background-default`](session/background-default) installs as
`/usr/share/cosmic/com.yuos.Background/v1/all`, so Settings shows the same
default desktop wallpaper as the Shell until someone chooses another.
[`idle-defaults`](session/idle-defaults) does the same for the idle times in
`/usr/share/cosmic/com.yuos.Idle/v1/`: displays off and locked after 15 minutes,
and sleep after 30 on battery only.
[`DisplaySleep.qml`](session/oobe/DisplaySleep.qml) turns the displays off after
five unused minutes at the login screen and, on battery, sleeps after thirty.
Cage does not scale displays and spreads one window across all of them, so the
greeter places a scene on each display and sizes it from the pixel density.
Qt Quick renders both screens in software; the authenticated desktop retains
its normal graphics backend.
Before greetd starts, the OS hides the text cursor on its configured graphics
VT only. Mode changes can still briefly blank the display; the login PAM path
and the ordinary text consoles keep their normal behavior.
The local flow is Language, Keyboard, Network, Models, Account, Time zone, Crash
reports and Appearance, then Required drivers if the desktop cannot start without one.
Crash reports has no choice made in advance; "Send" creates `/etc/yuos/crash-reports`
for [`yuosd`](../../core/src/yuosd/crash_reports.rs). It
omits Network if already connected on entry; Required drivers can still open it.
Continuing from Keyboard with another
layout restarts Cage once through `yuos-greeter`, because Cage reads the layout
only at start; the wizard then resumes after that step. The same layout is saved
for sign-in and the new desktop. A fixed setup-only Polkit helper,
`yuos-setup-update`, starts the Root-owned `yuos-driver-online.service`;
Quickshell reads only its stage result. See
[drivers during setup](../../docs/updating.md#drivers-during-first-run-setup).
The system languages are English and Simplified Chinese. Settings saves the choice
as `LANG` in `/etc/locale.conf`.
[`yuos-app-launch`](session/yuos-app-launch), behind every way to open an App here,
passes it in `LANGUAGE`, or the language chosen for that App in Settings
(`~/.config/yuos/app-languages.json`), so an App changes when it is opened again.
The rest of the desktop changes at the next sign-in, which also hands the language
to the user's service manager and session bus: they outlive a sign-in.
What an App prints goes to the journal under its ID, such as `journalctl -t yuos-settings`.
`yuos-app-launch` also passes [`desktop-session.env`](session/desktop-session.env), which makes GTK and Qt
Apps open files with Yu OS's own picker instead of the one built into their toolkit.
The Dock, Launchpad and shortcuts start signed Apps without `yu app`, so it also gives them
`YUOS_OWNER_HOME` and `YUOS_APP_MANIFEST`, except Terminal, which would pass them on to
the owner's shells.
`yuos-desktop-locales` generates the locale data of the twelve regions whose date
and number formats Settings offers. The regional
controls preview installed XKB layouts, offer bundled Fcitx5 methods when present,
and show the country and local time for search results using installed tzdata.

Models is optional and reads the `yu agent setup all providers` catalogue
for conversation, speech recognition, speech synthesis, image generation,
embedding, and [local Decision](../../docs/decision-model.md). Continue
applies completed selections via the same CLI. The local wizard keeps them
in private staging until account creation. API keys go through stdin; the
GitHub Copilot device flow polls in the backend. Saving either credential
requires Polkit authorization for the active local setup, then the ordinary
credential gate checks the one scoped write. First-run Ollama setup uses a
model name and optional endpoint without credentials. Decision saves the
selected alias without downloading or starting a model. Account names that need a
different POSIX login retain their display name in the system account.
The welcome plays over the wallpaper mark while the existing greetd flow
runs. It shows the greeting and slides in a non-interactive top strip only
after greetd acknowledges the launch. It then exits to the real desktop.
Login failures return to normal sign-in. Preconfigured users keep their
current account and theme.

The subscriber's `--desktop` mode attaches to the Root login binding. It runs
post-login configuration only on installed profiles that request it, starts
the FileManager1 facade, and asks the Root supervisor to launch the OS-owned
system shell with its fixed [desktop startup rights](../../core/src/yuosd/gui/MODULE.md).
The desktop session target runs `xdg-user-dirs-update` as the signed-in user
before starting the Files applet. The Yu OS defaults are Desktop, Documents,
Downloads, Movies, Music, Pictures, and Public. Existing XDG folder mappings
are retained when their directories still exist.
The desktop session target also starts the installed Files desktop applet
through its named GUI entry. It displays the owner's desktop files and
shortcuts and supplies the desktop's file context menu above the Shell's
wallpaper layer. The unit initializes the default `~/Desktop` directory and
stops with the session; without the applet, the Shell's wallpaper menu remains.
The [desktop review presenter](session/yuos-desktop-reviews) opens a compact,
centered window for one pending request. It puts the action, target and choices
first; full disclosure remains available under **Request details**. Accepting
still uses the polkit helper; declining uses the owner-only cancellation route
at the displayed revision.
The compositor starts `yuos-permission-dialog` when a program outside a sandbox
records the screen directly, and the answer lasts until that program quits.
Only clients the Root display session started, and commands and Yu OS App
services that `yuosd` started for the Agent, skip the question; the executable
and the owner's configuration do not count, and compositor plugins are refused.
A hostile program can still ask the Agent for a picture, call the screen sharing
portal backend over D-Bus or simulate input through `/dev/uinput`, so this is not
yet containment.
Neither the greeter nor the wizard grants App permissions. `stage-desktop.sh`
installs the session wiring and compiled compositor into the Desktop package.
The private `yuos-lockscreen` starts `lock.qml` in the Shell's bundled Quickshell
engine, with mandatory PAM through the dedicated `yuos-desktop-lock` service.
It is not a lock or display authorization. A fingerprint reader works beside the
password field through `yuos-desktop-lock-fingerprint`; a typed password never
waits for it. Signing in takes the password, which also opens the keyring. The engine rejects empty passwords and
expired accounts, and passwords never reach the desktop Shell or the input method.
Authentication feedback, such as the field that shakes at a wrong password, and
Caps Lock status stay on the lock surface.
While the desktop is locked, the Shell's [`LockFeed.qml`](../desktop-shell/native/caelestia/daemons/LockFeed.qml)
writes new notifications and the current player to the runtime directory, in
memory, and [`SignInFeed.qml`](session/oobe/SignInFeed.qml) shows them on
[`SignInGlass.qml`](session/oobe/SignInGlass.qml), the blurred wallpaper that the
password field also uses. The locker itself never joins the session bus. Notification content stays hidden unless
Settings shows it, and the file is emptied on unlock. An App that rings, such as
Clock, sets the notification category `x-yuos.alarm`: it always appears here with
its buttons, and the locker returns the pressed one through the same directory.
Other accounts appear beside the locked one; choosing one hands the screen over
as described in [Switching users](#switching-users).
The bottom-right power button opens Sleep, Shut down, and Restart on both screens.
F10 opens the same menu; arrows or Tab select an action, Enter requests it,
and Escape dismisses it. Requests use logind with interactive authorization
disabled, preserving system policy and shutdown inhibitors.
Failures remain visible without unlocking or exposing the desktop.
The Root supervisor admits the locker through its private Wayland descriptor.
The compositor requires that role for the session-lock protocol and does not
provide an owner Lua recovery unlock. PAM alone releases a live lock. If the
locker ends any other way, the compositor stays locked and the supervisor starts
it again, so the open desktop is neither exposed nor lost.
The compositor confirms a lock once every lit display has shown it. With all
displays off it confirms at once: nothing is visible, and waking them shows only
the lock screen. An unconfirmed lock ends the desktop after eight seconds.
The Root supervisor holds a logind sleep delay inhibitor and locks the display
on `PrepareForSleep` before releasing it. It takes a new inhibitor after
resume. Normal `systemctl suspend` and hibernate requests already use logind;
starting a sleep target directly bypasses this handshake.
The installed [`hyprland.lua`](session/hyprland.lua) at
`/etc/xdg/hypr/hyprland.lua` selects the detected output's preferred mode and
computes scale automatically for a new owner. Existing owner configuration
takes precedence. Keyboard focus is click-to-focus: hovering moves only pointer
focus, so an open dialog keeps typed input. That includes crossing the desktop
icons; clicking them or a window moves the keyboard there. The default pairs short geometry and opacity transitions
when opening and closing windows, with brief window moves and directional
workspace slides. Popups open at once and stay for 40 ms after closing, which
hides the gap when a GTK app reopens the input method's candidate window on each
keystroke. Only the `caelestia-yuos-top-menu` layer skips compositor
animation because the Shell's QML already animates it. The config
supplies native window/workspace bindings without launching a second panel,
wallpaper process or terminal. Every reload applies the Settings choices in
`~/.config/cosmic/com.yuos.Comp/v1` (input, focus, magnifier, color filter,
older-app scaling) and the custom shortcuts in `com.yuos.Settings.Shortcuts/v1`.
The color filter, inversion and night light share one screen shader.
Minimizing is a request: clients, the compositor title bar and the Dock raise
`window.minimize`, and the config asks the Shell's Genie overlay to animate it.
The window stays on screen until the overlay shows its snapshot in the same
place and calls `yuos_genie_covered`; only then does it move to
`special:minimized`. The config minimizes it directly when Genie is off, or
after one second if the Shell does not answer. A window on a display without a
Dock goes to the Dock of the main display without the animation. Every way back
goes through `yuos_restore`, which returns a window to the display it was on.
The windows of a locked App also stay in `special:minimized`, however it was
started or activated. The Shell's
[`AppLock.qml`](../desktop-shell/native/caelestia/services/AppLock.qml) decides
which Apps are locked and names their window classes to `yuos_lock_apps`. The
`yuos-locked` rule keeps such a window transparent and out of screen captures, and
when something opens or restores it, the config puts it back and sends
`yuos-lock:<class>`, on which the Shell asks for the sign-in password.
`~/.cache/yuos/locked-apps` keeps the list over a reload and until the Shell starts.
Pressing left Ctrl + left Alt once starts cursor dictation through the Agent
UI's shared recorder/STT transport; pressing the chord again stops it. Each
completed transcript chunk is inserted immediately, with only the unprocessed
tail pasted on stop, using the already-packaged clipboard and `ydotool` paste chord;
the recording layer never requests keyboard focus or sends an Agent prompt.
Super + Shift + A retains its separate Agent push-to-talk behavior.
The config holds logind's lid-switch and power-key handling and applies the
Settings choices in `~/.config/cosmic/com.yuos.Idle/v1`
(`lid_close_on_{ac,battery}`, `power_button_on_{ac,battery}`): do nothing,
sleep, hibernate, shut down, or, for the power button, turn off the display.
Both default to sleep. Lid close follows the selected action even with an
external monitor. For sleep, a watcher blocks on logind's `PrepareForSleep`
signal without polling; after each resume it sleeps again while the lid is
still closed and the current lid setting is still sleep. Three wakes within 30 seconds of
each other stop it to avoid a suspend loop. With "do nothing" the internal panel is disabled
while an external monitor is attached and blanked otherwise.

## Switching users

Several accounts can stay signed in at the screen, each with its own desktop.
Starting `yuos-switch-user@<uid>.service` hands the screen over: it has logind
lock the desktop in front, waits until that lock is confirmed, then shows the
account's running desktop, which asks for its password. An account without one,
or UID 0, gets the login screen. `20-yuos-switch-user.rules` lets whoever is at
seat0 start it.

greetd runs one session, so `yuos-greetd@.service` opens every further login on
the next free virtual terminal and closes it when it is no longer needed. The
login screen checks the accounts whose desktop is open and returns to that
desktop when one is chosen; `yuos-oobe --accounts --watch` keeps the list
current.

Shutting down would lose the work in the other desktops. While any is open,
restart and shutdown need an administrator, and the power button on the login
screen sleeps instead.

The seat gives sound and `/dev/uinput` to the desktop on screen and takes them
back when it leaves. Accounts are therefore not in the `audio` or `input`
group, which would also let a background desktop read what others type.

## Required contracts

- Preserve the [Root display/PAM lifetime](../../crates/yuos-display-registry/MODULE.md)
  and the closed [display control protocol](../../crates/yuos-display-control/MODULE.md).
- Preserve the [GUI Host](../../core/src/yuosd/gui/MODULE.md), exact instance
  identity, independent clipboard read/write and panel rights, expiry and
  checked client/listener retirement.
- Keep window/display services behind the existing broker capability and audit
  boundary. Standard Wayland security-context labels are not grants.
- Keep headless Agent and CLI use independent of a display.
- Consume the desktop frontend through the existing signed App packaging and
  runtime contracts; do not activate mutable source or create an App exemption.

## Validation

The import checks the original Hyprland Git tree before expanding its
submodules, then checks each expanded source against its pinned Git tree.
This establishes source completeness. The native build additionally compiles
and links the complete compositor and `hyprctl`; the actual compositor refuses
startup without Root display activation. These checks do not establish an
authenticated rendered desktop session.
The six-input activation-only mode of the existing private PAM runner now
passes with the actual Hyprland executable on a temporary VKMS device. A
signature-verified Ubuntu Base 26.04.1 runtime supplies the matching userspace
inside private mount/network/IPC/UTS namespaces on Linux 6.17; the host system
and its login configuration are not upgraded or replaced. A chroot used this
way must itself be a bind mount before entering it, so the runner can make its
root mount recursively private.

The real PAM/kernel login, protected supervisor, native compositor readiness
and checked logout/workload retirement passed. The fixture-installed compositor
was byte-identical to the complete native build. Its helper cgroups were empty
and removed, and the temporary VKMS module was unloaded. The render-node-only
WSL trial remains insufficient for this acceptance.

This activation-only run does not capture rendered frames or establish signed
GUI App, XWayland startup, physical-display/greetd/logind or installed-package
acceptance. A build or an authority bypass cannot substitute for those checks.

A separate Debian 13 KVM guest booted through the real VT7 greetd/PAM flow.
This historical run used the former App-signed Shell, not the OS-owned tree.
The installed Shell passed the separate App activation and capability
reviews, then rendered through the ordinary GUI Host on a virtio display.
This source-staged guest did not exercise the official APT transaction.
Clicking the Shell's Logout after the PAM close-hook ordering change removed
the exact GUI, supervisor, compositor, cgroup and logind session, and returned
to the greeter without a retirement error for that session. A later guest
selected the signed Editor from the default menu, approved that launch once,
then completed the Editor's separate reviews and entered text. Denying a new
selection did not open a second App, and logout cancelled a pending selection.
The session menu's denied PowerOff left the guest running; a separate
approved PowerOff shut it down and left one correlated journal intent.
The reviewed Restart action changed the guest's boot ID.
The lock runs below predate the shared login and lock interface.
The signed Shell's default Lock button used the private native locker in a
fresh guest without a lab binding. A wrong password left it locked; the
correct PAM password returned to the same compositor and Shell. A second
lock followed by controlled locker termination retired that display and
returned to the login prompt instead of exposing the old desktop.
The first-run avatar gallery, AccountsService readback and sign-in portrait
passed in a disposable Debian guest. The native locker also built with the
same avatar resources. Another guest
rendered the signed shell through boot login, returned to the greeter without
repeating it, and rendered an independent desktop for a standard account.
The signed APT update fixture exercised download, offline boot, installed
version readback and restart deferral while another login session was present.
In the standard VGA guest, approved Sleep could not dispatch without the
locker. With the locker available, S3 resume displayed the native lock screen
until PAM returned to the same desktop. Hibernation and VirtIO VGA scanout
after S3 were not accepted; neither the guest runs nor the native build
establish official APT or deployable-image acceptance.

The existing protocol baseline runs from the OS repository root:

```bash
cargo test -p yuos-display-control --locked -- --test-threads=1
```

Native build, actual isolated GUI/display acceptance and package/update checks
remain mandatory before production activation changes.

The selected source builds with GCC 15. Two narrow C++ library substitutions
retain allocation-free case-insensitive prefix comparison and string slicing
without requiring newer `ranges::starts_with` or `string::subview` APIs.

Windows Git subtree exports must explicitly preserve Linux line endings:
`git -c core.autocrlf=false -c core.eol=lf archive`. A subtree archive uses
its own attributes rather than inheriting the repository root's `eol=lf`;
an implicit Windows checkout conversion makes the upstream shell generators
unexecutable on Linux.

## Pinned native dependencies

The compositor requires newer Hypr libraries and Wayland protocol XML than
the distribution baseline. `dependencies.lock.json` records exact source
commits in build order. `build-dependencies.py` builds only those commits
into an explicitly selected external Linux cache; it never installs into the
host system or chooses an older dependency.
The scanner is pinned with Wayland 1.25.0 because the selected protocol XML
requires its DTD support. Hyprwire uses the revision selected by the
compositor's own `flake.lock`, including its native protocol scanner.
The same lock supplies Hyprwayland Scanner 0.4.6, built before Aquamarine.
The native CMake builds retain pkg-config's ordinary system-directory
filtering so pinned `.pc` headers also select the matching library. Standard
Debian libraries are still resolved by their normal linker paths.
Aquamarine uses that same compositor lock's 0.16.0 revision: the older 0.15.0
release lacks the output bit-depth API used by this compositor.

From the OS repository root, after installing the declared development tools
and libraries:

```bash
python3 desktop/hyprland-yuos/build-dependencies.py \
  --cache "$HOME/.cache/yuos-desktop-native"
```

The build requires Git, CMake, Ninja, Meson, pkg-config, a C++26 compiler and
the development libraries declared by the upstream manifests. For Debian 13,
`stage-desktop.sh` uses the pinned official GCC 15.3 Trixie build:
`build-toolchain.py` verifies and extracts only its compiler layer. Debian's
GCC 14 standard library does not support Hyprwire's `append_range`.
Only the matching private C++ runtime enters the Desktop payload; neither
the compiler nor the system's C++ libraries are replaced. Distribution
packages include glslang tools/development files, Wayland, DRM/GBM, libinput,
libseat, libdisplay-info, Cairo/Pango, libeis, Lua 5.5, librsvg, libzip and
tomlplusplus. Source caches retain licenses and refuse changed tracked files.
The output is a development dependency prefix, not an installed or signed
OS payload; release builds must still use the target Debian ABI.
