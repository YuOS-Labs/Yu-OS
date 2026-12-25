pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Shapes
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import qs.components.containers
import qs.services

// What the Agent draws over the desktop for the user: cards beside the text they are about,
// circles, arrows, pictures. It never takes input. The compositor says where a drawing's window
// went (`yuos-agent-canvas` events) and drops everything once this layer closes.
Scope {
    id: root

    // Never over a permission or password dialog.
    property bool paused: false
    property bool expiring: false

    function draw(things: var): string {
        for (const { drawing, mark } of things) {
            const [x, y, width, height] = mark.area;
            const [winX, winY, winWidth, winHeight] = mark.window;
            const card = drawing.shape === "text" || drawing.shape === "image";
            const seconds = drawing.seconds ?? (card ? 0 : 20);
            if (drawing.name)
                erase(drawing.name);
            drawings.append({
                mark: mark.mark,
                name: drawing.name ?? "",
                shape: drawing.shape,
                body: plain(drawing.text ?? ""),
                picture: drawing.image ? "file://" + drawing.image.split("/").map(encodeURIComponent).join("/") : "",
                ink: drawing.color ?? "",
                paper: drawing.background ?? "",
                textSize: drawing.size ?? 14,
                place: width ? "" : drawing.place ?? "center",
                until: seconds ? Date.now() + seconds * 1000 : 0,
                output: mark.output,
                shown: mark.shown,
                leaving: false,
                aboutX: x,
                aboutY: y,
                aboutWidth: width,
                aboutHeight: height,
                winX,
                winY,
                winWidth,
                winHeight,
                movedX: 0,
                movedY: 0
            });
        }
        refresh();
        return "ok";
    }

    function erase(name: string): string {
        for (let i = 0; i < drawings.count; ++i) {
            if (!name || drawings.get(i).name === name)
                drawings.set(i, { leaving: true, until: Date.now() + 260 });
        }
        refresh();
        return "ok";
    }

    // Markdown without HTML or images, which could load something from outside.
    function plain(text: string): string {
        return text.replace(/</g, "<\u200b").replace(/!\[/g, "[");
    }

    function refresh(): void {
        const now = Date.now();
        let waiting = false;
        for (let i = drawings.count - 1; i >= 0; --i) {
            const { until, leaving } = drawings.get(i);
            if (until && until <= now) {
                if (leaving) {
                    drawings.remove(i);
                    continue;
                }
                drawings.set(i, { leaving: true, until: now + 260 });
            }
            waiting = waiting || until > 0;
        }
        expiring = waiting;
    }

    function handleEvent(data: string): void {
        const [kind, id, output, x, y] = data.split(",");
        if (kind === "clear") {
            erase("");
            return;
        }
        for (let i = 0; i < drawings.count; ++i) {
            const drawing = drawings.get(i);
            if (drawing.mark !== Number(id))
                continue;
            if (kind === "at")
                drawings.set(i, { output, shown: true, movedX: Number(x) - drawing.aboutX, movedY: Number(y) - drawing.aboutY });
            else if (kind === "hide")
                drawings.setProperty(i, "shown", false);
            else if (kind === "gone")
                drawings.set(i, { leaving: true, until: Date.now() + 260 });
        }
        refresh();
    }

    ListModel {
        id: drawings
    }

    Timer {
        interval: 200
        repeat: true
        running: root.expiring
        onTriggered: root.refresh()
    }

    IpcHandler {
        function draw(json: string): string {
            return root.draw(JSON.parse(json).drawings);
        }

        function erase(json: string): string {
            return root.erase(JSON.parse(json).name ?? "");
        }

        function clear(): string {
            if (!drawings.count)
                return "empty";
            root.erase("");
            return "cleared";
        }

        target: "agentCanvas"
    }

    Variants {
        model: drawings.count > 0 ? Screens.screens : []

        StyledWindow {
            id: overlay

            required property ShellScreen modelData

            // Puts every card next to what it is about, on free space where there is some.
            function arrange(): void {
                const taken = [];
                const items = [];
                for (let i = 0; i < repeater.count; ++i) {
                    const item = repeater.itemAt(i) as Drawing;
                    if (!item || !item.here)
                        continue;
                    items.push(item);
                    if (item.aboutWidth)
                        taken.push({ x: item.aboutX, y: item.aboutY, width: item.aboutWidth, height: item.aboutHeight });
                }
                for (const item of items) {
                    if (!item.cardWidth)
                        continue;
                    const spot = spotFor(item, taken);
                    item.cardX = spot.x;
                    item.cardY = spot.y;
                    taken.push({ x: spot.x, y: spot.y, width: item.cardWidth, height: item.cardHeight });
                }
            }

            function spotFor(item: Drawing, taken: var): var {
                const w = item.cardWidth;
                const h = item.cardHeight;
                const edge = 12;
                const top = 48;
                const meets = (a, b) => a.x < b.x + b.width + 8 && b.x < a.x + a.width + 8 && a.y < b.y + b.height + 8 && b.y < a.y + a.height + 8;
                const bounded = (value, low, high) => Math.max(low, Math.min(value, Math.max(low, high)));
                // The nearest free height at this side; none when the card does not fit.
                const slide = (x, y) => {
                    if (x < edge || x + w > width - edge)
                        return null;
                    const start = bounded(y, top, height - h - edge);
                    for (let step = 0; step < height; step += 8) {
                        for (const at of [start + step, start - step]) {
                            const box = { x, y: at, width: w, height: h };
                            if (at >= top && at + h <= height - edge && !taken.some(other => meets(box, other)))
                                return box;
                        }
                    }
                    return null;
                };
                if (item.place) {
                    const x = item.place.includes("left") ? 24 : item.place.includes("right") ? width - w - 24 : (width - w) / 2;
                    const y = item.place.includes("top") ? 60 : item.place.includes("bottom") ? height - h - 96 : (height - h) / 2;
                    return slide(x, y) ?? { x: bounded(x, edge, width - w - edge), y: bounded(y, top, height - h - edge) };
                }
                const a = { x: item.aboutX, y: item.aboutY, width: item.aboutWidth, height: item.aboutHeight };
                const win = item.winWidth ? { x: item.winX, y: item.winY, width: item.winWidth, height: item.winHeight } : a;
                const gap = item.shape === "arrow" ? 72 : 20;
                const centered = a.x + (a.width - w) / 2;
                const beside = item.card ? [
                    slide(win.x + win.width + gap, a.y), slide(win.x - w - gap, a.y),
                    slide(a.x + a.width + gap, a.y), slide(a.x - w - gap, a.y),
                    slide(a.x, a.y + a.height + gap), slide(a.x, a.y - h - gap)
                ] : [
                    slide(centered, a.y + a.height + gap), slide(centered, a.y - h - gap),
                    slide(a.x + a.width + gap, a.y + (a.height - h) / 2), slide(a.x - w - gap, a.y + (a.height - h) / 2)
                ];
                // Covering the window costs as much as being this much farther away.
                const cost = box => Math.max(0, box.x - a.x - a.width, a.x - box.x - w) + Math.max(0, box.y - a.y - a.height, a.y - box.y - h)
                    + Math.abs(box.y - a.y) / 4 + (item.card && meets(box, win) ? 220 : 0);
                const free = beside.filter(box => box).sort((one, two) => cost(one) - cost(two));
                return free[0] ?? { x: bounded(a.x + a.width + gap, edge, width - w - edge), y: bounded(a.y, top, height - h - edge) };
            }

            screen: modelData
            name: "yuos-agent-canvas"
            anchors {
                top: true
                bottom: true
                left: true
                right: true
            }
            WlrLayershell.layer: WlrLayer.Overlay
            WlrLayershell.exclusionMode: ExclusionMode.Ignore
            exclusiveZone: 0
            WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

            mask: Region {}

            onWidthChanged: Qt.callLater(arrange)
            onHeightChanged: Qt.callLater(arrange)

            Repeater {
                id: repeater

                model: drawings
                onCountChanged: Qt.callLater(overlay.arrange)

                Drawing {
                    screenName: overlay.modelData.name
                    paused: root.paused
                    onArrange: Qt.callLater(overlay.arrange)
                }
            }
        }
    }

    component Drawing: Item {
        id: drawing

        required property string shape
        required property string body
        required property string picture
        required property string ink
        required property string paper
        required property int textSize
        required property string place
        required property string output
        required property bool shown
        required property bool leaving
        required property real aboutX
        required property real aboutY
        required property real aboutWidth
        required property real aboutHeight
        required property real winX
        required property real winY
        required property real winWidth
        required property real winHeight
        required property real movedX
        required property real movedY

        property string screenName: ""
        property bool paused: false
        property real cardX: 0
        property real cardY: 0
        property bool ready: false

        readonly property bool here: output === screenName
        readonly property bool card: shape === "text" || shape === "image"
        readonly property real cardWidth: note.active ? note.width : 0
        readonly property real cardHeight: note.active ? note.height : 0
        readonly property color stroke: ink && !card ? ink : Quiet.accent
        // The card's side of what it is about.
        readonly property bool toRight: cardX >= aboutX + aboutWidth
        readonly property bool toLeft: cardX + cardWidth <= aboutX
        readonly property bool below: !toRight && !toLeft && cardY >= aboutY + aboutHeight
        // How much of an outline or arrow is drawn yet.
        property real drawn: 0

        signal arrange

        x: movedX
        y: movedY
        width: parent?.width ?? 0
        height: parent?.height ?? 0
        visible: here && opacity > 0
        opacity: ready && shown && !leaving && !paused ? 1 : 0

        onCardWidthChanged: arrange()
        onCardHeightChanged: arrange()
        onHereChanged: arrange()
        Component.onCompleted: {
            ready = true;
            drawn = 1;
        }

        Behavior on opacity {
            NumberAnimation {
                duration: Motion.ms(200)
                easing.type: Easing.OutCubic
            }
        }

        Behavior on drawn {
            NumberAnimation {
                duration: Motion.ms(420)
                easing.type: Easing.InOutCubic
            }
        }

        // One stroke around it, like with a pen; the ends overlap a little.
        Shape {
            visible: drawing.shape === "circle"
            preferredRendererType: Shape.CurveRenderer

            ShapePath {
                strokeColor: drawing.stroke
                strokeWidth: 4
                fillColor: "transparent"
                capStyle: ShapePath.RoundCap
                joinStyle: ShapePath.RoundJoin

                PathPolyline {
                    path: {
                        const points = [];
                        if (drawing.shape !== "circle")
                            return points;
                        const steps = Math.max(1, Math.round(72 * drawing.drawn));
                        for (let i = 0; i <= steps; ++i) {
                            const angle = (-115 + 380 * i / 72) * Math.PI / 180;
                            const round = value => Math.sign(value) * Math.pow(Math.abs(value), 0.62);
                            const reach = 1 + 0.025 * i / 72;
                            points.push(Qt.point(drawing.aboutX + drawing.aboutWidth / 2 + round(Math.cos(angle)) * (drawing.aboutWidth / 2 + 13) * reach,
                                drawing.aboutY + drawing.aboutHeight / 2 + round(Math.sin(angle)) * (drawing.aboutHeight / 2 + 11) * reach));
                        }
                        return points;
                    }
                }
            }
        }

        Rectangle {
            visible: drawing.shape === "box" || drawing.shape === "highlight"
            x: drawing.aboutX - 5
            y: drawing.aboutY - 4
            width: drawing.aboutWidth + 10
            height: drawing.aboutHeight + 8
            radius: 7
            color: drawing.shape === "highlight" ? Qt.alpha(drawing.ink || "#ffd60a", 0.38) : "transparent"
            border.width: drawing.shape === "box" ? 3 : 0
            border.color: drawing.stroke
        }

        Shape {
            visible: drawing.shape === "arrow"
            preferredRendererType: Shape.CurveRenderer

            ShapePath {
                id: arrow

                readonly property bool sideways: drawing.toRight || drawing.toLeft
                readonly property point tip: Qt.point(sideways ? (drawing.toRight ? drawing.aboutX + drawing.aboutWidth + 6 : drawing.aboutX - 6) : drawing.aboutX + drawing.aboutWidth / 2,
                    sideways ? drawing.aboutY + drawing.aboutHeight / 2 : (drawing.below ? drawing.aboutY + drawing.aboutHeight + 6 : drawing.aboutY - 6))
                readonly property point tail: Qt.point(sideways ? (drawing.toRight ? drawing.cardX - 4 : drawing.cardX + drawing.cardWidth + 4) : drawing.cardX + drawing.cardWidth / 2,
                    sideways ? drawing.cardY + drawing.cardHeight / 2 : (drawing.below ? drawing.cardY - 4 : drawing.cardY + drawing.cardHeight + 4))
                readonly property point head: Qt.point(tail.x + (tip.x - tail.x) * drawing.drawn, tail.y + (tip.y - tail.y) * drawing.drawn)
                readonly property real turn: Math.atan2(tip.y - tail.y, tip.x - tail.x)

                strokeColor: drawing.stroke
                strokeWidth: 4
                fillColor: "transparent"
                capStyle: ShapePath.RoundCap
                joinStyle: ShapePath.RoundJoin

                PathPolyline {
                    path: [
                        arrow.tail, arrow.head,
                        Qt.point(arrow.head.x - 15 * Math.cos(arrow.turn - 0.5), arrow.head.y - 15 * Math.sin(arrow.turn - 0.5)),
                        arrow.head,
                        Qt.point(arrow.head.x - 15 * Math.cos(arrow.turn + 0.5), arrow.head.y - 15 * Math.sin(arrow.turn + 0.5))
                    ]
                }
            }
        }

        // Marks the text a card belongs to.
        Rectangle {
            visible: drawing.card && drawing.aboutWidth > 0
            radius: 1.5
            color: drawing.stroke
            opacity: 0.8
            x: drawing.toRight ? drawing.aboutX + drawing.aboutWidth + 5 : drawing.toLeft ? drawing.aboutX - 8 : drawing.aboutX
            y: drawing.toRight || drawing.toLeft ? drawing.aboutY : drawing.below ? drawing.aboutY + drawing.aboutHeight + 4 : drawing.aboutY - 7
            width: drawing.toRight || drawing.toLeft ? 3 : drawing.aboutWidth
            height: drawing.toRight || drawing.toLeft ? drawing.aboutHeight : 3
        }

        Loader {
            id: note

            active: drawing.card || drawing.body !== "" || drawing.shape === "arrow"
            x: drawing.cardX
            y: drawing.cardY
            sourceComponent: drawing.card ? cardView : drawing.body ? labelView : tailView
        }

        Component {
            id: tailView

            Item {
                width: 1
                height: 1
            }
        }

        Component {
            id: labelView

            Rectangle {
                width: label.width + 24
                height: label.height + 12
                radius: Math.min(height / 2, 16)
                color: drawing.stroke

                Text {
                    id: label

                    anchors.centerIn: parent
                    width: Math.min(implicitWidth, 320)
                    text: drawing.body
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                    color: drawing.stroke.hslLightness > 0.65 ? "#1b1b1d" : "#ffffff"
                    font.family: "Inter"
                    font.pixelSize: drawing.textSize
                    font.weight: Font.DemiBold
                }
            }
        }

        Component {
            id: cardView

            Item {
                width: content.width + 32
                height: content.height + 26

                RectangularShadow {
                    anchors.fill: paper
                    radius: paper.radius
                    blur: 32
                    spread: -4
                    offset.y: 10
                    color: Quiet.light ? Qt.alpha("#151517", 0.2) : Qt.rgba(0, 0, 0, 0.55)
                }

                Rectangle {
                    id: paper

                    anchors.fill: parent
                    radius: 14
                    color: drawing.paper || (Quiet.light ? "#fdfdfd" : "#1f1f21")
                    border.width: 1
                    border.color: Quiet.light ? Qt.alpha("#0f2042", 0.14) : Qt.rgba(1, 1, 1, 0.14)
                }

                Column {
                    id: content

                    x: 16
                    y: 13
                    spacing: 10

                    Image {
                        readonly property real ratio: implicitWidth > 0 ? Math.min(1, 480 / implicitWidth, 480 / implicitHeight) : 0

                        visible: drawing.picture !== ""
                        source: drawing.picture
                        asynchronous: true
                        width: implicitWidth * ratio
                        height: implicitHeight * ratio
                        mipmap: true
                    }

                    Text {
                        visible: text !== ""
                        width: Math.min(implicitWidth, Math.max(drawing.body.length > 500 ? 520 : 360, drawing.textSize * 16))
                        text: drawing.body
                        textFormat: Text.MarkdownText
                        wrapMode: Text.Wrap
                        lineHeight: 1.3
                        color: drawing.ink || (Quiet.light ? "#1b1b1d" : "#f1f1f2")
                        linkColor: color
                        font.family: "Inter"
                        font.pixelSize: drawing.textSize
                    }
                }
            }
        }
    }
}
