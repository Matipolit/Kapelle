import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import kapelle

// The other machines, from the settings: each one's name and how it is
// reached, how its connection is, what a Test finds there, and a card to add
// one. Every change is the service's to save; one it refuses is said above
// the cards, and the fields show what is kept.
FormCard.FormCardPage {
    id: page

    required property var session

    readonly property var machines: session.machines ?? []
    // A machine with nothing known, for a card while the list shrinks.
    readonly property var nobody: ({ name: "", ssh: "", data: "", connected: false, linked: false, refused: false, since: 0, reason: "", lingering: null, jobsRunning: 0, projects: [], testing: false, test: null, otherIdAnswered: false })
    // What went wrong since the page last changed something (the window's
    // own message is under the page).
    property string problem: ""
    // The name of the machine being added: the card is emptied once it is there.
    property string adding: ""

    function addMachine() {
        if (newName.value.trim() === "" || newSsh.value.trim() === "")
            return
        page.problem = ""
        page.adding = newName.value.trim()
        Backend.addMachine(newName.value, newSsh.value, newData.value)
    }

    title: "Machines"

    Connections {
        target: page.session

        function onProblemChanged() {
            page.problem = page.session.problem
        }

        function onMachinesChanged() {
            if (page.adding !== "" && page.machines.some(machine => machine.name === page.adding)) {
                page.adding = ""
                newName.value = ""
                newSsh.value = ""
                newData.value = ""
            }
        }
    }

    // Only while this page is the top layer and asks nothing.
    Shortcut {
        sequences: [StandardKey.Cancel]
        enabled: applicationWindow()?.pageStack.layers.currentItem === page && !removeMachine.visible && !acceptMachine.visible
        onActivated: applicationWindow().pageStack.layers.pop()
    }

    header: Kirigami.InlineMessage {
        position: Kirigami.InlineMessage.Position.Header
        type: Kirigami.MessageType.Error
        text: page.problem
        visible: text !== ""
    }

    FormCard.FormCard {
        Layout.topMargin: Kirigami.Units.largeSpacing

        FormCard.FormTextDelegate {
            text: "Remote computers available over ssh. A project can live on one of them."
            textItem.wrapMode: Text.Wrap
        }
    }

    FormCard.FormCard {
        Layout.topMargin: Kirigami.Units.largeSpacing
        visible: page.machines.length === 0

        FormCard.FormTextDelegate {
            text: "No other machines yet"
        }
    }

    Repeater {
        // By their number, not the list: the list changes as a machine
        // connects or a job ends, which would make the cards again under
        // the user's hands.
        model: page.machines.length

        FormCard.FormCard {
            id: card

            required property int index
            readonly property var machine: page.machines[index] ?? page.nobody
            // Strings, which change only when they do: the fields aren't
            // set again, under the user's hands, by a change of state.
            readonly property string name: machine.name
            readonly property string ssh: machine.ssh
            readonly property string dataName: machine.data
            // Kapelle keeps a link to it, which doesn't connect.
            readonly property bool away: machine.refused || (machine.linked && !machine.connected)
            // Every failed try and every loss says why, and connecting
            // forgets it: a link not connected that has no reason is on its
            // first try.
            readonly property bool connecting: !machine.refused && machine.linked && !machine.connected && machine.reason === ""
            readonly property bool disconnected: !machine.refused && machine.linked && !machine.connected && machine.reason !== ""
            readonly property string stateLine: {
                if (machine.refused)
                    return machine.reason
                if (!machine.linked)
                    return "Not connected."
                if (machine.connected)
                    return "Connected since " + Qt.formatTime(new Date(machine.since), "hh:mm")
                if (connecting)
                    return "Connecting…"
                return "Disconnected " + gone.ago + ": " + machine.reason
            }
            readonly property string jobs: machine.jobsRunning === 1 ? "1 job running there" : machine.jobsRunning > 0 ? machine.jobsRunning + " jobs running there" : ""
            readonly property string lingering: machine.lingering === false ? "Lingering is off on " + machine.name + ": work there stops when you log out of it." : ""

            property Elapsed gone: Elapsed {
                since: card.machine.since
                showsAgo: true
                active: card.disconnected
            }

            // Saves the fields as they are, if they changed; then they show
            // what is kept again, which a refused change leaves as it was.
            function save() {
                const [name, ssh, data] = [nameField.value.trim(), sshField.value.trim(), dataField.value.trim()]
                if (name !== card.name || ssh !== card.ssh || data !== card.dataName) {
                    page.problem = ""
                    Backend.editMachine(card.name, name, ssh, data)
                }
                nameField.value = Qt.binding(() => card.name)
                sshField.value = Qt.binding(() => card.ssh)
                dataField.value = Qt.binding(() => card.dataName)
            }

            Layout.topMargin: Kirigami.Units.largeSpacing

            NameField {
                id: nameField

                label: "Name"
                value: card.name
                onEditingFinished: card.save()
            }

            NameField {
                id: sshField

                label: "ssh destination"
                value: card.ssh
                onEditingFinished: card.save()
            }

            NameField {
                id: dataField

                label: "Data on it"
                placeholderText: "default"
                value: card.dataName
                onEditingFinished: card.save()
            }

            FormCard.FormDelegateSeparator {}

            FormCard.FormTextDelegate {
                icon.name: card.machine.connected ? "network-connect" : "network-disconnect"
                text: card.stateLine
                textItem.textFormat: Text.PlainText
                textItem.wrapMode: Text.Wrap
                description: [card.jobs, card.lingering].filter(line => line !== "").join("\n")
                descriptionItem.textFormat: Text.PlainText
                trailing: QQC2.Button {
                    visible: card.away
                    text: "Reconnect"
                    icon.name: "view-refresh"
                    onClicked: {
                        page.problem = ""
                        Backend.reconnectMachine(card.name)
                    }
                }
            }

            // Refused because another computer answers there: it can be
            // taken as that one, its projects with it.
            FormCard.FormDelegateSeparator {
                visible: card.machine.otherIdAnswered
            }

            FormCard.FormButtonDelegate {
                visible: card.machine.otherIdAnswered
                icon.name: "computer"
                text: "Use this computer"
                // It does something here; the arrow is for a row that
                // leads to another page.
                trailingLogo.visible: false
                description: "If it is the same PC with its Kapelle set up again: its projects are run on the computer that answers now."
                onClicked: acceptMachine.ask(card.name)
            }

            FormCard.FormDelegateSeparator {}

            FormCard.FormButtonDelegate {
                icon.name: "system-run"
                text: card.machine.testing ? "Testing…" : "Test"
                trailingLogo.visible: false
                enabled: !card.machine.testing
                onClicked: {
                    page.problem = ""
                    Backend.testMachine(card.name)
                }
            }

            // What the last Test found, or why it couldn't ask.
            FormCard.AbstractFormDelegate {
                visible: card.machine.test !== null
                background: null
                focusPolicy: Qt.NoFocus

                contentItem: QQC2.Label {
                    textFormat: Text.PlainText
                    wrapMode: Text.Wrap
                    text: card.machine.test === null ? "" : card.machine.test.problem !== "" ? card.machine.test.problem : card.machine.test.lines.join("\n")
                    color: card.machine.test !== null && card.machine.test.problem !== "" ? Kirigami.Theme.negativeTextColor : Kirigami.Theme.textColor
                }
            }

            FormCard.FormDelegateSeparator {}

            FormCard.FormButtonDelegate {
                icon.name: "edit-delete"
                text: "Remove this machine"
                trailingLogo.visible: false
                enabled: card.machine.projects.length === 0
                description: enabled ? "" : "Used by " + card.machine.projects.join(", ") + ". Remove those projects first."
                descriptionItem.textFormat: Text.PlainText
                onClicked: removeMachine.ask(card.name)
            }
        }
    }

    FormCard.FormCard {
        Layout.topMargin: Kirigami.Units.largeSpacing

        NameField {
            id: newName

            label: "Name"
            onAccepted: page.addMachine()
        }

        NameField {
            id: newSsh

            label: "ssh destination"
            onAccepted: page.addMachine()
        }

        NameField {
            id: newData

            label: "Data on it"
            placeholderText: "default"
            onAccepted: page.addMachine()
        }

        FormCard.FormDelegateSeparator {}

        FormCard.FormButtonDelegate {
            icon.name: "list-add"
            text: "Add machine"
            trailingLogo.visible: false
            enabled: newName.value.trim() !== "" && newSsh.value.trim() !== ""
            onClicked: page.addMachine()
        }
    }

    Kirigami.PromptDialog {
        id: acceptMachine

        property string name: ""

        function ask(name) {
            acceptMachine.name = name
            open()
        }

        title: "Use the computer that answers as “" + name + "” now?"
        subtitle: "Its projects are run on that computer from now on. The jobs Kapelle followed on the computer before are no longer followed."
        standardButtons: Kirigami.Dialog.NoButton
        customFooterActions: [
            Kirigami.Action {
                text: "Use this computer"
                icon.name: "computer"
                onTriggered: {
                    acceptMachine.close()
                    page.problem = ""
                    Backend.acceptMachine(acceptMachine.name)
                }
            },
            Kirigami.Action {
                text: "Cancel"
                icon.name: "dialog-cancel"
                onTriggered: acceptMachine.close()
            }
        ]
    }

    Kirigami.PromptDialog {
        id: removeMachine

        property string name: ""

        function ask(name) {
            removeMachine.name = name
            open()
        }

        title: "Remove the machine “" + name + "”?"
        subtitle: "Kapelle stops reaching it. Nothing on it is deleted."
        standardButtons: Kirigami.Dialog.NoButton
        customFooterActions: [
            Kirigami.Action {
                text: "Remove"
                icon.name: "edit-delete"
                onTriggered: {
                    removeMachine.close()
                    page.problem = ""
                    Backend.removeMachine(removeMachine.name)
                }
            },
            Kirigami.Action {
                text: "Cancel"
                icon.name: "dialog-cancel"
                onTriggered: removeMachine.close()
            }
        ]
    }
}
