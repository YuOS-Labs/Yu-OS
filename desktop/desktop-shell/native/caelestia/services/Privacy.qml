pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Io
import Caelestia.I18n

Singleton {
    id: root

    property var micApps: []
    property var cameraApps: []
    property var screenApps: []

    readonly property bool micActive: micApps.length > 0
    readonly property bool cameraActive: cameraApps.length > 0
    readonly property bool screenActive: screenApps.length > 0
    readonly property bool anyActive: micActive || cameraActive || screenActive

    readonly property string summary: {
        const parts = [];
        if (cameraActive)
            parts.push(Tr.tr("Camera: %1").arg(cameraApps.join(", ")));
        if (micActive)
            parts.push(Tr.tr("Microphone: %1").arg(micApps.join(", ")));
        if (screenActive)
            parts.push(Tr.tr("Screen: %1").arg(screenApps.join(", ")));
        return parts.join(" · ");
    }

    function openPrivacySettings(): void {
        openProc.running = false;
        openProc.running = true;
    }

    function parseDump(raw: string): void {
        if (!raw)
            return;
        let nodes;
        try {
            nodes = JSON.parse(raw);
        } catch (err) {
            return;
        }
        if (!Array.isArray(nodes))
            return;
        const mics = [];
        const cams = [];
        const screens = [];
        for (const obj of nodes) {
            if (obj?.type !== "PipeWire:Interface:Node")
                continue;
            const info = obj.info;
            if (!info || info.state !== "running")
                continue;
            const props = info.props ?? {};
            const cls = `${props["media.class"] ?? ""}`;
            const app = `${props["application.name"] || props["node.description"] || props["node.name"] || Tr.tr("App")}`;
            const lower = app.toLowerCase();
            if (cls === "Stream/Input/Audio") {
                if (!mics.includes(app))
                    mics.push(app);
            } else if (cls === "Video/Source" && (lower.includes("portal") || lower.includes("xdph") || lower.includes("screencast"))) {
                if (!screens.includes(app))
                    screens.push(app);
            } else if (cls === "Stream/Input/Video") {
                const name = `${props["media.name"] || ""}`.toLowerCase();
                if (name.includes("screen") || name.includes("desktop") || lower.includes("portal")) {
                    if (!screens.includes(app))
                        screens.push(app);
                } else if (!cams.includes(app)) {
                    cams.push(app);
                }
            }
        }
        micApps = mics;
        cameraApps = cams;
        screenApps = screens;
    }

    Timer {
        interval: 3000
        running: true
        repeat: true
        triggeredOnStart: true
        onTriggered: {
            if (!probe.running)
                probe.running = true;
        }
    }

    Process {
        id: probe

        command: ["/usr/bin/pw-dump", "Node"]
        stdout: StdioCollector {
            onStreamFinished: root.parseDump(text)
        }
    }

    Process {
        id: openProc
        command: ["/usr/libexec/yuos-app-launch", "--", "/usr/lib/yuos/apps/yuos-settings/bin/yuos-settings", "--gui", "privacy"]
    }
}
