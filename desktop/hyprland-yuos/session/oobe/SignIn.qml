import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Networking
import Quickshell.Services.UPower
import "zh_CN.js" as Chinese

// Everything the login screen and the lock screen share. Each display shows a
// SignInScene of this one state; greeter.qml and lock.qml only check passwords.
Scope {
    id: root

    // The account whose desktop is locked, or -1 on the login screen.
    property int lockedUid: -1
    // Each account carries its logind session while its desktop is running here.
    property var accounts: []
    property string selected: ""
    property bool otherAccount: false
    property string otherName: ""
    property string password: ""
    property string notice: ""
    property string prompt: ""
    property bool busy: false
    property bool responding: false
    property bool echo: false
    property bool rejected: false
    property int failures: 0
    property bool capsLock: false
    property string submitted: ""
    // Whether the password service can take a new attempt.
    property bool available: true
    property bool listed: locked
    // What the account shows here, published by yuos-sign-in-profile.
    readonly property int shownUid: locked ? lockedUid : selectedAccount?.uid ?? -1
    readonly property string published: shownUid < 0 ? "" : `/var/lib/yuos/sign-in/${shownUid}`
    property var profile: ({})
    property int profileUid: -1
    readonly property bool ready: listed && profileUid === shownUid
    // The lock screen runs without the desktop's environment.
    readonly property string language: /^LANG="?zh/m.test(systemLocale.text()) ? "zh_CN" : "en_US"
    readonly property bool twentyFourHour: typeof profile.twentyFourHour === "boolean" ? profile.twentyFourHour
        : !/a/i.test(Qt.locale(language).timeFormat(Locale.ShortFormat))
    readonly property string date: Qt.locale(language).toString(now, language === "zh_CN" ? "M月d日 dddd" : "dddd, MMMM d")
    readonly property string time: clockText(now)
    property string powerError: ""
    // Whether the reader accepts a finger instead of the password.
    property bool fingerprint: false
    readonly property bool powerPending: power.running
    readonly property bool locked: lockedUid >= 0
    readonly property date now: clock.date
    readonly property var selectedAccount: otherAccount ? null
        : accounts.find(account => account.username === selected) ?? null
    readonly property string username: otherAccount ? otherName.trim() : selectedAccount?.username ?? ""
    readonly property bool desktopsOpen: accounts.some(account => account.session)
    readonly property bool picksPerson: !otherAccount && (accounts.length > 1 || (!locked && desktopsOpen))
    readonly property bool asksPassword: otherAccount || !(selectedAccount ? opensAlone(selectedAccount) : !locked)
    readonly property bool canSubmit: available && !busy && password !== "" && (locked || username !== "")
    readonly property bool canChoose: !busy && !responding
    // What the locked desktop reports: new notifications and the current player.
    property var feed: ({})
    readonly property var notifications: feed.notifications ?? []
    readonly property var media: feed.media ?? null
    readonly property var powerActions: [
        {name: tr("Sleep"), icon: "sleep", method: "Suspend"},
        {name: tr("Shut down"), icon: "power", method: "PowerOff"},
        {name: tr("Restart"), icon: "restart", method: "Reboot"}
    ]

    readonly property var battery: UPower.displayDevice.ready && UPower.displayDevice.isPresent
        ? UPower.displayDevice : null
    readonly property var connection: Networking.devices.values.find(device => device.connected) ?? null
    readonly property bool wired: connection?.type === DeviceType.Wired
    readonly property real signalStrength: connection?.networks?.values.find(network => network.connected)?.signalStrength ?? 0

    signal authenticate
    signal respond(string answer)
    // That account's desktop, or its login, asks for the password itself.
    signal open(var account)
    signal entryRequested
    signal mediaRequested(string command)
    signal alarmAnswered(double time, string action)

    function clockText(at: date): string {
        const hours = at.getHours();
        return (twentyFourHour ? `${hours}`.padStart(2, "0") : hours % 12 || 12)
            + ":" + `${at.getMinutes()}`.padStart(2, "0");
    }

    function tr(text: string): string {
        return Chinese.tr(language, text);
    }

    function opensAlone(account): bool {
        return locked ? account.uid !== lockedUid : !!account.session;
    }

    function show(state): void {
        accounts = !locked || state.on_screen ? state.accounts
            : state.accounts.filter(account => account.uid === lockedUid);
        if (locked) {
            if (!selectedAccount)
                reset(accounts.find(account => account.uid === lockedUid)?.username ?? "");
        } else if (canChoose && (state.select !== null || (!otherAccount && !selectedAccount))) {
            // A name was chosen elsewhere, or this screen opens again: start fresh.
            password = "";
            reset((accounts.find(account => account.username === state.select)
                   ?? accounts.find(account => !account.session))?.username ?? "", accounts.length === 0);
        }
        listed = true;
    }

    function readProfile(text: string): void {
        try {
            profile = JSON.parse(text) ?? {};
        } catch (error) {
            profile = {};
        }
        profileUid = shownUid;
    }

    function reset(username: string, other = false): void {
        if (other || otherAccount || username !== selected)
            failures = 0;
        otherAccount = other;
        selected = username;
        notice = "";
        rejected = false;
        entryRequested();
    }

    function choose(account): void {
        if (!canChoose || !account)
            return;
        password = "";
        reset(account.username);
        if (opensAlone(account))
            open(account);
    }

    function step(offset: int): void {
        const index = accounts.findIndex(account => account.username === selected) + offset;
        if (canChoose && index >= 0 && index < accounts.length)
            selected = accounts[index].username;
    }

    function submit(): void {
        if (!canSubmit)
            return;
        const running = accounts.find(account => account.username === username && opensAlone(account));
        if (running && !responding) {
            choose(running);
            return;
        }
        const answer = password;
        password = "";
        notice = "";
        rejected = false;
        busy = true;
        if (responding) {
            responding = false;
            prompt = "";
            respond(answer);
        } else {
            submitted = answer;
            authenticate();
        }
    }

    // One PAM message. The typed password answers the first hidden question.
    function ask(message: string, responseRequired: bool, visible: bool): void {
        const answer = submitted;
        if (!responseRequired) {
            notice = message;
        } else if (!visible && answer !== "") {
            submitted = "";
            respond(answer);
        } else {
            submitted = "";
            echo = visible;
            prompt = message;
            responding = true;
            busy = false;
            entryRequested();
        }
    }

    function fail(message: string, wrongPassword: bool): void {
        submitted = "";
        password = "";
        prompt = "";
        responding = false;
        busy = false;
        rejected = wrongPassword;
        notice = message;
        if (wrongPassword && ++failures >= 3 && typeof profile.hint === "string" && profile.hint)
            notice += "\n" + tr("Hint: %1").arg(profile.hint.slice(0, 200));
        entryRequested();
    }

    function requestPower(action): void {
        if (powerPending)
            return;
        powerError = "";
        power.command = ["/usr/bin/busctl", "--system", "--allow-interactive-authorization=no", "call",
                         "org.freedesktop.login1", "/org/freedesktop/login1",
                         "org.freedesktop.login1.Manager", action.method, "b", "false"];
        power.running = true;
    }

    SystemClock {
        id: clock
        precision: SystemClock.Minutes
    }

    FileView {
        id: systemLocale

        path: "/etc/locale.conf"
        blockLoading: true
        printErrors: false
    }

    FileView {
        path: root.published && `${root.published}/profile.json`
        // The lock covers the desktop with its first frame.
        blockLoading: root.locked
        printErrors: false
        onLoaded: root.readProfile(text())
        onLoadFailed: root.readProfile("{}")
        onPathChanged: {
            if (path === "")
                root.readProfile("{}");
        }
    }

    Process {
        running: true
        command: ["/usr/libexec/yuos-oobe", "--accounts", "--watch"]
        stdout: SplitParser {
            onRead: line => root.show(JSON.parse(line))
        }
    }

    Process {
        id: power
        stderr: StdioCollector {
            id: powerFailure
        }
        // For example, someone else's desktop is still open.
        onExited: exitCode => root.powerError = exitCode === 0 ? ""
            : /interactive auth/i.test(powerFailure.text) ? tr("Needs an administrator. Sign in first.")
            : powerFailure.text.replace(/^Call failed:\s*/, "").trim()
    }
}
