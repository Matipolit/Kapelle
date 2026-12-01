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

            DiffTints {
                width: parent.width
                edit: edit
                runs: row.extra && row.extra.runs ? row.extra.runs : []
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
