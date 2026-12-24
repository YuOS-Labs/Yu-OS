pragma Singleton
pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Services.SystemTray

Singleton {
    id: root

    readonly property SystemTrayItem item: SystemTray.items.values.find(
        i => i && i.id.toLowerCase() === "fcitx"
    ) ?? null
    readonly property bool available: item !== null
    readonly property string rawIcon: item ? (item.icon || "").toLowerCase() : ""

    readonly property string label: {
        if (!rawIcon || rawIcon.includes("latin") || rawIcon.includes("keyboard"))
            return "EN";
        if (rawIcon.includes("rime") || rawIcon.includes("pinyin") || rawIcon.includes("wubi") || rawIcon.includes("cangjie"))
            return "中";
        if (rawIcon.includes("mozc") || rawIcon.includes("anthy") || rawIcon.includes("kkc") || rawIcon.includes("skk"))
            return "あ";
        if (rawIcon.includes("hangul"))
            return "한";
        return "EN";
    }
    readonly property bool active: label !== "EN"

    property bool ready: false

    function toggle(): void {
        if (item)
            item.activate();
    }

    // The language that is on when the input method starts is not a change.
    onRawIconChanged: {
        if (rawIcon)
            Qt.callLater(() => ready = true);
    }
    onLabelChanged: {
        if (ready)
            ShellState.osdRequested("im");
    }
    Component.onCompleted: ready = rawIcon !== ""
}
