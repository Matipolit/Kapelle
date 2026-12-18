import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import kapelle
import ".."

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
    // A choice was clicked: taken, or given up; one of them unless the
    // question takes several.
    function choose(index, several, label) {
        const now = Object.assign({}, chosen)
        const had = now[index] ?? []
        if (several)
            now[index] = had.includes(label) ? had.filter(other => other !== label) : had.concat([label])
        else
            now[index] = had.includes(label) ? [] : [label]
        chosen = now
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

                    // Whether the agent said what any of the choices means.
                    readonly property bool described: (modelData.options ?? []).some(option => (option.description ?? "") !== "")
                    // The choices to click: none once it is answered.
                    readonly property var choices: row.pending ? modelData.options ?? [] : []

                    Layout.fillWidth: true
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.Label {
                        textFormat: Text.PlainText
                        visible: text !== ""
                        text: question.modelData.header ?? ""
                        color: Kirigami.Theme.disabledTextColor
                        font: row.smallFont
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

                    // The choices side by side, where the agent only named them.
                    Flow {
                        Layout.fillWidth: true
                        visible: !question.described && question.choices.length > 0
                        spacing: Kirigami.Units.smallSpacing

                        Repeater {
                            model: question.described ? [] : question.choices

                            QQC2.Button {
                                required property var modelData

                                text: modelData.label
                                checkable: true
                                checked: (row.chosen[question.index] ?? []).includes(modelData.label)
                                onClicked: row.choose(question.index, question.modelData.multiSelect, modelData.label)
                            }
                        }
                    }

                    // One under the other, each with what it means, where
                    // the agent said: the meaning is on the button it is of.
                    Repeater {
                        model: question.described ? question.choices : []

                        QQC2.Button {
                            id: choice

                            required property var modelData

                            Layout.fillWidth: true
                            checkable: true
                            checked: (row.chosen[question.index] ?? []).includes(modelData.label)
                            Accessible.name: modelData.label
                            Accessible.description: modelData.description ?? ""
                            onClicked: row.choose(question.index, question.modelData.multiSelect, modelData.label)

                            contentItem: ColumnLayout {
                                spacing: 0

                                QQC2.Label {
                                    Layout.fillWidth: true
                                    textFormat: Text.PlainText
                                    text: choice.modelData.label
                                    wrapMode: Text.Wrap
                                }

                                QQC2.Label {
                                    Layout.fillWidth: true
                                    visible: text !== ""
                                    textFormat: Text.PlainText
                                    text: choice.modelData.description ?? ""
                                    wrapMode: Text.Wrap
                                    color: Kirigami.Theme.disabledTextColor
                                    font: row.smallFont
                                }
                            }
                        }
                    }

                    QQC2.TextField {
                        Layout.fillWidth: true
                        cursorDelegate: TextCursor {}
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
