import QtQuick
import qs.components
import qs.services

Item {
    id: root

    required property ScreenState screenState

    visible: height > 0
    anchors.topMargin: -5
    implicitWidth: content.implicitWidth
    implicitHeight: content.implicitHeight

    Content {
        id: content

        // Tucks the top under the screen edge; anchored above a bottom bar it would clip.
        anchors.topMargin: Quiet.barPosition === "bottom" ? 0 : -root.anchors.topMargin
        screenState: root.screenState
    }
}
