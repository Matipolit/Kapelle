import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import kapelle

// Where a message is written, in Markdown, and what it goes with: the
// model, its options, the permission mode.
ColumnLayout {
    id: root

    required property var session
    // The thread whose message this is; its draft is kept when another opens.
    readonly property string threadId: session.threadId
    // Drafts by thread id, kept by the window while Kapelle runs.
    required property var drafts
    // What the composer held for the thread shown before.
    property string shownThread: ""

    // What is written and not sent yet.
    readonly property alias text: area.text

    signal draftChanged(string thread, string text)

    spacing: 0
    visible: threadId !== ""

    // Puts text at the end of what is written (a held message to edit, a
    // passage quoted from a file).
    function append(text) {
        area.text = area.text === "" ? text : area.text + (area.text.endsWith("\n") ? "" : "\n") + text
        area.cursorPosition = area.length
        area.forceActiveFocus()
    }

    // Puts a passage quoted from a file after what is written, a blank
    // line before it.
    function appendQuote(quote) {
        const before = area.text === "" ? "" : area.text.endsWith("\n\n") ? area.text : area.text.endsWith("\n") ? area.text + "\n" : area.text + "\n\n"
        area.text = before + quote
        area.cursorPosition = area.length
    }
    function focusEnd() {
        area.cursorPosition = area.length
        area.forceActiveFocus()
    }

    function send() {
        const text = area.text
        if (text.trim() === "")
            return
        failure.visible = false
        area.clear()
        root.draftChanged(root.threadId, "")
        Backend.send(text)
    }

    onThreadIdChanged: {
        if (shownThread !== "")
            root.draftChanged(shownThread, area.text)
        shownThread = threadId
        area.text = drafts[threadId] ?? ""
        area.cursorPosition = area.length
        failure.visible = false
        if (threadId !== "")
            area.forceActiveFocus()
    }

    Connections {
        target: root.session

        // The message wasn't taken: it goes back, with the reason.
        function onSendFailed(text, message) {
            if (text !== "")
                area.text = area.text === "" ? text : text + "\n" + area.text
            failure.text = message
            failure.visible = true
            area.forceActiveFocus()
        }
    }

    Kirigami.Separator {
        Layout.fillWidth: true
    }

    Kirigami.InlineMessage {
        id: failure

        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.smallSpacing
        type: Kirigami.MessageType.Error
        showCloseButton: true
        visible: false
    }

    QQC2.ScrollView {
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.smallSpacing
        // One line to ten, then it scrolls.
        Layout.preferredHeight: Math.min(area.implicitHeight, metrics.lineSpacing * 10 + area.topPadding + area.bottomPadding)

        QQC2.TextArea {
            id: area

            placeholderText: "Message, in Markdown…"
            textFormat: TextEdit.PlainText
            wrapMode: TextEdit.Wrap
            font: Kirigami.Theme.defaultFont

            Keys.onPressed: event => {
                const enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
                // Enter sends; with Shift it is a new line.
                if (enter && !(event.modifiers & Qt.ShiftModifier)) {
                    event.accepted = true
                    root.send()
                }
            }

            // Markdown stands out as it is typed. Without KDE's highlighting
            // it is plain text.
            Loader {
                source: "rows/Highlighter.qml"
                onLoaded: {
                    item.textEdit = area
                    item.lang = "markdown"
                }
            }
        }
    }

    FontMetrics {
        id: metrics
        font: area.font
    }

    RowLayout {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.smallSpacing
        Layout.rightMargin: Kirigami.Units.smallSpacing
        Layout.bottomMargin: Kirigami.Units.smallSpacing
        spacing: Kirigami.Units.smallSpacing

        ModelPicker {
            session: root.session
        }

        Item {
            Layout.fillWidth: true
        }

        QQC2.ToolButton {
            visible: root.session.threadState === "working"
            icon.name: "media-playback-stop"
            text: "Stop"
            onClicked: Backend.stop()
        }

        QQC2.Button {
            icon.name: "document-send"
            // While the agent is busy the message waits its turn.
            text: root.session.threadState === "working" ? "Queue" : "Send"
            enabled: area.text.trim() !== ""
            onClicked: root.send()
        }
    }
}
