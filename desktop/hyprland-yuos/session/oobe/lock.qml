import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Services.Pam
import Quickshell.Wayland

ShellRoot {
    id: root

    function unlock(): void {
        lock.locked = false;
        // A display host from before an update expects 0.
        Qt.exit(Number(Quickshell.env("YUOS_UNLOCKED_STATUS") ?? 0));
    }

    Component.onCompleted: Quickshell.watchFiles = false

    SignIn {
        id: shared
        lockedUid: Number(Quickshell.env("YUOS_LOCKED_UID"))
        onAuthenticate: pam.start()
        onRespond: answer => pam.respond(answer)
        onOpen: account => {
            handover.command = ["/usr/bin/systemctl", "--no-ask-password", "start",
                                `yuos-switch-user@${account.uid}.service`];
            handover.running = true;
        }
    }

    PamContext {
        id: pam
        config: "yuos-desktop-lock"
        onPamMessage: shared.ask(message, responseRequired, responseVisible)
        onCompleted: result => {
            if (result === PamResult.Success)
                root.unlock();
            else
                shared.fail(qsTr("Password not accepted. Try again."), true);
        }
        onError: shared.fail(qsTr("The password couldn't be checked. Try again."), false)
    }

    Process {
        id: handover
        onExited: exitCode => {
            shared.reset(shared.accounts.find(account => account.uid === shared.lockedUid)?.username ?? "");
            if (exitCode !== 0)
                shared.fail(qsTr("That account couldn't be opened. Try again."), false);
        }
    }

    // Descriptor 4 is the display host's private channel: a newline reports the
    // lock, and a byte back unlocks it.
    Process {
        running: lock.secure
        command: ["/bin/sh", "-c", "echo >&4; exec head -c1 <&4"]
        stdout: StdioCollector {
            onStreamFinished: {
                if (text === "U")
                    root.unlock();
            }
        }
    }

    WlSessionLock {
        id: lock
        locked: true

        WlSessionLockSurface {
            color: "black"

            SignInScene {
                anchors.fill: parent
                focus: true
                signIn: shared
            }
        }
    }
}
