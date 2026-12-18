import QtQuick
import Quickshell
import Quickshell.Io
import Caelestia
import Caelestia.I18n

// A live upgrade restarts what it can; session parts such as the display session keep
// running the replaced binaries until the user restarts. Remind them once.
Scope {
    id: root

    property bool reminded: false

    Process {
        id: scan

        command: ["/bin/sh", "-c", "find /proc/[0-9]*/exe -maxdepth 0 -user \"$(id -u)\" -lname '* (deleted)' -printf '%l\\n' 2>/dev/null"]
        stdout: StdioCollector {
            onStreamFinished: {
                if (root.reminded || !text.split("\n").some(path => /^\/usr\/(local\/bin|lib\/yuos\/(?!apps\/))/.test(path)))
                    return;
                root.reminded = true;
                Toaster.toast(Tr.tr("Restart to finish the update"), Tr.tr("Parts of Yu OS are still running the previous version."), "restart_alt", Toast.Warning, 30000);
            }
        }
    }

    Timer {
        interval: 60000
        repeat: true
        running: !root.reminded
        onTriggered: scan.running = true
    }
}
