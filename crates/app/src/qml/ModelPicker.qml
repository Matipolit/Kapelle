import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import kapelle

// What the next message goes with: the model, each of its options (its
// effort, say), and how much the agent may do without asking.
RowLayout {
    id: root

    required property var session

    readonly property var providers: session.providers ?? []
    readonly property var choice: session.model
    readonly property var provider: providers.find(p => choice && p.id === choice.provider) ?? null
    readonly property var model: provider ? (provider.models.find(m => m.id === choice.model) ?? null) : null
    readonly property var modeNames: ({ "fullAccess": "Full access", "acceptEdits": "Accept edits", "ask": "Ask" })

    // The models of every provider, each provider's under its name.
    readonly property var entries: {
        const list = []
        for (const p of providers) {
            list.push({ header: true, provider: p.id, name: p.available ? p.name : p.name + " (not available)" })
            for (const m of p.models)
                list.push({ header: false, provider: p.id, model: m, name: m.name, available: p.available })
        }
        return list
    }

    // The options a model is picked with: what is picked now where the
    // model has it, the model's own default (or first value) otherwise.
    function optionsFor(model) {
        const options = {}
        for (const option of model.options) {
            const now = root.choice ? root.choice.options[option.id] : undefined
            options[option.id] = option.values.includes(now) ? now : (option.default ?? option.values[0])
        }
        return options
    }
    function pick(providerId, model) {
        Backend.setModel({ provider: providerId, model: model.id, options: optionsFor(model) })
    }
    function setOption(id, value) {
        const options = Object.assign({}, root.choice.options)
        options[id] = value
        Backend.setModel({ provider: root.choice.provider, model: root.choice.model, options: options })
    }

    // Opens the list of models (`/model` with nothing after it).
    function openModels() {
        models.popup(modelButton, 0, -models.height)
    }

    spacing: Kirigami.Units.smallSpacing
    visible: choice !== null && choice !== undefined

    QQC2.ToolButton {
        id: modelButton

        text: root.model ? root.model.name : (root.choice ? root.choice.model : "")
        icon.name: "applications-science"
        onClicked: models.popup(this, 0, -models.height)

        QQC2.ToolTip.text: root.model ? root.model.description : "The model"
        QQC2.ToolTip.visible: hovered
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

        QQC2.Menu {
            id: models

            Repeater {
                model: root.entries

                QQC2.MenuItem {
                    required property var modelData

                    // A thread that has begun stays with its provider.
                    readonly property bool other: root.session.threadHasSession && root.choice && modelData.provider !== root.choice.provider

                    text: modelData.header && other ? modelData.name + " — start a new thread to switch provider" : modelData.name
                    enabled: !modelData.header && !other && modelData.available
                    font.bold: modelData.header
                    checkable: !modelData.header
                    checked: !modelData.header && root.choice && modelData.provider === root.choice.provider && modelData.model.id === root.choice.model
                    onTriggered: root.pick(modelData.provider, modelData.model)

                    QQC2.ToolTip.text: modelData.header ? "" : modelData.model.description
                    QQC2.ToolTip.visible: hovered && QQC2.ToolTip.text !== ""
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
            }
        }
    }

    // One button for each thing the model lets be picked.
    Repeater {
        model: root.model ? root.model.options : []

        QQC2.ToolButton {
            id: optionButton

            required property var modelData

            text: root.choice.options[modelData.id] ?? modelData.name
            onClicked: values.popup(this, 0, -values.height)

            QQC2.ToolTip.text: modelData.name
            QQC2.ToolTip.visible: hovered
            QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

            QQC2.Menu {
                id: values

                Repeater {
                    model: optionButton.modelData.values

                    QQC2.MenuItem {
                        required property string modelData

                        text: modelData
                        checkable: true
                        checked: root.choice.options[optionButton.modelData.id] === modelData
                        onTriggered: root.setOption(optionButton.modelData.id, modelData)
                    }
                }
            }
        }
    }

    QQC2.ToolButton {
        text: root.modeNames[root.session.permissionMode] ?? root.session.permissionMode
        icon.name: root.session.permissionMode === "fullAccess" ? "security-low" : "security-high"
        onClicked: modes.popup(this, 0, -modes.height)

        QQC2.ToolTip.text: "What the agent may do without asking"
        QQC2.ToolTip.visible: hovered
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

        QQC2.Menu {
            id: modes

            Repeater {
                model: root.provider ? root.provider.permissionModes : []

                QQC2.MenuItem {
                    required property string modelData

                    text: root.modeNames[modelData] ?? modelData
                    checkable: true
                    checked: root.session.permissionMode === modelData
                    onTriggered: Backend.setPermissionMode(modelData)
                }
            }
        }
    }
}
