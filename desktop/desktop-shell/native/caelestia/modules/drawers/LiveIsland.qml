pragma ComponentBehavior: Bound

import QtQuick
import Quickshell
import Quickshell.Services.UPower
import Quickshell.Widgets
import Caelestia
import Caelestia.Config
import Caelestia.State
import Caelestia.I18n
import qs.components
import qs.services

// What the system says in passing: a level that changed, the next track, a message, a file on
// its way. It drops out of the Dock as one piece of glass, takes another shape when something
// else comes up, and goes back.
Item {
    id: root

    required property var bar
    // Where the Dock ends, seen from this window's edge.
    property real dockEdge

    readonly property int tall: Math.round(40 * Math.max(1, GlobalConfig.appearance.font.scale))
    readonly property int reach: 30
    readonly property bool fromBottom: Quiet.barPosition === "bottom"
    readonly property bool focusedScreen: !Hypr.focusedMonitor || Hypr.monitorFor(bar.screen) === Hypr.focusedMonitor
    readonly property var monitor: Brightness.getMonitorForScreen(bar.screen)
    // Files on their way stay in view until they have arrived.
    readonly property var transfer: Quiet.nearbySession?.transfers?.find(t => t.phase === "sending" || t.phase === "accepted") ?? null
    property var announced: null
    readonly property var entry: announced ?? (ShellState.agentWork && focusedScreen ? { kind: "agent" }
        : transfer && !bar.hasFullscreen ? { kind: "transfer" } : null)
    readonly property bool shown: entry !== null
    readonly property bool active: drop.value > 0.001 || shown
    // Which of the two contents shows now; the other one is what it said before.
    property int front: 0
    // The content is changing its own width, so the glass keeps up with it.
    property bool unfolding: false
    // Where the glass comes to rest.
    readonly property rect rest: Qt.rect(Math.round((width - goalWidth) / 2),
        fromBottom ? height - dockEdge - 12 - tall : dockEdge + 12, goalWidth, tall)
    readonly property real goalWidth: slots.count > front ? Math.max(tall, slots.itemAt(front).implicitWidth) : tall
    readonly property alias glass: pill

    function announce(kind: string, details: var, lasting: int): void {
        announced = Object.assign({ kind }, details);
        hide.interval = lasting;
        if (!hover.hovered)
            hide.restart();
    }

    function dismiss(): void {
        hide.stop();
        const toast = announced?.toast;
        announced = null;
        if (toast && !toast.closed)
            toast.close();
    }

    function level(kind: string): void {
        // Control Center has the same sliders.
        if (!focusedScreen || !Config.osd.enabled || bar.menuPage === "control")
            return;
        // Another press at the end of the scale has nothing to change, so the glass gives a little.
        const now = kind === "volume" ? [Audio.volume, Audio.muted] : kind === "mic" ? [Audio.sourceVolume, Audio.sourceMuted]
            : kind === "brightness" ? [monitor?.brightness ?? 0] : [];
        if (kind !== "im" && announced?.kind === kind && !hover.hovered && `${now}` === announced.reading && (now[0] >= 1 || now[0] <= 0.01)) {
            nudge.velocity = now[0] >= 1 ? 420 : -420;
            nudge.running = true;
        }
        announce(kind, { reading: `${now}`, before: seen.language }, kind === "im" ? 1100 : Config.osd.hideDelay);
        seen.language = Ime.label;
    }

    function message(kind: string, title: string, subtitle: string, look: var, lasting: int): void {
        if (kind !== "toast" && (bar.hasFullscreen || !Quiet.barLiveIsland || PersistentState.doNotDisturb))
            return;
        announce(kind, Object.assign({ title, subtitle, tint: Quiet.accentInk, drawing: "", art: "", toast: null }, look), lasting);
    }

    function toastAllowed(toast: Toast): bool {
        const rule = GlobalConfig.utilities.toasts.fullscreen;
        return !bar.hasFullscreen || rule === "all"
            || (rule === "important" && (toast.type === Toast.Warning || toast.type === Toast.Error));
    }

    function drawingFor(icon: string, type: int): string {
        if (icon === "photo_camera")
            return "M2.5 5.2 H5 L6.2 3.4 H9.8 L11 5.2 H13.5 V12.6 H2.5 Z M8 6.8 A2.1 2.1 0 1 0 8 11 A2.1 2.1 0 1 0 8 6.8 Z";
        if (icon.includes("battery"))
            return "M2.2 5 H12.2 V11 H2.2 Z M13.5 6.8 V9.2 M7.2 6.5 V8.5 M7.2 9.6 V9.8";
        if (icon.includes("vpn"))
            return "M8 2 L13 4.2 V7.8 C13 11 10.8 13.1 8 14 C5.2 13.1 3 11 3 7.8 V4.2 Z";
        if (icon === "lock")
            return "M4.2 7.2 H11.8 V13 H4.2 Z M5.5 7.2 V5.2 A2.5 2.5 0 0 1 10.5 5.2 V7.2";
        if (icon === "gamepad")
            return "M3.2 6 H12.8 L13.8 11.5 A1.6 1.6 0 0 1 11.4 12.5 L9.8 10.5 H6.2 L4.6 12.5 A1.6 1.6 0 0 1 2.2 11.5 Z M5.5 7.5 V9.5 M4.5 8.5 H6.5 M10.6 8.2 H10.8 M11.6 9.1 H11.8";
        if (icon.includes("settings"))
            return "M2.5 5 H13.5 M2.5 11 H13.5 M6 3.5 V6.5 M10 9.5 V12.5";
        if (icon === "error" || type === Toast.Error)
            return "M5 5 L11 11 M11 5 L5 11";
        if (icon === "warning" || type === Toast.Warning)
            return "M8 3.6 V9 M8 12 V12.2";
        if (icon === "success" || type === Toast.Success)
            return "M3.6 8.4 L6.6 11.4 L12.4 5";
        return "M8 4 V4.2 M8 7 V12";
    }

    function takeToast(): void {
        const toast = Toaster.toasts[0];
        if (!toast || toast.closed || toast === seen.toast)
            return;
        seen.toast = toast;
        if (!toastAllowed(toast))
            return;
        if (bar.screen?.name === Quiet.primaryDisplayName) {
            if (toast.type === Toast.Error)
                Sounds.play("error");
            else if (toast.type === Toast.Success && toast.icon !== "photo_camera")
                Sounds.play("success");
        }
        const tint = toast.type === Toast.Success ? (Quiet.light ? "#1f8a3c" : "#32d74b")
            : toast.type === Toast.Warning ? (Quiet.light ? "#c67800" : "#ff9f0a")
            : toast.type === Toast.Error ? (Quiet.light ? "#d70015" : "#ff453a") : Quiet.accentInk;
        const lasting = toast.timeout > 0 ? Math.max(2400, Math.min(6000, toast.timeout))
            : toast.type === Toast.Error ? 5200 : toast.type === Toast.Warning ? 4400 : 3200;
        message("toast", toast.title, toast.message, { tint, drawing: drawingFor(toast.icon ?? "", toast.type), toast }, lasting);
    }

    function takeTrack(): void {
        const player = Players.active;
        if (!player?.isPlaying || !player.trackTitle)
            return;
        const track = `${player.trackTitle}\u0000${player.trackArtist || ""}`;
        const first = seen.track === "";
        if (track === seen.track)
            return;
        seen.track = track;
        if (!first)
            message("media", player.trackTitle, player.trackArtist || player.identity || "", { art: Players.getArtUrl(player) }, 3000);
    }

    function takeTransfer(): void {
        for (const done of Quiet.nearbySession?.transfers ?? []) {
            if (seen.transfer !== done.id || !["delivered", "received", "failed", "declined", "interrupted"].includes(done.phase))
                continue;
            seen.transfer = "";
            const good = done.phase === "delivered" || done.phase === "received";
            message("toast", done.peer, Quiet.transferPhaseLabel(done.phase), {
                tint: good ? (Quiet.light ? "#1f8a3c" : "#32d74b") : (Quiet.light ? "#d70015" : "#ff453a"),
                drawing: drawingFor("", good ? Toast.Success : Toast.Error)
            }, 3200);
        }
        if (transfer)
            seen.transfer = transfer.id;
    }

    onEntryChanged: {
        if (!entry)
            return;
        const here = slots.itemAt(front);
        const lives = ["volume", "brightness", "mic", "im", "transfer", "agent"].includes(entry.kind);
        if (drop.value < 0.05 || (lives && here.entry?.kind === entry.kind)) {
            here.entry = entry;
        } else {
            front = 1 - front;
            slots.itemAt(front).entry = entry;
        }
    }

    Component.onCompleted: {
        seen.onBattery = UPower.onBattery;
        seen.language = Ime.label;
        seen.toast = Toaster.toasts[0] ?? null;
        takeTrack();
    }

    // The last of each kind, so that nothing is announced twice.
    QtObject {
        id: seen

        property var toast: null
        property string track
        property string transfer
        property string language
        property bool onBattery
    }

    Timer {
        id: hide

        onTriggered: root.announced = null
    }

    Connections {
        target: Toaster
        function onToastsChanged(): void {
            root.takeToast();
        }
    }

    Connections {
        target: Players
        function onActiveChanged(): void {
            root.takeTrack();
        }
    }

    Connections {
        target: Players.active
        function onTrackTitleChanged(): void {
            root.takeTrack();
        }
        function onIsPlayingChanged(): void {
            root.takeTrack();
        }
    }

    Connections {
        target: Quiet
        function onNearbySessionChanged(): void {
            root.takeTransfer();
        }
    }

    Connections {
        target: UPower
        function onOnBatteryChanged(): void {
            if (UPower.onBattery === seen.onBattery)
                return;
            seen.onBattery = UPower.onBattery;
            if (!UPower.displayDevice.isLaptopBattery)
                return;
            root.message("power", UPower.onBattery ? Tr.tr("On battery") : Tr.tr("Charging"),
                `${Math.round(UPower.displayDevice.percentage * 100)}%`, {
                    tint: UPower.onBattery ? Quiet.ink : Quiet.light ? "#1f8a3c" : "#32d74b",
                    drawing: "M8.2 1.2 L3.4 8.2 H7.2 L5.8 14.8 L11.2 7.4 H7.4 Z"
                }, 2400);
        }
    }

    Connections {
        target: ShellState
        function onOsdRequested(kind: string): void {
            root.level(kind);
        }
        function onAgentReturned(): void {
            if (root.focusedScreen)
                root.announce("toast", { title: Tr.tr("Control returned"), subtitle: "", art: "", toast: null,
                    tint: Quiet.light ? "#1f8a3c" : "#32d74b", drawing: root.drawingFor("success", 0) }, 1600);
        }
    }

    Connections {
        target: Audio
        enabled: Audio.ready
        function onMutedChanged(): void {
            root.level("volume");
        }
        function onVolumeChanged(): void {
            root.level("volume");
        }
        function onSourceMutedChanged(): void {
            root.level("mic");
        }
        function onSourceVolumeChanged(): void {
            root.level("mic");
        }
    }

    Connections {
        target: root.monitor
        enabled: Brightness.ready
        function onBrightnessChanged(): void {
            root.level("brightness");
        }
    }

    // 0 behind the edge of the Dock, 1 at rest.
    Spring {
        id: drop

        // It draws in before it goes back.
        target: root.shown || wide.value > root.tall * 2 ? 1 : 0
        stiffness: root.shown ? 420 : 340
        damping: root.shown ? 31 : 36
        precision: 0.002
    }

    Spring {
        id: wide

        target: root.shown && drop.value > 0.55 ? root.goalWidth : root.tall
        stiffness: 380
        damping: 31
        animated: !root.unfolding
    }

    Spring {
        id: nudge

        stiffness: 420
        damping: 20
    }

    Item {
        // It comes out from behind the Dock.
        x: 0
        y: root.fromBottom ? 0 : root.dockEdge
        width: parent.width
        height: parent.height - root.dockEdge
        clip: true
        visible: root.active

        Glass {
            id: pill

            readonly property real away: (root.tall + root.reach) * (drop.value - 1) + 12 * drop.value

            x: (parent.width - width) / 2 + nudge.value / 2
            y: root.fromBottom ? parent.height - away - height : away
            width: wide.value + Math.abs(nudge.value)
            height: root.tall
            radius: height / 2
            lift: 0.5
            pool: root.fromBottom ? height + away : -away
            cling: (root.fromBottom ? -1 : 1) * root.reach * Math.max(0, Math.min(1, (1 - drop.value) * 2.6))

            HoverHandler {
                id: hover

                onHoveredChanged: {
                    if (hovered)
                        hide.stop();
                    else if (root.announced)
                        hide.restart();
                }
            }

            MouseArea {
                anchors.fill: parent
                acceptedButtons: Qt.LeftButton | Qt.MiddleButton | Qt.RightButton
                onClicked: root.dismiss()
            }

            Repeater {
                id: slots

                model: 2

                Loader {
                    id: slot

                    required property int index
                    property var entry: null
                    readonly property bool on: root.shown && root.front === index
                    // How much of it the glass has room for.
                    readonly property real room: Math.min(1, pill.width / Math.max(1, implicitWidth))
                    property real fade: on ? 1 : 0

                    anchors.centerIn: parent
                    height: root.tall
                    active: entry !== null
                    opacity: fade * Math.max(0, Math.min(1, room * 2.5 - 1.1))
                    scale: room * (0.92 + 0.08 * fade)
                    visible: opacity > 0
                    enabled: on
                    sourceComponent: !entry ? null
                        : entry.kind === "im" ? inputMethod
                        : entry.kind === "transfer" ? sending
                        : entry.kind === "agent" ? working
                        : ["volume", "brightness", "mic"].includes(entry.kind) ? levels : words

                    Behavior on fade {
                        id: swap

                        NumberAnimation {
                            duration: Motion.ms(swap.targetValue === 1 ? 180 : 90)
                            easing.type: Easing.OutQuad
                        }
                    }

                    Component {
                        id: levels

                        Level {
                            kind: slot.entry.kind
                        }
                    }

                    Component {
                        id: inputMethod

                        Language {
                            before: slot.entry.before
                        }
                    }

                    Component {
                        id: sending

                        Sending {}
                    }

                    Component {
                        id: working

                        Words {
                            entry: ({
                                title: Tr.tr("AI is working"),
                                subtitle: ShellState.agentWork?.hint || Tr.tr("Click its window or press Esc twice to take over"),
                                tint: Quiet.accentInk,
                                drawing: "M4 2.6 L12.6 8.4 L8.6 9.3 L6.4 12.9 Z",
                                art: ""
                            })
                        }
                    }

                    Component {
                        id: words

                        Words {
                            entry: slot.entry
                        }
                    }
                }
            }
        }
    }

    component Level: Item {
        id: level

        required property string kind
        readonly property bool muted: kind === "volume" ? Audio.muted : kind === "mic" && Audio.sourceMuted
        readonly property real reading: muted ? 0 : kind === "volume" ? Audio.volume : kind === "mic" ? Audio.sourceVolume
            : root.monitor?.brightness ?? 0

        implicitWidth: 264

        LevelSlider {
            anchors.left: parent.left
            anchors.right: percent.left
            anchors.leftMargin: 4
            height: parent.height
            framed: false
            reading: level.reading
            // Louder than the speaker's own full volume.
            fill: level.reading > 1 ? "#f5a524" : Quiet.accent
            drawing: level.kind === "brightness"
                ? "M8 5.2 A2.8 2.8 0 1 1 7.99 5.2 Z M8 1.5 V3.1 M8 12.9 V14.5 M1.5 8 H3.1 M12.9 8 H14.5 M3.4 3.4 L4.5 4.5 M11.5 11.5 L12.6 12.6 M12.6 3.4 L11.5 4.5 M4.5 11.5 L3.4 12.6"
                : level.kind === "mic"
                    ? level.muted ? "M6 4.5 A2 2 0 0 1 10 4.5 V7.5 M4.2 8 A3.8 3.8 0 0 0 10.6 10.7 M8 11.8 V14 M5.8 14 H10.2 M2.2 2.2 L13.8 13.8"
                        : "M6 4.5 A2 2 0 0 1 10 4.5 V8 A2 2 0 0 1 6 8 Z M4.2 8 A3.8 3.8 0 0 0 11.8 8 M8 11.8 V14 M5.8 14 H10.2"
                    : "M2.5 6.2 H5.2 L8.8 3.2 V12.8 L5.2 9.8 H2.5 Z " + (level.reading <= 0 ? "M11.2 5.8 L14.4 10.2 M14.4 5.8 L11.2 10.2"
                        : level.reading >= 0.5 ? "M11.1 5.6 Q12.8 8 11.1 10.4 M12.7 3.8 Q15.2 8 12.7 12.2" : "M11.1 5.6 Q12.8 8 11.1 10.4")
            onMoved: value => {
                if (level.kind === "volume")
                    Audio.setVolume(value);
                else if (level.kind === "mic")
                    Audio.setSourceVolume(value);
                else
                    root.monitor?.setBrightness(Math.max(0.01, value));
            }
            onIconClicked: {
                if (level.kind !== "brightness")
                    Audio.setMuted(level.kind === "mic", !level.muted);
            }
        }

        Text {
            id: percent

            anchors.right: parent.right
            anchors.rightMargin: 16
            anchors.verticalCenter: parent.verticalCenter
            width: 36
            text: `${Math.round(level.reading * 100)}%`
            textFormat: Text.PlainText
            color: level.muted ? Quiet.dim : Quiet.ink
            font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
            font.weight: Font.Medium
            font.features: ({ "tnum": 1 })
            horizontalAlignment: Text.AlignRight
        }
    }

    // The language before rolls out as the new one rolls in.
    component Language: Item {
        id: language

        required property string before
        property string now: before
        property string last

        function roll(): void {
            if (drop.value < 0.9 || now === Ime.label)
                return;
            last = now;
            now = Ime.label;
            turn.jump();
            turn.value = 0;
            turn.running = !Motion.reduced;
            if (Motion.reduced)
                turn.jump();
        }

        implicitWidth: 64
        Component.onCompleted: roll()

        Connections {
            target: Ime
            function onLabelChanged(): void {
                language.roll();
            }
        }

        Connections {
            target: drop
            function onValueChanged(): void {
                language.roll();
            }
        }

        Spring {
            id: turn

            target: 1
            stiffness: 300
            damping: 24
            precision: 0.004
        }

        Repeater {
            model: [language.last, language.now]

            Text {
                required property string modelData
                required property int index

                anchors.horizontalCenter: parent.horizontalCenter
                y: (parent.height - height) / 2 + (index - turn.value) * 24
                text: modelData
                textFormat: Text.PlainText
                color: Quiet.ink
                opacity: Math.max(0, 1 - Math.abs(index - turn.value) * 1.3)
                font.pixelSize: Math.round(15 * GlobalConfig.appearance.font.scale)
                font.weight: Font.DemiBold
            }
        }
    }

    component Lines: Column {
        id: lines

        required property string title
        required property string subtitle
        property real widest: 260

        spacing: 1

        Text {
            width: Math.min(implicitWidth, lines.widest)
            text: lines.title
            textFormat: Text.PlainText
            color: Quiet.ink
            font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
            font.weight: Font.DemiBold
            elide: Text.ElideRight
        }

        Text {
            visible: text !== ""
            width: Math.min(implicitWidth, lines.widest)
            text: lines.subtitle
            textFormat: Text.PlainText
            color: Quiet.dim
            font.pixelSize: Math.max(11, Math.round(10.5 * GlobalConfig.appearance.font.scale))
            elide: Text.ElideRight
        }
    }

    component Words: Item {
        id: words

        required property var entry
        readonly property bool media: entry.kind === "media"

        implicitWidth: row.implicitWidth + 23

        Row {
            id: row

            x: 5
            height: parent.height
            spacing: 10

            ClippingRectangle {
                anchors.verticalCenter: parent.verticalCenter
                width: root.tall - 10
                height: width
                radius: width / 2
                color: words.entry.drawing ? Qt.alpha(words.entry.tint, Quiet.light ? 0.15 : 0.24) : Quiet.field

                ControlIcon {
                    id: sign

                    anchors.centerIn: parent
                    visible: words.entry.art === ""
                    drawing: words.entry.drawing || "M6 12.2 V4.2 L12.5 2.8 V10.8 M4.2 12.2 A1.8 1.8 0 1 0 6 12.2 M10.7 10.8 A1.8 1.8 0 1 0 12.5 10.8"
                    color: words.entry.drawing ? words.entry.tint : Quiet.ink
                    weight: 1.7
                    scale: pop.value

                    Spring {
                        id: pop

                        stiffness: 380
                        damping: 17
                        precision: 0.004
                        value: 0.4
                        target: 1
                    }
                }

                Image {
                    anchors.fill: parent
                    source: words.entry.art
                    sourceSize: Qt.size(96, 96)
                    fillMode: Image.PreserveAspectCrop
                    asynchronous: true
                }
            }

            Lines {
                anchors.verticalCenter: parent.verticalCenter
                title: words.entry.title
                subtitle: words.entry.subtitle
            }

            // Under the pointer the bars turn into the player's buttons.
            Item {
                visible: words.media
                anchors.verticalCenter: parent.verticalCenter
                width: hover.hovered ? 90 : 18
                height: 30

                Behavior on width {
                    NumberAnimation {
                        duration: Motion.ms(260)
                        easing.type: Easing.OutCubic
                        onRunningChanged: root.unfolding = running
                    }
                }

                Row {
                    anchors.verticalCenter: parent.verticalCenter
                    height: 14
                    spacing: 2.5
                    opacity: hover.hovered ? 0 : 1

                    Behavior on opacity {
                        NumberAnimation {
                            duration: Motion.ms(110)
                        }
                    }

                    Repeater {
                        model: [520, 380, 640, 450]

                        Rectangle {
                            id: beat

                            required property int modelData

                            anchors.verticalCenter: parent.verticalCenter
                            width: 2.5
                            height: 4
                            radius: 1.25
                            color: Quiet.accentInk

                            SequentialAnimation on height {
                                running: words.media && !Motion.reduced && !hover.hovered && (Players.active?.isPlaying ?? false)
                                loops: Animation.Infinite
                                NumberAnimation {
                                    to: 14
                                    duration: beat.modelData / 2
                                    easing.type: Easing.InOutSine
                                }
                                NumberAnimation {
                                    to: 4
                                    duration: beat.modelData / 2
                                    easing.type: Easing.InOutSine
                                }
                            }
                        }
                    }
                }

                Row {
                    anchors.verticalCenter: parent.verticalCenter
                    opacity: hover.hovered ? 1 : 0
                    visible: opacity > 0

                    Behavior on opacity {
                        NumberAnimation {
                            duration: Motion.ms(160)
                        }
                    }

                    PlayerButton {
                        drawing: "M12.5 3.5 L6 8 L12.5 12.5 Z M4 3.5 V12.5"
                        name: Tr.tr("Previous")
                        onClicked: Players.previous()
                    }
                    PlayerButton {
                        drawing: Players.active?.isPlaying ? "M5.5 3.5 V12.5 M10.5 3.5 V12.5" : "M5 3 L12.5 8 L5 13 Z"
                        weight: Players.active?.isPlaying ? 2.4 : 1.5
                        name: Players.active?.isPlaying ? Tr.tr("Pause") : Tr.tr("Play")
                        onClicked: Players.playPause()
                    }
                    PlayerButton {
                        drawing: "M3.5 3.5 L10 8 L3.5 12.5 Z M12 3.5 V12.5"
                        name: Tr.tr("Next")
                        onClicked: Players.next()
                    }
                }
            }
        }
    }

    component PlayerButton: MouseArea {
        id: button

        required property string drawing
        required property string name
        property alias weight: picture.weight

        width: 30
        height: 30
        hoverEnabled: true
        Accessible.role: Accessible.Button
        Accessible.name: name

        Rectangle {
            anchors.fill: parent
            radius: width / 2
            color: button.pressed ? Quiet.pressed : button.containsMouse ? Quiet.field : "transparent"
        }

        ControlIcon {
            id: picture

            anchors.centerIn: parent
            size: 14
            drawing: button.drawing
            scale: button.pressed ? 0.88 : 1
        }
    }

    component Sending: Item {
        id: sending

        property var transfer: null
        // Only what goes out reports how far it is.
        readonly property real progress: transfer && !transfer.incoming && transfer.total_bytes > 0
            ? Math.min(1, transfer.bytes / transfer.total_bytes) : -1

        implicitWidth: line.implicitWidth + 23

        // It keeps the last state while the outcome takes its place.
        Binding on transfer {
            when: root.transfer !== null
            restoreMode: Binding.RestoreNone
            value: root.transfer
        }

        Row {
            id: line

            x: 5
            height: parent.height
            spacing: 10

            ProgressRing {
                anchors.verticalCenter: parent.verticalCenter
                width: root.tall - 10
                height: width
                progress: sending.progress

                ControlIcon {
                    anchors.centerIn: parent
                    size: 13
                    color: Quiet.accentInk
                    drawing: sending.transfer?.incoming ? "M8 3 V12.5 M4 8.6 L8 12.5 L12 8.6" : "M8 13 V3.5 M4 7.4 L8 3.5 L12 7.4"
                }
            }

            Lines {
                anchors.verticalCenter: parent.verticalCenter
                title: sending.transfer?.peer ?? ""
                subtitle: sending.progress >= 0 ? `${Math.round(sending.progress * 100)}%` : Quiet.transferPhaseLabel(sending.transfer?.phase ?? "accepted")
            }
        }
    }
}
