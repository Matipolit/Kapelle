import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import Qt.labs.qmlmodels
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.delegates as Delegates
import kapelle

// What is working, then the projects with their threads. See
// `kapelle_core::window::sidebar::sidebar` for the order.
ColumnLayout {
    id: root

    required property var session

    signal settingsRequested
    // "Import from T3 Code…" on an empty list.
    signal importRequested
    // "Add project" on the machine named `machine`.
    signal addOnRequested(string machine)

    // The row whose title is being typed over: a project's or a thread's.
    property string renaming: ""

    spacing: 0

    function focusFilter() {
        filter.forceActiveFocus()
        filter.selectAll()
    }

    // A folder is picked for a new project; with other machines, the
    // machine first.
    function addProject() {
        if (root.session.machines.length === 0)
            folderDialog.open()
        else
            addMenu.open()
    }

    function rename(kind, target, title) {
        root.renaming = ""
        if (kind === "project")
            Backend.renameProject(target, title)
        else
            Backend.renameThread(target, title)
    }

    // The profile shown, with two or more: the others are a click away, and
    // say when a chat there waits for an answer.
    readonly property var shownProfile: session.profiles.find(profile => profile.id === session.profile) ?? null
    readonly property var waitingElsewhere: session.profiles.filter(profile => profile.id !== session.profile && profile.waiting > 0)

    RowLayout {
        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.smallSpacing
        Layout.rightMargin: Kirigami.Units.smallSpacing
        Layout.topMargin: Kirigami.Units.smallSpacing
        visible: root.session.profiles.length > 1
        spacing: Kirigami.Units.smallSpacing

        QQC2.ToolButton {
            id: profileButton

            Layout.fillWidth: true
            icon.name: "activities"
            focusPolicy: Qt.NoFocus
            onClicked: profileMenu.popup(profileButton, 0, profileButton.height)

            QQC2.ToolTip.text: "The profile shown; it follows the Plasma activity it is tied to (Settings)"
            QQC2.ToolTip.visible: hovered
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

            contentItem: RowLayout {
                spacing: Kirigami.Units.smallSpacing

                Kirigami.Icon {
                    source: profileButton.icon.name
                    implicitWidth: Kirigami.Units.iconSizes.small
                    implicitHeight: Kirigami.Units.iconSizes.small
                }

                QQC2.Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    text: root.shownProfile ? root.shownProfile.name : ""
                    font.bold: true
                    elide: Text.ElideRight
                }

                Kirigami.Icon {
                    source: "arrow-down"
                    implicitWidth: Kirigami.Units.iconSizes.small
                    implicitHeight: Kirigami.Units.iconSizes.small
                }
            }
        }

        // Chats waiting in the other profiles: one, by its name; more, together.
        QQC2.ToolButton {
            visible: root.session.elsewhereWaiting > 0
            onClicked: profileMenu.popup(profileButton, 0, profileButton.height)

            QQC2.ToolTip.text: root.session.elsewhereWaiting === 1 ? "A chat in another profile waits for your answer" : root.session.elsewhereWaiting + " chats in other profiles wait for your answer"
            QQC2.ToolTip.visible: hovered
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

            contentItem: RowLayout {
                spacing: Kirigami.Units.smallSpacing

                QQC2.Label {
                    textFormat: Text.PlainText
                    text: root.waitingElsewhere.length === 1 ? root.waitingElsewhere[0].name + " · " + root.session.elsewhereWaiting
                                                             : root.session.elsewhereWaiting + " elsewhere"
                    color: Kirigami.Theme.neutralTextColor
                }

                // The plain mark, which takes the colour: `dialog-question`
                // is a picture with colours of its own.
                Kirigami.Icon {
                    source: "question"
                    fallback: "dialog-question"
                    color: Kirigami.Theme.neutralTextColor
                    implicitWidth: Kirigami.Units.iconSizes.small
                    implicitHeight: Kirigami.Units.iconSizes.small
                }
            }
        }
    }

    QQC2.Menu {
        id: profileMenu

        Repeater {
            model: root.session.profiles

            QQC2.MenuItem {
                id: profileItem

                required property var modelData

                checkable: true
                checked: modelData.id === root.session.profile
                text: modelData.name
                onTriggered: Backend.showProfile(modelData.id)

                contentItem: RowLayout {
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.Label {
                        textFormat: Text.PlainText
                        Layout.fillWidth: true
                        Layout.leftMargin: profileItem.indicator ? profileItem.indicator.width + Kirigami.Units.smallSpacing : 0
                        text: profileItem.text
                        font.bold: profileItem.checked
                        elide: Text.ElideRight
                    }

                    QQC2.Label {
                        textFormat: Text.PlainText
                        visible: profileItem.modelData.waiting > 0
                        text: profileItem.modelData.waiting + " waiting"
                        color: Kirigami.Theme.neutralTextColor
                    }
                }
            }
        }
    }

    QQC2.ToolButton {
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.smallSpacing
        icon.name: "document-new"
        text: "New scratch chat"
        onClicked: Backend.newScratchChat()

        QQC2.ToolTip.text: "A chat in a folder of its own, in no project"
        QQC2.ToolTip.visible: hovered
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
    }

    // Narrows the list to the threads whose title, or whose project's
    // title, holds every word typed (`kapelle_core::window::sidebar::sidebar`).
    Kirigami.SearchField {
        id: filter

        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.smallSpacing
        Layout.rightMargin: Kirigami.Units.smallSpacing
        Layout.bottomMargin: Kirigami.Units.smallSpacing
        placeholderText: "Filter threads…"
        // Kirigami's own focus shortcut: off while a page covers the
        // sidebar, and it selects what was typed before. Off while the
        // sidebar is put away too; the window's own Ctrl+K brings it out.
        focusSequences: root.visible ? ["Ctrl+K"] : []
        // Filter as typed, not on Enter.
        autoAccept: false
        onTextChanged: Backend.setFilter(text)
        Keys.onEscapePressed: text = ""
    }

    QQC2.ScrollView {
        Layout.fillWidth: true
        Layout.fillHeight: true

        ListView {
            id: list

            model: Backend.sidebar
            clip: true
            reuseItems: false

            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 2
                visible: root.session.filtering && list.count === 0
                text: "No threads match"
            }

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
                        required property int color
                        required property bool scratch
                        required property string machine
                        required property string away
                        required property int index

                        // Crisp hairline above every project after the first.
                        readonly property real gap: index === 0 ? 0 : 10

                        width: ListView.view.width
                        topInset: gap
                        topPadding: topInset + 3
                        bottomPadding: bottomInset + 3
                        onClicked: Backend.toggleFold(row_id)

                        background: Item {
                            Rectangle {
                                visible: projectRow.index > 0
                                anchors.left: parent.left
                                anchors.right: parent.right
                                anchors.leftMargin: 6
                                anchors.rightMargin: 6
                                y: 4
                                height: 1
                                color: Kirigami.Theme.disabledTextColor
                                opacity: 0.22
                            }
                            Rectangle {
                                anchors.fill: parent
                                anchors.topMargin: projectRow.gap
                                radius: 5
                                color: projectRow.down ? Kirigami.ColorUtils.tintWithAlpha(Kirigami.Theme.backgroundColor, Kirigami.Theme.textColor, 0.14)
                                     : projectRow.hovered ? Kirigami.ColorUtils.tintWithAlpha(Kirigami.Theme.backgroundColor, Kirigami.Theme.textColor, 0.07)
                                     : "transparent"

                                border {
                                    color: Kirigami.Theme.highlightColor
                                    width: projectRow.visualFocus || projectRow.activeFocus ? 1 : 0
                                }
                            }
                        }

                        contentItem: RowLayout {
                            spacing: Kirigami.Units.smallSpacing

                            Kirigami.Icon {
                                source: projectRow.open ? "arrow-down" : "arrow-right"
                                implicitWidth: Kirigami.Units.iconSizes.small
                                implicitHeight: Kirigami.Units.iconSizes.small
                            }

                            LetterTile {
                                title: projectRow.title
                                colorIndex: projectRow.color
                            }

                            QQC2.Label {
                                textFormat: Text.PlainText
                                Layout.fillWidth: true
                                // With a machine's name, that name follows it.
                                Layout.maximumWidth: projectRow.machine !== "" ? implicitWidth : Number.POSITIVE_INFINITY
                                visible: root.renaming !== projectRow.row_id
                                text: projectRow.title
                                font.bold: true
                                elide: Text.ElideRight
                            }

                            RenameField {
                                Layout.fillWidth: true
                                visible: root.renaming === projectRow.row_id
                                was: projectRow.title
                                onDone: title => root.rename("project", projectRow.project, title)
                                onCancelled: root.renaming = ""
                            }

                            // The other machine it is on; marked while that
                            // is disconnected, or when it isn't in the
                            // settings (`away` says which). A long title
                            // gives way to it, and a long name of its own is
                            // cut.
                            RowLayout {
                                Layout.fillWidth: true
                                Layout.minimumWidth: implicitWidth
                                visible: projectRow.machine !== "" && root.renaming !== projectRow.row_id
                                spacing: Kirigami.Units.smallSpacing

                                QQC2.ToolTip.text: projectRow.away
                                QQC2.ToolTip.visible: projectRow.away !== "" && machineHover.hovered
                                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

                                HoverHandler {
                                    id: machineHover
                                }

                                Kirigami.Icon {
                                    visible: projectRow.away !== ""
                                    source: "network-disconnect"
                                    color: Kirigami.Theme.negativeTextColor
                                    implicitWidth: Kirigami.Units.iconSizes.small
                                    implicitHeight: Kirigami.Units.iconSizes.small
                                }

                                // It takes the row's spare width: with nothing
                                // else to grow, the layout would spread it
                                // between every item instead.
                                QQC2.Label {
                                    textFormat: Text.PlainText
                                    Layout.fillWidth: true
                                    Layout.preferredWidth: Math.min(implicitWidth, Kirigami.Units.gridUnit * 6)
                                    Layout.minimumWidth: Layout.preferredWidth
                                    text: projectRow.machine
                                    color: projectRow.away !== "" ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.disabledTextColor
                                    elide: Text.ElideRight
                                }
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
                            onTapped: projectRow.scratch ? scratchMenu.show(projectRow.project)
                                                         : projectMenu.show(projectRow.row_id, projectRow.project, projectRow.title, projectRow.color)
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
                        implicitHeight: implicitContentHeight + topPadding + bottomPadding
                        verticalPadding: 3
                        leftPadding: 22
                        onClicked: Backend.toggleFold(row_id)

                        contentItem: RowLayout {
                            spacing: 5

                            Kirigami.Icon {
                                source: settledRow.open ? "arrow-down" : "arrow-right"
                                implicitWidth: 12
                                implicitHeight: 12
                            }

                            QQC2.Label {
                                textFormat: Text.PlainText
                                Layout.fillWidth: true
                                text: "Settled · " + settledRow.count
                                font.pixelSize: 11.5
                                font.weight: Font.Medium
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
                        required property int color
                        required property string project_title
                        required property bool scratch
                        required property string machine
                        required property string away
                        required property string detail

                        readonly property bool working: kind === "working"

                        width: ListView.view.width
                        implicitHeight: implicitContentHeight + topPadding + bottomPadding
                        verticalPadding: 3
                        leftPadding: kind === "working" ? Kirigami.Units.largeSpacing : (kind === "settled" ? 30 : 22)
                        highlighted: thread === root.session.threadId
                        text: title
                        onClicked: Backend.openThread(thread)

                        Rectangle {
                            visible: !threadRow.working
                            x: 13
                            y: 0
                            width: threadRow.highlighted ? 2 : 1
                            height: parent.height
                            radius: threadRow.highlighted ? 1 : 0
                            color: threadRow.highlighted ? Kirigami.Theme.highlightColor : Kirigami.Theme.disabledTextColor
                            opacity: threadRow.highlighted ? 1.0 : 0.2
                        }

                        contentItem: RowLayout {
                            spacing: Kirigami.Units.smallSpacing

                            // On the shelf of working threads: whose project it is.
                            LetterTile {
                                Layout.alignment: Qt.AlignTop
                                Layout.topMargin: Math.max(0, (threadTitle.implicitHeight - height) / 2)
                                visible: threadRow.working
                                title: threadRow.project_title
                                colorIndex: threadRow.color
                            }

                            ColumnLayout {
                                Layout.fillWidth: true
                                visible: root.renaming !== threadRow.row_id
                                spacing: 0

                                QQC2.Label {
                                    id: threadTitle

                                    textFormat: Text.PlainText
                                    Layout.fillWidth: true
                                    text: threadRow.title
                                    elide: Text.ElideRight
                                    color: threadRow.kind === "settled" ? Kirigami.Theme.disabledTextColor : Kirigami.Theme.textColor
                                }

                                QQC2.Label {
                                    textFormat: Text.PlainText
                                    Layout.fillWidth: true
                                    visible: threadRow.working && threadRow.project_title !== ""
                                    // `{project} · running on {name}`: its jobs there are all it does.
                                    text: threadRow.detail !== "" ? threadRow.project_title + " · " + threadRow.detail : threadRow.project_title
                                    elide: Text.ElideRight
                                    color: Kirigami.Theme.disabledTextColor
                                    font: Kirigami.Theme.smallFont
                                }
                            }

                            RenameField {
                                Layout.fillWidth: true
                                visible: root.renaming === threadRow.row_id
                                was: threadRow.title
                                onDone: title => root.rename("thread", threadRow.thread, title)
                                onCancelled: root.renaming = ""
                            }

                            // Waiting for an answer: in the colour the chat
                            // says "Waiting for you" in.
                            Kirigami.Icon {
                                visible: threadRow.needs_user
                                source: "question"
                                fallback: "dialog-question"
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

                            // Its project's machine is disconnected, or not
                            // in the settings.
                            Kirigami.Icon {
                                visible: threadRow.working && threadRow.away !== ""
                                source: "network-disconnect"
                                color: Kirigami.Theme.negativeTextColor
                                implicitWidth: Kirigami.Units.iconSizes.small
                                implicitHeight: Kirigami.Units.iconSizes.small

                                QQC2.ToolTip.text: threadRow.away
                                QQC2.ToolTip.visible: awayHover.hovered
                                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

                                HoverHandler {
                                    id: awayHover
                                }
                            }

                            Spinner {
                                visible: threadRow.working && !threadRow.needs_user
                            }
                        }

                        TapHandler {
                            acceptedButtons: Qt.RightButton
                            onTapped: threadMenu.show(threadRow.row_id, threadRow.thread, threadRow.kind, threadRow.scratch)
                        }
                    }
                }
            }

            Kirigami.PlaceholderMessage {
                anchors.centerIn: parent
                width: parent.width - Kirigami.Units.gridUnit * 2
                visible: !root.session.filtering && list.count === 0
                text: "No projects yet"
                explanation: "A project is a folder your agents work in."
                // What the button at the foot does, where the eye is.
                helpfulAction: Kirigami.Action {
                    icon.name: "folder-new"
                    text: "Add project"
                    onTriggered: root.addProject()
                }

                QQC2.ToolButton {
                    Layout.alignment: Qt.AlignHCenter
                    icon.name: "document-import"
                    text: "Import from T3 Code…"
                    onClicked: root.importRequested()
                }
            }
        }
    }

    UsageMeter {
        Layout.fillWidth: true
        usage: root.session.usage
        showClaude: root.session.showClaudeUsage
        showCodex: root.session.showCodexUsage
        showAntigravity: root.session.showAntigravityUsage
        folded: root.session.foldedUsage
        onFoldRequested: (provider, folded) => Backend.setUsageFolded(provider, folded)
    }

    Kirigami.Separator {
        Layout.fillWidth: true
    }

    RowLayout {
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.smallSpacing

        QQC2.ToolButton {
            id: addButton

            Layout.fillWidth: true
            icon.name: "folder-new"
            text: "Add project"
            onClicked: root.addProject()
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

    // Above its button, which is at the bottom of the window.
    QQC2.Menu {
        id: addMenu

        parent: addButton
        y: -height

        QQC2.MenuItem {
            text: "On this computer…"
            icon.name: "computer"
            onTriggered: folderDialog.open()
        }

        Repeater {
            model: root.session.machines

            QQC2.MenuItem {
                required property var modelData

                text: "On " + modelData.name + "…"
                icon.name: "network-server"
                onTriggered: root.addOnRequested(modelData.name)
            }
        }
    }

    QQC2.Menu {
        id: threadMenu

        property string rowId: ""
        property string thread: ""
        property string kind: ""
        property bool scratch: false

        function show(rowId, thread, kind, scratch) {
            threadMenu.rowId = rowId
            threadMenu.thread = thread
            threadMenu.kind = kind
            threadMenu.scratch = scratch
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

        // A scratch chat has a profile of its own; other threads go with
        // their project. Before the separator, while there is somewhere to go.
        Instantiator {
            model: threadMenu.scratch && root.session.profiles.length > 1 ? 1 : 0

            delegate: MoveToMenu {
                onPicked: profile => Backend.moveThread(threadMenu.thread, profile)
            }
            onObjectAdded: (index, menu) => threadMenu.insertMenu(threadMenu.count - 2, menu)
            onObjectRemoved: (index, menu) => threadMenu.removeMenu(menu)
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

    // Scratch's: it can't be renamed, recoloured or removed.
    QQC2.Menu {
        id: scratchMenu

        property string project: ""

        function show(project) {
            scratchMenu.project = project
            popup()
        }

        QQC2.MenuItem {
            text: "New scratch chat"
            icon.name: "list-add"
            onTriggered: Backend.newThread(scratchMenu.project)
        }
    }

    QQC2.Menu {
        id: projectMenu

        property string rowId: ""
        property string project: ""
        property string projectTitle: ""
        property int projectColor: -1

        function show(rowId, project, title, color) {
            projectMenu.rowId = rowId
            projectMenu.project = project
            projectMenu.projectTitle = title
            projectMenu.projectColor = color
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

        QQC2.Menu {
            id: colours

            title: "Change colour"
            icon.name: "color-management"

            Repeater {
                model: 8

                QQC2.MenuItem {
                    id: colourItem

                    required property int index

                    text: swatch.names[index]
                    onTriggered: Backend.setProjectColor(projectMenu.project, index)

                    contentItem: RowLayout {
                        spacing: Kirigami.Units.smallSpacing

                        LetterTile {
                            id: swatch

                            title: projectMenu.projectTitle
                            colorIndex: colourItem.index
                        }

                        QQC2.Label {
                            textFormat: Text.PlainText
                            Layout.fillWidth: true
                            text: colourItem.text
                            // The colour it has now.
                            font.bold: projectMenu.projectColor === colourItem.index
                        }
                    }
                }
            }
        }

        Instantiator {
            model: root.session.profiles.length > 1 ? 1 : 0

            delegate: MoveToMenu {
                onPicked: profile => Backend.moveProject(projectMenu.project, profile)
            }
            onObjectAdded: (index, menu) => projectMenu.insertMenu(projectMenu.count - 2, menu)
            onObjectRemoved: (index, menu) => projectMenu.removeMenu(menu)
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
    ConfirmDialog {
        id: confirm

        property var action: null

        function ask(title, subtitle, actionText, action) {
            confirm.title = title
            confirm.subtitle = subtitle
            confirm.actionText = actionText
            confirm.action = action
            open()
        }

        onConfirmed: {
            if (confirm.action)
                confirm.action()
        }
    }
}
