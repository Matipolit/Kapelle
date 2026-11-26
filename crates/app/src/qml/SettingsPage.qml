import QtQuick
import QtQuick.Controls as QQC2
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import kapelle

// The settings that have a screen so far: the chat's text size, and who
// writes a thread's title. Every change applies at once. And the way to
// import T3 Code's chats.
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
    Component.onCompleted: {
        Qt.callLater(showCurrent)
        showTextSize()
        textSizeReady = true
    }

    // The switch and the box are set, not bound: each writes its own
    // value (the switch as it starts, the box when changed), which would
    // break a binding. The box's own changes count only once the page is
    // made and while it isn't being set from here (as it is made, its value
    // is clamped to its range, which is no choice of the user's).
    property bool textSizeReady: false
    property bool showingTextSize: false
    function showTextSize() {
        const size = page.session.textSize
        page.showingTextSize = true
        followSystem.checked = size <= 0
        sizeBox.value = size > 0 ? size : Math.round(Kirigami.Theme.defaultFont.pointSize)
        page.showingTextSize = false
    }
    Connections {
        target: page.session

        function onSettingsChanged() {
            Qt.callLater(page.showTextSize)
        }
    }

    // Only while this page is the top layer: with the import opened over
    // it, Esc is the import's.
    Shortcut {
        sequences: [StandardKey.Cancel]
        enabled: applicationWindow()?.pageStack.layers.currentItem === page
        onActivated: applicationWindow().pageStack.layers.pop()
    }

    FormCard.FormHeader {
        title: "Text"
    }

    FormCard.FormCard {
        FormCard.FormSwitchDelegate {
            id: followSystem

            text: "Use the system's text size"
            description: "For the chat, the message being written and the reader."
            onToggled: Backend.setTextSize(checked ? 0 : Math.round(Kirigami.Theme.defaultFont.pointSize))
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormSpinBoxDelegate {
            id: sizeBox

            label: "Text size (points)"
            enabled: !followSystem.checked
            from: 7
            to: 24
            onValueChanged: {
                if (page.textSizeReady && !page.showingTextSize && enabled && value !== page.session.textSize)
                    Backend.setTextSize(value)
            }
        }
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

    FormCard.FormHeader {
        title: "Chats"
    }

    FormCard.FormCard {
        FormCard.FormButtonDelegate {
            icon.name: "document-import"
            text: "Import from T3 Code…"
            description: "Bring chats from T3 Code into Kapelle as threads."
            onClicked: applicationWindow().pageStack.layers.push(Qt.resolvedUrl("ImportPage.qml"), { session: page.session })
        }
    }
}
