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
            visible: Quiet.barShowAllDisplays || scope.modelData === Screens.screens[0]
            menuPage: menu.page
            genieOverlay: genie
            onMenuRequested: name => menu.toggle(name)
            onTrayMenuRequested: pos => menu.openTray(pos)
            onPinMenuRequested: (id, x) => menu.openPin(id, x)
            onBarMenuRequested: pos => menu.openBarMenu(pos)
            onDockWidgetMenuRequested: id => menu.openDockWidgets(id)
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
            topBar: top
            menu: menu
        }

        GenieOverlay {
            id: genie

            screen: scope.modelData
            topBar: top
        }
    }
}
