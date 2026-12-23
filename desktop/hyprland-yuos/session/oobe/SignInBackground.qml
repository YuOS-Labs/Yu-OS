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

    function settle(): void {
        const waiting = published !== "" && chosen.status !== Image.Ready && chosen.status !== Image.Error;
        if (!ready || waiting)
            return;
        light = published === "" || chosen.status === Image.Error;
        settled = true;
    }

    onReadyChanged: settle()
    Component.onCompleted: settle()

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
    Rectangle {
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
