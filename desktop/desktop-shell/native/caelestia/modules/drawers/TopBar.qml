pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Shapes
import QtQuick.Controls.Basic
import Quickshell
import Quickshell.Bluetooth
import Quickshell.Wayland
import Quickshell.Widgets
import Quickshell.Services.UPower
import Caelestia.Config
import Caelestia.I18n
import Caelestia.Images
import qs.components
import qs.components.containers
import qs.services

StyledWindow {
    id: root

    signal menuRequested(string name, real position)
    signal widgetPopupRequested(string name, string triggerId, real position)
    signal trayMenuRequested(real position)
    signal pinMenuRequested(string desktopId, real position)
    signal barMenuRequested(real position)
    signal dockWidgetMenuRequested(string widgetId, real position)
    signal launched()

    property string menuPage
    property string activeWidgetPopupId: ""
    property var genieOverlay: null
    property DockItem hoveredApp
    // The focused App. Its mark slides over from the one before: the edge in front arrives
    // first and the one behind catches up.
    property DockItem activeApp
    property Item statusHovered
    property Item statusOpen
    property DockItem markedApp
    property string previewDesktopId: ""
    property real previewAnchorPos: 0
    property bool previewPopupHovered: false
    // The pointer has rested on an icon, so the next ones are named without a delay.
    property bool rested: false
    property bool autoHideRevealed: false

    readonly property bool isVertical: Quiet.barVertical
    readonly property bool floating: Quiet.barFloating
    readonly property int barThickness: Quiet.barHeight
    readonly property int edgeGap: Quiet.barEdgeGap
    readonly property int outerExtent: barThickness + edgeGap
    readonly property int headroom: floating ? 38 : (Quiet.barMagnify ? 30 : 0)
    readonly property int padCross: barThickness <= 38 ? 3 : (barThickness <= 48 ? 5 : 6)
    readonly property int padMain: floating ? Math.max(8, padCross + 4) : 8
    readonly property int sectionGap: floating ? 8 : 6
    readonly property int dockRadius: floating ? Math.min(22, Math.floor(barThickness / 2)) : 0
    readonly property int cardRadius: floating ? Math.max(8, dockRadius - padCross - 1) : Tokens.rounding.small
    readonly property int btnSize: Math.max(28, barThickness - padCross * 2)
    readonly property int statusBtnPad: 4
    readonly property int minimumTextSize: 11
    readonly property int statusIconBtnWidth: 16 + statusBtnPad * 2
    readonly property int statusSpacing: 0
    readonly property int iconPx: Math.min(Quiet.barIconPx, Math.max(20, 2 * Math.round(barThickness * 0.635 / 2)))
    readonly property int itemLength: Math.max(34, iconPx + 10)
    readonly property int itemWidth: isVertical ? btnSize : itemLength
    readonly property int itemHeight: isVertical ? itemLength : btnSize
    readonly property int itemSpacing: 2
    readonly property int itemStep: (isVertical ? itemHeight : itemWidth) + itemSpacing
    readonly property real logoScale: Math.min(28, Math.max(18, iconPx * 0.85)) / 24.0
    readonly property bool isLightBar: Quiet.barPalette.light
    readonly property bool magnifies: !isVertical && Quiet.barMagnify
    readonly property bool mediaPlaying: Boolean(Players.active && Players.active.isPlaying)

    readonly property bool hasFullscreen: {
        const mon = screen ? Hypr.monitorFor(screen) : null;
        const ws = mon?.activeWorkspace;
        if (!ws)
            return false;
        return ws.toplevels.values.some(t => (t.lastIpcObject?.fullscreen ?? 0) > 1);
    }

    readonly property bool barShown: (!Quiet.barAutoHide && !hasFullscreen)
        || autoHideRevealed
        || barHover.hovered
        || capsuleHover.hovered
        || root.menuPage !== ""
        || root.previewDesktopId !== ""
        || root.previewPopupHovered
        || Quiet.reordering
        || Quiet.agentVoiceActive
    property real slideProgress: barShown ? 1 : 0
    // How far the Dock reaches into windows that keep out of the reserved zone: one that hides
    // itself reserves none.
    readonly property real overlap: Quiet.barAutoHide || hasFullscreen ? outerExtent * slideProgress : 0

    readonly property real capsuleX: barCapsule.x
    readonly property real capsuleY: barCapsule.y
    readonly property real capsuleWidth: barCapsule.width
    readonly property real capsuleHeight: barCapsule.height

    readonly property int agentAnchorX: isVertical
        ? (Quiet.barPosition === "right" ? Math.max(0, (screen ? Math.round(screen.width) : 1280) - outerExtent) : edgeGap)
        : Math.round(barCapsule.x + leading.x)
    readonly property int agentAnchorY: isVertical
        ? Math.round(barCapsule.y + verticalLeading.y)
        : (Quiet.barPosition === "bottom" ? Math.max(0, (screen ? Math.round(screen.height) : 800) - outerExtent) : edgeGap)

    // --- Local dock magnification (hovered icon + immediate neighbours only; rest of strip stays still) ---
    readonly property var magProfile: [1.34, 1.08, 1.0]
    readonly property real magPeak: 1.34
    readonly property real magLiftPx: 4.0
    readonly property real magPartPx: 3.5
    property bool magActive: false
    property bool magnifying: false
    property real magWeight: 0
    property real magCursorCapsuleX: 0
    property real magCursorCapsuleY: 0
    property var magScales: []
    property var magShifts: []
    property var magLifts: []
    property int magVersion: 0
    property int magBestIndex: -1
    property real magBestScale: 1.0
    property real magBestCenterX: 0
    property real agentMagScale: 1.0
    readonly property real agentMagLift: ((Quiet.barPosition === "bottom" || Quiet.barPosition === "right") ? -1.0 : 1.0)
        * magLiftPx * Math.max(0, agentMagScale - 1.0) / (magPeak - 1.0)
    property real glintAlpha: 0
    property real glintX: 0
    property real glintVel: 0
    property real glassHoverCross: 1.0
    property real mediaWash: mediaPlaying ? 0.65 : 0.0
    // The light around the Dock while music plays, in the colour of its cover.
    property color mediaTint: {
        const cover = coverColour.dominantColour;
        return coverArt.status === Image.Ready && cover.hslSaturation > 0.12
            ? Qt.hsla(cover.hslHue, Math.max(0.62, cover.hslSaturation), Math.max(0.46, Math.min(0.6, cover.hslLightness)), 1)
            : Quiet.barAccent;
    }

    Behavior on mediaTint {
        ColorAnimation {
            duration: Motion.ms(900)
            easing.type: Easing.InOutQuad
        }
    }

    ImageAnalyser {
        id: coverColour

        sourceItem: coverArt.status === Image.Ready ? coverArt : null
        rescaleSize: 48
    }
    readonly property bool liquidGlassActive: root.floating && Quiet.barLiquidGlass

    Behavior on mediaWash {
        NumberAnimation {
            duration: Motion.ms(700)
            easing.type: Easing.InOutQuad
        }
    }

    function iconRectFor(desktopId: string): var {
        const norm = Quiet.dockId(desktopId) || desktopId;
        const winScreenX = (isVertical && Quiet.barPosition === "right")
            ? Math.max(0, (screen ? screen.width : 1280) - root.width) : 0;
        const winScreenY = (!isVertical && Quiet.barPosition === "bottom")
            ? Math.max(0, (screen ? screen.height : 800) - root.height) : 0;
        const n = Quiet.dock.count;
        let idx = -1;
        for (let i = 0; i < n; ++i) {
            if (Quiet.dock.get(i).desktopId === norm) {
                idx = i;
                break;
            }
        }
        if (idx >= 0) {
            if (isVertical) {
                const stripY = barCapsule.y + verticalLeading.y + vDock.y;
                const iy = winScreenY + stripY + idx * itemStep - vDock.contentY;
                const ix = winScreenX + barCapsule.x + (barCapsule.width - iconPx) * 0.5;
                return { x: ix, y: Math.max(winScreenY + stripY, Math.min(winScreenY + stripY + vDock.height - itemHeight, iy)), width: iconPx, height: itemHeight };
            } else {
                const stripX = barCapsule.x + leading.x + dock.x;
                const ix = winScreenX + stripX + idx * itemStep - dock.contentX;
                const iy = winScreenY + barCapsule.y + (barCapsule.height - iconPx) * 0.5;
                return { x: Math.max(winScreenX + stripX, Math.min(winScreenX + stripX + dock.width - itemWidth, ix)), y: iy, width: itemWidth, height: iconPx };
            }
        }
        return {
            x: winScreenX + barCapsule.x + (barCapsule.width - iconPx) * 0.5,
            y: winScreenY + barCapsule.y + (barCapsule.height - iconPx) * 0.5,
            width: iconPx,
            height: iconPx
        };
    }

    function magProfileAt(dist: real): real {
        const x = Math.abs(dist);
        const last = magProfile.length - 1;
        if (!isFinite(x) || x >= last)
            return 1.0;
        const i = Math.floor(x);
        const k = (1 - Math.cos(Math.PI * (x - i))) / 2;
        return magProfile[i] + (magProfile[i + 1] - magProfile[i]) * k;
    }

    function magScaleAt(idx: int): real {
        const _v = magVersion;
        return (idx >= 0 && idx < magScales.length) ? magScales[idx] : 1.0;
    }

    function magShiftAt(idx: int): real {
        const _v = magVersion;
        return (idx >= 0 && idx < magShifts.length) ? magShifts[idx] : 0.0;
    }

    function magLiftAt(idx: int): real {
        const _v = magVersion;
        return (idx >= 0 && idx < magLifts.length) ? magLifts[idx] : 0.0;
    }

    function wakeMag(): void {
        if (!magAnim.running)
            magAnim.running = true;
    }

    function resetMag(): void {
        magWeight = 0;
        magScales = [];
        magShifts = [];
        magLifts = [];
        magBestIndex = -1;
        magBestScale = 1.0;
        agentMagScale = 1.0;
        glintAlpha = 0;
        glintVel = 0;
        magnifying = false;
        magVersion += 1;
    }

    FrameAnimation {
        id: magAnim

        running: false
        onTriggered: {
            const dt = Math.min(0.05, Math.max(0.001, magAnim.frameTime));
            const k = 1.0 - Math.exp(-dt * 18.0);
            const inside = root.magActive && !Quiet.reordering;
            const n = Quiet.dock.count;
            const slotMain = root.isVertical ? root.itemHeight : root.itemWidth;
            const gap = root.itemSpacing;
            const step = root.itemStep;
            const liftDir = (Quiet.barPosition === "bottom" || Quiet.barPosition === "right") ? -1.0 : 1.0;

            let moving = false;
            let settled = true;

            // Specular rim glint spring (critically damped, omega = 45 rad/s like Lucent's GLASS_OMEGA)
            const gTarget = inside ? 1.0 : 0.0;
            root.glintAlpha += (gTarget - root.glintAlpha) * k;
            if (Math.abs(gTarget - root.glintAlpha) > 0.003)
                moving = true;
            if (root.glintAlpha > 0.005)
                settled = false;

            const axisTarget = root.isVertical ? root.magCursorCapsuleY : root.magCursorCapsuleX;
            if (root.glintAlpha < 0.03 && gTarget > 0) {
                root.glintX = axisTarget;
                root.glintVel = 0;
            } else {
                const d = root.glintX - axisTarget;
                const e = Math.exp(-45.0 * dt);
                const c = (root.glintVel + 45.0 * d) * dt;
                root.glintX = axisTarget + (d + c) * e;
                root.glintVel = (root.glintVel - c * 45.0) * e;
            }
            if (Math.abs(root.glintVel) > 2.0 || Math.abs(root.glintX - axisTarget) > 0.5)
                moving = true;

            // Smooth cross-axis hover coordinate (-1 at screen-edge rim .. +1 at screen-center rim)
            const crossHalf = Math.max(1.0, (root.isVertical ? barCapsule.width : barCapsule.height) * 0.5);
            const crossPos = root.isVertical ? root.magCursorCapsuleX : root.magCursorCapsuleY;
            const gyTarget = inside
                ? Math.max(-1.0, Math.min(1.0, ((crossPos - crossHalf) / crossHalf) * liftDir))
                : 1.0;
            root.glassHoverCross += (gyTarget - root.glassHoverCross) * k;
            if (Math.abs(gyTarget - root.glassHoverCross) > 0.003)
                moving = true;

            // The Agent button uses the same magnification profile as the App icons.
            const agentButton = root.isVertical ? verticalAgentButton : horizontalAgentButton;
            const agentCenter = root.isVertical
                ? verticalLeading.y + agentButton.y + agentButton.height * 0.5
                : leading.x + agentButton.x + agentButton.width * 0.5;
            const agentTarget = inside && Quiet.barMagnify && Quiet.barShowAgent
                ? root.magProfileAt((axisTarget - agentCenter) / Math.max(1, step))
                : 1.0;
            root.agentMagScale += (agentTarget - root.agentMagScale) * k;
            if (Math.abs(agentTarget - root.agentMagScale) > 0.002)
                moving = true;
            if (Math.abs(root.agentMagScale - 1.0) > 0.002)
                settled = false;

            // Strictly local magnification: hovered icon + immediate neighbours only (dist < 2).
            // Icons >= 2 slots away stay fixed at scale 1.0 and shift 0 px.
            const stripOrigin = root.isVertical
                ? (verticalLeading.y + vDock.y)
                : (leading.x + dock.x);
            const stripSpan = root.isVertical ? vDock.height : dock.width;
            const stripScroll = root.isVertical ? vDock.contentY : dock.contentX;
            const cursorInStrip = axisTarget - stripOrigin;
            const overStrip = inside && Quiet.barMagnify && n > 0
                && cursorInStrip >= -step * 0.35
                && cursorInStrip <= stripSpan + step * 0.35;

            const wTarget = overStrip ? 1.0 : 0.0;
            root.magWeight += (wTarget - root.magWeight) * k;
            if (Math.abs(wTarget - root.magWeight) > 0.002)
                moving = true;

            if (n > 0 && (root.magWeight > 0.002 || root.magScales.length > 0)) {
                const scales = new Array(n);
                const shifts = new Array(n);
                const lifts = new Array(n);
                const totalResting = n * slotMain + Math.max(0, n - 1) * gap;
                const cx = Math.max(0, Math.min(totalResting, cursorInStrip + stripScroll));

                let bestIdx = -1;
                let bestScale = 0;

                for (let i = 0; i < n; ++i) {
                    const prevS = i < root.magScales.length ? root.magScales[i] : 1.0;
                    const prevSh = i < root.magShifts.length ? root.magShifts[i] : 0.0;
                    const restCenter = i * step + slotMain * 0.5;
                    const u = (restCenter - cx) / Math.max(1, step);
                    const au = Math.abs(u);

                    const prof = root.magProfileAt(au);
                    const sTarget = 1.0 + (prof - 1.0) * root.magWeight;
                    const s = prevS + (sTarget - prevS) * k;

                    // Gentle outward parting for immediate neighbours (peaks at |u|=1, exact 0 at u=0 and |u|>=2).
                    let part = au < 2.0 ? Math.sin(Math.PI * au * 0.5) : 0.0;
                    if ((i === 0 && u < 0) || (i === n - 1 && u > 0))
                        part = 0.0;
                    const shTarget = (u < 0 ? -1.0 : (u > 0 ? 1.0 : 0.0)) * root.magPartPx * part * root.magWeight;
                    const sh = prevSh + (shTarget - prevSh) * k;

                    if (Math.abs(sTarget - s) > 0.002 || Math.abs(shTarget - sh) > 0.05)
                        moving = true;
                    if (Math.abs(s - 1.0) > 0.002 || Math.abs(sh) > 0.05)
                        settled = false;

                    scales[i] = Math.abs(s - 1.0) < 0.0005 && wTarget === 0 ? 1.0 : s;
                    shifts[i] = Math.abs(sh) < 0.02 && wTarget === 0 ? 0.0 : sh;
                    const grow = Math.max(0, scales[i] - 1.0) / (root.magPeak - 1.0);
                    lifts[i] = liftDir * root.magLiftPx * grow;

                    if (scales[i] > bestScale) {
                        bestScale = scales[i];
                        bestIdx = i;
                    }
                }

                root.magScales = scales;
                root.magShifts = shifts;
                root.magLifts = lifts;
                root.magBestIndex = bestIdx;
                root.magBestScale = bestScale;
                if (bestIdx >= 0) {
                    const restC = bestIdx * step + slotMain * 0.5;
                    root.magBestCenterX = stripOrigin + restC - stripScroll + shifts[bestIdx];
                }
                root.magnifying = !settled && root.magWeight > 0.02;
                root.magVersion += 1;
            } else {
                root.magnifying = false;
            }

            if (!inside && settled) {
                root.resetMag();
                magAnim.running = false;
                return;
            }
            if (!moving)
                magAnim.running = false;
        }
    }

    function markPos(app: DockItem): real {
        return isVertical ? app.y : app.x;
    }

    onActiveAppChanged: {
        if (!activeApp) {
            markIdle.restart();
            return;
        }
        markIdle.stop();
        if (activeApp === markedApp)
            return;
        // An icon that has just joined is not in its place yet.
        const moved = markedApp ? markPos(markedApp) - activeApp.index * itemStep : 0;
        markedApp = activeApp;
        markStart.throwFrom(moved, moved > 0);
        markEnd.throwFrom(moved, moved < 0);
    }

    // Between two windows nothing has the focus for a moment. After longer than that the
    // mark appears in place instead of coming from an App that lost it long ago.
    Timer {
        id: markIdle

        interval: 200
        onTriggered: root.markedApp = null
    }

    component MarkEdge: Spring {
        // How far the edge still is from where it belongs.
        function throwFrom(distance: real, leads: bool): void {
            if (Motion.reduced)
                return;
            stiffness = leads ? 640 : 330;
            damping = leads ? 43 : 30;
            value += distance;
            running = true;
        }

        mass: 0.8
    }

    readonly property MarkEdge markStart: MarkEdge {}
    readonly property MarkEdge markEnd: MarkEdge {}

    function openMenu(name: string, button: Item): void {
        const at = button.mapToItem(null, button.width / 2, button.height / 2);
        menuRequested(name, isVertical ? at.y : at.x);
    }

    function publishAgentAnchor(): void {
        if (!screen?.name)
            return;
        Quiet.updateAgentAnchor(screen.name, {
            visible: root.visible && Quiet.barShowAgent,
            position: Quiet.barPosition,
            alignment: Quiet.barAlignment,
            x: root.agentAnchorX,
            y: root.agentAnchorY,
            size: root.btnSize,
            barThickness: root.barThickness,
            autoHide: Quiet.barAutoHide,
            screenWidth: screen ? Math.round(screen.width) : 0,
            screenHeight: screen ? Math.round(screen.height) : 0
        });
    }

    Component.onCompleted: Qt.callLater(publishAgentAnchor)
    onVisibleChanged: Qt.callLater(publishAgentAnchor)
    onWidthChanged: Qt.callLater(publishAgentAnchor)
    onHeightChanged: Qt.callLater(publishAgentAnchor)
    onAgentAnchorXChanged: Qt.callLater(publishAgentAnchor)
    onAgentAnchorYChanged: Qt.callLater(publishAgentAnchor)
    onBarThicknessChanged: Qt.callLater(publishAgentAnchor)
    onBtnSizeChanged: Qt.callLater(publishAgentAnchor)
    readonly property var previewWindows: Quiet.windowsFor(previewDesktopId)
    readonly property string dockTooltip: {
        if (!hoveredApp || hoveredApp.view.moving || previewDesktopId !== "" || menuPage !== "" || Quiet.reordering)
            return "";
        if (magnifies ? magBestScale <= 1.2 : !rested)
            return "";
        const { name, description } = hoveredApp.Accessible;
        return description ? `${name} \u00b7 ${description}` : name;
    }
    // Center of the hovered icon along the panel axis, in screen coordinates.
    readonly property real dockTooltipPos: !hoveredApp ? 0 : isVertical
        ? barCapsule.y + verticalLeading.y + vDock.y + hoveredApp.y - vDock.contentY + hoveredApp.height / 2 + hoveredApp.magShift
        : barCapsule.x + leading.x + dock.x + hoveredApp.x - dock.contentX + hoveredApp.width / 2 + hoveredApp.magShift

    NumberAnimation {
        id: slideAnim
        target: root
        property: "slideProgress"
    }

    onMenuPageChanged: {
        if (menuPage === "" && (Quiet.barAutoHide || hasFullscreen) && !barHover.hovered && !capsuleHover.hovered)
            autoHideTimer.restart();
    }

    onBarShownChanged: {
        if (barShown)
            autoHideTimer.stop();
        slideAnim.stop();
        slideAnim.to = barShown ? 1 : 0;
        slideAnim.duration = Motion.ms(barShown ? 420 : 250);
        slideAnim.easing.type = barShown ? Easing.OutBack : Easing.InCubic;
        slideAnim.easing.overshoot = barShown ? 1.12 : 0;
        slideAnim.start();
    }

    Timer {
        id: autoHideTimer
        interval: 450
        onTriggered: root.autoHideRevealed = false
    }

    Connections {
        target: Quiet
        function onBarAutoHideChanged(): void {
            if (!Quiet.barAutoHide) {
                autoHideTimer.stop();
                root.autoHideRevealed = false;
            }
            Qt.callLater(root.publishAgentAnchor);
        }
        function onBarPositionChanged(): void {
            root.resetMag();
            Qt.callLater(root.publishAgentAnchor);
        }
        function onBarFloatingChanged(): void {
            root.resetMag();
            Qt.callLater(root.publishAgentAnchor);
        }
        function onBarMagnifyChanged(): void {
            if (!Quiet.barMagnify)
                root.resetMag();
        }
        function onBarAlignmentChanged(): void {
            Qt.callLater(root.publishAgentAnchor);
        }
        function onBarShowAgentChanged(): void {
            Qt.callLater(root.publishAgentAnchor);
        }
        function onBarShowAllDisplaysChanged(): void {
            Qt.callLater(root.publishAgentAnchor);
        }
        function onPrimaryDisplayNameChanged(): void {
            Qt.callLater(root.publishAgentAnchor);
        }
    }

    Connections {
        target: Hypr
        function onFocusedMonitorChanged(): void {
            Qt.callLater(root.publishAgentAnchor);
        }
    }

    function closePreview(): void {
        previewOpenTimer.stop();
        previewCloseTimer.stop();
        previewDesktopId = "";
        previewPopupHovered = false;
    }

    onHoveredAppChanged: {
        if (hoveredApp) {
            previewCloseTimer.stop();
            restEnd.stop();
            if (!rested)
                restStart.restart();
            const wins = Quiet.windowsFor(hoveredApp.desktopId);
            if (wins.length > 0) {
                if (previewDesktopId !== "") {
                    previewDesktopId = hoveredApp.desktopId;
                    previewAnchorPos = dockTooltipPos;
                } else {
                    previewOpenTimer.restart();
                }
            } else {
                previewOpenTimer.stop();
                if (!previewPopupHovered)
                    previewCloseTimer.restart();
            }
        } else {
            restStart.stop();
            restEnd.restart();
            previewOpenTimer.stop();
            if (!previewPopupHovered)
                previewCloseTimer.restart();
        }
    }

    onPreviewPopupHoveredChanged: {
        if (previewPopupHovered)
            previewCloseTimer.stop();
        else if (!hoveredApp)
            previewCloseTimer.restart();
    }

    Timer {
        id: restStart

        interval: 450
        onTriggered: root.rested = true
    }

    Timer {
        id: restEnd

        interval: 200
        onTriggered: root.rested = false
    }

    Timer {
        id: previewOpenTimer
        interval: 220
        onTriggered: {
            if (root.hoveredApp && Quiet.windowsFor(root.hoveredApp.desktopId).length > 0) {
                root.previewDesktopId = root.hoveredApp.desktopId;
                root.previewAnchorPos = root.dockTooltipPos;
            }
        }
    }

    Timer {
        id: previewCloseTimer
        interval: 240
        onTriggered: {
            if (!root.previewPopupHovered && (!root.hoveredApp || Quiet.windowsFor(root.hoveredApp.desktopId).length === 0))
                root.previewDesktopId = "";
        }
    }

    name: "yuos-top-bar"
    anchors {
        top: Quiet.barPosition !== "bottom"
        bottom: Quiet.barPosition !== "top"
        left: Quiet.barPosition !== "right"
        right: Quiet.barPosition !== "left"
    }
    implicitWidth: isVertical ? (barThickness + edgeGap + headroom) : (screen ? screen.width : 1280)
    implicitHeight: isVertical ? (screen ? screen.height : 800) : (barThickness + edgeGap + headroom)
    exclusiveZone: !visible || Quiet.barAutoHide || hasFullscreen ? 0 : (barThickness + edgeGap)
    WlrLayershell.layer: WlrLayer.Top
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

    BackgroundEffect.blurRegion: Region {
        readonly property bool active: root.visible && root.slideProgress > 0.02
        x: active ? Math.max(0, Math.round(barContainer.x + barCapsule.x)) : 0
        y: active ? Math.max(0, Math.round(barContainer.y + barCapsule.y)) : 0
        width: active ? Math.max(0, Math.round(barCapsule.width)) : 0
        height: active ? Math.max(0, Math.round(barCapsule.height)) : 0
        radius: root.dockRadius
    }

    mask: Region {
        readonly property bool collapsed: (Quiet.barAutoHide || root.hasFullscreen) && !root.barShown
        readonly property int extraHead: root.magnifying ? 22 : 0
        x: {
            if (collapsed)
                return Quiet.barPosition === "right" ? Math.max(0, root.width - 4) : 0;
            if (!root.isVertical)
                return root.floating ? Math.max(0, Math.round(barCapsule.x)) : 0;
            return Quiet.barPosition === "left"
                ? 0
                : Math.max(0, Math.round(barCapsule.x - extraHead));
        }
        y: {
            if (collapsed)
                return Quiet.barPosition === "bottom" ? Math.max(0, root.height - 4) : 0;
            if (root.isVertical)
                return root.floating ? Math.max(0, Math.round(barCapsule.y)) : 0;
            return Quiet.barPosition === "top"
                ? 0
                : Math.max(0, Math.round(barCapsule.y - extraHead));
        }
        width: {
            if (collapsed)
                return root.isVertical ? 4 : root.width;
            if (!root.isVertical)
                return root.floating ? Math.round(barCapsule.width) : root.width;
            return Math.min(root.width, root.barThickness + root.edgeGap + extraHead);
        }
        height: {
            if (collapsed)
                return root.isVertical ? root.height : 4;
            if (root.isVertical)
                return root.floating ? Math.round(barCapsule.height) : root.height;
            return Math.min(root.height, root.barThickness + root.edgeGap + extraHead);
        }
    }

    readonly property int maxCapsuleWidth: Math.max(240, root.width - 24)
    readonly property int maxCapsuleHeight: Math.max(240, root.height - 24)
    // Dock index where a dragged app would be inserted; -1 when nothing is being dragged over the dock.
    property int dropGapIndex: -1
    readonly property int dropGapSpan: dropGapIndex >= 0 ? itemStep : 0
    readonly property int dockNaturalWidth: Math.max(0, dock.count * root.itemStep - root.itemSpacing) + (isVertical ? 0 : dropGapSpan)
    readonly property int vDockNaturalHeight: Math.max(0, vDock.count * root.itemStep - root.itemSpacing) + (isVertical ? dropGapSpan : 0)

    function dropIndexAt(item: Item, x: real, y: real): int {
        const view = isVertical ? vDock : dock;
        const p = item.mapToItem(view, x, y);
        let along = isVertical ? p.y + view.contentY : p.x + view.contentX;
        if (dropGapIndex >= 0) {
            const gapStart = dropGapIndex * itemStep;
            if (along >= gapStart && along < gapStart + itemStep)
                return dropGapIndex;
            if (along >= gapStart + itemStep)
                along -= itemStep;
        }
        const half = (isVertical ? itemHeight : itemWidth) / 2;
        return Math.max(0, Math.min(view.count, Math.floor((along - half) / itemStep) + 1));
    }
    readonly property int leadingContentBudget: Math.max(0, maxCapsuleWidth - root.padMain * 2 - leading.agentPrefixWidth - status.width - (root.floating ? root.sectionGap * 2 + 1 : 16))
    readonly property int dockWidgetsSepSpan: dock.count > 0 ? (1 + leading.spacing * 2) : 0
    readonly property int minAppDockReserve: Math.min(dockNaturalWidth, Math.max(root.itemStep * 5, Math.round(leadingContentBudget * 0.54)))
    readonly property int maxDockWidgetsWidth: Math.max(0, leadingContentBudget - minAppDockReserve - dockWidgetsSepSpan)
    readonly property int maxDockWidth: Math.max(0, leadingContentBudget - (dockWidgets.visible ? dockWidgets.width + dockWidgetsSepSpan : 0))
    readonly property int maxVDockHeight: Math.max(0, maxCapsuleHeight - root.padMain * 2 - verticalLeading.prefixHeight - verticalStatus.height - (root.floating ? root.sectionGap * 2 + 1 : 16))
    readonly property real slideDistance: root.barThickness + root.edgeGap + 12

    Item {
        id: hoverRoot
        anchors.fill: parent

        HoverHandler {
            id: barHover
            onHoveredChanged: {
                if (hovered) {
                    autoHideTimer.stop();
                    root.autoHideRevealed = true;
                } else if (Quiet.barAutoHide || root.hasFullscreen) {
                    autoHideTimer.restart();
                }
            }
        }

        Image {
            id: coverArt

            width: 48
            height: 48
            visible: false
            source: root.mediaPlaying ? Players.getArtUrl(Players.active) : ""
            sourceSize: Qt.size(48, 48)
            asynchronous: true
        }

        Item {
            id: barContainer
            width: parent.width
            height: parent.height
            x: !root.isVertical ? 0 : (Quiet.barPosition === "left"
                ? -(1 - root.slideProgress) * root.slideDistance
                : (1 - root.slideProgress) * root.slideDistance)
            y: root.isVertical ? 0 : (Quiet.barPosition === "top"
                ? -(1 - root.slideProgress) * root.slideDistance
                : (1 - root.slideProgress) * root.slideDistance)

            // Root-level HoverHandler on barContainer (ancestor of all buttons) so pointer moves
            // stream uninterrupted at display refresh rate across every icon, gap, and headroom pixel,
            // matching Lucent's document-level pointermove listener in magnify.ts.
            HoverHandler {
                id: capsuleHover
                blocking: false

                function updatePointer(px: real, py: real, isHovered: bool): void {
                    const extraHead = root.magnifying ? 22 : 0;
                    const within = isHovered && (root.isVertical
                        ? (py >= barCapsule.y && py <= barCapsule.y + barCapsule.height
                            && (Quiet.barPosition === "left"
                                ? (px >= 0 && px <= barCapsule.x + barCapsule.width + extraHead)
                                : (px >= barCapsule.x - extraHead && px <= barContainer.width)))
                        : (px >= barCapsule.x && px <= barCapsule.x + barCapsule.width
                            && (Quiet.barPosition === "top"
                                ? (py >= 0 && py <= barCapsule.y + barCapsule.height + extraHead)
                                : (py >= barCapsule.y - extraHead && py <= barContainer.height))));
                    root.magActive = within;
                    if (within) {
                        autoHideTimer.stop();
                        root.autoHideRevealed = true;
                        root.magCursorCapsuleX = px - barCapsule.x;
                        root.magCursorCapsuleY = py - barCapsule.y;
                    } else if (Quiet.barAutoHide || root.hasFullscreen) {
                        autoHideTimer.restart();
                    }
                    root.wakeMag();
                }

                onHoveredChanged: updatePointer(point.position.x, point.position.y, hovered)
                onPointChanged: updatePointer(point.position.x, point.position.y, hovered)
            }

            // Layer 2: Lucent iOS 26 Liquid Glass GPU Shader composited over Hyprland's native 3-pass
            // Kawase live blur (SDF Gaussian droplet bulge + capillary pinches + velocity lean + curved
            // meniscus bevel + prism edge dispersion + dual-layer Fresnel + wet-crystal sheen + deformed shadow).
            ShaderEffect {
                id: liquidGlassFx

                readonly property real padPx: 22.0

                visible: root.liquidGlassActive && root.slideProgress > 0.02
                x: barCapsule.x - padPx
                y: barCapsule.y - padPx
                width: barCapsule.width + padPx * 2.0
                height: barCapsule.height + padPx * 2.0
                opacity: Math.min(1.0, root.slideProgress)

                property vector2d uSize: Qt.vector2d(width, height)
                property vector2d uPad: Qt.vector2d(padPx, padPx)
                property vector4d uTint: root.isLightBar
                    ? Qt.vector4d(0.988, 0.988, 0.988, Quiet.barOpacity)
                    : Qt.vector4d(0.095, 0.10, 0.118, Quiet.barOpacity)
                property vector4d uAccent: Qt.vector4d(
                    root.mediaTint.r, root.mediaTint.g, root.mediaTint.b, root.mediaWash
                )
                property real uRadius: root.dockRadius
                property real uRim: 1.05
                property real uLightMode: root.isLightBar ? 1.0 : 0.0
                property real uVertical: root.isVertical ? 1.0 : 0.0
                property real uEdgeDir: (Quiet.barPosition === "bottom" || Quiet.barPosition === "left") ? 1.0 : -1.0
                property real uHoverActive: root.glintAlpha
                property real uHoverMain: root.glintX + padPx
                property real uHoverCross: root.glassHoverCross
                property real uHoverVel: root.glintVel
                property real uHoverRadius: Math.max(24.0, root.itemStep * 0.62)

                fragmentShader: Qt.resolvedUrl("../../assets/shaders/liquid_glass.frag.qsb")
            }

            // Fallback Layer 1 ambient + contact drop shadow when Liquid Glass shader is off.
            RectangularShadow {
                visible: root.floating && !root.liquidGlassActive && root.slideProgress > 0.05
                anchors.fill: barCapsule
                radius: root.dockRadius
                blur: 24
                spread: 0
                offset: Qt.vector2d(
                    Quiet.barPosition === "left" ? 4 : (Quiet.barPosition === "right" ? -4 : 0),
                    Quiet.barPosition === "top" ? 6 : (Quiet.barPosition === "bottom" ? 8 : 0)
                )
                color: Qt.rgba(0, 0, 0, root.isLightBar ? 0.16 : 0.44)
                opacity: Math.min(1, root.slideProgress)
            }

            RectangularShadow {
                visible: root.floating && !root.liquidGlassActive && root.slideProgress > 0.05
                anchors.fill: barCapsule
                radius: root.dockRadius
                blur: 6
                spread: 0
                offset: Qt.vector2d(0, 2)
                color: Qt.rgba(0, 0, 0, root.isLightBar ? 0.08 : 0.24)
                opacity: Math.min(1, root.slideProgress)
            }

            // Floating glass capsule (or full-width glass bar when Quiet.barFloating is false).
            Item {
                id: barCapsule

                readonly property real targetWidth: root.isVertical
                    ? root.barThickness
                    : (root.floating
                        ? Math.min(root.maxCapsuleWidth, root.padMain * 2 + leading.width + root.sectionGap * 2 + 1 + status.width)
                        : barContainer.width)
                readonly property real targetHeight: !root.isVertical
                    ? root.barThickness
                    : (root.floating
                        ? Math.min(root.maxCapsuleHeight, root.padMain * 2 + verticalLeading.height + root.sectionGap * 2 + 1 + verticalStatus.height)
                        : barContainer.height)

                x: root.isVertical
                    ? (Quiet.barPosition === "left" ? root.edgeGap : root.headroom)
                    : (root.floating ? Math.round((barContainer.width - width) / 2) : 0)
                y: !root.isVertical
                    ? (Quiet.barPosition === "top" ? root.edgeGap : root.headroom)
                    : (root.floating ? Math.round((barContainer.height - height) / 2) : 0)
                width: targetWidth
                height: targetHeight

                Behavior on width {
                    enabled: root.floating && !root.isVertical
                    NumberAnimation {
                        duration: Motion.ms(220)
                        easing.type: Easing.OutCubic
                    }
                }
                Behavior on height {
                    enabled: root.floating && root.isVertical
                    NumberAnimation {
                        duration: Motion.ms(220)
                        easing.type: Easing.OutCubic
                    }
                }

                // Pin .desktop files dragged from the desktop or Files.
                DropArea {
                    id: pinDrop
                    anchors.fill: parent
                    z: 100
                    keys: ["text/uri-list"]
                    onEntered: drag => {
                        drag.accepted = drag.urls.some(url => {
                            const uri = `${url}`;
                            return uri.startsWith("file://") && /\.desktop$/i.test(uri);
                        });
                        if (drag.accepted)
                            root.dropGapIndex = root.dropIndexAt(pinDrop, drag.x, drag.y);
                    }
                    onPositionChanged: drag => root.dropGapIndex = root.dropIndexAt(pinDrop, drag.x, drag.y)
                    onExited: root.dropGapIndex = -1
                    onDropped: drop => {
                        const insertAt = root.dropGapIndex;
                        root.dropGapIndex = -1;
                        for (const url of drop.urls) {
                            const uri = `${url}`;
                            if (!uri.startsWith("file://"))
                                continue;
                            const encodedName = uri.slice(uri.lastIndexOf("/") + 1);
                            let name;
                            try {
                                name = decodeURIComponent(encodedName);
                            } catch (error) {
                                continue;
                            }
                            if (!name.toLowerCase().endsWith(".desktop"))
                                continue;
                            Quiet.pinAt(name.slice(0, -8), insertAt);
                        }
                        drop.accept(Qt.CopyAction);
                    }
                }

                // Crisp subtle outer contrast hairline (fallback when Liquid Glass shader is off).
                Rectangle {
                    visible: root.floating && !root.liquidGlassActive
                    anchors.fill: barSurface
                    anchors.margins: -0.5
                    radius: root.dockRadius + 0.5
                    color: "transparent"
                    border.width: 1
                    border.color: root.isLightBar
                        ? Qt.rgba(0, 0, 0, 0.08)
                        : Qt.rgba(0, 0, 0, 0.42)
                }

                // Main translucent glass capsule (falls back to Hyprland Kawase blur when Liquid Glass is off).
                Rectangle {
                    id: barSurface
                    anchors.fill: parent
                    radius: root.dockRadius
                    border.width: (root.floating && !root.liquidGlassActive) ? 1 : 0
                    border.color: root.isLightBar
                        ? Qt.rgba(1, 1, 1, 0.78)
                        : Qt.rgba(1, 1, 1, 0.20)
                    color: "transparent"
                    gradient: root.liquidGlassActive ? null : fallbackGlassGrad

                    Gradient {
                        id: fallbackGlassGrad
                        GradientStop {
                            position: 0
                            color: root.floating ? Quiet.glassSurfaceTop : Quiet.barPanelTop
                        }
                        GradientStop {
                            position: 1
                            color: root.floating ? Quiet.glassSurfaceBottom : Quiet.barPanel
                        }
                    }

                    MouseArea {
                        anchors.fill: parent
                        acceptedButtons: Qt.RightButton
                        onClicked: mouse => {
                            const p = mapToItem(null, mouse.x, mouse.y);
                            root.barMenuRequested(root.isVertical ? p.y : p.x);
                        }
                    }

                    // Upper glass Fresnel sheen (fallback only when Liquid Glass shader is off).
                    Rectangle {
                        visible: root.floating && !root.liquidGlassActive
                        x: 1
                        y: 1
                        width: Math.max(0, parent.width - 2)
                        height: Math.max(10, Math.round(parent.height * 0.46))
                        radius: Math.max(0, root.dockRadius - 1)
                        gradient: Gradient {
                            GradientStop { position: 0.0; color: Qt.rgba(1, 1, 1, root.isLightBar ? 0.42 : 0.13) }
                            GradientStop { position: 0.65; color: Qt.rgba(1, 1, 1, root.isLightBar ? 0.10 : 0.03) }
                            GradientStop { position: 1.0; color: "transparent" }
                        }
                    }

                    // Subtle music ambiance wash (fallback only when Liquid Glass shader is off).
                    Rectangle {
                        visible: root.floating && !root.liquidGlassActive
                        anchors.fill: parent
                        anchors.margins: 1
                        radius: Math.max(0, root.dockRadius - 1)
                        opacity: root.mediaPlaying ? (root.isLightBar ? 0.10 : 0.14) : 0
                        gradient: Gradient {
                            orientation: root.isVertical ? Gradient.Vertical : Gradient.Horizontal
                            GradientStop { position: 0.0; color: "transparent" }
                            GradientStop { position: 0.5; color: Quiet.barAccent }
                            GradientStop { position: 1.0; color: "transparent" }
                        }
                        Behavior on opacity {
                            NumberAnimation { duration: Motion.ms(700); easing.type: Easing.InOutQuad }
                        }
                    }

                    // Cursor-tracking spring specular rim glint (fallback only when Liquid Glass shader is off).
                    Item {
                        visible: root.floating && !root.liquidGlassActive && root.glintAlpha > 0.01
                        anchors.fill: parent
                        clip: true

                        Rectangle {
                            readonly property real span: root.isVertical
                                ? Math.min(110, parent.height * 0.45)
                                : Math.min(130, parent.width * 0.32)
                            x: root.isVertical
                                ? (Quiet.barPosition === "left" ? parent.width - 2.5 : 1)
                                : Math.max(root.dockRadius * 0.5, Math.min(parent.width - span - root.dockRadius * 0.5, root.glintX - span / 2))
                            y: root.isVertical
                                ? Math.max(root.dockRadius * 0.5, Math.min(parent.height - span - root.dockRadius * 0.5, root.glintX - span / 2))
                                : (Quiet.barPosition === "top" ? parent.height - 2.5 : 1)
                            width: root.isVertical ? 1.5 : span
                            height: root.isVertical ? span : 1.5
                            radius: 1
                            opacity: root.glintAlpha * (root.isLightBar ? 0.95 : 0.78)
                            gradient: Gradient {
                                orientation: root.isVertical ? Gradient.Vertical : Gradient.Horizontal
                                GradientStop { position: 0.0; color: "transparent" }
                                GradientStop { position: 0.35; color: Qt.rgba(1, 1, 1, 0.55) }
                                GradientStop { position: 0.5; color: Qt.rgba(1, 1, 1, 1.0) }
                                GradientStop { position: 0.65; color: Qt.rgba(1, 1, 1, 0.55) }
                                GradientStop { position: 1.0; color: "transparent" }
                            }
                        }

                        // Soft specular aura following the glint along the glass surface.
                        Rectangle {
                            readonly property real auraSpan: root.isVertical ? 88 : 112
                            x: root.isVertical
                                ? 2
                                : Math.max(root.dockRadius * 0.5, Math.min(parent.width - auraSpan - root.dockRadius * 0.5, root.glintX - auraSpan / 2))
                            y: root.isVertical
                                ? Math.max(root.dockRadius * 0.5, Math.min(parent.height - auraSpan - root.dockRadius * 0.5, root.glintX - auraSpan / 2))
                                : 2
                            width: root.isVertical ? Math.max(0, parent.width - 4) : auraSpan
                            height: root.isVertical ? auraSpan : Math.max(0, parent.height - 4)
                            radius: Math.max(0, root.dockRadius - 2)
                            opacity: root.glintAlpha * (root.isLightBar ? 0.22 : 0.11)
                            gradient: Gradient {
                                orientation: root.isVertical ? Gradient.Vertical : Gradient.Horizontal
                                GradientStop { position: 0.0; color: "transparent" }
                                GradientStop { position: 0.5; color: Qt.rgba(1, 1, 1, 0.85) }
                                GradientStop { position: 1.0; color: "transparent" }
                            }
                        }
                    }

                    // Clean 1px inner edge hairline in full-width bar mode.
                    Rectangle {
                        visible: !root.floating
                        z: 5
                        color: Quiet.barLine
                        x: Quiet.barPosition === "left" ? parent.width - 1 : 0
                        y: Quiet.barPosition === "top" ? parent.height - 1 : 0
                        width: root.isVertical ? 1 : parent.width
                        height: root.isVertical ? parent.height : 1
                    }
                }

                Column {
                    id: verticalLeading
                    visible: root.isVertical
                    readonly property int prefixHeight: Quiet.barShowAgent ? (root.btnSize + 1 + spacing * 2) : 0
                    y: {
                        if (root.floating)
                            return root.padMain;
                        if (Quiet.barAlignment === "center") {
                            const centered = Math.round((barSurface.height - height) / 2);
                            const maxY = Math.max(8, verticalStatus.y - height - 8);
                            return Math.max(8, Math.min(centered, maxY));
                        }
                        return 8;
                    }
                    anchors.horizontalCenter: barSurface.horizontalCenter
                    spacing: root.itemSpacing + 2

                    QuietButton {
                        id: verticalAgentButton
                        visible: Quiet.barShowAgent
                        barTone: true
                        suppressHoverBg: root.floating && Quiet.barMagnify
                        cornerRadius: root.cardRadius
                        width: root.btnSize
                        height: root.btnSize
                        z: root.agentMagScale > 1.02 ? 1 : 0
                        anchors.horizontalCenter: parent.horizontalCenter
                        Accessible.name: Tr.tr("Yu Agent")
                        onClicked: {
                            root.publishAgentAnchor();
                            root.launched();
                            Quiet.activate(DesktopMenu.agent);
                        }

                        contentItem: Item {
                            AgentLogo {
                                anchors.fill: parent
                                btnSize: root.btnSize
                                logoScale: root.logoScale
                                magScale: root.agentMagScale
                                transform: Translate { x: root.agentMagLift }
                            }
                        }
                    }

                    Rectangle {
                        visible: Quiet.barShowAgent
                        anchors.horizontalCenter: parent.horizontalCenter
                        width: Math.max(16, Math.round(root.btnSize * 0.58))
                        height: 1
                        color: root.floating
                            ? (root.isLightBar ? Qt.rgba(0, 0, 0, 0.12) : Qt.rgba(1, 1, 1, 0.16))
                            : Quiet.barLine
                    }

                    ListView {
                        id: vDock
                        width: root.itemWidth
                        height: Math.min(root.vDockNaturalHeight, root.maxVDockHeight)
                        anchors.horizontalCenter: parent.horizontalCenter
                        orientation: ListView.Vertical
                        boundsBehavior: Flickable.StopAtBounds
                        spacing: root.itemSpacing
                        clip: contentHeight > height + 1
                        reuseItems: true
                        model: Quiet.dock

                        add: Transition {
                            NumberAnimation {
                                properties: "scale,opacity"
                                from: 0
                                to: 1
                                duration: Motion.ms(320)
                                easing.type: Easing.OutBack
                            }
                        }
                        remove: Transition {
                            NumberAnimation {
                                properties: "scale,opacity"
                                to: 0
                                duration: Motion.ms(110)
                                easing.type: Easing.OutCubic
                            }
                        }
                        displaced: Transition {
                            NumberAnimation {
                                properties: "y"
                                duration: Motion.ms(260)
                                easing.type: Easing.OutCubic
                            }
                            NumberAnimation {
                                properties: "scale,opacity"
                                to: 1
                                duration: Motion.ms(160)
                            }
                        }

                        moveDisplaced: Transition {
                            NumberAnimation {
                                properties: "y"
                                duration: Motion.ms(240)
                                easing.type: Easing.OutBack
                                easing.overshoot: 1.05
                            }
                        }

                        ActiveCard {
                            bar: root
                        }
                        ActiveMark {
                            bar: root
                        }

                        delegate: DockItem {
                            view: vDock
                            bar: root
                        }
                    }
                }

                // Vertical capsule divider between app strip and status widgets.
                Rectangle {
                    visible: root.isVertical && root.floating
                    anchors.horizontalCenter: barSurface.horizontalCenter
                    y: verticalStatus.y - root.sectionGap - 1
                    width: Math.max(16, Math.round(root.btnSize * 0.58))
                    height: 1
                    color: root.isLightBar ? Qt.rgba(0, 0, 0, 0.12) : Qt.rgba(1, 1, 1, 0.16)
                }

                StatusHighlights {
                    anchors.fill: verticalStatus
                    visible: verticalStatus.visible
                }

                Column {
                    id: verticalStatus
                    visible: root.isVertical
                    anchors.bottom: barSurface.bottom
                    anchors.bottomMargin: root.padMain
                    anchors.horizontalCenter: barSurface.horizontalCenter
                    spacing: root.statusSpacing

                    StatusButton {
                        id: verticalTrayOverflow
                        visible: Quiet.trayItems.length > 0
                        barTone: true
                        cornerRadius: root.cardRadius
                        width: root.btnSize
                        height: root.statusIconBtnWidth
                        padding: 0
                        anchors.horizontalCenter: parent.horizontalCenter
                        open: root.menuPage === "tray" || root.menuPage === "traymenu"
                        Accessible.name: Tr.tr("Show hidden icons")
                        onClicked: {
                            const p = verticalTrayOverflow.mapToItem(null, 0, 0);
                            root.trayMenuRequested(p.y);
                        }
                        contentItem: Item {
                            StatusIcon {
                                anchors.centerIn: parent
                                rotation: Quiet.barPosition === "left" ? -90 : 90
                                drawing: "M4.5 6.5 L8 10 L11.5 6.5"
                            }
                        }
                    }

                    StatusButton {
                        visible: Ime.available
                        barTone: true
                        cornerRadius: root.cardRadius
                        width: root.btnSize
                        height: Math.max(root.statusIconBtnWidth, vImeLabel.implicitHeight + root.statusBtnPad * 2)
                        padding: 0
                        anchors.horizontalCenter: parent.horizontalCenter
                        Accessible.name: Tr.tr("Input method")
                        onClicked: Ime.toggle()

                        contentItem: Text {
                            id: vImeLabel
                            text: Ime.label
                            color: Quiet.barInk
                            font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
                            font.weight: Font.DemiBold
                            horizontalAlignment: Text.AlignHCenter
                            verticalAlignment: Text.AlignVCenter
                            textFormat: Text.PlainText
                        }
                    }

                    StatusButton {
                        barTone: true
                        cornerRadius: root.cardRadius
                        width: root.btnSize
                        height: root.statusIconBtnWidth
                        padding: 0
                        anchors.horizontalCenter: parent.horizontalCenter
                        open: root.menuPage === "notifications" || root.menuPage === "notificationhistory"
                        Accessible.name: Tr.tr("Notifications")
                        onClicked: root.openMenu("notifications", this)

                        contentItem: Item {
                            StatusIcon {
                                anchors.centerIn: parent
                                drawing: "M8 2.2 C5.6 2.2 4 4 4 6.5 V10 L2.6 11.6 H13.4 L12 10 V6.5 C12 4 10.4 2.2 8 2.2 Z M6.6 13.2 A1.5 1.5 0 0 0 9.4 13.2"
                            }
                            Rectangle {
                                visible: Quiet.barShowBadges && Notifs.notClosed.length > 0
                                anchors.right: parent.right
                                anchors.rightMargin: 2
                                anchors.top: parent.top
                                width: Math.max(14, vBadgeCount.implicitWidth + 6)
                                height: 14
                                radius: 7
                                color: Quiet.barAccent
                                Text {
                                    id: vBadgeCount
                                    anchors.centerIn: parent
                                    text: String(Notifs.notClosed.length)
                                    color: "#ffffff"
                                    font.pixelSize: Math.max(root.minimumTextSize, Math.round(9 * GlobalConfig.appearance.font.scale))
                                    font.weight: Font.Bold
                                }
                            }
                        }
                    }

                    StatusButton {
                        visible: Privacy.anyActive
                        barTone: true
                        cornerRadius: root.cardRadius
                        width: root.btnSize
                        height: Math.max(20, vPrivCol.implicitHeight + 10)
                        padding: 0
                        anchors.horizontalCenter: parent.horizontalCenter
                        Accessible.name: Privacy.summary
                        ToolTip.visible: hovered && Privacy.summary !== ""
                        ToolTip.text: Privacy.summary
                        onClicked: Privacy.openPrivacySettings()
                        contentItem: Item {
                            Column {
                                id: vPrivCol
                                anchors.centerIn: parent
                                spacing: 4
                                Rectangle { visible: Privacy.cameraActive; width: 7; height: 7; radius: 3.5; color: "#30d158" }
                                Rectangle { visible: Privacy.micActive; width: 7; height: 7; radius: 3.5; color: "#ff9f0a" }
                                Rectangle { visible: Privacy.screenActive; width: 7; height: 7; radius: 3.5; color: "#bf5af2" }
                            }
                        }
                    }

                    StatusButton {
                        barTone: true
                        cornerRadius: root.cardRadius
                        width: root.btnSize
                        height: root.statusIconBtnWidth
                        padding: 0
                        anchors.horizontalCenter: parent.horizontalCenter
                        open: root.menuPage === "control"
                        Accessible.name: Tr.tr("Control Center")
                        onClicked: root.openMenu("control", this)
                        contentItem: Item {
                            StatusIcon {
                                anchors.centerIn: parent
                                drawing: Nmcli.activeEthernet
                                    ? "M3.5 3.5 H12.5 V9.5 H3.5 Z M8 9.5 V13 M4.5 13 H11.5"
                                    : "M1.8 5.4 Q8 0.2 14.2 5.4 M4.2 8.2 Q8 4.8 11.8 8.2 M6.5 11 Q8 9.6 9.5 11 M8 13.4 H8.1"
                                opacity: Nmcli.activeEthernet || Nmcli.active ? 1 : 0.45
                            }
                        }
                    }

                    StatusButton {
                        barTone: true
                        cornerRadius: root.cardRadius
                        width: Math.max(root.btnSize, 32)
                        height: Math.max(root.statusIconBtnWidth, vClockCol.implicitHeight + root.statusBtnPad * 2)
                        padding: 0
                        anchors.horizontalCenter: parent.horizontalCenter
                        open: root.menuPage === "overview"
                        Accessible.name: Tr.tr("Desktop overview")
                        onClicked: root.openMenu("overview", this)

                        contentItem: Item {
                            Column {
                                id: vClockCol
                                anchors.centerIn: parent
                                spacing: 1

                                Text {
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    text: Time.time(Time.date, Quiet.barShowSeconds, true)
                                    color: Quiet.barInk
                                    font.pixelSize: Math.max(root.minimumTextSize, Quiet.barShowSeconds ? 9 : 10)
                                    font.weight: Font.Medium
                                    lineHeight: 1.0
                                    textFormat: Text.PlainText
                                }
                                Text {
                                    visible: Quiet.barShowDate
                                    anchors.horizontalCenter: parent.horizontalCenter
                                    text: Time.format("M/d")
                                    color: Quiet.barInk
                                    font.pixelSize: Math.max(root.minimumTextSize, Math.round(10 * GlobalConfig.appearance.font.scale))
                                    font.weight: Font.Medium
                                    lineHeight: 1.0
                                    textFormat: Text.PlainText
                                }
                            }
                        }
                    }

                    StatusButton {
                        barTone: true
                        cornerRadius: root.cardRadius
                        width: root.btnSize
                        height: root.statusIconBtnWidth
                        padding: 0
                        anchors.horizontalCenter: parent.horizontalCenter
                        open: ["power", "switch", "logout"].includes(root.menuPage)
                        Accessible.name: Tr.tr("Power menu")
                        onClicked: root.openMenu("power", this)
                        contentItem: Item {
                            StatusIcon {
                                anchors.centerIn: parent
                                drawing: "M8 1.5 V7 M4.3 4.2 A5.4 5.4 0 1 0 11.7 4.2"
                            }
                        }
                    }
                }

                Row {
                    id: leading
                    visible: !root.isVertical
                    readonly property int agentPrefixWidth: Quiet.barShowAgent ? (root.btnSize + 1 + spacing * 2) : 0

                    x: {
                        if (root.floating)
                            return root.padMain;
                        if (Quiet.barAlignment === "center") {
                            const centered = Math.round((barSurface.width - width) / 2);
                            const maxX = Math.max(8, status.x - width - 8);
                            return Math.max(8, Math.min(centered, maxX));
                        }
                        return 8;
                    }
                    anchors.verticalCenter: barSurface.verticalCenter
                    height: root.btnSize
                    spacing: root.itemSpacing + 2

                    QuietButton {
                        id: horizontalAgentButton
                        visible: Quiet.barShowAgent
                        barTone: true
                        suppressHoverBg: root.floating && Quiet.barMagnify
                        cornerRadius: root.cardRadius
                        width: root.btnSize
                        height: root.btnSize
                        z: root.agentMagScale > 1.02 ? 1 : 0
                        anchors.verticalCenter: parent.verticalCenter
                        objectName: "taskbarLogo"
                        Accessible.name: Tr.tr("Yu Agent")
                        onClicked: {
                            root.publishAgentAnchor();
                            root.launched();
                            Quiet.activate(DesktopMenu.agent);
                        }

                        contentItem: Item {
                            AgentLogo {
                                anchors.fill: parent
                                btnSize: root.btnSize
                                logoScale: root.logoScale
                                magScale: root.agentMagScale
                                transform: Translate { y: root.agentMagLift }
                            }
                        }
                    }

                    Rectangle {
                        visible: Quiet.barShowAgent
                        anchors.verticalCenter: parent.verticalCenter
                        width: 1
                        height: Math.max(16, Math.round(root.btnSize * 0.56))
                        color: root.floating
                            ? (root.isLightBar ? Qt.rgba(0, 0, 0, 0.12) : Qt.rgba(1, 1, 1, 0.16))
                            : Quiet.barLine
                    }

                    DockWidgets {
                        id: dockWidgets
                        anchors.verticalCenter: parent.verticalCenter
                        tileHeight: root.btnSize
                        tileRadius: Math.min(12, Math.max(9, root.cardRadius))
                        maxAvailableWidth: root.maxDockWidgetsWidth
                        editing: root.menuPage === "dockwidgets"
                        activeTriggerId: root.activeWidgetPopupId
                        onPopupRequested: (pageName, triggerId, pos) => root.widgetPopupRequested(pageName, triggerId, pos)
                        onCustomizeRequested: (id, pos) => root.dockWidgetMenuRequested(id, pos)
                        onLaunched: root.launched()
                    }

                    Rectangle {
                        visible: dockWidgets.visible && dock.count > 0
                        anchors.verticalCenter: parent.verticalCenter
                        width: 1
                        height: Math.max(16, Math.round(root.btnSize * 0.56))
                        color: root.floating
                            ? (root.isLightBar ? Qt.rgba(0, 0, 0, 0.12) : Qt.rgba(1, 1, 1, 0.16))
                            : Quiet.barLine
                    }

                    ListView {
                        id: dock

                        width: Math.min(root.dockNaturalWidth, root.maxDockWidth)
                        height: root.itemHeight
                        anchors.verticalCenter: parent.verticalCenter
                        orientation: ListView.Horizontal
                        boundsBehavior: Flickable.StopAtBounds
                        spacing: root.itemSpacing
                        clip: contentWidth > width + 1
                        reuseItems: true
                        model: Quiet.dock

                        add: Transition {
                            NumberAnimation {
                                properties: "scale,opacity"
                                from: 0
                                to: 1
                                duration: Motion.ms(320)
                                easing.type: Easing.OutBack
                            }
                        }
                        remove: Transition {
                            NumberAnimation {
                                properties: "scale,opacity"
                                to: 0
                                duration: Motion.ms(110)
                                easing.type: Easing.OutCubic
                            }
                        }
                        displaced: Transition {
                            NumberAnimation {
                                properties: "x"
                                duration: Motion.ms(260)
                                easing.type: Easing.OutCubic
                            }
                            NumberAnimation {
                                properties: "scale,opacity"
                                to: 1
                                duration: Motion.ms(160)
                            }
                        }

                        moveDisplaced: Transition {
                            NumberAnimation {
                                properties: "x"
                                duration: Motion.ms(240)
                                easing.type: Easing.OutBack
                                easing.overshoot: 1.05
                            }
                        }

                        WheelHandler {
                            orientation: Qt.Vertical
                            onWheel: event => dock.contentX = Math.max(0,
                                Math.min(dock.contentWidth - dock.width, dock.contentX - event.angleDelta.y))
                        }

                        ActiveCard {
                            bar: root
                        }
                        ActiveMark {
                            bar: root
                        }

                        delegate: DockItem {
                            view: dock
                            bar: root
                        }
                    }
                }

                // Horizontal capsule divider between app strip and status widgets.
                Rectangle {
                    visible: !root.isVertical && root.floating
                    anchors.verticalCenter: barSurface.verticalCenter
                    x: status.x - root.sectionGap - 1
                    width: 1
                    height: Math.max(16, Math.round(root.btnSize * 0.56))
                    color: root.isLightBar ? Qt.rgba(0, 0, 0, 0.12) : Qt.rgba(1, 1, 1, 0.16)
                }

                StatusHighlights {
                    anchors.fill: status
                    visible: status.visible
                }

                Row {
                    id: status
                    visible: !root.isVertical

                    anchors.right: barSurface.right
                    anchors.rightMargin: root.padMain
                    anchors.verticalCenter: barSurface.verticalCenter
                    height: root.btnSize
                    spacing: root.statusSpacing

                    StatusButton {
                        id: horizontalTrayOverflow
                        visible: Quiet.trayItems.length > 0
                        barTone: true
                        cornerRadius: root.cardRadius
                        width: root.statusIconBtnWidth
                        height: root.btnSize
                        padding: 0
                        anchors.verticalCenter: parent.verticalCenter
                        open: root.menuPage === "tray" || root.menuPage === "traymenu"
                        Accessible.name: Tr.tr("Show hidden icons")
                        onClicked: {
                            const p = horizontalTrayOverflow.mapToItem(null, 0, 0);
                            root.trayMenuRequested(p.x);
                        }
                        contentItem: Item {
                            StatusIcon {
                                anchors.centerIn: parent
                                rotation: Quiet.barPosition === "bottom" ? 180 : 0
                                drawing: "M4.5 6.5 L8 10 L11.5 6.5"
                            }
                        }
                    }

                    StatusButton {
                        visible: Quiet.barShowMedia && Players.active !== null && !(Quiet.barDockWidgets && Quiet.activeDockWidgets.includes("now_playing"))
                        barTone: true
                        cornerRadius: root.cardRadius
                        height: root.btnSize
                        topPadding: 0
                        bottomPadding: 0
                        leftPadding: root.statusBtnPad
                        rightPadding: root.statusBtnPad
                        anchors.verticalCenter: parent.verticalCenter
                        open: root.menuPage === "overview" && root.activeWidgetPopupId === ""
                        Accessible.name: Tr.tr("Now playing")
                        onClicked: root.openMenu("overview", this)

                        contentItem: Row {
                            spacing: 7
                            Row {
                                anchors.verticalCenter: parent.verticalCenter
                                spacing: 2
                                Repeater {
                                    model: [0.55, 1.0, 0.7]
                                    delegate: Rectangle {
                                        required property real modelData
                                        anchors.verticalCenter: parent.verticalCenter
                                        width: 2.4
                                        height: Players.active?.isPlaying ? Math.round(12 * modelData) : 4
                                        radius: 1.2
                                        color: Quiet.barAccent
                                        Behavior on height { Anim { type: Anim.FastEffects } }
                                    }
                                }
                            }
                            Text {
                                anchors.verticalCenter: parent.verticalCenter
                                width: Math.min(132, implicitWidth)
                                text: Players.active?.trackTitle || Players.active?.identity || ""
                                color: Quiet.barInk
                                font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
                                font.weight: Font.Medium
                                elide: Text.ElideRight
                                textFormat: Text.PlainText
                            }
                        }
                    }

                    StatusButton {
                        visible: Ime.available
                        barTone: true
                        cornerRadius: root.cardRadius
                        width: Math.max(root.statusIconBtnWidth, imeLabel.implicitWidth + root.statusBtnPad * 2)
                        height: root.btnSize
                        padding: 0
                        anchors.verticalCenter: parent.verticalCenter
                        Accessible.name: Tr.tr("Input method")
                        onClicked: Ime.toggle()

                        contentItem: Text {
                            id: imeLabel
                            text: Ime.label
                            color: Quiet.barInk
                            font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
                            font.weight: Font.DemiBold
                            horizontalAlignment: Text.AlignHCenter
                            verticalAlignment: Text.AlignVCenter
                            textFormat: Text.PlainText
                        }
                    }

                    StatusButton {
                        barTone: true
                        cornerRadius: root.cardRadius
                        width: (Quiet.barShowBadges && Notifs.notClosed.length > 0)
                            ? Math.max(root.statusIconBtnWidth, notifRow.implicitWidth + root.statusBtnPad * 2)
                            : root.statusIconBtnWidth
                        height: root.btnSize
                        padding: 0
                        anchors.verticalCenter: parent.verticalCenter
                        open: root.menuPage === "notifications" || root.menuPage === "notificationhistory"
                        Accessible.name: Tr.tr("Notifications")
                        onClicked: root.openMenu("notifications", this)

                        contentItem: Item {
                            Row {
                                id: notifRow
                                anchors.centerIn: parent
                                spacing: 4
                                StatusIcon {
                                    anchors.verticalCenter: parent.verticalCenter
                                    drawing: "M8 2.2 C5.6 2.2 4 4 4 6.5 V10 L2.6 11.6 H13.4 L12 10 V6.5 C12 4 10.4 2.2 8 2.2 Z M6.6 13.2 A1.5 1.5 0 0 0 9.4 13.2"
                                }
                                Rectangle {
                                    visible: Quiet.barShowBadges && Notifs.notClosed.length > 0
                                    anchors.verticalCenter: parent.verticalCenter
                                    width: Math.max(16, badgeCount.implicitWidth + 8)
                                    height: 16
                                    radius: 8
                                    color: Quiet.barAccent
                                    Text {
                                        id: badgeCount
                                        anchors.centerIn: parent
                                        text: String(Notifs.notClosed.length)
                                        color: "#ffffff"
                                        font.pixelSize: Math.max(root.minimumTextSize, Math.round(10 * GlobalConfig.appearance.font.scale))
                                        font.weight: Font.Bold
                                    }
                                }
                            }
                        }
                    }

                    StatusButton {
                        visible: Privacy.anyActive
                        barTone: true
                        cornerRadius: root.cardRadius
                        height: root.btnSize
                        topPadding: 0
                        bottomPadding: 0
                        leftPadding: 7
                        rightPadding: 7
                        anchors.verticalCenter: parent.verticalCenter
                        Accessible.name: Privacy.summary
                        ToolTip.visible: hovered && Privacy.summary !== ""
                        ToolTip.text: Privacy.summary
                        onClicked: Privacy.openPrivacySettings()
                        contentItem: Item {
                            implicitWidth: hPrivRow.implicitWidth
                            implicitHeight: hPrivRow.implicitHeight
                            Row {
                                id: hPrivRow
                                anchors.centerIn: parent
                                spacing: 5
                                Rectangle { visible: Privacy.cameraActive; width: 7; height: 7; radius: 3.5; color: "#30d158" }
                                Rectangle { visible: Privacy.micActive; width: 7; height: 7; radius: 3.5; color: "#ff9f0a" }
                                Rectangle { visible: Privacy.screenActive; width: 7; height: 7; radius: 3.5; color: "#bf5af2" }
                            }
                        }
                    }

                    StatusButton {
                        barTone: true
                        cornerRadius: root.cardRadius
                        height: root.btnSize
                        topPadding: 0
                        bottomPadding: 0
                        leftPadding: root.statusBtnPad
                        rightPadding: root.statusBtnPad
                        anchors.verticalCenter: parent.verticalCenter
                        open: root.menuPage === "control"
                        Accessible.name: Tr.tr("Control Center")
                        onClicked: root.openMenu("control", this)

                        contentItem: Item {
                            implicitWidth: ccRow.implicitWidth
                            implicitHeight: ccRow.implicitHeight

                            Row {
                                id: ccRow
                                anchors.centerIn: parent
                                spacing: root.statusBtnPad * 2
                                StatusIcon {
                                    anchors.verticalCenter: parent.verticalCenter
                                    drawing: Nmcli.activeEthernet
                                        ? "M3.5 3.5 H12.5 V9.5 H3.5 Z M8 9.5 V13 M4.5 13 H11.5"
                                        : "M1.8 5.4 Q8 0.2 14.2 5.4 M4.2 8.2 Q8 4.8 11.8 8.2 M6.5 11 Q8 9.6 9.5 11 M8 13.4 H8.1"
                                    opacity: Nmcli.activeEthernet || Nmcli.active ? 1 : 0.45
                                }
                                StatusIcon {
                                    anchors.verticalCenter: parent.verticalCenter
                                    drawing: "M8 1.8 L11.8 5.2 4.2 11.4 M8 14.2 L11.8 10.8 4.2 4.6 M8 1.8 V14.2"
                                    opacity: Bluetooth.defaultAdapter?.enabled ? 1 : 0.45
                                }
                                StatusIcon {
                                    anchors.verticalCenter: parent.verticalCenter
                                    drawing: Audio.muted
                                        ? "M2.5 6.2 H5.2 L8.8 3.2 V12.8 L5.2 9.8 H2.5 Z M11.2 5.8 L14.4 10.2 M14.4 5.8 L11.2 10.2"
                                        : "M2.5 6.2 H5.2 L8.8 3.2 V12.8 L5.2 9.8 H2.5 Z M11.2 5.4 Q13 8 11.2 10.6"
                                    opacity: Audio.muted ? 0.45 : 1
                                }
                                Item {
                                    id: batteryIcon

                                    readonly property bool charging: [
                                        UPowerDeviceState.Charging,
                                        UPowerDeviceState.PendingCharge,
                                        UPowerDeviceState.FullyCharged
                                    ].includes(UPower.displayDevice.state)

                                    anchors.verticalCenter: parent.verticalCenter
                                    visible: UPower.displayDevice.isLaptopBattery
                                    width: 18
                                    height: 13

                                    Rectangle {
                                        id: batteryBody
                                        anchors.left: parent.left
                                        anchors.verticalCenter: parent.verticalCenter
                                        width: 15
                                        height: 10
                                        radius: 2.5
                                        color: "transparent"
                                        border.width: 1.2
                                        border.color: Quiet.barInk

                                        Rectangle {
                                            x: 2
                                            y: 2
                                            width: Math.max(2, Math.round(UPower.displayDevice.percentage * 11))
                                            height: 6
                                            radius: 1.2
                                            color: batteryIcon.charging
                                                ? "#32d74b"
                                                : (UPower.displayDevice.percentage < 0.2 ? "#ff453a" : Quiet.barInk)
                                        }
                                    }
                                    Rectangle {
                                        anchors.right: parent.right
                                        anchors.verticalCenter: parent.verticalCenter
                                        width: 1.8
                                        height: 4
                                        radius: 0.9
                                        color: Quiet.barInk
                                    }
                                    Shape {
                                        visible: batteryIcon.charging
                                        anchors.centerIn: batteryBody
                                        width: 9
                                        height: 13
                                        preferredRendererType: Shape.CurveRenderer

                                        ShapePath {
                                            strokeColor: Qt.rgba(Quiet.barPanel.r, Quiet.barPanel.g, Quiet.barPanel.b, 1)
                                            strokeWidth: 1.8
                                            capStyle: ShapePath.RoundCap
                                            joinStyle: ShapePath.RoundJoin
                                            fillColor: "transparent"
                                            PathSvg { path: "M5.6 0.5 L1.4 7.2 H4.4 L3.4 12.5 L7.6 5.8 H4.6 Z" }
                                        }
                                        ShapePath {
                                            strokeColor: "transparent"
                                            strokeWidth: 0
                                            fillColor: Quiet.barInk
                                            PathSvg { path: "M5.6 0.5 L1.4 7.2 H4.4 L3.4 12.5 L7.6 5.8 H4.6 Z" }
                                        }
                                    }
                                }
                                Text {
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: UPower.displayDevice.isLaptopBattery && Quiet.barShowBatteryPercent
                                        ? `${Math.round(UPower.displayDevice.percentage * 100)}%` : ""
                                    visible: text.length > 0
                                    color: Quiet.barInk
                                    font.pixelSize: Math.max(root.minimumTextSize, Math.round(11 * GlobalConfig.appearance.font.scale))
                                    font.weight: Font.Medium
                                }
                            }
                        }
                    }

                    StatusButton {
                        barTone: true
                        cornerRadius: root.cardRadius
                        height: root.btnSize
                        topPadding: 0
                        bottomPadding: 0
                        leftPadding: root.statusBtnPad
                        rightPadding: root.statusBtnPad
                        anchors.verticalCenter: parent.verticalCenter
                        open: root.menuPage === "overview" && root.activeWidgetPopupId === ""
                        Accessible.name: Tr.tr("Desktop overview")
                        onClicked: root.openMenu("overview", this)

                        contentItem: Item {
                            implicitWidth: Quiet.barShowDate
                                ? Math.max(clockTime.implicitWidth, clockDate.implicitWidth)
                                : clockTime.implicitWidth
                            implicitHeight: clockCol.implicitHeight

                            Column {
                                id: clockCol
                                anchors.centerIn: parent
                                width: parent.implicitWidth
                                spacing: root.barThickness <= 38 ? 0 : 1

                                Text {
                                    id: clockTime
                                    width: parent.width
                                    horizontalAlignment: Quiet.barShowDate ? Text.AlignRight : Text.AlignHCenter
                                    text: Time.time(Time.date, Quiet.barShowSeconds)
                                    color: Quiet.barInk
                                    font.pixelSize: Math.max(root.minimumTextSize, Quiet.barShowDate
                                        ? (root.barThickness <= 38 ? 10 : (root.barThickness >= 50 ? 12 : 11))
                                        : (root.barThickness >= 50 ? 13 : 12))
                                    font.weight: Font.Medium
                                    lineHeight: 1.0
                                    textFormat: Text.PlainText
                                }
                                Text {
                                    id: clockDate
                                    visible: Quiet.barShowDate
                                    width: parent.width
                                    horizontalAlignment: Text.AlignRight
                                    text: Time.format("yyyy/M/d")
                                    color: Quiet.barInk
                                    font.pixelSize: Math.max(root.minimumTextSize, root.barThickness <= 38 ? 10 : (root.barThickness >= 50 ? 12 : 11))
                                    font.weight: Font.Medium
                                    lineHeight: 1.0
                                    textFormat: Text.PlainText
                                }
                            }
                        }
                    }

                    StatusButton {
                        barTone: true
                        cornerRadius: root.cardRadius
                        width: root.statusIconBtnWidth
                        height: root.btnSize
                        padding: 0
                        anchors.verticalCenter: parent.verticalCenter
                        open: ["power", "switch", "logout"].includes(root.menuPage)
                        Accessible.name: Tr.tr("Power menu")
                        contentItem: Item {
                            StatusIcon {
                                anchors.centerIn: parent
                                drawing: "M8 1.5 V7 M4.3 4.2 A5.4 5.4 0 1 0 11.7 4.2"
                            }
                        }
                        onClicked: root.openMenu("power", this)
                    }
                }
            }
        }
    }

    component DockItem: QuietButton {
        id: app

        required property ListView view
        // Inline components do not see the window's ids.
        required property var bar
        required property int index
        required property var model
        readonly property string desktopId: model.desktopId ?? ""
        readonly property bool appRunning: Boolean(model.appRunning)
        readonly property bool appActive: Boolean(model.appActive)
        property bool reordering: false
        property bool launching: false
        property real launchJump: 0
        property real launchScaleX: 1.0
        property real launchScaleY: 1.0
        readonly property bool vertical: view.orientation === ListView.Vertical
        readonly property bool waiting: DesktopMenu.pendingDesktopId === desktopId || Quiet.pendingDockId === desktopId
        readonly property bool isRunning: appRunning || Quiet.windowsFor(desktopId).length > 0
        readonly property bool isActive: {
            const active = (typeof ToplevelManager !== "undefined" && ToplevelManager) ? ToplevelManager.activeToplevel : null;
            if (active && Quiet.toplevelDockId(active) === desktopId)
                return true;
            return appActive || Quiet.windowsFor(desktopId).some(tl => tl.activated);
        }
        // Only the strip on show carries the mark; the other direction has icons too.
        readonly property bool marked: isActive && vertical === bar.isVertical
        readonly property real liftDir: (Quiet.barPosition === "bottom" || Quiet.barPosition === "right") ? -1.0 : 1.0
        readonly property real magScale: bar.magScaleAt(index)
        readonly property real magShift: bar.magShiftAt(index)
        readonly property real magLift: bar.magLiftAt(index)
        // Slide aside to open a slot for an app being dragged onto the dock.
        property real dropShift: bar.dropGapIndex >= 0 && index >= bar.dropGapIndex ? bar.itemStep : 0
        Behavior on dropShift {
            NumberAnimation {
                duration: Motion.ms(220)
                easing.type: Easing.OutCubic
            }
        }
        readonly property real iconSize: bar.iconPx
        readonly property real peakScale: Math.max(bar.magPeak, 1.34)
        // Qt applies the output's DPR to image-provider requests. Budget for peak Mexican-hat magnification.
        readonly property int iconLoadSize: Math.ceil(iconSize * peakScale)

        function clearHover(): void {
            if (app.bar.hoveredApp === app)
                app.bar.hoveredApp = null;
        }

        function mark(): void {
            if (marked)
                app.bar.activeApp = app;
            else if (app.bar.activeApp === app)
                app.bar.activeApp = null;
        }

        function triggerLaunchBounce(): void {
            if (app.isRunning || Motion.reduced)
                return;
            app.launching = true;
            launchTimeout.restart();
            launchBounceAnim.restart();
        }

        function stopLaunchBounce(): void {
            launchTimeout.stop();
            launchBounceAnim.stop();
            app.launching = false;
            app.launchJump = 0;
            app.launchScaleX = 1.0;
            app.launchScaleY = 1.0;
        }

        // Distance along the dock axis, in content coordinates.
        function along(mouse): real {
            const p = app.mapToItem(app.view, mouse.x, mouse.y);
            return app.vertical ? p.y + app.view.contentY : p.x + app.view.contentX;
        }

        onIsRunningChanged: {
            if (isRunning && launching)
                stopLaunchBounce();
        }

        Timer {
            id: launchTimeout
            interval: 4500
            onTriggered: app.stopLaunchBounce()
        }

        // Exact port of Lucent's @keyframes lb-dock-launch (jump -> land with squash -> rebound).
        SequentialAnimation {
            id: launchBounceAnim
            loops: Animation.Infinite

            ParallelAnimation {
                NumberAnimation {
                    target: app
                    property: "launchJump"
                    to: app.liftDir * 13
                    duration: Motion.ms(275)
                    easing.type: Easing.OutCubic
                }
                NumberAnimation {
                    target: app
                    property: "launchScaleX"
                    to: 1.0
                    duration: Motion.ms(120)
                }
                NumberAnimation {
                    target: app
                    property: "launchScaleY"
                    to: 1.0
                    duration: Motion.ms(120)
                }
            }
            ParallelAnimation {
                NumberAnimation {
                    target: app
                    property: "launchJump"
                    to: 0
                    duration: Motion.ms(250)
                    easing.type: Easing.InQuad
                }
                NumberAnimation {
                    target: app
                    property: "launchScaleX"
                    to: 1.07
                    duration: Motion.ms(250)
                    easing.type: Easing.InQuad
                }
                NumberAnimation {
                    target: app
                    property: "launchScaleY"
                    to: 0.92
                    duration: Motion.ms(250)
                    easing.type: Easing.InQuad
                }
            }
            ParallelAnimation {
                NumberAnimation {
                    target: app
                    property: "launchScaleX"
                    to: 1.0
                    duration: Motion.ms(95)
                    easing.type: Easing.OutCubic
                }
                NumberAnimation {
                    target: app
                    property: "launchScaleY"
                    to: 1.0
                    duration: Motion.ms(95)
                    easing.type: Easing.OutCubic
                }
            }
        }

        barTone: true
        suppressHoverBg: bar.floating && Quiet.barMagnify
        cornerRadius: bar.cardRadius
        width: bar.itemWidth
        height: bar.itemHeight
        padding: 0
        horizontalPadding: 0
        z: reordering ? 20 : (magScale > 1.02 ? Math.round(magScale * 10) : 0)
        down: dragArea.pressed && (dragArea.pressedButtons & Qt.LeftButton) && !reordering
        highlighted: reordering
        Accessible.name: Quiet.title(desktopId)
        Accessible.description: waiting ? Tr.tr("Waiting for Yu OS") : ""
        onHoveredChanged: {
            if (hovered && !reordering)
                app.bar.hoveredApp = app;
            else
                clearHover();
        }
        onMarkedChanged: mark()
        Component.onCompleted: mark()
        ListView.onReused: {
            scale = 1;
            opacity = 1;
            mark();
        }
        ListView.onPooled: {
            clearHover();
            stopLaunchBounce();
            if (app.bar.activeApp === app)
                app.bar.activeApp = null;
        }

        transform: Translate {
            x: app.vertical ? 0 : app.magShift + app.dropShift
            y: app.vertical ? app.magShift + app.dropShift : 0
        }

        contentItem: Item {
            Image {
                id: iconImg
                anchors.centerIn: parent
                width: app.iconSize
                height: app.iconSize
                sourceSize: Qt.size(app.iconLoadSize, app.iconLoadSize)
                source: Quiet.icon(app.desktopId)
                fillMode: Image.PreserveAspectFit
                asynchronous: true
                smooth: true

                readonly property real baseScale: app.reordering
                    ? 1.18
                    : (Quiet.barMagnify ? app.magScale : 1.0) * (app.down ? 0.92 : 1.0)

                transform: [
                    Scale {
                        origin.x: iconImg.width / 2
                        origin.y: iconImg.height / 2
                        xScale: iconImg.baseScale * app.launchScaleX
                        yScale: iconImg.baseScale * app.launchScaleY
                    },
                    Translate {
                        x: app.vertical ? (app.magLift + app.launchJump) : 0
                        y: app.vertical ? 0 : (app.magLift + app.launchJump)
                    }
                ]
            }

            // How far a copy or a download is, drawn round the icon from the top.
            Shape {
                id: ring

                readonly property real goal: app.isRunning ? AppProgress.values[app.desktopId] ?? -1 : -1
                readonly property real side: app.iconSize + 7
                readonly property real corner: side * 0.28
                readonly property real around: 4 * (side - 2 * corner) + 2 * Math.PI * corner

                anchors.centerIn: parent
                width: side
                height: side
                opacity: goal >= 0 ? 1 : 0
                visible: opacity > 0
                preferredRendererType: Shape.CurveRenderer
                scale: iconImg.baseScale
                transform: Translate {
                    x: app.vertical ? app.magLift + app.launchJump : 0
                    y: app.vertical ? 0 : app.magLift + app.launchJump
                }
                onGoalChanged: {
                    if (goal >= 0)
                        done.target = goal;
                }

                Behavior on opacity {
                    SequentialAnimation {
                        PauseAnimation {
                            duration: Motion.ms(ring.goal >= 0 ? 0 : 350)
                        }
                        NumberAnimation {
                            duration: Motion.ms(200)
                        }
                    }
                }

                Spring {
                    id: done

                    stiffness: 90
                    damping: 19
                    precision: 0.001
                    animated: ring.opacity > 0
                }

                ShapePath {
                    strokeColor: Quiet.barSelected
                    strokeWidth: 2.5
                    fillColor: "transparent"
                    PathRectangle {
                        width: ring.side
                        height: ring.side
                        radius: ring.corner
                    }
                }

                ShapePath {
                    strokeColor: Quiet.accentInk
                    strokeWidth: 2.5
                    capStyle: ShapePath.RoundCap
                    fillColor: "transparent"
                    strokeStyle: ShapePath.DashLine
                    dashPattern: [Math.max(0.001, done.value * ring.around / 2.5), ring.around]
                    PathSvg {
                        path: {
                            const s = ring.side, r = ring.corner, arc = `A${r} ${r} 0 0 1`;
                            return `M${s / 2} 0 H${s - r} ${arc} ${s} ${r} V${s - r} ${arc} ${s - r} ${s} H${r} ${arc} 0 ${s - r} V${r} ${arc} ${r} 0 H${s / 2}`;
                        }
                    }
                }
            }

            Rectangle {
                readonly property real length: app.waiting ? 8 : 6

                z: 2
                x: !app.vertical ? (parent.width - width) / 2
                    : Quiet.barPosition === "left" ? 0 : parent.width - width
                y: app.vertical ? (parent.height - height) / 2 : parent.height - height
                width: app.vertical ? 3 : length
                height: app.vertical ? length : 3
                radius: 1.5
                color: app.waiting ? "transparent" : Quiet.barInk
                opacity: app.waiting ? 1.0 : 0.62
                border.color: Quiet.barAccent
                border.width: app.waiting ? 1 : 0
                visible: app.isRunning || app.waiting

                Behavior on width {
                    Anim { type: Anim.FastEffects }
                }
                Behavior on height {
                    Anim { type: Anim.FastEffects }
                }
            }
        }

        MouseArea {
            id: dragArea

            property real pressPos: 0
            property bool moved: false

            anchors.fill: parent
            acceptedButtons: Qt.LeftButton | Qt.RightButton
            pressAndHoldInterval: 220

            onPressed: mouse => {
                if (mouse.button === Qt.RightButton) {
                    app.clearHover();
                    const p = app.mapToItem(null, 0, 0);
                    app.bar.pinMenuRequested(app.desktopId, app.vertical ? p.y : p.x);
                    return;
                }
                pressPos = app.along(mouse);
                moved = false;
                app.reordering = false;
            }

            onPressAndHold: mouse => {
                if (mouse.button === Qt.LeftButton) {
                    app.clearHover();
                    app.reordering = true;
                    Quiet.reordering = true;
                    app.view.interactive = false;
                }
            }

            onPositionChanged: mouse => {
                if (!(dragArea.pressedButtons & Qt.LeftButton))
                    return;
                const pos = app.along(mouse);
                if (!app.reordering && Math.abs(pos - dragArea.pressPos) > 7) {
                    app.clearHover();
                    app.reordering = true;
                    Quiet.reordering = true;
                    app.view.interactive = false;
                }
                if (app.reordering) {
                    const step = app.bar.itemStep;
                    const target = Math.max(0, Math.min(app.view.count - 1, Math.floor(pos / step)));
                    if (target !== app.index) {
                        Quiet.moveItem(app.index, target);
                        dragArea.moved = true;
                    }
                }
            }

            onReleased: mouse => {
                if (mouse.button !== Qt.LeftButton)
                    return;
                app.view.interactive = true;
                if (app.reordering || dragArea.moved) {
                    app.reordering = false;
                    Quiet.reordering = false;
                    Quiet.commitOrder(app.desktopId);
                } else if (dragArea.containsMouse) {
                    app.clearHover();
                    app.bar.launched();
                    const iconR = app.bar.iconRectFor(app.desktopId);
                    if (app.bar.genieOverlay && app.bar.genieOverlay.restoreDesktopApp(app.desktopId, iconR)) {
                        // Restoring from special:minimized with Genie funnel first, then mapping window on landing
                    } else if (app.isActive && app.bar.genieOverlay
                        && app.bar.genieOverlay.minimizeDesktopApp(app.desktopId)) {
                        // Minimized into this Dock icon with Genie animation
                    } else {
                        if (!app.isRunning && app.desktopId !== DesktopMenu.launchpad)
                            app.triggerLaunchBounce();
                        Quiet.activate(app.desktopId);
                    }
                }
                dragArea.moved = false;
            }

            onCanceled: {
                app.view.interactive = true;
                if (app.reordering || dragArea.moved) {
                    app.reordering = false;
                    Quiet.reordering = false;
                    Quiet.commitOrder(app.desktopId);
                }
                dragArea.moved = false;
            }
        }
    }

    // The status buttons share one highlight for the pointer and one for the open menu.
    component StatusHighlights: Item {
        Glide {
            row: root.statusHovered
            radius: root.cardRadius
            color: Quiet.barField
        }
        Glide {
            row: root.statusOpen
            radius: root.cardRadius
            color: Quiet.barSelected
        }
    }

    component StatusButton: QuietButton {
        id: entry

        property bool open

        function mark(slot: string, on: bool): void {
            if (on)
                root[slot] = entry;
            else if (root[slot] === entry)
                root[slot] = null;
        }

        suppressHoverBg: true
        onHoveredChanged: mark("statusHovered", hovered)
        onOpenChanged: mark("statusOpen", open)
    }

    // What marks the focused App, in the coordinates of the strip it lies in.
    component ActiveSpan: Item {
        id: span

        required property var bar
        property real length
        readonly property DockItem app: bar.markedApp
        readonly property real slot: bar.isVertical ? bar.itemHeight : bar.itemWidth
        readonly property real middle: app ? bar.markPos(app) + slot / 2 + app.magShift + app.dropShift : 0
        readonly property real start: middle - length / 2 + bar.markStart.value
        readonly property real end: middle + length / 2 + bar.markEnd.value
        readonly property real stretch: Math.max(0, end - start - length)

        opacity: bar.activeApp && !Quiet.reordering ? 1 : 0
        visible: opacity > 0

        Behavior on opacity {
            NumberAnimation {
                duration: Motion.ms(140)
            }
        }
    }

    component ActiveCard: ActiveSpan {
        id: card

        length: slot
        z: -1

        Rectangle {
            x: card.bar.isVertical ? 0 : card.start
            y: card.bar.isVertical ? card.start : 0
            width: card.bar.isVertical ? card.bar.itemWidth : card.end - card.start
            height: card.bar.isVertical ? card.end - card.start : card.bar.itemHeight
            radius: card.bar.cardRadius
            color: Quiet.barSelected
        }
    }

    component ActiveMark: ActiveSpan {
        id: mark

        readonly property real thick: 3 - Math.min(0.8, stretch / 60)

        length: 16
        z: 30

        Rectangle {
            x: !mark.bar.isVertical ? mark.start
                : Quiet.barPosition === "left" ? 0 : mark.bar.itemWidth - width
            y: mark.bar.isVertical ? mark.start : mark.bar.itemHeight - height
            width: mark.bar.isVertical ? mark.thick : mark.end - mark.start
            height: mark.bar.isVertical ? mark.end - mark.start : mark.thick
            radius: mark.thick / 2
            color: Quiet.barAccent
        }
    }

    component StatusIcon: Shape {
        id: icon

        required property string drawing

        width: 16
        height: 16
        preferredRendererType: Shape.CurveRenderer
        ShapePath {
            strokeColor: Quiet.barInk
            strokeWidth: 1.4
            capStyle: ShapePath.RoundCap
            joinStyle: ShapePath.RoundJoin
            fillColor: "transparent"
            PathSvg { path: icon.drawing }
        }
    }
}
