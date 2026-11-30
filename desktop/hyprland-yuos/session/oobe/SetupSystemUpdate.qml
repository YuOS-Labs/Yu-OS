import QtQuick

Column {
    id: updates
    required property string driverPhase
    required property string softwarePhase
    required property bool unavailable
    property bool timedOut: false
    property bool zh: false
    required property bool canConnect
    required property bool canRetry
    required property bool reduceMotion
    signal connectRequested
    signal retryRequested
    spacing: 12

    readonly property bool requiredDriver: driverPhase.startsWith("required-")
    readonly property bool driverError: unavailable || requiredDriver || ["offline", "failed"].includes(driverPhase)

    SetupGroup {
        width: parent.width
        height: status.implicitHeight
        SetupRow {
            id: status
            objectName: "updateStatus"
            width: parent.width
            interactive: false
            strong: true
            minHeight: 64
            inset: 48
            text: {
                if (updates.driverPhase === "ready")
                    return updates.zh ? "必需驱动已就绪" : qsTr("Required drivers ready");
                if (updates.driverPhase === "installing")
                    return updates.zh ? "正在安装启动桌面所需的驱动…" : qsTr("Installing required drivers…");
                if (updates.driverPhase === "required-offline" || updates.driverPhase === "offline")
                    return updates.zh ? "请连接网络以安装必需驱动" : qsTr("Connect to the internet to install required drivers");
                return updates.zh ? "未能安装必需驱动" : qsTr("Couldn't install required drivers");
            }
            symbol: {
                if (updates.driverPhase === "ready")
                    return "check";
                if (updates.driverPhase === "installing" && !updates.unavailable)
                    return "spinner";
                return "alert";
            }
            symbolInk: symbol === "alert" ? "#c0321f" : symbol === "spinner" ? "#005cfe" : "#0d7a53"
            spinning: symbol === "spinner" && !updates.reduceMotion
        }
    }

    SetupHint {
        width: parent.width
        error: updates.driverError
        text: {
            if (updates.driverPhase === "ready")
                return "";
            if (updates.driverPhase === "required-offline" || updates.driverPhase === "offline")
                return updates.zh
                    ? "请先连接互联网以安装启动桌面所需的驱动。"
                    : qsTr("Connect to the internet to install the drivers needed to start the desktop.");
            if (updates.driverError)
                return updates.zh
                    ? "驱动安装超时或未完成，请检查网络连接后重试。"
                    : qsTr("Driver installation timed out or failed. Check your connection and try again.");
            return "";
        }
    }

    Flow {
        width: parent.width
        spacing: 8
        visible: connectButton.visible || retryButton.visible
        SetupButton {
            id: connectButton
            visible: updates.canConnect
            text: qsTr("Connect to internet")
            onClicked: updates.connectRequested()
        }
        SetupButton {
            id: retryButton
            visible: updates.canRetry
            text: qsTr("Try again")
            onClicked: updates.retryRequested()
        }
    }
}
