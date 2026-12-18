import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Dialogs
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import kapelle
import kapelle.compose
import "rows" as Rows

// Where a message is written, in Markdown, and what it goes with: the
// model, its options, the permission mode.
ColumnLayout {
    id: root

    required property var session
    // The thread whose message this is; its draft is kept when another opens.
    readonly property string threadId: session.threadId
    // Drafts by thread id, kept by the window while Kapelle runs.
    required property var drafts
    // Pasted images not sent yet, by thread id, kept the same way.
    required property var imageDrafts
    // Attached files not sent yet, by thread id, kept the same way.
    property var fileDrafts: ({})
    // A layer (the settings, the reader) covers the chat.
    property bool covered: false
    // What the composer held for the thread shown before.
    property string shownThread: ""

    // What is written and not sent yet.
    readonly property alias text: area.text
    // A thread whose agent Kapelle doesn't have (a Codex chat from T3
    // Code), or an agent's own subagent: it is read, not written to.
    readonly property bool readOnly: session.threadReadOnly || session.subagentReadOnly
    // Images pasted and not sent yet: `{mediaType, data, url}` each.
    property var images: []
    // Files attached and not sent yet: `{name, size, data}` each.
    property var files: []
    // The most base64 one message holds, images and files together, so it
    // fits in one frame to a remote Kapelle (16 MiB) with one file of the
    // 10 MiB a file may have.
    readonly property int maxAttachedData: 14 * 1024 * 1024
    // How much of it the message holds.
    readonly property int attachedData: images.reduce((sum, known) => sum + known.data.length, 0) + files.reduce((sum, known) => sum + known.data.length, 0)

    signal draftChanged(string thread, string text)
    signal imageDraftChanged(string thread, var images)
    signal fileDraftChanged(string thread, var files)
    // A command in the strip of running work was picked: its item.
    signal revealRequested(string item)

    // The chat's text size (Settings).
    readonly property real pointSize: session.textSize > 0 ? session.textSize : Kirigami.Theme.defaultFont.pointSize

    // ---- The commands the agent takes, offered when a message starts with `/`

    readonly property var commands: session.commands ?? []
    // The word after the slash while the cursor is in it; null otherwise.
    readonly property var slashQuery: {
        const text = area.text
        if (!text.startsWith("/"))
            return null
        const end = text.search(/\s/)
        const wordEnd = end < 0 ? text.length : end
        if (area.cursorPosition < 1 || area.cursorPosition > wordEnd)
            return null
        return text.slice(1, wordEnd)
    }
    // The commands that match, those beginning with the word first.
    readonly property var slashMatches: {
        if (slashQuery === null)
            return []
        const query = slashQuery.toLowerCase()
        const byName = (a, b) => a.name.localeCompare(b.name)
        const starting = commands.filter(c => c.name.toLowerCase().startsWith(query)).sort(byName)
        const inside = commands.filter(c => !c.name.toLowerCase().startsWith(query) && c.name.toLowerCase().includes(query)).sort(byName)
        return starting.concat(inside)
    }
    property int slashIndex: 0
    // Esc closed the menu; it opens again once the message no longer
    // starts with a slash.
    property bool slashDismissed: false
    readonly property bool slashOpen: slashMatches.length > 0 && !slashDismissed && area.activeFocus
    onSlashMatchesChanged: slashIndex = 0
    onSlashQueryChanged: {
        if (slashQuery === null)
            slashDismissed = false
    }

    // Puts `/name ` at the start of the message; with `now`, sends it.
    function complete(command, now) {
        const text = area.text
        const end = text.search(/\s/)
        const rest = end < 0 ? "" : text.slice(end).replace(/^\s+/, "")
        if (now && rest === "") {
            area.text = "/" + command.name
            root.send()
            return
        }
        area.text = "/" + command.name + " " + rest
        area.cursorPosition = command.name.length + 2
        area.forceActiveFocus()
    }

    // Tokens as few figures: 61812 → 62k, 1000000 → 1M.
    function tokens(n) {
        if (n >= 1000000)
            return (Math.round(n / 100000) / 10) + "M"
        if (n >= 1000)
            return Math.round(n / 1000) + "k"
        return String(n)
    }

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
    // `thread`'s notification was clicked: if it is the one shown, to the
    // first secret it asks for, if it does, even over a draft; the user
    // comes to answer it.
    function answerNotified(thread) {
        if (thread === root.threadId)
            secretCards.takeFocus()
    }

    // Back to the thread: to the message being written, or to the first
    // secret asked for if nothing is.
    function focusEnd() {
        area.cursorPosition = area.length
        if (area.text === "" && secretCards.takeFocus())
            return
        if (!root.readOnly)
            area.forceActiveFocus()
    }

    function send() {
        const text = area.text
        const images = root.images
        const files = root.files
        if (root.readOnly || (text.trim() === "" && images.length === 0 && files.length === 0))
            return
        failure.visible = false
        area.clear()
        root.images = []
        root.files = []
        root.draftChanged(root.threadId, "")
        root.imageDraftChanged(root.threadId, [])
        root.fileDraftChanged(root.threadId, [])
        Backend.send(text, images.map(image => ({ mediaType: image.mediaType, data: image.data })), files.map(file => ({ name: file.name, data: file.data })))
    }

    function fail(message) {
        failure.text = message
        failure.visible = true
    }

    // The clipboard's image, if it holds one, joins the message: true then.
    function pasteImage() {
        const image = Backend.pasteImage()
        if (!image)
            return false
        if (root.attachedData + image.data.length > root.maxAttachedData) {
            root.fail("That's as many images and files as one message can take.")
            return true
        }
        root.images = root.images.concat([image])
        return true
    }

    // Files picked or dropped (`file://` URLs) join the message: images as
    // if pasted, other files as they are. What can't is said.
    function attachUrls(urls) {
        if (root.readOnly || urls.length === 0)
            return
        const read = Backend.attachFiles(urls)
        const problems = read.problem === "" ? [] : [read.problem]
        let held = root.attachedData
        const fits = item => {
            if (held + item.data.length > root.maxAttachedData)
                return false
            held += item.data.length
            return true
        }
        const images = read.images.filter(fits)
        const files = read.files.filter(fits)
        if (images.length + files.length < read.images.length + read.files.length)
            problems.push("That's as many images and files as one message can take: not all of them were attached.")
        root.images = root.images.concat(images)
        root.files = root.files.concat(files)
        if (problems.length > 0)
            root.fail(problems.join("\n"))
        else
            failure.visible = false
        area.forceActiveFocus()
    }

    function removeFile(index) {
        const kept = root.files.slice()
        kept.splice(index, 1)
        root.files = kept
        area.forceActiveFocus()
    }

    function removeImage(index) {
        const kept = root.images.slice()
        kept.splice(index, 1)
        root.images = kept
        area.forceActiveFocus()
    }

    onThreadIdChanged: {
        if (shownThread !== "") {
            root.draftChanged(shownThread, area.text)
            root.imageDraftChanged(shownThread, root.images)
            root.fileDraftChanged(shownThread, root.files)
        }
        shownThread = threadId
        area.text = drafts[threadId] ?? ""
        root.images = imageDrafts[threadId] ?? []
        root.files = fileDrafts[threadId] ?? []
        area.cursorPosition = area.length
        failure.visible = false
        // Files Kapelle was started to attach (for pictures).
        if (threadId !== "") {
            const first = Backend.takeStartFiles()
            if (first.length > 0)
                root.attachUrls(first)
        }
        if (threadId !== "" && !readOnly)
            area.forceActiveFocus()
    }

    Connections {
        target: root.session

        // `/model` or `/effort` with nothing after them: the picker opens
        // (the models', the one there is).
        function onPickerRequested() {
            Qt.callLater(picker.openModels)
        }

        // The message wasn't taken: it goes back, with the reason.
        function onSendFailed(text, message, images, files) {
            if (text !== "")
                area.text = area.text === "" ? text : text + "\n" + area.text
            if (images.length > 0)
                root.images = images.concat(root.images)
            if (files.length > 0)
                root.files = files.concat(root.files)
            failure.text = message
            failure.visible = true
            area.forceActiveFocus()
        }
    }

    // What the agent runs on the machine the project is on, until it ends.
    PcJobs {
        Layout.fillWidth: true
        jobs: root.session.pcJobs ?? []
        outputs: root.session.jobOutputs ?? ({})
        machine: root.session.threadMachine
        away: root.session.threadMachineAway
        since: root.session.threadMachineSince
        showMeMissing: root.session.threadShowMe ?? ""
        onStopRequested: job => Backend.stopJob(job)
        onShowMeRequested: job => Backend.showJob(job)
        onWatchRequested: (job, watch) => Backend.watchJob(job, watch)
    }

    // The secrets the agent waits for: a card each, which takes the focus
    // from an empty composer, so the secret isn't typed into the message.
    SecretCards {
        id: secretCards

        Layout.fillWidth: true
        asks: root.session.secrets ?? []
        threadId: root.threadId
        composer: area
        covered: root.covered
    }

    // What the agent runs in the background, until it ends: one line each.
    ColumnLayout {
        id: running

        // Now, once a second while there is something to time.
        property real now: Date.now()

        Layout.fillWidth: true
        visible: (root.session.background ?? []).length > 0
        spacing: 0

        Timer {
            running: running.visible
            interval: 1000
            repeat: true
            triggeredOnStart: true
            onTriggered: running.now = Date.now()
        }

        Kirigami.Separator {
            Layout.fillWidth: true
        }

        Repeater {
            model: root.session.background ?? []

            QQC2.ItemDelegate {
                id: task

                required property var modelData

                readonly property int seconds: Math.max(0, Math.floor((running.now - modelData.startedAt) / 1000))

                // A task, or a subagent of the agent's own, opens its view;
                // a command is shown where it was run.
                readonly property bool isTask: modelData.kind === "task"
                readonly property bool hasItem: modelData.item !== null && modelData.item !== undefined

                Layout.fillWidth: true
                enabled: isTask || hasItem
                onClicked: {
                    if (isTask)
                        Backend.openTask(modelData.id)
                    else if (modelData.kind === "subagent")
                        Backend.openSubagent(modelData.item)
                    else
                        root.revealRequested(modelData.item)
                }

                contentItem: RowLayout {
                    spacing: Kirigami.Units.smallSpacing

                    // A task or subagent that waits for the user says so, not spinning.
                    Rows.StateMark {
                        status: task.modelData.state || "running"
                    }

                    Kirigami.Icon {
                        source: task.modelData.kind === "command" ? "utilities-terminal" : "system-users"
                        implicitWidth: Kirigami.Units.iconSizes.small
                        implicitHeight: Kirigami.Units.iconSizes.small
                    }

                    QQC2.Label {
                        textFormat: Text.PlainText
                        Layout.fillWidth: true
                        elide: Text.ElideRight
                        text: (task.modelData.agent !== "" ? task.modelData.agent + " · " : "") + (task.modelData.description !== "" ? task.modelData.description : "Working…")
                        color: Kirigami.Theme.textColor
                    }

                    QQC2.Label {
                        textFormat: Text.PlainText
                        visible: task.modelData.lastTool !== ""
                        text: task.modelData.lastTool
                        color: Kirigami.Theme.disabledTextColor
                        font: Qt.font({ family: "monospace", pointSize: Kirigami.Theme.smallFont.pointSize })
                    }

                    QQC2.Label {
                        textFormat: Text.PlainText
                        text: Math.floor(task.seconds / 60) + ":" + String(task.seconds % 60).padStart(2, "0")
                        color: Kirigami.Theme.disabledTextColor
                        font.features: { "tnum": 1 }
                    }

                    QQC2.ToolButton {
                        visible: task.isTask
                        icon.name: "media-playback-stop"
                        display: QQC2.AbstractButton.IconOnly
                        text: "Stop"
                        focusPolicy: Qt.NoFocus
                        implicitHeight: Kirigami.Units.iconSizes.small + Kirigami.Units.smallSpacing * 2
                        onClicked: Backend.stopTask(task.modelData.id)

                        QQC2.ToolTip.text: "Stop the task"
                        QQC2.ToolTip.visible: hovered
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    }
                }

                QQC2.ToolTip.text: !enabled ? "" : modelData.kind === "command" ? "Show it in the thread" : "Show what the subagent did"
                QQC2.ToolTip.visible: hovered && enabled
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
            }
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

    // In place of the message and Send, for a thread that can't be sent to.
    QQC2.Label {
        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.largeSpacing
        visible: root.readOnly
        textFormat: Text.PlainText
        text: root.session.readOnlyReason
        color: Kirigami.Theme.disabledTextColor
        horizontalAlignment: Text.AlignHCenter
        wrapMode: Text.Wrap
    }

    // The images pasted into the message, above it: each with a button
    // that takes it out.
    Flow {
        id: pastedImages

        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.smallSpacing
        Layout.rightMargin: Kirigami.Units.smallSpacing
        Layout.topMargin: Kirigami.Units.smallSpacing
        visible: root.images.length > 0 && !root.readOnly
        spacing: Kirigami.Units.smallSpacing

        Repeater {
            model: root.images

            Item {
                id: pastedImage

                required property var modelData
                required property int index

                width: thumbnail.paintedWidth > 0 ? thumbnail.paintedWidth : thumbnail.height
                height: Kirigami.Units.gridUnit * 4

                Image {
                    id: thumbnail

                    anchors.left: parent.left
                    anchors.top: parent.top
                    height: parent.height
                    width: Kirigami.Units.gridUnit * 12
                    source: pastedImage.modelData.url
                    fillMode: Image.PreserveAspectFit
                    horizontalAlignment: Image.AlignLeft
                    asynchronous: true
                    smooth: true
                }

                Rectangle {
                    anchors.fill: parent
                    color: "transparent"
                    border.color: Kirigami.Theme.disabledTextColor
                    border.width: 1
                    opacity: 0.5
                }

                QQC2.ToolButton {
                    anchors.top: parent.top
                    anchors.right: parent.right
                    icon.name: "edit-delete-remove"
                    icon.width: Kirigami.Units.iconSizes.small
                    icon.height: Kirigami.Units.iconSizes.small
                    display: QQC2.AbstractButton.IconOnly
                    text: "Remove"
                    onClicked: root.removeImage(pastedImage.index)

                    background: Rectangle {
                        radius: height / 2
                        color: Kirigami.Theme.backgroundColor
                        opacity: parent.hovered ? 1 : 0.8
                    }

                    QQC2.ToolTip.text: text
                    QQC2.ToolTip.visible: hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
            }
        }
    }

    // The files attached to the message, above it: each with its size and
    // a button that takes it out.
    Flow {
        id: attachedFiles

        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.smallSpacing
        Layout.rightMargin: Kirigami.Units.smallSpacing
        Layout.topMargin: Kirigami.Units.smallSpacing
        visible: root.files.length > 0 && !root.readOnly
        spacing: Kirigami.Units.smallSpacing

        Repeater {
            model: root.files

            Kirigami.Chip {
                id: fileChip

                required property var modelData
                required property int index

                text: modelData.name + " · " + modelData.size
                icon.name: "mail-attachment"
                checkable: false
                closable: true
                onRemoved: root.removeFile(fileChip.index)
            }
        }
    }

    QQC2.ScrollView {
        id: field

        Layout.fillWidth: true
        Layout.margins: Kirigami.Units.smallSpacing
        visible: !root.readOnly
        // One line to ten, then it scrolls.
        Layout.preferredHeight: Math.min(area.implicitHeight, metrics.lineSpacing * 10 + area.topPadding + area.bottomPadding)

        QQC2.TextArea {
            id: area

            cursorDelegate: TextCursor {}
            placeholderText: "Write in Markdown (/ for commands)"
            textFormat: TextEdit.PlainText
            wrapMode: TextEdit.Wrap
            font: Qt.font({ family: Kirigami.Theme.defaultFont.family, pointSize: root.pointSize })

            Keys.onPressed: event => {
                // An image on the clipboard joins the message; text is
                // pasted as ever.
                const paste = event.matches(StandardKey.Paste) || (event.key === Qt.Key_Insert && event.modifiers === Qt.ShiftModifier)
                if (paste && root.pasteImage()) {
                    event.accepted = true
                    return
                }
                const enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
                if (root.slashOpen) {
                    const picked = root.slashMatches[root.slashIndex]
                    if (event.key === Qt.Key_Down || event.key === Qt.Key_Up) {
                        const step = event.key === Qt.Key_Down ? 1 : -1
                        root.slashIndex = (root.slashIndex + step + root.slashMatches.length) % root.slashMatches.length
                        event.accepted = true
                        return
                    }
                    if (event.key === Qt.Key_Tab || (enter && !(event.modifiers & Qt.ShiftModifier))) {
                        // Enter on a command that takes nothing sends it.
                        root.complete(picked, enter && picked.argumentHint === "")
                        event.accepted = true
                        return
                    }
                    if (event.key === Qt.Key_Escape) {
                        root.slashDismissed = true
                        event.accepted = true
                        return
                    }
                }
                // Enter sends; with Shift it is a new line.
                if (enter && !(event.modifiers & Qt.ShiftModifier)) {
                    event.accepted = true
                    root.send()
                }
            }

            // Markdown as it will look; its symbols show on the line being
            // edited.
            ComposerStyle {
                document: area.textDocument
                cursorPosition: area.cursorPosition
                font: area.font
                symbolColor: Kirigami.Theme.disabledTextColor
                linkColor: Kirigami.Theme.linkColor
                codeBackground: Qt.alpha(Kirigami.Theme.textColor, 0.08)
                codeFamily: Kirigami.Theme.fixedWidthFont.family
            }
        }
    }

    FontMetrics {
        id: metrics
        font: area.font
    }

    // The commands that match what is typed, above the message.
    QQC2.Popup {
        id: slashMenu

        parent: field
        x: 0
        y: -height - Kirigami.Units.smallSpacing
        width: field.width
        height: Math.min(slashList.contentHeight, Kirigami.Units.gridUnit * 16) + topPadding + bottomPadding
        padding: Kirigami.Units.smallSpacing
        visible: root.slashOpen
        closePolicy: QQC2.Popup.NoAutoClose
        focus: false

        ListView {
            id: slashList

            anchors.fill: parent
            clip: true
            model: root.slashMatches
            currentIndex: root.slashIndex
            onCurrentIndexChanged: positionViewAtIndex(currentIndex, ListView.Contain)
            QQC2.ScrollBar.vertical: QQC2.ScrollBar {}

            delegate: QQC2.ItemDelegate {
                id: entry

                required property var modelData
                required property int index

                width: ListView.view.width
                highlighted: index === root.slashIndex
                focusPolicy: Qt.NoFocus
                onClicked: root.complete(modelData, false)

                contentItem: RowLayout {
                    spacing: Kirigami.Units.largeSpacing

                    QQC2.Label {
                        textFormat: Text.PlainText
                        text: "/" + entry.modelData.name
                        font: Qt.font({ family: "monospace", pointSize: Kirigami.Theme.defaultFont.pointSize, bold: true })
                        color: entry.highlighted ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.textColor
                    }

                    QQC2.Label {
                        textFormat: Text.PlainText
                        Layout.maximumWidth: slashList.width / 3
                        visible: entry.modelData.argumentHint !== ""
                        text: entry.modelData.argumentHint
                        elide: Text.ElideRight
                        font: Qt.font({ family: "monospace", pointSize: Kirigami.Theme.smallFont.pointSize })
                        color: entry.highlighted ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.disabledTextColor
                    }

                    QQC2.Label {
                        textFormat: Text.PlainText
                        Layout.fillWidth: true
                        text: entry.modelData.description
                        elide: Text.ElideRight
                        maximumLineCount: 1
                        color: entry.highlighted ? Kirigami.Theme.highlightedTextColor : Kirigami.Theme.disabledTextColor
                    }
                }
            }
        }
    }

    // What the message goes with, and Send; none of it for a thread that
    // can't be sent to.
    RowLayout {
        id: bar

        // A narrow window: the row gives up what it can do without, so
        // that Send stays in the window.
        readonly property bool tight: root.width < Kirigami.Units.gridUnit * 36

        Layout.fillWidth: true
        Layout.leftMargin: Kirigami.Units.smallSpacing
        Layout.rightMargin: Kirigami.Units.smallSpacing
        Layout.bottomMargin: Kirigami.Units.smallSpacing
        visible: !root.readOnly
        spacing: Kirigami.Units.smallSpacing

        // Files to go with the message, picked; or dropped on the chat.
        QQC2.ToolButton {
            icon.name: "mail-attachment"
            text: "Attach files"
            display: QQC2.AbstractButton.IconOnly
            onClicked: fileDialog.open()

            QQC2.ToolTip.text: "Attach files (or drop them on the chat)"
            QQC2.ToolTip.visible: hovered
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
        }

        ModelPicker {
            id: picker

            session: root.session
            compact: bar.tight
        }

        Item {
            Layout.fillWidth: true
        }

        // How much of the model's context the thread fills.
        RowLayout {
            id: meter

            readonly property real used: root.session.contextUsed
            readonly property real window: root.session.contextWindow
            readonly property real share: window > 0 ? Math.min(1, used / window) : 0
            readonly property color tint: share >= 0.9 ? Kirigami.Theme.negativeTextColor : share >= 0.7 ? Kirigami.Theme.neutralTextColor : Kirigami.Theme.disabledTextColor

            visible: window > 0
            spacing: Kirigami.Units.smallSpacing

            Rectangle {
                // The numbers say it too.
                visible: !bar.tight
                implicitWidth: Kirigami.Units.gridUnit * 3
                implicitHeight: Math.round(Kirigami.Units.smallSpacing * 1.5)
                radius: height / 2
                color: Qt.alpha(Kirigami.Theme.disabledTextColor, 0.3)

                Rectangle {
                    width: parent.width * meter.share
                    height: parent.height
                    radius: parent.radius
                    color: meter.tint
                }
            }

            QQC2.Label {
                textFormat: Text.PlainText
                text: root.tokens(meter.used) + " / " + root.tokens(meter.window)
                color: meter.tint
                font: Kirigami.Theme.smallFont
            }

            HoverHandler {
                id: meterHover
            }

            QQC2.ToolTip.text: "Context: " + Number(meter.used).toLocaleString(Qt.locale(), "f", 0) + " of " + Number(meter.window).toLocaleString(Qt.locale(), "f", 0) + " tokens (" + Math.round(meter.share * 100) + "%)"
            QQC2.ToolTip.visible: meterHover.hovered
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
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
            enabled: area.text.trim() !== "" || root.images.length > 0 || root.files.length > 0
            onClicked: root.send()
        }
    }

    FileDialog {
        id: fileDialog

        title: "Attach files"
        fileMode: FileDialog.OpenFiles
        onAccepted: root.attachUrls(Array.from(selectedFiles, url => url.toString()))
    }
}
