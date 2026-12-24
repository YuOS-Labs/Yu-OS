import QtQuick

// Clear glass: the blurred wallpaper behind this item, with a thin bright rim.
Item {
    id: root

    required property SignInBackground backdrop
    property real radius: height / 2
    property color rim: Qt.alpha("white", backdrop.light ? 0.8 : 0.26)
    // Where this stands on the display.
    readonly property point place: {
        let x = 0, y = 0;
        for (let item = root; item && item !== backdrop.parent; item = item.parent) {
            x += item.x;
            y += item.y;
        }
        return Qt.point(x, y);
    }

    onPlaceChanged: canvas.requestPaint()

    Canvas {
        id: canvas

        readonly property url frost: root.backdrop.frost?.url ?? ""

        anchors.fill: parent
        onFrostChanged: loadImage(frost)
        onImageLoaded: requestPaint()
        onPaint: {
            const ctx = getContext("2d");
            ctx.reset();
            ctx.roundedRect(0, 0, width, height, root.radius, root.radius);
            ctx.clip();
            if (isImageLoaded(frost)) {
                ctx.drawImage(frost, -root.place.x, -root.place.y, root.backdrop.width, root.backdrop.height);
            } else {
                ctx.fillStyle = root.backdrop.light ? "#8cffffff" : "#8c0f1721";
                ctx.fillRect(0, 0, width, height);
            }
            const sheen = ctx.createLinearGradient(0, 0, 0, height);
            sheen.addColorStop(0, Qt.rgba(1, 1, 1, 0.12));
            sheen.addColorStop(1, Qt.rgba(1, 1, 1, 0.02));
            ctx.fillStyle = sheen;
            ctx.fillRect(0, 0, width, height);
        }
    }

    Rectangle {
        anchors.fill: parent
        radius: root.radius
        color: "transparent"
        border.color: root.rim
    }
}
