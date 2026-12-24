import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Services.Pam
import Quickshell.Wayland

ShellRoot {
    id: root

    readonly property string runtime: `/run/user/${shared.lockedUid}`

    function unlock(): void {
        since.setText("0");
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
        onMediaRequested: command => Quickshell.execDetached(["/usr/bin/env",
            `DBUS_SESSION_BUS_ADDRESS=unix:path=${root.runtime}/bus`, "/usr/bin/playerctl", "-p", media.player, command])
        onAlarmAnswered: (time, action) => answer.setText(JSON.stringify({ time, action }))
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
                shared.fail(shared.tr("Password not accepted. Try again."), true);
        }
        onError: shared.fail(shared.tr("The password couldn't be checked. Try again."), false)
    }

    // Like Touch ID, the reader works beside the password field.
    PamContext {
        id: finger
        property double startedAt
        config: "yuos-desktop-lock-fingerprint"
        onActiveChanged: shared.fingerprint = active
        onPamMessage: {
            if (messageIsError && !shared.busy)
                shared.notice = shared.tr("Fingerprint not recognized.");
        }
        onCompleted: result => {
            if (result === PamResult.Success)
                root.unlock();
            else
                shared.notice = shared.tr("Enter your password.");
        }
        // It ends at once without a reader or an enrolled finger, but late when
        // the reader disappeared for a while, as it does during sleep.
        onError: {
            if (Date.now() - startedAt > 5000)
                readerReturn.start();
        }
        function listen(): void {
            startedAt = Date.now();
            start();
        }
    }
    Timer {
        id: readerReturn
        interval: 3000
        onTriggered: finger.listen()
    }

    Process {
        id: handover
        onExited: exitCode => {
            // The next account may need the reader.
            if (exitCode === 0)
                finger.abort();
            shared.reset(shared.accounts.find(account => account.uid === shared.lockedUid)?.username ?? "");
            if (exitCode !== 0)
                shared.fail(shared.tr("That account couldn't be opened. Try again."), false);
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

    // The Shell shows what happened since, and answers with the feed.
    FileView {
        id: since
        path: `${root.runtime}/yuos-lock-since`
        preload: false
        blockWrites: true
        printErrors: false
    }
    FileView {
        id: answer
        path: `${root.runtime}/yuos-lock-action`
        preload: false
        printErrors: false
    }
    FileView {
        path: `${root.runtime}/yuos-lock-feed.json`
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: shared.feed = text() ? JSON.parse(text()) : {}
    }

    InputSource {
        id: input
    }

    WlSessionLock {
        id: lock
        locked: true
        onSecureStateChanged: {
            if (!secure)
                return;
            finger.listen();
            since.setText(`${Date.now()}`);
        }

        WlSessionLockSurface {
            color: "black"

            SignInScene {
                anchors.fill: parent
                focus: true
                signIn: shared
                inputSource: input.layout
                onSwitchInput: input.next()
            }
        }
    }
}
