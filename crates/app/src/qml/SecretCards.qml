import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import kapelle

// Above the composer: a card for each secret the agent waits for, with a
// hidden field to type it in. Give sends it to the service and clears the
// field; Refuse tells the agent the user won't. The typed text lives in the
// field only: when the asks change (another thread, one answered, the call
// gone) the cards are made anew, so a half-typed secret is not kept or
// brought back.
ColumnLayout {
    id: root

    // `SecretAsk[]`: id, label, reason, placeholder.
    property var asks: []

    visible: asks.length > 0
    spacing: Kirigami.Units.smallSpacing

    Repeater {
        model: root.asks

        QQC2.Frame {
            id: card

            required property var modelData

            function give() {
                if (field.text === "")
                    return
                Backend.giveSecret(modelData.id, field.text)
                field.text = ""
            }

            Layout.fillWidth: true

            contentItem: ColumnLayout {
                spacing: Kirigami.Units.smallSpacing

                QQC2.Label {
                    Layout.fillWidth: true
                    textFormat: Text.PlainText
                    text: card.modelData.label
                    wrapMode: Text.Wrap
                    font.bold: true
                }

                QQC2.Label {
                    Layout.fillWidth: true
                    visible: text !== ""
                    textFormat: Text.PlainText
                    text: card.modelData.reason
                    wrapMode: Text.Wrap
                    color: Kirigami.Theme.disabledTextColor
                }

                QQC2.TextField {
                    id: field

                    Layout.fillWidth: true
                    cursorDelegate: TextCursor {}
                    echoMode: TextInput.Password
                    inputMethodHints: Qt.ImhSensitiveData | Qt.ImhNoPredictiveText | Qt.ImhNoAutoUppercase
                    placeholderText: card.modelData.placeholder ?? ""
                    onAccepted: card.give()
                }

                RowLayout {
                    Layout.alignment: Qt.AlignRight
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.Button {
                        id: refuse

                        text: "Refuse"
                        onClicked: Backend.refuseSecret(card.modelData.id)
                    }

                    QQC2.Button {
                        id: give

                        enabled: field.text !== ""
                        icon.name: "document-send"
                        text: "Give"
                        onClicked: card.give()
                    }
                }
            }
        }
    }
}
