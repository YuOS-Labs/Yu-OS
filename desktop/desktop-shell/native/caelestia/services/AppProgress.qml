pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Io

// How far an App is with what it is doing, such as a copy or a download, for its Dock icon.
// Apps report it on the session bus with com.canonical.Unity.LauncherEntry.Update, as they do
// for other docks.
Singleton {
    id: root

    // From 0 to 1 by Dock id.
    property var values: ({})

    function read(line: string): void {
        const [uri, details] = JSON.parse(line).payload?.data ?? [];
        if (!uri || !details)
            return;
        const id = Quiet.dockId(`${uri}`.replace(/^application:\/\//, "").replace(/\.desktop$/, ""));
        const next = Object.assign({}, values);
        if (details["progress-visible"]?.data === false)
            delete next[id];
        else if (details.progress)
            next[id] = Math.max(0, Math.min(1, Number(details.progress.data) || 0));
        values = next;
    }

    Process {
        running: true
        command: ["/usr/bin/busctl", "--user", "--json=short", "monitor",
            "--match=type='signal',interface='com.canonical.Unity.LauncherEntry',member='Update'"]
        stdout: SplitParser {
            onRead: line => root.read(line)
        }
    }
}
