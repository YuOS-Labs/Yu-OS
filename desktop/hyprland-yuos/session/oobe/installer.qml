pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Basic as Controls
import QtQuick.Layouts
import QtQuick.Window
import Quickshell
import Quickshell.Io

ShellRoot {
    id: installer

    property bool zh: (Quickshell.env("LANG") ?? "").startsWith("zh")
    property string step: "select"
    property var disks: []
    property string selectedDisk: ""
    property real progress: 0
    property string phaseKey: "partitioning"
    property string errorMessage: ""
    property bool scanning: false

    readonly property var phaseLabels: ({
        partitioning: zh ? "正在分区与格式化磁盘…" : "Partitioning and formatting disk…",
        unpacking: zh ? "正在解压 Yu OS 系统镜像…" : "Unpacking Yu OS system image…",
        bootloader: zh ? "正在配置硬件驱动与引导程序…" : "Configuring drivers and bootloader…",
        cleanup: zh ? "正在收尾并同步磁盘…" : "Finalizing installation…"
    })

    function send(action: string, payload: var): void {
        backend.write(JSON.stringify(Object.assign({ action: action }, payload ?? {})) + "\n");
    }

    function refreshDisks(): void {
        scanning = true;
        errorMessage = "";
        send("scan", {});
    }

    function startInstall(): void {
        if (!selectedDisk || step !== "select")
            return;
        errorMessage = "";
        progress = 0.04;
        phaseKey = "partitioning";
        step = "installing";
        send("install", { disk: selectedDisk });
    }

    function receive(msg: var): void {
        if (msg.disks !== undefined) {
            scanning = false;
            disks = msg.disks;
            if (!disks.some(d => d.path === selectedDisk))
                selectedDisk = disks[0]?.path ?? "";
        }
        if (msg.phase)
            phaseKey = msg.phase;
        if (typeof msg.progress === "number")
            progress = Math.max(0, Math.min(1, msg.progress));
        if (msg.error) {
            errorMessage = msg.error;
            step = "select";
        }
        if (msg.finished) {
            progress = 1;
            step = "done";
        }
    }

    Component.onCompleted: {
        Quickshell.watchFiles = false;
    }

    Process {
        id: backend
        running: true
        stdinEnabled: true
        command: ["/usr/libexec/yuos-installer", "--backend"]
        stdout: SplitParser {
            onRead: line => {
                try {
                    installer.receive(JSON.parse(line));
                } catch (_e) {}
            }
        }
        onStarted: installer.refreshDisks()
    }

    Controls.ApplicationWindow {
        id: window
        title: "Yu OS Installer"
        flags: Qt.FramelessWindowHint
        visibility: Window.FullScreen
        width: Screen.width || 1280
        height: Screen.height || 800
        color: "#101624"

        GlassBackdrop {
            id: backdrop
            anchors.fill: parent
        }

        GlassCard {
            id: card
            anchors.centerIn: parent
            width: Math.min(640, parent.width - 48)
            height: Math.min(480, parent.height - 48)
            wallpaper: backdrop.wallpaper
            tint: "#cc121826"
            radius: 26

            ColumnLayout {
                anchors.fill: parent
                anchors.margins: 32
                spacing: 22

                RowLayout {
                    Layout.fillWidth: true
                    spacing: 14

                    BrandMark {
                        implicitWidth: 40
                        implicitHeight: 40
                    }

                    Text {
                        Layout.fillWidth: true
                        text: installer.step === "done"
                            ? (installer.zh ? "Yu OS 已就绪" : "Yu OS is Ready")
                            : (installer.zh ? "安装 Yu OS" : "Install Yu OS")
                        color: "#f4f7fc"
                        font.family: "Inter Display"
                        font.pixelSize: 24
                        font.weight: Font.DemiBold
                        font.letterSpacing: -0.5
                    }

                    Rectangle {
                        implicitWidth: langText.implicitWidth + 24
                        implicitHeight: 32
                        radius: 16
                        color: langMouse.pressed ? "#38ffffff" : (langMouse.containsMouse ? "#28ffffff" : "#1affffff")
                        border.width: 1
                        border.color: "#38ffffff"

                        Text {
                            id: langText
                            anchors.centerIn: parent
                            text: installer.zh ? "EN" : "中文"
                            color: "#eef2f7"
                            font.family: "Inter"
                            font.pixelSize: 13
                            font.weight: Font.Medium
                        }

                        MouseArea {
                            id: langMouse
                            anchors.fill: parent
                            hoverEnabled: true
                            onClicked: installer.zh = !installer.zh
                        }
                    }
                }

                ColumnLayout {
                    visible: installer.step === "select"
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    spacing: 12

                    ListView {
                        id: diskList
                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        clip: true
                        spacing: 10
                        boundsBehavior: Flickable.StopAtBounds
                        model: installer.disks

                        delegate: Rectangle {
                            id: diskRow
                            required property var modelData
                            readonly property bool chosen: installer.selectedDisk === modelData.path

                            width: diskList.width
                            height: 68
                            radius: 14
                            color: chosen ? "#33005cfe" : (rowMouse.containsMouse ? "#24ffffff" : "#14ffffff")
                            border.width: chosen ? 2 : 1
                            border.color: chosen ? "#005cfe" : "#2effffff"

                            Behavior on color { ColorAnimation { duration: 140 } }

                            RowLayout {
                                anchors.fill: parent
                                anchors.leftMargin: 18
                                anchors.rightMargin: 18
                                spacing: 14

                                Rectangle {
                                    width: 38
                                    height: 38
                                    radius: 10
                                    color: diskRow.chosen ? "#005cfe" : "#22ffffff"

                                    SetupIcon {
                                        anchors.centerIn: parent
                                        width: 18
                                        height: 18
                                        name: diskRow.chosen ? "check" : "copy"
                                        ink: "#ffffff"
                                    }
                                }

                                ColumnLayout {
                                    Layout.fillWidth: true
                                    spacing: 3

                                    RowLayout {
                                        spacing: 8
                                        Text {
                                            text: diskRow.modelData.model || (installer.zh ? "物理磁盘" : "System Disk")
                                            color: "#f4f7fc"
                                            font.family: "Inter"
                                            font.pixelSize: 15
                                            font.weight: Font.DemiBold
                                            elide: Text.ElideRight
                                        }
                                        Rectangle {
                                            implicitWidth: badgeLabel.implicitWidth + 12
                                            implicitHeight: 20
                                            radius: 6
                                            color: "#26ffffff"
                                            Text {
                                                id: badgeLabel
                                                anchors.centerIn: parent
                                                text: diskRow.modelData.badge || "SSD"
                                                color: "#c8d4e6"
                                                font.family: "Inter"
                                                font.pixelSize: 11
                                                font.weight: Font.DemiBold
                                            }
                                        }
                                    }

                                    Text {
                                        text: diskRow.modelData.path
                                        color: "#98a6bc"
                                        font.family: "JetBrains Mono"
                                        font.pixelSize: 12
                                    }
                                }

                                Text {
                                    text: `${diskRow.modelData.sizeGb} GB`
                                    color: "#f4f7fc"
                                    font.family: "Inter"
                                    font.pixelSize: 16
                                    font.weight: Font.DemiBold
                                }
                            }

                            MouseArea {
                                id: rowMouse
                                anchors.fill: parent
                                hoverEnabled: true
                                onClicked: installer.selectedDisk = diskRow.modelData.path
                            }
                        }

                        Text {
                            anchors.centerIn: parent
                            visible: installer.disks.length === 0
                            text: installer.scanning
                                ? (installer.zh ? "正在检测磁盘…" : "Scanning disks…")
                                : (installer.zh ? "未检测到可用目标磁盘" : "No target disk detected")
                            color: "#98a6bc"
                            font.family: "Inter"
                            font.pixelSize: 15
                        }
                    }

                    Text {
                        visible: installer.errorMessage !== ""
                        Layout.fillWidth: true
                        text: installer.errorMessage
                        color: "#ff6b6b"
                        font.family: "Inter"
                        font.pixelSize: 13
                        wrapMode: Text.WordWrap
                    }

                    RowLayout {
                        Layout.fillWidth: true
                        spacing: 12

                        SetupButton {
                            kind: "secondary"
                            text: installer.zh ? "刷新" : "Refresh"
                            enabled: !installer.scanning
                            onClicked: installer.refreshDisks()
                        }

                        Item { Layout.fillWidth: true }

                        SetupButton {
                            kind: "primary"
                            text: installer.zh ? "安装 Yu OS" : "Install Yu OS"
                            enabled: installer.selectedDisk !== ""
                            onClicked: installer.startInstall()
                        }
                    }
                }

                ColumnLayout {
                    visible: installer.step === "installing"
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    spacing: 20

                    Item { Layout.fillHeight: true }

                    Text {
                        Layout.alignment: Qt.AlignHCenter
                        text: `${Math.round(installer.progress * 100)}%`
                        color: "#f4f7fc"
                        font.family: "Inter Display"
                        font.pixelSize: 44
                        font.weight: Font.DemiBold
                    }

                    Rectangle {
                        Layout.fillWidth: true
                        height: 10
                        radius: 5
                        color: "#24ffffff"
                        clip: true

                        Rectangle {
                            width: Math.max(10, parent.width * installer.progress)
                            height: parent.height
                            radius: 5
                            color: "#005cfe"

                            Behavior on width {
                                NumberAnimation { duration: 240; easing.type: Easing.OutCubic }
                            }
                        }
                    }

                    Text {
                        Layout.alignment: Qt.AlignHCenter
                        text: installer.phaseLabels[installer.phaseKey] ?? ""
                        color: "#b8c4d8"
                        font.family: "Inter"
                        font.pixelSize: 15
                    }

                    Item { Layout.fillHeight: true }
                }

                ColumnLayout {
                    visible: installer.step === "done"
                    Layout.fillWidth: true
                    Layout.fillHeight: true
                    spacing: 20

                    Item { Layout.fillHeight: true }

                    Rectangle {
                        Layout.alignment: Qt.AlignHCenter
                        width: 64
                        height: 64
                        radius: 32
                        color: "#005cfe"

                        SetupIcon {
                            anchors.centerIn: parent
                            width: 30
                            height: 30
                            name: "check"
                            ink: "#ffffff"
                        }
                    }

                    Text {
                        Layout.alignment: Qt.AlignHCenter
                        text: installer.zh ? "安装已完成，拔出 U 盘后重启即可进入系统" : "Remove the USB drive and restart to enter Yu OS"
                        color: "#c8d4e6"
                        font.family: "Inter"
                        font.pixelSize: 15
                    }

                    Item { Layout.fillHeight: true }

                    RowLayout {
                        Layout.fillWidth: true
                        Item { Layout.fillWidth: true }
                        SetupButton {
                            kind: "primary"
                            text: installer.zh ? "立即重启" : "Restart Now"
                            onClicked: installer.send("reboot", {})
                        }
                        Item { Layout.fillWidth: true }
                    }
                }
            }
        }
    }
}
