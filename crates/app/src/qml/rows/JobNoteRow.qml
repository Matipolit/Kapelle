import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import kapelle

// Kapelle told the agent that its jobs on another machine ended: the
// note's title, in a notice's words. Opens to what the agent was told.
ChatRow {
    id: row

    verticalPadding: 0

    QQC2.ItemDelegate {
        width: parent.width
        onClicked: {
            if (row.openable)
                Backend.toggleRow(row.item)
        }

        // No fill of its own, so the panel shows through; a tint when hovered.
        background: Rectangle {
            radius: Kirigami.Units.cornerRadius
            color: parent.hovered && parent.enabled ? Qt.alpha(Kirigami.Theme.hoverColor, 0.25) : "transparent"
        }

        contentItem: RowLayout {
            spacing: Kirigami.Units.smallSpacing

            Kirigami.Icon {
                Layout.alignment: Qt.AlignTop
                opacity: row.openable ? 1 : 0
                source: row.open ? "arrow-down" : "arrow-right"
                implicitWidth: Kirigami.Units.iconSizes.small
                implicitHeight: Kirigami.Units.iconSizes.small
            }

            Kirigami.Icon {
                Layout.alignment: Qt.AlignTop
                source: "utilities-terminal"
                implicitWidth: Kirigami.Units.iconSizes.small
                implicitHeight: Kirigami.Units.iconSizes.small
            }

            QQC2.Label {
                Layout.fillWidth: true
                text: row.text
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                color: Kirigami.Theme.disabledTextColor
                font: Qt.font({ family: row.plainFont.family, pointSize: row.plainFont.pointSize, italic: true })
            }
        }
    }
}
