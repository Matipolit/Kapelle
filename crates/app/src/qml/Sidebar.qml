import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import Qt.labs.qmlmodels
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.delegates as Delegates
import kapelle

// What is working, then the projects with their threads. See
// `kapelle_core::view::sidebar` for the order.
ColumnLayout {
    id: root

    required property var session

    signal settingsRequested

    // The row whose title is being typed over: a project's or a thread's.
    property string renaming: ""

    spacing: 0

    function rename(rowId, kind, target, title) {
        root.renaming = ""
        if (kind === "project")
            Backend.renameProject(target, title)
        else
            Backend.renameThread(target, title)
    }

    QQC2.ScrollView {
        Layout.fillWidth: true
        Layout.fillHeight: true

        ListView {
            id: list

            model: Backend.sidebar
            clip: true
            reuseItems: false

            delegate: DelegateChooser {
                role: "kind"

                DelegateChoice {
                    roleValue: "workingHeader"

                    Kirigami.ListSectionHeader {
                        required property string title

                        width: ListView.view.width
                        text: title
                    }
                }

                DelegateChoice {
                    roleValue: "project"

                    Delegates.RoundedItemDelegate {
                        id: projectRow

                        required property string row_id
                        required property string project
                        required property string title
                        required property bool open

                        width: ListView.view.width
                        onClicked: Backend.toggleFold(row_id)

                        contentItem: RowLayout {
                            spacing: Kirigami.Units.smallSpacing

                            Kirigami.Icon {
                                source: projectRow.open ? "arrow-down" : "arrow-right"
                                implicitWidth: Kirigami.Units.iconSizes.small
                                implicitHeight: Kirigami.Units.iconSizes.small
                            }

                            Kirigami.Icon {
                                source: "folder"
                                implicitWidth: Kirigami.Units.iconSizes.small
                                implicitHeight: Kirigami.Units.iconSizes.small
                            }

                            QQC2.Label {
                                textFormat: Text.PlainText
                                Layout.fillWidth: true
                                visible: root.renaming !== projectRow.row_id
                                text: projectRow.title
                                font.bold: true
                                elide: Text.ElideRight
                            }

                            RenameField {
                                Layout.fillWidth: true
                                visible: root.renaming === projectRow.row_id
                                was: projectRow.title
                                onDone: title => root.rename(projectRow.row_id, "project", projectRow.project, title)
                                onCancelled: root.renaming = ""
                            }

                            QQC2.ToolButton {
                                icon.name: "list-add"
                                display: QQC2.AbstractButton.IconOnly
                                text: "New thread"
                                onClicked: Backend.newThread(projectRow.project)

                                QQC2.ToolTip.text: text
                                QQC2.ToolTip.visible: hovered
                                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                            }
                        }

                        TapHandler {
                            acceptedButtons: Qt.RightButton
                            onTapped: projectMenu.show(projectRow.row_id, projectRow.project, projectRow.title)
                        }
                    }
                }

                DelegateChoice {
                    roleValue: "settledHeader"

                    Delegates.RoundedItemDelegate {
                        id: settledRow

                        required property string row_id
                        required property int count
                        required property bool open

                        width: ListView.view.width
                        leftPadding: Kirigami.Units.gridUnit * 1.5
                        onClicked: Backend.toggleFold(row_id)

                        contentItem: RowLayout {
                            spacing: Kirigami.Units.smallSpacing

                            Kirigami.Icon {
                                source: settledRow.open ? "arrow-down" : "arrow-right"
                                implicitWidth: Kirigami.Units.iconSizes.small
                                implicitHeight: Kirigami.Units.iconSizes.small
                            }

                            QQC2.Label {
                                textFormat: Text.PlainText
                                Layout.fillWidth: true
                                text: "Settled (" + settledRow.count + ")"
                                color: Kirigami.Theme.disabledTextColor
                            }
                        }
                    }
                }

                // Every thread, wherever it is listed.
                DelegateChoice {
                    Delegates.RoundedItemDelegate {
                        id: threadRow

                        required property string row_id
                        required property string kind
                        required property string thread
                        required property string title
                        required property bool needs_user
                        required property bool failed

                        readonly property bool working: kind === "working"

                        width: ListView.view.width
                        leftPadding: kind === "working" ? Kirigami.Units.largeSpacing : Kirigami.Units.gridUnit * (kind === "settled" ? 2.5 : 1.5)
                        highlighted: thread === root.session.threadId
                        text: title
                        onClicked: Backend.openThread(thread)

                        contentItem: RowLayout {
                            spacing: Kirigami.Units.smallSpacing

                            QQC2.Label {
                                textFormat: Text.PlainText
                                Layout.fillWidth: true
                                visible: root.renaming !== threadRow.row_id
                                text: threadRow.title
                                elide: Text.ElideRight
                                color: threadRow.kind === "settled" ? Kirigami.Theme.disabledTextColor : Kirigami.Theme.textColor
                            }

                            RenameField {
                                Layout.fillWidth: true
                                visible: root.renaming === threadRow.row_id
                                was: threadRow.title
                                onDone: title => root.rename(threadRow.row_id, "thread", threadRow.thread, title)
                                onCancelled: root.renaming = ""
                            }

                            // Waiting for an answer.
                            Kirigami.Icon {
                                visible: threadRow.needs_user
                                source: "dialog-question"
                                color: Kirigami.Theme.neutralTextColor
                                implicitWidth: Kirigami.Units.iconSizes.small
                                implicitHeight: Kirigami.Units.iconSizes.small
                            }

                            Kirigami.Icon {
                                visible: threadRow.failed
                                source: "dialog-warning"
                                implicitWidth: Kirigami.Units.iconSizes.small
                                implicitHeight: Kirigami.Units.iconSizes.small
                            }

                            QQC2.BusyIndicator {
                                visible: threadRow.working && !threadRow.needs_user
                                running: visible
                                implicitWidth: Kirigami.Units.iconSizes.small
                                implicitHeight: Kirigami.Units.iconSizes.small
                            }
                        }

                        TapHandler {
                            acceptedButtons: Qt.RightButton
                            onTapped: threadMenu.show(threadRow.row_id, threadRow.thread, threadRow.kind)
                        }
                    }
                }
            }

            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 2
                visible: list.count === 0
                text: "No projects yet"
                explanation: "A project is a folder your agents work in."
            }
        }
    }

    Kirigami.Separator {
        Layout.fillWidth: true
    }

    RowLayout {
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.smallSpacing

        QQC2.ToolButton {
            Layout.fillWidth: true
            icon.name: "folder-new"
            text: "Add project"
            onClicked: folderDialog.open()
        }

        QQC2.ToolButton {
            icon.name: "configure"
            display: QQC2.AbstractButton.IconOnly
            text: "Settings"
            onClicked: root.settingsRequested()

            QQC2.ToolTip.text: text
            QQC2.ToolTip.visible: hovered
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        }
    }

    FolderDialog {
        id: folderDialog

        title: "Add a project"
        onAccepted: Backend.addProject(selectedFolder.toString())
    }

    QQC2.Menu {
        id: threadMenu

        property string rowId: ""
        property string thread: ""
        property string kind: ""

        function show(rowId, thread, kind) {
            threadMenu.rowId = rowId
            threadMenu.thread = thread
            threadMenu.kind = kind
            popup()
        }

        QQC2.MenuItem {
            text: "Rename"
            icon.name: "edit-rename"
            onTriggered: root.renaming = threadMenu.rowId
        }

        QQC2.MenuItem {
            text: "Regenerate title"
            icon.name: "view-refresh"
            onTriggered: Backend.regenerateTitle(threadMenu.thread)
        }

        QQC2.MenuItem {
            text: threadMenu.kind === "settled" ? "Un-settle" : "Settle"
            icon.name: threadMenu.kind === "settled" ? "edit-undo" : "checkmark"
            // A thread at work isn't done with.
            enabled: threadMenu.kind !== "working"
            onTriggered: threadMenu.kind === "settled" ? Backend.unsettle(threadMenu.thread) : Backend.settle(threadMenu.thread)
        }

        QQC2.MenuSeparator {}

        QQC2.MenuItem {
            text: "Delete"
            icon.name: "edit-delete"
            onTriggered: {
                const thread = threadMenu.thread
                confirm.ask("Delete this thread?", "Its history in Kapelle is removed.", "Delete", () => Backend.deleteThread(thread))
            }
        }
    }

    QQC2.Menu {
        id: projectMenu

        property string rowId: ""
        property string project: ""
        property string projectTitle: ""

        function show(rowId, project, title) {
            projectMenu.rowId = rowId
            projectMenu.project = project
            projectMenu.projectTitle = title
            popup()
        }

        QQC2.MenuItem {
            text: "New thread"
            icon.name: "list-add"
            onTriggered: Backend.newThread(projectMenu.project)
        }

        QQC2.MenuItem {
            text: "Rename"
            icon.name: "edit-rename"
            onTriggered: root.renaming = projectMenu.rowId
        }

        QQC2.MenuSeparator {}

        QQC2.MenuItem {
            text: "Remove"
            icon.name: "edit-delete"
            onTriggered: {
                const project = projectMenu.project
                const threads = Backend.threadCount(project)
                const what = threads === 1 ? "its thread" : "its " + threads + " threads"
                confirm.ask("Remove “" + projectMenu.projectTitle + "”?", "This project and " + what + " are removed from Kapelle. Nothing in the folder is touched.", "Remove", () => Backend.removeProject(project))
            }
        }
    }

    // "Are you sure?", for what can't be taken back.
    Kirigami.PromptDialog {
        id: confirm

        property var action: null
        property string actionText: "OK"

        function ask(title, subtitle, actionText, action) {
            confirm.title = title
            confirm.subtitle = subtitle
            confirm.actionText = actionText
            confirm.action = action
            open()
        }

        standardButtons: Kirigami.Dialog.NoButton
        customFooterActions: [
            Kirigami.Action {
                text: confirm.actionText
                icon.name: "edit-delete"
                onTriggered: {
                    confirm.close()
                    if (confirm.action)
                        confirm.action()
                }
            },
            Kirigami.Action {
                text: "Cancel"
                icon.name: "dialog-cancel"
                onTriggered: confirm.close()
            }
        ]
    }
}
