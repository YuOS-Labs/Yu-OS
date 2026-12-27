pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Services.SystemTray
import Quickshell.Wayland
import Caelestia
import Caelestia.I18n

Singleton {
    id: root

    readonly property list<string> themeOrder: ["light", "dark"]
    readonly property string themePreset: {
        const ba = `${preferences.barAppearance || ""}`.toLowerCase();
        if (ba === "light" || ba === "dark")
            return ba;
        const preset = `${preferences.themePreset || ""}`.toLowerCase();
        if (preset === "daylight" || preset === "light")
            return "light";
        if (preset === "obsidian" || preset === "dark" || preset === "tokyonight" || preset === "catppuccin")
            return "dark";
        return preferences.appearance === "light" ? "light" : "dark";
    }
    readonly property var palettes: ({
        dark: {
            label: "Dark",
            light: false,
            panel: "#f2161618",
            panelTop: "#eb101012",
            ink: "#f3f3f5",
            dim: "#acadb5",
            line: "#24ffffff",
            floatingLine: "#38ffffff",
            field: "#1affffff",
            selected: "#28ffffff",
            pressed: "#38ffffff",
            accent: "#005cfe"
        },
        light: {
            label: "Light",
            light: true,
            panel: "#f8f8f8f9",
            panelTop: "#ebfcfcfd",
            ink: "#17181c",
            dim: "#5f626b",
            line: "#1a17181c",
            floatingLine: "#2917181c",
            field: "#0f17181c",
            selected: "#1c17181c",
            pressed: "#2917181c",
            accent: "#005cfe"
        }
    })
    // The palette in view. ThemeReveal changes it once it has a picture of the one before.
    property string shownPreset: "dark"
    readonly property var activePalette: palettes[shownPreset] ?? palettes.dark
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
    // The accent for thin lines and text, which need more light on dark glass.
    readonly property color accentInk: light ? accent : "#5e9bff"
    readonly property string barPosition: {
        const pos = (preferences.barPosition || "top").toLowerCase();
        return (pos === "bottom" || pos === "left" || pos === "right") ? pos : "top";
    }
    readonly property string primaryDisplayName: {
        const selected = `${preferences.primaryDisplayName || ""}`;
        return Screens.screens.some(screen => screen.name === selected)
            ? selected
            : (Screens.screens[0]?.name ?? "");
    }
    readonly property bool barVertical: barPosition === "left" || barPosition === "right"
    readonly property bool barFloating: preferences.barFloating !== false
    readonly property int barEdgeGap: {
        if (!barFloating)
            return 0;
        const n = Number(preferences.barEdgeGap);
        return Math.max(0, Math.min(24, isFinite(n) ? Math.round(n) : 10));
    }
    readonly property bool barMagnify: preferences.barMagnify !== false
    readonly property string longRightPress: preferences.longRightPress || "translate"
    readonly property string longRightPressLanguage: preferences.longRightPressLanguage || "Simplified Chinese"
    readonly property string longRightPressPrompt: preferences.longRightPressPrompt || ""
    // Apps that have notified, listed under Notifications in Settings, which mutes them here.
    readonly property var notificationApps: preferences.notificationApps ?? []
    readonly property list<string> mutedNotificationApps: preferences.mutedNotificationApps

    function rememberNotificationApp(name: string, desktopId: string, icon: string): void {
        if (!name || notificationApps.some(app => app.name === name))
            return;
        const entry = desktopId ? desktopEntry(dockId(desktopId)) : null;
        preferences.notificationApps = [...notificationApps, { name, icon: entry?.icon || icon || "" }];
    }

    // 0 while the app may notify, Infinity if it is turned off.
    function notificationsMutedUntil(name: string): real {
        if (mutedNotificationApps.includes(name))
            return Infinity;
        const until = notificationApps.find(app => app.name === name)?.mutedUntil ?? 0;
        return until > Date.now() ? until : 0;
    }

    function muteNotifications(name: string, until: real): void {
        const off = until === Infinity;
        const others = mutedNotificationApps.filter(app => app !== name);
        preferences.mutedNotificationApps = off ? [...others, name] : others;
        preferences.notificationApps = notificationApps.map(app =>
            app.name === name ? Object.assign({}, app, { mutedUntil: off ? 0 : until }) : app);
    }

    readonly property bool barLiveIsland: preferences.barLiveIsland !== false
    readonly property bool barLiquidGlass: preferences.barLiquidGlass !== false
    readonly property bool barGenie: preferences.barGenie !== false && !Motion.reduced
    readonly property bool barDockWidgets: preferences.barDockWidgets !== false
    readonly property var systemWidgetIds: [
        "clock",
        "world_clock",
        "weather",
        "cpu_sparkline",
        "net_sparkline",
        "dot_progress",
        "now_playing",
        "pomodoro",
        "quick_actions"
    ]
    readonly property var allDockWidgetIds: [
        "weather",
        "cpu_sparkline",
        "net_sparkline",
        "dot_progress",
        "now_playing",
        "pomodoro",
        "quick_actions"
    ]
    function normalizeWidgetKey(rawId: string): string {
        const id = `${rawId || ""}`.trim();
        return id === "media" ? "now_playing" : id;
    }
    function isValidWidgetKey(rawId: string): bool {
        const id = normalizeWidgetKey(rawId);
        if (systemWidgetIds.includes(id))
            return true;
        return /^[A-Za-z0-9][A-Za-z0-9._-]{0,254}:[a-z][a-z0-9_-]{0,63}$/.test(id);
    }
    readonly property var activeDockWidgets: {
        const raw = preferences.dockWidgets;
        if (raw === undefined || raw === null)
            return allDockWidgetIds;
        const seen = new Set();
        const out = [];
        for (let i = 0; i < raw.length; ++i) {
            const id = normalizeWidgetKey(`${raw[i] || ""}`);
            if (isValidWidgetKey(id) && !seen.has(id)) {
                seen.add(id);
                out.push(id);
            }
        }
        return out;
    }
    readonly property string dockWeatherUnit: `${preferences.dockWeatherUnit || "c"}`.toLowerCase() === "f" ? "f" : "c"
    readonly property string dockWeatherLocation: `${preferences.dockWeatherLocation || ""}`.trim()
    readonly property string dockSysMetric: `${preferences.dockSysMetric || "cpu"}`.toLowerCase() === "ram" ? "ram" : "cpu"
    readonly property string dockProgressMode: {
        const m = `${preferences.dockProgressMode || "year"}`.toLowerCase();
        return (m === "month" || m === "day") ? m : "year";
    }
    readonly property int dockPomodoroMinutes: {
        const v = Math.round(Number(preferences.dockPomodoroMinutes) || 25);
        return Math.max(1, Math.min(180, v));
    }
    readonly property string barAlignment: (preferences.barAlignment || "left").toLowerCase() === "center" ? "center" : "left"
    readonly property int barHeight: Math.max(36, Math.min(64, Math.round(Number(preferences.barHeight) || 48)))
    readonly property int barReservedExtent: barAutoHide ? 0 : (barHeight + barEdgeGap)
    readonly property string barIconSize: {
        const sz = (preferences.barIconSize || "medium").toLowerCase();
        return (sz === "small" || sz === "large") ? sz : "medium";
    }
    readonly property int barIconPx: barIconSize === "small" ? 24 : (barIconSize === "large" ? 36 : 30)
    readonly property bool barAutoHide: Boolean(preferences.barAutoHide)
    readonly property bool barShowAllDisplays: preferences.barAllDisplays
    readonly property real barOpacity: {
        const v = Number(preferences.barOpacity);
        return isFinite(v) && v > 0 ? Math.max(0.5, Math.min(1.0, v)) : 0.94;
    }
    readonly property bool barShowAgent: preferences.barShowAgent !== false
    readonly property bool barShowMedia: preferences.barShowMedia !== false
    readonly property bool barShowBadges: preferences.barShowBadges !== false
    readonly property bool barShowSeconds: Boolean(preferences.barShowSeconds)
    readonly property bool barShowDate: preferences.barShowDate !== false
    readonly property bool barShowBatteryPercent: preferences.barShowBatteryPercent !== false

    readonly property var barPalette: activePalette
    readonly property color barPanel: Qt.alpha(barPalette.panel, barOpacity)
    readonly property color barPanelTop: Qt.alpha(barPalette.panelTop, barOpacity)
    readonly property real glassAlphaScale: barOpacity / 0.94
    readonly property color glassSurfaceTop: barPalette.light
        ? Qt.rgba(0.988, 0.988, 0.988, Math.max(0.22, Math.min(0.95, 0.62 * glassAlphaScale)))
        : Qt.rgba(0.11, 0.115, 0.13, Math.max(0.22, Math.min(0.95, 0.60 * glassAlphaScale)))
    readonly property color glassSurfaceBottom: barPalette.light
        ? Qt.rgba(0.962, 0.962, 0.962, Math.max(0.18, Math.min(0.90, 0.52 * glassAlphaScale)))
        : Qt.rgba(0.08, 0.085, 0.10, Math.max(0.18, Math.min(0.90, 0.52 * glassAlphaScale)))
    // What floats above the desktop: menus, panels, notifications, labels.
    readonly property color glass: light
        ? Qt.rgba(0.988, 0.988, 0.992, Math.max(0.50, Math.min(0.96, 0.78 * glassAlphaScale)))
        : Qt.rgba(0.105, 0.11, 0.128, Math.max(0.50, Math.min(0.96, 0.78 * glassAlphaScale)))
    // Corners stay concentric: what sits inside is rounder by its distance from the edge.
    readonly property int panelRadius: 22
    readonly property int panelPadding: 10
    readonly property int tileRadius: 12
    readonly property int menuRadius: 12
    readonly property int menuPadding: 5
    readonly property int rowRadius: 7
    readonly property color barInk: barPalette.ink
    readonly property color barDim: barPalette.dim
    readonly property color barLine: barPalette.line
    readonly property color barField: barPalette.field
    readonly property color barSelected: barPalette.selected
    readonly property color barPressed: barPalette.pressed
    readonly property color barAccent: barPalette.accent
    // Lists read back from the preferences file are Qt sequences, which Array.isArray rejects.
    readonly property var widgetLayouts: JSON.parse(JSON.stringify(preferences.widgetLayouts ?? {}))

    property bool reordering: false
    readonly property string runtimeDir: Quickshell.env("XDG_RUNTIME_DIR") || ""
    readonly property string _agentInstanceTag: `${Date.now().toString(36)}-${Math.floor(Math.random() * 1e6).toString(36)}`
    readonly property string agentVoiceSocketPath: runtimeDir ? `${runtimeDir}/yuos-agent-panel-${_agentInstanceTag}.sock` : ""
    property string agentVoicePhase: "idle"
    property real agentVoicePeak: 0.0
    readonly property bool agentVoiceActive: agentVoicePhase !== "idle"
    // Agent avatar chosen in the Agent UI settings; empty keeps the Yu mark.
    property string agentAvatarId: ""
    property var agentAvatarCatalog: ({ outline: "#1E1B2E", mouthOpen: "#9F1239", avatars: [] })
    readonly property var agentAvatar: agentAvatarCatalog.avatars.find(a => a.id === agentAvatarId) ?? null
    property string _lastAgentAnchorJson: ""
    property var _agentAnchors: ({})
    property var _activeVoiceSocket: null

    onPrimaryDisplayNameChanged: writeAgentAnchors()
    onBarShowAllDisplaysChanged: writeAgentAnchors()

    function updateAgentAnchor(screenName: string, anchor: var): void {
        if (!runtimeDir || !screenName)
            return;
        const anchors = Object.assign({}, _agentAnchors);
        anchors[screenName] = Object.assign({}, anchor, {
            screenName,
            socket: agentVoiceSocketPath
        });
        _agentAnchors = anchors;
        writeAgentAnchors();
    }

    function writeAgentAnchors(): void {
        if (!runtimeDir)
            return;
        const screens = {};
        for (const screen of Screens.screens) {
            const anchor = _agentAnchors[screen.name];
            if (anchor && (barShowAllDisplays || screen.name === primaryDisplayName))
                screens[screen.name] = anchor;
        }
        const json = JSON.stringify({
            primaryScreenName: primaryDisplayName,
            screens
        });
        if (json === _lastAgentAnchorJson)
            return;
        _lastAgentAnchorJson = json;
        agentAnchorFile.setText(json);
    }

    function applyAgentVoiceLine(sock: var, line: string): void {
        const trimmed = (line || "").trim();
        if (!trimmed)
            return;
        try {
            const msg = JSON.parse(trimmed);
            const p = msg.phase;
            if (p === "listening" || p === "thinking" || p === "speaking" || p === "idle") {
                _activeVoiceSocket = sock;
                agentVoicePhase = p;
                const pk = Number(msg.peak);
                agentVoicePeak = (p === "listening" && isFinite(pk)) ? Math.max(0.0, Math.min(1.0, pk)) : 0.0;
            }
        } catch (err) {}
    }

    readonly property list<string> defaultPins: [
        DesktopMenu.files,
        DesktopMenu.launchpad,
        DesktopMenu.browser,
        DesktopMenu.terminal,
        DesktopMenu.store,
        DesktopMenu.launcher
    ]
    readonly property list<string> pins: {
        const raw = preferences.pins ?? [];
        const valid = raw
            .filter(id => typeof id === "string" && id.trim().length > 0 && id.length <= 255)
            .map(id => dockId(id) || id);
        const deduped = [...new Set(valid)].slice(0, 24);
        if (deduped.length === 0)
            return defaultPins;
        // Launchpad is always in the Dock, also for pins saved before it existed.
        if (!deduped.includes(DesktopMenu.launchpad))
            deduped.splice(1, 0, DesktopMenu.launchpad);
        return deduped;
    }
    readonly property var byDesktopId: new Map(DesktopEntries.applications.values
        .map(entry => [entry.id, entry]))
    readonly property var byLowerId: new Map(DesktopEntries.applications.values
        .map(entry => [entry.id.toLowerCase(), entry]))
    readonly property var byStartupClass: new Map(DesktopEntries.applications.values
        .filter(entry => entry.startupClass)
        .map(entry => [entry.startupClass.toLowerCase(), entry]))
    // A pinned App stays out of the dock until it is installed.
    readonly property var installedDockIds: new Set(DesktopEntries.applications.values
        .map(entry => dockId(entry.id))
        .filter(id => id))

    readonly property ListModel dock: ListModel {}
    property var runtimeIcons: ({})

    readonly property var dockWindows: {
        // Track activeToplevel so bindings re-evaluate immediately when focus changes.
        const active = (typeof ToplevelManager !== "undefined" && ToplevelManager) ? ToplevelManager.activeToplevel : null;
        const windows = new Map();
        const wlList = (typeof ToplevelManager !== "undefined" && ToplevelManager?.toplevels?.values) ? ToplevelManager.toplevels.values : [];
        for (const tl of wlList) {
            const id = toplevelDockId(tl);
            if (id && (!windows.has(id) || tl.activated || tl === active))
                windows.set(id, tl);
        }
        const hyprList = Hypr.toplevels?.values ?? [];
        for (const w of hyprList) {
            const cls = w?.lastIpcObject?.class ?? "";
            const id = cls ? dockId(cls) : (w?.title ? dockId(w.title) : "");
            if (id && !windows.has(id))
                windows.set(id, { appId: cls, title: w.title ?? "", activated: !!w.active, _hyprId: w.identifier ?? "" });
        }
        return windows;
    }

    readonly property var dockRows: {
        const active = (typeof ToplevelManager !== "undefined" && ToplevelManager) ? ToplevelManager.activeToplevel : null;
        const activeId = toplevelDockId(active);
        const rows = new Map();
        for (const id of new Set([...pins, ...dockWindows.keys()])) {
            const tl = dockWindows.get(id);
            const installed = id === DesktopMenu.launchpad || installedDockIds.has(id) || !!desktopEntry(id);
            if ((pins.includes(id) && installed) || tl) {
                rows.set(id, {
                    desktopId: id,
                    appRunning: !!tl,
                    appActive: !!tl && (!!tl.activated || id === activeId)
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

    function saveWidgetLayout(screenName: string, widgets: var): void {
        const next = Object.assign({}, widgetLayouts);
        next[screenName] = widgets;
        preferences.widgetLayouts = next;
    }

    onDockWindowsChanged: Qt.callLater(refreshRuntimeIcons)
    onDockRowsChanged: Qt.callLater(syncDock)
    onByDesktopIdChanged: Qt.callLater(refreshWebShortcutIcons)
    Component.onCompleted: {
        Qt.callLater(syncDock);
        Qt.callLater(refreshRuntimeIcons);
        Qt.callLater(refreshWebShortcutIcons);
    }

    function refreshRuntimeIcons(): void {
        if (!runtimeIconsProc.running)
            runtimeIconsProc.running = true;
    }

    function refreshWebShortcutIcons(): void {
        if (!webShortcutIconsProc.running)
            webShortcutIconsProc.running = true;
    }

    Process {
        id: webShortcutIconsProc

        command: ["/usr/bin/python3", Quickshell.shellPath("utils/scripts/web_shortcut_icons.py")]
    }

    Process {
        id: runtimeIconsProc

        command: ["/usr/bin/python3", Quickshell.shellPath("utils/scripts/runtime_icons.py")]
        stdout: StdioCollector { id: runtimeIconsOut }
        onExited: exitCode => {
            if (exitCode !== 0)
                return;
            try {
                const parsed = JSON.parse(runtimeIconsOut.text);
                if (parsed && typeof parsed === "object")
                    root.runtimeIcons = parsed;
            } catch (error) {}
        }
    }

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
                if (current.appRunning !== row.appRunning)
                    dock.setProperty(index, "appRunning", row.appRunning);
                if (current.appActive !== row.appActive)
                    dock.setProperty(index, "appActive", row.appActive);
            }
            ++index;
        }
    }

    function dockId(app: string): string {
        if (!app)
            return "";
        const trimmed = `${app}`.trim().replace(/\.desktop$/i, "");
        const lower = trimmed.toLowerCase();
        if (!lower || lower === "com.yuos.agent" || lower === "yuos-agent" || lower === "yuos-agent-ui"
            || lower === "yuos-desktop-reviews" || lower.startsWith("xdg-desktop-portal"))
            return "";
        const builtinAliases = {
            "yuos-term": "com.yuos.Term",
            "com.yuos.term": "com.yuos.Term",
            "yuos-files": "com.yuos.Files",
            "com.yuos.files": "com.yuos.Files",
            "yuos-store": "com.yuos.Store",
            "com.yuos.store": "com.yuos.Store",
            "yuos-settings": "com.yuos.Settings",
            "com.yuos.settings": "com.yuos.Settings",
            "yuos-launcher": "com.yuos.Launcher",
            "com.yuos.launcher": "com.yuos.Launcher",
            "yuos-launchpad": "com.yuos.Launchpad",
            "com.yuos.launchpad": "com.yuos.Launchpad",
            "yuos-edit": "com.yuos.Edit",
            "com.yuos.edit": "com.yuos.Edit",
            "yuos-player": "com.yuos.Player",
            "yuos-media-player": "com.yuos.Player",
            "com.yuos.player": "com.yuos.Player",
            "yuos-screenshot": "com.yuos.Screenshot",
            "yuos-screenshots": "com.yuos.Screenshot",
            "com.yuos.screenshot": "com.yuos.Screenshot",
            "com.yuos.screenshots": "com.yuos.Screenshot",
            "yuos-office": "com.yuos.Office",
            "com.yuos.office": "com.yuos.Office",
            "yuos-calendar": "com.yuos.Calendar",
            "com.yuos.calendar": "com.yuos.Calendar",
            "yuos-mail": "com.yuos.Mail",
            "com.yuos.mail": "com.yuos.Mail",
            "workspace": "com.yuos.Workspace",
            "yuos-workspace": "com.yuos.Workspace",
            "com.yuos.workspace": "com.yuos.Workspace",
            "chrome-127.0.0.1__email_-default": "com.yuos.Mail",
            "yuos-browser": DesktopMenu.browser,
            "helium": DesktopMenu.browser,
            "helium-browser": DesktopMenu.browser,
            "chromium": DesktopMenu.browser,
            "com.yuos.browser": DesktopMenu.browser
        };
        if (builtinAliases[lower])
            return builtinAliases[lower];
        if (lower.startsWith("chrome-127.0.0.1__email"))
            return "com.yuos.Mail";
        if (lower.startsWith("com.yuos.settings."))
            return "com.yuos.Settings";
        return desktopEntry(trimmed)?.id
            ?? byLowerId.get(lower)?.id
            ?? byStartupClass.get(lower)?.id
            ?? trimmed;
    }

    function toplevelDockId(tl: var): string {
        if (!tl)
            return "";
        const rawApp = `${tl.appId ?? ""}`.trim();
        if (rawApp)
            return dockId(rawApp);
        const rawTitle = `${tl.title ?? ""}`.trim();
        return rawTitle ? dockId(rawTitle) : "";
    }

    function desktopEntry(desktopId: string): DesktopEntry {
        // The index notifies when the initial scan or a later App install adds an entry.
        return byDesktopId.get(desktopId) ?? DesktopEntries.byId(desktopId);
    }

    function windowsFor(desktopId: string): list<var> {
        if (!desktopId)
            return [];
        const list = (typeof ToplevelManager !== "undefined" && ToplevelManager?.toplevels?.values) ? ToplevelManager.toplevels.values : [];
        return list.filter(tl => toplevelDockId(tl) === desktopId);
    }

    function title(desktopId: string): string {
        if (desktopId === DesktopMenu.launchpad)
            return Tr.tr("Launchpad");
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
        if (desktopId === DesktopMenu.launchpad)
            return Quickshell.shellPath("assets/dock/launchpad.svg");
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
        if (desktopId === "com.yuos.Workspace")
            return Quickshell.shellPath("assets/dock/workspace.svg");
        const entry = desktopEntry(desktopId);
        if (entry?.icon) {
            if (entry.icon.startsWith("/"))
                return "file://" + entry.icon;
            const entryIcon = Quickshell.iconPath(entry.icon, true);
            if (entryIcon)
                return entryIcon;
        }
        const direct = Quickshell.iconPath(desktopId, true);
        if (direct)
            return direct;
        const lower = `${desktopId || ""}`.trim().toLowerCase().replace(/\.desktop$/i, "");
        const slug = lower.replace(/\s+/g, "-");
        const slugIcon = slug ? Quickshell.iconPath(slug, true) : "";
        if (slugIcon)
            return slugIcon;
        const rt = root.runtimeIcons;
        if (rt && lower) {
            const compact = lower.replace(/[^a-z0-9]+/g, "");
            const found = rt[lower] || (slug ? rt[slug] : "") || (compact ? rt[compact] : "");
            if (found)
                return found;
        }
        return Quickshell.iconPath("application-x-executable");
    }

    function appIcon(appId: string, appName: string): url {
        const aliases = {
            "email": "com.yuos.mail",
            "yuos-mail": "com.yuos.mail",
            "calendar": "com.yuos.calendar",
            "fs": "com.yuos.files",
            "files": "com.yuos.files",
            "yuos-agent": "com.yuos.agent",
            "yuos-settings": "com.yuos.settings",
            "yuos-term": "com.yuos.terminal",
            "yuos-browser": "helium"
        };
        const rawId = (appId || "").trim().toLowerCase().replace(/\.desktop$/i, "");
        const id = aliases[rawId] ?? rawId;
        const name = (appName || "").trim().toLowerCase();
        const entry = DesktopEntries.applications.values.find(item => {
            const entryId = item.id.toLowerCase().replace(/\.desktop$/i, "");
            return entryId === id
                || entryId === rawId
                || (name && item.name.trim().toLowerCase() === name)
                || (id && item.startupClass?.trim().toLowerCase() === id);
        });
        if (entry)
            return icon(entry.id);

        return Quickshell.iconPath(appId || "", true);
    }

    function supportsNewWindow(desktopId: string): bool {
        const normalized = (dockId(desktopId) || desktopId || "").toLowerCase();
        return normalized !== ""
            && normalized !== "com.yuos.settings"
            && normalized !== "yuos-settings"
            && normalized !== "com.yuos.launchpad"
            && normalized !== "yuos-launchpad"
            && normalized !== "com.yuos.launcher"
            && normalized !== "yuos-launcher";
    }

    function launchNewWindow(desktopId: string): void {
        const normalized = dockId(desktopId) || desktopId;
        if (!normalized)
            return;
        if (!supportsNewWindow(normalized)) {
            activate(normalized);
            return;
        }
        DesktopMenu.launch(normalized);
    }

    function matchClassesFor(desktopId: string, tl: var): list<string> {
        const set = new Set();
        const add = v => {
            const s = `${v || ""}`.trim();
            if (s)
                set.add(s);
        };
        const normalized = dockId(desktopId) || desktopId;
        add(desktopId);
        add(normalized);
        if (tl) {
            add(tl.appId);
            add(tl.lastIpcObject?.class);
        }
        const entry = desktopEntry(normalized) ?? desktopEntry(desktopId);
        if (entry) {
            add(entry.id);
            add(entry.startupClass);
        }
        if (normalized === DesktopMenu.browser) {
            add("helium");
            add("helium-browser");
            add("chromium");
            add("yuos-browser");
        } else if (normalized === DesktopMenu.agent) {
            add("com.yuos.Agent");
            add("yuos-agent");
            add("yuos-agent-ui");
        }
        return [...set];
    }

    function raiseWindow(classes: var, title: string): void {
        const list = (classes || []).filter(c => typeof c === "string" && c.trim().length > 0);
        if (list.length === 0 && !title)
            return;
        const payload = JSON.stringify({ classes: list, title: title || "" });
        raiseWindowProc.exec(["/usr/bin/python3", Quickshell.shellPath("utils/scripts/raise_window.py"), payload]);
    }

    function activateToplevel(tl: var, desktopId: string): void {
        if (tl && typeof tl.activate === "function")
            tl.activate();
        else if (tl && tl._hyprId)
            Hypr.act("focus", tl._hyprId, "");
        raiseWindow(matchClassesFor(desktopId || "", tl), tl?.title || "");
    }

    function activate(desktopId: string): void {
        if (desktopId === DesktopMenu.launchpad || dockId(desktopId) === DesktopMenu.launchpad) {
            ShellState.launchpadToggleRequested();
            return;
        }
        const list = ToplevelManager.toplevels?.values ?? [];
        if (desktopId === DesktopMenu.agent) {
            for (const tl of list) {
                const lower = `${tl.appId ?? ""}`.trim().toLowerCase().replace(/\.desktop$/, "");
                if (lower === "com.yuos.agent" || lower === "yuos-agent" || lower === "yuos-agent-ui") {
                    activateToplevel(tl, DesktopMenu.agent);
                    return;
                }
            }
            DesktopMenu.launch(DesktopMenu.agent);
            return;
        }
        const normalized = dockId(desktopId) || desktopId;
        if (AppLock.isLocked(normalized)) {
            AppLock.ask(normalized);
            return;
        }
        const tl = dockWindows.get(normalized);
        if (tl && (typeof tl.activate === "function" || tl._hyprId))
            activateToplevel(tl, normalized);
        else if (!activateTray(normalized))
            DesktopMenu.activate(normalized);
    }

    // Apps like WeChat destroy their window on close and stay alive in the tray;
    // relaunching them exits silently, so restore through the tray item instead.
    readonly property var trayItems: SystemTray.items.values.filter(i => i.status !== Status.Passive)

    function activateTray(desktopId: string): bool {
        const id = desktopId.toLowerCase().replace(/\.desktop$/, "");
        for (const item of trayItems) {
            if (`${item.id ?? ""}`.toLowerCase() === id) {
                item.activate();
                raiseWindow(matchClassesFor(desktopId, null).concat([`${item.id ?? ""}`, `${item.title ?? ""}`]), "");
                return true;
            }
        }
        return false;
    }

    function togglePin(id: string): void {
        const normalized = dockId(id) || id;
        if (pins.includes(normalized))
            preferences.pins = pins.filter(pin => pin !== normalized);
        else if (pins.length < 24 && (desktopEntry(normalized) || dockRows.has(normalized)))
            preferences.pins = [...pins, normalized];
    }

    // Pin (or move) an app to a dock position; a negative index appends.
    function pinAt(id: string, dockIndex: int): void {
        const normalized = dockId(id) || id;
        if (!desktopEntry(normalized) && !dockRows.has(normalized))
            return;
        const pinnedSet = new Set(pins);
        pinnedSet.delete(normalized);
        const ordered = [];
        for (let i = 0; i < dock.count; ++i) {
            if (i === dockIndex)
                ordered.push(normalized);
            const other = dock.get(i).desktopId;
            if (pinnedSet.has(other))
                ordered.push(other);
        }
        if (!ordered.includes(normalized))
            ordered.push(normalized);
        preferences.pins = ordered.slice(0, 24);
        Qt.callLater(syncDock);
    }

    function moveItem(fromIndex: int, toIndex: int): void {
        if (fromIndex === toIndex || fromIndex < 0 || toIndex < 0
            || fromIndex >= dock.count || toIndex >= dock.count)
            return;
        dock.move(fromIndex, toIndex, 1);
    }

    function commitOrder(movedId: string): void {
        const normalized = movedId ? (dockId(movedId) || movedId) : "";
        const pinnedSet = new Set(pins);
        if (normalized && !pinnedSet.has(normalized) && pinnedSet.size < 24)
            pinnedSet.add(normalized);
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
        const mode = light ? "light" : "dark";
        preferences.appearance = mode;
        preferences.themePreset = mode;
        preferences.barAppearance = mode;
    }

    function setThemePreset(name: string): void {
        const lower = `${name || ""}`.toLowerCase();
        setAppearance(lower === "light" || lower === "daylight");
    }

    function cycleThemePreset(): void {
        setAppearance(!light);
    }

    function setBarFloating(enabled: bool): void {
        preferences.barFloating = enabled;
    }

    function setBarMagnify(enabled: bool): void {
        preferences.barMagnify = enabled;
    }

    function setBarLiquidGlass(enabled: bool): void {
        preferences.barLiquidGlass = enabled;
    }

    function setBarGenie(enabled: bool): void {
        preferences.barGenie = enabled;
    }

    function setBarDockWidgets(enabled: bool): void {
        preferences.barDockWidgets = enabled;
    }

    function toggleDockWidget(widgetId: string): void {
        const id = normalizeWidgetKey(widgetId);
        if (!isValidWidgetKey(id))
            return;
        const cur = [...activeDockWidgets];
        const idx = cur.indexOf(id);
        if (idx >= 0) {
            cur.splice(idx, 1);
        } else {
            cur.push(id);
        }
        preferences.dockWidgets = cur;
    }

    function moveDockWidget(widgetId: string, delta: int): void {
        const id = normalizeWidgetKey(widgetId);
        const cur = [...activeDockWidgets];
        const idx = cur.indexOf(id);
        const nextIdx = idx + delta;
        if (idx < 0 || nextIdx < 0 || nextIdx >= cur.length)
            return;
        const tmp = cur[idx];
        cur[idx] = cur[nextIdx];
        cur[nextIdx] = tmp;
        preferences.dockWidgets = cur;
    }

    function setDockWeatherUnit(unit: string): void {
        preferences.dockWeatherUnit = `${unit || "c"}`.toLowerCase() === "f" ? "f" : "c";
    }

    function setDockWeatherLocation(location: string): void {
        preferences.dockWeatherLocation = `${location || ""}`.trim();
    }

    function setDockSysMetric(metric: string): void {
        preferences.dockSysMetric = `${metric || "cpu"}`.toLowerCase() === "ram" ? "ram" : "cpu";
    }

    function setDockProgressMode(mode: string): void {
        const m = `${mode || "year"}`.toLowerCase();
        preferences.dockProgressMode = (m === "month" || m === "day") ? m : "year";
    }

    function setDockPomodoroMinutes(minutes: int): void {
        const v = Math.round(Number(minutes) || 25);
        preferences.dockPomodoroMinutes = Math.max(1, Math.min(180, v));
    }

    function setBarAutoHide(enabled: bool): void {
        preferences.barAutoHide = enabled;
    }

    function setBarShowAllDisplays(enabled: bool): void {
        preferences.barAllDisplays = enabled;
    }

    function setBarPosition(pos: string): void {
        const lower = `${pos || ""}`.toLowerCase();
        if (lower === "top" || lower === "bottom" || lower === "left" || lower === "right")
            preferences.barPosition = lower;
    }

    property int _settingsNavSeq: 0
    readonly property string homeDir: Quickshell.env("HOME") || ""
    property string nightLightMode: "off"
    property int nightLightWarmth: 1
    readonly property bool nightLightActive: nightLightMode === "on"
        || (nightLightMode === "schedule" && (Time.hours >= 19 || Time.hours < 7))

    property var nearbyView: null
    property bool nearbyBusy: false
    property bool nearbyPolling: false
    property string nearbyError: ""
    property bool nearbyConfirmPending: false
    property bool nearbyConfirmReceive: true
    property bool nearbyReopenAfterOpen: false
    property string _lastPoppedOfferId: ""
    property string _autoScannedSid: ""
    property var nearbyFiles: []
    property string nearbySelectedPeer: ""
    readonly property var nearbySession: nearbyView?.session ?? null
    readonly property string nearbyPhase: `${nearbySession?.phase || ""}`
    readonly property bool nearbyActive: nearbyPhase === "starting" || nearbyPhase === "ready" || nearbyPhase === "stopping"
    readonly property bool nearbyReady: nearbyPhase === "ready"
    readonly property bool nearbyAvailable: Boolean(nearbyView?.probe?.available)
    readonly property string nearbyMode: `${nearbyView?.probe?.mode || ""}`
    readonly property bool nearbyDisruptsWifi: nearbyMode !== "" && nearbyMode !== "shared"
    readonly property string nearbyInbox: `${nearbyView?.inbox || ""}`

    signal nearbyAttentionRequested()

    function applyNearbyReply(raw: string, isPoll: bool): void {
        try {
            const parsed = JSON.parse((raw || "").trim());
            if (parsed && parsed.view && typeof parsed.view === "object") {
                const prevSid = `${nearbyView?.session?.id || ""}`;
                const nextSid = `${parsed.view?.session?.id || ""}`;
                if (prevSid !== nextSid)
                    nearbySelectedPeer = "";
                nearbyView = parsed.view;

                const offers = parsed.view?.session?.offers || [];
                for (const offer of offers) {
                    if (`${offer?.phase || ""}` === "offered" && offer?.id && `${offer.id}` !== _lastPoppedOfferId) {
                        _lastPoppedOfferId = `${offer.id}`;
                        nearbyAttentionRequested();
                        break;
                    }
                }

                const sess = parsed.view?.session;
                if (sess && `${sess.phase || ""}` === "ready" && !sess.receive && !sess.discovering
                    && sess.id && `${sess.id}` !== _autoScannedSid) {
                    _autoScannedSid = `${sess.id}`;
                    Qt.callLater(() => root.scanNearby());
                }
            }
            if (parsed && parsed.ok === false) {
                if (!isPoll || !nearbyView)
                    nearbyError = parsed.timed_out ? Tr.tr("Nearby radio request timed out.") : `${parsed.error || Tr.tr("Nearby Sharing request failed.")}`;
            } else if (!isPoll) {
                nearbyError = "";
            }
            if (nearbyReopenAfterOpen && !isPoll) {
                nearbyReopenAfterOpen = false;
                nearbyAttentionRequested();
            }
        } catch (err) {
            if (!isPoll)
                nearbyError = Tr.tr("Invalid Nearby Sharing response.");
            if (nearbyReopenAfterOpen && !isPoll) {
                nearbyReopenAfterOpen = false;
                nearbyAttentionRequested();
            }
        }
    }

    function requestNearbyStart(receive: bool): bool {
        if (nearbyBusy)
            return false;
        if (nearbyDisruptsWifi) {
            nearbyConfirmReceive = receive;
            nearbyConfirmPending = true;
            return true;
        }
        openNearby(receive, false, 300);
        return false;
    }

    function confirmNearbyStart(): void {
        if (!nearbyConfirmPending)
            return;
        const receive = nearbyConfirmReceive;
        nearbyConfirmPending = false;
        nearbyReopenAfterOpen = true;
        openNearby(receive, true, 300);
    }

    function cancelNearbyStart(): void {
        nearbyConfirmPending = false;
    }

    function refreshNearby(silent = false): void {
        if (nearbyBusy || nearbyPollProc.running)
            return;
        nearbyPolling = true;
        nearbyPollProc._silent = silent;
        nearbyPollProc.exec(["/usr/bin/python3", Quickshell.shellPath("utils/scripts/nearby_control.py"), "status"]);
    }

    function runNearbyCommand(args: list<string>): void {
        if (nearbyBusy)
            return;
        nearbyBusy = true;
        nearbyError = "";
        nearbyActionProc.exec(["/usr/bin/python3", Quickshell.shellPath("utils/scripts/nearby_control.py"), ...args]);
    }

    function openNearby(receive: bool, allowDisruption: bool, seconds = 300): void {
        runNearbyCommand(["open", String(seconds), receive ? "1" : "0", allowDisruption ? "1" : "0"]);
    }

    function stopNearby(): void {
        runNearbyCommand(["stop"]);
    }

    function scanNearby(): void {
        runNearbyCommand(["browse"]);
    }

    function sendNearby(peerId: string): void {
        if (!peerId || !nearbyFiles || nearbyFiles.length === 0)
            return;
        runNearbyCommand(["send", peerId, ...nearbyFiles]);
    }

    function decideNearby(offerId: string, accept: bool): void {
        if (!offerId)
            return;
        runNearbyCommand([accept ? "accept" : "decline", offerId]);
    }

    function cancelNearby(transferId: string): void {
        if (!transferId)
            return;
        runNearbyCommand(["cancel", transferId]);
    }

    function transferPhaseLabel(phase: string): string {
        return ({
            offered: Tr.tr("Waiting for approval"),
            accepted: Tr.tr("Accepted"),
            sending: Tr.tr("Sending…"),
            received: Tr.tr("Received"),
            delivered: Tr.tr("Delivered"),
            declined: Tr.tr("Declined"),
            failed: Tr.tr("Failed"),
            expired: Tr.tr("Expired"),
            interrupted: Tr.tr("Interrupted")
        })[phase] ?? phase;
    }

    function pickNearbyFiles(): void {
        if (nearbyPickProc.running)
            return;
        nearbyPickProc.exec(["/usr/bin/python3", Quickshell.shellPath("utils/scripts/nearby_control.py"), "pick-files", Tr.tr("Select files to share")]);
    }

    function removeNearbyFile(path: string): void {
        nearbyFiles = (nearbyFiles || []).filter(p => p !== path);
    }

    function openNearbyInbox(): void {
        if (!nearbyInbox)
            return;
        Quickshell.execDetached(["/usr/bin/python3", Quickshell.shellPath("utils/scripts/nearby_control.py"), "open-inbox", nearbyInbox]);
    }

    function syncNightLightFromText(raw: string): void {
        try {
            const parsed = JSON.parse((raw || "").trim());
            const m = `${parsed?.mode || "off"}`;
            nightLightMode = (m === "on" || m === "schedule") ? m : "off";
            const w = Number(parsed?.warmth);
            nightLightWarmth = isFinite(w) ? Math.max(0, Math.min(3, Math.round(w))) : 1;
        } catch (err) {
            nightLightMode = "off";
        }
    }

    function refreshNightLight(): void {
        if (nightLightFile.path)
            nightLightFile.reload();
    }

    function toggleNightLight(): void {
        const nextMode = nightLightActive ? "off" : "on";
        nightLightMode = nextMode;
        nightLightProc.exec(["/usr/bin/python3", Quickshell.shellPath("utils/scripts/night_light.py"), nextMode]);
    }

    function openSettings(targetPage: string): void {
        if (targetPage && settingsPageFile.path) {
            // Quickshell's FileView::setText() skips saving when text equals the cached last write;
            // vary trailing whitespace (stripped by yuos-settings via .trim()) and write synchronously.
            _settingsNavSeq = (_settingsNavSeq + 1) % 8;
            settingsPageFile.setText(`${targetPage}${" ".repeat(_settingsNavSeq + 1)}\n`);
        }
        activate("com.yuos.Settings");
    }

    FileView {
        id: nightLightFile

        path: root.homeDir ? `${root.homeDir}/.config/hypr/yuos-night-light.json` : ""
        watchChanges: true
        printErrors: false
        onLoaded: root.syncNightLightFromText(text())
        onFileChanged: reload()
        onLoadFailed: root.nightLightMode = "off"
    }

    Process {
        id: nearbyPollProc

        property bool _silent: false
        stdout: StdioCollector { id: nearbyPollOut }
        onExited: {
            root.nearbyPolling = false;
            root.applyNearbyReply(nearbyPollOut.text, nearbyPollProc._silent);
        }
    }

    Process {
        id: nearbyActionProc

        stdout: StdioCollector { id: nearbyActionOut }
        onExited: {
            root.nearbyBusy = false;
            root.applyNearbyReply(nearbyActionOut.text, false);
        }
    }

    Process {
        id: nearbyPickProc

        stdout: StdioCollector { id: nearbyPickOut }
        onExited: exitCode => {
            if (exitCode !== 0)
                return;
            try {
                const parsed = JSON.parse((nearbyPickOut.text || "").trim());
                if (parsed && Array.isArray(parsed.paths) && parsed.paths.length > 0) {
                    const merged = [...(root.nearbyFiles || [])];
                    for (const p of parsed.paths) {
                        if (typeof p === "string" && p && !merged.includes(p) && merged.length < 16)
                            merged.push(p);
                    }
                    root.nearbyFiles = merged;
                } else if (parsed && parsed.ok === false && parsed.error) {
                    root.nearbyError = `${parsed.error}`;
                }
            } catch (err) {}
        }
    }

    Timer {
        interval: 1500
        repeat: true
        running: root.nearbyActive
        onTriggered: root.refreshNearby(true)
    }

    Process {
        id: raiseWindowProc
    }

    Process {
        id: nightLightProc

        stdout: StdioCollector { id: nightLightOut }
        onExited: exitCode => {
            if (exitCode === 0)
                root.syncNightLightFromText(nightLightOut.text);
        }
    }

    FileView {
        id: settingsPageFile

        path: file.directory ? `${file.directory}/settings-page` : ""
        blockWrites: true
        printErrors: false
    }

    FileView {
        id: agentAnchorFile

        path: root.runtimeDir ? `${root.runtimeDir}/yuos-agent-panel-anchor.json` : ""
        printErrors: false
    }

    FileView {
        path: Quickshell.shellPath("assets/agent-avatars.json")
        printErrors: false
        onLoaded: {
            try {
                root.agentAvatarCatalog = JSON.parse(text());
            } catch (err) {}
        }
    }

    FileView {
        path: root.homeDir ? `${root.homeDir}/.config/yuos/agent-ui.json` : ""
        watchChanges: true
        printErrors: false
        onLoaded: {
            try {
                root.agentAvatarId = `${JSON.parse(text()).agent_avatar || ""}`;
            } catch (err) {
                root.agentAvatarId = "";
            }
        }
        onFileChanged: reload()
        onLoadFailed: root.agentAvatarId = ""
    }

    SocketServer {
        id: agentVoiceServer

        active: root.agentVoiceSocketPath !== ""
        path: root.agentVoiceSocketPath
        handler: Socket {
            id: voiceClient

            onConnectedChanged: {
                if (!voiceClient.connected && root._activeVoiceSocket === voiceClient) {
                    root._activeVoiceSocket = null;
                    root.agentVoicePhase = "idle";
                    root.agentVoicePeak = 0.0;
                }
            }
            parser: SplitParser {
                onRead: line => root.applyAgentVoiceLine(voiceClient, line)
            }
        }
    }

    FileView {
        id: file

        readonly property string directory: Quickshell.env("YUOS_DATA_DIR") || ""
        path: directory ? `${directory}/quiet-desktop.json` : ""
        watchChanges: true
        onLoaded: Qt.callLater(root.syncDock)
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
                DesktopMenu.launchpad,
                DesktopMenu.browser,
                DesktopMenu.terminal,
                DesktopMenu.store,
                DesktopMenu.launcher
            ]
            property string appearance: "dark"
            property string themePreset: ""
            property string barPosition: "top"
            property string primaryDisplayName: ""
            property bool barFloating: true
            property int barEdgeGap: 10
            property bool barMagnify: true
            property bool barLiveIsland: true
            property bool barLiquidGlass: true
            property bool barGenie: true
            property bool barDockWidgets: true
            property list<string> dockWidgets: [
                "weather",
                "cpu_sparkline",
                "net_sparkline",
                "dot_progress",
                "now_playing",
                "pomodoro",
                "quick_actions"
            ]
            property string dockWeatherUnit: "c"
            property string dockWeatherLocation: ""
            property string dockSysMetric: "cpu"
            property string dockProgressMode: "year"
            property int dockPomodoroMinutes: 25
            property string barAlignment: "left"
            property int barHeight: 48
            property string barIconSize: "medium"
            property bool barAutoHide: false
            // Not "barShowAllDisplays": an old default of true was persisted for every user.
            property bool barAllDisplays: false
            property real barOpacity: 0.94
            property string barAppearance: "match"
            property bool barShowAgent: true
            property bool barShowMedia: true
            property bool barShowBadges: true
            property bool barShowSeconds: false
            property bool barShowDate: true
            property bool barShowBatteryPercent: true
            property var widgetLayouts: ({})
            property string longRightPress: "translate"
            property string longRightPressLanguage: "Simplified Chinese"
            property string longRightPressPrompt: ""
            property var notificationApps: []
            property list<string> mutedNotificationApps: []
        }
    }
}
