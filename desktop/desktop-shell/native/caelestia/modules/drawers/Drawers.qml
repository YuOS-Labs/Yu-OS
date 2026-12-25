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
            visible: Quiet.barShowAllDisplays || scope.modelData.name === Quiet.primaryDisplayName
            menuPage: menu.page
            activeWidgetPopupId: menu.opened && menu.widgetAnchored ? (menu.displayedPage === "dockwidgets" ? menu.focusDockWidget : menu.widgetTriggerId) : ""
            genieOverlay: genie
            onMenuRequested: (name, pos) => menu.toggle(name, pos)
            onWidgetPopupRequested: (name, triggerId, pos) => menu.toggleWidgetPopup(name, triggerId, pos)
            onTrayMenuRequested: pos => menu.openTray(pos)
            onPinMenuRequested: (id, x) => menu.openPin(id, x)
            onBarMenuRequested: pos => menu.openBarMenu(pos)
            onDockWidgetMenuRequested: (id, pos) => menu.openDockWidgets(id, pos)
            onLaunched: menu.page = ""
        }

        QuietMenu {
            id: menu

            screen: scope.modelData
            bar: top
            notificationMenu: notificationMenu
        }

        NotificationMenu {
            id: notificationMenu

            screen: scope.modelData
            onSettingsRequested: menu.settings(`notifications/${appName}`)
        }

        UpdatePrompt {
            id: prompt

            screen: scope.modelData
            bar: top
            menu: menu
        }

        NotificationPopup {
            screen: scope.modelData
            bar: top
            menu: menu
            stackOffset: prompt.visible ? prompt.panelHeight + 8 : 0
        }

        ContentWindow {
            id: content

            screen: scope.modelData
            topBar: top
            menu: menu
        }

        IslandWindow {
            screen: scope.modelData
            topBar: top
        }

        GenieOverlay {
            id: genie

            screen: scope.modelData
            topBar: top
        }
    }
}
