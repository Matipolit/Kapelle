import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import kapelle

// Something the agent did: a command, a file read or changed, a search, a
// subagent. Opens to what went in and what came out; a subagent opens its
// own view instead, and says how it is, whose it is and what it used last,
// the same for an agent's own and a Kapelle task.
ChatRow {
    id: row

    readonly property var icons: ({
        "command": "utilities-terminal",
        "fileRead": "document-open",
        "fileChange": "document-edit",
        "search": "edit-find",
        "web": "internet-services",
        "subagent": "system-users",
        "other": "applications-other"
    })
    readonly property int added: row.extra && row.extra.added !== undefined ? row.extra.added : -1
    readonly property int removed: row.extra && row.extra.removed !== undefined ? row.extra.removed : -1
    readonly property bool subagent: row.extra && row.extra.subagent === true
    // A subagent's: `running`, `needs the user`, `done`, `failed` or `stopped`.
    readonly property string subagentState: subagent ? row.extra.state ?? "" : ""
    // Its agent and the tool it used last, after its title.
    readonly property string subagentDetail: subagent ? [row.extra.agent ?? "", row.extra.lastTool ?? ""].filter(part => part !== "").join(" · ") : ""

    verticalPadding: 0

    QQC2.ItemDelegate {
        width: parent.width
        onClicked: {
            if (row.subagent)
                Backend.openSubagent(row.item)
            else if (row.openable)
                Backend.toggleRow(row.item)
        }

        QQC2.ToolTip.text: "Show what the subagent did"
        QQC2.ToolTip.visible: row.subagent && hovered
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

        // No fill of its own, so the panel shows through; a tint when hovered.
        background: Rectangle {
            radius: Kirigami.Units.cornerRadius
            color: parent.hovered && parent.enabled ? Qt.alpha(Kirigami.Theme.hoverColor, 0.25) : "transparent"
        }

        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            Kirigami.Icon {
                opacity: row.openable && !row.subagent ? 1 : 0
                source: row.open ? "arrow-down" : "arrow-right"
                implicitWidth: Kirigami.Units.iconSizes.small
                implicitHeight: Kirigami.Units.iconSizes.small
            }

            Kirigami.Icon {
                source: row.icons[row.tool] ?? "applications-other"
                implicitWidth: Kirigami.Units.iconSizes.small
                implicitHeight: Kirigami.Units.iconSizes.small
            }

            QQC2.Label {
                id: title

                // A file's name opens the file; the rest of the row opens the row.
                readonly property bool file: row.tool === "fileRead" || row.tool === "fileChange"

                Layout.fillWidth: !file && row.subagentDetail === ""
                Layout.maximumWidth: parent.width * (row.subagentDetail === "" ? 0.75 : 0.5)
                text: row.title
                elide: Text.ElideMiddle
                textFormat: Text.PlainText
                font: row.tool === "command" || row.tool === "search" ? row.fixedFont : row.plainFont
                color: file ? Kirigami.Theme.linkColor : row.textColor

                TapHandler {
                    enabled: title.file
                    onTapped: Backend.openFile(row.title)
                }

                HoverHandler {
                    enabled: title.file
                    cursorShape: Qt.PointingHandCursor
                }
            }

            Item {
                Layout.fillWidth: true
                visible: title.file
            }

            QQC2.Label {
                Layout.fillWidth: true
                visible: row.subagentDetail !== ""
                text: row.subagentDetail
                elide: Text.ElideRight
                textFormat: Text.PlainText
                font: row.smallFont
                color: Kirigami.Theme.disabledTextColor
            }

            QQC2.Label {
                textFormat: Text.PlainText
                visible: row.added >= 0 && row.removed >= 0
                text: "+" + row.added
                color: Kirigami.Theme.positiveTextColor
                font: row.fixedFont
            }

            QQC2.Label {
                textFormat: Text.PlainText
                visible: row.added >= 0 && row.removed >= 0
                text: "−" + row.removed
                color: Kirigami.Theme.negativeTextColor
                font: row.fixedFont
            }

            // A subagent's state is its own, not its call's: a task's call
            // is done once the task started.
            StateMark {
                status: row.subagent ? row.subagentState : row.status

                QQC2.ToolTip.text: row.subagentState === "needs the user" ? "Waiting for you" : ""
                QQC2.ToolTip.visible: QQC2.ToolTip.text !== "" && hover.hovered
                QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

                HoverHandler {
                    id: hover
                }
            }

            Kirigami.Icon {
                visible: row.subagent
                source: "go-next"
                implicitWidth: Kirigami.Units.iconSizes.small
                implicitHeight: Kirigami.Units.iconSizes.small
            }
        }
    }
}
