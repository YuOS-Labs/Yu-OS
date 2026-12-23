pragma Singleton

import Quickshell
import "zh_CN.js" as Chinese

// The language shown now: the system's until setup or the installer picks another.
Singleton {
    property string language: Quickshell.env("LANG") ?? ""
    readonly property bool chinese: language.startsWith("zh")

    function tr(text: string): string {
        return Chinese.tr(language, text);
    }
}
