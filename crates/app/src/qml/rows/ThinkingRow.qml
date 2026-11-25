import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import kapelle

// The agent reasoned. Opens to what it thought, when that was sent along.
ChatRow {
    id: row

    verticalPadding: 0

    QQC2.ItemDelegate {
        width: parent.width
        enabled: row.openable
        onClicked: Backend.toggleRow(row.item)

        // No fill of its own, so the panel shows through; a tint when hovered.
        background: Rectangle {
            radius: Kirigami.Units.cornerRadius
            color: parent.hovered && parent.enabled ? Qt.alpha(Kirigami.Theme.hoverColor, 0.25) : "transparent"
        }

        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            Kirigami.Icon {
                opacity: row.openable ? 1 : 0
                source: row.open ? "arrow-down" : "arrow-right"
                implicitWidth: Kirigami.Units.iconSizes.small
                implicitHeight: Kirigami.Units.iconSizes.small
            }

            QQC2.Label {
                textFormat: Text.PlainText
                Layout.fillWidth: true
                text: row.streaming ? "Thinking…" : "Thinking"
                font: row.textFont
                color: Kirigami.Theme.disabledTextColor
            }
        }
    }
}
