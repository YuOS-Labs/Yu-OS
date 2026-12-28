import QtQuick
import Quickshell
import Quickshell.Io
import Caelestia.Config
import Caelestia.State
import qs.services

// What the lock screen shows of this session. It is a separate program without
// access to the session bus, and reads this from the runtime directory in memory.
Scope {
    id: root

    readonly property string cover: `${ScreenLock.runtime}/yuos-lock-cover`
    readonly property int visibility: GlobalConfig.notifs.lockScreen
    readonly property bool quiet: visibility === NotifsLockScreen.Off || PersistentState.doNotDisturb
    readonly property var alarms: Notifs.notClosed.filter(n => n.alarm)
    readonly property var notifications: [
        ...alarms, ...(quiet ? [] : Notifs.notClosed.filter(n => !n.alarm && n.time >= ScreenLock.since
            && Quiet.notificationsMutedUntil(n.appName) === 0))
    ].slice(0, 50).map(n => {
        const shown = visibility === NotifsLockScreen.Full && !n.hidden || n.alarm;
        return {
            icon: `${Quiet.appIcon(n.appId, n.appName)}`, time: n.time,
            title: shown && plain(n.summary) || n.appName, body: shown ? plain(n.body) : "",
            actions: n.alarm ? n.actions.map(a => ({ id: a.identifier, text: a.text })) : []
        };
    })
    readonly property string artUrl: Players.getArtUrl(Players.active)
    property string art: ""
    readonly property var media: Players.active ? {
        player: Players.active.dbusName.replace("org.mpris.MediaPlayer2.", ""),
        title: Players.active.trackTitle, artist: Players.active.trackArtist,
        playing: Players.active.isPlaying, art: art,
        previous: Players.active.canGoPrevious, next: Players.active.canGoNext
    } : null

    function plain(text: string): string {
        return text.replace(/<[^>]*>/g, "").replace(/\s+/g, " ").trim().slice(0, 300);
    }

    // Players often link their cover on the web; the lock screen only opens local files.
    function fetchArt(): void {
        art = artUrl.startsWith("file:///") ? artUrl : "";
        if (ScreenLock.locked && artUrl.startsWith("https://")) {
            download.url = artUrl;
            download.running = true;
        }
    }

    onArtUrlChanged: fetchArt()

    Connections {
        target: ScreenLock
        function onLockedChanged(): void {
            root.fetchArt();
        }
    }

    Process {
        id: download

        property string url
        command: ["/usr/bin/curl", "-fsSL", "--proto", "=https", "--max-time", "15", "--max-filesize", "5M",
                  "-o", root.cover, url]
        onExited: exitCode => {
            if (url !== root.artUrl)
                root.fetchArt();
            else if (exitCode === 0)
                root.art = `file://${root.cover}#${encodeURIComponent(url)}`;
        }
    }

    // The lock screen answers an alarm here.
    FileView {
        path: `${ScreenLock.runtime}/yuos-lock-action`
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: {
            if (!ScreenLock.locked || !text())
                return;
            const answer = JSON.parse(text());
            root.alarms.find(n => n.time === answer.time)?.actions.find(a => a.identifier === answer.action)?.invoke();
        }
    }

    FileView {
        readonly property string feed: ScreenLock.locked
            ? JSON.stringify({ notifications: root.notifications, media: root.media }) : ""

        path: `${ScreenLock.runtime}/yuos-lock-feed.json`
        preload: false
        printErrors: false
        // Nothing of the session is kept here while it is unlocked.
        onFeedChanged: setText(feed)
    }
}
