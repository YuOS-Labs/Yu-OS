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
    property string installMode: "free"
    property bool confirmErase: false
    property real progress: 0
    property string phaseKey: "partitioning"
    property string errorMessage: ""
    property bool scanning: false

    readonly property var currentDiskObj: disks.find(d => d.path === selectedDisk) ?? null
    readonly property bool currentHasFreeSpace: Boolean(currentDiskObj?.hasFreeSpace)
    readonly property real currentFreeSizeGb: Number(currentDiskObj?.freeSizeGb ?? 0)

    readonly property var phaseLabels: ({
        partitioning: zh ? "正在准备分区与文件系统…" : "Preparing partitions and filesystem…",
        unpacking: zh ? "正在解压 Yu OS 系统镜像…" : "Unpacking Yu OS system image…",
        bootloader: zh ? "正在配置硬件驱动与双系统引导…" : "Configuring drivers and bootloader…",
        cleanup: zh ? "正在收尾并同步磁盘…" : "Finalizing installation…"
    })

    function send(action: string, payload: var): void {
        backend.write(JSON.stringify(Object.assign({ action: action }, payload ?? {})) + "\n");
    }

    function selectDisk(path: string): void {
        selectedDisk = path;
        const found = disks.find(d => d.path === path);
        installMode = found?.hasFreeSpace ? "free" : "erase";
        confirmErase = false;
        errorMessage = "";
    }

    function refreshDisks(): void {
        scanning = true;
        errorMessage = "";
        confirmErase = false;
        send("scan", {});
    }

    function requestInstall(): void {
        if (!selectedDisk || step !== "select")
            return;
        if (installMode === "erase" && !confirmErase) {
            confirmErase = true;
            return;
        }
        startInstall();
    }

    function startInstall(): void {
        if (!selectedDisk || step !== "select")
            return;
        confirmErase = false;
        errorMessage = "";
        progress = 0.04;
        phaseKey = "partitioning";
        step = "installing";
        send("install", { disk: selectedDisk, mode: installMode });
    }

    function receive(msg: var): void {
        if (msg.disks !== undefined) {
            scanning = false;
            disks = msg.disks;
            const existing = disks.find(d => d.path === selectedDisk);
            if (!existing) {
                selectDisk(disks[0]?.path ?? "");
            } else if (!existing.hasFreeSpace && installMode === "free") {
                installMode = "erase";
            }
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
            height: Math.min(540, parent.height - 48)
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
                                        Rectangle {
                                            visible: Boolean(diskRow.modelData.hasWindows)
                                            implicitWidth: winBadgeLabel.implicitWidth + 12
                                            implicitHeight: 20
                                            radius: 6
                                            color: "#26005cfe"
                                            Text {
                                                id: winBadgeLabel
                                                anchors.centerIn: parent
                                                text: "Windows"
                                                color: "#9ec5ff"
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
                                onClicked: installer.selectDisk(diskRow.modelData.path)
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

                    RowLayout {
                        visible: installer.currentDiskObj !== null
                        Layout.fillWidth: true
                        spacing: 10

                        Rectangle {
                            visible: installer.currentHasFreeSpace
                            Layout.fillWidth: true
                            height: 44
                            radius: 12
                            readonly property bool active: installer.installMode === "free"
                            color: active ? "#33005cfe" : (freeModeMouse.containsMouse ? "#24ffffff" : "#14ffffff")
                            border.width: active ? 2 : 1
                            border.color: active ? "#005cfe" : "#2effffff"

                            Text {
                                anchors.centerIn: parent
                                text: installer.zh
                                    ? `安装到空闲空间（${installer.currentFreeSizeGb} GB）`
                                    : `Install in free space (${installer.currentFreeSizeGb} GB)`
                                color: "#f4f7fc"
                                font.family: "Inter"
                                font.pixelSize: 14
                                font.weight: parent.active ? Font.DemiBold : Font.Medium
                            }

                            MouseArea {
                                id: freeModeMouse
                                anchors.fill: parent
                                hoverEnabled: true
                                onClicked: {
                                    installer.installMode = "free";
                                    installer.confirmErase = false;
                                }
                            }
                        }

                        Rectangle {
                            Layout.fillWidth: true
                            height: 44
                            radius: 12
                            readonly property bool active: installer.installMode === "erase"
                            color: active ? "#33ff4d4f" : (eraseModeMouse.containsMouse ? "#24ffffff" : "#14ffffff")
                            border.width: active ? 2 : 1
                            border.color: active ? "#ff4d4f" : "#2effffff"

                            Text {
                                anchors.centerIn: parent
                                text: installer.zh ? "抹掉整个磁盘" : "Erase entire disk"
                                color: active ? "#ffd6d6" : "#f4f7fc"
                                font.family: "Inter"
                                font.pixelSize: 14
                                font.weight: active ? Font.DemiBold : Font.Medium
                            }

                            MouseArea {
                                id: eraseModeMouse
                                anchors.fill: parent
                                hoverEnabled: true
                                onClicked: {
                                    installer.installMode = "erase";
                                    installer.confirmErase = true;
                                }
                            }
                        }
                    }

                    Rectangle {
                        visible: installer.confirmErase && installer.installMode === "erase"
                        Layout.fillWidth: true
                        implicitHeight: confirmRow.implicitHeight + 20
                        radius: 12
                        color: "#2eff4d4f"
                        border.width: 1
                        border.color: "#80ff4d4f"

                        RowLayout {
                            id: confirmRow
                            anchors.fill: parent
                            anchors.margins: 10
                            spacing: 12

                            Text {
                                Layout.fillWidth: true
                                text: installer.zh
                                    ? `将删除 ${installer.selectedDisk} 上的所有系统和数据`
                                    : `All systems and data on ${installer.selectedDisk} will be deleted`
                                color: "#ffd6d6"
                                font.family: "Inter"
                                font.pixelSize: 13
                                font.weight: Font.Medium
                                wrapMode: Text.WordWrap
                            }

                            Rectangle {
                                implicitWidth: cancelEraseText.implicitWidth + 20
                                implicitHeight: 32
                                radius: 8
                                color: cancelEraseMouse.containsMouse ? "#28ffffff" : "#18ffffff"

                                Text {
                                    id: cancelEraseText
                                    anchors.centerIn: parent
                                    text: installer.zh ? "取消" : "Cancel"
                                    color: "#eef2f7"
                                    font.family: "Inter"
                                    font.pixelSize: 13
                                    font.weight: Font.Medium
                                }

                                MouseArea {
                                    id: cancelEraseMouse
                                    anchors.fill: parent
                                    hoverEnabled: true
                                    onClicked: {
                                        installer.confirmErase = false;
                                        if (installer.currentHasFreeSpace)
                                            installer.installMode = "free";
                                    }
                                }
                            }

                            Rectangle {
                                implicitWidth: confirmEraseText.implicitWidth + 24
                                implicitHeight: 32
                                radius: 8
                                color: confirmEraseMouse.pressed ? "#cc2b2d" : (confirmEraseMouse.containsMouse ? "#e6393b" : "#ff4d4f")

                                Text {
                                    id: confirmEraseText
                                    anchors.centerIn: parent
                                    text: installer.zh ? "确认抹掉并安装" : "Confirm & Erase"
                                    color: "#ffffff"
                                    font.family: "Inter"
                                    font.pixelSize: 13
                                    font.weight: Font.DemiBold
                                }

                                MouseArea {
                                    id: confirmEraseMouse
                                    anchors.fill: parent
                                    hoverEnabled: true
                                    onClicked: installer.startInstall()
                                }
                            }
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
                            visible: !(installer.confirmErase && installer.installMode === "erase")
                            kind: "primary"
                            text: installer.zh ? "安装 Yu OS" : "Install Yu OS"
                            enabled: installer.selectedDisk !== ""
                            onClicked: installer.requestInstall()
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
