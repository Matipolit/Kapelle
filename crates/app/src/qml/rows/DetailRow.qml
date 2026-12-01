import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import kapelle

// Under an opened tool call or reasoning: what went in, what came out.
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

        QQC2.ToolButton {
            visible: row.hiddenLines > 0
            icon.name: "view-more-symbolic"
            text: "Show all (" + row.hiddenLines + " more " + (row.hiddenLines === 1 ? "line" : "lines") + ")"
            onClicked: Backend.showAll(row.item)
        }
    }
}
