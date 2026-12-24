import QtQuick

Text {
    property int size: 20
    property real fill: 1

    font.family: "Material Symbols Rounded"
    font.pixelSize: size
    font.variableAxes: ({ FILL: fill, wght: 500 })
    textFormat: Text.PlainText
}
