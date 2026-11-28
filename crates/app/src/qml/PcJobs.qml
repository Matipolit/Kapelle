import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// The open thread's jobs on the machine its project is on, until they end:
// one line each, with how long it has run, its output when asked for, and
// Stop. While the machine is disconnected each says how long it had run
// then, and nothing can be done with it.
ColumnLayout {
    id: root

    // `[{id, label, command, startedAt}]`.
    property var jobs: []
    // The output of those shown, by job id.
    property var outputs: ({})
    property string machine
    property bool away: false
    // When it was disconnected (ms since the epoch).
    property real since
    // The repeater, for the tests.
    readonly property alias rows: rows
    readonly property alias stopping: stopping

    signal stopRequested(string job)
    signal watchRequested(string job, bool watch)

    // The last `count` lines of `text`, each as a terminal leaves it: what
    // a carriage return wrote over is gone.
    function lastLines(text, count) {
        return text.replace(/\n$/, "").split("\n").slice(-count).map(line => {
            const ended = line.replace(/\r+$/, "")
            return ended.slice(ended.lastIndexOf("\r") + 1)
        }).join("\n")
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
    }

    // Its `describe` only; it keeps no time.
    Elapsed {
        id: clock
    }

    Kirigami.Separator {
        Layout.fillWidth: true
    }

    Repeater {
        id: rows

        model: root.jobs

        ColumnLayout {
            id: job

            required property var modelData

            readonly property bool shown: root.outputs[modelData.id] !== undefined
            readonly property string output: shown ? root.outputs[modelData.id] : ""
            readonly property string ran: root.away ? root.ranUntilAway(modelData.startedAt) : elapsed.duration
            readonly property alias label: label
            readonly property alias showButton: show
            readonly property alias stopButton: stop
            readonly property alias outputView: tail
            readonly property alias outputText: tailText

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
            Flickable {
                id: tail

                // Follows what comes, unless scrolled away from the end.
                property bool following: true

                function toEnd() {
                    if (following)
                        contentY = Math.max(0, contentHeight - height)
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

                TextEdit {
                    id: tailText

                    width: tail.width
                    readOnly: true
                    selectByMouse: true
                    textFormat: TextEdit.PlainText
                    wrapMode: TextEdit.WrapAnywhere
                    text: root.lastLines(job.output, 40)
                    color: Kirigami.Theme.textColor
                    selectionColor: Kirigami.Theme.highlightColor
                    selectedTextColor: Kirigami.Theme.highlightedTextColor
                    font: Qt.font({ family: "monospace", pointSize: Kirigami.Theme.smallFont.pointSize })
                    onTextChanged: Qt.callLater(tail.toEnd)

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
