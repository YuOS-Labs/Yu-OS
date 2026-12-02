import QtQuick

Canvas {
    id: mark
    property color ink: "#1e1e1e"
    property bool working: false
    property real activity: working ? 1 : 0
    property double epoch: 0
    readonly property var bars: [[7.524, 53.369, 30.873, 9.456, 7.049, 900, 0],
        [23.972, 53.369, 39.048, 25.016, 6.657, 700, 250],
        [39.636, 53.369, 49.197, 35.389, 6.266, 1100, 500]]
    onInkChanged: requestPaint()
    onWorkingChanged: {
        if (working)
            epoch = Date.now();
        requestPaint();
    }
    onActivityChanged: requestPaint()
    Behavior on activity { NumberAnimation { duration: mark.working ? 0 : 240; easing.type: Easing.OutCubic } }
    onWidthChanged: requestPaint()
    onHeightChanged: requestPaint()

    Timer {
        repeat: true
        interval: 33
        running: mark.working || mark.activity > 0
        onTriggered: mark.requestPaint()
    }
    onPaint: {
        const c = getContext("2d");
        c.reset();
        const unit = Math.min(width, height) / 64;
        c.translate((width - 64 * unit) / 2, (height - 64 * unit) / 2);
        c.scale(unit, unit);
        c.lineCap = "round";
        c.strokeStyle = ink;
        const elapsed = Date.now() - epoch;
        for (const [x1, y1, x2, y2, lineWidth, period, lead] of bars) {
            const phase = ((elapsed + lead) % period) / period;
            const length = 1 - activity * 0.23 * (1 - Math.cos(2 * Math.PI * phase));
            c.lineWidth = lineWidth;
            c.beginPath();
            c.moveTo(x1, y1);
            c.lineTo(x1 + (x2 - x1) * length, y1 + (y2 - y1) * length);
            c.stroke();
        }
        c.beginPath();
        c.arc(56.084, 54.152, 3.916, 0, 2 * Math.PI);
        c.fillStyle = "#005cfe";
        c.fill();
    }
}
