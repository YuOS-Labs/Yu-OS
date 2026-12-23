pragma Singleton

import Quickshell
import Quickshell.Io
import Caelestia
import Caelestia.I18n

Singleton {
    id: root

    // When the lock screen appeared, or 0. It records this itself, whoever asked for it.
    property double since: 0
    readonly property bool locked: since > 0
    readonly property string runtime: Quickshell.env("XDG_RUNTIME_DIR")

    function request(): void {
        if (!effect.running)
            effect.running = true;
    }

    FileView {
        path: `${root.runtime}/yuos-lock-since`
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: root.since = Number(text())
        onLoadFailed: root.since = 0
    }

    Process {
        id: effect

        command: ["/usr/bin/python3", Quickshell.shellPath("utils/scripts/desktop_lock.py")]
        onExited: exitCode => {
            if (exitCode !== 0)
                Toaster.toast(Tr.tr("Lock not confirmed"), Tr.tr("Yu OS did not confirm the screen lock."), "lock");
        }
    }
}
