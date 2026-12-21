import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// The plan usage at the foot of the sidebar: Claude's and Codex's limits, a
// bar each, with every limit also available on hover. Amber from 90%, red
// from 97%: `kapelle_core::usage::FIRST` and `SECOND`. A reading older than 20
// minutes is dimmed. Shown only once there is a reading.
//
// A provider's name folds its limits away and opens them again: folded, its
// line stays, with the fullest of its limits, so nothing near a limit is
// out of sight. The settings take a provider out altogether.
ColumnLayout {
    id: root

    // `UsageView`: {limits, codex, antigravity, fetchedAt, error}, or null.
    required property var usage

    // Which providers the settings show.
    property bool showClaude: true
    property bool showCodex: true
    property bool showAntigravity: true

    // The providers folded to their line: `claude`, `codex`, `antigravity`.
    property var folded: []
    // A provider's line was clicked: fold it, or open it.
    signal foldRequested(string provider, bool folded)

    readonly property var limits: usage && showClaude ? (usage.limits ?? []) : []
    readonly property var codex: usage && showCodex ? (usage.codex ?? []) : []
    readonly property var antigravity: usage && showAntigravity ? (usage.antigravity ?? []) : []
    readonly property var session: limits.find(limit => limit.kind === "session")
    readonly property var weekly: limits.find(limit => limit.kind === "weekly_all")
    readonly property bool stale: usage !== null && (usage.fetchedAt === null || now / 1000 - usage.fetchedAt > 1200)

    // The clock as last read: once a minute while shown, for the times to reset.
    property real now: Date.now()

    visible: limits.length > 0 || codex.length > 0 || antigravity.length > 0
    spacing: 0
    opacity: stale ? 0.5 : 1

    Timer {
        interval: 60000
        repeat: true
        running: root.visible
        onTriggered: root.now = Date.now()
    }

    // `resetsAt` (unix seconds): always relative (`45m`, `2h 10m`, `6d 23h`).
    function untilReset(resetsAt) {
        if (resetsAt === null || resetsAt === undefined)
            return ""
        const minutes = Math.max(0, Math.floor((resetsAt * 1000 - now) / 60000))
        if (minutes < 60)
            return minutes + "m"
        const hours = Math.floor(minutes / 60)
        if (hours < 24)
            return (minutes % 60) === 0 ? hours + "h" : hours + "h " + (minutes % 60) + "m"
        const days = Math.floor(hours / 24)
        const remHours = hours % 24
        return remHours === 0 ? days + "d" : days + "d " + remHours + "h"
    }

    // `Codex · 5-hour` → `5h`, `Codex · weekly` → `Week`, `Antigravity ·
    // Gemini 5-hour` → `Gemini 5h`: the window in the same words everywhere,
    // after whose models it is for where a provider has more than one pool.
    function shortName(label) {
        const name = label.replace("Codex · ", "").replace("Antigravity · ", "")
        if (name === "5-hour")
            return "5h"
        if (name === "weekly")
            return "Week"
        const pool = /^(.+) (5-hour|weekly)$/.exec(name)
        if (pool)
            return (pool[1] === "Claude/GPT" ? "Others" : pool[1]) + (pool[2] === "weekly" ? " week" : " 5h")
        const hours = /^(\d+) h$/.exec(name)
        if (hours)
            return Number(hours[1]) >= 24 ? Math.round(Number(hours[1]) / 24) + "d" : hours[1] + "h"
        return name
    }

    function colour(percent) {
        return percent >= 97 ? Kirigami.Theme.negativeTextColor
            : percent >= 90 ? Kirigami.Theme.neutralTextColor
            : Qt.alpha(Kirigami.Theme.textColor, 0.72)
    }

    function line(limit) {
        const reset = limit.resetsAt === null || limit.resetsAt === undefined ? ""
            : "  resets " + Qt.formatDateTime(new Date(limit.resetsAt * 1000), "ddd HH:mm")
        return limit.label + "  " + Math.floor(limit.percent) + "%" + reset
    }

    readonly property string details: {
        if (!usage)
            return ""
        const lines = limits.concat(codex).concat(antigravity).map(limit => line(limit))
        if (lines.length === 0)
            return ""
        const read = usage.fetchedAt === null ? "Not read yet"
            : stale ? "Last updated " + Math.floor((now / 1000 - usage.fetchedAt) / 60) + " min ago"
            : "Read " + Qt.formatDateTime(new Date(usage.fetchedAt * 1000), "HH:mm")
        const failed = usage.error ? " (" + usage.error.replace("_", " ") + ")" : ""
        return lines.join("\n") + "\n\n" + read + failed
    }

    Kirigami.Separator {
        Layout.fillWidth: true
    }

    // A section per provider, a thin rule between them.
    readonly property var sections: [
        { id: "claude", title: "Claude", icon: "qrc:/kapelle/icons/claude.svg", rows: [{ name: "5h", limit: root.session }, { name: "Week", limit: root.weekly }].filter(row => row.limit !== undefined) },
        { id: "codex", title: "Codex", icon: "qrc:/kapelle/icons/codex.svg", rows: root.codex.map(limit => ({ name: root.shortName(limit.label), limit: limit })) },
        { id: "antigravity", title: "Antigravity", icon: "qrc:/kapelle/icons/antigravity.svg", rows: root.antigravity.map(limit => ({ name: root.shortName(limit.label), limit: limit })) }
    ].filter(section => section.rows.length > 0)

    // The names' column: as wide as the longest of them, in every section,
    // so the bars line up down the meter.
    FontMetrics {
        id: nameMetrics

        font: Kirigami.Theme.smallFont
    }
    readonly property real nameWidth: Math.ceil(sections.reduce((widest, section) => section.rows.reduce((wide, row) => Math.max(wide, nameMetrics.advanceWidth(row.name)), widest), 0))

    Repeater {
        model: root.sections

        ColumnLayout {
            id: section

            required property int index
            required property var modelData

            readonly property bool folded: (root.folded ?? []).includes(modelData.id)
            // The fullest of its limits: what its line says while folded.
            readonly property real fullest: Math.max(...modelData.rows.map(row => row.limit.percent))

            Layout.fillWidth: true
            spacing: 0

            Kirigami.Separator {
                Layout.fillWidth: true
                Layout.topMargin: section.index > 0 ? Kirigami.Units.smallSpacing : 0
                visible: section.index > 0
                opacity: 0.6
            }

            // The provider's line: all of it folds and opens.
            QQC2.AbstractButton {
                id: heading

                Layout.fillWidth: true
                topPadding: Kirigami.Units.smallSpacing
                bottomPadding: section.folded ? Kirigami.Units.smallSpacing : 0
                leftPadding: Kirigami.Units.largeSpacing
                rightPadding: Kirigami.Units.largeSpacing
                hoverEnabled: true
                focusPolicy: Qt.NoFocus
                Accessible.name: (section.folded ? "Show " : "Hide ") + section.modelData.title + "'s limits"
                onClicked: root.foldRequested(section.modelData.id, !section.folded)

                contentItem: RowLayout {
                    spacing: Kirigami.Units.smallSpacing / 2

                    Kirigami.Icon {
                        source: section.modelData.icon
                        implicitWidth: Math.round(Kirigami.Units.iconSizes.small * 0.85)
                        implicitHeight: Math.round(Kirigami.Units.iconSizes.small * 0.85)
                    }

                    QQC2.Label {
                        Layout.fillWidth: true
                        textFormat: Text.PlainText
                        text: section.modelData.title
                        font.pointSize: Kirigami.Theme.smallFont.pointSize
                        font.bold: true
                        elide: Text.ElideRight
                        opacity: heading.hovered ? 1 : 0.7
                    }

                    QQC2.Label {
                        visible: section.folded
                        textFormat: Text.PlainText
                        text: Math.floor(section.fullest) + "%"
                        font: Kirigami.Theme.smallFont
                        color: section.fullest >= 90 ? root.colour(section.fullest) : Kirigami.Theme.textColor
                        opacity: section.fullest >= 90 ? 1 : 0.7
                    }

                    Kirigami.Icon {
                        Layout.leftMargin: Kirigami.Units.smallSpacing
                        source: section.folded ? "arrow-right" : "arrow-down"
                        implicitWidth: Math.round(Kirigami.Units.iconSizes.small * 0.75)
                        implicitHeight: Math.round(Kirigami.Units.iconSizes.small * 0.75)
                        opacity: heading.hovered ? 1 : 0.5
                    }
                }
            }

            Repeater {
                model: section.folded ? [] : section.modelData.rows

                RowLayout {
                    id: row

                    required property var modelData

                    Layout.fillWidth: true
                    Layout.leftMargin: Kirigami.Units.largeSpacing
                    Layout.rightMargin: Kirigami.Units.largeSpacing
                    Layout.topMargin: Kirigami.Units.smallSpacing
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.Label {
                        Layout.preferredWidth: root.nameWidth
                        textFormat: Text.PlainText
                        text: row.modelData.name
                        font: Kirigami.Theme.smallFont
                        elide: Text.ElideRight
                    }

                    Rectangle {
                        Layout.fillWidth: true
                        Layout.minimumWidth: Kirigami.Units.gridUnit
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
                        textFormat: Text.PlainText
                        text: Math.floor(row.modelData.limit.percent) + "%"
                        font: Kirigami.Theme.smallFont
                        color: row.modelData.limit.percent >= 90 ? root.colour(row.modelData.limit.percent) : Kirigami.Theme.textColor
                    }

                    QQC2.Label {
                        Layout.preferredWidth: Kirigami.Units.gridUnit * 3.5
                        horizontalAlignment: Text.AlignRight
                        textFormat: Text.PlainText
                        text: root.untilReset(row.modelData.limit.resetsAt)
                        font: Kirigami.Theme.smallFont
                        elide: Text.ElideLeft
                        opacity: 0.7
                    }
                }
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
