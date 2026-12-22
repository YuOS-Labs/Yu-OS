import QtQuick
import Quickshell
import Caelestia.Config
import qs.components
import qs.services
import qs.modules.notifications as Notifications
import qs.modules.osd as Osd
import qs.modules.bar.popouts as BarPopouts

Item {
    id: root

    required property ShellScreen screen
    required property ScreenState screenState
    required property real borderThickness

    readonly property alias osd: osd
    readonly property alias osdWrapper: osdWrapper
    readonly property alias notifications: notifications
    readonly property alias popouts: popoutsWrapper.content
    readonly property alias popoutsWrapper: popoutsWrapper

    anchors.fill: parent
    anchors.margins: borderThickness

    Item {
        id: osdWrapper

        readonly property bool topEdge: Quiet.barPosition === "bottom"

        anchors.horizontalCenter: parent.horizontalCenter
        anchors.bottom: topEdge ? undefined : parent.bottom
        anchors.top: topEdge ? parent.top : undefined
        anchors.bottomMargin: topEdge ? 0 : 28
        anchors.topMargin: topEdge ? 28 : 0

        implicitWidth: osd.implicitWidth
        implicitHeight: osd.implicitHeight

        Osd.Wrapper {
            id: osd

            screen: root.screen
            screenState: root.screenState
            anchors.centerIn: parent
        }
    }

    Notifications.Wrapper {
        id: notifications

        screenState: root.screenState

        // Notifications appear at the bar's end of the right edge, like its popouts.
        anchors.top: Quiet.barPosition === "bottom" ? undefined : parent.top
        anchors.bottom: Quiet.barPosition === "bottom" ? parent.bottom : undefined
        anchors.right: parent.right
    }

    BarPopouts.ClipWrapper {
        id: popoutsWrapper

        screen: root.screen
        borderThickness: root.borderThickness
    }
}
