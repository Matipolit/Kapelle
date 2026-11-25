import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import kapelle

// The agent asks whether a tool may run.
ChatRow {
    id: row

    readonly property var outcomes: ({ "allowed": "Allowed", "denied": "Denied", "cancelled": "Cancelled" })

    QQC2.Frame {
        width: parent.width

        contentItem: ColumnLayout {
            spacing: Kirigami.Units.smallSpacing

            QQC2.Label {
                Layout.fillWidth: true
                text: row.title + " wants to run:"
                textFormat: Text.PlainText
                font.bold: true
            }

            QQC2.Label {
                Layout.fillWidth: true
                text: row.text
                textFormat: Text.PlainText
                wrapMode: Text.WrapAnywhere
                font: row.fixedFont
            }

            RowLayout {
                Layout.alignment: Qt.AlignRight
                visible: row.status === "pending"
                spacing: Kirigami.Units.smallSpacing

                QQC2.Button {
                    icon.name: "dialog-cancel"
                    text: "Deny"
                    onClicked: Backend.answerApproval(row.item, false)
                }

                QQC2.Button {
                    icon.name: "dialog-ok"
                    text: "Allow"
                    onClicked: Backend.answerApproval(row.item, true)
                }
            }

            QQC2.Label {
                textFormat: Text.PlainText
                visible: row.status !== "pending"
                text: row.outcomes[row.status] ?? ""
                color: row.status === "allowed" ? Kirigami.Theme.positiveTextColor : row.status === "denied" ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.disabledTextColor
            }
        }
    }
}
