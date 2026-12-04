pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Io
import Caelestia
import Caelestia.I18n
import qs.components

Singleton {
    id: root

    property bool autoArrange: true
    property bool alignToGrid: true
    property var positions: ({})

    readonly property string dataDirectory: Quickshell.env("YUOS_DATA_DIR") || ""

    function position(screenName: string, path: string, index: int, columns: int, cellWidth: real, cellHeight: real): var {
        const saved = positions[screenName]?.[path];
        if (!autoArrange && saved)
            return saved;
        return {
            x: (index % columns) * cellWidth + 24,
            y: Math.floor(index / columns) * cellHeight + 24
        };
    }

    function setPosition(screenName: string, path: string, x: real, y: real): void {
        const updated = Object.assign({}, positions);
        const screenPositions = Object.assign({}, updated[screenName] || {});
        screenPositions[path] = { x, y };
        updated[screenName] = screenPositions;
        positions = updated;
        autoArrange = false;
    }

    function arrange(screenName: string, entries: list<var>, columns: int, cellWidth: real, cellHeight: real): void {
        const updated = Object.assign({}, positions);
        const screenPositions = {};
        for (let i = 0; i < entries.length; ++i) {
            screenPositions[entries[i].path] = {
                x: (i % columns) * cellWidth + 24,
                y: Math.floor(i / columns) * cellHeight + 24
            };
        }
        updated[screenName] = screenPositions;
        positions = updated;
        autoArrange = false;
    }

    FileView {
        id: file

        path: root.dataDirectory ? `${root.dataDirectory}/desktop-layout.json` : ""
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onAdapterUpdated: {
            if (root.dataDirectory)
                writeAdapter();
        }
        onLoadFailed: error => {
            if (root.dataDirectory)
                console.warn("Could not load desktop layout:", error);
        }
        onSaveFailed: error => {
            Toaster.toast(Tr.tr("Desktop layout could not be saved"), error, "error");
        }

        JsonAdapter {
            id: layoutState

            property bool autoArrange: true
            property bool alignToGrid: true
            property var positions: ({})

            onAutoArrangeChanged: root.autoArrange = autoArrange
            onAlignToGridChanged: root.alignToGrid = alignToGrid
            onPositionsChanged: root.positions = positions
        }
    }

    onAutoArrangeChanged: layoutState.autoArrange = autoArrange
    onAlignToGridChanged: layoutState.alignToGrid = alignToGrid
    onPositionsChanged: layoutState.positions = positions
}
