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
                font.italic: true
                color: Kirigami.Theme.disabledTextColor
            }
        }
    }
}
