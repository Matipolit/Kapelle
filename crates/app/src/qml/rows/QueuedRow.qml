import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import kapelle

// A message waiting for the agent to be free; or, after a stop or a
// failure, for the user to say what becomes of it.
ChatRow {
    id: row

    readonly property bool held: row.status === "held"

    signal editRequested(string text)

    QQC2.Frame {
        width: parent.width

        contentItem: ColumnLayout {
            spacing: Kirigami.Units.smallSpacing

            RowLayout {
                Layout.fillWidth: true
                spacing: Kirigami.Units.smallSpacing

                QQC2.Label {
                    textFormat: Text.PlainText
                    Layout.fillWidth: true
                    text: row.held ? "Held" : "Queued"
                    color: row.held ? Kirigami.Theme.neutralTextColor : Kirigami.Theme.disabledTextColor
                    font: Kirigami.Theme.smallFont
                }

                QQC2.ToolButton {
                    visible: row.held
                    icon.name: "document-send"
                    text: "Send now"
                    onClicked: Backend.sendQueuedNow(row.item)
                }

                QQC2.ToolButton {
                    visible: row.held
                    icon.name: "document-edit"
                    text: "Edit"
                    onClicked: row.editRequested(Backend.takeQueued(row.item))
                }

                QQC2.ToolButton {
                    visible: row.held
                    icon.name: "edit-delete"
                    text: "Remove"
                    onClicked: Backend.removeQueued(row.item)
                }
            }

            QQC2.Label {
                Layout.fillWidth: true
                text: row.text
                textFormat: Text.PlainText
                wrapMode: Text.Wrap
                opacity: 0.7
            }
        }
    }
}
