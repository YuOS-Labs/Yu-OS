pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Caelestia
import Caelestia.I18n

// Apps that open only with the owner's sign-in password. This says which ones are locked right now and
// asks; hyprland.lua keeps their windows out of sight until then.
Singleton {
    id: root

    // The Apps the owner chose in Settings, once they are read. Others ask for it in their desktop entry.
    property var chosen: null
    property var unlocked: []
    // Null until every App is known.
    readonly property var locked: {
        const entries = DesktopEntries.applications.values;
        if (!chosen || entries.length === 0)
            return null;
        const own = entries.filter(entry => entry.categories.includes("X-YuOS-Locked")).map(entry => entry.id);
        const ids = [...own, ...chosen].map(id => Quiet.dockId(id));
        return [...new Set(ids)].filter(id => id && !unlocked.includes(id));
    }
    readonly property string classes: locked ? luaList(locked) : ""
    // The App the password was last asked for.
    property string asking: ""

    // Every window class an App may have.
    function classesOf(id: string): var {
        return Quiet.matchClassesFor(id, null).map(name => name.toLowerCase());
    }

    // The locked App with this id or window class, or "". Two Apps can share a class.
    function lockedApp(name: string): string {
        const names = classesOf(name);
        return locked?.find(id => classesOf(id).some(own => names.includes(own))) ?? "";
    }

    function isLocked(name: string): bool {
        return lockedApp(name) !== "";
    }

    // For a notification or widget, which knows its App by the id in app.json or only by its name.
    function hides(appId: string, appName: string): bool {
        // "yuos-voice-memos" opens as com.yuos.VoiceMemos.
        const plain = name => name.toLowerCase().split(".").pop().replace(/^yuos-|-/g, "");
        return isLocked(appId)
            || (locked?.some(id => Quiet.title(id) === appName || [appId, appName].map(plain).includes(plain(id))) ?? false);
    }

    function windowsOf(id: string): var {
        const names = classesOf(id);
        return Hypr.desktop.windows.filter(window => names.includes(window.lastIpcObject.class.toLowerCase()));
    }

    function luaList(ids: var): string {
        const names = new Set([].concat(...ids.map(classesOf)));
        return `{ ${[...names].map(name => JSON.stringify(name)).join(", ")} }`;
    }

    // Brings the windows of `opened` back.
    function apply(opened: var): void {
        if (classes)
            compositor.exec(["/usr/bin/hyprctl", "eval", `_G.yuos_lock_apps(${classes}, ${luaList(opened)})`]);
    }

    // Asks for the password of a locked App, and opens it.
    function ask(name: string): void {
        const id = lockedApp(name);
        if (check.running || !id)
            return;
        asking = id;
        check.stdinEnabled = true;
        check.running = true;
    }

    // The owner gave their password for this App to something else, such as Yu.
    function open(name: string): void {
        const id = lockedApp(name);
        if (id)
            unlocked = [...unlocked, id];
    }

    // Later, because the Apps arrive one by one.
    onClassesChanged: Qt.callLater(apply, [])

    Process {
        id: compositor
    }

    Process {
        id: check

        command: ["/usr/local/bin/yu", "__gui-confirm-owner", "--request-stdin"]
        stdout: StdioCollector { id: answer }

        onStarted: {
            write(JSON.stringify({ reason: Tr.tr("Enter your sign-in password to open it.") }));
            stdinEnabled = false;
        }
        onExited: exitCode => {
            if (exitCode !== 0) {
                Toaster.toast(Quiet.title(root.asking), Tr.tr("Your password could not be checked."), "error");
            } else if (JSON.parse(answer.text).confirmed) {
                root.unlocked = [...root.unlocked, root.asking];
                Qt.callLater(root.apply, [root.asking]);
                if (root.windowsOf(root.asking).length === 0)
                    Quiet.activate(root.asking);
            }
        }
    }

    // The compositor kept a window of a locked App from showing.
    Socket {
        path: `${Quickshell.env("XDG_RUNTIME_DIR")}/hypr/${Quickshell.env("HYPRLAND_INSTANCE_SIGNATURE")}/.socket2.sock`
        connected: true
        parser: SplitParser {
            onRead: line => {
                if (line.startsWith("custom>>yuos-lock:"))
                    root.ask(line.slice("custom>>yuos-lock:".length));
            }
        }
    }

    // An App locks again when its last window closes, or was out of sight for five minutes.
    Variants {
        model: root.unlocked

        Timer {
            required property string modelData
            readonly property var windows: root.windowsOf(modelData)
            readonly property bool inView: windows.some(window => window.workspace && window.workspace === window.monitor?.activeWorkspace)
            property bool opened: false

            // Some Apps close one window just before they open the next.
            interval: opened && windows.length === 0 ? 3000 : 300000
            running: !inView
            onWindowsChanged: opened = opened || windows.length > 0
            onTriggered: root.unlocked = root.unlocked.filter(id => id !== modelData)
        }
    }

    IdleMonitor {
        enabled: root.unlocked.length > 0
        timeout: 300
        onIsIdleChanged: {
            if (isIdle)
                root.unlocked = [];
        }
    }

    Connections {
        target: ScreenLock

        function onLockedChanged(): void {
            if (ScreenLock.locked)
                root.unlocked = [];
        }
    }

    // A folder that does not exist yet cannot be watched.
    Process {
        id: folder

        running: true
        command: ["/usr/bin/mkdir", "-p", `${Quickshell.env("HOME")}/.config/yuos`]
    }

    FileView {
        path: folder.running ? "" : `${Quickshell.env("HOME")}/.config/yuos/app-locks.json`
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: {
            const next = JSON.parse(text());
            // An App in use while it is chosen stays open until it is closed or left alone.
            const inUse = next.filter(id => root.chosen && !root.chosen.includes(id) && root.windowsOf(id).length > 0);
            root.unlocked = [...root.unlocked, ...inUse.map(id => Quiet.dockId(id))];
            root.chosen = next;
        }
        onLoadFailed: root.chosen = []
    }
}
