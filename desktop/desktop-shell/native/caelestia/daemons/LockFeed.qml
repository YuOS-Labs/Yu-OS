import QtQuick
import Quickshell
import Quickshell.Io
import Quickshell.Services.Notifications
import Caelestia.Config
import Caelestia.State
import qs.services

// What the lock screen shows of this session. It is a separate program without
// access to the session bus, and reads this from the runtime directory in memory.
Scope {
    id: root

    readonly property string cover: `${ScreenLock.runtime}/yuos-lock-cover`
    readonly property int visibility: GlobalConfig.notifs.lockScreen
    readonly property var notifications: visibility === NotifsLockScreen.Off ? []
        : Notifs.notClosed.filter(n => n.time >= ScreenLock.since
            && (!PersistentState.doNotDisturb || n.remote?.urgency === NotificationUrgency.Critical)).slice(0, 50).map(n => ({
            app: n.appName, time: n.time,
            text: visibility === NotifsLockScreen.Full
                ? [n.summary, n.body].map(part => part.replace(/<[^>]*>/g, "").replace(/\s+/g, " ").trim())
                    .filter(part => part).join(" · ").slice(0, 300) : ""
        }))
    readonly property string artUrl: Players.getArtUrl(Players.active)
    property string art: ""
    readonly property var media: Players.active ? {
        player: Players.active.dbusName.replace("org.mpris.MediaPlayer2.", ""),
        title: Players.active.trackTitle, artist: Players.active.trackArtist,
        playing: Players.active.isPlaying, art: art,
        previous: Players.active.canGoPrevious, next: Players.active.canGoNext
    } : null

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
