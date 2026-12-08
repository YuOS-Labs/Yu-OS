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

    readonly property int minimizeDurationMs: 420
    readonly property int restoreDurationMs: 440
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
    property string pendingMoveHyprId: ""
    property string pendingRestoreHyprId: ""
    property var pendingRestoreToplevel: null
    property bool restoreCommitted: false
    property bool waitingForSnap: false

    // Up to 4 recent minimized window snapshots (matching Lucent's CACHE = 4) keyed by desktopId/addr
    property var minimizedMeta: ({})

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
        const iFar = flipped ? -iMain1 : iMain0;
        const iNear = flipped ? -iMain0 : iMain1;

        // Lucent Phase A PINCH (0..0.58) & Phase B POUR (near 0.06..0.88, far 0.22..1.0)
        const nearT = bezier(0.32, 0.0, 0.15, 1.0, (clampedP - 0.06) / (0.88 - 0.06));
        const farT = bezier(0.32, 0.0, 0.15, 1.0, (clampedP - 0.22) / (1.0 - 0.22));
        shapeNear = wNear + (iNear - wNear) * nearT;
        shapeFar = wFar + (iFar - wFar) * farT;
        shapeBend = bezier(0.22, 1.0, 0.36, 1.0, clampedP / 0.58);
        shapeFloor = smoother(clampedP);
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

    function beginAnim(isRestore: bool, winRect: var, iconRect: var, tl: var, moveHyprId: string, restoreHyprId: string): void {
        if (!Quiet.barGenie || !screen || !tl)
            return;
        // Only animate windows on this monitor
        const monX = screen.x ?? 0;
        const monY = screen.y ?? 0;
        const monW = screen.width || 1280;
        const monH = screen.height || 800;
        const wCx = winRect.x + winRect.width * 0.5;
        const wCy = winRect.y + winRect.height * 0.5;
        if (wCx < monX - 40 || wCx > monX + monW + 40 || wCy < monY - 40 || wCy > monY + monH + 40)
            return;

        winL = winRect.x - monX;
        winT = winRect.y - monY;
        winR = winL + Math.max(40, winRect.width);
        winB = winT + Math.max(40, winRect.height);

        iconL = iconRect.x;
        iconT = iconRect.y;
        iconR = iconRect.x + Math.max(16, iconRect.width);
        iconB = iconRect.y + Math.max(16, iconRect.height);

        horizFunnel = Quiet.barVertical;
        restoring = isRestore;
        elapsedMs = 0;
        holdElapsedMs = 0;
        fadeElapsedMs = 0;
        holdingRestore = false;
        fadingOut = false;
        restoreCommitted = false;
        overlayOpacity = 1.0;
        pendingMoveHyprId = moveHyprId || "";
        pendingRestoreHyprId = restoreHyprId || "";
        pendingRestoreToplevel = isRestore ? tl : null;
        captureToplevel = tl;
        waitingForSnap = true;
        snapTimeout.restart();
        updateFunnelShape(isRestore ? 1.0 : 0.0);
        // Trigger a fresh frame capture if ScreencopyView is already bound to the same toplevel
        if (snapView.hasContent)
            Qt.callLater(finishSnapAndRun);
    }

    function commitPendingRestore(): void {
        if (restoreCommitted)
            return;
        restoreCommitted = true;
        const id = pendingRestoreHyprId;
        const tl = pendingRestoreToplevel;
        pendingRestoreHyprId = "";
        pendingRestoreToplevel = null;
        if (tl && typeof tl.activate === "function")
            tl.activate();
        else if (id)
            Hypr.act("focus", id, "");
    }

    function finishSnapAndRun(): void {
        if (!waitingForSnap)
            return;
        waitingForSnap = false;
        snapTimeout.stop();
        snapSource.scheduleUpdate();
        active = true;
        if (pendingMoveHyprId) {
            const idToMove = pendingMoveHyprId;
            pendingMoveHyprId = "";
            Hypr.act("move-window", idToMove, "special:minimized");
        }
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
        if (pendingMoveHyprId) {
            const idToMove = pendingMoveHyprId;
            pendingMoveHyprId = "";
            Hypr.act("move-window", idToMove, "special:minimized");
        }
        if (restoring && !restoreCommitted)
            commitPendingRestore();
    }

    // Called from TopBar when user clicks an already-focused single-window Dock icon
    function minimizeDesktopApp(desktopId: string, iconRect: var): bool {
        if (!Quiet.barGenie)
            return false;
        const hyprList = Hypr.toplevels?.values ?? [];
        const norm = Quiet.dockId(desktopId) || desktopId;
        const matches = hyprList.filter(w => {
            const cls = w?.lastIpcObject?.class ?? "";
            const wid = cls ? Quiet.dockId(cls) : (w?.title ? Quiet.dockId(w.title) : "");
            return wid === norm && !(w.workspace?.selector || "").startsWith("special:minimized");
        });
        if (matches.length !== 1)
            return false;
        const hw = matches[0];
        if (!hw.active)
            return false;
        const tl = findToplevel(hw.lastIpcObject?.class ?? desktopId, hw.title ?? "");
        if (!tl)
            return false;
        const at = hw.lastIpcObject?.at ?? [120, 80];
        const sz = hw.lastIpcObject?.size ?? [800, 600];
        const winRect = { x: at[0], y: at[1], width: sz[0], height: sz[1] };
        const key = `${hw.identifier || norm}`;
        activeKey = key;
        const meta = Object.assign({}, minimizedMeta);
        meta[key] = { desktopId: norm, winRect: winRect, ts: Date.now() };
        minimizedMeta = meta;
        beginAnim(false, winRect, iconRect, tl, hw.identifier || "", "");
        return true;
    }

    // Called from TopBar / preview card when clicking a minimized app:
    // keeps the real window hidden in special:minimized while the Genie funnel pours out,
    // then maps & focuses the real window at the exact moment the funnel lands.
    function restoreDesktopApp(desktopId: string, iconRect: var): bool {
        if (!Quiet.barGenie)
            return false;
        const hyprList = Hypr.toplevels?.values ?? [];
        const norm = Quiet.dockId(desktopId) || desktopId;
        const minWin = hyprList.find(w => {
            const cls = w?.lastIpcObject?.class ?? "";
            const wid = cls ? Quiet.dockId(cls) : (w?.title ? Quiet.dockId(w.title) : "");
            return wid === norm && (w.workspace?.selector || "").startsWith("special:minimized");
        });
        if (!minWin)
            return false;
        const tl = findToplevel(minWin.lastIpcObject?.class ?? desktopId, minWin.title ?? "");
        if (!tl)
            return false;
        const key = `${minWin.identifier || norm}`;
        const saved = minimizedMeta[key]?.winRect;
        const at = minWin.lastIpcObject?.at ?? [120, 80];
        const sz = minWin.lastIpcObject?.size ?? [800, 600];
        const winRect = (saved && saved.width > 20 && saved.height > 20)
            ? saved
            : { x: at[0], y: at[1], width: sz[0], height: sz[1] };
        activeKey = key;
        beginAnim(true, winRect, iconRect, tl, "", minWin.identifier || "");
        return true;
    }

    function handleGenieEvent(payload: string): void {
        if (!Quiet.barGenie || !payload)
            return;
        // Format: min:<addr>:<x>:<y>:<w>:<h>:<class>[:<title>]
        // Restores are driven BEFORE mapping via restoreDesktopApp() so the real window
        // never pops in behind the Genie funnel before expansion finishes.
        const parts = payload.split(":");
        if (parts.length < 7)
            return;
        const kind = parts[0];
        if (kind !== "min")
            return;
        const addr = parts[1];
        const x = Number(parts[2]);
        const y = Number(parts[3]);
        const w = Number(parts[4]);
        const h = Number(parts[5]);
        const cls = parts[6];
        const title = parts.length > 7 ? parts.slice(7).join(":") : "";
        if (!isFinite(x) || !isFinite(y) || !isFinite(w) || !isFinite(h) || w < 20 || h < 20)
            return;

        const desktopId = Quiet.dockId(cls) || cls;
        const winRect = { x: x, y: y, width: w, height: h };
        // Remember pre-minimize window rect for later Genie restore
        const meta = Object.assign({}, minimizedMeta);
        meta[addr] = { desktopId: desktopId, winRect: winRect, ts: Date.now() };
        minimizedMeta = meta;

        // Avoid double-triggering when we just initiated the minimize from Dock click
        if (active && !restoring && activeKey === addr)
            return;

        const tl = findToplevel(cls, title);
        if (!tl)
            return;
        const iconRect = topBar.iconRectFor(desktopId);
        activeKey = addr;
        beginAnim(false, winRect, iconRect, tl, "", "");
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

    Timer {
        id: snapTimeout
        interval: 120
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
                // Lucent RESTORE_EASE: fast launch out of the dock icon, soft landing at window rect.
                // Map the real window ONLY right as the funnel lands (raw >= 0.96) so it never pops in early!
                const eased = root.bezier(0.16, 1.0, 0.3, 1.0, raw);
                root.progress = 1.0 - eased;
                root.overlayOpacity = Math.min(1.0, raw * 6.0);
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
        textureSize: Qt.size(Math.max(1, Math.min(1280, snapView.width)), Math.max(1, Math.min(1024, snapView.height)))
    }

    ShaderEffect {
        id: funnelFx

        anchors.fill: parent
        visible: root.active
        opacity: root.overlayOpacity

        property var uWindowTex: snapSource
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
