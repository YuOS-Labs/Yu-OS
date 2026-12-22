pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Basic as Controls
import QtQuick.Layouts
import QtQuick.Window
import Quickshell
import Quickshell.Io
import Quickshell.Services.Greetd

ShellRoot {
    id: root
    // Each account carries its logind session while its desktop is running here.
    property var accounts: []
    property string selected: ""
    property string notice: ""
    property string prompt: ""
    property bool otherAccount: false
    property bool responding: false
    property bool echo: false
    property bool authenticationRejected: false
    property string submitted: ""
    readonly property bool idle: Greetd.state === GreetdState.Inactive
    readonly property var selectedAccount: root.otherAccount ? null
        : root.accounts.find(account => account.username === root.selected) ?? null
    readonly property string username: root.otherAccount ? other.text.trim()
        : root.selectedAccount?.username ?? ""
    readonly property bool picksPerson: !root.otherAccount
        && (root.accounts.length > 1 || root.desktopsOpen)
    readonly property bool asksPassword: root.otherAccount || (root.selectedAccount && !root.selectedAccount.session)
    readonly property bool desktopsOpen: root.accounts.some(account => account.session)

    function focusEntry(): void {
        (otherAccount ? other : asksPassword ? password : people).forceActiveFocus();
    }

    function show(state): void {
        accounts = state.accounts;
        if (!idle)
            return;
        // A name was chosen elsewhere, or this screen opens again: start fresh.
        if (state.select !== null || (!otherAccount && !selectedAccount)) {
            selected = (accounts.find(account => account.username === state.select)
                        ?? accounts.find(account => !account.session))?.username ?? "";
            otherAccount = accounts.length === 0;
            notice = "";
            password.clear();
            focusEntry();
        }
    }

    function choose(account): void {
        if (!idle || handover.running)
            return;
        authenticationRejected = false;
        notice = "";
        password.clear();
        otherAccount = false;
        selected = account.username;
        if (account.session) {
            handover.command = ["/usr/bin/loginctl", "activate", account.session];
            handover.running = true;
        } else {
            password.forceActiveFocus();
        }
    }

    function step(offset: int): void {
        const index = accounts.findIndex(account => account.username === selected) + offset;
        if (idle && index >= 0 && index < accounts.length)
            selected = accounts[index].username;
    }

    function submit(): void {
        if (!signIn.enabled)
            return;
        const running = accounts.find(account => account.username === username && account.session);
        if (running && !responding) {
            choose(running);
            return;
        }
        notice = "";
        authenticationRejected = false;
        const answer = password.text;
        password.clear();
        if (responding) {
            responding = false;
            Greetd.respond(answer);
        } else {
            submitted = answer;
            Greetd.createSession(username);
        }
    }

    function fail(message: string): void {
        submitted = "";
        responding = false;
        prompt = "";
        password.clear();
        notice = message;
        password.forceActiveFocus();
    }

    Component.onCompleted: Quickshell.watchFiles = false

    SystemClock {
        id: clock
        precision: SystemClock.Minutes
    }

    Process {
        running: true
        command: ["/usr/libexec/yuos-oobe", "--accounts", "--watch"]
        stdout: SplitParser {
            onRead: line => root.show(JSON.parse(line))
        }
    }

    // That desktop is locked and asks for its owner's password itself.
    Process {
        id: handover
        onExited: exitCode => {
            if (exitCode !== 0)
                root.fail(qsTr("That desktop couldn't be opened. Try again."));
            else if (Quickshell.env("YUOS_EXTRA_LOGIN") === "1")
                Qt.quit();
        }
    }

    // logind shuts down when the power button is pressed here. That would end
    // the desktops left open, so sleep instead while there are any.
    Process {
        running: root.desktopsOpen
        command: ["/usr/bin/systemd-inhibit", "--what=handle-power-key", "--who=Yu OS",
                  "--why=Desktops are still open", "/usr/bin/sleep", "infinity"]
    }
    // The press that wakes the computer arrives here too; it must not send it back to sleep.
    Process {
        id: sleep
        command: ["/bin/sh", "-c", `
            unit=systemd-suspend.service
            [ "$(systemctl show -P ActiveState $unit)" != activating ] || exit 0
            woke=$(systemctl show -P InactiveEnterTimestamp $unit)
            [ $(($(date +%s) - $(date +%s -d "\${woke:-@0}"))) -lt 5 ] || exec systemctl suspend
        `]
    }

    Connections {
        target: Greetd
        function onAuthMessage(message, error, responseRequired, echoResponse) {
            if (!responseRequired) {
                root.notice = message;
            } else if (!echoResponse && root.submitted !== "") {
                const answer = root.submitted;
                root.submitted = "";
                Greetd.respond(answer);
            } else {
                root.submitted = "";
                root.echo = echoResponse;
                root.prompt = message;
                root.responding = true;
                password.forceActiveFocus();
            }
        }
        function onAuthFailure(message) {
            root.authenticationRejected = true;
            root.fail(qsTr("Sign-in was not accepted. Check your password and try again."));
        }
        function onError(message) {
            // greetd may also reject cancellation after closing a failed PAM attempt.
            if (!root.authenticationRejected)
                root.fail(qsTr("The sign-in service couldn't complete the request. Try again."));
        }
        function onReadyToLaunch() {
            root.submitted = "";
            root.notice = qsTr("Opening your desktop…");
            Greetd.launch(["/usr/bin/systemd-cat", "--identifier=yuos-desktop",
                           "/usr/local/bin/yuos-display-session", "--desktop"], ["XDG_SESSION_TYPE=wayland"]);
        }
    }

    Controls.ApplicationWindow {
        id: window
        title: "Yu OS"
        visibility: Window.FullScreen
        flags: Qt.FramelessWindowHint
        color: "#f3f5f7"
        onClosing: event => event.accepted = false

        Shortcut {
            sequence: "Power Off"
            enabled: root.desktopsOpen
            onActivated: sleep.running = true
        }

        Image {
            anchors.fill: parent
            source: "file:///usr/share/backgrounds/yuos/yuos-default.jpg"
            fillMode: Image.PreserveAspectCrop
            sourceSize.width: Math.min(3200, Math.max(1280, Math.ceil(width * Screen.devicePixelRatio)))
            asynchronous: true
        }
        Item {
            id: scene
            readonly property real fit: Math.min(1, Math.max(1, window.width) / 384,
                                                    Math.max(1, window.height) / 440)
            width: window.width / fit
            height: window.height / fit
            scale: fit
            transformOrigin: Item.TopLeft

            Column {
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.top: parent.top
                anchors.topMargin: Math.round(Math.min(112, scene.height * 0.09))
                spacing: -1

                Caption {
                    anchors.horizontalCenter: parent.horizontalCenter
                    height: 24
                    text: Qt.formatDate(clock.date, "dddd, MMMM d")
                    font.pixelSize: 20
                    font.weight: Font.DemiBold
                    verticalAlignment: Text.AlignVCenter
                }
                Caption {
                    anchors.horizontalCenter: parent.horizontalCenter
                    height: font.pixelSize
                    text: Qt.formatTime(clock.date, "hh:mm")
                    font.pixelSize: Math.round(Math.min(108, scene.height * 0.135))
                    font.weight: Font.DemiBold
                    font.letterSpacing: -3
                    verticalAlignment: Text.AlignVCenter
                }
            }

            ListView {
                id: people
                visible: root.picksPerson
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.bottom: access.top
                anchors.bottomMargin: 8
                width: Math.min(contentWidth, scene.width - 48)
                height: 98
                spacing: 8
                orientation: ListView.Horizontal
                boundsBehavior: Flickable.StopAtBounds
                clip: contentWidth > width
                activeFocusOnTab: true
                model: root.accounts
                currentIndex: root.accounts.findIndex(account => account.username === root.selected)
                onCurrentIndexChanged: positionViewAtIndex(currentIndex, ListView.Contain)
                Keys.onLeftPressed: root.step(-1)
                Keys.onRightPressed: root.step(1)
                Keys.onDownPressed: root.focusEntry()
                Keys.onReturnPressed: root.selectedAccount && root.choose(root.selectedAccount)
                Keys.onEnterPressed: root.selectedAccount && root.choose(root.selectedAccount)
                Keys.onSpacePressed: root.selectedAccount && root.choose(root.selectedAccount)
                delegate: Person {}
            }

            ColumnLayout {
                id: access
                anchors.horizontalCenter: parent.horizontalCenter
                anchors.bottom: parent.bottom
                anchors.bottomMargin: Math.max(footer.implicitHeight + 16,
                                                Math.min(106, Math.max(64, Math.round(scene.height * 0.1))))
                width: 280
                spacing: 8

                AccountAvatar {
                    visible: !root.picksPerson
                    Layout.alignment: Qt.AlignHCenter
                    avatarId: root.selectedAccount?.avatar ?? ""
                }
                Caption {
                    visible: !root.picksPerson
                    Layout.alignment: Qt.AlignHCenter
                    Layout.fillWidth: true
                    Layout.preferredHeight: 32
                    text: root.otherAccount
                        ? (root.accounts.length ? qsTr("Other account") : qsTr("Sign in"))
                        : root.selectedAccount?.name ?? ""
                    font.pixelSize: 18
                    font.weight: Font.DemiBold
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                    elide: Text.ElideRight
                }
                LoginField {
                    id: other
                    visible: root.otherAccount
                    enabled: root.idle
                    Layout.fillWidth: true
                    placeholderText: qsTr("Username")
                    onAccepted: password.forceActiveFocus()
                }
                Caption {
                    visible: root.responding && root.prompt !== ""
                    Layout.fillWidth: true
                    text: root.prompt
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                }
                Item {
                    Layout.fillWidth: true
                    implicitHeight: 44
                    opacity: root.asksPassword ? 1 : 0

                    LoginField {
                        id: password
                        anchors.fill: parent
                        enabled: root.asksPassword && (root.idle || root.responding)
                        rejected: root.authenticationRejected && text === ""
                        rightPadding: signIn.width + 2
                        placeholderText: root.responding && root.echo ? qsTr("Response") : qsTr("Password")
                        echoMode: root.responding && root.echo ? TextInput.Normal : TextInput.Password
                        inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText
                        onAccepted: root.submit()
                        Keys.onUpPressed: people.forceActiveFocus()
                    }
                    Controls.Button {
                        id: signIn
                        anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter
                        width: 44
                        height: width
                        enabled: Greetd.available && root.username !== "" && password.text !== ""
                            && (root.idle || root.responding)
                        Accessible.name: qsTr("Sign in")
                        onClicked: root.submit()
                        background: Item {
                            Rectangle {
                                anchors.centerIn: parent
                                width: 34
                                height: width
                                radius: width / 2
                                color: !signIn.enabled ? "#24ffffff"
                                    : signIn.down ? "#c5d6e8" : signIn.hovered ? "#ffffff" : "#edf5ff"
                                border.color: signIn.visualFocus ? "#80bbff" : "transparent"
                            }
                        }
                        contentItem: Caption {
                            text: "\u2192"
                            font.pixelSize: 21
                            color: signIn.enabled ? "#172431" : "#b8c5d3"
                            horizontalAlignment: Text.AlignHCenter
                            verticalAlignment: Text.AlignVCenter
                        }
                    }
                }
            }

            Column {
                id: footer
                anchors.top: access.bottom
                anchors.topMargin: 6
                anchors.horizontalCenter: access.horizontalCenter
                width: access.width
                spacing: 2

                Caption {
                    visible: root.notice !== ""
                    width: parent.width
                    wrapMode: Text.Wrap
                    horizontalAlignment: Text.AlignHCenter
                    color: root.authenticationRejected ? "#962620" : "#3e5366"
                    text: root.notice
                }
                Controls.Button {
                    id: switchAccount
                    visible: root.accounts.length > 0
                    enabled: root.idle
                    anchors.horizontalCenter: parent.horizontalCenter
                    flat: true
                    implicitHeight: 26
                    text: root.otherAccount ? qsTr("Choose an account") : qsTr("Other account")
                    contentItem: Caption {
                        text: switchAccount.text
                        color: switchAccount.hovered ? "#182634" : "#3e5366"
                        font.underline: switchAccount.hovered || switchAccount.visualFocus
                        horizontalAlignment: Text.AlignHCenter
                        verticalAlignment: Text.AlignVCenter
                    }
                    onClicked: {
                        root.authenticationRejected = false;
                        root.notice = "";
                        password.clear();
                        root.otherAccount = !root.otherAccount;
                        root.focusEntry();
                    }
                }
            }
        }
    }

    component Person: Controls.AbstractButton {
        id: person
        required property var modelData
        readonly property bool current: root.selected === modelData.username
        width: 112
        height: 98
        focusPolicy: Qt.NoFocus
        Accessible.name: modelData.session ? qsTr("%1, signed in").arg(modelData.name) : modelData.name
        onClicked: root.choose(modelData)

        AccountAvatar {
            id: face
            anchors.horizontalCenter: parent.horizontalCenter
            y: 4
            avatarId: person.modelData.avatar

            Rectangle {
                anchors.centerIn: parent
                width: parent.width + 8
                height: width
                radius: width / 2
                color: "transparent"
                border.width: 2
                border.color: !person.current ? (person.hovered ? "#66182634" : "transparent")
                    : people.activeFocus ? "#28579e" : "#99182634"
            }
            Rectangle {
                visible: !!person.modelData.session
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                anchors.margins: -3
                width: 22
                height: width
                radius: width / 2
                color: "#28579e"
                border.width: 2
                border.color: "#f3f5f7"

                SetupIcon {
                    anchors.centerIn: parent
                    width: 13
                    height: width
                    name: "check"
                    ink: "white"
                }
            }
        }
        Caption {
            anchors.top: face.bottom
            anchors.topMargin: 8
            width: parent.width
            text: person.modelData.name
            font.pixelSize: 16
            font.weight: person.current ? Font.DemiBold : Font.Normal
            horizontalAlignment: Text.AlignHCenter
            elide: Text.ElideRight
        }
    }

    component Caption: Text {
        color: "#182634"
        font.family: "Inter"
        font.pixelSize: 14
        textFormat: Text.PlainText
    }

    component LoginField: Controls.TextField {
        id: field
        property bool rejected: false
        implicitHeight: 44
        maximumLength: 256
        leftPadding: 17
        rightPadding: 17
        color: "#f4f8ff"
        placeholderTextColor: "#d7e3ef"
        font.family: "Inter"
        font.pixelSize: 15
        Accessible.name: placeholderText
        background: Rectangle {
            color: "#c4151c26"
            radius: height / 2
            border.color: field.rejected ? "#ffc4c0" : field.activeFocus ? "#b3ffffff" : "#55ffffff"
        }
    }
}
