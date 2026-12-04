pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import Caelestia.Config
import qs.components
import qs.services

Item {
    id: root

    signal triggered(string action)

    property var items: []
    property int submenuIndex: -1
    readonly property color hoverColor: Quiet.light ? Qt.rgba(0, 0, 0, 0.05) : Qt.rgba(1, 1, 1, 0.07)
    readonly property color textColor: Quiet.light ? "#1a1a1a" : "#ffffff"

    width: 256
    height: menuColumn.implicitHeight + 8

    onVisibleChanged: submenuIndex = -1

    RectangularShadow {
        anchors.fill: surface
        radius: surface.radius
        color: Qt.rgba(0, 0, 0, Quiet.light ? 0.18 : 0.45)
        blur: 24
        offset.y: 8
    }

    Rectangle {
        id: surface

        anchors.fill: parent
        radius: 8
        color: Quiet.light ? "#f9f9f9" : "#2c2c2c"
        border.width: 1
        border.color: Quiet.light ? Qt.rgba(0, 0, 0, 0.1) : Qt.rgba(1, 1, 1, 0.08)
    }

    Column {
        id: menuColumn

        x: 4
        y: 4
        width: root.width - 8

        Repeater {
            model: root.items

            delegate: Item {
                id: row

                required property var modelData
                required property int index
                readonly property bool hasSubmenu: Array.isArray(modelData.submenu)
                readonly property bool highlighted: hover.containsMouse || (hasSubmenu && root.submenuIndex === index)

                width: menuColumn.width
                height: modelData.separator ? 9 : 34

                Rectangle {
                    visible: row.modelData.separator === true
                    anchors.verticalCenter: parent.verticalCenter
                    x: -4
                    width: root.width
                    height: 1
                    color: Quiet.light ? Qt.rgba(0, 0, 0, 0.08) : Qt.rgba(1, 1, 1, 0.08)
                }

                Rectangle {
                    visible: !row.modelData.separator
                    anchors.fill: parent
                    anchors.topMargin: 1
                    anchors.bottomMargin: 1
                    radius: 4
                    color: row.highlighted ? root.hoverColor : "transparent"

                    MaterialIcon {
                        x: 12
                        anchors.verticalCenter: parent.verticalCenter
                        text: row.modelData.checked === true ? "check" : (row.modelData.icon ?? "")
                        color: root.textColor
                        fontStyle: Tokens.font.icon.small
                    }

                    Text {
                        x: 44
                        width: parent.width - 80
                        anchors.verticalCenter: parent.verticalCenter
                        text: row.modelData.label ?? ""
                        color: root.textColor
                        font.pixelSize: Math.round(14 * GlobalConfig.appearance.font.scale)
                        elide: Text.ElideRight
                        textFormat: Text.PlainText
                    }

                    MaterialIcon {
                        visible: row.hasSubmenu
                        anchors.right: parent.right
                        anchors.rightMargin: 10
                        anchors.verticalCenter: parent.verticalCenter
                        text: "chevron_right"
                        color: root.textColor
                        fontStyle: Tokens.font.icon.small
                    }

                    MouseArea {
                        id: hover

                        anchors.fill: parent
                        hoverEnabled: true
                        onEntered: root.submenuIndex = row.hasSubmenu ? row.index : -1
                        onClicked: {
                            if (row.hasSubmenu)
                                root.submenuIndex = row.index;
                            else
                                root.triggered(row.modelData.action);
                        }
                    }
                }
            }
        }
    }

    Loader {
        readonly property var entry: root.submenuIndex >= 0 ? root.items[root.submenuIndex] : null
        readonly property bool fitsRight: root.parent ? root.x + root.width * 2 < root.parent.width : true

        active: entry !== null && root.visible
        x: fitsRight ? root.width - 4 : -(item?.width ?? 0) + 4
        y: root.items.slice(0, Math.max(0, root.submenuIndex)).reduce((sum, item) => sum + (item.separator ? 9 : 34), 0)
        source: "ContextMenu.qml"
        onLoaded: {
            item.items = Qt.binding(() => entry?.submenu ?? []);
            item.triggered.connect(action => root.triggered(action));
        }
    }
}
