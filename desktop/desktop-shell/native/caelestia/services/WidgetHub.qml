pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Caelestia
import Caelestia.Config
import Caelestia.I18n
import Caelestia.Services

// Unified Widget Catalog & Live Data Hub shared by Desktop cards (WidgetCanvas) and Dock pills (DockWidgets).
Singleton {
    id: root

    property var appCatalog: null
    property string catalogError: ""
    property var fetched: ({})
    // What widgets show, which is nothing of an App that is locked.
    readonly property var snapshots: {
        const shown = Object.assign({}, fetched);
        for (const key of Object.keys(shown)) {
            const info = itemByKey(key);
            if (AppLock.hides(info.desktopId || info.appId, info.appName))
                shown[key] = { symbol: "lock", tint: "#8e8e93", title: info.appName, detail: Tr.tr("Locked") };
        }
        return shown;
    }
    property var snapshotErrors: ({})
    property var snapshotFetchedAt: ({})
    property var requestQueue: []
    property var activeRequest: null
    property bool previewActive: false

    readonly property string primaryScreenName: Quiet.primaryDisplayName
    readonly property int cardGap: 16

    // Shared Pomodoro Focus Timer state (synchronized across Desktop card and Dock pill)
    readonly property var pomoPresets: [15, 25, 45, 60]
    property int pomoRemaining: Quiet.dockPomodoroMinutes * 60
    property bool pomoRunning: false

    // Shared 24-sample rolling histories for smooth HiDPI sparklines across Dock, Desktop, and Popups
    property var cpuHistory: [0.06, 0.07, 0.06, 0.08, 0.07, 0.06, 0.07, 0.08, 0.07, 0.06, 0.07, 0.08, 0.07, 0.06, 0.07, 0.08, 0.07, 0.06, 0.07, 0.08, 0.07, 0.06, 0.07, 0.08]
    property var memHistory: [0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28]
    property var rxHistory: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    property var txHistory: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    property int statsTickRev: 0

    readonly property var systemItems: [
        {
            key: "clock",
            kind: "clock",
            isSystem: true,
            appId: "system",
            appName: Tr.tr("System"),
            widgetId: "clock",
            label: Tr.tr("Clock"),
            sizes: ["small", "medium"],
            size: "small",
            desktopId: "",
            iconSvg: "M8 2.5 A5.5 5.5 0 1 0 8 13.5 A5.5 5.5 0 1 0 8 2.5 Z M8 5.2 V8.2 L10.2 9.6",
            iconSource: Quickshell.iconPath("preferences-system-time", true) || Quiet.icon("com.yuos.Settings"),
            actions: []
        },
        {
            key: "world_clock",
            kind: "world_clock",
            isSystem: true,
            desktopOnly: true,
            appId: "system",
            appName: Tr.tr("System"),
            widgetId: "world_clock",
            label: Tr.tr("World Clock"),
            sizes: ["small", "medium", "large"],
            size: "medium",
            desktopId: "",
            iconSvg: "M8 2.5 A5.5 5.5 0 1 0 8 13.5 A5.5 5.5 0 1 0 8 2.5 Z M2.5 8 H13.5 M8 2.5 A8 8 0 0 0 8 13.5 A8 8 0 0 0 8 2.5",
            iconSource: Quickshell.iconPath("preferences-system-time", true) || Quiet.icon("com.yuos.Settings"),
            actions: []
        },
        {
            key: "weather",
            kind: "weather",
            isSystem: true,
            appId: "system",
            appName: Tr.tr("System"),
            widgetId: "weather",
            label: Tr.tr("Weather"),
            sizes: ["small", "medium"],
            size: "small",
            desktopId: "",
            iconSvg: "M8 4.8 A3.2 3.2 0 1 0 8 11.2 A3.2 3.2 0 1 0 8 4.8 Z M8 1.5 V2.8 M8 13.2 V14.5 M1.5 8 H2.8 M13.2 8 H14.5 M3.4 3.4 L4.4 4.4 M11.6 11.6 L12.6 12.6 M12.6 3.4 L11.6 4.4 M4.4 11.6 L3.4 12.6",
            iconSource: Quickshell.iconPath("weather-clear", true) || Quiet.icon("com.yuos.Settings"),
            actions: []
        },
        {
            key: "cpu_sparkline",
            kind: "cpu_sparkline",
            isSystem: true,
            appId: "system",
            appName: Tr.tr("System"),
            widgetId: "cpu_sparkline",
            label: Tr.tr("CPU & Memory"),
            sizes: ["small", "medium"],
            size: "small",
            desktopId: "com.yuos.Monitor",
            iconSvg: "M1.8 11.8 L5.2 8.2 L8.2 9.8 L11.6 4.8 L14.2 6.4",
            iconSource: Quiet.icon("com.yuos.Monitor") || Quiet.icon("com.yuos.Settings"),
            actions: []
        },
        {
            key: "net_sparkline",
            kind: "net_sparkline",
            isSystem: true,
            appId: "system",
            appName: Tr.tr("System"),
            widgetId: "net_sparkline",
            label: Tr.tr("Network"),
            sizes: ["small", "medium"],
            size: "small",
            desktopId: "com.yuos.Monitor",
            iconSvg: "M5 3 V12.5 M2.6 5.4 L5 3 L7.4 5.4 M11 13 V3.5 M8.6 10.6 L11 13 L13.4 10.6",
            iconSource: Quickshell.iconPath("network-wireless", true) || Quiet.icon("com.yuos.Monitor"),
            actions: []
        },
        {
            key: "dot_progress",
            kind: "dot_progress",
            isSystem: true,
            appId: "system",
            appName: Tr.tr("System"),
            widgetId: "dot_progress",
            label: Tr.tr("Time Progress"),
            sizes: ["small"],
            size: "small",
            desktopId: "",
            iconSvg: "M3.2 5.5 H4.8 M7.2 5.5 H8.8 M11.2 5.5 H12.8 M3.2 10.5 H4.8 M7.2 10.5 H8.8 M11.2 10.5 H12.8",
            iconSource: Quickshell.iconPath("preferences-system-time", true) || Quiet.icon("com.yuos.Settings"),
            actions: []
        },
        {
            key: "now_playing",
            kind: "now_playing",
            isSystem: true,
            appId: "system",
            appName: Tr.tr("System"),
            widgetId: "now_playing",
            label: Tr.tr("Now Playing"),
            sizes: ["small", "medium"],
            size: "small",
            desktopId: "com.yuos.Player",
            iconSvg: "M5.5 11.8 V4.2 L12.2 2.8 V10.4 M3.8 11.8 A1.7 1.7 0 1 0 5.5 11.8 M10.5 10.4 A1.7 1.7 0 1 0 12.2 10.4",
            iconSource: Quiet.icon("com.yuos.Player") || Quickshell.iconPath("multimedia-audio-player", true),
            actions: []
        },
        {
            key: "pomodoro",
            kind: "pomodoro",
            isSystem: true,
            appId: "system",
            appName: Tr.tr("System"),
            widgetId: "pomodoro",
            label: Tr.tr("Focus Timer"),
            sizes: ["small"],
            size: "small",
            desktopId: "",
            iconSvg: "M8 3.5 A5.2 5.2 0 1 0 8 13.9 A5.2 5.2 0 1 0 8 3.5 Z M8 6.0 V8.8 L9.8 10.0 M6.2 1.8 H9.8",
            iconSource: Quickshell.iconPath("alarm-symbolic", true) || Quiet.icon("com.yuos.Settings"),
            actions: []
        },
        {
            key: "quick_actions",
            kind: "quick_actions",
            isSystem: true,
            appId: "system",
            appName: Tr.tr("System"),
            widgetId: "quick_actions",
            label: Tr.tr("Quick Actions"),
            sizes: ["small"],
            size: "small",
            desktopId: "",
            iconSvg: "M4.2 2.2 V10.2 H12.4 M2.2 4.2 H10.0 V12.4",
            iconSource: Quiet.icon("com.yuos.Screenshot") || Quiet.icon("com.yuos.Settings"),
            actions: []
        }
    ]

    readonly property var appItems: {
        const items = [];
        for (const app of (appCatalog?.apps ?? [])) {
            const appName = root.localizedText(app.name, app.id);
            for (const widget of (app.widgets ?? [])) {
                items.push({
                    key: `${app.id}:${widget.id}`,
                    kind: "app",
                    isSystem: false,
                    appId: app.id,
                    appName: appName,
                    widgetId: widget.id,
                    label: root.localizedText(widget.label, widget.id),
                    sizes: widget.sizes?.length ? widget.sizes : ["small"],
                    size: widget.sizes?.[0] ?? "small",
                    desktopId: widget.desktop_id ?? "",
                    iconSvg: "",
                    iconSource: widget.desktop_id ? Quiet.icon(widget.desktop_id) : Quiet.appIcon(app.id, appName),
                    actions: widget.actions ?? []
                });
            }
        }
        return items;
    }

    readonly property var allItems: [...systemItems, ...appItems]

    readonly property var sources: {
        const list = [
            {
                id: "system",
                name: Tr.tr("System"),
                iconSource: Quiet.icon("com.yuos.Settings"),
                widgets: systemItems
            }
        ];
        for (const app of (appCatalog?.apps ?? [])) {
            const rawWidgets = app.widgets ?? [];
            if (rawWidgets.length === 0)
                continue;
            const appName = root.localizedText(app.name, app.id);
            const firstDesktop = rawWidgets[0]?.desktop_id ?? "";
            list.push({
                id: app.id,
                name: appName,
                iconSource: firstDesktop ? Quiet.icon(firstDesktop) : Quiet.appIcon(app.id, appName),
                widgets: rawWidgets.map(widget => ({
                    key: `${app.id}:${widget.id}`,
                    kind: "app",
                    isSystem: false,
                    appId: app.id,
                    appName: appName,
                    widgetId: widget.id,
                    label: root.localizedText(widget.label, widget.id),
                    sizes: widget.sizes?.length ? widget.sizes : ["small"],
                    size: widget.sizes?.[0] ?? "small",
                    desktopId: widget.desktop_id ?? "",
                    iconSvg: "",
                    iconSource: widget.desktop_id ? Quiet.icon(widget.desktop_id) : Quiet.appIcon(app.id, appName),
                    actions: widget.actions ?? []
                }))
            });
        }
        return list;
    }

    // All widget keys currently active across Dock and Desktop layouts
    readonly property var activeWidgetKeys: {
        const keys = [];
        const seen = new Set();
        if (Quiet.barDockWidgets) {
            for (let i = 0; i < Quiet.activeDockWidgets.length; ++i) {
                const k = normalizeKey(Quiet.activeDockWidgets[i]);
                if (k && !seen.has(k)) {
                    seen.add(k);
                    keys.push(k);
                }
            }
        }
        const layouts = Quiet.widgetLayouts ?? ({});
        for (const scr of Object.keys(layouts)) {
            const arr = layouts[scr];
            if (!Array.isArray(arr))
                continue;
            for (let i = 0; i < arr.length; ++i) {
                const k = keyForDesktopEntry(arr[i]);
                if (k && !seen.has(k)) {
                    seen.add(k);
                    keys.push(k);
                }
            }
        }
        return keys;
    }

    readonly property bool needsCpuMem: previewActive || activeWidgetKeys.includes("cpu_sparkline")
    readonly property bool needsNet: previewActive || activeWidgetKeys.includes("net_sparkline")
    readonly property bool needsSysTick: needsCpuMem || needsNet

    Component.onCompleted: {
        Weather.locationOverride = Quiet.dockWeatherLocation;
        pomoRemaining = Quiet.dockPomodoroMinutes * 60;
        if (!Weather.cc)
            Weather.reload();
        reloadCatalog();
    }

    Connections {
        target: Quiet
        function onDockWeatherLocationChanged(): void {
            Weather.locationOverride = Quiet.dockWeatherLocation;
        }
        function onDockPomodoroMinutesChanged(): void {
            if (!root.pomoRunning)
                root.pomoRemaining = Quiet.dockPomodoroMinutes * 60;
        }
    }

    onActiveWidgetKeysChanged: Qt.callLater(refreshActiveAppWidgets, false)

    ServiceRef {
        service: root.needsCpuMem ? Cpu : null
    }

    ServiceRef {
        service: root.needsCpuMem ? Memory : null
    }

    ServiceRef {
        service: root.needsNet ? NetworkUsage : null
    }

    Timer {
        interval: 1000
        repeat: true
        running: root.needsSysTick
        onTriggered: {
            if (root.needsCpuMem) {
                const c = Math.max(0.02, Math.min(1.0, Number(Cpu.percentage) || 0));
                const m = Math.max(0.02, Math.min(1.0, Number(Memory.percentage) || 0));
                const nextCpu = root.cpuHistory.slice(1);
                nextCpu.push(c);
                root.cpuHistory = nextCpu;
                const nextMem = root.memHistory.slice(1);
                nextMem.push(m);
                root.memHistory = nextMem;
            }
            if (root.needsNet) {
                const rx = Math.max(0, Number(NetworkUsage.downloadSpeed) || 0);
                const tx = Math.max(0, Number(NetworkUsage.uploadSpeed) || 0);
                const nextRx = root.rxHistory.slice(1);
                nextRx.push(rx);
                root.rxHistory = nextRx;
                const nextTx = root.txHistory.slice(1);
                nextTx.push(tx);
                root.txHistory = nextTx;
            }
            root.statsTickRev = (root.statsTickRev + 1) % 1000000;
        }
    }

    Timer {
        interval: 1000
        repeat: true
        running: root.pomoRunning
        onTriggered: {
            if (root.pomoRemaining > 1) {
                root.pomoRemaining -= 1;
            } else {
                root.pomoRunning = false;
                root.pomoRemaining = Quiet.dockPomodoroMinutes * 60;
                Sounds.play("notification");
                Toaster.toast(Tr.tr("Focus complete"), Tr.tr("Session finished — take a short break."), "check_circle_unread", Toast.Success);
            }
        }
    }

    Timer {
        interval: 60000
        repeat: true
        running: root.activeWidgetKeys.some(k => k.indexOf(":") > 0)
        onTriggered: root.refreshActiveAppWidgets(false)
    }

    Process {
        id: catalogProc

        command: ["/usr/bin/python3", Quickshell.shellPath("utils/scripts/desktop_control.py"), "widget-catalog"]
        stdout: StdioCollector {
            onStreamFinished: {
                let reply = null;
                try {
                    reply = JSON.parse(text);
                } catch (e) {}
                if (reply?.ok && Array.isArray(reply?.result?.apps)) {
                    root.appCatalog = reply.result;
                    root.catalogError = "";
                    Qt.callLater(root.refreshActiveAppWidgets, false);
                } else if (!root.appCatalog) {
                    root.catalogError = typeof reply?.error === "string"
                        ? reply.error : Tr.tr("Widgets could not be loaded.");
                }
            }
        }
    }

    Process {
        id: workerProc

        onStarted: {
            const req = root.activeRequest;
            const body = req?.payload ? JSON.stringify(req.payload) : "{\"arguments\":{}}";
            write(body + "\n");
            stdinEnabled = false;
        }
        stdout: StdioCollector {
            onStreamFinished: {
                const req = root.activeRequest;
                root.activeRequest = null;
                if (req) {
                    let reply = null;
                    try {
                        reply = JSON.parse(text);
                    } catch (e) {}
                    if (req.mode === "snapshot") {
                        if (reply?.ok && reply.result) {
                            const nextSnap = Object.assign({}, root.fetched);
                            nextSnap[req.key] = reply.result;
                            root.fetched = nextSnap;

                            const nextErr = Object.assign({}, root.snapshotErrors);
                            delete nextErr[req.key];
                            root.snapshotErrors = nextErr;

                            const nextAt = Object.assign({}, root.snapshotFetchedAt);
                            nextAt[req.key] = Date.now();
                            root.snapshotFetchedAt = nextAt;
                        } else {
                            const nextErr = Object.assign({}, root.snapshotErrors);
                            nextErr[req.key] = typeof reply?.error === "string"
                                ? reply.error : Tr.tr("Widget could not be refreshed.");
                            root.snapshotErrors = nextErr;
                        }
                    } else if (req.mode === "action") {
                        Qt.callLater(root.enqueueSnapshot, req.key, true);
                    }
                }
                Qt.callLater(root.pumpQueue);
            }
        }
    }

    function reloadCatalog(): void {
        if (!catalogProc.running)
            catalogProc.running = true;
    }

    function normalizeKey(rawKey: string): string {
        return Quiet.normalizeWidgetKey(rawKey);
    }

    function keyForDesktopEntry(entry: var): string {
        if (!entry || typeof entry !== "object")
            return "";
        if (entry.kind === "app" && typeof entry.appId === "string" && typeof entry.widgetId === "string")
            return `${entry.appId}:${entry.widgetId}`;
        if (typeof entry.kind === "string") {
            const k = normalizeKey(entry.kind);
            if (Quiet.systemWidgetIds.includes(k))
                return k;
        }
        return "";
    }

    function isClock(key: string): bool {
        return key === "clock" || key === "world_clock";
    }

    // Every card sits on one grid: two small ones and the gap are as wide as a medium.
    function cardSize(size: string): var {
        return {
            width: size === "small" ? 172 : 360,
            height: size === "large" ? 360 : 172
        };
    }

    function sizeOf(entry: var): string {
        const info = itemByKey(keyForDesktopEntry(entry));
        return info?.sizes?.includes(entry?.size) ? entry.size : (info?.size ?? "small");
    }

    function isValidDesktopEntry(entry: var): bool {
        return entry && typeof entry.id === "string" && keyForDesktopEntry(entry).length > 0;
    }

    function localizedText(map: var, fallback: string): string {
        if (!map || typeof map !== "object")
            return fallback;
        // App manifests use BCP 47 tags such as "zh-CN".
        const text = map[Tr.language.replace("_", "-")];
        if (typeof text === "string" && text.length > 0)
            return text;
        if (typeof map.en === "string" && map.en.length > 0)
            return map.en;
        return fallback;
    }

    function itemByKey(rawKey: string): var {
        const key = normalizeKey(rawKey);
        const hit = allItems.find(it => it.key === key);
        if (hit)
            return hit;
        const colon = key.indexOf(":");
        if (colon > 0) {
            const appId = key.slice(0, colon);
            const widgetId = key.slice(colon + 1);
            return {
                key: key,
                kind: "app",
                isSystem: false,
                appId: appId,
                appName: appId,
                widgetId: widgetId,
                label: widgetId,
                sizes: ["small", "medium"],
                size: "small",
                desktopId: "",
                iconSvg: "",
                iconSource: Quiet.appIcon(appId, appId),
                actions: []
            };
        }
        return null;
    }

    function enqueueSnapshot(rawKey: string, force = false): void {
        const key = normalizeKey(rawKey);
        const colon = key.indexOf(":");
        if (colon <= 0)
            return;
        if (!force) {
            const lastAt = Number(snapshotFetchedAt[key]) || 0;
            const ttlSec = Math.max(30, Number(fetched[key]?.refresh_seconds) || 180);
            if (lastAt > 0 && (Date.now() - lastAt) < ttlSec * 1000)
                return;
        }
        if (activeRequest?.mode === "snapshot" && activeRequest?.key === key)
            return;
        if (requestQueue.some(r => r.mode === "snapshot" && r.key === key))
            return;
        const appId = key.slice(0, colon);
        const widgetId = key.slice(colon + 1);
        requestQueue = [...requestQueue, {
            mode: "snapshot",
            key: key,
            appId: appId,
            widgetId: widgetId,
            payload: { arguments: {} }
        }];
        pumpQueue();
    }

    function refreshActiveAppWidgets(force = false): void {
        for (let i = 0; i < activeWidgetKeys.length; ++i) {
            const k = activeWidgetKeys[i];
            if (k.indexOf(":") > 0)
                enqueueSnapshot(k, force);
        }
    }

    function invokeAppAction(appId: string, widgetId: string, action: var): void {
        if (!appId || !widgetId || !action?.id)
            return;
        const key = `${appId}:${widgetId}`;
        requestQueue = [{
            mode: "action",
            key: key,
            appId: appId,
            widgetId: widgetId,
            payload: {
                action_id: action.id,
                arguments: action.arguments ?? {}
            }
        }, ...requestQueue];
        pumpQueue();
    }

    function openAppTarget(appId: string, widgetId: string, uri = "", openHome = false): void {
        if (!appId || !widgetId)
            return;
        const key = `${appId}:${widgetId}`;
        const info = itemByKey(key);
        const payload = openHome
            ? { open_home: true, arguments: {} }
            : (uri ? { open_uri: uri, arguments: {} } : { open_home: true, arguments: {} });
        requestQueue = [{
            mode: "open",
            key: key,
            appId: appId,
            widgetId: widgetId,
            payload: payload
        }, ...requestQueue];
        pumpQueue();
        if (openHome && !uri && info?.desktopId)
            Quiet.activate(info.desktopId);
    }

    function pumpQueue(): void {
        if (workerProc.running || requestQueue.length === 0)
            return;
        const next = requestQueue[0];
        requestQueue = requestQueue.slice(1);
        activeRequest = next;
        workerProc.command = [
            "/usr/bin/python3",
            Quickshell.shellPath("utils/scripts/desktop_control.py"),
            "widget-call",
            "--app-id", next.appId,
            "--widget-id", next.widgetId
        ];
        workerProc.stdinEnabled = true;
        workerProc.running = true;
    }

    // What the gallery shows until an App answers.
    function sampleSnapshot(key: string): var {
        const now = new Date(WorldClock.minute);
        const at = (days, hours, minutes = 0) =>
            new Date(now.getFullYear(), now.getMonth(), now.getDate() + days, hours, minutes).getTime() / 1000;
        const mail = {
            symbol: "mail", tint: "#0a84ff", title: Tr.tr("Unread mail"), detail: Tr.tr("2 unread"), items: [
                { title: Tr.tr("Weekly engineering digest"), detail: "team@yuos.dev" },
                { title: Tr.tr("Build pipeline succeeded"), detail: "ci@yuos.dev" }
            ]
        };
        const samples = {
            "calendar:today": {
                symbol: "calendar_today", tint: "#ff453a", title: Tr.tr("Today's agenda"), detail: Tr.tr("2 events today"),
                days: [3, 8, 14, 15, 21, 26], items: [
                    { title: Tr.tr("Design review"), time: at(0, 10), until: at(0, 11) },
                    { title: Tr.tr("Product sync"), time: at(0, 14, 30), until: at(0, 15, 15) },
                    { title: Tr.tr("Team lunch"), time: at(1, 12), until: at(1, 13) }
                ]
            },
            "calendar:tasks": {
                symbol: "check_circle", tint: "#ff9f0a", title: Tr.tr("Today's tasks"), detail: Tr.tr("3 open tasks"), items: [
                    { title: Tr.tr("Finalize desktop polish"), time: at(0, 0), toggle: { on: false, check: true } },
                    { title: Tr.tr("Review PR notes"), time: at(0, 15), toggle: { on: false, check: true } },
                    { title: Tr.tr("Water the plants"), toggle: { on: false, check: true } }
                ]
            },
            "email:unread": mail,
            "yuos-mail:unread": mail,
            "yuos-clock:alarms": {
                symbol: "alarm", tint: "#ff9f0a", title: "07:00", detail: Tr.tr("Wake up"), items: [
                    { title: "07:00", detail: Tr.tr("Wake up"), toggle: { on: true } },
                    { title: "08:30", detail: Tr.tr("Leave for work"), toggle: { on: true } },
                    { title: "22:45", detail: Tr.tr("Bedtime"), toggle: { on: false } }
                ]
            },
            "yuos-notes:recent": {
                symbol: "sticky_note_2", tint: "#f5a800", title: Tr.tr("Notes"), detail: Tr.tr("3 notes"), items: [
                    { title: Tr.tr("Trip to Kyoto"), detail: Tr.tr("Trains, tea houses and the river walk"), symbol: "keep" },
                    { title: Tr.tr("Shopping list"), detail: Tr.tr("Coffee, oranges, bread"), symbol: "notes" },
                    { title: Tr.tr("Ideas"), detail: Tr.tr("A clock that shows the sky"), symbol: "notes" }
                ]
            },
            "yuos-voice-memos:recent": {
                symbol: "graphic_eq", tint: "#ff3b5c", title: Tr.tr("Voice memos"), detail: Tr.tr("2 recordings"), items: [
                    { title: Tr.tr("Interview"), detail: "12:40", time: at(0, 9, 20), symbol: "play_arrow" },
                    { title: Tr.tr("Melody idea"), detail: "0:32", time: at(-1, 21), symbol: "play_arrow" }
                ]
            },
            "yuos-monitor:processes": {
                symbol: "speed", tint: "#12b76a", title: Tr.tr("Activity"), detail: "24%", percent: 24, items: [
                    { title: Tr.tr("Browser"), detail: "12%", percent: 12 },
                    { title: Tr.tr("Media Player"), detail: "7%", percent: 7 },
                    { title: Tr.tr("Files"), detail: "2%", percent: 2 }
                ]
            },
            "yuos-files:recent": {
                symbol: "folder", tint: "#2e90fa", title: Tr.tr("Recent files"), detail: Tr.tr("Recently used"), items: [
                    { title: "Notes.md", time: at(0, 11, 5), detail: Tr.tr("Documents"), symbol: "description" },
                    { title: "Kyoto.jpg", time: at(-1, 18), detail: Tr.tr("Pictures"), symbol: "image" },
                    { title: "Architecture.pdf", time: at(-2, 9), detail: Tr.tr("Downloads"), symbol: "picture_as_pdf" }
                ]
            },
            "workspace:recent": {
                symbol: "workspaces", tint: "#7a5cff", title: Tr.tr("Workspace"), detail: Tr.tr("2 active items"), items: [
                    { title: Tr.tr("Desktop widgets spec"), time: at(0, 10), detail: "Yu OS", symbol: "article" },
                    { title: Tr.tr("Launch plan"), time: at(-1, 16), detail: "Yu OS", symbol: "co_present" }
                ]
            },
            "hardware-center:status": {
                symbol: "monitor_heart", tint: "#ff5a4f", title: Tr.tr("System status"), detail: Tr.tr("Memory 42% · Disk 57%"), items: [
                    { title: "CPU", detail: "21%", percent: 21 },
                    { title: Tr.tr("Memory"), detail: "13.4 / 32 GiB", percent: 42 },
                    { title: Tr.tr("Disk"), detail: "290 / 512 GiB", percent: 57 }
                ]
            },
            "storage-manager:volumes": {
                symbol: "hard_drive_2", tint: "#8b7bff", title: Tr.tr("Storage"), detail: Tr.tr("80 GiB free"), items: [
                    { title: "Yu OS", detail: "432 / 512 GiB", percent: 84 }
                ]
            },
            "yuos-settings:sound": {
                symbol: "volume_up", tint: "#ff5fa2", title: "75%", detail: Tr.tr("Speakers"), percent: 75
            },
            "yuos-settings:devices": {
                symbol: "bluetooth", tint: "#0a84ff", title: Tr.tr("Bluetooth"), detail: Tr.tr("On"), items: [
                    { title: Tr.tr("Wireless Headphones"), detail: "80%", toggle: { on: true } },
                    { title: "Magic Trackpad", toggle: { on: false } }
                ]
            },
            "yuos-settings:status": {
                symbol: "wifi", tint: "#0a84ff", title: "Wi-Fi", detail: Tr.tr("Connected")
            },
            "yuos-settings:battery": {
                symbol: "battery_full", tint: "#2fbf71", title: "98%", detail: Tr.tr("Charging"), percent: 98
            }
        };
        const info = itemByKey(key);
        return samples[key] ?? {
            title: info?.label ?? key,
            detail: info?.appName ?? "",
            items: []
        };
    }

    // When a row happened or starts; local midnight stands for the whole day.
    function timeText(item: var): string {
        if (!item?.time)
            return "";
        const midnight = date => new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
        const start = new Date(item.time * 1000);
        const away = Math.round((midnight(start) - midnight(new Date(WorldClock.minute))) / 86400000);
        const day = away === 0 ? Tr.tr("Today")
            : away === 1 ? Tr.tr("Tomorrow")
            : away === -1 ? Tr.tr("Yesterday")
            : Tr.formatDateTime(start, Math.abs(away) < 7 ? "ddd" : Tr.trCtx("MMM d", "date format"));
        if (start.getTime() === midnight(start) || away < 0 || away >= 7)
            return day;
        const hours = [start, ...(item.until ? [new Date(item.until * 1000)] : [])].map(date => Time.time(date)).join(" – ");
        return away === 0 ? hours : `${day} ${hours}`;
    }

    function headlineFor(label: string, snap: var, fallback: string): string {
        const rawTitle = (snap?.title ?? "").trim();
        const rawDetail = (snap?.detail ?? "").trim();
        if (rawTitle.length > 0 && rawTitle.toLowerCase() !== label.trim().toLowerCase())
            return rawTitle;
        if (rawDetail.length > 0)
            return rawDetail;
        return rawTitle || fallback;
    }

    function sublineFor(label: string, snap: var): string {
        const rawTitle = (snap?.title ?? "").trim();
        const rawDetail = (snap?.detail ?? "").trim();
        if (rawTitle.length > 0 && rawTitle.toLowerCase() !== label.trim().toLowerCase())
            return rawDetail;
        return "";
    }

    function compactDockSummary(rawKey: string): var {
        const key = normalizeKey(rawKey);
        const info = itemByKey(key);
        const snap = snapshots[key];
        const firstItem = snap?.items?.[0];
        if (firstItem?.title) {
            return {
                primary: `${firstItem.title}`.trim(),
                secondary: [timeText(firstItem), firstItem.detail].filter(Boolean).join(" · ") || `${snap.detail ?? ""}`.trim()
            };
        }
        if (snap) {
            const h = headlineFor(info?.label ?? "", snap, info?.label ?? key);
            const s = sublineFor(info?.label ?? "", snap);
            return {
                primary: h,
                secondary: s || (info?.label ?? "")
            };
        }
        return {
            primary: info?.label ?? key,
            secondary: info?.appName ?? ""
        };
    }

    // Placement helpers shared across Desktop & Dock
    function isInDock(rawKey: string): bool {
        const key = normalizeKey(rawKey);
        return Quiet.barDockWidgets && Quiet.activeDockWidgets.includes(key);
    }

    function toggleInDock(rawKey: string): void {
        const key = normalizeKey(rawKey);
        if (!Quiet.barDockWidgets)
            Quiet.setBarDockWidgets(true);
        Quiet.toggleDockWidget(key);
    }

    function desktopSavedList(screenName = ""): var {
        const scr = screenName || primaryScreenName;
        const raw = Quiet.widgetLayouts[scr];
        return Array.isArray(raw) ? raw : [];
    }

    function isOnDesktop(rawKey: string, screenName = ""): bool {
        const key = normalizeKey(rawKey);
        return desktopSavedList(screenName).some(w => keyForDesktopEntry(w) === key);
    }

    function addToDesktop(rawKey: string, requestedSize = "", screenName = "", canvasW = 1440, canvasH = 900): string {
        const scr = screenName || primaryScreenName;
        const saved = desktopSavedList(scr);
        if (saved.length >= 12) {
            Toaster.toast(Tr.tr("Widget limit reached"), Tr.tr("Remove a widget before adding another."), "error");
            return "";
        }
        const key = normalizeKey(rawKey);
        const info = itemByKey(key);
        const size = info?.sizes?.includes(requestedSize) ? requestedSize : (info?.size ?? "small");

        let seq = Date.now();
        const prefix = key.indexOf(":") > 0 ? "app" : key;
        let id = `${prefix}-${seq.toString(36)}`;
        while (saved.some(w => w?.id === id)) {
            seq += 1;
            id = `${prefix}-${seq.toString(36)}`;
        }

        const colon = key.indexOf(":");
        const kind = colon > 0 ? { kind: "app", appId: key.slice(0, colon), widgetId: key.slice(colon + 1) } : { kind: key };
        const spot = freeSpot(saved, cardSize(size), canvasW, canvasH);
        Quiet.saveWidgetLayout(scr, [...saved, Object.assign({ id, size }, kind, spot)]);
        return id;
    }

    // The first gap on the grid, going across and then down.
    function freeSpot(saved: var, card: var, canvasW: real, canvasH: real): var {
        const step = cardSize("small").width + cardGap;
        for (let y = 84; y + card.height <= canvasH - 12; y += step) {
            for (let x = 24; x + card.width <= canvasW - 12; x += step) {
                const taken = saved.some(widget => {
                    const other = cardSize(sizeOf(widget));
                    return x < widget.x + other.width + cardGap && widget.x < x + card.width + cardGap
                        && y < widget.y + other.height + cardGap && widget.y < y + card.height + cardGap;
                });
                if (!taken)
                    return { x, y };
            }
        }
        return { x: 24, y: 84 };
    }

    function removeFromDesktopByKey(rawKey: string, screenName = ""): void {
        const scr = screenName || primaryScreenName;
        const key = normalizeKey(rawKey);
        const saved = desktopSavedList(scr);
        Quiet.saveWidgetLayout(scr, saved.filter(w => keyForDesktopEntry(w) !== key));
    }

    function toggleOnDesktop(rawKey: string, requestedSize = "", screenName = ""): void {
        if (isOnDesktop(rawKey, screenName))
            removeFromDesktopByKey(rawKey, screenName);
        else
            addToDesktop(rawKey, requestedSize, screenName);
    }

    // Shared formatting & drawing utilities
    function formatTempValue(tempC: var, includeUnit = false): string {
        if (tempC === undefined || tempC === null || !isFinite(Number(tempC)))
            return includeUnit ? `--°${Quiet.dockWeatherUnit === "f" ? "F" : "C"}` : "--°";
        const c = Number(tempC);
        const v = Quiet.dockWeatherUnit === "f" ? Math.round(c * 9 / 5 + 32) : Math.round(c);
        return includeUnit ? `${v}°${Quiet.dockWeatherUnit === "f" ? "F" : "C"}` : `${v}°`;
    }

    function currentTempText(includeUnit = false): string {
        return formatTempValue(Weather.cc?.tempC, includeUnit);
    }

    function weatherCategory(codeVal = undefined): string {
        const raw = Number(codeVal !== undefined ? codeVal : (Weather.cc?.weatherCode ?? 0));
        if (raw >= 95)
            return "storm";
        if ((raw >= 71 && raw <= 77) || raw === 85 || raw === 86)
            return "snow";
        if ((raw >= 51 && raw <= 67) || (raw >= 80 && raw <= 82))
            return "rain";
        if (raw >= 2 && raw <= 48)
            return "cloud";
        return "sun";
    }

    function formatRate(bytesPerSec: real): string {
        const b = Math.max(0, Number(bytesPerSec) || 0);
        if (b >= 1024 * 1024) {
            const mb = b / (1024 * 1024);
            return mb >= 10 ? `${Math.round(mb)}M` : `${mb.toFixed(1)}M`;
        }
        if (b >= 1024)
            return `${Math.round(b / 1024)}K`;
        return "0K";
    }

    function formatPomo(sec: int): string {
        const s = Math.max(0, Math.floor(sec));
        const m = Math.floor(s / 60).toString().padStart(2, "0");
        const rem = (s % 60).toString().padStart(2, "0");
        return `${m}:${rem}`;
    }

    function togglePomodoro(): void {
        pomoRunning = !pomoRunning;
    }

    function cycleOrResetPomodoro(): void {
        if (pomoRunning)
            return;
        const full = Quiet.dockPomodoroMinutes * 60;
        if (pomoRemaining !== full) {
            pomoRemaining = full;
        } else {
            const idx = pomoPresets.indexOf(Quiet.dockPomodoroMinutes);
            const nextMins = pomoPresets[(idx + 1) % pomoPresets.length];
            Quiet.setDockPomodoroMinutes(nextMins);
        }
    }

    function progressStats(): var {
        const now = Time.date;
        const y = now.getFullYear();
        const m = now.getMonth();
        const d = now.getDate();
        const mode = Quiet.dockProgressMode;
        if (mode === "month") {
            const daysInMonth = new Date(y, m + 1, 0).getDate();
            const frac = Math.max(0, Math.min(1, ((d - 1) + (now.getHours() + now.getMinutes() / 60) / 24) / Math.max(1, daysInMonth)));
            return {
                label: Tr.formatDateTime(now, "MMM"),
                total: daysInMonth,
                fraction: frac,
                percent: Math.round(frac * 100),
                litDots: Math.round(frac * 24)
            };
        }
        if (mode === "day") {
            const frac = Math.max(0, Math.min(1, (now.getHours() * 60 + now.getMinutes()) / 1440));
            return {
                label: Tr.tr("Day"),
                total: 24,
                fraction: frac,
                percent: Math.round(frac * 100),
                litDots: Math.round(frac * 24)
            };
        }
        const start = new Date(y, 0, 1);
        const end = new Date(y + 1, 0, 1);
        const frac = Math.max(0, Math.min(1, (now.getTime() - start.getTime()) / Math.max(1, end.getTime() - start.getTime())));
        return {
            label: String(y),
            total: Math.round((end - start) / 86400000),
            fraction: frac,
            percent: Math.round(frac * 100),
            litDots: Math.round(frac * 24)
        };
    }

    function paintSmoothArea(ctx: var, w: real, h: real, samples: var, maxVal: real, strokeHex: string, fillRgb: string, fillAlpha: real): void {
        const n = samples ? samples.length : 0;
        if (n < 2 || w <= 2 || h <= 2)
            return;
        const padTop = 2.0;
        const usableH = Math.max(2.0, h - padTop - 1.0);
        const denom = Math.max(0.0001, maxVal);
        const pts = [];
        for (let i = 0; i < n; ++i) {
            const x = (i / (n - 1)) * w;
            const norm = Math.max(0.0, Math.min(1.0, (Number(samples[i]) || 0) / denom));
            const y = padTop + usableH * (1.0 - norm);
            pts.push({ x: x, y: y });
        }

        ctx.save();
        ctx.beginPath();
        ctx.moveTo(pts[0].x, pts[0].y);
        for (let i = 0; i < n - 1; ++i) {
            const mx = (pts[i].x + pts[i + 1].x) * 0.5;
            const my = (pts[i].y + pts[i + 1].y) * 0.5;
            ctx.quadraticCurveTo(pts[i].x, pts[i].y, mx, my);
        }
        ctx.lineTo(pts[n - 1].x, pts[n - 1].y);
        ctx.lineTo(w, h);
        ctx.lineTo(0, h);
        ctx.closePath();

        const grad = ctx.createLinearGradient(0, 0, 0, h);
        grad.addColorStop(0.0, `rgba(${fillRgb}, ${fillAlpha})`);
        grad.addColorStop(1.0, `rgba(${fillRgb}, 0.0)`);
        ctx.fillStyle = grad;
        ctx.fill();

        ctx.beginPath();
        ctx.moveTo(pts[0].x, pts[0].y);
        for (let i = 0; i < n - 1; ++i) {
            const mx = (pts[i].x + pts[i + 1].x) * 0.5;
            const my = (pts[i].y + pts[i + 1].y) * 0.5;
            ctx.quadraticCurveTo(pts[i].x, pts[i].y, mx, my);
        }
        ctx.lineTo(pts[n - 1].x, pts[n - 1].y);
        ctx.strokeStyle = strokeHex;
        ctx.lineWidth = 1.5;
        ctx.lineJoin = "round";
        ctx.lineCap = "round";
        ctx.stroke();
        ctx.restore();
    }
}
