pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Basic
import QtQuick.Layouts
import Quickshell
import Quickshell.Io
import Caelestia.Config
import Caelestia.I18n
import qs.components
import qs.components.containers
import qs.services

Scope {
    id: root

    property var reviews: []
    readonly property var review: reviews.length > 0 ? reviews[0] : null
    // The review on screen, which stays there while the prompt fades out.
    property var asked: null
    property var choices: ({})
    property string reviewKey: ""
    property bool busy: false
    property string errorText: ""
    property string appStreamIcon: ""
    // How long a single permission is given for.
    property string term: ""

    readonly property string appName: asked?.subject?.name || ""
    readonly property bool phoneApproval: asked?.kind === "phone_approval"
    readonly property var permissions: asked?.permissions ?? []
    readonly property var selectable: permissions.filter(p => (p.supported_choices ?? []).length > 0)
    readonly property bool singleDirect: asked?.kind === "capability" && permissions.length === 1 && selectable.length === 1
    readonly property string rootCommand: singleDirect && selectable[0].verb === "sys.root-exec" ? selectable[0].scope.description : ""
    // An App keeps such a permission until Settings turns it off.
    readonly property bool standing: {
        const session = detail("Session");
        return session.startsWith("app-coarse:") || session.startsWith("app-call:");
    }
    // A whole App permission, asked for or restored, rather than one operation.
    readonly property bool wholePermission: {
        const session = detail("Session");
        return session.startsWith("app-coarse:") || session.startsWith("app-permission:");
    }
    // The shortest first, which is also the one that is picked.
    readonly property var terms: {
        if (!singleDirect)
            return [];
        const supported = selectable[0].supported_choices.filter(c => c !== "deny");
        if (standing && supported.includes("allow_forever"))
            return ["allow_forever"];
        return supported;
    }
    // What exactly it covers, where the title does not already say it.
    readonly property string target: singleDirect && !rootCommand && selectable[0].scope.description !== selectable[0].label
        ? selectable[0].scope.description : ""
    readonly property bool ready: selectable.every(p => choices[p.id] !== undefined)
    readonly property string primaryAction: (asked?.actions ?? []).find(a => a !== "cancel") ?? ""

    readonly property string title: {
        switch (asked?.kind) {
        case "install":
            return Tr.tr("Install %1?").arg(appName || Tr.tr("this app"));
        case "update":
            return Tr.tr("Update %1?").arg(appName || Tr.tr("this app"));
        case "activation":
            return Tr.tr("Turn on %1?").arg(appName || Tr.tr("this app"));
        case "phone_approval":
            return Tr.tr("Let %1 approve requests?").arg(Tr.tr("this phone"));
        default: {
            if (singleDirect) {
                const p = selectable[0];
                if (rootCommand)
                    return Tr.tr("Allow %1 to run this command as administrator?").arg(appName);
                if (appName && asked?.subject?.app_id) {
                    if (p.verb === "calendar-invitations" || p.verb === "calendar-write"
                            || p.verb === "data.calendar.invitation" || p.verb === "data.calendar.write")
                        return Tr.tr("Allow %1 to update Calendar?").arg(appName);
                    if (wholePermission)
                        return Tr.tr("Allow %1 to use %2?").arg(appName).arg(p.label);
                    return Tr.tr("%1 requests: %2").arg(appName).arg(p.label);
                }
                return p.label;
            }
            return appName ? Tr.tr("Allow %1?").arg(appName) : Tr.tr("Permission request");
        }
        }
    }
    readonly property string message: {
        if (phoneApproval)
            return detail("Unlock method");
        if (rootCommand)
            return "";
        if (asked?.kind === "capability")
            return detail("Requested action") || detail("Requester-supplied reason") || (singleDirect ? selectable[0].blurb ?? "" : "");
        if (permissions.length === 0)
            return Tr.tr("This app doesn't need any special access.");
        return Tr.tr("Choose what this app can use. You can change this later in Settings.");
    }
    readonly property string primaryLabel: {
        if (singleDirect)
            return terms.length === 1 ? choiceLabel(terms[0]) : Tr.tr("Allow");
        switch (primaryAction) {
        case "confirm_install":
            return Tr.tr("Install");
        case "confirm_update":
            return Tr.tr("Update");
        case "confirm_activation":
            return Tr.tr("Turn On");
        default:
            return Tr.tr("Allow");
        }
    }
    readonly property string picture: {
        const appId = asked?.subject?.app_id ?? "";
        if (!appId)
            return "";
        const known = `${Quiet.appIcon(appId, appName)}`;
        if (known)
            return known;
        return !appStreamIcon || appStreamIcon.startsWith("file://") || appStreamIcon.startsWith("/")
            ? appStreamIcon : Quickshell.iconPath(appStreamIcon, true);
    }

    function detail(label: string): string {
        return (asked?.context ?? []).find(d => d.label === label)?.value ?? "";
    }

    function choiceLabel(choice: string): string {
        switch (choice) {
        case "allow_always":
            return Tr.tr("Allow");
        case "allow_once":
            return Tr.tr("Allow Once");
        case "allow_session":
            return Tr.tr("Allow for Session");
        case "allow_forever":
            return Tr.tr("Always Allow");
        case "restore":
            return Tr.tr("Restore");
        case "ask":
            return Tr.tr("Ask");
        default:
            return Tr.tr("Don't Allow");
        }
    }

    function termLabel(choice: string): string {
        switch (choice) {
        case "allow_once":
            return Tr.tr("Once");
        case "allow_session":
            return Tr.tr("This Session");
        case "allow_forever":
            return Tr.tr("30 Days");
        default:
            return choiceLabel(choice);
        }
    }

    // The level the system gave, in words. Anything else is never shown as low.
    function riskLabel(risk: string): string {
        switch (risk) {
        case "low":
            return Tr.tr("Low risk");
        case "medium":
            return Tr.tr("Medium risk");
        case "high":
            return Tr.tr("High risk");
        case "critical":
            return Tr.tr("Critical risk");
        default:
            return Tr.tr("Risk level unknown");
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
        if (!review || !singleDirect || busy)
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
        if (!review || busy)
            return;
        const selections = selectable.map(p => ({ permission_id: p.id, choice: choices[p.id] }));
        const confirmation = { id: review.id, revision: review.revision, action: primaryAction, choices: [] };
        const appDecision = ["confirm_install", "confirm_update", "confirm_activation"].includes(primaryAction);
        const decision = appDecision ? { confirmation, permissions: selections } : Object.assign(confirmation, { choices: selections });
        run(["decide", review.requires_administrator ? "true" : "false", JSON.stringify(decision)]);
    }

    function cancel(): void {
        if (!review || busy)
            return;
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
        if (review)
            asked = review;
        if (key !== reviewKey) {
            reviewKey = key;
            choices = {};
            term = terms[0] ?? "";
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

    Prompt {
        id: prompt

        name: "yuos-permission-review"
        // Hidden while busy so the system password prompt can take focus above it.
        shown: root.review !== null && !root.busy
        dims: true
        takesKeys: false
        cardWidth: root.rootCommand ? 440 : root.singleDirect || root.permissions.length === 0 ? 330 : 420
        picture: root.picture
        title: root.title
        message: root.message
        onRejected: root.cancel()

        ColumnLayout {
            Layout.fillWidth: true
            Layout.fillHeight: true
            spacing: 10

            // Stays in view however long the files, site or command below is.
            Text {
                readonly property string risk: root.singleDirect ? `${root.selectable[0].risk ?? ""}` : ""

                Layout.fillWidth: true
                visible: root.singleDirect
                text: root.riskLabel(risk)
                textFormat: Text.PlainText
                color: risk === "high" || risk === "critical" ? (Quiet.light ? "#d92d20" : "#ff6961") : Quiet.ink
                font.pixelSize: Math.round(12.5 * GlobalConfig.appearance.font.scale)
                font.weight: Font.Medium
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
            }

            // The exact files, site or command, on its own so that it is not missed.
            Rectangle {
                Layout.fillWidth: true
                Layout.fillHeight: true
                Layout.preferredHeight: covered.implicitHeight + 20
                visible: covered.text !== ""
                radius: Quiet.tileRadius
                color: Quiet.field

                Flickable {
                    id: covers

                    anchors.fill: parent
                    anchors.margins: 10
                    anchors.leftMargin: 12
                    anchors.rightMargin: root.rootCommand ? 4 : 12
                    contentHeight: covered.implicitHeight
                    clip: true
                    boundsBehavior: Flickable.StopAtBounds

                    // Always visible while part of the command is out of view.
                    ScrollBar.vertical: ScrollBar {
                        policy: covers.contentHeight > covers.height + 1 ? ScrollBar.AlwaysOn : ScrollBar.AlwaysOff
                    }

                    Text {
                        id: covered

                        width: parent.width - (root.rootCommand ? 10 : 0)
                        text: root.phoneApproval ? root.appName : root.rootCommand || root.target
                        textFormat: Text.PlainText
                        color: Quiet.ink
                        font.family: root.rootCommand ? "monospace" : Qt.application.font.family
                        font.pixelSize: Math.round(12.5 * GlobalConfig.appearance.font.scale)
                        horizontalAlignment: root.rootCommand ? Text.AlignLeft : Text.AlignHCenter
                        wrapMode: Text.Wrap
                    }
                }
            }

            Text {
                Layout.fillWidth: true
                visible: root.phoneApproval
                readonly property string code: root.detail("Code")
                readonly property string instruction: Tr.tr("Allow it only if your phone shows %1")
                text: instruction.arg("\n" + code.replace(/-/g, "-\u200b"))
                textFormat: Text.PlainText
                color: Quiet.ink
                font.pixelSize: Math.round(15 * GlobalConfig.appearance.font.scale)
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
                Accessible.role: Accessible.StaticText
                Accessible.name: instruction.arg(code.split("-").map(group => group.split("").join(" ")).join(", "))
            }

            Segments {
                visible: root.terms.length > 1
                options: root.terms.map(term => ({ value: term, label: root.termLabel(term) }))
                picked: root.term
                onChosen: value => root.term = value
            }

            Flickable {
                Layout.fillWidth: true
                Layout.fillHeight: true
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
                            implicitHeight: about.implicitHeight + 24
                            radius: Quiet.tileRadius
                            color: Quiet.field

                            ColumnLayout {
                                id: about

                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.top: parent.top
                                anchors.margins: 12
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
                                        textFormat: Text.PlainText
                                        color: Quiet.ink
                                        font.pixelSize: Math.round(13.5 * GlobalConfig.appearance.font.scale)
                                        font.weight: Font.Medium
                                        wrapMode: Text.Wrap
                                    }
                                }

                                Text {
                                    Layout.fillWidth: true
                                    text: row.uses.length > 0 ? row.uses.join("\n") : row.modelData.blurb
                                    textFormat: Text.PlainText
                                    color: Quiet.dim
                                    font.pixelSize: Math.round(12.5 * GlobalConfig.appearance.font.scale)
                                    wrapMode: Text.Wrap
                                    lineHeight: 1.15
                                }

                                Text {
                                    Layout.fillWidth: true
                                    visible: row.options.length === 0
                                    text: Tr.tr("Asked later, only when needed.")
                                    textFormat: Text.PlainText
                                    color: Quiet.dim
                                    opacity: 0.75
                                    font.pixelSize: Math.round(12 * GlobalConfig.appearance.font.scale)
                                    font.italic: true
                                }

                                Segments {
                                    Layout.topMargin: 6
                                    visible: row.options.length > 0
                                    options: row.options.map(choice => ({ value: choice, label: root.choiceLabel(choice), strong: choice !== "deny" }))
                                    picked: root.choices[row.modelData.id]
                                    onChosen: value => root.choose(row.modelData.id, value)
                                }
                            }
                        }
                    }
                }
            }

            Text {
                Layout.fillWidth: true
                visible: root.errorText !== ""
                text: root.errorText
                textFormat: Text.PlainText
                color: Quiet.light ? "#d92d20" : "#ff6961"
                font.pixelSize: Math.round(12.5 * GlobalConfig.appearance.font.scale)
                horizontalAlignment: Text.AlignHCenter
                wrapMode: Text.Wrap
            }

            RowLayout {
                Layout.fillWidth: true
                Layout.topMargin: 6
                spacing: 8

                PromptButton {
                    Layout.preferredWidth: 1
                    label: root.singleDirect ? Tr.tr("Don't Allow") : Tr.tr("Cancel")
                    onClicked: root.cancel()
                }
                PromptButton {
                    Layout.preferredWidth: 1
                    label: root.primaryLabel
                    primary: true
                    enabled: root.singleDirect || root.ready
                    onClicked: {
                        if (root.singleDirect)
                            root.submitDirect(root.term);
                        else
                            root.submit();
                    }
                }
            }

            Text {
                Layout.fillWidth: true
                visible: root.reviews.length > 1
                text: Tr.tr("%1 more waiting").arg(root.reviews.length - 1)
                textFormat: Text.PlainText
                color: Quiet.dim
                font.pixelSize: Math.round(11.5 * GlobalConfig.appearance.font.scale)
                horizontalAlignment: Text.AlignHCenter
            }
        }
    }
}
