import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import kapelle

// A block of a message: a paragraph, a heading, a list, a quote, a table.
ChatRow {
    id: row

    // What is selected in it, for the reader.
    readonly property alias selectedText: edit.selectedText
    function deselect() {
        edit.deselect()
    }

    signal copyRequested(string text)

    selectable: edit

    // A file opens in the reader; the rest is the browser's.
    function openLink(link) {
        if (link.startsWith("kapelle-file:"))
            Backend.openFile(decodeURIComponent(link.slice("kapelle-file:".length)))
        else
            Qt.openUrlExternally(link)
    }

    TextEdit {
        id: edit

        width: parent.width
        readOnly: true
        selectByMouse: true
        textFormat: TextEdit.RichText
        wrapMode: TextEdit.Wrap
        text: row.text + (row.streaming ? cursor.mark : "")
        color: row.textColor
        selectionColor: Kirigami.Theme.highlightColor
        selectedTextColor: Kirigami.Theme.highlightedTextColor
        font: row.textFont

        // In the chat the selection over rows takes the clicks, links' too.
        onLinkActivated: link => row.openLink(link)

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
            // In the chat: all of the selection, whatever rows it is over.
            enabled: row.selection ? !row.selection.empty : edit.selectedText !== ""
            onTriggered: row.selection ? row.selection.copy() : edit.copy()
        }

        QQC2.MenuItem {
            // Not in the reader, where a row is no message's.
            visible: row.item !== ""
            height: visible ? implicitHeight : 0
            text: "Copy message"
            icon.name: "edit-copy"
            onTriggered: row.copyRequested(Backend.messageMarkdown(row.item))
        }
    }
}
