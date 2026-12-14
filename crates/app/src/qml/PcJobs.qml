import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// The open thread's jobs on the machine its project is on, until they end:
// one line each, with how long it has run, its output when asked for, Show
// me (the command again through waypipe, its window here) and Stop. While
// the machine is disconnected each says how long it had run then, and
// nothing can be done with it.
ColumnLayout {
    id: root

    // `[{id, label, command, startedAt}]`.
    property var jobs: []
    // The output of those shown, by job id.
    property var outputs: ({})
    property string machine
    property bool away: false
    // Why Show me can't start the jobs' apps here; empty when it can.
    property string showMeMissing
    // When it was disconnected (ms since the epoch).
    property real since
    // The repeater, for the tests.
    readonly property alias rows: rows
    readonly property alias stopping: stopping

    signal stopRequested(string job)
    signal showMeRequested(string job)
    signal watchRequested(string job, bool watch)

    // The last `count` lines of `text`, each as a terminal leaves it: what
    // a carriage return wrote over is gone.
    function lastLines(text, count) {
        return text.replace(/\n$/, "").split("\n").slice(-count).map(line => {
            const ended = line.replace(/\r+$/, "")
            return ended.slice(ended.lastIndexOf("\r") + 1)
        }).join("\n")
    }

    // Makes `edit`, showing `had`, show `want` by editing it in place: the
    // lines gone from the start are removed, the last line is added to or
    // redrawn, and new lines are appended, so that a selection survives.
    // `cutting(count)` is called before the first `count` characters are
    // removed. Replaced whole when `want` doesn't follow from `had`.
    function bringUp(edit, had, want, cutting) {
        if (had === want)
            return
        const old = had.split("\n")
        const now = want.split("\n")
        // The fewest first lines gone after which every line but the last
        // is still there, in place.
        for (let gone = 0; gone < old.length; gone++) {
            const kept = old.length - gone
            if (kept > now.length)
                continue
            let same = true
            for (let at = 0; at < kept - 1 && same; at++)
                same = old[gone + at] === now[at]
            if (!same)
                continue
            // The end is edited before the start is cut: cut first, the text
            // could be shorter than the view for a moment, which would move
            // the view.
            const last = old[old.length - 1]
            const rest = now.slice(kept - 1).join("\n")
            if (rest.startsWith(last)) {
                edit.insert(edit.length, rest.slice(last.length))
            } else {
                const start = edit.length - last.length
                edit.remove(start, edit.length)
                edit.insert(start, rest)
            }
            const cut = gone === 0 ? 0 : old.slice(0, gone).join("\n").length + 1
            if (cut > 0) {
                cutting(cut)
                edit.remove(0, cut)
            }
            return
        }
        edit.text = want
    }

    // Brings `shownJobs` to `jobs` a row at a time, so that the rows of the
    // jobs still running stay as they were (their selection and scroll)
    // when another starts or ends.
    function syncRows() {
        for (let at = shownJobs.count - 1; at >= 0; at--) {
            if (!jobs.some(job => job.id === shownJobs.get(at).jobId))
                shownJobs.remove(at)
        }
        jobs.forEach((job, at) => {
            const row = { jobId: job.id, jobLabel: job.label, jobCommand: job.command, jobStartedAt: job.startedAt }
            let was = at
            while (was < shownJobs.count && shownJobs.get(was).jobId !== job.id)
                was++
            if (was === shownJobs.count) {
                shownJobs.insert(at, row)
                return
            }
            if (was !== at)
                shownJobs.move(was, at, 1)
            shownJobs.set(at, row)
        })
    }

    // How long a job started at `startedAt` had run when the machine was
    // disconnected.
    function ranUntilAway(startedAt) {
        return clock.describe(root.since - startedAt).duration + " when " + root.machine + " disconnected"
    }

    visible: jobs.length > 0
    spacing: 0
    // Nothing is stopped there while it is away.
    onAwayChanged: {
        if (away)
            stopping.close()
    }
    // Nor a job that has ended.
    onJobsChanged: {
        if (!jobs.some(job => job.id === stopping.job.id))
            stopping.close()
        syncRows()
    }
    // Jobs given from the start aren't a change.
    Component.onCompleted: syncRows()

    // Its `describe` only; it keeps no time.
    Elapsed {
        id: clock
    }

    // The rows: `jobs`, kept by `syncRows`.
    ListModel {
        id: shownJobs
    }

    Kirigami.Separator {
        Layout.fillWidth: true
    }

    Repeater {
        id: rows

        model: shownJobs

        ColumnLayout {
            id: job

            required property string jobId
            required property string jobLabel
            required property string jobCommand
            required property real jobStartedAt
            // As `jobs` has it.
            readonly property var modelData: ({ id: jobId, label: jobLabel, command: jobCommand, startedAt: jobStartedAt })

            readonly property bool shown: root.outputs[modelData.id] !== undefined
            readonly property string output: shown ? root.outputs[modelData.id] : ""
            // What the tail shows: its last lines.
            readonly property string tailLines: root.lastLines(output, 40)
            readonly property string ran: root.away ? root.ranUntilAway(modelData.startedAt) : elapsed.duration
            readonly property alias label: label
            readonly property alias showButton: show
            readonly property alias showMeButton: showMe
            readonly property alias stopButton: stop
            readonly property alias outputView: tail
            readonly property alias outputText: tailText

            onTailLinesChanged: tail.update()

            Layout.fillWidth: true
            spacing: 0

            Elapsed {
                id: elapsed

                since: job.modelData.startedAt
                active: root.visible && !root.away
            }

            RowLayout {
                Layout.fillWidth: true
                Layout.leftMargin: Kirigami.Units.largeSpacing
                Layout.rightMargin: Kirigami.Units.smallSpacing
                spacing: Kirigami.Units.smallSpacing

                Kirigami.Icon {
                    source: "utilities-terminal"
                    implicitWidth: Kirigami.Units.iconSizes.small
                    implicitHeight: Kirigami.Units.iconSizes.small
                }

                // The agent names it: a long name is cut, so that the
                // command, the time and the buttons keep their room.
                QQC2.Label {
                    id: label

                    textFormat: Text.PlainText
                    Layout.maximumWidth: root.width / 4
                    text: job.modelData.label
                    elide: Text.ElideRight
                    color: Kirigami.Theme.textColor
                }

                QQC2.Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    text: job.modelData.command
                    elide: Text.ElideRight
                    color: Kirigami.Theme.disabledTextColor
                    font: Qt.font({ family: "monospace", pointSize: Kirigami.Theme.smallFont.pointSize })
                }

                QQC2.Label {
                    textFormat: Text.PlainText
                    text: job.ran
                    color: Kirigami.Theme.disabledTextColor
                    font.features: { "tnum": 1 }
                }

                // Off while the machine is away; the tooltip says why.
                RowLayout {
                    spacing: 0

                    HoverHandler {
                        id: buttonsHover
                    }

                    QQC2.ToolTip.text: root.machine + " is disconnected"
                    QQC2.ToolTip.visible: root.away && buttonsHover.hovered
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

                    QQC2.ToolButton {
                        id: show

                        enabled: !root.away
                        icon.name: job.shown ? "go-up" : "go-down"
                        text: job.shown ? "Hide output" : "Show output"
                        onClicked: root.watchRequested(job.modelData.id, !job.shown)
                    }

                    // Its tooltip says what it does, or what it lacks.
                    QQC2.ToolButton {
                        id: showMe

                        enabled: !root.away && root.showMeMissing === ""
                        icon.name: "window-new"
                        text: "Show me"
                        onClicked: root.showMeRequested(job.modelData.id)

                        HoverHandler {
                            id: showMeHover
                        }

                        QQC2.ToolTip.text: root.showMeMissing !== "" ? "Show me: " + root.showMeMissing
                            : "Show me: start this command again on " + root.machine + ", with its window here"
                        QQC2.ToolTip.visible: !root.away && showMeHover.hovered
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    }

                    QQC2.ToolButton {
                        id: stop

                        enabled: !root.away
                        icon.name: "media-playback-stop"
                        text: "Stop job"
                        onClicked: stopping.ask(job.modelData)
                    }
                }
            }

            // Its output's last lines, kept at the newest unless scrolled up.
            // What comes is edited in rather than the text replaced, so that a
            // selection and the place scrolled to survive it.
            Flickable {
                id: tail

                // Follows what comes, unless scrolled away from the end.
                property bool following: true
                // What `tailText` shows, as it was given: its `text` is read
                // back from the document, which may change some characters.
                property string shownLines: ""

                function toEnd() {
                    if (following)
                        contentY = Math.max(0, contentHeight - height)
                }

                // Shows the job's last lines as they are now.
                function update() {
                    // Scrolled up, the view moves up by as much as goes from
                    // the start, to keep showing the same lines.
                    let gone = 0
                    root.bringUp(tailText, shownLines, job.tailLines, cut => {
                        if (!following)
                            gone = tailText.positionToRectangle(cut).y
                    })
                    shownLines = job.tailLines
                    if (gone > 0)
                        contentY = Math.max(0, contentY - gone)
                    Qt.callLater(toEnd)
                }

                Layout.fillWidth: true
                // Under the label, past the icon.
                Layout.leftMargin: Kirigami.Units.largeSpacing + Kirigami.Units.iconSizes.small + Kirigami.Units.smallSpacing
                Layout.rightMargin: Kirigami.Units.largeSpacing
                Layout.bottomMargin: Kirigami.Units.smallSpacing
                Layout.preferredHeight: Math.min(tailText.implicitHeight, Kirigami.Units.gridUnit * 12)
                visible: job.output !== ""
                contentWidth: width
                contentHeight: tailText.implicitHeight
                clip: true
                boundsBehavior: Flickable.StopAtBounds
                QQC2.ScrollBar.vertical: QQC2.ScrollBar {}
                onMovementEnded: following = atYEnd
                onHeightChanged: Qt.callLater(toEnd)
                Component.onCompleted: update()

                TextEdit {
                    id: tailText

                    width: tail.width
                    readOnly: true
                    selectByMouse: true
                    textFormat: TextEdit.PlainText
                    wrapMode: TextEdit.WrapAnywhere
                    color: Kirigami.Theme.textColor
                    selectionColor: Kirigami.Theme.highlightColor
                    selectedTextColor: Kirigami.Theme.highlightedTextColor
                    font: Qt.font({ family: "monospace", pointSize: Kirigami.Theme.smallFont.pointSize })

                    HoverHandler {
                        cursorShape: Qt.IBeamCursor
                    }
                }
            }
        }
    }

    Kirigami.PromptDialog {
        id: stopping

        property var job: ({ id: "", label: "" })

        function ask(job) {
            stopping.job = job
            open()
        }

        // The window's, as Kirigami would pick; said here so that it is
        // one without an application window too (the tests).
        parent: QQC2.Overlay.overlay
        title: "Stop job `" + job.label + "` on " + root.machine + "?"
        subtitle: "It is stopped there, and the agent is told."
        standardButtons: Kirigami.Dialog.NoButton
        customFooterActions: [
            Kirigami.Action {
                text: "Stop job"
                icon.name: "media-playback-stop"
                onTriggered: {
                    stopping.close()
                    root.stopRequested(stopping.job.id)
                }
            },
            Kirigami.Action {
                text: "Keep it running"
                icon.name: "dialog-cancel"
                onTriggered: stopping.close()
            }
        ]
    }
}
