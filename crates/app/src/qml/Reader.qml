import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import QtQml.Models
import Qt.labs.qmlmodels
import org.kde.kirigami as Kirigami
import kapelle
import "rows" as Rows

// A file an agent pointed at, filling the window: a Markdown file rendered
// as a reply is, any other text as source with its lines numbered, an
// image as a picture to zoom into. A passage selected here can be quoted
// into the thread's message.
Kirigami.Page {
    id: page

    required property var session
    // What is written for the thread so far, to count the quotes in it.
    property string draft: ""

    // A passage was chosen: the quote to put into the message.
    signal mentioned(string quote)

    readonly property bool isText: session.readerState === "text"
    readonly property bool isImage: session.readerState === "image"
    // The image shown last: read again, it keeps its zoom.
    property string imagePath: ""
    readonly property bool markdown: isText && session.readerMarkdown
    // A Markdown file is shown rendered until its source is asked for.
    property bool source: false
    readonly property bool rendered: markdown && !source
    readonly property string text: session.readerText
    // The quotes this message already holds: their first lines.
    readonly property int quotes: (draft.match(/^> .+, lines? \d+(–\d+)?$/gm) ?? []).length

    // In the source: where the line the file was opened at is.
    property rect marked: Qt.rect(0, 0, 0, 0)
    // In the rendered view: the row that has the selection, if any.
    property var selectedRow: null
    readonly property string selection: rendered ? (selectedRow ? selectedRow.selectedText : "") : code.selectedText

    function lineAt(position) {
        return page.text.substring(0, position).split("\n").length
    }
    function mention() {
        if (page.selection === "")
            return
        let first, last
        if (page.rendered) {
            first = page.selectedRow.first_line
            last = page.selectedRow.last_line
        } else {
            first = lineAt(code.selectionStart)
            // A selection that ends at a line's very start ends on the line before.
            const end = code.selectionEnd > code.selectionStart && page.text[code.selectionEnd - 1] === "\n" ? code.selectionEnd - 1 : code.selectionEnd
            last = lineAt(end)
        }
        page.mentioned(Backend.mentionText(first, last, page.selection))
        if (page.rendered)
            page.selectedRow.deselect()
        else
            code.deselect()
    }
    function openElsewhere() {
        Qt.openUrlExternally("file://" + encodeURI(page.session.readerPath))
    }
    // Where a line of the source is, for showing and marking it.
    function lineRectangle(line) {
        let position = 0
        for (let n = 1; n < line && position >= 0; n++)
            position = page.text.indexOf("\n", position) + 1 || -1
        return position < 0 ? Qt.rect(0, 0, 0, 0) : code.positionToRectangle(position)
    }
    function showLine() {
        const line = page.session.readerLine
        page.marked = Qt.rect(0, 0, 0, 0)
        if (line <= 0 || !page.isText)
            return
        if (page.rendered) {
            blocks.positionViewAtIndex(page.rowOf(line), ListView.Beginning)
        } else {
            const at = lineRectangle(line)
            page.marked = at
            scroller.contentY = Math.max(0, Math.min(scroller.contentHeight - scroller.height, at.y - scroller.height / 3))
        }
    }
    // The block a line is in, or the last before it (a blank line between
    // blocks is in none): by halving, as the blocks are in the file's order.
    // From the model, as rows far away aren't made.
    function rowOf(line) {
        let low = 0
        let high = lines.count - 1
        while (low < high) {
            const middle = Math.ceil((low + high) / 2)
            if (lines.items.get(middle).model.first_line <= line)
                low = middle
            else
                high = middle - 1
        }
        return low
    }
    // The blocks' lines, read without making their rows. (With no delegate
    // it would count none; this one is never made.)
    DelegateModel {
        id: lines

        model: Backend.readerRows
        delegate: Item {}
    }

    // The image read: shown at the zoom it had if it is the same file again.
    function showImage() {
        if (!page.isImage) {
            page.imagePath = ""
            return
        }
        picture.show(page.session.readerImage, page.session.readerPath === page.imagePath)
        page.imagePath = page.session.readerPath
    }

    title: session.readerDisplay
    padding: 0
    Kirigami.Theme.colorSet: Kirigami.Theme.View
    Kirigami.Theme.inherit: false

    // Kirigami makes the page's header, with a button for each action, anew
    // every time the page is put somewhere: four times over as it is pushed.
    // A header that goes before its buttons are made complains ("Could not
    // create delegate for ToolBarLayout"), so the actions come once the
    // header stays, as the page starts to show.
    property bool settled: false
    QQC2.StackView.onActivating: settled = true
    actions: settled ? pageActions : []

    readonly property list<Kirigami.Action> pageActions: [
        Kirigami.Action {
            visible: page.markdown
            text: page.source ? "Rendered" : "Source"
            icon.name: page.source ? "view-preview" : "code-context"
            onTriggered: page.source = !page.source
        },
        Kirigami.Action {
            // Fitted at its own size, there is nothing to toggle.
            visible: page.isImage && !picture.failed && !(picture.fitted && picture.zoom === 1)
            text: picture.fitted ? "Actual size" : "Fit"
            icon.name: picture.fitted ? "zoom-original" : "zoom-fit-best"
            onTriggered: picture.fitted ? picture.actualSize() : picture.fit()
        },
        Kirigami.Action {
            text: "Reload"
            icon.name: "view-refresh"
            onTriggered: Backend.reloadFile()
        },
        Kirigami.Action {
            // A file on another machine: its path here is another file, or none.
            visible: !page.session.readerRemote
            text: "Open in another app"
            icon.name: "document-open-symbolic"
            enabled: page.session.readerState !== "missing"
            onTriggered: page.openElsewhere()
        },
        Kirigami.Action {
            visible: !page.isImage
            text: page.quotes > 0 ? "Mention (" + page.quotes + " in the draft)" : "Mention"
            icon.name: "format-text-blockquote"
            enabled: page.selection !== ""
            shortcut: "Ctrl+M"
            onTriggered: page.mention()
        }
    ]

    Shortcut {
        enabled: page.isImage
        sequences: [StandardKey.ZoomIn, "Ctrl+="]
        onActivated: picture.zoomIn()
    }
    Shortcut {
        enabled: page.isImage
        sequences: [StandardKey.ZoomOut]
        onActivated: picture.zoomOut()
    }
    Shortcut {
        enabled: page.isImage
        sequence: "Ctrl+0"
        onActivated: picture.fit()
    }

    Connections {
        target: page.session

        // Another file, or this one read again.
        function onReaderChanged() {
            page.selectedRow = null
            page.showImage()
            Qt.callLater(page.showLine)
        }
    }
    onSourceChanged: Qt.callLater(showLine)
    Component.onCompleted: {
        showImage()
        Qt.callLater(showLine)
    }

    ImageView {
        id: picture

        anchors.fill: parent
        visible: page.isImage
    }

    // Rendered Markdown, in a column of a width that reads well.
    ListView {
        id: blocks

        anchors.fill: parent
        visible: page.rendered
        // Not in a QQC2.ScrollView: its wheel handling stalls on a fast
        // high-resolution wheel (see WheelScroller).
        QQC2.ScrollBar.vertical: VisibleScrollBar {}

        WheelScroller {
            target: blocks
        }

        model: Backend.readerRows
        clip: true
        topMargin: Kirigami.Units.largeSpacing * 2
        bottomMargin: Kirigami.Units.largeSpacing * 2
        boundsBehavior: Flickable.StopAtBounds
        // The room either side of the column, which is centred.
        readonly property real side: Math.max(Kirigami.Units.largeSpacing * 2, (width - Kirigami.Units.gridUnit * 45) / 2)

        delegate: DelegateChooser {
            role: "kind"

            DelegateChoice {
                roleValue: "code"

                Rows.CodeRow {
                    required property int first_line
                    required property int last_line

                    sideMargin: blocks.side
                    onSelectedTextChanged: page.selected(this)
                }
            }
            DelegateChoice {
                roleValue: "rule"

                Rows.RuleRow {
                    sideMargin: blocks.side
                }
            }
            DelegateChoice {
                Rows.TextRow {
                    required property int first_line
                    required property int last_line

                    sideMargin: blocks.side
                    onSelectedTextChanged: page.selected(this)
                }
            }
        }
    }

    // One selection between all the rows: a new one ends the old.
    function selected(row) {
        if (row.selectedText === "") {
            if (page.selectedRow === row)
                page.selectedRow = null
            return
        }
        if (page.selectedRow && page.selectedRow !== row)
            page.selectedRow.deselect()
        page.selectedRow = row
    }

    // The source, its lines numbered.
    Flickable {
        id: scroller

        anchors.fill: parent
        visible: page.isText && !page.rendered
        // Not in a QQC2.ScrollView: its wheel handling stalls on a fast
        // high-resolution wheel (see WheelScroller).
        QQC2.ScrollBar.vertical: VisibleScrollBar {}
        QQC2.ScrollBar.horizontal: VisibleScrollBar {
            id: sideways
        }

        WheelScroller {
            target: scroller
        }

        contentWidth: numbers.width + code.implicitWidth
        // Room under the last line for the bar that scrolls sideways, which
        // would lie over it.
        contentHeight: code.implicitHeight + (sideways.visible ? sideways.height : 0)
        clip: true
        boundsBehavior: Flickable.StopAtBounds

        // The line the file was opened at.
        Rectangle {
            visible: page.marked.height > 0
            y: page.marked.y
            width: Math.max(scroller.width, scroller.contentWidth)
            height: page.marked.height
            color: Kirigami.Theme.highlightColor
            opacity: 0.2
        }

        Text {
            id: numbers

            readonly property int count: page.isText && !page.rendered ? page.text.split("\n").length - (page.text.endsWith("\n") ? 1 : 0) : 0

            topPadding: code.topPadding
            leftPadding: Kirigami.Units.largeSpacing
            rightPadding: Kirigami.Units.largeSpacing
            horizontalAlignment: Text.AlignRight
            textFormat: Text.PlainText
            text: Array.from({ length: count }, (_, n) => n + 1).join("\n")
            // Quieter than a comment in the code, which the highlighting
            // dims about as far as the theme's dimmed text.
            color: Kirigami.Theme.disabledTextColor
            opacity: 0.6
            font: code.font
        }

        TextEdit {
            id: code

            x: numbers.width
            padding: Kirigami.Units.largeSpacing
            leftPadding: Kirigami.Units.smallSpacing
            readOnly: true
            selectByMouse: true
            textFormat: TextEdit.PlainText
            wrapMode: TextEdit.NoWrap
            text: page.isText && !page.rendered ? page.text : ""
            color: Kirigami.Theme.textColor
            selectionColor: Kirigami.Theme.highlightColor
            selectedTextColor: Kirigami.Theme.highlightedTextColor
            font: Qt.font({ family: "monospace", pointSize: Backend.session.textSize > 0 ? Backend.session.textSize : Kirigami.Theme.defaultFont.pointSize })

            HoverHandler {
                cursorShape: Qt.IBeamCursor
            }
        }
    }

    // Highlighted by the file's name, unless it is too big for that to be quick.
    Loader {
        active: page.isText && page.text.length <= 512 * 1024
        source: "rows/Highlighter.qml"
        onLoaded: {
            item.textEdit = code
            item.fileName = Qt.binding(() => page.session.readerPath)
        }
    }

    Kirigami.PlaceholderMessage {
        anchors.centerIn: parent
        width: parent.width - Kirigami.Units.gridUnit * 4
        visible: !page.isText && (!page.isImage || picture.failed) && page.session.readerState !== ""
        icon.name: page.session.readerState === "missing" ? "document-close" : "document-preview"
        text: page.isImage ? "This isn't an image Kapelle can show" : ({
            "missing": "There is no such file",
            "notText": "This isn't a text file",
            "notImage": "This isn't an image Kapelle can show",
            "tooLarge": "This file is too large to show here",
            "unreadable": "Couldn't read this file"
        })[page.session.readerState] ?? ""
        explanation: page.session.readerState === "unreadable" ? page.session.readerMessage : page.session.readerPath
        helpfulAction: Kirigami.Action {
            enabled: page.session.readerState !== "missing" && !page.session.readerRemote
            visible: enabled
            text: "Open in another app"
            icon.name: "document-open-symbolic"
            onTriggered: page.openElsewhere()
        }
    }
}
