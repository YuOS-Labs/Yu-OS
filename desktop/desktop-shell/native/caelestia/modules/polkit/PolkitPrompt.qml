pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Quickshell.Widgets
import Caelestia.Config
import Caelestia.I18n
import qs.components.containers
import qs.services

Scope {
    id: root

    property var state: ({ active: false })
    readonly property bool active: state?.active === true
    readonly property bool waiting: state?.waiting === true
    property int lastFailedCount: 0
    property string lastCookie: ""

    // The fixed strings polkit_agent.py sends; anything else is already for display.
    readonly property var messages: ({
        "Software Update": Tr.tr("Software Update"),
        "App Store": Tr.tr("App Store"),
        "System Settings": Tr.tr("System Settings"),
        "Privacy & Security": Tr.tr("Privacy & Security"),
        "Terminal": Tr.tr("Terminal"),
        "Files": Tr.tr("Files"),
        "Settings": Tr.tr("Settings"),
        "Text Editor": Tr.tr("Text Editor"),
        "Media Player": Tr.tr("Media Player"),
        "Mail": Tr.tr("Mail"),
        "Calendar": Tr.tr("Calendar"),
        "Office": Tr.tr("Office"),
        "Launcher": Tr.tr("Launcher"),
        "Launchpad": Tr.tr("Launchpad"),
        "Screenshots": Tr.tr("Screenshots"),
        "Workspace": Tr.tr("Workspace"),
        "a command": Tr.tr("a command"),
        "%1 wants to install system updates.": Tr.tr("%1 wants to install system updates."),
        "%1 wants to install software packages.": Tr.tr("%1 wants to install software packages."),
        "%1 wants to install “%2”.": Tr.tr("%1 wants to install “%2”."),
        "%1 wants to install “%2” and %3 more.": Tr.tr("%1 wants to install “%2” and %3 more."),
        "%1 wants to update software packages.": Tr.tr("%1 wants to update software packages."),
        "%1 wants to update “%2”.": Tr.tr("%1 wants to update “%2”."),
        "%1 wants to update “%2” and %3 more.": Tr.tr("%1 wants to update “%2” and %3 more."),
        "%1 wants to remove software packages.": Tr.tr("%1 wants to remove software packages."),
        "%1 wants to remove “%2”.": Tr.tr("%1 wants to remove “%2”."),
        "%1 wants to remove “%2” and %3 more.": Tr.tr("%1 wants to remove “%2” and %3 more."),
        "%1 wants to update this system.": Tr.tr("%1 wants to update this system."),
        "Yu OS wants to apply your permission changes.": Tr.tr("Yu OS wants to apply your permission changes."),
        "%1 wants to run “%2” with administrator privileges.": Tr.tr("%1 wants to run “%2” with administrator privileges."),
        "Administrator authentication is required to make changes.": Tr.tr("Administrator authentication is required to make changes."),
        "Install": Tr.tr("Install"),
        "Update": Tr.tr("Update"),
        "Remove": Tr.tr("Remove"),
        "Allow": Tr.tr("Allow"),
        "Unlock": Tr.tr("Unlock"),
        "Password": Tr.tr("Password"),
        "Incorrect password.": Tr.tr("Incorrect password.")
    })

    readonly property var targetScreen: {
        for (const s of Screens.screens)
            if (Hypr.monitorFor(s)?.focused)
                return s;
        return Screens.screens.find(s => s.name === Quiet.primaryDisplayName) ?? null;
    }

    function translated(text: string, args = []): string {
        return (messages[text] ?? text).replace(/%([1-3])/g, (match, n) => n <= args.length ? translated(args[n - 1]) : match);
    }

    function send(payload: var): void {
        if (agentProc.running)
            agentProc.write(JSON.stringify(payload) + "\n");
    }

    function iconSourceFor(kind: string, iconName: string): url {
        if (kind === "store")
            return Quickshell.shellPath("assets/dock/store.svg");
        if (kind === "files")
            return Quickshell.shellPath("assets/dock/files.svg");
        if (kind === "terminal")
            return Quickshell.shellPath("assets/dock/terminal.svg");
        if (iconName) {
            const resolved = Quickshell.iconPath(iconName, true);
            if (resolved)
                return resolved;
        }
        return Quickshell.shellPath("assets/dock/settings.svg");
    }

    Process {
        id: agentProc

        running: true
        stdinEnabled: true
        command: ["/usr/bin/python3", Quickshell.shellPath("utils/scripts/polkit_agent.py")]
        stdout: SplitParser {
            onRead: line => {
                try {
                    const next = JSON.parse(line);
                    const cookieChanged = (next.cookie ?? "") !== root.lastCookie;
                    if (cookieChanged) {
                        root.lastCookie = next.cookie ?? "";
                        root.lastFailedCount = 0;
                    }
                    root.state = next;
                } catch (e) {
                    console.warn("Polkit state parse error:", e);
                }
            }
        }
        onExited: restartTimer.restart()
    }

    Timer {
        id: restartTimer

        interval: 1500
        onTriggered: {
            if (!agentProc.running)
                agentProc.running = true;
        }
    }

    Variants {
        model: root.active && root.targetScreen ? [root.targetScreen] : []

        StyledWindow {
            id: overlay

            required property ShellScreen modelData

            readonly property bool isLight: Quiet.light
            readonly property real fontScale: GlobalConfig.appearance.font.scale
            readonly property string fontFamily: "Inter"
            readonly property var users: root.state?.users ?? []
            readonly property bool showUser: root.state?.showUser === true
            readonly property int selectedUid: root.state?.selectedUid ?? -1
            readonly property string selectedUserLabel: {
                const found = users.find(u => u.uid === selectedUid);
                return found ? found.display : "";
            }
            readonly property color ink: isLight ? "#1d1d1f" : "#f5f5f7"
            readonly property color dim: isLight ? "#555861" : "#a8aab3"
            readonly property color glassTop: isLight
                ? Qt.rgba(0.980, 0.982, 0.990, 0.86)
                : Qt.rgba(0.205, 0.208, 0.226, 0.86)
            readonly property color glassBottom: isLight
                ? Qt.rgba(0.942, 0.946, 0.958, 0.82)
                : Qt.rgba(0.152, 0.155, 0.170, 0.82)
            readonly property color outerBorder: isLight
                ? Qt.rgba(0, 0, 0, 0.10)
                : Qt.rgba(1, 1, 1, 0.16)
            readonly property color innerRim: isLight
                ? Qt.rgba(1, 1, 1, 0.72)
                : Qt.rgba(1, 1, 1, 0.08)
            readonly property color fieldFill: isLight
                ? Qt.rgba(1, 1, 1, 0.95)
                : Qt.rgba(1, 1, 1, 0.09)
            readonly property color fieldBorder: isLight
                ? Qt.rgba(0, 0, 0, 0.13)
                : Qt.rgba(1, 1, 1, 0.16)

            property bool dirtyAfterError: false
            readonly property string errorText: (!dirtyAfterError && (root.state?.error ?? "") !== "")
                ? root.translated(root.state.error)
                : ""
            readonly property bool showError: errorText !== ""
            property real reveal: 0

            function submit(): void {
                if (root.waiting)
                    return;
                if (input.text === "") {
                    shake.restart();
                    input.forceActiveFocus();
                    return;
                }
                root.send({ cmd: "submit", response: input.text });
            }

            function cancel(): void {
                root.send({ cmd: "cancel" });
            }

            function cycleUser(): void {
                if (users.length <= 1 || root.waiting)
                    return;
                const idx = users.findIndex(u => u.uid === selectedUid);
                const next = users[(idx + 1) % users.length];
                input.text = "";
                dirtyAfterError = false;
                root.send({ cmd: "select_user", uid: next.uid });
            }

            screen: modelData
            name: "yuos-polkit"
            anchors {
                top: true
                bottom: true
                left: true
                right: true
            }
            WlrLayershell.layer: WlrLayer.Overlay
            WlrLayershell.exclusionMode: ExclusionMode.Ignore
            exclusiveZone: 0
            WlrLayershell.keyboardFocus: WlrKeyboardFocus.Exclusive

            BackgroundEffect.blurRegion: Region {
                item: overlay.reveal > 0.05 ? frame : null
                radius: frame.radius
            }

            mask: Region {
                item: card
                radius: frame.radius
            }

            Component.onCompleted: {
                reveal = 1;
                focusTimer.restart();
            }

            Behavior on reveal {
                NumberAnimation {
                    duration: Motion.ms(150)
                    easing.type: Easing.OutCubic
                }
            }

            Timer {
                id: focusTimer

                interval: 30
                onTriggered: input.forceActiveFocus()
            }

            Connections {
                target: root

                function onStateChanged(): void {
                    const failed = root.state?.failedCount ?? 0;
                    if (failed > root.lastFailedCount) {
                        root.lastFailedCount = failed;
                        overlay.dirtyAfterError = false;
                        input.text = "";
                        shake.restart();
                        input.forceActiveFocus();
                    } else if (!root.waiting) {
                        input.forceActiveFocus();
                    }
                }
            }

            Item {
                id: card

                width: Math.round(272 * overlay.fontScale)
                height: content.implicitHeight + 40
                anchors.centerIn: parent
                opacity: overlay.reveal
                scale: 0.96 + 0.04 * overlay.reveal

                SequentialAnimation {
                    id: shake

                    NumberAnimation { target: card; property: "anchors.horizontalCenterOffset"; to: -9; duration: Motion.ms(42); easing.type: Easing.OutQuad }
                    NumberAnimation { target: card; property: "anchors.horizontalCenterOffset"; to: 9; duration: Motion.ms(76); easing.type: Easing.InOutQuad }
                    NumberAnimation { target: card; property: "anchors.horizontalCenterOffset"; to: -6; duration: Motion.ms(68); easing.type: Easing.InOutQuad }
                    NumberAnimation { target: card; property: "anchors.horizontalCenterOffset"; to: 6; duration: Motion.ms(60); easing.type: Easing.InOutQuad }
                    NumberAnimation { target: card; property: "anchors.horizontalCenterOffset"; to: 0; duration: Motion.ms(42); easing.type: Easing.InQuad }
                }

                RectangularShadow {
                    anchors.fill: frame
                    radius: frame.radius
                    blur: 42
                    spread: -2
                    offset: Qt.vector2d(0, 16)
                    color: Qt.rgba(0, 0, 0, overlay.isLight ? 0.18 : 0.52)
                }

                RectangularShadow {
                    anchors.fill: frame
                    radius: frame.radius
                    blur: 8
                    spread: 0
                    offset: Qt.vector2d(0, 2)
                    color: Qt.rgba(0, 0, 0, overlay.isLight ? 0.08 : 0.28)
                }

                ClippingRectangle {
                    id: frame

                    anchors.fill: parent
                    radius: 20
                    color: "transparent"
                    border.width: 1
                    border.color: overlay.outerBorder

                    Rectangle {
                        anchors.fill: parent
                        radius: frame.radius
                        gradient: Gradient {
                            GradientStop { position: 0; color: overlay.glassTop }
                            GradientStop { position: 1; color: overlay.glassBottom }
                        }
                    }

                    Rectangle {
                        anchors.fill: parent
                        anchors.margins: 1
                        radius: frame.radius - 1
                        color: "transparent"
                        border.width: 1
                        border.color: overlay.innerRim
                    }

                    ColumnLayout {
                        id: content

                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.top: parent.top
                        anchors.leftMargin: 20
                        anchors.rightMargin: 20
                        anchors.topMargin: 22
                        spacing: 0

                        Item {
                            Layout.alignment: Qt.AlignHCenter
                            implicitWidth: 56
                            implicitHeight: 56

                            Image {
                                id: appIcon

                                anchors.centerIn: parent
                                width: 52
                                height: 52
                                source: root.iconSourceFor(root.state?.iconKind ?? "", root.state?.iconName ?? "")
                                sourceSize: Qt.size(128, 128)
                                fillMode: Image.PreserveAspectFit
                                smooth: true
                                mipmap: true
                            }

                            Item {
                                width: 21
                                height: 21
                                anchors.right: parent.right
                                anchors.bottom: parent.bottom

                                RectangularShadow {
                                    anchors.fill: lockChip
                                    radius: lockChip.radius
                                    blur: 6
                                    spread: 0
                                    offset: Qt.vector2d(0, 1.5)
                                    color: Qt.rgba(0, 0, 0, 0.28)
                                }

                                Rectangle {
                                    id: lockChip

                                    anchors.fill: parent
                                    radius: 6
                                    border.width: 1
                                    border.color: Qt.rgba(1, 1, 1, 0.28)
                                    gradient: Gradient {
                                        GradientStop { position: 0; color: "#3898FF" }
                                        GradientStop { position: 1; color: "#0062FF" }
                                    }

                                    Image {
                                        anchors.centerIn: parent
                                        width: 12
                                        height: 12
                                        sourceSize: Qt.size(36, 36)
                                        smooth: true
                                        source: "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 24 24' fill='white'><path d='M17 9h-1V7a4 4 0 0 0-8 0v2H7a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-8a2 2 0 0 0-2-2Zm-7-2a2 2 0 1 1 4 0v2h-4V7Z'/></svg>"
                                    }
                                }
                            }
                        }

                        Text {
                            Layout.fillWidth: true
                            Layout.topMargin: 12
                            text: root.state?.title ? root.translated(root.state.title) : Tr.tr("Authentication")
                            color: overlay.ink
                            font.family: overlay.fontFamily
                            font.pixelSize: Math.round(14 * overlay.fontScale)
                            font.weight: Font.DemiBold
                            font.letterSpacing: -0.1
                            horizontalAlignment: Text.AlignHCenter
                            wrapMode: Text.WordWrap
                        }

                        Text {
                            Layout.fillWidth: true
                            Layout.topMargin: 5
                            Layout.leftMargin: 2
                            Layout.rightMargin: 2
                            visible: text !== ""
                            text: root.translated(root.state?.subtitle ?? "", root.state?.subtitleArgs ?? [])
                            color: overlay.dim
                            font.family: overlay.fontFamily
                            font.pixelSize: Math.round(12 * overlay.fontScale)
                            horizontalAlignment: Text.AlignHCenter
                            wrapMode: Text.WordWrap
                            maximumLineCount: 3
                            elide: Text.ElideRight
                            lineHeight: 1.24
                        }

                        Rectangle {
                            Layout.fillWidth: true
                            Layout.topMargin: 14
                            visible: overlay.showUser
                            implicitHeight: 30
                            radius: 7.5
                            color: overlay.fieldFill
                            border.width: 1
                            border.color: overlay.fieldBorder

                            RowLayout {
                                anchors.fill: parent
                                anchors.leftMargin: 10
                                anchors.rightMargin: 8
                                spacing: 6

                                Text {
                                    Layout.fillWidth: true
                                    text: overlay.selectedUserLabel
                                    color: overlay.ink
                                    font.pixelSize: Math.round(12.5 * overlay.fontScale)
                                    elide: Text.ElideRight
                                    verticalAlignment: Text.AlignVCenter
                                }

                                Text {
                                    visible: overlay.users.length > 1
                                    text: "⌄"
                                    color: overlay.dim
                                    font.pixelSize: Math.round(12 * overlay.fontScale)
                                }
                            }

                            MouseArea {
                                anchors.fill: parent
                                cursorShape: Qt.PointingHandCursor
                                onClicked: overlay.cycleUser()
                            }
                        }

                        Item {
                            Layout.fillWidth: true
                            Layout.topMargin: overlay.showUser ? 7 : 15
                            implicitHeight: 30

                            Rectangle {
                                anchors.fill: fieldBox
                                anchors.margins: -3
                                radius: fieldBox.radius + 3
                                color: "transparent"
                                border.width: 3
                                border.color: overlay.showError
                                    ? Qt.alpha("#ff3b30", overlay.isLight ? 0.24 : 0.36)
                                    : (input.activeFocus
                                        ? Qt.alpha("#0066ff", overlay.isLight ? 0.26 : 0.40)
                                        : "transparent")

                                Behavior on border.color {
                                    ColorAnimation { duration: Motion.ms(110) }
                                }
                            }

                            Rectangle {
                                id: fieldBox

                                anchors.fill: parent
                                radius: 7.5
                                color: overlay.fieldFill
                                border.width: 1
                                border.color: overlay.showError
                                    ? "#ff3b30"
                                    : (input.activeFocus ? Qt.alpha("#0066ff", 0.78) : overlay.fieldBorder)

                                Behavior on border.color {
                                    ColorAnimation { duration: Motion.ms(110) }
                                }

                                Text {
                                    anchors.fill: input
                                    verticalAlignment: Text.AlignVCenter
                                    visible: input.text === ""
                                    text: root.translated(root.state?.prompt || "Password")
                                    color: overlay.isLight ? "#989ca6" : "#7c7f87"
                                    font.family: overlay.fontFamily
                                    font.pixelSize: Math.round(12.5 * overlay.fontScale)
                                }

                                TextInput {
                                    id: input

                                    anchors.fill: parent
                                    anchors.leftMargin: 10
                                    anchors.rightMargin: 10
                                    verticalAlignment: TextInput.AlignVCenter
                                    focus: true
                                    readOnly: root.waiting
                                    echoMode: root.state?.echo ? TextInput.Normal : TextInput.Password
                                    passwordCharacter: "•"
                                    color: overlay.ink
                                    selectionColor: "#0066ff"
                                    selectedTextColor: "white"
                                    font.family: overlay.fontFamily
                                    font.pixelSize: Math.round(13 * overlay.fontScale)
                                    clip: true

                                    onTextEdited: {
                                        if (text !== "")
                                            overlay.dirtyAfterError = true;
                                    }
                                    Keys.onReturnPressed: overlay.submit()
                                    Keys.onEnterPressed: overlay.submit()
                                    Keys.onEscapePressed: overlay.cancel()
                                }
                            }
                        }

                        Text {
                            Layout.fillWidth: true
                            Layout.topMargin: 6
                            visible: overlay.showError
                            text: overlay.errorText
                            color: overlay.isLight ? "#d92d20" : "#ff6961"
                            font.family: overlay.fontFamily
                            font.pixelSize: Math.round(11.5 * overlay.fontScale)
                            horizontalAlignment: Text.AlignHCenter
                            wrapMode: Text.WordWrap
                        }

                        ColumnLayout {
                            Layout.fillWidth: true
                            Layout.topMargin: 13
                            spacing: 6

                            Rectangle {
                                id: primaryBtn

                                Layout.fillWidth: true
                                implicitHeight: 30
                                radius: 7.5
                                opacity: root.waiting ? 0.65 : 1.0
                                border.width: 1
                                border.color: Qt.rgba(0, 0, 0, 0.08)
                                gradient: Gradient {
                                    GradientStop {
                                        position: 0
                                        color: primaryArea.pressed ? "#0055E0" : (primaryArea.containsMouse ? "#338FFF" : "#2482FF")
                                    }
                                    GradientStop {
                                        position: 1
                                        color: primaryArea.pressed ? "#0046BD" : (primaryArea.containsMouse ? "#0A6BFF" : "#0062FF")
                                    }
                                }

                                Rectangle {
                                    anchors.fill: parent
                                    anchors.margins: 1
                                    radius: parent.radius - 1
                                    color: "transparent"
                                    border.width: 1
                                    border.color: Qt.rgba(1, 1, 1, 0.22)
                                }

                                Text {
                                    anchors.centerIn: parent
                                    text: root.translated(root.state?.actionVerb || "Unlock")
                                    color: "white"
                                    font.family: overlay.fontFamily
                                    font.pixelSize: Math.round(13 * overlay.fontScale)
                                    font.weight: Font.Medium
                                }

                                MouseArea {
                                    id: primaryArea

                                    anchors.fill: parent
                                    hoverEnabled: true
                                    enabled: !root.waiting
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: overlay.submit()
                                }
                            }

                            Rectangle {
                                id: cancelBtn

                                Layout.fillWidth: true
                                implicitHeight: 30
                                radius: 7.5
                                color: overlay.isLight
                                    ? Qt.rgba(0, 0, 0, cancelArea.pressed ? 0.11 : (cancelArea.containsMouse ? 0.075 : 0.055))
                                    : Qt.rgba(1, 1, 1, cancelArea.pressed ? 0.22 : (cancelArea.containsMouse ? 0.17 : 0.13))
                                border.width: 1
                                border.color: overlay.isLight
                                    ? Qt.rgba(0, 0, 0, 0.07)
                                    : Qt.rgba(1, 1, 1, 0.08)

                                Behavior on color {
                                    ColorAnimation { duration: Motion.ms(90) }
                                }

                                Text {
                                    anchors.centerIn: parent
                                    text: Tr.tr("Cancel")
                                    color: overlay.ink
                                    font.family: overlay.fontFamily
                                    font.pixelSize: Math.round(13 * overlay.fontScale)
                                    font.weight: Font.Normal
                                }

                                MouseArea {
                                    id: cancelArea

                                    anchors.fill: parent
                                    hoverEnabled: true
                                    cursorShape: Qt.PointingHandCursor
                                    onClicked: overlay.cancel()
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
