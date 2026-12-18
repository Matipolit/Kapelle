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

    // ---- What the block's HTML leaves to the view (`kapelle_core::markdown`)

    FontMetrics {
        id: metrics

        font: row.textFont
    }
    // Every line as high as a line of plain text: one with `code` in it, or
    // a letter from another font (an arrow, say), would be higher and the
    // paragraph uneven. Not a heading's, which is larger.
    readonly property int lineHeight: Math.ceil(metrics.lineSpacing)
    // A table's lines, and a quote's bar: there, and quiet.
    readonly property color ruleColor: Kirigami.ColorUtils.linearInterpolation(row.surface, Kirigami.Theme.textColor, 0.25)
    // What the row lies on: the page, or the panel of the agent's work.
    readonly property color surface: row.inPanel ? Kirigami.Theme.alternateBackgroundColor : Kirigami.Theme.backgroundColor
    readonly property string codeOpen: "<code style=\"font-size:" + (row.rowPointSize * row.fixedScale).toFixed(2) + "pt\">"
    // A quote is a bar down its left side. Qt's rich text has neither a
    // border on one side nor a cell with a fill, only a table with one: so
    // a table of the bar's colour, three pixels of it left showing by a
    // table of the surface's colour inside it.
    readonly property string quoteOpen: "<table width=\"100%\" cellspacing=\"0\" cellpadding=\"0\" bgcolor=\"" + ruleColor + "\"><tr><td style=\"padding-left:3px\">"
        + "<table width=\"100%\" cellspacing=\"0\" cellpadding=\"0\" bgcolor=\"" + surface + "\"><tr><td style=\"padding-left:" + Kirigami.Units.largeSpacing + "px\">"
    readonly property string quoteClose: "</td></tr></table></td></tr></table>"

    function styled(html) {
        let out = html
        if (out.includes("<code>"))
            out = out.replace(/<code>/g, codeOpen)
        if (out.includes("<table "))
            out = out.replace(/<table /g, "<table bordercolor=\"" + ruleColor + "\" ")
        // A block that is a quote; one inside a list or another quote stays
        // set in, as Qt has it: in a list the tables would be set in twice.
        if (out.startsWith("<blockquote>") && out.endsWith("</blockquote>"))
            out = quoteOpen + out.slice("<blockquote>".length, -"</blockquote>".length) + quoteClose
        if (!/<h[1-6]>/.test(out))
            out = "<div style=\"line-height:" + lineHeight + "px; -qt-line-height-type:fixed\">" + out + "</div>"
        return out
    }

    TextEdit {
        id: edit

        width: parent.width
        readOnly: true
        selectByMouse: true
        textFormat: TextEdit.RichText
        wrapMode: TextEdit.Wrap
        text: row.styled(row.text) + (row.streaming ? cursor.mark : "")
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
            onTapped: menu.createObject(row, { parent: edit }).popup()
        }
    }

    // The mark at the end of text that is still arriving.
    QtObject {
        id: cursor
        readonly property string mark: " <span style=\"color:" + Kirigami.Theme.highlightColor + "\">▍</span>"
    }

    // Made on a right click, not with every row, and gone once it closes.
    Component {
        id: menu

        QQC2.Menu {
            id: shown

            onClosed: shown.destroy()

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
}
