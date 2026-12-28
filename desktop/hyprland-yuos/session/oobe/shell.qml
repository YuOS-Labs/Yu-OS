pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Controls.Basic as Controls
import QtQuick.Layouts
import QtQuick.Window
import Quickshell
import Quickshell.Io
import Quickshell.Services.Greetd

ShellRoot {
    id: setup
    readonly property bool local: Quickshell.env("YUOS_LOCAL_DESKTOP_SETUP") === "1"
    readonly property bool reduced: !!state.reduceMotion
    property string current: local ? "language" : ""
    property string networkPage: "undecided"
    property bool returnToUpdates: false
    property bool visitedDrivers: false
    property string phase: "setup"
    property bool passwordSubmitted: false
    property bool retryAccount: false
    property string rejectedName: ""
    property string username: ""
    property string password: ""
    property string confirmation: ""
    property string avatar: "fox"
    property string language: ""
    property string keyboard: ""
    property bool keyboardChosen: false
    // Set by yuos-greeter, which restarts this screen with the chosen layout.
    property var resume: local ? JSON.parse(Quickshell.env("YUOS_SETUP_RESUME") || "null") : null
    property string zone: ""
    // Nothing is chosen for the owner: the reports stay off until they say otherwise.
    property string reports: ""
    property bool light: true
    property var state: ({
        networkState: "checking", wifiState: "idle", wifiName: "", hasWifi: false, networks: [],
        driverPhase: "ready", driverRequired: false, updateRequest: false, updateError: "",
        catalogue: {}, agentState: "idle", savedModels: {}, modelError: "", modelErrorModality: "",
        oauthState: "idle", userCode: "", signedIn: false, copilotModels: [],
        languages: [], keyboards: {}, inputMethods: [], zones: [], zoneClock: {},
        finishError: "", reduceMotion: false, backendUnavailable: false
    })
    readonly property bool connected: ["online", "wired"].includes(state.networkState)
    readonly property bool showsNetwork: networkPage === "shown" || (networkPage === "undecided" && !connected)
    readonly property bool needsRequiredDrivers: state.driverRequired === true
    readonly property bool showsDrivers: visitedDrivers || needsRequiredDrivers
    readonly property var steps: [
        ...(local ? ["language", "keyboard"] : []),
        ...(showsNetwork ? ["network"] : []),
        "models",
        ...(local ? ["account", "location", "reports", "appearance"] : []),
        ...(showsDrivers ? ["drivers"] : [])
    ]
    readonly property int index: steps.indexOf(current)
    readonly property bool last: index === steps.length - 1
    readonly property bool handingOff: ["working", "authenticating", "launching", "welcomed"].includes(phase)
    readonly property bool busy: handingOff || state.agentState === "saving"
    readonly property bool nameRejected: rejectedName !== "" && username.trim().toLowerCase() === rejectedName
    readonly property bool validAccount: username.trim() !== "" && !nameRejected && password !== "" && password === confirmation
    readonly property bool accountFieldError: ["invalidUsername", "usernameTaken", "invalidPassword",
        "passwordRejected", "invalidAvatar"].includes(state.finishError)
    readonly property bool finishHere: last || (current === "account" && retryAccount)
    readonly property bool canFinish: !needsRequiredDrivers && state.driverPhase === "ready"
    readonly property bool networkIssue: ["offline", "required-offline"].includes(state.driverPhase)
    readonly property bool retryUpdate: !!state.updateError
        || ["failed", "offline", "required-failed", "required-offline"].includes(state.driverPhase)
    readonly property bool oauthBusy: ["starting", "authorizing", "loadingModels"].includes(state.oauthState)
    readonly property var titles: ({
        language: I18n.tr("Language"), keyboard: I18n.tr("Keyboard"), network: I18n.tr("Network"),
        models: I18n.tr("Models"), account: I18n.tr("Account"), location: I18n.tr("Time zone"),
        reports: I18n.tr("Crash reports"), appearance: I18n.tr("Appearance"), drivers: I18n.tr("Required drivers")
    })
    readonly property var components: ({
        language: languagePage, keyboard: keyboardPage, network: wifiPage, models: modelPage,
        account: accountPage, location: locationPage, reports: reportsPage, appearance: appearancePage, drivers: updatePage
    })
    readonly property var languageChoices: [
        {id: "en_US.utf8", title: "English", meta: ""},
        {id: "zh_CN.utf8", title: "简体中文", meta: ""}
    ].filter(row => state.languages.includes(row.id))
    readonly property var keyboardChoices: {
        const labels = {
            us: [I18n.tr("English (US)"), "QWERTY"], gb: [I18n.tr("English (UK)"), "QWERTY"],
            de: [I18n.tr("German"), "QWERTZ"], fr: [I18n.tr("French"), "AZERTY"],
            es: [I18n.tr("Spanish"), "QWERTY"], it: [I18n.tr("Italian"), "QWERTY"],
            br: [I18n.tr("Portuguese (Brazil)"), "QWERTY"], jp: [I18n.tr("Japanese"), "JIS"],
            ru: [I18n.tr("Russian"), "ЙЦУКЕН"]
        };
        const input = {
            pinyin: I18n.tr("Chinese (Pinyin)"), mozc: I18n.tr("Japanese (Mozc)"), hangul: I18n.tr("Korean (Hangul)")
        };
        return ["us", "gb", "pinyin", "mozc", "hangul", "de", "fr", "es", "it", "br", "ru", "jp"]
            .map(id => state.keyboards[id]
                ? {id: id, title: labels[id][0], meta: labels[id][1], keys: state.keyboards[id]}
                : state.keyboards.us && state.inputMethods.includes(id) && input[id]
                    ? {id: id, title: input[id], meta: "QWERTY", keys: state.keyboards.us} : null)
            .filter(row => row !== null);
    }
    readonly property string suggestedKeyboard: language === "zh_CN.utf8" ? "pinyin" : "us"
    readonly property var zoneChoices: state.zones.map(row => {
        const parts = row.id.split("/");
        const region = parts.slice(0, -1).join(" / ");
        return {id: row.id, title: (I18n.chinese ? row.titleZh : null) ?? parts[parts.length - 1].replace(/_/g, " "),
            detail: [(I18n.chinese ? row.countryZh : row.country) ?? region, row.abbr].filter(value => value).join(" · "),
            offsetMinutes: row.offsetMinutes, point: row.point};
    }).sort((a, b) => a.title.localeCompare(b.title))
    readonly property string localTime: state.zoneClock.id === zone
        ? ((language === "en_US.utf8" ? state.zoneClock.time12 : state.zoneClock.time24)
           || formatZoneTime(state.zoneClock.offsetMinutes))
        : Qt.formatTime(clock.date, Qt.DefaultLocaleShortDate)
    readonly property string greeting: I18n.tr("Welcome, %1").arg(username.trim())
    onLanguageChanged: I18n.language = language

    function send(action, values) {
        backend.write(JSON.stringify(Object.assign({action: action}, values ?? {})) + "\n");
    }
    function formatZoneTime(offsetMinutes) {
        const baseMs = state.zoneClock.utcMs || clock.date.getTime();
        const shifted = new Date(baseMs + offsetMinutes * 60000);
        const hour = shifted.getUTCHours();
        const minute = String(shifted.getUTCMinutes()).padStart(2, "0");
        if (language === "en_US.utf8")
            return I18n.tr("%1:%2 %3").arg(hour % 12 || 12).arg(minute).arg(hour >= 12 ? I18n.tr("PM") : I18n.tr("AM"));
        return String(hour).padStart(2, "0") + ":" + minute;
    }
    function change(next) {
        if (!next)
            return;
        if (next === "network")
            networkPage = "shown";
        if (next === "drivers") {
            visitedDrivers = true;
            returnToUpdates = false;
        }
        const forward = steps.indexOf(next) >= index;
        current = next;
        if (index > 0 || !forward)
            arrival.play(forward ? 1 : -1);
        scroll.contentY = 0;
        scroll.pinnedTop = -1;
        if (next === "network")
            send("scan");
        else if (next === "models" && !Object.keys(state.catalogue).length)
            send("models");
        else if (next === "location")
            send("zone", {zone: zone});
        else if (next === "drivers")
            send("openDrivers");
    }
    function advance() {
        if (current === "keyboard" && resume) {
            // Nobody can type a Latin account name on the Russian layout alone.
            const layout = state.inputMethods.includes(keyboard) ? "us" : keyboard === "ru" ? "us,ru" : keyboard;
            if (layout !== (Quickshell.env("XKB_DEFAULT_LAYOUT") || "us")) {
                send("useKeyboard", {layout: layout, options: keyboard === "ru" ? "grp:alt_shift_toggle" : "",
                    resume: {language: language, keyboard: keyboard}});
                return;
            }
        }
        if (current === "keyboard" && networkPage === "undecided" && connected)
            networkPage = "omitted";
        if (current === "network" && returnToUpdates && showsDrivers)
            change("drivers");
        else if (finishHere)
            finish();
        else
            change(steps[index + 1]);
    }
    function pickLanguage(value) {
        language = value;
        if (!keyboardChosen && keyboardChoices.some(row => row.id === suggestedKeyboard))
            keyboard = suggestedKeyboard;
        else if (!keyboard)
            keyboard = keyboardChoices[0]?.id ?? "";
    }
    function receive(message) {
        const previousWifi = state.wifiState;
        if (current === "models" && message.agentState === "saveFailed")
            scroll.pinWork();
        const saved = Object.assign({}, state.savedModels, message.savedModels ?? {}, message.appliedModels ?? {});
        state = Object.assign({}, state, message, {savedModels: saved});
        if (message.languages && !language) {
            const preferred = (Quickshell.env("LANG") ?? "").replace(/\.(utf-8)$/i, ".utf8");
            pickLanguage(state.languages.includes(preferred) ? preferred : "en_US.utf8");
        }
        if (message.keyboardReady) {
            Qt.quit();
            return;
        }
        if (resume?.keyboard && state.languages.length) {
            language = resume.language;
            keyboard = resume.keyboard;
            keyboardChosen = true;
            if (state.networkState !== "checking") {
                resume = {};
                if (current === "keyboard")
                    advance();
            }
        }
        if (message.localZone && !zone) {
            zone = state.zones.some(row => row.id === message.localZone) ? message.localZone : "UTC";
            send("zone", {zone: zone});
        }
        if (!local && current === "" && message.networkState) {
            if (connected)
                networkPage = "omitted";
            change(steps[0]);
        }
        if (current === "network" && previousWifi === "connecting" && message.wifiState === "idle")
            page.item.password = "";
        if (current === "models" && message.agentState === "saveFailed") {
            page.item.settle(message.appliedModels ?? {});
            page.item.openError(message.modelErrorModality);
        } else if (current === "models" && message.agentState === "saved") {
            send("discardModels");
            advance();
        }
        if (message.finishError) {
            authWindow.stop();
            phase = "setup";
            if (accountFieldError) {
                retryAccount = true;
                if (["invalidUsername", "usernameTaken"].includes(message.finishError))
                    rejectedName = username.trim().toLowerCase();
                change("account");
            }
        } else if (message.finished && phase === "working") {
            confirmation = "";
            if (!local) {
                Qt.quit();
            } else if (Greetd.available && message.login) {
                phase = "authenticating";
                authWindow.restart();
                Greetd.createSession(message.login);
            } else {
                failedSignIn();
            }
        }
    }
    function finish() {
        if (busy || (local && !validAccount) || !canFinish)
            return;
        state = Object.assign({}, state, {finishError: ""});
        phase = "working";
        authWindow.restart();
        if (!local) {
            send("finish");
            return;
        }
        const ime = state.inputMethods.includes(keyboard);
        send("finish", {
            username: username, password: password, avatar: avatar, locale: language,
            keyboard: ime ? "us" : keyboard, inputMethod: ime ? keyboard : "", zone: zone, light: light,
            crashReports: reports === "send"
        });
    }
    function clearError() {
        if (state.finishError)
            state = Object.assign({}, state, {finishError: ""});
    }
    function failedSignIn() {
        password = "";
        confirmation = "";
        phase = "signIn";
        authWindow.stop();
    }
    function continueSetup() {
        scroll.pinWork();
        if (current === "models") {
            state = Object.assign({}, state, {agentState: "saving", modelError: "", modelErrorModality: ""});
            send("saveModels", {entries: page.item.entries()});
        } else {
            advance();
        }
    }

    Component.onCompleted: {
        Quickshell.watchFiles = false;
        if (resume?.keyboard)
            current = "keyboard";
    }

    SystemClock { id: clock; precision: SystemClock.Minutes }
    Timer {
        interval: 30000
        repeat: true
        running: setup.current === "network" && !setup.busy && setup.state.wifiState !== "connecting"
        onTriggered: setup.send("scan")
    }
    Timer {
        interval: 2000
        repeat: true
        running: setup.current === "location" && setup.zone !== "" && !setup.busy
        onTriggered: setup.send("zone", {zone: setup.zone})
    }
    Connections {
        target: clock
        enabled: setup.local && setup.zone !== ""
        function onDateChanged() { setup.send("zone", {zone: setup.zone}); }
    }
    Timer {
        id: authWindow
        interval: 35000
        onTriggered: {
            if (setup.phase === "working") {
                setup.phase = "setup";
                setup.state = Object.assign({}, setup.state, {finishError: "setupFailed"});
                return;
            }
            const wasAuthenticating = setup.phase === "authenticating";
            setup.failedSignIn();
            if (wasAuthenticating && Greetd.state !== GreetdState.Inactive)
                Greetd.cancelSession();
        }
    }
    Connections {
        target: setup.local ? Greetd : null
        enabled: setup.phase === "authenticating" || setup.phase === "launching" || setup.phase === "welcomed"

        function onAuthMessage(message, error, responseRequired, echoResponse) {
            if (!responseRequired)
                return;
            if (echoResponse || setup.password === "" || setup.passwordSubmitted) {
                setup.failedSignIn();
                Greetd.cancelSession();
                return;
            }
            const answer = setup.password;
            setup.password = "";
            setup.passwordSubmitted = true;
            Greetd.respond(answer);
        }
        function onAuthFailure(message) { setup.failedSignIn(); }
        function onError(message) { setup.failedSignIn(); }
        function onReadyToLaunch() {
            if (!setup.passwordSubmitted) {
                setup.failedSignIn();
                Greetd.cancelSession();
                return;
            }
            setup.phase = "launching";
            Greetd.launch(["/usr/bin/systemd-cat", "--identifier=yuos-desktop",
                           "/usr/local/bin/yuos-display-session", "--desktop"], ["XDG_SESSION_TYPE=wayland"], false);
        }
        function onLaunched() {
            authWindow.stop();
            setup.phase = "welcomed";
        }
    }

    Process {
        id: backend
        running: true
        stdinEnabled: true
        command: ["/usr/bin/env", "-u", "GREETD_SOCK", "/usr/libexec/yuos-oobe", "--backend"]
        stdout: SplitParser { onRead: line => setup.receive(JSON.parse(line)) }
        onExited: () => {
            if (["setup", "working"].includes(setup.phase)) {
                setup.password = "";
                setup.confirmation = "";
                setup.phase = "setup";
                setup.state = Object.assign({}, setup.state, {backendUnavailable: true});
            }
        }
    }

    Controls.ApplicationWindow {
        id: window
        title: I18n.tr("Set up Yu OS")
        flags: Qt.FramelessWindowHint
        visibility: Window.FullScreen
        width: Screen.width || 1280
        height: Screen.height || 800
        color: "#f3f5f7"
        font.family: "Inter"
        font.pixelSize: 15
        font.letterSpacing: -0.09
        font.hintingPreference: Font.PreferNoHinting
        onClosing: event => event.accepted = !setup.local || ["signIn", "launching", "welcomed"].includes(setup.phase)

        readonly property real edge: Math.max(24, Math.min(80, width * 0.0625))
        readonly property real vEdge: Math.max(18, Math.min(48, height * 0.06))
        readonly property bool compact: width < 800

        Rectangle {
            anchors.fill: parent
            color: setup.light ? "#f3f5f7" : "#15181c"
            opacity: setup.handingOff ? 1 : 0
            Behavior on opacity { NumberAnimation { duration: setup.reduced ? 0 : 640 } }
        }
        Item {
            id: surface
            anchors.horizontalCenter: parent.horizontalCenter
            width: Math.min(1120, parent.width - 2 * window.edge)
            height: parent.height
            opacity: setup.handingOff ? 0 : 1
            visible: opacity > 0
            enabled: !setup.handingOff
            Behavior on opacity { NumberAnimation { duration: 200 } }

            Item {
                id: header
                anchors.top: parent.top
                anchors.topMargin: window.vEdge
                width: parent.width
                height: 32
                Row {
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 4
                    visible: setup.index >= 0
                    Accessible.role: Accessible.ProgressBar
                    Accessible.name: I18n.tr("Step %1 of %2").arg(setup.index + 1).arg(setup.steps.length)
                    Repeater {
                        model: setup.steps.length
                        Rectangle {
                            required property int index
                            width: index === setup.index ? 24 : 16
                            height: 4
                            radius: 2
                            color: index === setup.index ? "#005cfe" : index < setup.index ? "#0f1520" : "#d5dbe2"
                            Behavior on width {
                                NumberAnimation { duration: setup.reduced ? 0 : 280; easing.type: Easing.OutCubic }
                            }
                            Behavior on color { ColorAnimation { duration: setup.reduced ? 0 : 280 } }
                        }
                    }
                }
            }
            Item {
                id: body
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.top: header.bottom
                anchors.bottom: footer.top
                anchors.topMargin: Math.min(60, window.height * 0.075)
                anchors.bottomMargin: anchors.topMargin
                readonly property real gap: Math.min(80, width / 14)

                // Each step comes in from the side it lies on, the work from further out than the title.
                ParallelAnimation {
                    id: arrival
                    property int side: 1
                    function play(to: int): void {
                        if (setup.reduced)
                            return;
                        side = to;
                        restart();
                    }
                    NumberAnimation { target: title; property: "opacity"; from: 0; to: 1; duration: 240 }
                    NumberAnimation { target: titleSlide; property: "x"; from: 28 * arrival.side; to: 0; duration: 360; easing.type: Easing.OutCubic }
                    NumberAnimation { target: work; property: "opacity"; from: 0; to: 1; duration: 300 }
                    NumberAnimation { target: workSlide; property: "x"; from: 56 * arrival.side; to: 0; duration: 420; easing.type: Easing.OutCubic }
                }

                Text {
                    id: title
                    width: window.compact ? parent.width : Math.round(parent.width * 400 / 1120)
                    height: Math.max(window.compact ? 38 : 48, implicitHeight)
                    y: window.compact ? 0 : (parent.height - height) / 2
                    horizontalAlignment: Text.AlignHCenter
                    verticalAlignment: Text.AlignVCenter
                    wrapMode: Text.Wrap
                    color: "#0f1520"
                    font.family: "Inter Display"
                    font.pixelSize: window.compact ? 30 : 40
                    font.weight: Font.DemiBold
                    font.letterSpacing: window.compact ? -0.72 : -0.96
                    font.hintingPreference: Font.PreferNoHinting
                    text: setup.titles[setup.current] ?? I18n.tr("Set up Yu OS")
                    transform: Translate { id: titleSlide }
                }
                Flickable {
                    id: scroll
                    x: window.compact ? 0 : title.width + body.gap
                    width: parent.width - x
                    y: window.compact ? title.height + 16 : 0
                    height: Math.max(0, parent.height - y)
                    contentWidth: width
                    contentHeight: Math.max(height, work.implicitHeight)
                    boundsBehavior: Flickable.StopAtBounds
                    clip: contentHeight > height
                    property real pinnedTop: -1
                    function pinWork() {
                        if (pinnedTop < 0)
                            pinnedTop = work.y;
                    }
                    function settleTop() {
                        if (pinnedTop > work.spare)
                            pinnedTop = work.spare;
                    }
                    onHeightChanged: pinnedTop = -1
                    Controls.ScrollBar.vertical: Controls.ScrollBar {}

                    Column {
                        id: work
                        readonly property int spare: Math.max(0, scroll.height - implicitHeight)
                        y: scroll.pinnedTop < 0 ? Math.round(spare / 2) : Math.min(scroll.pinnedTop, spare)
                        width: scroll.width
                        spacing: 8
                        transform: Translate { id: workSlide }
                        // Layout can measure intermediate sizes while replacing an expanded form.
                        onSpareChanged: Qt.callLater(scroll.settleTop)
                        Loader {
                            id: page
                            width: work.width
                            sourceComponent: setup.components[setup.current] ?? null
                            enabled: !setup.busy && setup.phase !== "signIn"
                        }
                        Controls.Label {
                            width: work.width
                            visible: text !== ""
                            wrapMode: Text.Wrap
                            color: "#c0321f"
                            text: {
                                                if (setup.phase === "signIn")
                                                    return I18n.tr("Your account is ready, but automatic sign-in didn't finish. Sign in with your password.");
                                if (setup.state.backendUnavailable)
                                    return I18n.tr("Setup is unavailable. Restart this computer to try again.");
                                return "";
                            }
                        }
                    }
                }
            }
            RowLayout {
                id: footer
                anchors.bottom: parent.bottom
                anchors.bottomMargin: window.vEdge
                width: parent.width
                height: 44
                spacing: 8

                SetupButton {
                    Layout.leftMargin: -6
                    visible: (setup.index > 0 || setup.returnToUpdates) && setup.phase !== "signIn"
                    enabled: !setup.busy
                    kind: "back"
                    symbol: "left"
                    text: I18n.tr("Back")
                    onClicked: {
                        if (setup.current === "models")
                            setup.send("discardModels");
                        setup.clearError();
                        setup.change(setup.current === "network" && setup.returnToUpdates && setup.showsDrivers
                                     ? "drivers" : setup.steps[setup.index - 1]);
                    }
                }
                Item { Layout.fillWidth: true }
                SetupHint {
                    Layout.maximumWidth: Math.max(0, footer.width - 235)
                    Layout.rightMargin: 12
                    error: true
                    text: {
                        const error = setup.state.finishError;
                        if (!error || setup.accountFieldError)
                            return "";
                        if (error === "updatesPending")
                            return I18n.tr("Install required drivers before continuing.");
                        return setup.local ? I18n.tr("Couldn't create your account. Try again.")
                                           : I18n.tr("Couldn't finish setup. Try again.");
                    }
                }
                SetupButton {
                    visible: setup.current === "models" && setup.phase !== "signIn"
                    enabled: !setup.busy && !setup.state.backendUnavailable
                    text: I18n.tr("Set up later")
                    onClicked: {
                        setup.send("discardModels");
                        setup.advance();
                    }
                }
                SetupButton {
                    id: next
                    objectName: "setupContinue"
                    visible: setup.index >= 0
                    kind: setup.current === "network" && !setup.connected ? "secondary" : "primary"
                    busy: setup.state.agentState === "saving"
                    reduceMotion: setup.reduced
                    enabled: setup.phase === "signIn" || (!setup.busy && !setup.state.backendUnavailable
                        && (setup.current !== "language" || !!setup.language)
                        && (setup.current !== "keyboard" || (!!setup.keyboard && setup.state.networkState !== "checking"))
                        && (setup.current !== "models" || (!setup.oauthBusy && setup.state.agentState !== "loading"))
                        && (setup.current !== "account" || setup.validAccount)
                        && (setup.current !== "location" || !!setup.zone)
                        && (setup.current !== "reports" || !!setup.reports)
                        && (!setup.finishHere || (setup.canFinish && (!setup.local || setup.validAccount))))
                    text: setup.phase === "signIn" ? I18n.tr("Go to sign-in")
                        : setup.state.agentState === "saving" ? I18n.tr("Saving…")
                        : setup.current === "network" && !setup.connected ? I18n.tr("Continue offline")
                        : setup.finishHere && setup.current !== "models" ? I18n.tr("Finish setup")
                        : I18n.tr("Continue")
                    onClicked: setup.phase === "signIn" ? Qt.quit() : setup.continueSetup()
                }
            }
        }

        SetupWelcome {
            anchors.fill: parent
            headerX: surface.x
            headerY: window.vEdge + 4
            active: setup.handingOff
            acknowledged: setup.phase === "welcomed"
            light: setup.light
            reduceMotion: setup.reduced
            greeting: setup.greeting
            clock: setup.localTime
            onFinished: Qt.quit()
        }
    }

    Component {
        id: languagePage
        SetupChoices {
            items: setup.languageChoices
            selected: setup.language
            onChoose: value => setup.pickLanguage(value)
        }
    }
    Component {
        id: keyboardPage
        SetupKeyboard {
            layouts: setup.keyboardChoices
            selected: setup.keyboard
            preferred: setup.suggestedKeyboard
            reduceMotion: setup.reduced
            onChoose: value => {
                setup.keyboard = value;
                setup.keyboardChosen = true;
            }
        }
    }
    Component {
        id: wifiPage
        SetupNetwork {
            snapshot: setup.state
            onBeforeSelection: scroll.pinWork()
            onClearFailure: setup.state = Object.assign({}, setup.state, {wifiState: "idle"})
            onConnectTo: (name, password) => {
                setup.state = Object.assign({}, setup.state, {wifiState: "connecting", wifiName: name});
                setup.send("wifi", {network: name, password: password});
            }
        }
    }
    Component {
        id: modelPage
        SetupModels {
            snapshot: setup.state
            canOpenLinks: !setup.local
            reduceMotion: setup.reduced
            onRequest: action => setup.send(action)
            onBeforeExpansion: scroll.pinWork()
            onClearSaveError: setup.state = Object.assign({}, setup.state, {
                agentState: "idle", modelError: "", modelErrorModality: ""
            })
            onReveal: item => {
                const y = item.mapToItem(scroll.contentItem, 0, 0).y;
                scroll.contentY = Math.max(0, Math.min(y, scroll.contentHeight - scroll.height));
            }
        }
    }
    Component {
        id: accountPage
        SetupAccount {
            avatar: setup.avatar
            username: setup.username
            password: setup.password
            confirmation: setup.confirmation
            error: setup.nameRejected ? "usernameTaken" : setup.state.finishError
            onBeforeValidation: scroll.pinWork()
            onChooseAvatar: value => { setup.avatar = value; setup.clearError(); }
            onEditName: value => { setup.username = value; setup.clearError(); }
            onEditPassword: value => { setup.password = value; setup.clearError(); }
            onEditConfirmation: value => setup.confirmation = value
            onSubmit: if (next.enabled) setup.advance()
        }
    }
    Component {
        id: locationPage
        SetupLocation {
            choices: setup.zoneChoices
            selected: setup.zone
            clock: setup.state.zoneClock
            localTime: setup.localTime
            formatTime: offset => setup.formatZoneTime(offset)
            onChoose: value => { setup.zone = value; setup.send("zone", {zone: value}); }
        }
    }
    Component {
        id: reportsPage
        SetupReports {
            selected: setup.reports
            onChoose: value => setup.reports = value
        }
    }
    Component {
        id: appearancePage
        SetupAppearance {
            light: setup.light
            onChoose: value => setup.light = value
        }
    }
    Component {
        id: updatePage
        SetupSystemUpdate {
            driverPhase: setup.state.driverPhase
            unavailable: !!setup.state.updateError
            canConnect: setup.networkIssue && setup.state.networkState !== "online" && !setup.state.updateRequest
            canRetry: setup.retryUpdate && !setup.state.updateRequest && setup.phase === "setup"
            reduceMotion: setup.reduced
            onConnectRequested: {
                setup.returnToUpdates = true;
                setup.change("network");
            }
            onRetryRequested: {
                setup.clearError();
                setup.send("retryDrivers");
            }
        }
    }
}
