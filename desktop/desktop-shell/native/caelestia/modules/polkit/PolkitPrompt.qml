pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import Caelestia.Config
import Caelestia.I18n
import qs.components
import qs.components.containers
import qs.services

Scope {
    id: root

    property var state: ({ active: false })
    readonly property bool active: state?.active === true
    readonly property bool waiting: state?.waiting === true
    property var asked: null
    property int lastFailedCount: 0
    // Typing again after a mistake clears its message.
    property bool retyped: false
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
        "OK": Tr.tr("OK"),
        "Password": Tr.tr("Password"),
        "Incorrect password.": Tr.tr("Incorrect password.")
    })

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
                    if (next.confirmed) {
                        AppLock.open(next.confirmed);
                        return;
                    }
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

    // The request on screen, which stays there while the prompt fades out.
    Binding on asked {
        when: root.active
        restoreMode: Binding.RestoreNone
        value: root.state
    }

    onStateChanged: {
        if (!active)
            return;
        const failed = state.failedCount ?? 0;
        if (failed > lastFailedCount) {
            lastFailedCount = failed;
            retyped = false;
            input.text = "";
            prompt.shake();
        }
        if (!waiting)
            input.forceActiveFocus();
    }

    Prompt {
        id: prompt

        readonly property var users: root.asked?.users ?? []
        readonly property int userAt: users.findIndex(u => u.uid === root.asked?.selectedUid)
        // The desktop asks for an App that is locked.
        readonly property string lockedApp: root.asked?.app === "desktop-shell" ? AppLock.asking : ""
        readonly property string failure: !root.retyped && root.asked?.error ? root.translated(root.asked.error) : ""

        function submit(): void {
            if (root.waiting)
                return;
            if (input.text === "")
                shake();
            else
                root.send({ cmd: "submit", response: input.text });
        }

        name: "yuos-polkit"
        shown: root.active
        cardWidth: 280
        picture: lockedApp ? Quiet.icon(lockedApp)
            : root.asked?.app ? Quiet.appIcon(root.asked.app, root.asked.title)
            : root.iconSourceFor(root.asked?.iconKind ?? "", root.asked?.iconName ?? "")
        badge: "M4.6 7.4 H11.4 V12.6 H4.6 Z M6 7.4 V5.6 A2 2 0 0 1 10 5.6 V7.4"
        title: lockedApp ? Quiet.title(lockedApp) : root.asked?.title ? root.translated(root.asked.title) : Tr.tr("Authentication")
        message: root.translated(root.asked?.subtitle ?? "", root.asked?.subtitleArgs ?? [])
        onShownChanged: {
            input.text = "";
            root.retyped = false;
            input.forceActiveFocus();
        }

        ColumnLayout {
            Layout.fillWidth: true
            spacing: 8

            Rectangle {
                Layout.fillWidth: true
                visible: root.asked?.showUser ?? false
                implicitHeight: 34
                radius: 10
                color: Quiet.field

                Text {
                    anchors.fill: parent
                    anchors.leftMargin: 12
                    anchors.rightMargin: 30
                    text: prompt.users[prompt.userAt]?.display ?? ""
                    textFormat: Text.PlainText
                    color: Quiet.ink
                    font.pixelSize: Math.round(13 * GlobalConfig.appearance.font.scale)
                    verticalAlignment: Text.AlignVCenter
                    elide: Text.ElideRight
                }

                ControlIcon {
                    anchors.right: parent.right
                    anchors.rightMargin: 11
                    anchors.verticalCenter: parent.verticalCenter
                    visible: prompt.users.length > 1
                    size: 12
                    color: Quiet.dim
                    drawing: "M4 6 L8 10 L12 6"
                }

                MouseArea {
                    anchors.fill: parent
                    enabled: prompt.users.length > 1 && !root.waiting
                    onClicked: {
                        input.text = "";
                        root.retyped = false;
                        root.send({ cmd: "select_user", uid: prompt.users[(prompt.userAt + 1) % prompt.users.length].uid });
                    }
                }
            }

            Rectangle {
                Layout.fillWidth: true
                implicitHeight: 34
                radius: 10
                color: Quiet.field
                border.width: 1.5
                border.color: prompt.failure ? "#ff3b30" : input.activeFocus ? Quiet.accent : "transparent"

                Behavior on border.color {
                    ColorAnimation {
                        duration: Motion.ms(110)
                    }
                }

                Text {
                    anchors.fill: input
                    visible: input.text === ""
                    text: root.translated(root.asked?.prompt || "Password")
                    textFormat: Text.PlainText
                    color: Quiet.dim
                    font: input.font
                    verticalAlignment: Text.AlignVCenter
                }

                TextInput {
                    id: input

                    anchors.fill: parent
                    anchors.leftMargin: 12
                    anchors.rightMargin: 12
                    verticalAlignment: TextInput.AlignVCenter
                    readOnly: root.waiting
                    echoMode: root.asked?.echo ? TextInput.Normal : TextInput.Password
                    passwordCharacter: "•"
                    color: Quiet.ink
                    selectionColor: Quiet.accent
                    selectedTextColor: "#ffffff"
                    font.pixelSize: Math.round(13 * GlobalConfig.appearance.font.scale)
                    clip: true
                    onTextEdited: {
                        if (text !== "")
                            root.retyped = true;
                    }
                    Keys.onReturnPressed: prompt.submit()
                    Keys.onEnterPressed: prompt.submit()
                    Keys.onEscapePressed: root.send({ cmd: "cancel" })
                }
            }

            Text {
                Layout.fillWidth: true
                visible: text !== ""
                text: prompt.failure
                textFormat: Text.PlainText
                color: Quiet.light ? "#d92d20" : "#ff6961"
                font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
            }

            PromptButton {
                Layout.topMargin: 6
                label: root.translated(root.asked?.actionVerb || "Unlock")
                primary: true
                enabled: !root.waiting
                onClicked: prompt.submit()
            }
            PromptButton {
                label: Tr.tr("Cancel")
                onClicked: root.send({ cmd: "cancel" })
            }
        }
    }
}
