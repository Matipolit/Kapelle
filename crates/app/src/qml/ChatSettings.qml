import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import kapelle

// Who writes a thread's title: the first line of its first message, or a
// model; and the way to importing T3 Code's chats.
FormCard.FormCardPage {
    id: page

    required property var session
    readonly property bool asking: false

    readonly property var titleModel: session.titleModel
    // The first line, then every model of every provider that is there;
    // and the model chosen when its provider isn't there now.
    readonly property var choices: {
        const list = [{ text: "First line of the message", provider: "", model: "" }]
        for (const p of session.providers ?? []) {
            if (!p.available)
                continue
            for (const m of p.models)
                list.push({ text: p.name + " · " + m.name, provider: p.id, model: m.id })
        }
        if (titleModel && !list.some(choice => choice.provider === titleModel.provider && choice.model === titleModel.model))
            list.push({ text: titleModel.provider + " · " + titleModel.model + " (not available)", provider: titleModel.provider, model: titleModel.model })
        return list
    }
    readonly property int current: titleModel ? choices.findIndex(choice => choice.provider === titleModel.provider && choice.model === titleModel.model) : 0

    title: "Chats"

    // The box forgets its place when its list changes: put it back.
    function showCurrent() {
        picker.currentIndex = Math.max(0, current)
    }
    onCurrentChanged: Qt.callLater(showCurrent)
    onChoicesChanged: Qt.callLater(showCurrent)
    Component.onCompleted: Qt.callLater(showCurrent)

    // When it is a layer of its own (a narrow window): Esc closes it.
    Shortcut {
        sequences: [StandardKey.Cancel]
        enabled: applicationWindow()?.pageStack.layers.currentItem === page
        onActivated: applicationWindow().pageStack.layers.pop()
    }

    FormCard.FormCard {
        Layout.topMargin: Kirigami.Units.largeSpacing

        SettingRow {
            text: "Thread titles"

            QQC2.ComboBox {
                id: picker

                model: page.choices
                textRole: "text"
                implicitContentWidthPolicy: QQC2.ComboBox.WidestText
                onActivated: {
                    const pick = page.choices[currentIndex]
                    Backend.setTitleModel(pick.provider === "" ? null : { provider: pick.provider, model: pick.model, options: {} })
                }
            }
        }
    }

    FormCard.FormHeader {
        title: "Import"
    }

    FormCard.FormCard {
        FormCard.FormButtonDelegate {
            icon.name: "document-import"
            text: "From T3 Code…"
            onClicked: applicationWindow().pageStack.layers.push(Qt.resolvedUrl("ImportPage.qml"), { session: page.session })
        }
    }
}
