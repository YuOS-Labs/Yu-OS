import QtQuick
import QtQuick.Window

Image {
    id: root

    property string name
    property string markup: `<path d="${paths[name]}"/>`
    property color ink: "#f4f8ff"
    readonly property var paths: ({
        power: "M12 3.5v8.2M6.9 6.8a7.2 7.2 0 1 0 10.2 0",
        restart: "M12 4.8a7.2 7.2 0 1 1-7.2 7.2M4.8 7.6V12h4.4",
        sleep: "M19.5 14.2A7.8 7.8 0 1 1 9.8 4.5a6.2 6.2 0 0 0 9.7 9.7z",
        check: "M5 12.6l4.3 4.3L19 7.2",
        play: "M8 5.5v13l10.5-6.5z",
        pause: "M8.5 5.5v13M15.5 5.5v13",
        next: "M6 6v12l9-6zM18 6v12",
        previous: "M18 6v12l-9-6zM6 6v12",
        bell: "M6 16.5h12l-1.6-2.4V10a4.4 4.4 0 0 0-8.8 0v4.1zM10.2 19.4a2 2 0 0 0 3.6 0",
        music: "M9 17.5V6l10-2v11.5M9 17.5a2.6 2.6 0 1 1-5.2 0 2.6 2.6 0 0 1 5.2 0zM19 15.5a2.6 2.6 0 1 1-5.2 0 2.6 2.6 0 0 1 5.2 0z"
    })
    height: width
    sourceSize.width: Math.ceil(width * (Window.window?.devicePixelRatio ?? 1))
    source: "data:image/svg+xml;utf8," + encodeURIComponent(
        `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="${ink}" stroke-width="${name === "check" ? 2.6 : 1.7}" stroke-linecap="round" stroke-linejoin="round">${markup}</svg>`)
}
