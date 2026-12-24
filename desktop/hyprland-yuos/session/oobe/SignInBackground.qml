import QtQuick

// The picture behind the login and lock screens, and behind a starting desktop.
Item {
    id: root

    // The account's folder from yuos-sign-in-profile, or empty for the Yu OS wallpaper.
    property string published: ""
    property bool ready: true
    property bool immediate: false
    // The Yu OS wallpaper is light; a chosen picture gets a scrim and light text.
    property bool light: true
    // Black until the wallpaper is known, so the wrong one never flashes.
    property bool settled: false
    // The blurred picture that SignInGlass shows, once it is drawn.
    property bool frosted: false
    property var frost: null

    function settle(): void {
        const waiting = published !== "" && chosen.status !== Image.Ready && chosen.status !== Image.Error;
        if (!ready || waiting)
            return;
        light = published === "" || chosen.status === Image.Error;
        settled = true;
    }

    function freeze(): void {
        if (haze.visible && haze.width > 0)
            haze.grabToImage(result => frost = result);
    }

    onReadyChanged: settle()
    Component.onCompleted: settle()

    // These screens draw on the CPU, which has no blur effect: a tiny copy of the
    // picture is stretched instead, under the wallpaper where nobody sees it.
    Item {
        id: haze
        visible: root.frosted && tiny.status === Image.Ready
        width: Math.ceil(root.width / 2)
        height: Math.ceil(root.height / 2)
        onVisibleChanged: Qt.callLater(root.freeze)
        onWidthChanged: Qt.callLater(root.freeze)
        onHeightChanged: Qt.callLater(root.freeze)

        Image {
            id: tiny
            anchors.fill: parent
            source: !root.frosted || !root.settled ? "" : root.light ? "file:///usr/share/backgrounds/yuos/yuos-default.jpg" : chosen.source
            sourceSize.width: 40
            fillMode: Image.PreserveAspectCrop
            autoTransform: true
        }
        // Shifted by half of its pixels, which hides their grid.
        Repeater {
            model: 3

            Image {
                required property int index
                readonly property real step: haze.width / 80
                x: index === 1 ? 0 : step
                y: index === 0 ? 0 : step
                width: haze.width
                height: haze.height
                opacity: 1 / (index + 2)
                source: tiny.source
                sourceSize.width: 40
                fillMode: Image.PreserveAspectCrop
                autoTransform: true
            }
        }
        Scrim {}
        Rectangle {
            anchors.fill: parent
            color: root.light ? "#8cffffff" : "#400f1721"
        }
    }
    Rectangle {
        anchors.fill: parent
        color: "black"
    }
    Wallpaper {
        visible: root.light
        source: !root.settled || !root.light ? "" : "file:///usr/share/backgrounds/yuos/yuos-default.jpg"
    }
    Wallpaper {
        id: chosen
        visible: !root.light
        source: root.published && `file://${root.published}/wallpaper`
        retainWhileLoading: true
        onStatusChanged: root.settle()
    }
    Scrim {}

    component Scrim: Rectangle {
        anchors.fill: parent
        visible: !root.light
        gradient: Gradient {
            GradientStop { position: 0; color: "#ab101923" }
            GradientStop { position: 0.3; color: "#63101923" }
            GradientStop { position: 0.59; color: "#16101923" }
            GradientStop { position: 1; color: "#65101923" }
        }
    }

    component Wallpaper: Image {
        anchors.fill: parent
        fillMode: Image.PreserveAspectCrop
        // Loaded once at up to 4K and scaled only when drawn: scaling to each
        // display while loading is softer and repeats as the size settles.
        sourceSize: Qt.size(3840, 2160)
        autoTransform: true
        asynchronous: !root.immediate
    }
}
