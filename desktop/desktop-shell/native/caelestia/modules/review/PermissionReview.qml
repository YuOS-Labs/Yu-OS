pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Effects
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import Quickshell.Wayland
import Quickshell.Widgets
import Caelestia.Config
import Caelestia.I18n
import qs.components
import qs.components.containers
import qs.services

Scope {
    id: root

    property var reviews: []
    readonly property var review: reviews.length > 0 ? reviews[0] : null
    property var choices: ({})
    property string reviewKey: ""
    property bool busy: false
    property string errorText: ""
    property string appStreamIcon: ""

    readonly property string appName: review?.subject?.name || ""
    readonly property var permissions: review?.permissions ?? []
    readonly property var selectable: permissions.filter(p => (p.supported_choices ?? []).length > 0)
    readonly property bool singleDirect: review?.kind === "capability" && permissions.length === 1 && selectable.length === 1
    readonly property string rootCommand: singleDirect && selectable[0].verb === "sys.root-exec" ? selectable[0].scope.description : ""
    readonly property var directAllowChoices: {
        if (!singleDirect)
            return [];
        const supported = (selectable[0].supported_choices ?? []).filter(c => c !== "deny");
        const sessionVal = ((review?.context ?? []).find(d => d.label === "Session")?.value) ?? "";
        const isTcc = sessionVal.startsWith("app-coarse:") || sessionVal.startsWith("app-call:");
        if (isTcc && supported.includes("allow_forever"))
            return ["allow_forever"];
        if (supported.includes("allow_forever") && supported.includes("allow_once"))
            return ["allow_once", "allow_forever"];
        return supported;
    }
    readonly property bool ready: selectable.every(p => choices[p.id] !== undefined)
    readonly property string primaryAction: (review?.actions ?? []).find(a => a !== "cancel") ?? ""
    readonly property var targetScreen: {
        for (const s of Screens.screens)
            if (Hypr.monitorFor(s)?.focused)
                return s;
        return Screens.screens.find(s => s.name === Quiet.primaryDisplayName) ?? null;
    }

    readonly property string title: {
        switch (review?.kind) {
        case "install":
            return Tr.tr("Install %1?").arg(appName || Tr.tr("this app"));
        case "update":
            return Tr.tr("Update %1?").arg(appName || Tr.tr("this app"));
        case "activation":
            return Tr.tr("Turn on %1?").arg(appName || Tr.tr("this app"));
        case "package_impact":
            return Tr.tr("Close all apps to continue?");
        case "phone_approval":
            return Tr.tr("Let %1 approve requests?").arg(appName || Tr.tr("this phone"));
        default: {
            if (singleDirect) {
                const p = selectable[0];
                if (rootCommand)
                    return Tr.tr("Allow %1 to run this command as administrator?").arg(appName);
                if (appName && review?.subject?.app_id) {
                    if (p.verb === "calendar-invitations" || p.verb === "calendar-write"
                            || p.verb === "data.calendar.invitation" || p.verb === "data.calendar.write")
                        return Tr.tr("Allow %1 to update Calendar?").arg(appName);
                    return Tr.tr("Allow %1 to use %2?").arg(appName).arg(p.label);
                }
                return p.label;
            }
            return appName ? Tr.tr("Allow %1?").arg(appName) : Tr.tr("Permission request");
        }
        }
    }
    readonly property string message: {
        if (review?.kind === "package_impact")
            return review?.changes?.summary ?? "";
        if (review?.kind === "phone_approval")
            return Tr.tr("Allow it only if your phone shows %1").arg((review?.context ?? []).find(d => d.label === "Code")?.value ?? "");
        if (rootCommand)
            return "";
        if (review?.kind === "capability") {
            const reason = (review?.context ?? []).find(d => d.label === "Requested action" || d.label === "Requester-supplied reason");
            if (reason?.value)
                return reason.value;
            return singleDirect ? (selectable[0].blurb ?? "") : "";
        }
        if (permissions.length === 0)
            return Tr.tr("This app doesn't need any special access.");
        return Tr.tr("Choose what this app can use. You can change this later in Settings.");
    }
    readonly property string primaryLabel: {
        switch (primaryAction) {
        case "confirm_install":
            return Tr.tr("Install");
        case "confirm_update":
            return Tr.tr("Update");
        case "confirm_activation":
            return Tr.tr("Turn On");
        case "confirm_global_app_stop":
            return Tr.tr("Continue");
        default:
            return Tr.tr("Allow");
        }
    }

    function choiceLabel(choice: string): string {
        switch (choice) {
        case "allow_always":
        case "allow_forever":
            return Tr.tr("Allow");
        case "allow_once":
            return Tr.tr("Allow Once");
        case "allow_session":
            return Tr.tr("Allow for Session");
        case "restore":
            return Tr.tr("Restore");
        case "ask":
            return Tr.tr("Ask");
        default:
            return Tr.tr("Don't Allow");
        }
    }

    function purposes(permission: var): var {
        return [...new Set((permission.uses ?? []).map(u => u.purpose).filter(p => p))];
    }

    function choose(id: string, choice: string): void {
        const next = Object.assign({}, choices);
        next[id] = choice;
        choices = next;
    }

    function submitDirect(choice: string): void {
        if (!singleDirect || busy)
            return;
        const p = selectable[0];
        const decision = {
            id: review.id,
            revision: review.revision,
            action: primaryAction,
            choices: [{ permission_id: p.id, choice }]
        };
        run(["decide", review.requires_administrator ? "true" : "false", JSON.stringify(decision)]);
    }

    function submit(): void {
        const selections = selectable.map(p => ({ permission_id: p.id, choice: choices[p.id] }));
        const confirmation = { id: review.id, revision: review.revision, action: primaryAction, choices: [] };
        const appDecision = ["confirm_install", "confirm_update", "confirm_activation"].includes(primaryAction);
        const decision = appDecision ? { confirmation, permissions: selections } : Object.assign(confirmation, { choices: selections });
        run(["decide", review.requires_administrator ? "true" : "false", JSON.stringify(decision)]);
    }

    function cancel(): void {
        run(["cancel", review.id, String(review.revision)]);
    }

    function run(args: var): void {
        busy = true;
        errorText = "";
        action.command = ["/usr/bin/python3", Quickshell.shellPath("utils/scripts/system_review.py"), ...args];
        action.running = true;
    }

    function lookupAppStreamIcon(): void {
        appStreamIcon = "";
        const appId = review?.subject?.app_id ?? "";
        if (!appId)
            return;
        iconLookup.command = [
            "/usr/bin/python3",
            Quickshell.shellPath("utils/scripts/system_review.py"),
            "icon",
            appId,
            review?.subject?.name ?? ""
        ];
        iconLookup.running = true;
    }

    onReviewChanged: {
        const key = review ? `${review.id}:${review.revision}` : "";
        if (key !== reviewKey) {
            reviewKey = key;
            choices = {};
            errorText = "";
            lookupAppStreamIcon();
        }
    }

    Process {
        running: true
        command: ["/usr/local/bin/yu", "review", "watch"]
        stdout: SplitParser {
            onRead: line => root.reviews = JSON.parse(line).reviews.filter(review => review.status === "pending")
        }
    }

    Process {
        id: action

        stdout: StdioCollector {
            onStreamFinished: {
                root.busy = false;
                if (!JSON.parse(text || "{}").ok)
                    root.errorText = Tr.tr("That didn't go through. Please try again.");
            }
        }
    }

    Process {
        id: iconLookup

        stdout: StdioCollector {
            onStreamFinished: {
                try {
                    root.appStreamIcon = JSON.parse(text || "{}").icon || "";
                } catch (error) {
                    root.appStreamIcon = "";
                }
            }
        }
    }

    Variants {
        // Hidden while busy so the system password prompt can take focus above it.
        model: root.review && !root.busy && root.targetScreen ? [root.targetScreen] : []

        StyledWindow {
            id: overlay

            required property ShellScreen modelData

            readonly property color cardBg: Quiet.light ? "#fcfdff" : "#141925"
            readonly property color rowBg: Quiet.light ? "#f2f5fa" : Qt.rgba(1, 1, 1, 0.045)
            readonly property color segmentBg: Quiet.light ? "#e6ebf2" : Qt.rgba(1, 1, 1, 0.07)
            readonly property color textPrimary: Quiet.light ? "#151c28" : "#eef2f8"
            readonly property color textSecondary: Quiet.light ? "#5b667a" : "#97a3b8"
            readonly property color outerBorder: Quiet.light ? Qt.alpha("#0f2042", 0.14) : Qt.rgba(1, 1, 1, 0.14)
            readonly property real fontScale: GlobalConfig.appearance.font.scale
            property real reveal: 0

            screen: modelData
            name: "yuos-permission-review"
            anchors {
                top: true
                bottom: true
                left: true
                right: true
            }
            WlrLayershell.layer: WlrLayer.Overlay
            WlrLayershell.exclusionMode: ExclusionMode.Ignore
            exclusiveZone: 0
            WlrLayershell.keyboardFocus: WlrKeyboardFocus.OnDemand

            Component.onCompleted: reveal = 1

            Behavior on reveal {
                NumberAnimation {
                    duration: 160
                    easing.type: Easing.OutCubic
                }
            }

            Rectangle {
                anchors.fill: parent
                color: Quiet.light ? Qt.alpha("#0a1222", 0.24 * overlay.reveal) : Qt.rgba(0, 0, 0, 0.5 * overlay.reveal)

                MouseArea {
                    anchors.fill: parent
                }
            }

            Item {
                width: 440
                height: Math.min(content.implicitHeight + 58, overlay.height - 96)
                anchors.centerIn: parent
                opacity: overlay.reveal
                scale: 0.96 + 0.04 * overlay.reveal

                RectangularShadow {
                    anchors.fill: frame
                    radius: frame.radius
                    blur: 40
                    spread: -4
                    offset.y: 14
                    color: Quiet.light ? Qt.alpha("#0a1630", 0.22) : Qt.rgba(0, 0, 0, 0.6)
                }

                ClippingRectangle {
                    id: frame

                    anchors.fill: parent
                    radius: 18
                    color: overlay.cardBg
                    border.width: 1
                    border.color: overlay.outerBorder

                    ColumnLayout {
                        id: content

                        anchors.fill: parent
                        anchors.margins: 28
                        spacing: 0

                        Item {
                            id: badge

                            readonly property string iconSource: {
                                const appId = root.review?.subject?.app_id ?? "";
                                if (!appId)
                                    return "";
                                const desktopIcon = Quiet.appIcon(appId, root.appName);
                                if (desktopIcon && `${desktopIcon}` !== "")
                                    return `${desktopIcon}`;
                                const icon = root.appStreamIcon;
                                if (!icon)
                                    return "";
                                return icon.startsWith("file://") || icon.startsWith("/")
                                    ? icon
                                    : Quickshell.iconPath(icon, true);
                            }

                            visible: badge.iconSource !== ""
                            Layout.alignment: Qt.AlignHCenter
                            Layout.bottomMargin: 16
                            implicitWidth: 60
                            implicitHeight: 60

                            Image {
                                anchors.fill: parent
                                source: badge.iconSource
                                sourceSize: Qt.size(128, 128)
                                fillMode: Image.PreserveAspectFit
                            }
                        }

                        Text {
                            Layout.fillWidth: true
                            text: root.title
                            color: overlay.textPrimary
                            font.pixelSize: Math.round(18 * overlay.fontScale)
                            font.weight: Font.DemiBold
                            horizontalAlignment: Text.AlignHCenter
                            wrapMode: Text.Wrap
                        }

                        Text {
                            Layout.fillWidth: true
                            Layout.topMargin: 8
                            visible: text !== ""
                            text: root.message
                            color: overlay.textSecondary
                            font.pixelSize: Math.round(13 * overlay.fontScale)
                            horizontalAlignment: Text.AlignHCenter
                            wrapMode: Text.Wrap
                            lineHeight: 1.25
                        }

                        Rectangle {
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            Layout.topMargin: 16
                            Layout.preferredHeight: command.implicitHeight + 28
                            visible: root.rootCommand !== ""
                            radius: 12
                            color: overlay.rowBg

                            Flickable {
                                id: commandView

                                anchors.fill: parent
                                anchors.margins: 14
                                anchors.rightMargin: 4
                                contentHeight: command.implicitHeight
                                clip: true
                                boundsBehavior: Flickable.StopAtBounds

                                // Always visible while part of the command is out of view.
                                ScrollBar.vertical: ScrollBar {
                                    policy: commandView.contentHeight > commandView.height + 1 ? ScrollBar.AlwaysOn : ScrollBar.AlwaysOff
                                }

                                Text {
                                    id: command

                                    width: parent.width - 10
                                    text: root.rootCommand
                                    textFormat: Text.PlainText
                                    color: overlay.textPrimary
                                    font.family: "monospace"
                                    font.pixelSize: Math.round(12.5 * overlay.fontScale)
                                    wrapMode: Text.Wrap
                                }
                            }
                        }

                        Flickable {
                            Layout.fillWidth: true
                            Layout.fillHeight: true
                            Layout.topMargin: 20
                            Layout.preferredHeight: list.implicitHeight
                            visible: root.permissions.length > 0 && !root.singleDirect
                            contentHeight: list.implicitHeight
                            clip: true
                            boundsBehavior: Flickable.StopAtBounds

                            ColumnLayout {
                                id: list

                                width: parent.width
                                spacing: 8

                                Repeater {
                                    model: root.permissions

                                    Rectangle {
                                        id: row

                                        required property var modelData
                                        readonly property var options: modelData.supported_choices ?? []
                                        readonly property var uses: root.purposes(modelData)
                                        readonly property bool risky: modelData.risk === "high" || modelData.risk === "critical"

                                        Layout.fillWidth: true
                                        implicitHeight: rowContent.implicitHeight + 28
                                        radius: 12
                                        color: overlay.rowBg

                                        ColumnLayout {
                                            id: rowContent

                                            anchors.left: parent.left
                                            anchors.right: parent.right
                                            anchors.top: parent.top
                                            anchors.margins: 14
                                            spacing: 4

                                            RowLayout {
                                                Layout.fillWidth: true
                                                spacing: 8

                                                Rectangle {
                                                    visible: row.risky
                                                    implicitWidth: 7
                                                    implicitHeight: 7
                                                    radius: 4
                                                    color: row.modelData.risk === "critical" ? "#ef4444" : "#f59e0b"
                                                }

                                                Text {
                                                    Layout.fillWidth: true
                                                    text: row.modelData.label
                                                    color: overlay.textPrimary
                                                    font.pixelSize: Math.round(14 * overlay.fontScale)
                                                    font.weight: Font.Medium
                                                    wrapMode: Text.Wrap
                                                }
                                            }

                                            Text {
                                                Layout.fillWidth: true
                                                text: row.uses.length > 0 ? row.uses.join("\n") : row.modelData.blurb
                                                color: overlay.textSecondary
                                                font.pixelSize: Math.round(12.5 * overlay.fontScale)
                                                wrapMode: Text.Wrap
                                                lineHeight: 1.15
                                            }

                                            Text {
                                                Layout.fillWidth: true
                                                visible: row.options.length === 0
                                                text: Tr.tr("Asked later, only when needed.")
                                                color: overlay.textSecondary
                                                opacity: 0.75
                                                font.pixelSize: Math.round(12 * overlay.fontScale)
                                                font.italic: true
                                            }

                                            Rectangle {
                                                Layout.fillWidth: true
                                                Layout.topMargin: 8
                                                visible: row.options.length > 0
                                                implicitHeight: 32
                                                radius: 9
                                                color: overlay.segmentBg

                                                RowLayout {
                                                    anchors.fill: parent
                                                    anchors.margins: 3
                                                    spacing: 3

                                                    Repeater {
                                                        model: row.options

                                                        Rectangle {
                                                            id: segment

                                                            required property string modelData
                                                            readonly property bool picked: root.choices[row.modelData.id] === modelData
                                                            readonly property bool allow: modelData !== "deny"

                                                            Layout.fillWidth: true
                                                            Layout.fillHeight: true
                                                            radius: 7
                                                            color: picked ? (allow ? "#005cfe" : (Quiet.light ? "#ffffff" : Qt.rgba(1, 1, 1, 0.16))) : "transparent"

                                                            Behavior on color {
                                                                ColorAnimation {
                                                                    duration: 120
                                                                }
                                                            }

                                                            Text {
                                                                anchors.centerIn: parent
                                                                text: root.choiceLabel(segment.modelData)
                                                                color: segment.picked && segment.allow ? "white" : overlay.textPrimary
                                                                font.pixelSize: Math.round(12.5 * overlay.fontScale)
                                                                font.weight: segment.picked ? Font.DemiBold : Font.Normal
                                                            }

                                                            MouseArea {
                                                                anchors.fill: parent
                                                                cursorShape: Qt.PointingHandCursor
                                                                onClicked: root.choose(row.modelData.id, segment.modelData)
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        Text {
                            Layout.fillWidth: true
                            Layout.topMargin: 14
                            visible: root.errorText !== ""
                            text: root.errorText
                            color: "#ef4444"
                            font.pixelSize: Math.round(12.5 * overlay.fontScale)
                            horizontalAlignment: Text.AlignHCenter
                            wrapMode: Text.Wrap
                        }

                        RowLayout {
                            Layout.fillWidth: true
                            Layout.topMargin: 22
                            spacing: 10

                            Repeater {
                                model: root.singleDirect
                                    ? [
                                        { label: Tr.tr("Don't Allow"), primary: false, directChoice: "" },
                                        ...root.directAllowChoices.map(c => ({
                                            label: root.choiceLabel(c),
                                            primary: true,
                                            directChoice: c
                                        }))
                                    ]
                                    : [
                                        { label: Tr.tr("Cancel"), primary: false, directChoice: "" },
                                        { label: root.primaryLabel, primary: true, directChoice: "" }
                                    ]

                                Rectangle {
                                    id: button

                                    required property var modelData
                                    readonly property bool available: !root.busy && (root.singleDirect || !modelData.primary || root.ready)

                                    Layout.fillWidth: true
                                    implicitHeight: 40
                                    radius: 11
                                    color: modelData.primary ? "#005cfe" : overlay.segmentBg
                                    opacity: available ? (press.pressed ? 0.8 : 1) : 0.4

                                    Text {
                                        anchors.centerIn: parent
                                        text: button.modelData.label
                                        color: button.modelData.primary ? "white" : overlay.textPrimary
                                        font.pixelSize: Math.round(14 * overlay.fontScale)
                                        font.weight: Font.Medium
                                    }

                                    MouseArea {
                                        id: press

                                        anchors.fill: parent
                                        enabled: button.available
                                        cursorShape: Qt.PointingHandCursor
                                        onClicked: {
                                            if (root.singleDirect) {
                                                if (button.modelData.directChoice)
                                                    root.submitDirect(button.modelData.directChoice);
                                                else
                                                    root.cancel();
                                            } else {
                                                if (button.modelData.primary)
                                                    root.submit();
                                                else
                                                    root.cancel();
                                            }
                                        }
                                    }
                                }
                            }
                        }

                        Text {
                            Layout.fillWidth: true
                            Layout.topMargin: 10
                            visible: root.reviews.length > 1
                            text: Tr.tr("%1 more waiting").arg(root.reviews.length - 1)
                            color: overlay.textSecondary
                            font.pixelSize: Math.round(11.5 * overlay.fontScale)
                            horizontalAlignment: Text.AlignHCenter
                        }
                    }
                }
            }
        }
    }
}
