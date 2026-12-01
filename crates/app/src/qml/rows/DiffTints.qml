import QtQuick
import org.kde.kirigami as Kirigami

// Behind a diff's text: a tint over each run of lines it took out or put
// in, all the rows they wrap to included. Lies under `edit`, as wide.
Item {
    id: tints

    required property TextEdit edit
    // `[{first, count, added}]`, by line (`change::runs`).
    property var runs: []

    readonly property int count: repeater.count
    function tint(index) {
        return repeater.itemAt(index)
    }

    // Where each line starts in the text.
    readonly property var starts: {
        const out = [0]
        const text = edit.text
        for (let at = text.indexOf("\n"); at >= 0; at = text.indexOf("\n", at + 1))
            out.push(at + 1)
        return out
    }

    height: edit.height

    Repeater {
        id: repeater

        model: tints.runs

        Rectangle {
            required property var modelData
            readonly property bool added: modelData.added

            // The text and the runs change one after the other: a run may
            // for a moment reach past the end, and nothing past the end is
            // looked up.
            function lineY(line) {
                tints.edit.contentHeight
                tints.edit.width
                const start = line < tints.starts.length ? tints.starts[line] : -1
                return start < 0 || start > tints.edit.length ? tints.edit.height : tints.edit.positionToRectangle(start).y
            }
            readonly property real lineTop: lineY(modelData.first)
            readonly property real lineBottom: lineY(modelData.first + modelData.count)

            y: lineTop
            width: tints.width
            height: Math.max(0, lineBottom - lineTop)
            color: Qt.alpha(added ? Kirigami.Theme.positiveBackgroundColor : Kirigami.Theme.negativeBackgroundColor, 0.6)
        }
    }
}
