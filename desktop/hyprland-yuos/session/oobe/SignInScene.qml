pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Basic as Controls
import QtQuick.Layouts
import QtQuick.Window
import Quickshell.Services.UPower

// One display of the login or lock screen.
FocusScope {
    id: root

    required property SignIn signIn
    // The keyboard layout, when there is another one to switch to.
    property string inputSource: ""
    // Enlarges everything where the compositor does not scale the display.
    property real density: 1
    // Sizes are laid out at this scale. A transform would leave rough corners.
    readonly property real unit: Math.min(density, Math.max(1, width) / 384, Math.max(1, height) / 440)
    readonly property real pixelRatio: Window.window?.devicePixelRatio ?? 1
    readonly property alias backdrop: background
    readonly property alias light: background.light
    // On a shape filled with the ink.
    readonly property color paper: light ? "white" : "#172431"
    readonly property color ink: light ? "#182634" : "#f4f8ff"
    readonly property color quiet: light ? "#3e5366" : "#d7e3ef"
    readonly property color alarm: light ? "#962620" : "#ffc4c0"
    clip: true

    signal switchInput

    function dp(size: real): real {
        return Math.round(size * unit);
    }

    function focusEntry(): void {
        powerMenu.visible = false;
        (signIn.otherAccount && signIn.otherName === "" ? other
            : signIn.asksPassword ? password : people).focus = true;
    }

    function togglePower(): void {
        if (powerMenu.visible) {
            focusEntry();
        } else {
            signIn.powerError = "";
            powerMenu.currentIndex = -1;
            powerMenu.visible = true;
            powerMenu.focus = true;
        }
    }

    Component.onCompleted: focusEntry()
    Keys.onPressed: event => {
        if (event.key === Qt.Key_F10)
            togglePower();
        else if (powerMenu.visible && event.text !== "")
            focusEntry();
        else
            return;
        event.accepted = true;
    }

    Connections {
        target: root.signIn
        function onEntryRequested() {
            root.focusEntry();
        }
        function onPowerPendingChanged() {
            if (!root.signIn.powerPending && root.signIn.powerError === "")
                root.focusEntry();
        }
    }

    SignInBackground {
        id: background
        anchors.fill: parent
        published: root.signIn.published
        ready: root.signIn.ready
        // The lock covers the desktop with its first frame.
        immediate: root.signIn.locked
        frosted: true
    }

    MouseArea {
        anchors.fill: parent
        onClicked: root.focusEntry()
    }

    Item {
        id: scene
        visible: background.settled
        anchors.fill: parent

        Column {
            id: clock
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.top: parent.top
            anchors.topMargin: Math.min(root.dp(112), Math.round(scene.height * 0.09))
            spacing: root.dp(-1)

            Caption {
                anchors.horizontalCenter: parent.horizontalCenter
                height: root.dp(24)
                text: root.signIn.date
                font.pixelSize: root.dp(20)
                font.weight: Font.DemiBold
                verticalAlignment: Text.AlignVCenter
            }
            Caption {
                anchors.horizontalCenter: parent.horizontalCenter
                height: font.pixelSize
                text: root.signIn.time
                font.pixelSize: Math.min(root.dp(108), Math.round(scene.height * 0.135))
                font.weight: Font.DemiBold
                font.letterSpacing: root.dp(-3)
                verticalAlignment: Text.AlignVCenter
            }
        }

        Row {
            anchors.top: parent.top
            anchors.right: parent.right
            anchors.topMargin: root.dp(20)
            anchors.rightMargin: root.dp(28)
            height: root.dp(22)
            spacing: root.dp(12)

            Controls.AbstractButton {
                visible: root.inputSource !== ""
                height: parent.height
                focusPolicy: Qt.NoFocus
                Accessible.name: root.signIn.tr("Switch keyboard layout")
                onClicked: root.switchInput()
                contentItem: Caption {
                    text: root.inputSource
                    font.weight: Font.DemiBold
                    verticalAlignment: Text.AlignVCenter
                }
            }
            SignInSymbol {
                width: root.dp(22)
                ink: root.ink
                markup: root.signIn.wired ? `<path d="M7 4h10v7H7zM12 11v5M5 20v-4h14v4"/>`
                    : `<g opacity="${root.signIn.connection ? 1 : 0.4}"><circle cx="12" cy="18.6" r=".6"/>`
                        + `<path d="M9.4 15.6a3.9 3.9 0 0 1 5.2 0"/>`
                        + `<path opacity="${root.signIn.signalStrength > 0.33 ? 1 : 0.4}" d="M6.6 12.6a8 8 0 0 1 10.8 0"/>`
                        + `<path opacity="${root.signIn.signalStrength > 0.66 ? 1 : 0.4}" d="M3.6 9.5a12.4 12.4 0 0 1 16.8 0"/></g>`
            }
            Row {
                visible: !!root.signIn.battery
                height: parent.height
                spacing: root.dp(5)

                Caption {
                    height: parent.height
                    text: Math.round((root.signIn.battery?.percentage ?? 0) * 100) + "%"
                    verticalAlignment: Text.AlignVCenter
                }
                SignInSymbol {
                    readonly property real level: root.signIn.battery?.percentage ?? 0
                    readonly property string bolt: "M11.9 3.6 6.9 12.9h3.4l-.8 7.5 5.1-9.3h-3.5z"
                    ink: root.ink
                    width: root.dp(26)
                    markup: `<rect x="1.5" y="6.5" width="18.5" height="11" rx="3"/><path d="M22.6 10.6v2.8"/>`
                        + `<rect x="3.7" y="8.7" width="${(14.1 * level).toFixed(2)}" height="6.6" rx="1.2" stroke="none" fill="${level > 0.1 ? ink : root.alarm}"/>`
                        + (UPower.onBattery ? "" : `<path stroke-width="2.6" stroke="${root.light ? "#f3f5f7" : "#101923"}" fill="${ink}" d="${bolt}"/><path stroke="none" fill="${ink}" d="${bolt}"/>`)
                }
            }
        }

        SignInFeed {
            anchors.horizontalCenter: parent.horizontalCenter
            y: clock.y + clock.height + root.dp(20)
            width: Math.min(root.dp(360), scene.width - root.dp(48))
            height: (people.visible ? people.y : access.y) - y - root.dp(16)
            scene: root
        }

        ListView {
            id: people
            visible: root.signIn.picksPerson
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: access.top
            anchors.bottomMargin: root.dp(8)
            width: Math.min(contentWidth, scene.width - root.dp(48))
            height: root.dp(98)
            spacing: root.dp(8)
            orientation: ListView.Horizontal
            boundsBehavior: Flickable.StopAtBounds
            clip: contentWidth > width
            activeFocusOnTab: true
            model: root.signIn.accounts
            currentIndex: root.signIn.accounts.findIndex(account => account.username === root.signIn.selected)
            onCurrentIndexChanged: positionViewAtIndex(currentIndex, ListView.Contain)
            Keys.onLeftPressed: root.signIn.step(-1)
            Keys.onRightPressed: root.signIn.step(1)
            Keys.onDownPressed: root.focusEntry()
            Keys.onReturnPressed: root.signIn.choose(root.signIn.selectedAccount)
            Keys.onEnterPressed: root.signIn.choose(root.signIn.selectedAccount)
            Keys.onSpacePressed: root.signIn.choose(root.signIn.selectedAccount)
            delegate: Person {}
        }

        ColumnLayout {
            id: access
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom
            anchors.bottomMargin: Math.max(footer.implicitHeight + root.dp(16),
                                            Math.min(root.dp(106), Math.max(root.dp(64), Math.round(scene.height * 0.1))))
            width: root.dp(280)
            spacing: root.dp(8)

            AccountAvatar {
                visible: !root.signIn.picksPerson
                Layout.alignment: Qt.AlignHCenter
                implicitWidth: root.dp(62)
                implicitHeight: implicitWidth
                avatarId: root.signIn.selectedAccount?.avatar ?? ""
            }
            Caption {
                visible: !root.signIn.picksPerson
                Layout.alignment: Qt.AlignHCenter
                Layout.fillWidth: true
                Layout.preferredHeight: root.dp(32)
                text: root.signIn.otherAccount
                    ? (root.signIn.accounts.length ? root.signIn.tr("Other account") : root.signIn.tr("Sign in"))
                    : root.signIn.selectedAccount?.name ?? ""
                font.pixelSize: root.dp(18)
                font.weight: Font.DemiBold
                horizontalAlignment: Text.AlignHCenter
                verticalAlignment: Text.AlignVCenter
                elide: Text.ElideRight
            }
            SignInField {
                id: other
                visible: root.signIn.otherAccount
                readOnly: !root.signIn.canChoose
                Layout.fillWidth: true
                placeholderText: root.signIn.tr("Username")
                text: root.signIn.otherName
                onTextEdited: root.signIn.otherName = text
                onAccepted: password.focus = true
            }
            Caption {
                visible: root.signIn.prompt !== ""
                Layout.fillWidth: true
                text: root.signIn.prompt
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
            }
            Item {
                id: entry
                property real refusal: 1
                Layout.fillWidth: true
                implicitHeight: root.dp(44)
                opacity: root.signIn.asksPassword ? 1 : 0
                // The glass moves as it is, without painting again.
                transform: Translate {
                    x: root.dp(11) * Math.sin(entry.refusal * 6 * Math.PI) * (1 - entry.refusal)
                }

                Connections {
                    target: root.signIn
                    function onRejectedChanged() {
                        if (root.signIn.rejected)
                            shake.restart();
                    }
                }
                NumberAnimation {
                    id: shake
                    target: entry
                    property: "refusal"
                    from: 0
                    to: 1
                    duration: 420
                }
                SignInField {
                    id: password
                    readonly property bool shown: root.signIn.responding && root.signIn.echo
                    anchors.fill: parent
                    enabled: root.signIn.asksPassword
                    readOnly: root.signIn.busy
                    rejected: root.signIn.rejected && text === ""
                    rightPadding: submit.width + root.dp(2)
                    placeholderText: shown ? root.signIn.tr("Response")
                        : root.signIn.fingerprint ? root.signIn.tr("Fingerprint or password") : root.signIn.tr("Password")
                    echoMode: shown ? TextInput.Normal : TextInput.Password
                    inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText
                    text: root.signIn.password
                    onTextEdited: root.signIn.password = text
                    onAccepted: root.signIn.submit()
                    Keys.onUpPressed: people.focus = people.visible
                    // Qt does not report Caps Lock; a letter's case against Shift does.
                    Keys.onPressed: event => {
                        if (event.key === Qt.Key_CapsLock)
                            root.signIn.capsLock = !root.signIn.capsLock;
                        else if (/^[a-z]$/i.test(event.text))
                            root.signIn.capsLock = (event.text === event.text.toUpperCase())
                                !== !!(event.modifiers & Qt.ShiftModifier);
                        event.accepted = false;
                    }
                }
                Controls.Button {
                    id: submit
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    width: root.dp(44)
                    height: width
                    enabled: root.signIn.canSubmit
                    focusPolicy: Qt.TabFocus
                    Accessible.name: root.signIn.locked ? root.signIn.tr("Unlock") : root.signIn.tr("Sign in")
                    onClicked: root.signIn.submit()
                    background: Item {
                        Rectangle {
                            anchors.centerIn: parent
                            width: root.dp(34)
                            height: width
                            radius: width / 2
                            color: Qt.alpha(root.ink, !submit.enabled ? 0.14 : submit.down ? 0.75 : submit.hovered ? 1 : 0.92)
                            border.color: submit.visualFocus ? "#80bbff" : "transparent"
                        }
                    }
                    contentItem: Caption {
                        text: "\u2192"
                        font.pixelSize: root.dp(21)
                        color: submit.enabled ? root.paper : root.quiet
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                    }
                }
            }
        }

        Column {
            id: footer
            anchors.top: access.bottom
            anchors.topMargin: root.dp(6)
            anchors.horizontalCenter: access.horizontalCenter
            width: access.width
            spacing: root.dp(2)

            Caption {
                visible: text !== ""
                width: parent.width
                wrapMode: Text.Wrap
                horizontalAlignment: Text.AlignHCenter
                color: root.signIn.rejected ? root.alarm : root.quiet
                text: root.signIn.notice !== "" ? root.signIn.notice
                    : root.signIn.busy ? root.signIn.tr("Checking password…")
                    : root.signIn.capsLock && root.signIn.asksPassword ? root.signIn.tr("Caps Lock is on.") : ""
            }
            Controls.Button {
                id: switchAccount
                visible: !root.signIn.locked && root.signIn.accounts.length > 0
                enabled: root.signIn.canChoose
                anchors.horizontalCenter: parent.horizontalCenter
                flat: true
                implicitHeight: root.dp(26)
                text: root.signIn.otherAccount ? root.signIn.tr("Choose an account") : root.signIn.tr("Other account")
                background: null
                contentItem: Caption {
                    text: switchAccount.text
                    color: switchAccount.hovered ? root.ink : root.quiet
                    font.underline: switchAccount.hovered || switchAccount.visualFocus
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                }
                onClicked: {
                    root.signIn.password = "";
                    root.signIn.reset(root.signIn.selected, !root.signIn.otherAccount);
                }
            }
        }

        ListView {
            id: powerMenu
            visible: false
            anchors.right: powerButton.right
            anchors.bottom: powerButton.top
            anchors.bottomMargin: root.dp(16)
            anchors.rightMargin: root.dp(6)
            width: root.dp(172)
            height: contentHeight
            interactive: false
            keyNavigationEnabled: true
            keyNavigationWraps: true
            enabled: !root.signIn.powerPending
            opacity: enabled ? 1 : 0.5
            model: root.signIn.powerActions
            Keys.onTabPressed: incrementCurrentIndex()
            Keys.onReturnPressed: currentItem?.clicked()
            Keys.onEnterPressed: currentItem?.clicked()
            delegate: Controls.AbstractButton {
                id: action
                required property var modelData
                required property int index
                width: powerMenu.width
                height: root.dp(40)
                focusPolicy: Qt.NoFocus
                text: modelData.name
                onHoveredChanged: powerMenu.currentIndex = hovered ? index : -1
                onClicked: root.signIn.requestPower(modelData)
                background: Rectangle {
                    radius: root.dp(9)
                    color: powerMenu.currentIndex === action.index ? "#24ffffff" : "transparent"
                }
                contentItem: Item {
                    SignInSymbol {
                        width: root.dp(22)
                        x: root.dp(10)
                        anchors.verticalCenter: parent.verticalCenter
                        name: action.modelData.icon
                    }
                    Caption {
                        x: root.dp(42)
                        anchors.verticalCenter: parent.verticalCenter
                        text: action.text
                        color: "#f4f8ff"
                    }
                }
            }

            Rectangle {
                z: -1
                anchors.fill: parent
                anchors.margins: root.dp(-6)
                radius: root.dp(14)
                color: "#f5151c26"
                border.color: "#55ffffff"
            }
        }
        Rectangle {
            visible: powerMenu.visible && root.signIn.powerError !== ""
            anchors.right: powerButton.right
            anchors.bottom: powerMenu.top
            anchors.bottomMargin: root.dp(16)
            width: Math.min(root.dp(320), scene.width - root.dp(56))
            height: powerNotice.implicitHeight + root.dp(28)
            radius: root.dp(12)
            color: "#f5151c26"

            Caption {
                id: powerNotice
                anchors.fill: parent
                anchors.margins: root.dp(14)
                wrapMode: Text.Wrap
                color: "#ffc4c0"
                text: root.signIn.powerError
            }
        }
        Controls.AbstractButton {
            id: powerButton
            anchors.right: parent.right
            anchors.rightMargin: root.dp(28)
            anchors.bottom: parent.bottom
            anchors.bottomMargin: root.dp(32)
            width: root.dp(34)
            height: width
            focusPolicy: Qt.TabFocus
            Accessible.name: root.signIn.tr("Power")
            onClicked: root.togglePower()
            background: SignInGlass {
                backdrop: background
                rim: powerButton.visualFocus ? "#80bbff" : Qt.alpha(root.ink, powerMenu.visible || powerButton.hovered ? 0.7 : 0.26)
            }
            contentItem: Item {
                SignInSymbol {
                    width: root.dp(20)
                    anchors.centerIn: parent
                    ink: root.ink
                    name: "power"
                }
            }
        }
    }

    component Person: Controls.AbstractButton {
        id: person
        required property var modelData
        readonly property bool current: root.signIn.selected === modelData.username
        width: root.dp(112)
        height: root.dp(98)
        focusPolicy: Qt.NoFocus
        Accessible.name: modelData.session ? root.signIn.tr("%1, signed in").arg(modelData.name) : modelData.name
        onClicked: root.signIn.choose(modelData)

        AccountAvatar {
            id: face
            anchors.horizontalCenter: parent.horizontalCenter
            y: root.dp(4)
            implicitWidth: root.dp(62)
            implicitHeight: implicitWidth
            avatarId: person.modelData.avatar

            Rectangle {
                anchors.centerIn: parent
                width: parent.width + root.dp(8)
                height: width
                radius: width / 2
                color: "transparent"
                border.width: root.dp(2)
                border.color: !person.current ? Qt.alpha(root.ink, person.hovered ? 0.4 : 0)
                    : people.activeFocus ? "#28579e" : Qt.alpha(root.ink, 0.6)
            }
            Rectangle {
                visible: !!person.modelData.session
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                anchors.margins: root.dp(-3)
                width: root.dp(22)
                height: width
                radius: width / 2
                color: "#28579e"
                border.width: root.dp(2)
                border.color: "#f3f5f7"

                SignInSymbol {
                    anchors.centerIn: parent
                    width: root.dp(13)
                    name: "check"
                    ink: "white"
                }
            }
        }
        Caption {
            anchors.top: face.bottom
            anchors.topMargin: root.dp(8)
            width: parent.width
            text: person.modelData.name
            font.pixelSize: root.dp(16)
            font.weight: person.current ? Font.DemiBold : Font.Normal
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideRight
        }
    }

    component Caption: Text {
        color: root.ink
        font.family: "Inter"
        font.pixelSize: root.dp(14)
        textFormat: Text.PlainText
    }

    component SignInField: Controls.TextField {
        id: field
        property bool rejected: false
        implicitHeight: root.dp(44)
        maximumLength: 256
        leftPadding: root.dp(17)
        rightPadding: root.dp(17)
        color: root.ink
        placeholderTextColor: root.quiet
        font.family: "Inter"
        font.pixelSize: root.dp(15)
        Accessible.name: placeholderText
        // A still caret lets the computer idle while the screen waits.
        cursorDelegate: Rectangle {
            visible: field.activeFocus && !field.readOnly
            width: root.dp(1)
            color: field.color
        }
        background: SignInGlass {
            backdrop: background
            rim: field.rejected ? root.alarm : Qt.alpha(root.ink, field.activeFocus ? 0.45 : 0.2)
        }
    }
}
