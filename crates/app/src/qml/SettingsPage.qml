import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import kapelle

// The settings that have a screen so far: who writes a thread's title.
// Every change applies at once.
FormCard.FormCardPage {
    id: page

    required property var session

    readonly property var titleModel: session.titleModel
    // Every model of every provider that is there.
    readonly property var models: {
        const list = []
        for (const p of session.providers ?? []) {
            if (!p.available)
                continue
            for (const m of p.models)
                list.push({ text: p.name + " · " + m.name, provider: p.id, model: m.id })
        }
        return list
    }
    readonly property int current: models.findIndex(m => titleModel && m.provider === titleModel.provider && m.model === titleModel.model)

    title: "Settings"

    // The box forgets its place when its list changes: put it back.
    function showCurrent() {
        picker.currentIndex = Math.max(0, current)
    }
    onCurrentChanged: Qt.callLater(showCurrent)
    onModelsChanged: Qt.callLater(showCurrent)
    Component.onCompleted: Qt.callLater(showCurrent)

    Shortcut {
        sequences: [StandardKey.Cancel]
        onActivated: applicationWindow().pageStack.layers.pop()
    }

    FormCard.FormHeader {
        title: "Thread titles"
    }

    FormCard.FormCard {
        FormCard.FormRadioDelegate {
            id: generated

            text: "Generate with a model"
            description: "A short title is written from your first message. Each one is a small call on your account."
            checked: page.titleModel !== null && page.titleModel !== undefined
            enabled: page.models.length > 0
            onClicked: {
                const pick = page.models[Math.max(0, picker.currentIndex)]
                Backend.setTitleModel({ provider: pick.provider, model: pick.model, options: {} })
            }
        }

        FormCard.FormComboBoxDelegate {
            id: picker

            text: "Model"
            enabled: generated.checked
            model: page.models
            textRole: "text"
            onActivated: {
                const pick = page.models[currentIndex]
                Backend.setTitleModel({ provider: pick.provider, model: pick.model, options: {} })
            }
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormRadioDelegate {
            text: "Use the first line of the first message"
            checked: page.titleModel === null || page.titleModel === undefined
            onClicked: Backend.setTitleModel(null)
        }
    }
}
