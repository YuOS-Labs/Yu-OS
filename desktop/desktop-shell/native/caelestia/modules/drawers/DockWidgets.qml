pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Shapes
import Quickshell
import Quickshell.Widgets
import Caelestia
import Caelestia.Config
import Caelestia.I18n
import Caelestia.Services
import qs.services

// CoolDock-inspired live widget tiles embedded seamlessly inside the floating Liquid Glass Dock capsule.
Item {
    id: root

    property int tileHeight: 38
    property int tileRadius: 11
    property int maxAvailableWidth: 800
    property bool editing: false
    signal overviewRequested()
    signal customizeRequested(string widgetId)
    signal launched()

    readonly property bool isLight: Quiet.barPalette.light
    readonly property real fontScale: GlobalConfig.appearance.font.scale
    readonly property int tileGap: 5
    readonly property var widgetList: Quiet.barDockWidgets ? Quiet.activeDockWidgets : []
    readonly property bool needsSysStats: visible && (widgetList.includes("cpu_sparkline") || widgetList.includes("net_sparkline"))

    readonly property bool showMemoryMode: Quiet.dockSysMetric === "ram"
    readonly property var pomoPresets: [15, 25, 45, 60]
    property int pomoRemaining: Quiet.dockPomodoroMinutes * 60
    property bool pomoRunning: false

    // Rolling 24-sample histories for ultra-smooth CoolDock area sparklines
    property var cpuHistory: [0.06, 0.07, 0.06, 0.08, 0.07, 0.06, 0.07, 0.08, 0.07, 0.06, 0.07, 0.08, 0.07, 0.06, 0.07, 0.08, 0.07, 0.06, 0.07, 0.08, 0.07, 0.06, 0.07, 0.08]
    property var memHistory: [0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28, 0.28]
    property var rxHistory: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    property var txHistory: [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
    property int statsTickRev: 0

    readonly property bool hasVisibleItems: {
        for (let i = 0; i < widgetList.length; ++i) {
            const id = widgetList[i];
            if (id !== "now_playing" || editing || Players.active !== null)
                return true;
        }
        return false;
    }

    readonly property int naturalWidth: Math.ceil(tilesRow.implicitWidth)

    visible: Quiet.barDockWidgets && hasVisibleItems && maxAvailableWidth >= 64
    width: visible ? Math.min(naturalWidth, maxAvailableWidth) : 0
    height: tileHeight
    implicitWidth: width
    implicitHeight: tileHeight

    Component.onCompleted: {
        Weather.locationOverride = Quiet.dockWeatherLocation;
        pomoRemaining = Quiet.dockPomodoroMinutes * 60;
        if (!Weather.cc)
            Weather.reload();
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

    ServiceRef {
        service: root.visible && root.widgetList.includes("cpu_sparkline") ? Cpu : null
    }

    ServiceRef {
        service: root.visible && root.widgetList.includes("cpu_sparkline") ? Memory : null
    }

    ServiceRef {
        service: root.visible && root.widgetList.includes("net_sparkline") ? NetworkUsage : null
    }

    Timer {
        interval: 1000
        repeat: true
        running: root.needsSysStats
        onTriggered: {
            if (root.widgetList.includes("cpu_sparkline")) {
                const c = Math.max(0.02, Math.min(1.0, Number(Cpu.percentage) || 0));
                const m = Math.max(0.02, Math.min(1.0, Number(Memory.percentage) || 0));
                const nextCpu = root.cpuHistory.slice(1);
                nextCpu.push(c);
                root.cpuHistory = nextCpu;
                const nextMem = root.memHistory.slice(1);
                nextMem.push(m);
                root.memHistory = nextMem;
            }
            if (root.widgetList.includes("net_sparkline")) {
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
        interval: 1000
        repeat: true
        running: root.visible && root.widgetList.includes("now_playing") && Boolean(Players.active?.isPlaying)
        onTriggered: Players.active?.positionChanged()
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

    function weatherCategory(): string {
        const raw = Number(Weather.cc?.weatherCode ?? 0);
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

    function formattedWeatherTemp(): string {
        if (!Weather.cc || Weather.cc.tempC === undefined)
            return "--°";
        const c = Number(Weather.cc.tempC);
        if (!isFinite(c))
            return "--°";
        const val = Quiet.dockWeatherUnit === "f" ? Math.round(c * 9 / 5 + 32) : Math.round(c);
        return `${val}°`;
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
                label: Qt.formatDate(now, "MMM"),
                fraction: frac,
                percent: Math.round(frac * 100)
            };
        }
        if (mode === "day") {
            const frac = Math.max(0, Math.min(1, (now.getHours() * 60 + now.getMinutes()) / 1440));
            return {
                label: Tr.tr("Day"),
                fraction: frac,
                percent: Math.round(frac * 100)
            };
        }
        const start = new Date(y, 0, 1);
        const end = new Date(y + 1, 0, 1);
        const frac = Math.max(0, Math.min(1, (now.getTime() - start.getTime()) / Math.max(1, end.getTime() - start.getTime())));
        return {
            label: String(y),
            fraction: frac,
            percent: Math.round(frac * 100)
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

    Flickable {
        id: flick

        anchors.fill: parent
        contentWidth: tilesRow.implicitWidth
        contentHeight: height
        boundsBehavior: Flickable.StopAtBounds
        clip: contentWidth > width + 1 || root.editing
        interactive: contentWidth > width + 1

        WheelHandler {
            enabled: flick.contentWidth > flick.width + 1
            orientation: Qt.Vertical
            onWheel: event => {
                flick.contentX = Math.max(0, Math.min(flick.contentWidth - flick.width, flick.contentX - event.angleDelta.y));
            }
        }

        Row {
            id: tilesRow

            height: root.tileHeight
            spacing: root.tileGap

            Repeater {
                model: root.widgetList

                delegate: Item {
                    id: tileWrap

                    required property string modelData
                    readonly property string kind: modelData
                    readonly property bool hasMedia: Players.active !== null
                    readonly property bool shown: kind !== "now_playing" || root.editing || hasMedia
                    readonly property int targetW: {
                        if (!shown)
                            return 0;
                        if (kind === "weather")
                            return 74;
                        if (kind === "cpu_sparkline")
                            return 100;
                        if (kind === "net_sparkline")
                            return 108;
                        if (kind === "dot_progress")
                            return 96;
                        if (kind === "now_playing")
                            return 170;
                        if (kind === "pomodoro")
                            return 96;
                        if (kind === "quick_actions")
                            return 66;
                        return 84;
                    }

                    visible: shown
                    width: targetW
                    height: root.tileHeight

                    // CoolDock frosted inner tile card
                    Rectangle {
                        id: card

                        readonly property bool hovered: tileHover.hovered

                        anchors.fill: parent
                        radius: root.tileRadius
                        color: root.isLight
                            ? Qt.rgba(1, 1, 1, hovered ? 0.78 : 0.60)
                            : Qt.rgba(1, 1, 1, hovered ? 0.11 : 0.068)
                        border.width: 1
                        border.color: root.isLight
                            ? Qt.rgba(0, 0, 0, hovered ? 0.13 : 0.08)
                            : Qt.rgba(1, 1, 1, hovered ? 0.20 : 0.12)

                        Behavior on color {
                            ColorAnimation {
                                duration: 140
                                easing.type: Easing.OutCubic
                            }
                        }

                        HoverHandler {
                            id: tileHover
                        }

                        MouseArea {
                            anchors.fill: parent
                            acceptedButtons: Qt.RightButton
                            onClicked: root.customizeRequested(tileWrap.kind)
                        }

                        // Subtle upper rim sheen inside each widget tile
                        Rectangle {
                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.top: parent.top
                            anchors.margins: 1
                            height: Math.round(parent.height * 0.48)
                            radius: Math.max(0, parent.radius - 1)
                            gradient: Gradient {
                                GradientStop {
                                    position: 0.0
                                    color: root.isLight ? Qt.rgba(1, 1, 1, 0.52) : Qt.rgba(1, 1, 1, 0.055)
                                }
                                GradientStop {
                                    position: 1.0
                                    color: "transparent"
                                }
                            }
                        }

                        // 1. WEATHER TILE (CoolDock [ ☀  21° ])
                        Item {
                            visible: tileWrap.kind === "weather"
                            anchors.fill: parent

                            Row {
                                anchors.centerIn: parent
                                spacing: 6

                                Item {
                                    id: weatherIconBox
                                    width: 17
                                    height: 17
                                    anchors.verticalCenter: parent.verticalCenter

                                    readonly property string wcat: root.weatherCategory()

                                    // Clear / Sunny
                                    Shape {
                                        visible: weatherIconBox.wcat === "sun"
                                        anchors.fill: parent
                                        preferredRendererType: Shape.CurveRenderer
                                        ShapePath {
                                            strokeColor: root.isLight ? "#ea8800" : "#fbbf24"
                                            fillColor: Qt.alpha(strokeColor, 0.22)
                                            strokeWidth: 1.5
                                            capStyle: ShapePath.RoundCap
                                            PathSvg {
                                                path: "M8.5 5.2 A3.3 3.3 0 1 0 8.5 11.8 A3.3 3.3 0 1 0 8.5 5.2 Z M8.5 1.4 V2.9 M8.5 14.1 V15.6 M1.4 8.5 H2.9 M14.1 8.5 H15.6 M3.5 3.5 L4.6 4.6 M12.4 12.4 L13.5 13.5 M13.5 3.5 L12.4 4.6 M4.6 12.4 L3.5 13.5"
                                            }
                                        }
                                    }

                                    // Cloud / Rain / Snow / Storm
                                    Shape {
                                        visible: weatherIconBox.wcat !== "sun"
                                        anchors.fill: parent
                                        preferredRendererType: Shape.CurveRenderer
                                        ShapePath {
                                            strokeColor: weatherIconBox.wcat === "storm"
                                                ? (root.isLight ? "#d97706" : "#fbbf24")
                                                : (weatherIconBox.wcat === "snow" ? "#818cf8" : (root.isLight ? "#0284c7" : "#38bdf8"))
                                            fillColor: Qt.alpha(strokeColor, 0.16)
                                            strokeWidth: 1.5
                                            capStyle: ShapePath.RoundCap
                                            joinStyle: ShapePath.RoundJoin
                                            PathSvg {
                                                path: weatherIconBox.wcat === "rain"
                                                    ? "M4.5 10.6 H12.6 A2.6 2.6 0 0 0 12.6 5.5 A3.8 3.8 0 0 0 5.3 4.8 A2.8 2.8 0 0 0 4.5 10.6 Z M6.2 12.6 L5.4 14.6 M9.1 12.6 L8.3 14.6 M12.0 12.6 L11.2 14.6"
                                                    : weatherIconBox.wcat === "storm"
                                                        ? "M4.5 10.2 H12.6 A2.6 2.6 0 0 0 12.6 5.2 A3.8 3.8 0 0 0 5.3 4.5 A2.8 2.8 0 0 0 4.5 10.2 Z M9.2 10.5 L7.4 13.0 H9.4 L8.2 15.4"
                                                        : "M4.5 11.8 H12.6 A2.7 2.7 0 0 0 12.6 6.5 A3.9 3.9 0 0 0 5.2 5.8 A2.9 2.9 0 0 0 4.5 11.8 Z"
                                            }
                                        }
                                    }
                                }

                                Text {
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: root.formattedWeatherTemp()
                                    color: Quiet.barInk
                                    font.pixelSize: Math.round(13 * root.fontScale)
                                    font.weight: Font.DemiBold
                                    textFormat: Text.PlainText
                                }
                            }

                            MouseArea {
                                anchors.fill: parent
                                acceptedButtons: Qt.LeftButton
                                cursorShape: Qt.PointingHandCursor
                                onClicked: {
                                    Weather.reload();
                                    root.overviewRequested();
                                }
                            }
                        }

                        // 2. CPU / RAM LIVE AREA SPARKLINE TILE
                        ClippingRectangle {
                            visible: tileWrap.kind === "cpu_sparkline"
                            anchors.fill: parent
                            anchors.margins: 1
                            radius: Math.max(0, card.radius - 1)
                            color: "transparent"

                            Canvas {
                                id: cpuCanvas

                                readonly property int rev: root.statsTickRev
                                readonly property bool memMode: root.showMemoryMode
                                readonly property bool lightMode: root.isLight

                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.bottom: parent.bottom
                                height: Math.round(parent.height * 0.58)

                                onRevChanged: requestPaint()
                                onMemModeChanged: requestPaint()
                                onLightModeChanged: requestPaint()
                                onWidthChanged: requestPaint()
                                onHeightChanged: requestPaint()

                                onPaint: {
                                    const ctx = getContext("2d");
                                    ctx.clearRect(0, 0, width, height);
                                    if (root.showMemoryMode) {
                                        root.paintSmoothArea(
                                            ctx, width, height, root.memHistory, 1.0,
                                            root.isLight ? "#0284c7" : "#38bdf8",
                                            root.isLight ? "2, 132, 199" : "56, 189, 248",
                                            root.isLight ? 0.24 : 0.30
                                        );
                                    } else {
                                        root.paintSmoothArea(
                                            ctx, width, height, root.cpuHistory, 1.0,
                                            root.isLight ? "#059669" : "#34d399",
                                            root.isLight ? "5, 150, 105" : "52, 211, 153",
                                            root.isLight ? 0.24 : 0.30
                                        );
                                    }
                                }
                            }

                            Item {
                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.top: parent.top
                                anchors.leftMargin: 7
                                anchors.rightMargin: 7
                                anchors.topMargin: 4
                                height: 14

                                Text {
                                    anchors.left: parent.left
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: root.showMemoryMode ? "RAM" : "CPU"
                                    color: Quiet.barDim
                                    font.pixelSize: Math.round(9.5 * root.fontScale)
                                    font.weight: Font.DemiBold
                                    textFormat: Text.PlainText
                                }

                                Text {
                                    anchors.right: parent.right
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: `${Math.round((root.showMemoryMode ? Memory.percentage : Cpu.percentage) * 100)}%`
                                    color: Quiet.barInk
                                    font.pixelSize: Math.round(10.5 * root.fontScale)
                                    font.weight: Font.Bold
                                    textFormat: Text.PlainText
                                }
                            }

                            MouseArea {
                                anchors.fill: parent
                                acceptedButtons: Qt.LeftButton
                                cursorShape: Qt.PointingHandCursor
                                onClicked: Quiet.setDockSysMetric(root.showMemoryMode ? "cpu" : "ram")
                            }
                        }

                        // 3. NETWORK DUAL SPARKLINE TILE (↓ / ↑)
                        ClippingRectangle {
                            visible: tileWrap.kind === "net_sparkline"
                            anchors.fill: parent
                            anchors.margins: 1
                            radius: Math.max(0, card.radius - 1)
                            color: "transparent"

                            Canvas {
                                id: netCanvas

                                readonly property int rev: root.statsTickRev
                                readonly property bool lightMode: root.isLight

                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.bottom: parent.bottom
                                height: Math.round(parent.height * 0.56)

                                onRevChanged: requestPaint()
                                onLightModeChanged: requestPaint()
                                onWidthChanged: requestPaint()
                                onHeightChanged: requestPaint()

                                onPaint: {
                                    const ctx = getContext("2d");
                                    ctx.clearRect(0, 0, width, height);
                                    let peak = 32768;
                                    for (let i = 0; i < root.rxHistory.length; ++i) {
                                        peak = Math.max(peak, root.rxHistory[i] || 0, root.txHistory[i] || 0);
                                    }
                                    root.paintSmoothArea(
                                        ctx, width, height, root.txHistory, peak,
                                        root.isLight ? "#6366f1" : "#818cf8",
                                        root.isLight ? "99, 102, 241" : "129, 140, 248",
                                        root.isLight ? 0.18 : 0.22
                                    );
                                    root.paintSmoothArea(
                                        ctx, width, height, root.rxHistory, peak,
                                        root.isLight ? "#0284c7" : "#38bdf8",
                                        root.isLight ? "2, 132, 199" : "56, 189, 248",
                                        root.isLight ? 0.24 : 0.30
                                    );
                                }
                            }

                            Item {
                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.top: parent.top
                                anchors.leftMargin: 6
                                anchors.rightMargin: 6
                                anchors.topMargin: 4
                                height: 14

                                Text {
                                    anchors.left: parent.left
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: `↓${root.formatRate(NetworkUsage.downloadSpeed)}`
                                    color: root.isLight ? "#0284c7" : "#38bdf8"
                                    font.pixelSize: Math.round(9.5 * root.fontScale)
                                    font.weight: Font.Bold
                                    textFormat: Text.PlainText
                                }

                                Text {
                                    anchors.right: parent.right
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: `↑${root.formatRate(NetworkUsage.uploadSpeed)}`
                                    color: root.isLight ? "#4f46e5" : "#818cf8"
                                    font.pixelSize: Math.round(9.5 * root.fontScale)
                                    font.weight: Font.DemiBold
                                    textFormat: Text.PlainText
                                }
                            }
                        }

                        // 4. COOLDOCK ICONIC DOT-MATRIX PROGRESS TILE (2×12 dots + label & %)
                        Item {
                            id: dotTile
                            visible: tileWrap.kind === "dot_progress"
                            anchors.fill: parent

                            readonly property var pstat: root.progressStats()
                            readonly property int litDots: Math.round((pstat?.fraction ?? 0) * 24)

                            Grid {
                                anchors.top: parent.top
                                anchors.topMargin: Math.max(5, Math.round((parent.height - 25) * 0.45))
                                anchors.horizontalCenter: parent.horizontalCenter
                                columns: 12
                                rows: 2
                                columnSpacing: 3
                                rowSpacing: 3

                                Repeater {
                                    model: 24
                                    delegate: Rectangle {
                                        required property int index
                                        width: 3.6
                                        height: 3.6
                                        radius: 1.8
                                        color: Quiet.barInk
                                        opacity: index < dotTile.litDots ? 0.92 : (root.isLight ? 0.16 : 0.20)
                                    }
                                }
                            }

                            Item {
                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.bottom: parent.bottom
                                anchors.leftMargin: 7
                                anchors.rightMargin: 7
                                anchors.bottomMargin: 3.5
                                height: 12

                                Text {
                                    anchors.left: parent.left
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: dotTile.pstat?.label ?? ""
                                    color: Quiet.barDim
                                    font.pixelSize: Math.round(9 * root.fontScale)
                                    font.weight: Font.Medium
                                    textFormat: Text.PlainText
                                }

                                Text {
                                    anchors.right: parent.right
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: `${dotTile.pstat?.percent ?? 0}%`
                                    color: Quiet.barInk
                                    font.pixelSize: Math.round(9 * root.fontScale)
                                    font.weight: Font.Bold
                                    textFormat: Text.PlainText
                                }
                            }

                            MouseArea {
                                anchors.fill: parent
                                acceptedButtons: Qt.LeftButton
                                cursorShape: Qt.PointingHandCursor
                                onClicked: {
                                    const cur = Quiet.dockProgressMode;
                                    Quiet.setDockProgressMode(cur === "year" ? "month" : (cur === "month" ? "day" : "year"));
                                }
                            }
                        }

                        // 5. COOLDOCK NOW PLAYING MINI CARD (Album Cover + Title/Artist + ⏮ ⏸ ⏭ + Progress Line)
                        ClippingRectangle {
                            id: npTile
                            visible: tileWrap.kind === "now_playing"
                            anchors.fill: parent
                            anchors.margins: 1
                            radius: Math.max(0, card.radius - 1)
                            color: "transparent"

                            readonly property var player: Players.active
                            readonly property string artUrl: player ? Players.getArtUrl(player) : ""
                            readonly property real trackLen: (player && isFinite(player.length) && player.length > 0 && player.length < 2147483647) ? player.length : 0
                            readonly property real trackFrac: trackLen > 0 ? Math.max(0, Math.min(1, (player?.position || 0) / trackLen)) : 0

                            Row {
                                id: npRow
                                anchors.fill: parent
                                anchors.leftMargin: 5
                                anchors.rightMargin: 5
                                spacing: 6

                                ClippingRectangle {
                                    width: Math.max(24, root.tileHeight - 10)
                                    height: width
                                    anchors.verticalCenter: parent.verticalCenter
                                    radius: 6
                                    antialiasing: true
                                    color: root.isLight ? Qt.rgba(0, 0, 0, 0.08) : Qt.rgba(1, 1, 1, 0.10)

                                    Image {
                                        id: npArt
                                        anchors.fill: parent
                                        source: npTile.artUrl
                                        fillMode: Image.PreserveAspectCrop
                                        asynchronous: true
                                        visible: status === Image.Ready
                                    }

                                    Shape {
                                        visible: npArt.status !== Image.Ready
                                        anchors.centerIn: parent
                                        width: 14
                                        height: 14
                                        preferredRendererType: Shape.CurveRenderer
                                        ShapePath {
                                            strokeColor: Quiet.barInk
                                            strokeWidth: 1.4
                                            capStyle: ShapePath.RoundCap
                                            joinStyle: ShapePath.RoundJoin
                                            fillColor: "transparent"
                                            PathSvg { path: "M5.5 11.2 V3.8 L11.5 2.5 V9.8 M3.8 11.2 A1.7 1.7 0 1 0 5.5 11.2 M9.8 9.8 A1.7 1.7 0 1 0 11.5 9.8" }
                                        }
                                    }
                                }

                                Item {
                                    width: Math.max(44, parent.width - (root.tileHeight - 10) - npControls.width - 16)
                                    height: parent.height

                                    Column {
                                        anchors.verticalCenter: parent.verticalCenter
                                        width: parent.width
                                        spacing: 0

                                        Text {
                                            width: parent.width
                                            text: Players.active?.trackTitle || Tr.tr("Media")
                                            color: Quiet.barInk
                                            font.pixelSize: Math.round(10.5 * root.fontScale)
                                            font.weight: Font.DemiBold
                                            elide: Text.ElideRight
                                            maximumLineCount: 1
                                            textFormat: Text.PlainText
                                        }

                                        Text {
                                            width: parent.width
                                            visible: text.length > 0
                                            text: Players.active?.trackArtist || Players.active?.identity || ""
                                            color: Quiet.barDim
                                            font.pixelSize: Math.round(8.8 * root.fontScale)
                                            elide: Text.ElideRight
                                            maximumLineCount: 1
                                            textFormat: Text.PlainText
                                        }
                                    }

                                    MouseArea {
                                        anchors.fill: parent
                                        acceptedButtons: Qt.LeftButton
                                        cursorShape: Qt.PointingHandCursor
                                        onClicked: root.overviewRequested()
                                    }
                                }

                                Row {
                                    id: npControls
                                    anchors.verticalCenter: parent.verticalCenter
                                    spacing: 2

                                    Repeater {
                                        model: ["prev", "toggle", "next"]
                                        delegate: Rectangle {
                                            id: npBtn
                                            required property string modelData
                                            readonly property bool isMain: modelData === "toggle"
                                            readonly property bool isPlaying: Boolean(Players.active?.isPlaying)
                                            readonly property bool canAct: modelData === "prev"
                                                ? Boolean(Players.active?.canGoPrevious)
                                                : modelData === "next"
                                                    ? Boolean(Players.active?.canGoNext)
                                                    : Boolean(Players.active && (Players.active.canTogglePlaying || Players.active.canPlay || Players.active.canPause))

                                            anchors.verticalCenter: parent.verticalCenter
                                            width: isMain ? 22 : 18
                                            height: width
                                            radius: width / 2
                                            color: isMain
                                                ? (npBtnMouse.pressed ? Quiet.barPressed : Quiet.barSelected)
                                                : (npBtnMouse.containsMouse && canAct ? Quiet.barField : "transparent")

                                            Item {
                                                anchors.centerIn: parent
                                                width: 12
                                                height: 12
                                                opacity: npBtn.canAct ? 0.92 : 0.30

                                                Shape {
                                                    anchors.fill: parent
                                                    visible: !(npBtn.isMain && npBtn.isPlaying)
                                                    preferredRendererType: Shape.CurveRenderer
                                                    ShapePath {
                                                        fillColor: Quiet.barInk
                                                        strokeColor: Quiet.barInk
                                                        strokeWidth: 0.9
                                                        capStyle: ShapePath.RoundCap
                                                        joinStyle: ShapePath.RoundJoin
                                                        PathSvg {
                                                            path: npBtn.modelData === "prev"
                                                                ? "M9.4 3.0 L4.6 6.0 L9.4 9.0 Z M3.0 3.2 V8.8"
                                                                : npBtn.modelData === "next"
                                                                    ? "M2.6 3.0 L7.4 6.0 L2.6 9.0 Z M9.0 3.2 V8.8"
                                                                    : "M4.2 2.6 L9.6 6.0 L4.2 9.4 Z"
                                                        }
                                                    }
                                                }

                                                Shape {
                                                    anchors.fill: parent
                                                    visible: npBtn.isMain && npBtn.isPlaying
                                                    preferredRendererType: Shape.CurveRenderer
                                                    ShapePath {
                                                        fillColor: "transparent"
                                                        strokeColor: Quiet.barInk
                                                        strokeWidth: 1.9
                                                        capStyle: ShapePath.RoundCap
                                                        PathSvg { path: "M4.2 2.8 V9.2 M7.8 2.8 V9.2" }
                                                    }
                                                }
                                            }

                                            MouseArea {
                                                id: npBtnMouse
                                                anchors.fill: parent
                                                hoverEnabled: true
                                                enabled: npBtn.canAct
                                                acceptedButtons: Qt.LeftButton
                                                cursorShape: npBtn.canAct ? Qt.PointingHandCursor : Qt.ArrowCursor
                                                onClicked: {
                                                    if (npBtn.modelData === "prev")
                                                        Players.previous();
                                                    else if (npBtn.modelData === "next")
                                                        Players.next();
                                                    else
                                                        Players.playPause();
                                                }
                                            }
                                        }
                                    }
                                }
                            }

                            // Subtle bottom progress hairline
                            Rectangle {
                                visible: npTile.trackLen > 0
                                anchors.left: parent.left
                                anchors.bottom: parent.bottom
                                height: 2
                                width: Math.round(parent.width * npTile.trackFrac)
                                color: Quiet.barAccent
                                opacity: 0.85
                            }
                        }

                        // 6. COOLDOCK POMODORO / FOCUS TIMER TILE ([ 25:00  ▶ ])
                        ClippingRectangle {
                            id: pomoTile
                            visible: tileWrap.kind === "pomodoro"
                            anchors.fill: parent
                            anchors.margins: 1
                            radius: Math.max(0, card.radius - 1)
                            color: "transparent"

                            readonly property real totalSecs: Math.max(1, Quiet.dockPomodoroMinutes * 60)
                            readonly property real elapsedFrac: Math.max(0, Math.min(1, 1.0 - root.pomoRemaining / totalSecs))

                            Row {
                                anchors.centerIn: parent
                                spacing: 7

                                Item {
                                    width: pomoText.implicitWidth
                                    height: 24
                                    anchors.verticalCenter: parent.verticalCenter

                                    Text {
                                        id: pomoText
                                        anchors.centerIn: parent
                                        text: root.formatPomo(root.pomoRemaining)
                                        color: Quiet.barInk
                                        font.pixelSize: Math.round(12.5 * root.fontScale)
                                        font.weight: Font.Bold
                                        textFormat: Text.PlainText
                                    }

                                    MouseArea {
                                        anchors.fill: parent
                                        acceptedButtons: Qt.LeftButton
                                        cursorShape: Qt.PointingHandCursor
                                        onClicked: {
                                            if (root.pomoRunning)
                                                return;
                                            const full = Quiet.dockPomodoroMinutes * 60;
                                            if (root.pomoRemaining !== full) {
                                                root.pomoRemaining = full;
                                            } else {
                                                const idx = root.pomoPresets.indexOf(Quiet.dockPomodoroMinutes);
                                                const nextMins = root.pomoPresets[(idx + 1) % root.pomoPresets.length];
                                                Quiet.setDockPomodoroMinutes(nextMins);
                                            }
                                        }
                                    }
                                }

                                Rectangle {
                                    width: 22
                                    height: 22
                                    radius: 11
                                    anchors.verticalCenter: parent.verticalCenter
                                    scale: pomoBtnMouse.pressed ? 0.92 : 1.0
                                    color: root.pomoRunning ? "#ff453a" : Quiet.barAccent

                                    Behavior on color {
                                        ColorAnimation {
                                            duration: 140
                                            easing.type: Easing.OutCubic
                                        }
                                    }

                                    Item {
                                        anchors.centerIn: parent
                                        width: 12
                                        height: 12

                                        Shape {
                                            anchors.fill: parent
                                            visible: !root.pomoRunning
                                            preferredRendererType: Shape.CurveRenderer
                                            ShapePath {
                                                fillColor: "#ffffff"
                                                strokeColor: "#ffffff"
                                                strokeWidth: 0.9
                                                capStyle: ShapePath.RoundCap
                                                joinStyle: ShapePath.RoundJoin
                                                PathSvg { path: "M4.3 2.8 L9.5 6.0 L4.3 9.2 Z" }
                                            }
                                        }

                                        Shape {
                                            anchors.fill: parent
                                            visible: root.pomoRunning
                                            preferredRendererType: Shape.CurveRenderer
                                            ShapePath {
                                                fillColor: "transparent"
                                                strokeColor: "#ffffff"
                                                strokeWidth: 1.9
                                                capStyle: ShapePath.RoundCap
                                                PathSvg { path: "M4.2 3.0 V9.0 M7.8 3.0 V9.0" }
                                            }
                                        }
                                    }

                                    MouseArea {
                                        id: pomoBtnMouse
                                        anchors.fill: parent
                                        acceptedButtons: Qt.LeftButton
                                        cursorShape: Qt.PointingHandCursor
                                        onClicked: root.pomoRunning = !root.pomoRunning
                                    }
                                }
                            }

                            Rectangle {
                                visible: root.pomoRunning || pomoTile.elapsedFrac > 0.005
                                anchors.left: parent.left
                                anchors.bottom: parent.bottom
                                height: 2
                                width: Math.round(parent.width * pomoTile.elapsedFrac)
                                color: root.pomoRunning ? "#ff453a" : Quiet.barAccent
                            }
                        }

                        // 7. QUICK ACTIONS CAPSULE (Region Screenshot + Lock Screen)
                        Item {
                            visible: tileWrap.kind === "quick_actions"
                            anchors.fill: parent

                            Row {
                                anchors.centerIn: parent
                                spacing: 4

                                Repeater {
                                    model: ["shot", "lock"]
                                    delegate: Rectangle {
                                        id: qaBtn
                                        required property string modelData
                                        width: 26
                                        height: 26
                                        radius: 13
                                        color: qaMouse.pressed
                                            ? Quiet.barPressed
                                            : (qaMouse.containsMouse ? Quiet.barSelected : "transparent")

                                        Shape {
                                            anchors.centerIn: parent
                                            width: 14
                                            height: 14
                                            preferredRendererType: Shape.CurveRenderer
                                            ShapePath {
                                                fillColor: "transparent"
                                                strokeColor: Quiet.barInk
                                                strokeWidth: 1.45
                                                capStyle: ShapePath.RoundCap
                                                joinStyle: ShapePath.RoundJoin
                                                PathSvg {
                                                    path: qaBtn.modelData === "shot"
                                                        ? "M4.2 1.8 V10.2 H12.4 M1.8 4.2 H9.8 V12.4"
                                                        : "M3.8 6.8 H10.2 V12.0 H3.8 Z M5.0 6.8 V4.8 A2.0 2.0 0 0 1 9.0 4.8 V6.8"
                                                }
                                            }
                                        }

                                        MouseArea {
                                            id: qaMouse
                                            anchors.fill: parent
                                            hoverEnabled: true
                                            acceptedButtons: Qt.LeftButton
                                            cursorShape: Qt.PointingHandCursor
                                            onClicked: {
                                                root.launched();
                                                if (qaBtn.modelData === "shot")
                                                    ShellState.screenshotRequested();
                                                else
                                                    ScreenLock.request();
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }

                    // CoolDock red "-" remove badge shown on every active tile when Widget Picker is open
                    Rectangle {
                        visible: root.editing
                        z: 10
                        width: 16
                        height: 16
                        radius: 8
                        anchors.top: parent.top
                        anchors.right: parent.right
                        anchors.topMargin: 2
                        anchors.rightMargin: 2
                        color: removeBadgeMouse.pressed ? "#d70015" : "#ff3b30"
                        border.width: 1
                        border.color: Qt.rgba(1, 1, 1, 0.55)

                        Rectangle {
                            anchors.centerIn: parent
                            width: 7.4
                            height: 1.7
                            radius: 0.85
                            color: "#ffffff"
                        }

                        MouseArea {
                            id: removeBadgeMouse
                            anchors.fill: parent
                            anchors.margins: -4
                            acceptedButtons: Qt.LeftButton | Qt.RightButton
                            cursorShape: Qt.PointingHandCursor
                            onClicked: mouse => {
                                mouse.accepted = true;
                                Quiet.toggleDockWidget(tileWrap.kind);
                            }
                        }
                    }
                }
            }
        }
    }
}
