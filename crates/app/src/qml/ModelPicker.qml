import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import kapelle

// What the next message goes with: the provider (with its logo), its model,
// each of the model's options (its effort, say), and how much the agent may do
// without asking.
RowLayout {
    id: root

    required property var session

    readonly property var providers: session.providers ?? []
    readonly property var choice: session.model
    readonly property var provider: providers.find(p => choice && p.id === choice.provider) ?? null
    readonly property var model: provider ? (provider.models.find(m => m.id === choice.model) ?? null) : null
    readonly property var modeNames: ({ "fullAccess": "Full access", "acceptEdits": "Accept edits", "ask": "Ask" })

    // Last model picked per provider in this window, so switching back restores it.
    property var lastModelByProvider: ({})

    function providerIcon(id) {
        if (id === "claude")
            return "qrc:/kapelle/icons/claude.svg"
        if (id === "codex")
            return "qrc:/kapelle/icons/codex.svg"
        if (id === "antigravity")
            return "qrc:/kapelle/icons/antigravity.svg"
        return "applications-science"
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
        const remembered = Object.assign({}, root.lastModelByProvider)
        remembered[providerId] = model.id
        root.lastModelByProvider = remembered
        Backend.setModel({ provider: providerId, model: model.id, options: optionsFor(model) })
    }
    function pickProvider(prov) {
        if (!prov || !prov.models || prov.models.length === 0)
            return
        if (root.choice && root.choice.provider === prov.id)
            return
        const rememberedId = root.lastModelByProvider[prov.id]
        const nextModel = (rememberedId ? prov.models.find(m => m.id === rememberedId) : null) ?? prov.models[0]
        pick(prov.id, nextModel)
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

    // Short of room (a narrow window): the provider and the permission mode
    // are their icons only, and the model's name is cut before the rest is.
    property bool compact: false

    spacing: Kirigami.Units.smallSpacing
    visible: choice !== null && choice !== undefined

    // Provider picker (first step): logo + provider name.
    PickerButton {
        id: providerButton

        compact: root.compact
        text: root.provider ? root.provider.name : (root.choice ? root.choice.provider : "")
        icon.source: root.choice ? root.providerIcon(root.choice.provider) : ""
        icon.color: "transparent"
        onClicked: providerMenu.popup(this, 0, -providerMenu.height)

        QQC2.ToolTip.text: root.provider && root.provider.account ? root.provider.name + " · " + root.provider.account : "Agent provider"
        QQC2.ToolTip.visible: hovered
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

        QQC2.Menu {
            id: providerMenu

            Repeater {
                model: root.providers

                QQC2.MenuItem {
                    required property var modelData

                    text: modelData.available ? modelData.name : modelData.name + " (not available)"
                    icon.source: root.providerIcon(modelData.id)
                    icon.color: "transparent"
                    enabled: modelData.available && modelData.models.length > 0
                    checkable: true
                    checked: root.choice && modelData.id === root.choice.provider
                    onTriggered: root.pickProvider(modelData)
                }
            }
        }
    }

    // Model picker (second step): only the selected provider's models. The
    // longest of the names here, so the one that gives way.
    PickerButton {
        id: modelButton

        Layout.fillWidth: true
        Layout.maximumWidth: implicitWidth
        Layout.minimumWidth: Math.min(implicitWidth, Kirigami.Units.gridUnit * 4)
        text: root.model ? root.model.name : (root.choice ? root.choice.model : "")
        onClicked: models.popup(this, 0, -models.height)

        QQC2.ToolTip.text: root.model && root.model.description ? root.model.description : "The model"
        QQC2.ToolTip.visible: hovered
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

        QQC2.Menu {
            id: models

            Repeater {
                model: root.provider ? root.provider.models : []

                QQC2.MenuItem {
                    required property var modelData

                    text: modelData.name
                    enabled: root.provider && root.provider.available
                    checkable: true
                    checked: root.choice && modelData.id === root.choice.model
                    onTriggered: root.pick(root.provider.id, modelData)

                    QQC2.ToolTip.text: modelData.description ?? ""
                    QQC2.ToolTip.visible: hovered && QQC2.ToolTip.text !== ""
                    QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                }
            }
        }
    }

    // One button for each thing the model lets be picked (e.g. effort).
    Repeater {
        model: root.model ? root.model.options : []

        PickerButton {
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

    PickerButton {
        compact: root.compact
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
