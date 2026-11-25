import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import Qt.labs.qmlmodels
import org.kde.kirigami as Kirigami
import kapelle
import "rows" as Rows

// The open thread: its title and what can be done with it, then its rows.
// See `kapelle_core::view::ChatView` for what a row is.
ColumnLayout {
    id: root

    required property var session

    // A held message is to be edited: its text, for the composer.
    signal editRequested(string text)

    spacing: 0

    // Shows an item's row, opened: a subagent picked in the strip of
    // running work.
    function reveal(item) {
        Backend.expandRow(item)
        const at = Backend.rowIndex(item)
        if (at < 0)
            return
        list.follow = false
        list.adjusting = true
        list.positionViewAtIndex(at, ListView.Center)
        list.adjusting = false
    }

    // Scrolls up by `pixels` (`--shot-up`, for pictures).
    function scrollUp(pixels) {
        list.follow = false
        list.adjusting = true
        list.contentY = Math.max(list.originY, list.contentY - pixels)
        list.adjusting = false
    }

    function copy(text) {
        clipboard.text = text
        clipboard.selectAll()
        clipboard.copy()
    }

    // What "Copy" puts on the clipboard goes through here.
    TextEdit {
        id: clipboard
        visible: false
        textFormat: TextEdit.PlainText
    }

    QQC2.ToolBar {
        Layout.fillWidth: true
        visible: root.session.threadId !== ""

        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            Kirigami.Heading {
                textFormat: Text.PlainText
                id: title

                Layout.fillWidth: true
                visible: !rename.visible
                level: 3
                text: root.session.threadTitle
                elide: Text.ElideRight

                TapHandler {
                    enabled: !root.session.threadIsNew
                    onTapped: rename.visible = true
                }

                HoverHandler {
                    enabled: !root.session.threadIsNew
                    cursorShape: Qt.IBeamCursor
                }
            }

            RenameField {
                id: rename

                Layout.fillWidth: true
                visible: false
                was: root.session.threadTitle
                onDone: title => {
                    visible = false
                    Backend.renameThread(root.session.threadId, title)
                }
                onCancelled: visible = false
            }

            QQC2.Label {
                visible: root.session.threadNeedsUser
                text: "Waiting for you"
                color: Kirigami.Theme.neutralTextColor
            }

            QQC2.ToolButton {
                visible: root.session.threadState === "active"
                icon.name: "checkmark"
                text: "Settle"
                onClicked: Backend.settle(root.session.threadId)
            }

            QQC2.ToolButton {
                visible: root.session.threadState === "settled"
                icon.name: "edit-undo"
                text: "Un-settle"
                onClicked: Backend.unsettle(root.session.threadId)
            }

            QQC2.ToolButton {
                visible: root.session.threadState === "working"
                icon.name: "media-playback-stop"
                text: "Stop"
                onClicked: Backend.stop()
            }
        }
    }

    Item {
        Layout.fillWidth: true
        Layout.fillHeight: true

        ListView {
            id: list

            anchors.fill: parent
            visible: count > 0
            // Not in a QQC2.ScrollView: its wheel handling stalls on a fast
            // high-resolution wheel (see WheelScroller).
            QQC2.ScrollBar.vertical: QQC2.ScrollBar {}

            // Whether the view stays with the newest row as rows come and
            // grow. The user scrolling away from the end turns it off;
            // scrolling back turns it on.
            property bool follow: true
            // The view is being moved by us, not by the user.
            property bool adjusting: false

            // `positionViewAtEnd` stops short by the bottom margin; short of
            // the end, a later adjustment of the list's own would read as the
            // user scrolling away, and a row that grows after (an image that
            // has loaded) would be left below the view.
            function toEnd() {
                adjusting = true
                positionViewAtEnd()
                if (!atYEnd)
                    contentY = originY + contentHeight - height + bottomMargin
                adjusting = false
            }

            model: Backend.chat
            reuseItems: true
            clip: true
            spacing: 0
            topMargin: Kirigami.Units.largeSpacing
            bottomMargin: Kirigami.Units.largeSpacing
            boundsBehavior: Flickable.StopAtBounds

            onContentYChanged: {
                if (!adjusting)
                    follow = atYEnd
            }
            // Only when it isn't there already: a list of rows of many
            // heights keeps re-estimating its length, and following
            // every estimate would redraw without end.
            onContentHeightChanged: {
                if (follow && !atYEnd)
                    toEnd()
                // Where the end is may only be known once the list has
                // settled (a row that grew moves its origin too): looked at
                // again then.
                if (follow)
                    Qt.callLater(list.keepAtEnd)
            }
            function keepAtEnd() {
                if (follow && !atYEnd)
                    toEnd()
            }
            onHeightChanged: {
                if (follow && !atYEnd)
                    toEnd()
            }

            WheelScroller {
                target: list
            }

            Connections {
                target: Backend.chat

                // Another thread's rows: start at its end.
                function onModelReset() {
                    list.follow = true
                    Qt.callLater(list.toEnd)
                }
            }

            delegate: DelegateChooser {
                role: "kind"

                DelegateChoice {
                    roleValue: "speaker"
                    Rows.SpeakerRow {}
                }
                DelegateChoice {
                    roleValue: "text"
                    Rows.TextRow {
                        onCopyRequested: text => root.copy(text)
                    }
                }
                DelegateChoice {
                    roleValue: "code"
                    Rows.CodeRow {
                        onCopyRequested: text => root.copy(text)
                    }
                }
                DelegateChoice {
                    roleValue: "rule"
                    Rows.RuleRow {}
                }
                DelegateChoice {
                    roleValue: "turn"
                    Rows.TurnRow {}
                }
                DelegateChoice {
                    roleValue: "image"
                    Rows.ImageRow {}
                }
                DelegateChoice {
                    roleValue: "thinking"
                    Rows.ThinkingRow {}
                }
                DelegateChoice {
                    roleValue: "tool"
                    Rows.ToolRow {}
                }
                DelegateChoice {
                    roleValue: "detail"
                    Rows.DetailRow {}
                }
                DelegateChoice {
                    roleValue: "question"
                    Rows.QuestionRow {}
                }
                DelegateChoice {
                    roleValue: "approval"
                    Rows.ApprovalRow {}
                }
                DelegateChoice {
                    roleValue: "queued"
                    Rows.QueuedRow {
                        onEditRequested: text => root.editRequested(text)
                    }
                }
                // Errors and notices.
                DelegateChoice {
                    Rows.NoteRow {}
                }
            }
        }

        Kirigami.PlaceholderMessage {
            anchors.centerIn: parent
            width: parent.width - Kirigami.Units.gridUnit * 4
            visible: list.count === 0
            icon.name: root.session.threadId === "" ? "dialog-messages" : "document-edit"
            text: root.session.threadId === "" ? "No thread open" : root.session.threadIsNew ? "A new thread" : root.session.threadTitle
            explanation: root.session.threadId === "" ? "Pick a thread on the left, or start one with a project's +." : root.session.threadIsNew ? "It starts with your first message." : ""
        }
    }
}
