import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import kapelle

// Under an opened file change: the lines it took out, red, and put in,
// green, between the ones it kept. The text is the diff as it is, `+` and
// `-` included, so the chat's selection copies what is shown.
ChatRow {
    id: row

    selectable: edit

    readonly property int hiddenLines: row.extra && row.extra.hiddenLines !== undefined ? row.extra.hiddenLines : 0

    // The lines taken out or put in, by where they start in the text and
    // where the next line does (-1 for none); a unified diff's `---` and
    // `+++` headers aren't changes.
    readonly property var changed: {
        const out = []
        let start = 0
        for (const line of row.text.split("\n")) {
            const next = start + line.length + 1
            const sign = line.charAt(0)
            if ((sign === "+" || sign === "-") && !line.startsWith("+++ ") && !line.startsWith("--- "))
                out.push({ start: start, next: next < row.text.length ? next : -1, added: sign === "+" })
            start = next
        }
        return out
    }

    Column {
        width: parent.width
        spacing: Kirigami.Units.smallSpacing

        QQC2.Label {
            textFormat: Text.PlainText
            visible: row.title !== ""
            text: row.title
            color: Kirigami.Theme.disabledTextColor
            font: row.smallFont
        }

        Item {
            width: parent.width
            height: edit.height

            // Behind each changed line, all the rows it wraps to.
            Repeater {
                model: row.changed

                Rectangle {
                    required property var modelData

                    // Laid out again whenever the text is.
                    readonly property real lineTop: {
                        edit.contentHeight
                        edit.width
                        return edit.positionToRectangle(modelData.start).y
                    }
                    readonly property real lineBottom: {
                        edit.contentHeight
                        edit.width
                        return modelData.next < 0 ? edit.height : edit.positionToRectangle(modelData.next).y
                    }

                    y: lineTop
                    width: parent.width
                    height: lineBottom - lineTop
                    color: Qt.alpha(modelData.added ? Kirigami.Theme.positiveBackgroundColor : Kirigami.Theme.negativeBackgroundColor, 0.6)
                }
            }

            TextEdit {
                id: edit

                width: parent.width
                readOnly: true
                selectByMouse: true
                textFormat: TextEdit.PlainText
                wrapMode: TextEdit.WrapAnywhere
                text: row.text
                color: row.textColor
                selectionColor: Kirigami.Theme.highlightColor
                selectedTextColor: Kirigami.Theme.highlightedTextColor
                font: row.fixedFont

                HoverHandler {
                    cursorShape: Qt.IBeamCursor
                }
            }

            // Diff colours where KDE's highlighting is installed; the tints
            // carry it where it isn't.
            Loader {
                source: "Highlighter.qml"
                onLoaded: {
                    item.textEdit = edit
                    item.lang = "diff"
                }
            }
        }

        QQC2.ToolButton {
            visible: row.hiddenLines > 0
            icon.name: "view-more-symbolic"
            text: "Show all (" + row.hiddenLines + " more " + (row.hiddenLines === 1 ? "line" : "lines") + ")"
            onClicked: Backend.showAll(row.item)
        }
    }
}
