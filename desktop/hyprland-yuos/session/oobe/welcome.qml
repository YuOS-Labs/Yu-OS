import QtQuick
import Quickshell
import Quickshell.Wayland

// Keeps the login screen's picture up while the desktop starts.
ShellRoot {
    Component.onCompleted: Quickshell.watchFiles = false

    Variants {
        model: Quickshell.screens

        PanelWindow {
            required property ShellScreen modelData
            screen: modelData
            WlrLayershell.namespace: "yuos-welcome"
            WlrLayershell.layer: WlrLayer.Background
            exclusionMode: ExclusionMode.Ignore
            anchors.top: true
            anchors.bottom: true
            anchors.left: true
            anchors.right: true
            color: "black"

            SignInBackground {
                anchors.fill: parent
                published: `/var/lib/yuos/sign-in/${Quickshell.env("XDG_RUNTIME_DIR").split("/").pop()}`
                immediate: true
            }
        }
    }

    // The Shell's wallpaper covers this long before.
    Timer {
        interval: 30000
        running: true
        onTriggered: Qt.quit()
    }
}
