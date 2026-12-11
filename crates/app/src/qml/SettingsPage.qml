import QtQuick
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import kapelle

// The settings that have a screen so far: the chat's text size, who
// writes a thread's title, and the profiles. Every change applies at once.
// And the ways to the other machines and to importing T3 Code's chats.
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
    // Plasma's activities, for tying a profile to: `[{id, name}]`, asked for
    // when the page opens; empty without Plasma's activity manager.
    readonly property var plasmaActivities: session.activities
    readonly property var activityChoices: [{ id: "", name: "None" }].concat(plasmaActivities)

    Component.onCompleted: {
        Backend.loadActivities()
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

    // Only while this page is the top layer: with the machines or the
    // import opened over it, Esc is theirs.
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

            text: "Use system font size"
            description: "For the chat, the message composer and the file reader."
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
        title: "Usage meter"
    }

    FormCard.FormCard {
        FormCard.FormSwitchDelegate {
            text: "Show Claude's usage"
            description: "The 5-hour and weekly limits, at the foot of the sidebar. Agents are still told when a limit is near."
            checked: page.session.showClaudeUsage
            onToggled: Backend.setUsageShown("claude", checked)
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormSwitchDelegate {
            text: "Show Codex's usage"
            description: "Codex's limits, cached from the last Codex reading."
            checked: page.session.showCodexUsage
            onToggled: Backend.setUsageShown("codex", checked)
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormSwitchDelegate {
            text: "Show Antigravity's usage"
            description: "Antigravity's 5-hour and weekly quota limits."
            checked: page.session.showAntigravityUsage
            onToggled: Backend.setUsageShown("antigravity", checked)
        }
    }

    FormCard.FormHeader {
        title: "Thread titles"
    }

    FormCard.FormCard {
        FormCard.FormRadioDelegate {
            id: generated

            text: "Generate with a model"
            description: "A short title is generated from your first message. This increases usage slightly."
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
        title: "Profiles"
    }

    FormCard.FormCard {
        FormCard.FormTextDelegate {
            text: "Groups of projects, such as work and personal"
            description: "Depending on the selected profile, only its projects are shown. A profile tied to a Plasma activity is shown when you switch to that activity."
        }
    }

    Repeater {
        // Not `profiles`: its counts change as chats wait, which would make
        // the cards again under the user's hands.
        model: page.session.profileSettings

        FormCard.FormCard {
            id: profileCard

            required property var modelData
            required property int index
            // Inside FormCard's combo box, `page` is a property of its own.
            readonly property var choices: page.activityChoices
            readonly property bool withActivities: page.plasmaActivities.length > 0

            Layout.topMargin: Kirigami.Units.largeSpacing

            NameField {
                label: profileCard.index === 0 ? "Name (the first profile)" : "Name"
                value: profileCard.modelData.name
                onEditingFinished: {
                    if (value.trim() !== "" && value !== profileCard.modelData.name)
                        Backend.renameProfile(profileCard.modelData.id, value)
                }
            }

            FormCard.FormDelegateSeparator {
                visible: profileCard.withActivities
            }

            FormCard.FormComboBoxDelegate {
                id: activityBox

                // Set once the box has its list, which it forgets its place in.
                function showActivity() {
                    activityBox.currentIndex = Math.max(0, profileCard.choices.findIndex(activity => activity.id === profileCard.modelData.activity))
                }

                visible: profileCard.withActivities
                text: "Shown on the activity"
                model: profileCard.choices
                textRole: "name"
                onActivated: Backend.setProfileActivity(profileCard.modelData.id, profileCard.choices[currentIndex].id)
                Component.onCompleted: Qt.callLater(showActivity)
                // The list comes once the page has asked for it.
                onModelChanged: Qt.callLater(showActivity)
            }

            FormCard.FormDelegateSeparator {}

            FormCard.FormButtonDelegate {
                icon.name: "edit-delete"
                text: "Remove this profile"
                // It does something here; the arrow is for a row that
                // leads to another page.
                trailingLogo.visible: false
                onClicked: removeProfile.ask(profileCard.modelData)
            }
        }
    }

    FormCard.FormCard {
        Layout.topMargin: Kirigami.Units.largeSpacing

        NameField {
            id: newProfile

            label: "New profile"
            placeholderText: ["Work", "Personal"][page.session.profileSettings.length] ?? ""
            onAccepted: addProfile.clicked()
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormButtonDelegate {
            id: addProfile

            icon.name: "list-add"
            text: "Add profile"
            trailingLogo.visible: false
            enabled: newProfile.value.trim() !== ""
            onClicked: {
                if (newProfile.value.trim() === "")
                    return
                Backend.addProfile(newProfile.value)
                newProfile.value = ""
            }
        }
    }

    Kirigami.PromptDialog {
        id: removeProfile

        property var profile: null
        // Where its projects go: the first profile, or the second when the
        // first is the one removed.
        readonly property var heir: page.session.profileSettings.find(other => profile && other.id !== profile.id) ?? null

        function ask(profile) {
            removeProfile.profile = profile
            open()
        }

        title: profile ? "Remove the profile “" + profile.name + "”?" : ""
        subtitle: heir ? "Its projects and scratch chats go to “" + heir.name + "”. Nothing is deleted." : "Nothing is deleted; with no profiles, the sidebar shows every project."
        standardButtons: Kirigami.Dialog.NoButton
        customFooterActions: [
            Kirigami.Action {
                text: "Remove"
                icon.name: "edit-delete"
                onTriggered: {
                    removeProfile.close()
                    Backend.removeProfile(removeProfile.profile.id)
                }
            },
            Kirigami.Action {
                text: "Cancel"
                icon.name: "dialog-cancel"
                onTriggered: removeProfile.close()
            }
        ]
    }

    FormCard.FormHeader {
        title: "Machines"
    }

    FormCard.FormCard {
        FormCard.FormButtonDelegate {
            icon.name: "computer"
            text: "Other machines…"
            description: "Remote computers available over ssh."
            onClicked: applicationWindow().pageStack.layers.push(Qt.resolvedUrl("MachinesPage.qml"), { session: page.session })
        }
    }

    FormCard.FormHeader {
        title: "Chats"
    }

    FormCard.FormCard {
        FormCard.FormButtonDelegate {
            icon.name: "document-import"
            text: "Import from T3 Code…"
            description: "Bring chats from T3 Code into Kapelle."
            onClicked: applicationWindow().pageStack.layers.push(Qt.resolvedUrl("ImportPage.qml"), { session: page.session })
        }
    }
}
