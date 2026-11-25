import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami

// A project's icon: the first letter of its title on a square of its own
// colour. The colours are eight hues, lighter on a dark theme and darker
// on a light one, so that each reads on the window.
Rectangle {
    id: tile

    // The project's title; its first letter is shown.
    property string title: ""
    // 0 to 7; -1: no colour (a neutral square).
    property int colorIndex: -1
    property real size: Kirigami.Units.iconSizes.small

    readonly property var hues: [0, 25, 48, 110, 172, 212, 272, 328]
    readonly property var names: ["Red", "Orange", "Yellow", "Green", "Teal", "Blue", "Purple", "Pink"]
    readonly property bool darkTheme: Kirigami.ColorUtils.brightnessForColor(Kirigami.Theme.backgroundColor) === Kirigami.ColorUtils.Dark

    // The colour of a tile with colour `index`.
    function colorOf(index) {
        if (index < 0 || index >= hues.length)
            return Kirigami.Theme.disabledTextColor
        return Qt.hsla(hues[index] / 360, darkTheme ? 0.62 : 0.55, darkTheme ? 0.62 : 0.42, 1)
    }

    implicitWidth: size
    implicitHeight: size
    radius: Math.max(2, size / 5)
    color: colorOf(colorIndex)

    QQC2.Label {
        anchors.centerIn: parent
        textFormat: Text.PlainText
        text: tile.title.trim().length > 0 ? tile.title.trim()[0].toUpperCase() : "?"
        color: tile.darkTheme ? Qt.rgba(0, 0, 0, 0.82) : "white"
        font.bold: true
        font.pixelSize: tile.size * 0.62
    }
}
