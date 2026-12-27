pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import qs.components.containers
import qs.services

// Lucent / macOS Genie minimize & restore animation overlay.
// Captures the live Wayland toplevel onto a mipmapped GPU texture via ScreencopyView and runs
// genie_funnel.frag.qsb (exact port of Lucent's genie.rs C2 quintic S-curve + PINCH/POUR cubic Beziers)
// at display refresh rate into / out of the target Dock icon rect on any screen edge.
StyledWindow {
    id: root

    required property TopBar topBar

    readonly property int minimizeDurationMs: 440
    readonly property int restoreDurationMs: 480
    readonly property int restoreHoldMs: 55
    readonly property int fadeOutMs: 65

    // Active animation state
    property bool active: false
    property bool restoring: false
    property real progress: 0
    property real overlayOpacity: 1.0
    property real elapsedMs: 0
    property real holdElapsedMs: 0
    property real fadeElapsedMs: 0
    property bool holdingRestore: false
    property bool fadingOut: false

    // Geometry in logical screen px
    property real winL: 0
    property real winT: 0
    property real winR: 100
    property real winB: 100
    property real iconL: 0
    property real iconT: 0
    property real iconR: 40
    property real iconB: 40
    property bool horizFunnel: false
    property bool flipped: false
    property real shapeNear: 100
    property real shapeFar: 0
    property real shapeBend: 0
    property real shapeFloor: 0

    // Snapshot & deferred window action state
    property var captureToplevel: null
    property string activeKey: ""
    property string activeDesktopId: ""
    // Window still on screen until this overlay covers it with its snapshot.
    property string pendingMinimizeKey: ""
    property int coverSwaps: 0
    property string pendingRestoreHyprId: ""
    property var pendingRestoreToplevel: null
    property bool restoreCommitted: false
    property bool waitingForSnap: false
    property bool usingCachedTexture: false
    property var activeCachedResult: null

    // Up to 4 cached window snapshots (matching Lucent's CACHE = 4 in genie_funnel.rs):
    // holds { key, desktopId, winRect, result } so Genie restore runs at 0ms while the
    // real window stays hidden in special:minimized.
    property var snapCache: []
    // Local live index of minimized windows from both Dock clicks and Hyprland socket2 events.
    property var minimizedTrack: ({})

    function storeCachedSnap(key: string, desktopId: string, winRect: var, result: var): void {
        if (!result || !result.url)
            return;
        const next = snapCache.filter(e => e.key !== key);
        next.push({
            key: key,
            desktopId: desktopId,
            winRect: { x: winRect.x, y: winRect.y, width: winRect.width, height: winRect.height },
            result: result
        });
        while (next.length > 4)
            next.shift();
        snapCache = next;
    }

    function findCachedSnap(key: string, desktopId: string): var {
        for (let i = snapCache.length - 1; i >= 0; --i) {
            if (snapCache[i].key === key)
                return snapCache[i];
        }
        for (let i = snapCache.length - 1; i >= 0; --i) {
            if (snapCache[i].desktopId === desktopId)
                return snapCache[i];
        }
        return null;
    }

    // No picture of an App stays here once it is locked.
    Connections {
        target: AppLock

        function onLockedChanged(): void {
            root.snapCache = root.snapCache.filter(snap => !AppLock.isLocked(snap.desktopId));
        }
    }

    // Exact Lucent cubic-bezier solver (genie.rs: bezier)
    function bezier(x1: real, y1: real, x2: real, y2: real, x: real): real {
        if (x <= 0.0)
            return 0.0;
        if (x >= 1.0)
            return 1.0;
        let lo = 0.0;
        let hi = 1.0;
        for (let iter = 0; iter < 20; ++iter) {
            const mid = 0.5 * (lo + hi);
            const u = 1.0 - mid;
            const bx = 3.0 * u * u * mid * x1 + 3.0 * u * mid * mid * x2 + mid * mid * mid;
            if (bx < x)
                lo = mid;
            else
                hi = mid;
        }
        const t = 0.5 * (lo + hi);
        const u = 1.0 - t;
        return 3.0 * u * u * t * y1 + 3.0 * u * t * t * y2 + t * t * t;
    }

    function smoother(x: real): real {
        const t = Math.max(0.0, Math.min(1.0, x));
        return t * t * t * (t * (6.0 * t - 15.0) + 10.0);
    }

    function updateFunnelShape(p: real): void {
        const clampedP = Math.max(0.0, Math.min(1.0, p));
        const wMain0 = horizFunnel ? winL : winT;
        const wMain1 = horizFunnel ? winR : winB;
        const iMain0 = horizFunnel ? iconL : iconT;
        const iMain1 = horizFunnel ? iconR : iconB;

        const wMid = 0.5 * (wMain0 + wMain1);
        const iMid = 0.5 * (iMain0 + iMain1);
        flipped = iMid < wMid;

        const wFar = flipped ? -wMain1 : wMain0;
        const wNear = flipped ? -wMain0 : wMain1;
        const iNear = flipped ? -iMain0 : iMain1;

        // Real macOS Genie two-phase pour:
        // Phase A (0..0.42): straight window sides morph into the curved funnel anchored at the icon.
        // Phase B: near edge glides smoothly into the icon (0..0.55); far edge follows (0.18..1.0),
        // staying wide while away from the panel and pinching to a sharp point only right at the icon.
        const nearT = bezier(0.25, 0.1, 0.25, 1.0, clampedP / 0.55);
        const farT = bezier(0.42, 0.0, 0.22, 1.0, (clampedP - 0.18) / (1.0 - 0.18));
        shapeNear = wNear + (iNear - wNear) * nearT;
        shapeFar = wFar + (iNear - wFar) * farT;
        shapeBend = bezier(0.25, 0.9, 0.35, 1.0, clampedP / 0.42);
        shapeFloor = 0.0;
    }

    function findToplevel(cls: string, title: string): var {
        const wlList = (typeof ToplevelManager !== "undefined" && ToplevelManager?.toplevels?.values)
            ? ToplevelManager.toplevels.values : [];
        const normId = Quiet.dockId(cls) || cls;
        const lowerCls = `${cls || ""}`.toLowerCase();
        const lowerTitle = `${title || ""}`.toLowerCase();

        // Exact title + class match first
        for (const tl of wlList) {
            const tlId = Quiet.toplevelDockId(tl);
            const tlTitle = `${tl.title ?? ""}`.toLowerCase();
            if ((tlId === normId || `${tl.appId ?? ""}`.toLowerCase() === lowerCls)
                && lowerTitle && tlTitle === lowerTitle)
                return tl;
        }
        // Class / dockId match fallback
        for (const tl of wlList) {
            const tlId = Quiet.toplevelDockId(tl);
            if (tlId === normId || `${tl.appId ?? ""}`.toLowerCase() === lowerCls)
                return tl;
        }
        return null;
    }

    function beginAnim(isRestore: bool, key: string, desktopId: string, winRect: var, iconRect: var, tl: var, restoreHyprId: string, cachedEntry: var): void {
        if (!Quiet.barGenie || !screen)
            return;
        if (!cachedEntry && !tl)
            return;
        const monX = screen.x ?? 0;
        const monY = screen.y ?? 0;
        const monW = screen.width || 1280;
        const monH = screen.height || 800;
        const wCx = winRect.x + winRect.width * 0.5;
        const wCy = winRect.y + winRect.height * 0.5;
        const elsewhere = wCx < monX - 40 || wCx > monX + monW + 40 || wCy < monY - 40 || wCy > monY + monH + 40;
        // With a Dock on every display, the one by the window animates it.
        if (elsewhere && !isRestore && Quiet.barShowAllDisplays)
            return;

        stopAnim();
        activeKey = key;
        activeDesktopId = desktopId;
        restoring = isRestore;
        restoreCommitted = false;
        pendingMinimizeKey = isRestore ? "" : key;
        pendingRestoreHyprId = restoreHyprId || "";
        pendingRestoreToplevel = isRestore ? tl : null;
        // The funnel cannot reach another display, so a window there goes and comes back without it.
        if (elsewhere) {
            if (isRestore)
                commitPendingRestore();
            else
                commitMinimize();
            return;
        }

        winL = winRect.x - monX;
        winT = winRect.y - monY;
        winR = winL + Math.max(40, winRect.width);
        winB = winT + Math.max(40, winRect.height);

        // Converge the Genie funnel into a sleek pointed tip (4px wide) at the exact Dock icon center.
        const tipHalf = 2.0;
        const iCx = iconRect.x + iconRect.width * 0.5;
        const iCy = iconRect.y + iconRect.height * 0.5;
        iconL = iCx - tipHalf;
        iconR = iCx + tipHalf;
        iconT = iCy - tipHalf;
        iconB = iCy + tipHalf;

        horizFunnel = Quiet.barVertical;
        elapsedMs = 0;
        holdElapsedMs = 0;
        fadeElapsedMs = 0;
        holdingRestore = false;
        fadingOut = false;
        overlayOpacity = isRestore ? 0.0 : 1.0;
        coverSwaps = 0;
        updateFunnelShape(isRestore ? 1.0 : 0.0);

        if (cachedEntry && cachedEntry.result && cachedEntry.result.url) {
            usingCachedTexture = true;
            activeCachedResult = cachedEntry.result;
            cachedImg.source = cachedEntry.result.url;
            waitingForSnap = false;
            snapTimeout.stop();
            active = true;
            genieAnim.running = true;
            return;
        }

        usingCachedTexture = false;
        activeCachedResult = null;
        captureToplevel = tl;
        waitingForSnap = true;
        snapTimeout.restart();
    }

    function commitPendingRestore(): void {
        if (restoreCommitted)
            return;
        restoreCommitted = true;
        const id = pendingRestoreHyprId;
        const tl = pendingRestoreToplevel;
        const dId = activeDesktopId;
        pendingRestoreHyprId = "";
        pendingRestoreToplevel = null;
        if (dId && minimizedTrack[dId]) {
            const nextTrack = Object.assign({}, minimizedTrack);
            delete nextTrack[dId];
            minimizedTrack = nextTrack;
        }
        if (tl && typeof tl.activate === "function")
            Quiet.activateToplevel(tl, dId);
        else if (id) {
            Hypr.act("focus", id, "");
            if (dId)
                Quiet.raiseWindow(Quiet.matchClassesFor(dId, null), "");
        }
    }

    // Lets the compositor hide the window that has been waiting for this overlay.
    function commitMinimize(): void {
        if (!pendingMinimizeKey)
            return;
        hyprCommand.send(`eval _G.yuos_genie_covered("${pendingMinimizeKey}")`);
        pendingMinimizeKey = "";
    }

    function finishSnapAndRun(): void {
        if (!waitingForSnap)
            return;
        // Set active = true BEFORE clearing waitingForSnap so the overlay window never unmaps mid-transition!
        active = true;
        waitingForSnap = false;
        snapTimeout.stop();
        snapSource.scheduleUpdate();
        // Cache the frozen window snapshot on minimize so later Genie restore is instant (0ms)
        if (!restoring && activeKey) {
            const k = activeKey;
            const dId = activeDesktopId;
            const monX = screen?.x ?? 0;
            const monY = screen?.y ?? 0;
            const rectCopy = { x: winL + monX, y: winT + monY, width: winR - winL, height: winB - winT };
            snapView.grabToImage(res => root.storeCachedSnap(k, dId, rectCopy, res));
        }
        if (!pendingMinimizeKey)
            genieAnim.running = true;
    }

    function stopAnim(): void {
        genieAnim.running = false;
        snapTimeout.stop();
        waitingForSnap = false;
        active = false;
        holdingRestore = false;
        fadingOut = false;
        overlayOpacity = 0;
        captureToplevel = null;
        usingCachedTexture = false;
        activeCachedResult = null;
        commitMinimize();
        if (restoring && !restoreCommitted)
            commitPendingRestore();
    }

    function isMinimizedWindow(w: var): bool {
        if (!w || !w.workspace)
            return false;
        const sel = `${w.workspace.selector || ""}`;
        const nm = `${w.workspace.name || ""}`;
        return sel === "special:minimized" || nm === "special:minimized"
            || sel.startsWith("special:minimized") || nm.startsWith("special:minimized");
    }

    // Called from TopBar when user clicks an already-focused single-window Dock icon.
    // The compositor answers with the same yuos-genie:min event as the window's own minimize button.
    function minimizeDesktopApp(desktopId: string): bool {
        if (!Quiet.barGenie)
            return false;
        const hyprList = Hypr.toplevels?.values ?? [];
        const norm = Quiet.dockId(desktopId) || desktopId;
        const matches = hyprList.filter(w => {
            const cls = w?.lastIpcObject?.class ?? "";
            const wid = cls ? Quiet.dockId(cls) : (w?.title ? Quiet.dockId(w.title) : "");
            return wid === norm && !isMinimizedWindow(w);
        });
        if (matches.length !== 1)
            return false;
        const hw = matches[0];
        if (!hw.active)
            return false;
        // If another visible window on the same workspace sits above hw in z-order,
        // do not minimize — let Quiet.activate() raise hw to the top instead.
        const hwIdx = hyprList.indexOf(hw);
        const hwWs = hw.workspace?.selector ?? "";
        const hwAt = hw.lastIpcObject?.at ?? [0, 0];
        const hwSz = hw.lastIpcObject?.size ?? [0, 0];
        for (let i = hwIdx + 1; i < hyprList.length; ++i) {
            const other = hyprList[i];
            if (!other || isMinimizedWindow(other))
                continue;
            if ((other.workspace?.selector ?? "") !== hwWs)
                continue;
            const oAt = other.lastIpcObject?.at ?? [0, 0];
            const oSz = other.lastIpcObject?.size ?? [0, 0];
            if (oAt[0] < hwAt[0] + hwSz[0] && oAt[0] + oSz[0] > hwAt[0]
                && oAt[1] < hwAt[1] + hwSz[1] && oAt[1] + oSz[1] > hwAt[1])
                return false;
        }
        const tl = findToplevel(hw.lastIpcObject?.class ?? desktopId, hw.title ?? "");
        if (!tl)
            return false;
        tl.minimized = true;
        return true;
    }

    // Called from TopBar / preview card when clicking a minimized app:
    // keeps the real window hidden in special:minimized while the Genie funnel pours out
    // from the pointed Dock icon tip using the cached GPU snapshot, then maps the real window on landing.
    function restoreDesktopApp(desktopId: string, iconRect: var): bool {
        const norm = Quiet.dockId(desktopId) || desktopId;
        if (!Quiet.barGenie || AppLock.isLocked(norm))
            return false;
        const hyprList = Hypr.toplevels?.values ?? [];
        const minWin = hyprList.find(w => {
            const cls = w?.lastIpcObject?.class ?? "";
            const wid = cls ? Quiet.dockId(cls) : (w?.title ? Quiet.dockId(w.title) : "");
            return wid === norm && isMinimizedWindow(w);
        });
        const tracked = minimizedTrack[norm] ?? null;
        if (!minWin && !tracked)
            return false;
        const cls = minWin ? (minWin.lastIpcObject?.class ?? desktopId) : (tracked.cls || desktopId);
        const title = minWin ? (minWin.title ?? "") : (tracked.title || "");
        const tl = findToplevel(cls, title);
        // Desktop identifiers end in the decimal form of the stable window ID the snapshots are kept under.
        const key = minWin ? Number(minWin.identifier.split(":").pop()).toString(16) : tracked.key;
        const cached = findCachedSnap(key, norm);
        if (!cached && !tl)
            return false;
        const at = minWin?.lastIpcObject?.at ?? [120, 80];
        const sz = minWin?.lastIpcObject?.size ?? [800, 600];
        const fallbackRect = (tracked && tracked.winRect && tracked.winRect.width > 20)
            ? tracked.winRect
            : { x: at[0], y: at[1], width: sz[0], height: sz[1] };
        const winRect = (cached && cached.winRect && cached.winRect.width > 20 && cached.winRect.height > 20)
            ? cached.winRect
            : fallbackRect;
        beginAnim(true, key, norm, winRect, iconRect, tl, minWin?.identifier || "", cached);
        return true;
    }

    function handleGenieEvent(payload: string): void {
        if (!Quiet.barGenie || !payload)
            return;
        // Format: min:<addr>:<x>:<y>:<w>:<h>:<class>[:<title>] or res:...
        const parts = payload.split(":");
        if (parts.length < 7)
            return;
        const kind = parts[0];
        const addr = parts[1];
        const x = Number(parts[2]);
        const y = Number(parts[3]);
        const w = Number(parts[4]);
        const h = Number(parts[5]);
        const cls = parts[6];
        const title = parts.length > 7 ? parts.slice(7).join(":") : "";
        const desktopId = Quiet.dockId(cls) || cls;

        if (kind === "res") {
            if (desktopId && minimizedTrack[desktopId]) {
                const nextTrack = Object.assign({}, minimizedTrack);
                delete nextTrack[desktopId];
                minimizedTrack = nextTrack;
            }
            return;
        }
        if (kind !== "min")
            return;
        if (!isFinite(x) || !isFinite(y) || !isFinite(w) || !isFinite(h) || w < 20 || h < 20)
            return;

        const winRect = { x: x, y: y, width: w, height: h };
        const nextTrack = Object.assign({}, minimizedTrack);
        nextTrack[desktopId] = { key: addr, cls: cls, title: title, winRect: winRect };
        minimizedTrack = nextTrack;

        const focused = ToplevelManager.activeToplevel;
        const tl = focused?.appId === cls && focused.title === title ? focused : findToplevel(cls, title);
        if (tl)
            beginAnim(false, addr, desktopId, winRect, topBar.iconRectFor(desktopId), tl, "", null);
    }

    // Discover Hyprland .socket2.sock path once on startup (same pattern as MissionControl.qml)
    property string hyprSock2Path: ""

    Component.onCompleted: {
        const sig = Quickshell.env("HYPRLAND_INSTANCE_SIGNATURE");
        const rt = Quickshell.env("XDG_RUNTIME_DIR");
        if (sig && rt)
            hyprSock2Path = `${rt}/hypr/${sig}/.socket2.sock`;
    }

    Socket {
        id: hyprEvents

        path: root.hyprSock2Path
        connected: root.hyprSock2Path !== ""
        parser: SplitParser {
            onRead: line => {
                if (line && line.startsWith("custom>>yuos-genie:"))
                    root.handleGenieEvent(line.slice("custom>>yuos-genie:".length));
            }
        }
    }

    Socket {
        id: hyprCommand

        property string command: ""

        function send(text: string): void {
            command = text;
            connected = true;
        }

        path: root.hyprSock2Path.replace(".socket2.sock", ".socket.sock")
        parser: SplitParser {
            splitMarker: ""
        }
        onConnectedChanged: {
            if (connected) {
                write(command);
                flush();
            }
        }
    }

    // Starts the pour once the snapshot is on screen over the real window. FrameAnimation cannot tell: with
    // several Shell windows open it ticks on a timer, not on this window's frames.
    Connections {
        target: funnelFx.Window.window
        enabled: root.active && root.pendingMinimizeKey !== ""

        function onFrameSwapped(): void {
            // Each swap waits for the frame before it to be shown, and the first may predate the snapshot.
            if (++root.coverSwaps < 3) {
                funnelFx.update();
                return;
            }
            root.commitMinimize();
            genieAnim.running = true;
        }
    }

    Timer {
        id: snapTimeout
        interval: 600
        onTriggered: {
            if (root.waitingForSnap) {
                if (snapView.hasContent)
                    root.finishSnapAndRun();
                else
                    root.stopAnim();
            }
        }
    }

    FrameAnimation {
        id: genieAnim

        running: false
        onTriggered: {
            const dtMs = Math.min(40, Math.max(1, genieAnim.frameTime * 1000));
            if (root.holdingRestore) {
                root.holdElapsedMs += dtMs;
                if (root.holdElapsedMs >= root.restoreHoldMs) {
                    root.holdingRestore = false;
                    root.fadingOut = true;
                    root.fadeElapsedMs = 0;
                }
                return;
            }
            if (root.fadingOut) {
                root.fadeElapsedMs += dtMs;
                const f = Math.min(1.0, root.fadeElapsedMs / root.fadeOutMs);
                root.overlayOpacity = 1.0 - f;
                if (f >= 1.0)
                    root.stopAnim();
                return;
            }

            root.elapsedMs += dtMs;
            const dur = root.restoring ? root.restoreDurationMs : root.minimizeDurationMs;
            const raw = Math.min(1.0, root.elapsedMs / dur);

            if (root.restoring) {
                // Smooth graceful Genie pour-out from the pointed Dock icon tip to full window rect.
                // Map the real window ONLY right as the funnel lands (raw >= 0.96) so it never pops in early!
                const eased = root.bezier(0.22, 0.61, 0.36, 1.0, raw);
                root.progress = 1.0 - eased;
                root.overlayOpacity = Math.min(1.0, raw * 8.0);
                if (raw >= 0.96 && !root.restoreCommitted)
                    root.commitPendingRestore();
            } else {
                root.progress = raw;
                // Gentle fade right at the very tip (p > 0.88) as the tail vanishes into the icon
                root.overlayOpacity = raw > 0.88 ? Math.max(0.0, 1.0 - (raw - 0.88) / 0.12) : 1.0;
            }
            root.updateFunnelShape(root.progress);

            if (raw >= 1.0) {
                if (root.restoring) {
                    if (!root.restoreCommitted)
                        root.commitPendingRestore();
                    root.holdingRestore = true;
                    root.holdElapsedMs = 0;
                } else {
                    root.stopAnim();
                }
            }
        }
    }

    name: "yuos-genie"
    anchors {
        top: true
        bottom: true
        left: true
        right: true
    }
    exclusiveZone: -1
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
    visible: root.active || root.waitingForSnap
    mask: Region {}

    ScreencopyView {
        id: snapView

        x: -10000
        y: -10000
        width: Math.max(1, Math.round(root.winR - root.winL))
        height: Math.max(1, Math.round(root.winB - root.winT))
        captureSource: root.captureToplevel
        live: root.waitingForSnap
        paintCursor: false
        visible: root.waitingForSnap || root.active

        onHasContentChanged: {
            if (hasContent && root.waitingForSnap)
                Qt.callLater(root.finishSnapAndRun);
        }
    }

    ShaderEffectSource {
        id: snapSource

        sourceItem: snapView
        live: false
        hideSource: false
        mipmap: true
        smooth: true
    }

    Image {
        id: cachedImg

        x: -10000
        y: -10000
        width: Math.max(1, Math.round(root.winR - root.winL))
        height: Math.max(1, Math.round(root.winB - root.winT))
        fillMode: Image.Stretch
        smooth: true
        mipmap: true
        cache: false
        visible: root.usingCachedTexture && root.active
    }

    ShaderEffectSource {
        id: cachedSource

        sourceItem: cachedImg
        live: root.usingCachedTexture && root.active
        hideSource: false
        mipmap: true
        smooth: true
        textureSize: Qt.size(Math.max(1, Math.min(1280, cachedImg.width)), Math.max(1, Math.min(1024, cachedImg.height)))
    }

    ShaderEffect {
        id: funnelFx

        anchors.fill: parent
        visible: root.active
        opacity: root.overlayOpacity

        property var uWindowTex: root.usingCachedTexture ? cachedSource : snapSource
        property vector2d uScreenSize: Qt.vector2d(width, height)
        property vector4d uWinRect: Qt.vector4d(root.winL, root.winT, root.winR, root.winB)
        property vector4d uIconRect: Qt.vector4d(root.iconL, root.iconT, root.iconR, root.iconB)
        property real uVertical: root.horizFunnel ? 1.0 : 0.0
        property real uFlipped: root.flipped ? 1.0 : 0.0
        property real uNear: root.shapeNear
        property real uFar: root.shapeFar
        property real uBend: root.shapeBend
        property real uFloor: root.shapeFloor
        property real uCornerRadius: 12.0

        fragmentShader: Qt.resolvedUrl("../../assets/shaders/genie_funnel.frag.qsb")
    }
}
