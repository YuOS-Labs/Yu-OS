pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import qs.services

Variants {
    model: Screens.screens

    Scope {
        id: scope

        required property ShellScreen modelData

        TopBar {
            id: top

            screen: scope.modelData
            menuPage: menu.page
            onMenuRequested: name => menu.toggle(name)
            onPinMenuRequested: (id, x) => menu.openPin(id, x)
            onLaunched: menu.page = ""
        }

        QuietMenu {
            id: menu

            screen: scope.modelData
            bar: top
        }

        ContentWindow {
            id: content

            screen: scope.modelData
            topInset: Quiet.barPosition === "top" ? top.implicitHeight : 0
            topBar: top
        }
    }
}
