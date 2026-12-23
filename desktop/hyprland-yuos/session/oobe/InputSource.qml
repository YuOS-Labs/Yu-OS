import QtQuick
import Quickshell
import Quickshell.Io

// The keyboard layout in use on a locked desktop, when there is a choice.
Scope {
    id: root

    property string layout: ""
    property string keyboard: ""

    function next(): void {
        Quickshell.execDetached(["/usr/bin/hyprctl", "-i", "0", "switchxkblayout", "all", "next"]);
    }

    function read(keyboards): void {
        const used = keyboards.find(row => row.name === keyboard && row.layout.includes(","))
            ?? keyboards.find(row => row.layout.includes(","));
        layout = used?.layout.split(",")[used.active_layout_index]?.toUpperCase() ?? "";
    }

    Process {
        id: devices
        running: true
        command: ["/usr/bin/hyprctl", "-i", "0", "devices", "-j"]
        stdout: StdioCollector {
            onStreamFinished: root.read(JSON.parse(text).keyboards)
        }
    }

    Process {
        running: root.layout !== ""
        command: ["/usr/bin/hyprctl", "instances", "-j"]
        stdout: StdioCollector {
            onStreamFinished: events.path = `/run/user/${Quickshell.env("YUOS_LOCKED_UID")}/hypr/${JSON.parse(text)[0].instance}/.socket2.sock`
        }
    }
    Socket {
        id: events
        connected: path !== ""
        parser: SplitParser {
            onRead: line => {
                if (!line.startsWith("activelayout>>"))
                    return;
                root.keyboard = line.slice("activelayout>>".length).split(",")[0];
                devices.running = true;
            }
        }
    }
}
