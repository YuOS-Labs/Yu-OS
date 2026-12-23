import QtQuick
import QtQuick.Controls.Basic as Controls
import QtQuick.Window
import Quickshell
import Quickshell.Io
import Quickshell.Services.Greetd

ShellRoot {
    id: root

    Component.onCompleted: Quickshell.watchFiles = false

    SignIn {
        id: shared
        available: Greetd.available && (Greetd.state === GreetdState.Inactive || responding)
        onAuthenticate: Greetd.createSession(username)
        onRespond: answer => Greetd.respond(answer)
        // That desktop is locked and asks for its owner's password itself.
        onOpen: account => {
            handover.command = ["/usr/bin/loginctl", "activate", account.session];
            handover.running = true;
        }
    }

    Process {
        id: handover
        onExited: exitCode => {
            if (exitCode !== 0)
                shared.fail(shared.tr("That desktop couldn't be opened. Try again."), false);
            else if (Quickshell.env("YUOS_EXTRA_LOGIN") === "1")
                Qt.quit();
        }
    }

    DisplaySleep {}

    // logind shuts down when the power button is pressed here. That would end
    // the desktops left open, so sleep instead while there are any.
    Process {
        running: shared.desktopsOpen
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
            shared.ask(message, responseRequired, echoResponse);
        }
        function onAuthFailure(message) {
            shared.fail(shared.tr("Password not accepted. Try again."), true);
        }
        function onError(message) {
            // greetd may also reject cancellation after closing a failed PAM attempt.
            if (!shared.rejected)
                shared.fail(shared.tr("The sign-in service couldn't complete the request. Try again."), false);
        }
        function onReadyToLaunch() {
            shared.submitted = "";
            shared.notice = shared.tr("Opening your desktop…");
            Greetd.launch(["/usr/bin/systemd-cat", "--identifier=yuos-desktop",
                           "/usr/local/bin/yuos-display-session", "--desktop"], ["XDG_SESSION_TYPE=wayland"]);
        }
    }

    // Cage spreads this one window across every display.
    Controls.ApplicationWindow {
        title: "Yu OS"
        visibility: Window.FullScreen
        flags: Qt.FramelessWindowHint
        color: "black"
        onClosing: event => event.accepted = false

        Shortcut {
            sequence: "Power Off"
            enabled: shared.desktopsOpen
            onActivated: sleep.running = true
        }

        Repeater {
            model: Quickshell.screens

            SignInScene {
                required property ShellScreen modelData
                required property int index
                readonly property real dotsPerInch: modelData.physicalPixelDensity * 25.4
                x: modelData.x
                y: modelData.y
                width: modelData.width
                height: modelData.height
                focus: index === 0
                density: dotsPerInch > 210 ? 2 : dotsPerInch > 140 ? 1.5 : 1
                signIn: shared
            }
        }
    }
}
