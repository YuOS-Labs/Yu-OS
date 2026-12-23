import QtQuick

Rectangle {
    id: badge

    // A bundled avatar's name, or the path of a personal photo.
    property string avatarId: ""
    implicitWidth: 62
    implicitHeight: 62
    radius: width / 2
    color: "#e7edf4"
    border.color: "#b3ffffff"

    Image {
        id: portrait
        anchors.fill: parent
        source: badge.avatarId.startsWith("/") ? "file://" + badge.avatarId
            : badge.avatarId ? "file:///usr/share/yuos/avatars/" + badge.avatarId + ".png" : ""
        mipmap: true
        fillMode: Image.PreserveAspectFit
    }

    SetupMark {
        anchors.centerIn: parent
        width: Math.round(badge.width * 0.58)
        height: width
        visible: portrait.status !== Image.Ready
    }
}
