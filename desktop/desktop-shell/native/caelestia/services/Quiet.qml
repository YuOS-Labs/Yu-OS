pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Caelestia
import Caelestia.I18n

Singleton {
    id: root

    readonly property list<string> themeOrder: ["obsidian", "tokyonight", "catppuccin", "daylight"]
    readonly property string themePreset: {
        const preset = preferences.themePreset;
        if (themeOrder.includes(preset))
            return preset;
        return preferences.appearance === "light" ? "daylight" : "obsidian";
    }
    readonly property var palettes: ({
        obsidian: {
            label: "Obsidian",
            light: false,
            panel: "#f211141c",
            panelTop: "#eb0c0f15",
            ink: "#eef2f7",
            dim: "#9ea8b8",
            line: "#24ffffff",
            floatingLine: "#38ffffff",
            field: "#1affffff",
            selected: "#28ffffff",
            pressed: "#38ffffff",
            accent: "#005cfe"
        },
        tokyonight: {
            label: "TokyoNight",
            light: false,
            panel: "#f21a1b26",
            panelTop: "#eb16161e",
            ink: "#c0caf5",
            dim: "#7aa2f7",
            line: "#26a9b1d6",
            floatingLine: "#3b7aa2f7",
            field: "#2224283b",
            selected: "#33414868",
            pressed: "#42565f89",
            accent: "#7aa2f7"
        },
        catppuccin: {
            label: "Catppuccin",
            light: false,
            panel: "#f21e1e2e",
            panelTop: "#eb181825",
            ink: "#cdd6f4",
            dim: "#a6adc8",
            line: "#26cdd6f4",
            floatingLine: "#3b89b4fa",
            field: "#22313244",
            selected: "#3345475a",
            pressed: "#42585b70",
            accent: "#89b4fa"
        },
        daylight: {
            label: "Daylight",
            light: true,
            panel: "#f8f7f8fa",
            panelTop: "#ebfbfcfd",
            ink: "#19202b",
            dim: "#5a6270",
            line: "#dde2e8",
            floatingLine: "#cfd6df",
            field: "#eef1f5",
            selected: "#e2e7ee",
            pressed: "#d5dce5",
            accent: "#005cfe"
        }
    })
    readonly property var activePalette: palettes[themePreset] ?? palettes.obsidian
    readonly property string themeLabel: activePalette.label
    readonly property bool light: activePalette.light
    readonly property color panel: activePalette.panel
    readonly property color panelTop: activePalette.panelTop
    readonly property color ink: activePalette.ink
    readonly property color dim: activePalette.dim
    readonly property color line: activePalette.line
    readonly property color floatingLine: activePalette.floatingLine
    readonly property color field: activePalette.field
    readonly property color selected: activePalette.selected
    readonly property color pressed: activePalette.pressed
    readonly property color accent: activePalette.accent
    readonly property string barPosition: {
        const pos = (preferences.barPosition || "top").toLowerCase();
        return (pos === "bottom" || pos === "left" || pos === "right") ? pos : "top";
    }
    readonly property bool barVertical: barPosition === "left" || barPosition === "right"

    property bool reordering: false
    readonly property list<string> defaultPins: [
        DesktopMenu.files,
        DesktopMenu.browser,
        DesktopMenu.terminal,
        DesktopMenu.store,
        DesktopMenu.launcher
    ]
    readonly property list<string> pins: {
        const valid = preferences.pins.filter(id => /^[A-Za-z0-9][A-Za-z0-9._-]{0,254}$/.test(id));
        return [...new Set(valid)].slice(0, 24);
    }
    readonly property var byDesktopId: new Map(DesktopEntries.applications.values
        .map(entry => [entry.id, entry]))
    readonly property var byLowerId: new Map(DesktopEntries.applications.values
        .map(entry => [entry.id.toLowerCase(), entry]))
    readonly property var byStartupClass: new Map(DesktopEntries.applications.values
        .filter(entry => entry.startupClass)
        .map(entry => [entry.startupClass.toLowerCase(), entry]))

    readonly property ListModel dock: ListModel {}

    readonly property var dockWindows: {
        const windows = new Map();
        for (const window of Hypr.toplevels.values) {
            const id = dockId(window.lastIpcObject.class);
            if (id && (!windows.has(id) || window.active))
                windows.set(id, window);
        }
        return windows;
    }

    readonly property var dockRows: {
        const running = new Set(Hypr.desktop.runningApps
            .filter(id => !id.startsWith("com.yuos.Settings.")));
        const rows = new Map();
        for (const id of new Set([...pins, ...running, ...dockWindows.keys()])) {
            const window = dockWindows.get(id);
            if (pins.includes(id) || window || (running.has(id) && desktopEntry(id))) {
                rows.set(id, {
                    desktopId: id,
                    appRunning: running.has(id) || !!window,
                    focusedOutput: window?.active ? (window.monitor?.name ?? "") : ""
                });
            }
        }
        return rows;
    }

    readonly property string pendingDockId: {
        const identifier = Hypr.pendingFocusId;
        if (!identifier)
            return "";
        const window = Hypr.toplevels.values.find(window => window.identifier === identifier);
        return window ? dockId(window.lastIpcObject.class) : "";
    }

    onDockRowsChanged: Qt.callLater(syncDock)
    Component.onCompleted: Qt.callLater(syncDock)

    function syncDock(): void {
        if (reordering)
            return;
        for (let i = dock.count - 1; i >= 0; --i) {
            if (!dockRows.has(dock.get(i).desktopId))
                dock.remove(i);
        }

        let index = 0;
        for (const row of dockRows.values()) {
            let existing = index;
            while (existing < dock.count && dock.get(existing).desktopId !== row.desktopId)
                ++existing;
            if (existing === dock.count) {
                dock.insert(index, row);
            } else {
                if (existing !== index)
                    dock.move(existing, index, 1);
                const current = dock.get(index);
                if (current.appRunning !== row.appRunning || current.focusedOutput !== row.focusedOutput)
                    dock.set(index, { appRunning: row.appRunning, focusedOutput: row.focusedOutput });
            }
            ++index;
        }
    }

    function dockId(app: string): string {
        if (!app || app === DesktopMenu.agent || app === "YuOS-Agent" || app === "yuos-desktop-reviews")
            return "";
        const lower = app.toLowerCase();
        if (lower === "helium" || lower === "helium-browser" || lower === "chromium" || lower === "com.yuos.browser")
            return DesktopMenu.browser;
        return desktopEntry(app)?.id
            ?? byLowerId.get(lower)?.id
            ?? byStartupClass.get(lower)?.id
            ?? (/^[A-Za-z0-9][A-Za-z0-9._-]{0,254}$/.test(app) ? app : "");
    }

    function desktopEntry(desktopId: string): DesktopEntry {
        // The index notifies when the initial scan or a later App install adds an entry.
        return byDesktopId.get(desktopId) ?? DesktopEntries.byId(desktopId);
    }

    function windowsFor(desktopId: string): list<var> {
        if (!desktopId)
            return [];
        return Hypr.toplevels.values.filter(w => dockId(w.lastIpcObject?.class ?? "") === desktopId);
    }

    function waylandToplevelFor(window: var): var {
        if (!window)
            return null;
        const winCls = `${window.lastIpcObject?.class ?? ""}`.toLowerCase();
        const winDock = dockId(window.lastIpcObject?.class ?? "").toLowerCase();
        const winTitle = `${window.title ?? ""}`;
        const list = ToplevelManager.toplevels?.values ?? [];
        for (const tl of list) {
            const tlCls = `${tl.appId ?? ""}`.toLowerCase();
            const tlDock = dockId(tl.appId ?? "").toLowerCase();
            if ((tlCls === winCls || (winDock && tlDock === winDock)) && tl.title === winTitle)
                return tl;
        }
        for (const tl of list) {
            const tlCls = `${tl.appId ?? ""}`.toLowerCase();
            const tlDock = dockId(tl.appId ?? "").toLowerCase();
            if (tlCls === winCls || (winDock && tlDock === winDock))
                return tl;
        }
        return null;
    }

    function title(desktopId: string): string {
        if (desktopId === DesktopMenu.launcher)
            return Tr.tr("Launcher");
        if (desktopId === DesktopMenu.store)
            return Tr.tr("App Store");
        if (desktopId === DesktopMenu.terminal)
            return Tr.tr("Terminal");
        if (desktopId === DesktopMenu.browser)
            return Tr.tr("Helium");
        const entry = desktopEntry(desktopId);
        if (entry)
            return entry.name;
        if (desktopId === DesktopMenu.files)
            return Tr.tr("Files");
        return desktopId;
    }

    function icon(desktopId: string): url {
        if (desktopId === DesktopMenu.files)
            return Quickshell.shellPath("assets/dock/files.svg");
        if (desktopId === DesktopMenu.browser)
            return Quickshell.shellPath("assets/dock/browser.svg");
        if (desktopId === DesktopMenu.terminal)
            return Quickshell.shellPath("assets/dock/terminal.svg");
        if (desktopId === DesktopMenu.store)
            return Quickshell.shellPath("assets/dock/store.svg");
        if (desktopId === DesktopMenu.launcher)
            return Quickshell.shellPath("assets/dock/launcher.svg");
        if (desktopId === "com.yuos.Settings")
            return Quickshell.shellPath("assets/dock/settings.svg");
        if (desktopId === "com.yuos.Edit")
            return Quickshell.shellPath("assets/dock/edit.svg");
        if (desktopId === "com.yuos.Screenshot")
            return Quickshell.shellPath("assets/dock/screenshot.svg");
        if (desktopId === "com.yuos.Player")
            return Quickshell.shellPath("assets/dock/player.svg");
        if (desktopId === "com.yuos.Office")
            return Quickshell.shellPath("assets/dock/office.svg");
        if (desktopId === "com.yuos.Calendar" || desktopId === "com.yuos.PanelCalendarButton")
            return Quickshell.shellPath("assets/dock/calendar.svg");
        if (desktopId === "com.yuos.Mail" || desktopId === "thunderbird" || desktopId === "org.mozilla.Thunderbird")
            return Quickshell.shellPath("assets/dock/mail.svg");
        const entry = desktopEntry(desktopId);
        if (entry?.icon)
            return Quickshell.iconPath(entry.icon, "application-x-executable");
        return Quickshell.iconPath(desktopId, "application-x-executable");
    }

    function activate(desktopId: string): void {
        if (desktopId === DesktopMenu.agent) {
            for (const window of Hypr.toplevels.values) {
                const cls = window.lastIpcObject.class;
                if (cls === DesktopMenu.agent || cls === "YuOS-Agent") {
                    Hypr.act("focus", window.identifier, "");
                    return;
                }
            }
            DesktopMenu.launch(DesktopMenu.agent);
            return;
        }
        if (desktopId === "com.yuos.Settings" || desktopId.startsWith("com.yuos.Settings.")) {
            for (const window of Hypr.toplevels.values) {
                const cls = window.lastIpcObject.class;
                if (cls === "com.yuos.Settings" || cls === "yuos-settings" || cls.startsWith("com.yuos.Settings.")) {
                    Hypr.act("focus", window.identifier, "");
                    return;
                }
            }
        }
        // Resolve the current target even when the visible roles have not changed.
        const window = dockWindows.get(desktopId);
        if (window)
            Hypr.act("focus", window.identifier, "");
        else if (desktopId !== DesktopMenu.launcher || !Hypr.desktop.runningApps.includes(desktopId))
            DesktopMenu.activate(desktopId);
    }

    function togglePin(id: string): void {
        if (pins.includes(id))
            preferences.pins = pins.filter(pin => pin !== id);
        else if (pins.length < 24 && (desktopEntry(id) || dockRows.has(id)))
            preferences.pins = [...pins, id];
    }

    function moveItem(fromIndex: int, toIndex: int): void {
        if (fromIndex === toIndex || fromIndex < 0 || toIndex < 0
            || fromIndex >= dock.count || toIndex >= dock.count)
            return;
        dock.move(fromIndex, toIndex, 1);
    }

    function commitOrder(movedId: string): void {
        const pinnedSet = new Set(pins);
        if (movedId && !pinnedSet.has(movedId) && pinnedSet.size < 24)
            pinnedSet.add(movedId);
        const ordered = [];
        for (let i = 0; i < dock.count; ++i) {
            const id = dock.get(i).desktopId;
            if (pinnedSet.has(id))
                ordered.push(id);
        }
        preferences.pins = ordered;
        Qt.callLater(syncDock);
    }

    function toggleAppearance(): void {
        setAppearance(!light);
    }

    function setAppearance(light: bool): void {
        preferences.appearance = light ? "light" : "dark";
        preferences.themePreset = light ? "daylight" : "obsidian";
    }

    function setThemePreset(name: string): void {
        if (!themeOrder.includes(name))
            return;
        preferences.themePreset = name;
        preferences.appearance = name === "daylight" ? "light" : "dark";
    }

    function cycleThemePreset(): void {
        const idx = themeOrder.indexOf(themePreset);
        const next = themeOrder[(idx + 1) % themeOrder.length];
        setThemePreset(next);
    }

    FileView {
        id: file

        readonly property string directory: Quickshell.env("YUOS_DATA_DIR") || ""
        path: directory ? `${directory}/quiet-desktop.json` : ""
        watchChanges: true
        onFileChanged: reload()
        onAdapterUpdated: {
            if (directory)
                writeAdapter();
        }
        onSaveFailed: Toaster.toast(Tr.tr("Desktop preferences not saved"),
            Tr.tr("Your changes apply for this session only."), "error")

        JsonAdapter {
            id: preferences

            property list<string> pins: [
                DesktopMenu.files,
                DesktopMenu.browser,
                DesktopMenu.terminal,
                DesktopMenu.store,
                DesktopMenu.launcher
            ]
            property string appearance: "dark"
            property string themePreset: ""
            property string barPosition: "top"
        }
    }
}
