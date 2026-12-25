pragma Singleton

import QtQuick
import Quickshell
import Quickshell.Io
import Caelestia.Config
import Caelestia.Models
import qs.services
import qs.utils

Searcher {
    id: root

    readonly property string currentNamePath: `${Paths.state}/wallpaper/path.txt`
    property bool videoSound
    property var videoClips: ({})
    readonly property string cacheDir: `${Quickshell.env("HOME") || ""}/.cache/yuos`
    readonly property string activeSpacePath: `${cacheDir}/active-space`
    readonly property string spaceWallpapersPath: `${cacheDir}/space-wallpapers.json`
    readonly property list<string> smartArg: GlobalConfig.services.smartScheme ? [] : ["--no-smart"]
    readonly property string systemWallpaper: "/usr/share/backgrounds/yuos/yuos-default.jpg"

    property bool showPreview: false
    property int activeWorkspaceId: 1
    property var spaceWallpapers: ({})
    property bool pathChangedByWatch: false
    readonly property string current: showPreview ? previewPath : forWorkspace(activeWorkspaceId)
    property string previewPath
    property string actualCurrent
    property bool previewColourLock
    property bool pendingPreviewClear

    function forWorkspace(wsId: int): string {
        const key = String(wsId > 0 ? wsId : 1);
        const mapped = spaceWallpapers ? spaceWallpapers[key] : "";
        if (typeof mapped === "string" && mapped.length > 0)
            return mapped;
        return actualCurrent || systemWallpaper;
    }

    function isVideo(path: string): bool {
        return /\.(mp4|webm|mkv|mov|avi)$/i.test(path);
    }

    // The picture Mission Control and Launchpad draw a desktop with. A video's is the frame it starts on.
    function urlForWorkspace(wsId: int): string {
        const raw = `${forWorkspace(wsId) || ""}`.trim();
        if (isVideo(raw))
            return firstFrames.instances.find(frame => frame.modelData.video === raw)?.url ?? "";
        return !raw || raw.startsWith("file://") ? raw : `file://${raw}`;
    }

    function setWallpaperForWorkspace(wsId: int, path: string): void {
        const clean = `${path || ""}`.trim();
        if (!clean)
            return;
        const key = String(wsId > 0 ? wsId : 1);
        const next = Object.assign({}, spaceWallpapers || {});
        if (next[key] === clean)
            return;
        next[key] = clean;
        spaceWallpapers = next;
        spaceWallpapersFile.setText(JSON.stringify(next));
    }

    function removeWorkspaceWallpaper(wsId: int): void {
        const key = String(wsId);
        if (!spaceWallpapers || !(key in spaceWallpapers))
            return;
        const next = Object.assign({}, spaceWallpapers);
        delete next[key];
        spaceWallpapers = next;
        spaceWallpapersFile.setText(JSON.stringify(next));
    }

    function reorderWorkspaceWallpapers(oldIds: var, newIds: var): void {
        if (!Array.isArray(oldIds) || !Array.isArray(newIds) || oldIds.length !== newIds.length)
            return;
        if (!spaceWallpapers || Object.keys(spaceWallpapers).length === 0)
            return;
        const next = Object.assign({}, spaceWallpapers);
        const snap = [];
        for (let i = 0; i < oldIds.length; ++i) {
            const k = String(oldIds[i]);
            snap.push((k in spaceWallpapers) ? spaceWallpapers[k] : "");
            delete next[k];
        }
        for (let i = 0; i < newIds.length; ++i) {
            if (snap[i])
                next[String(newIds[i])] = snap[i];
        }
        spaceWallpapers = next;
        spaceWallpapersFile.setText(JSON.stringify(next));
    }

    function getCategoryFor(w: FileSystemEntry): string {
        let category = w.parentDir.slice(Paths.wallsdir.length + 1);
        if (category.includes("/"))
            category = category.slice(0, category.indexOf("/"));
        return category;
    }

    function setRandom(): void {
        Quickshell.execDetached(["caelestia", "wallpaper", "-r", ...smartArg]);
    }

    function setWallpaper(path: string): void {
        setWallpaperForWorkspace(activeWorkspaceId, path);
        actualCurrent = path;
        Quickshell.execDetached(["caelestia", "wallpaper", "-f", path, ...smartArg]);
    }

    function preview(path: string): void {
        previewPath = path;
        showPreview = true;

        if (Colours.scheme === "dynamic")
            getPreviewColoursProc.running = true;
    }

    function stopPreview(): void {
        showPreview = false;
        if (previewColourLock)
            pendingPreviewClear = true;
        else
            Colours.showPreview = false;
    }

    onPreviewColourLockChanged: {
        if (!previewColourLock && pendingPreviewClear)
            Colours.showPreview = false;
    }

    list: wallpapers.entries
    key: "relativePath"
    useFuzzy: GlobalConfig.launcher.useFuzzy.wallpapers
    extraOpts: useFuzzy ? ({}) : ({
            forward: false
        })

    IpcHandler {
        function get(): string {
            return root.current;
        }

        function set(path: string): void {
            root.setWallpaper(path);
        }

        function setForWorkspace(wsId: int, path: string): void {
            root.setWallpaperForWorkspace(wsId, path);
        }

        function getForWorkspace(wsId: int): string {
            return root.forWorkspace(wsId);
        }

        function list(): string {
            return root.list.map(w => w.path).join("\n");
        }

        target: "wallpaper"
    }

    FileView {
        id: activeSpaceFile
        path: root.activeSpacePath
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: {
            const n = parseInt(text().trim(), 10);
            if (!isNaN(n) && n >= 1)
                root.activeWorkspaceId = n;
        }
    }

    FileView {
        id: spaceWallpapersFile
        path: root.spaceWallpapersPath
        watchChanges: true
        printErrors: false
        atomicWrites: false
        onFileChanged: reload()
        onLoaded: {
            try {
                const parsed = JSON.parse(text());
                if (parsed && typeof parsed === "object" && !Array.isArray(parsed))
                    root.spaceWallpapers = parsed;
            } catch (error) {}
        }
    }

    FileView {
        path: `${Paths.state}/wallpaper/video.json`
        watchChanges: true
        printErrors: false
        onFileChanged: reload()
        onLoaded: {
            try {
                const parsed = JSON.parse(text());
                root.videoSound = parsed.sound === true;
                root.videoClips = parsed.clips ?? {};
            } catch (error) {}
        }
    }

    // Each video's starting frame, saved once when the video is chosen.
    Variants {
        id: firstFrames

        model: [...new Set([root.actualCurrent, ...Object.values(root.spaceWallpapers)])]
            .filter(path => root.isVideo(path))
            .map(video => ({ video, start: root.videoClips[video]?.[0] ?? 0 }))

        Process {
            required property var modelData
            readonly property string picture: `${root.cacheDir}/first-frames/${Qt.md5(JSON.stringify(modelData))}.jpg`
            property string url

            running: true
            command: ["/usr/bin/python3", Quickshell.shellPath("utils/scripts/first_frame.py"), modelData.video, modelData.start, picture]
            onExited: exitCode => {
                if (exitCode === 0)
                    url = `file://${picture}`;
            }
        }
    }

    FileView {
        path: root.currentNamePath
        watchChanges: true
        printErrors: false
        onFileChanged: {
            root.pathChangedByWatch = true;
            reload();
        }
        onLoaded: {
            const wall = text().trim();
            const userChanged = root.pathChangedByWatch;
            root.pathChangedByWatch = false;
            // Older releases could persist the bundled default as a selection.
            if (wall === Quickshell.shellPath("assets/wallpaper.webp")) {
                root.actualCurrent = root.systemWallpaper;
                // Let FileView finish its read before starting a write.
                Qt.callLater(() => {
                    if (root.actualCurrent === root.systemWallpaper && text().trim() === wall)
                        setText(root.systemWallpaper);
                });
            } else if (wall) {
                if (userChanged) {
                    // Apply wallpaper changes from Settings to the currently active desktop space.
                    root.setWallpaperForWorkspace(root.activeWorkspaceId, wall);
                } else {
                    root.actualCurrent = wall;
                }
            } else {
                root.setWallpaper(root.systemWallpaper);
            }
            root.previewColourLock = false;
        }
        onLoadFailed: {
            root.pathChangedByWatch = false;
            root.actualCurrent = root.systemWallpaper;
            // Nothing is saved yet on a new account, not even the directory, so
            // the watch sees nothing. Saving the default creates both, and Settings
            // then changes a file the watch can follow.
            Qt.callLater(() => setText(root.systemWallpaper));
            root.previewColourLock = false;
        }
        // A watch only starts on a file or directory that exists.
        onSaved: {
            watchChanges = false;
            watchChanges = true;
        }
        onSaveFailed: error => console.warn("Could not save the wallpaper path:", error)
    }

    FileSystemModel {
        id: wallpapers

        recursive: true
        path: Paths.wallsdir
        filter: FileSystemModel.Images | FileSystemModel.Videos
    }

    Process {
        id: getPreviewColoursProc

        command: ["caelestia", "wallpaper", "-p", root.previewPath, ...root.smartArg]
        stdout: StdioCollector {
            onStreamFinished: {
                Colours.load(text, true);
                Colours.showPreview = true;
            }
        }
    }
}
