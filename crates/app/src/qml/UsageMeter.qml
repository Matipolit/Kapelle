import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// The Claude plan's usage at the foot of the sidebar: the 5-hour session and
// the weekly limit, a bar each, every limit (Codex's too) on hover. Amber from
// 90%, red from 97%: `kapelle_core::usage::FIRST` and `SECOND`. A reading
// older than 10 minutes is dimmed. Shown only once there is a reading.
ColumnLayout {
    id: root

    // `UsageView`: {limits, codex, fetchedAt, error}, or null.
    required property var usage

    readonly property var limits: usage ? usage.limits : []
    readonly property var session: limits.find(limit => limit.kind === "session")
    readonly property var weekly: limits.find(limit => limit.kind === "weekly_all")
    readonly property bool stale: usage !== null && (usage.fetchedAt === null || now / 1000 - usage.fetchedAt > 600)

    // The clock as last read: once a minute while shown, for the times to reset.
    property real now: Date.now()

    visible: limits.length > 0
    spacing: 0
    opacity: stale ? 0.5 : 1

    Timer {
        interval: 60000
        repeat: true
        running: root.visible
        onTriggered: root.now = Date.now()
    }

    // `resetsAt` (unix seconds): `2h 10m` within a day, else `Thu 07`.
    function untilReset(resetsAt) {
        if (resetsAt === null || resetsAt === undefined)
            return ""
        const minutes = Math.max(0, Math.floor((resetsAt * 1000 - now) / 60000))
        if (minutes < 60)
            return minutes + "m"
        if (minutes < 24 * 60)
            return Math.floor(minutes / 60) + "h " + (minutes % 60) + "m"
        return Qt.formatDateTime(new Date(resetsAt * 1000), "ddd HH")
    }

    function colour(percent) {
        return percent >= 97 ? Kirigami.Theme.negativeTextColor
            : percent >= 90 ? Kirigami.Theme.neutralTextColor
            : Kirigami.Theme.highlightColor
    }

    function line(limit) {
        const reset = limit.resetsAt === null || limit.resetsAt === undefined ? ""
            : "  resets " + Qt.formatDateTime(new Date(limit.resetsAt * 1000), "ddd HH:mm")
        return limit.label + "  " + Math.floor(limit.percent) + "%" + reset
    }

    readonly property string details: {
        if (!usage)
            return ""
        const lines = usage.limits.concat(usage.codex).map(limit => line(limit))
        const read = usage.fetchedAt === null ? "Not read yet"
            : stale ? "Last updated " + Math.floor((now / 1000 - usage.fetchedAt) / 60) + " min ago"
            : "Read " + Qt.formatDateTime(new Date(usage.fetchedAt * 1000), "HH:mm")
        const failed = usage.error ? " (" + usage.error.replace("_", " ") + ")" : ""
        return lines.join("\n") + "\n\n" + read + failed
    }

    Kirigami.Separator {
        Layout.fillWidth: true
    }

    Repeater {
        model: [{ name: "5h", limit: root.session }, { name: "Week", limit: root.weekly }].filter(row => row.limit !== undefined)

        RowLayout {
            id: row

            required property var modelData

            Layout.fillWidth: true
            Layout.leftMargin: Kirigami.Units.largeSpacing
            Layout.rightMargin: Kirigami.Units.largeSpacing
            Layout.topMargin: Kirigami.Units.smallSpacing
            spacing: Kirigami.Units.smallSpacing

            QQC2.Label {
                Layout.preferredWidth: Kirigami.Units.gridUnit * 2
                text: row.modelData.name
                font: Kirigami.Theme.smallFont
            }

            Rectangle {
                Layout.fillWidth: true
                Layout.preferredHeight: Math.round(Kirigami.Units.smallSpacing * 1.5)
                radius: height / 2
                color: Qt.alpha(Kirigami.Theme.textColor, 0.15)

                Rectangle {
                    width: parent.width * Math.min(100, Math.max(0, row.modelData.limit.percent)) / 100
                    height: parent.height
                    radius: parent.radius
                    color: root.colour(row.modelData.limit.percent)
                }
            }

            QQC2.Label {
                Layout.preferredWidth: Kirigami.Units.gridUnit * 2
                horizontalAlignment: Text.AlignRight
                text: Math.floor(row.modelData.limit.percent) + "%"
                font: Kirigami.Theme.smallFont
                color: row.modelData.limit.percent >= 90 ? root.colour(row.modelData.limit.percent) : Kirigami.Theme.textColor
            }

            QQC2.Label {
                Layout.preferredWidth: Kirigami.Units.gridUnit * 3.5
                horizontalAlignment: Text.AlignRight
                text: root.untilReset(row.modelData.limit.resetsAt)
                font: Kirigami.Theme.smallFont
                opacity: 0.7
            }
        }
    }

    Item {
        Layout.preferredHeight: Kirigami.Units.smallSpacing
    }

    HoverHandler {
        id: hover
    }

    QQC2.ToolTip.text: details
    QQC2.ToolTip.visible: hover.hovered
    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
}
