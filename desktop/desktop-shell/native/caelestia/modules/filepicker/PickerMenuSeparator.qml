import QtQuick
import QtQuick.Controls.Basic
import qs.services

MenuSeparator {
    topPadding: 3
    bottomPadding: 3
    leftPadding: 6
    rightPadding: 6

    contentItem: Rectangle {
        implicitHeight: 1
        color: Quiet.light ? Qt.alpha("#0f2042", 0.09) : Qt.rgba(1, 1, 1, 0.08)
    }
}
