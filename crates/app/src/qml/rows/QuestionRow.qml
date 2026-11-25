import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import kapelle

// The agent asks the user something: each question with its choices as
// buttons and room for another answer. Once answered it shows the answers.
ChatRow {
    id: row

    readonly property var questions: row.extra && row.extra.questions ? row.extra.questions : []
    readonly property var answers: row.extra && row.extra.answers ? row.extra.answers : ({})
    readonly property bool pending: row.status === "pending"

    // What is chosen so far, by the question's place: the labels.
    property var chosen: ({})
    // What is typed for a question instead.
    property var typed: ({})

    function answerTo(index) {
        const text = (typed[index] ?? "").trim()
        return text !== "" ? [text] : chosen[index] ?? []
    }
    function complete() {
        for (let i = 0; i < questions.length; i++) {
            if (answerTo(i).length === 0)
                return false
        }
        return questions.length > 0
    }
    function send() {
        const all = {}
        for (let i = 0; i < questions.length; i++)
            all[questions[i].question] = answerTo(i)
        Backend.answerQuestion(row.item, all)
    }

    QQC2.Frame {
        width: parent.width

        contentItem: ColumnLayout {
            spacing: Kirigami.Units.largeSpacing

            Repeater {
                model: row.questions

                ColumnLayout {
                    id: question

                    required property int index
                    required property var modelData

                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.Label {
                        textFormat: Text.PlainText
                        visible: text !== ""
                        text: question.modelData.header ?? ""
                        color: Kirigami.Theme.disabledTextColor
                        font: Kirigami.Theme.smallFont
                    }

                    QQC2.Label {
                        Layout.fillWidth: true
                        text: question.modelData.question
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                        font.bold: true
                    }

                    // Answered, or not to be any more.
                    QQC2.Label {
                        Layout.fillWidth: true
                        visible: !row.pending
                        text: row.status === "cancelled" ? "Cancelled" : (row.answers[question.modelData.question] ?? []).join(", ")
                        textFormat: Text.PlainText
                        wrapMode: Text.Wrap
                        color: row.status === "cancelled" ? Kirigami.Theme.disabledTextColor : Kirigami.Theme.textColor
                    }

                    Flow {
                        Layout.fillWidth: true
                        visible: row.pending
                        spacing: Kirigami.Units.smallSpacing

                        Repeater {
                            model: question.modelData.options ?? []

                            QQC2.Button {
                                required property var modelData

                                text: modelData.label
                                checkable: true
                                checked: (row.chosen[question.index] ?? []).includes(modelData.label)
                                onClicked: {
                                    const now = Object.assign({}, row.chosen)
                                    const had = now[question.index] ?? []
                                    if (question.modelData.multiSelect)
                                        now[question.index] = had.includes(modelData.label) ? had.filter(label => label !== modelData.label) : had.concat([modelData.label])
                                    else
                                        now[question.index] = had.includes(modelData.label) ? [] : [modelData.label]
                                    row.chosen = now
                                }
                            }
                        }
                    }

                    // What each choice means, where the agent said.
                    Repeater {
                        model: row.pending ? (question.modelData.options ?? []).filter(option => (option.description ?? "") !== "") : []

                        QQC2.Label {
                            required property var modelData

                            Layout.fillWidth: true
                            textFormat: Text.PlainText
                            text: modelData.label + ": " + modelData.description
                            wrapMode: Text.Wrap
                            color: Kirigami.Theme.disabledTextColor
                            font: Kirigami.Theme.smallFont
                        }
                    }

                    QQC2.TextField {
                        Layout.fillWidth: true
                        visible: row.pending
                        placeholderText: "Something else…"
                        onTextEdited: {
                            const now = Object.assign({}, row.typed)
                            now[question.index] = text
                            row.typed = now
                        }
                        onAccepted: {
                            if (row.complete())
                                row.send()
                        }
                    }
                }
            }

            QQC2.Button {
                Layout.alignment: Qt.AlignRight
                visible: row.pending
                enabled: row.complete()
                icon.name: "document-send"
                text: "Send"
                onClicked: row.send()
            }
        }
    }
}
