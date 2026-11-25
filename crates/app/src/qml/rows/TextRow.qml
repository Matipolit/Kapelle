import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import kapelle

// A block of a message: a paragraph, a heading, a list, a quote, a table.
ChatRow {
    id: row

    signal copyRequested(string text)

    TextEdit {
        id: edit

        width: parent.width
        readOnly: true
        selectByMouse: true
        textFormat: TextEdit.RichText
        wrapMode: TextEdit.Wrap
        text: row.text + (row.streaming ? cursor.mark : "")
        color: Kirigami.Theme.textColor
        selectionColor: Kirigami.Theme.highlightColor
        selectedTextColor: Kirigami.Theme.highlightedTextColor
        font: Kirigami.Theme.defaultFont

        onLinkActivated: link => {
            // Files open in the reader, which comes later.
            if (!link.startsWith("kapelle-file:"))
                Qt.openUrlExternally(link)
        }

        HoverHandler {
            cursorShape: edit.hoveredLink !== "" ? Qt.PointingHandCursor : Qt.IBeamCursor
        }

        TapHandler {
            acceptedButtons: Qt.RightButton
            onTapped: menu.popup()
        }
    }

    // The mark at the end of text that is still arriving.
    QtObject {
        id: cursor
        readonly property string mark: " <span style=\"color:" + Kirigami.Theme.highlightColor + "\">▍</span>"
    }

    QQC2.Menu {
        id: menu

        QQC2.MenuItem {
            text: "Copy"
            icon.name: "edit-copy"
            enabled: edit.selectedText !== ""
            onTriggered: edit.copy()
        }

        QQC2.MenuItem {
            text: "Copy message"
            icon.name: "edit-copy"
            onTriggered: row.copyRequested(Backend.messageMarkdown(row.item))
        }
    }
}
