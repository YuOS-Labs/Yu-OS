pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Caelestia
import Caelestia.I18n

Singleton {
    id: root

    // False while someone else has the screen and this desktop waits, locked.
    property bool onScreen: true
    // Everyone else who can sign in at this screen; empty on a remote desktop.
    property var others: []

    function refresh(): void {
        query.running = true;
    }

    // The OS locks this desktop before anyone else gets the screen. 0 opens the login screen.
    function switchTo(uid: int): void {
        if (handover.running)
            return;
        handover.command = ["/usr/bin/systemctl", "start", `yuos-switch-user@${uid}.service`];
        handover.running = true;
    }

    Component.onCompleted: refresh()

    Process {
        running: true
        command: ["/bin/sh", "-c", `
            session=$(busctl call org.freedesktop.login1 /org/freedesktop/login1 \\
                org.freedesktop.login1.Manager GetSession s auto | cut -d'"' -f2)
            busctl get-property org.freedesktop.login1 "$session" org.freedesktop.login1.Session Active
            exec gdbus monitor --system --dest org.freedesktop.login1 --object-path "$session"
        `]
        stdout: SplitParser {
            onRead: line => {
                const active = /(?:^b |'Active': <)(true|false)/.exec(line);
                if (active)
                    root.onScreen = active[1] === "true";
            }
        }
    }

    Process {
        id: query
        command: ["/usr/libexec/yuos-oobe", "--accounts"]
        stdout: StdioCollector {
            onStreamFinished: {
                const state = JSON.parse(text);
                root.others = state.on_screen ? state.accounts.filter(account => account.uid !== state.uid) : [];
            }
        }
    }

    Process {
        id: handover
        onExited: exitCode => {
            if (exitCode !== 0)
                Toaster.toast(Tr.tr("Couldn't switch user"), Tr.tr("This desktop stays on the screen."), "error");
        }
    }
}
