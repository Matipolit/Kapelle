import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import Qt.labs.qmlmodels
import org.kde.kirigami as Kirigami
import kapelle
import "rows" as Rows

// The open thread: its title and what can be done with it, then its rows.
// See `kapelle_core::window::chat::ChatView` for what a row is.
ColumnLayout {
    id: root

    required property var session

    // A held message is to be edited: its text, for the composer.
    signal editRequested(string text)
    // The sidebar's button: show it, or put it away.
    signal sidebarToggleRequested()
    property bool sidebarShown: true

    spacing: 0

    // Shows an item's row, opened: a subagent picked in the strip of
    // running work.
    function reveal(item) {
        Backend.expandRow(item)
        const at = Backend.rowIndex(item)
        if (at < 0)
            return
        list.positionViewAtIndex(at, ListView.Center)
    }

    // Leaves a subagent's view; its row is shown in the thread it is left
    // for, when that is already there.
    function goBack() {
        const left = Backend.goBack()
        if (left === "")
            return
        const at = Backend.rowIndex(left)
        if (at >= 0)
            list.positionViewAtIndex(at, ListView.Center)
    }

    // Scrolls up by `pixels` (`--shot-up`, for pictures).
    function scrollUp(pixels) {
        list.contentY = Math.max(list.originY, list.contentY - pixels)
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
        // With the sidebar away, also with no thread open: its button is here.
        visible: root.session.threadId !== "" || !root.sidebarShown

        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            QQC2.ToolButton {
                icon.name: root.sidebarShown ? "sidebar-collapse-left" : "sidebar-expand-left"
                display: QQC2.AbstractButton.IconOnly
                focusPolicy: Qt.NoFocus
                text: root.sidebarShown ? "Hide the sidebar" : "Show the sidebar"
                onClicked: root.sidebarToggleRequested()

                QQC2.ToolTip.text: text + " (F9)"
                QQC2.ToolTip.visible: hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

                // With the sidebar away: how many chats wait for an answer.
                Rectangle {
                    readonly property int waiting: root.session.waitingCount

                    visible: !root.sidebarShown && waiting > 0
                    anchors.top: parent.top
                    anchors.right: parent.right
                    width: Math.max(height, waitingLabel.implicitWidth + Kirigami.Units.smallSpacing * 2)
                    height: waitingLabel.implicitHeight
                    radius: height / 2
                    color: Kirigami.Theme.neutralTextColor

                    QQC2.Label {
                        id: waitingLabel

                        anchors.centerIn: parent
                        textFormat: Text.PlainText
                        text: parent.waiting
                        font.pointSize: Kirigami.Theme.smallFont.pointSize
                        font.bold: true
                        color: Kirigami.Theme.backgroundColor
                    }
                }
            }

            SubagentBar {
                of: root.session.subagentOf
                agent: root.session.subagentAgent
                onBackRequested: root.goBack()
            }

            Kirigami.Heading {
                textFormat: Text.PlainText
                id: title

                Layout.fillWidth: true
                visible: !rename.visible
                level: 3
                text: root.session.threadTitle
                elide: Text.ElideRight

                // An agent's own subagent's title is its call's, not the thread's.
                readonly property bool renamable: !root.session.threadIsNew && !root.session.subagentReadOnly

                TapHandler {
                    enabled: title.renamable
                    onTapped: rename.visible = true
                }

                HoverHandler {
                    enabled: title.renamable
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

            // Only where the composer, which has it beside Send, isn't
            // there: a thread that is read and not written to.
            QQC2.ToolButton {
                visible: root.session.threadState === "working" && (root.session.threadReadOnly || root.session.subagentReadOnly)
                icon.name: "media-playback-stop"
                text: "Stop"
                onClicked: Backend.stop()
            }
        }
    }

    // The machine the thread's project is on is disconnected, refused, or
    // not in the settings.
    MachineAway {
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.smallSpacing
        shown: root.session.threadId !== "" && root.session.threadMachineAway
        machine: root.session.threadMachine
        since: root.session.threadMachineSince
        problem: root.session.threadMachineProblem
        unknown: root.session.threadMachineUnknown
        jobs: root.session.threadJobs
        onReconnectRequested: Backend.reconnectMachine(root.session.threadMachine)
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
            QQC2.ScrollBar.vertical: VisibleScrollBar {}

            // The newest row first, laid out from the bottom up (the model
            // holds the rows that way round; see `newest_first` in ui.rs).
            // So a thread opens at its newest row without making a delegate
            // for every row above it, and rows that arrive or grow at the
            // bottom stay in view by themselves, while a view scrolled up
            // stays where it is.
            verticalLayoutDirection: ListView.BottomToTop

            model: Backend.chat
            reuseItems: true
            clip: true
            spacing: 0
            topMargin: Kirigami.Units.largeSpacing
            bottomMargin: Kirigami.Units.largeSpacing
            boundsBehavior: Flickable.StopAtBounds

            WheelScroller {
                target: list
            }

            Connections {
                target: Backend.chat

                // Another thread's rows: start at its newest. Once the list
                // has taken them in: this runs before it does (it still has
                // the rows from before), and a jump made then is lost when
                // it lays out the new ones, leaving the view up the thread.
                function onModelReset() {
                    Qt.callLater(list.positionViewAtBeginning)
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
                        selection: rowSelection
                        onCopyRequested: text => root.copy(text)
                    }
                }
                DelegateChoice {
                    roleValue: "code"
                    Rows.CodeRow {
                        selection: rowSelection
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
                    roleValue: "attached"
                    Rows.AttachedRow {}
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
                    Rows.DetailRow {
                        selection: rowSelection
                    }
                }
                DelegateChoice {
                    roleValue: "diff"
                    Rows.DiffRow {
                        selection: rowSelection
                    }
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
                DelegateChoice {
                    roleValue: "jobNote"
                    Rows.JobNoteRow {}
                }
                // Errors and notices.
                DelegateChoice {
                    Rows.NoteRow {}
                }
            }
        }

        // Text is selected over rows: from a heading into what follows,
        // through code, a whole message in one drag.
        ChatSelection {
            id: rowSelection

            anchors.fill: list
            view: list
            rowAt: index => Backend.chatRow(index)
            onCopyRequested: text => root.copy(text)
            onSelectionMade: text => Backend.setSelectionClipboard(text)
        }

        Kirigami.PlaceholderMessage {
            anchors.centerIn: parent
            width: parent.width - Kirigami.Units.gridUnit * 4
            visible: list.count === 0
            icon.name: root.session.threadId === "" ? "dialog-messages" : "document-edit"
            text: root.session.threadId === "" ? "No thread open" : root.session.threadIsNew ? "A new thread" : root.session.threadTitle
            explanation: root.session.threadId === "" ? "Pick a thread on the left, or start one: a project's + for a thread there, “New scratch chat” for one in no project." : root.session.threadIsNew ? "It starts with your first message." : ""
        }

        // Under the button below: the rows fade into the page there, so it
        // sits on the page and not on a line of text.
        Rectangle {
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            // Not over the scroll bar.
            anchors.rightMargin: list.QQC2.ScrollBar.vertical.width
            height: newest.height + Kirigami.Units.largeSpacing * 4
            visible: newest.visible
            gradient: Gradient {
                GradientStop {
                    position: 0
                    color: Qt.alpha(Kirigami.Theme.backgroundColor, 0)
                }
                GradientStop {
                    position: 0.8
                    color: Qt.alpha(Kirigami.Theme.backgroundColor, 0.9)
                }
            }
        }

        // Back to the newest message, once the view is half a screen or
        // more above it. (The list is laid out from the bottom up: its
        // content ends at originY + contentHeight.) In the middle: the
        // rows' own marks and buttons are at their ends.
        QQC2.RoundButton {
            id: newest

            readonly property real above: list.originY + list.contentHeight + list.bottomMargin - (list.contentY + list.height)

            anchors.horizontalCenter: parent.horizontalCenter
            anchors.bottom: parent.bottom
            anchors.bottomMargin: Kirigami.Units.largeSpacing
            visible: list.visible && above > list.height / 2
            icon.name: "go-down"
            Accessible.name: "Go to the newest message"
            onClicked: list.positionViewAtBeginning()

            QQC2.ToolTip.text: "Go to the newest message"
            QQC2.ToolTip.visible: hovered
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        }
    }
}
