pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import Quickshell
import Quickshell.Wayland
import Quickshell.Services.Notifications
import qs.components
import qs.components.containers
import qs.services

// New notifications, each on its own card. They pile up under the latest one and fan out
// under the pointer. Throwing one off the edge of the screen dismisses it.
StyledWindow {
    id: root

    required property StyledWindow bar
    required property QuietMenu menu
    property real stackOffset: 0

    readonly property list<NotifData> latest: Notifs.popups
    // Newest first, with the ones still on their way out.
    property list<NotifData> entries
    readonly property bool critical: latest.some(n => n.urgency === NotificationUrgency.Critical && n.remote)
    readonly property bool opened: bar.screen?.name === Quiet.primaryDisplayName && menu.page === ""
        && (critical || !bar.hasFullscreen)
    readonly property bool fromBottom: Quiet.barPosition === "bottom" || Quiet.barVertical
    readonly property int outward: Quiet.barPosition === "left" ? -1 : 1
    // Beside the cards: for their shadow on one side, up to the edge of the screen on the other.
    readonly property int room: 40
    readonly property real edge: ["left", "right"].includes(Quiet.barPosition)
        ? menu.barOffset + menu.gap : menu.capsuleRightMargin
    // Where this window starts in the free area of the screen, which the menus cover.
    readonly property real originX: Quiet.barPosition === "left" ? 0
        : screen.width - (Quiet.barVertical ? bar.exclusiveZone : 0) - width
    readonly property int cardWidth: 360
    readonly property int spacing: 10
    readonly property int peek: 9
    readonly property bool attended: hover.hovered || menu.notificationMenu.shown
    property bool fanned: false

    // Where every card goes, from the one closest to the bar.
    readonly property var places: {
        const out = [];
        let row = 0;
        let edge = 0;
        let front = 0;
        for (let i = 0; i < cards.count; ++i) {
            const card = cards.itemAt(i);
            if (!card || card.leaving) {
                out.push(null);
                continue;
            }
            if (row === 0)
                front = card.natural;
            if (fanned) {
                out.push({ at: edge, tall: card.natural, scale: 1, opacity: 1, row });
                edge += card.natural + spacing;
            } else {
                out.push({ at: row * peek, tall: front, scale: 1 - 0.05 * row, opacity: row < 3 ? 1 : 0, row });
                edge = front + Math.min(row, 2) * peek + spacing;
            }
            ++row;
        }
        out.extent = Math.max(0, edge - spacing);
        return out;
    }

    function drop(notif: NotifData): void {
        entries = entries.filter(n => n !== notif);
    }

    onLatestChanged: {
        const added = latest.filter(n => !entries.includes(n));
        if (added.length > 0)
            entries = [...added, ...entries];
    }
    onOpenedChanged: {
        if (!opened)
            entries = latest;
    }
    onAttendedChanged: {
        if (attended) {
            gather.stop();
            fanned = true;
        } else {
            gather.restart();
        }
    }

    name: "yuos-top-menu"
    visible: opened && entries.length > 0
    anchors {
        top: true
        bottom: true
        left: Quiet.barPosition === "left"
        right: Quiet.barPosition !== "left"
    }
    exclusiveZone: 0
    implicitWidth: cardWidth + room + edge
    WlrLayershell.layer: WlrLayer.Overlay
    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None

    BackgroundEffect.blurRegion: Region {
        regions: {
            const out = [];
            for (let i = 0; i < cards.count; ++i) {
                const card = cards.itemAt(i);
                if (card)
                    out.push(card.behind);
            }
            return out;
        }
    }

    mask: Region {
        item: area
    }

    Connections {
        target: root.menu

        function onPageChanged(): void {
            if (root.menu.page === "notifications" || root.menu.page === "notificationhistory")
                [...Notifs.popups].forEach(n => n.popup = false);
        }
    }

    Binding {
        when: root.attended && root.visible
        target: Notifs
        property: "held"
        value: true
    }

    Timer {
        id: gather

        interval: 160
        onTriggered: root.fanned = false
    }

    Item {
        id: area

        readonly property real inset: (Quiet.barVertical ? 0 : root.menu.barOffset) + root.menu.gap + root.stackOffset

        x: Quiet.barPosition === "left" ? root.edge : root.room
        y: root.fromBottom ? root.height - inset - height : inset
        width: root.cardWidth
        height: root.places.extent

        HoverHandler {
            id: hover
        }

        Repeater {
            id: cards

            model: ScriptModel {
                values: [...root.entries]
            }

            SwipeAway {
                id: card

                required property NotifData modelData
                required property int index
                property bool arrived: false
                readonly property bool expired: !modelData.popup
                readonly property bool leaving: gone || expired
                readonly property var place: root.places[index] ?? null
                property var last: ({ at: 0, tall: natural, scale: 1, opacity: 1, row: 0 })
                readonly property real natural: entry.implicitHeight + 26
                // The card on top of this one, which hides most of it.
                readonly property Item cover: root.places.length > index && index > 0 ? cards.itemAt(index - 1) : null
                readonly property Region behind: Region {
                    readonly property bool shown: glass.opacity > 0.1

                    x: Math.round(area.x + card.offset + card.width * (1 - card.scale) / 2)
                    y: Math.round(area.y + card.y + (root.fromBottom ? 0 : card.height * (1 - card.scale)))
                    width: shown ? Math.round(card.width * card.scale) : 0
                    height: shown ? Math.round(card.height * card.scale) : 0
                    radius: Math.round(glass.radius * card.scale)
                }

                outward: root.outward
                width: root.cardWidth
                height: tall.value
                y: root.fromBottom ? area.height - at.value - height : at.value
                z: -index
                scale: size.value
                transformOrigin: root.fromBottom ? Item.Top : Item.Bottom
                enabled: !leaving && (root.fanned || last.row === 0)

                onPlaceChanged: {
                    if (place)
                        last = place;
                }
                onExpiredChanged: {
                    if (expired)
                        leave();
                }
                onDeparted: {
                    // Thrown away by hand, it is dismissed; otherwise it stays in the drawer.
                    if (modelData.popup)
                        modelData.close();
                    root.drop(modelData);
                }
                Component.onCompleted: {
                    modelData.lock(this);
                    arrived = true;
                }
                Component.onDestruction: modelData?.unlock(this)

                Spring {
                    id: at

                    target: card.last.at
                    stiffness: 340
                    damping: 31
                }

                Spring {
                    id: tall

                    target: card.last.tall
                    stiffness: 340
                    damping: 31
                }

                Spring {
                    id: size

                    target: card.last.scale
                    stiffness: 340
                    damping: 31
                    precision: 0.0005
                }

                Spring {
                    id: enter

                    target: card.arrived ? 1 : 0
                    stiffness: 300
                    damping: 27
                    precision: 0.002
                }

                Glass {
                    id: glass

                    property real shown: card.last.opacity

                    anchors.fill: parent
                    radius: 20
                    lift: 0.6
                    opacity: Math.min(1, enter.value) * shown
                    holeRadius: 20 * (card.cover?.scale ?? 1) / card.scale
                    hole: {
                        const cover = card.cover;
                        if (!cover || cover.leaving)
                            return Qt.rect(0, 0, 0, 0);
                        const wide = cover.width * cover.scale / card.scale;
                        const high = cover.height * cover.scale / card.scale;
                        const edge = root.fromBottom
                            ? (cover.y - card.y) / card.scale
                            : card.height - ((card.y + card.height) - (cover.y + cover.height)) / card.scale - high;
                        return Qt.rect((width - wide) / 2 + (cover.offset - card.offset) / card.scale, edge, wide, high);
                    }
                    transform: [
                        Scale {
                            origin.x: glass.width / 2
                            origin.y: root.fromBottom ? glass.height : 0
                            xScale: 0.9 + 0.1 * enter.value
                            yScale: 0.9 + 0.1 * enter.value
                        },
                        Translate {
                            y: (1 - enter.value) * (root.fromBottom ? 24 : -24)
                        }
                    ]

                    Behavior on shown {
                        NumberAnimation {
                            duration: Motion.ms(180)
                        }
                    }

                    Item {
                        anchors.fill: parent
                        clip: true
                        // Its text appears as it comes out from under the card on top.
                        opacity: {
                            const cover = card.cover;
                            if (!cover || cover.leaving)
                                return 1;
                            const clear = root.fromBottom ? cover.y - card.y - card.height : card.y - cover.y - cover.height;
                            return Math.max(0, Math.min(1, 1 + (clear - root.spacing) / 22));
                        }

                        NotificationEntry {
                            id: entry

                            x: 14
                            y: 13
                            width: parent.width - 28
                            notif: card.modelData
                            onDismissed: card.leave()
                            onOptionsRequested: at => root.menu.notificationMenu.openFor(notif.appName, root.originX + at.x, at.y)
                        }
                    }
                }
            }
        }
    }
}
