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
//
// The focus goes where the user will type the secret, so that it never goes
// into the composer and from there to the agent: a thread opened with asks
// focuses its first card, and a new ask its card, unless something is being
// typed in the composer.
ColumnLayout {
    id: root

    // `SecretAsk[]`: id, label, reason, placeholder.
    property var asks: []
    // The open thread.
    property string threadId: ""
    // Whether a new ask may take the focus: not from a message being typed.
    property bool mayTakeFocus: true

    // The ids of the asks shown when the focus was last seen to.
    property var seen: []
    // A thread was opened since.
    property bool opened: false

    // Seen to once the thread and its asks have both changed: the composer
    // focuses itself as a thread opens, and the thread's asks come after.
    onThreadIdChanged: {
        opened = true
        Qt.callLater(root.placeFocus)
    }
    onAsksChanged: Qt.callLater(root.placeFocus)

    // Focuses the first card's field, if there is a card: true then.
    function takeFocus() {
        const first = cards.count > 0 ? cards.itemAt(0) : null
        if (!first)
            return false
        first.focusField()
        return true
    }

    function placeFocus() {
        const ids = asks.map(ask => ask.id)
        if (opened) {
            opened = false
            takeFocus()
        } else if (mayTakeFocus) {
            // The newest of the asks not shown before.
            let newest = -1
            ids.forEach((id, index) => {
                if (!seen.includes(id))
                    newest = index
            })
            if (newest >= 0)
                cards.itemAt(newest)?.focusField()
        }
        seen = ids
    }

    visible: asks.length > 0
    spacing: Kirigami.Units.smallSpacing

    Repeater {
        id: cards

        model: root.asks

        QQC2.Frame {
            id: card

            required property var modelData

            function focusField() {
                field.forceActiveFocus()
            }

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
