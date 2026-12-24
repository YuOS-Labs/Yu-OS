import QtQuick
import qs.services

// A line drawing on a 16 pixel grid. As a picture it costs a menu far less than a Shape
// for every row.
Image {
    id: root

    required property string drawing
    property color color: Quiet.ink
    property real size: 16
    property real weight: 1.5
    // SVG has no #aarrggbb.
    readonly property string ink: `rgb(${Math.round(color.r * 255)},${Math.round(color.g * 255)},${Math.round(color.b * 255)})`

    width: size
    height: size
    sourceSize: Qt.size(size, size)
    source: drawing === "" ? "" : `data:image/svg+xml;utf8,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="${drawing}" fill="none" stroke="${ink}" stroke-opacity="${color.a}" stroke-width="${weight}" stroke-linecap="round" stroke-linejoin="round"/></svg>`)}`
}
