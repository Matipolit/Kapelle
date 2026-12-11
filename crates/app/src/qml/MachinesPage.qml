import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import kapelle

// The other machines, from the settings: a card each with its name, how it
// is reached and how its connection is, a Test and what it found, and its
// fields behind Edit; and a card to add one. Every change is the service's
// to save; one it refuses is said above the cards, and the fields show what
// is kept.
FormCard.FormCardPage {
    id: page

    required property var session
    readonly property bool asking: removeMachine.visible || acceptMachine.visible

    readonly property var machines: session.machines ?? []
    // A machine with nothing known, for a card while the list shrinks.
    readonly property var nobody: ({ name: "", ssh: "", data: "", connected: false, linked: false, refused: false, since: 0, reason: "", lingering: null, jobsRunning: 0, projects: [], testing: false, test: null, otherIdAnswered: false })
    // What went wrong since the page last changed something (the window's
    // own message is under the page).
    property string problem: ""
    // The card to add one is open.
    property bool addOpen: false
    // The name of the machine being added: the card is emptied once it is there.
    property string adding: ""

    function addMachine() {
        if (newName.value.trim() === "" || newSsh.value.trim() === "")
            return
        page.problem = ""
        page.adding = newName.value.trim()
        Backend.addMachine(newName.value, newSsh.value, newData.value)
    }
    function closeAdding() {
        page.addOpen = false
        newName.value = ""
        newSsh.value = ""
        newData.value = ""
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
                page.closeAdding()
            }
        }
    }

    // When it is a layer of its own and asks nothing: Esc closes it.
    Shortcut {
        sequences: [StandardKey.Cancel]
        enabled: applicationWindow()?.pageStack.layers.currentItem === page && !page.asking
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
        visible: page.machines.length === 0 && !page.addOpen

        FormCard.FormTextDelegate {
            text: "No other machines yet"
            description: "A computer you reach over ssh can hold projects of yours."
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
                    return "Not connected"
                if (machine.connected)
                    return "Connected since " + Qt.formatTime(new Date(machine.since), "hh:mm")
                if (connecting)
                    return "Connecting…"
                return "Disconnected " + gone.ago + ": " + machine.reason
            }
            readonly property color stateColor: machine.connected ? Kirigami.Theme.positiveTextColor
                : machine.refused || disconnected ? Kirigami.Theme.negativeTextColor
                : connecting ? Kirigami.Theme.neutralTextColor
                : Kirigami.Theme.disabledTextColor
            // How it is reached, and what of Kapelle's is on it.
            readonly property string address: {
                const parts = [card.ssh]
                if (card.dataName !== "")
                    parts.push("data: " + card.dataName)
                const projects = machine.projects.length
                if (projects > 0)
                    parts.push(projects === 1 ? "1 project" : projects + " projects")
                return parts.join(" · ")
            }
            readonly property string jobs: machine.jobsRunning === 1 ? "1 job running there" : machine.jobsRunning > 0 ? machine.jobsRunning + " jobs running there" : ""
            readonly property string lingering: machine.lingering === false ? "Lingering is off on " + machine.name + ": work there stops when you log out of it." : ""
            // Its fields are open.
            property bool editing: false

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
                card.cancel()
            }
            function cancel() {
                nameField.value = Qt.binding(() => card.name)
                sshField.value = Qt.binding(() => card.ssh)
                dataField.value = Qt.binding(() => card.dataName)
                card.editing = false
            }

            Layout.topMargin: Kirigami.Units.largeSpacing

            // Its name, how it is reached and how its connection is.
            FormCard.AbstractFormDelegate {
                visible: !card.editing
                background: null
                focusPolicy: Qt.NoFocus

                contentItem: RowLayout {
                    spacing: Kirigami.Units.largeSpacing

                    Rectangle {
                        Layout.alignment: Qt.AlignTop
                        Layout.topMargin: (nameLabel.implicitHeight - height) / 2
                        implicitWidth: Kirigami.Units.smallSpacing * 2
                        implicitHeight: implicitWidth
                        radius: width / 2
                        color: card.stateColor
                    }

                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0

                        QQC2.Label {
                            id: nameLabel

                            Layout.fillWidth: true
                            textFormat: Text.PlainText
                            text: card.name
                            font.weight: Font.DemiBold
                            elide: Text.ElideRight
                        }

                        QQC2.Label {
                            Layout.fillWidth: true
                            textFormat: Text.PlainText
                            text: card.address
                            color: Kirigami.Theme.disabledTextColor
                            elide: Text.ElideRight
                        }

                        QQC2.Label {
                            Layout.fillWidth: true
                            Layout.topMargin: Kirigami.Units.smallSpacing
                            textFormat: Text.PlainText
                            text: [card.stateLine, card.jobs, card.lingering].filter(line => line !== "").join("\n")
                            wrapMode: Text.Wrap
                        }
                    }

                    QQC2.Button {
                        Layout.alignment: Qt.AlignTop
                        visible: card.away
                        text: "Reconnect"
                        icon.name: "view-refresh"
                        onClicked: {
                            page.problem = ""
                            Backend.reconnectMachine(card.name)
                        }
                    }

                    QQC2.Button {
                        Layout.alignment: Qt.AlignTop
                        text: card.machine.testing ? "Testing…" : "Test"
                        icon.name: "system-run"
                        enabled: !card.machine.testing
                        onClicked: {
                            page.problem = ""
                            Backend.testMachine(card.name)
                        }
                    }

                    QQC2.ToolButton {
                        Layout.alignment: Qt.AlignTop
                        icon.name: "overflow-menu"
                        text: "More"
                        display: QQC2.AbstractButton.IconOnly
                        onClicked: more.popup()

                        QQC2.ToolTip.text: text
                        QQC2.ToolTip.visible: hovered && !more.visible
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay

                        QQC2.Menu {
                            id: more

                            QQC2.MenuItem {
                                text: "Edit"
                                icon.name: "document-edit"
                                onTriggered: {
                                    card.editing = true
                                    nameField.takeFocus()
                                }
                            }

                            QQC2.MenuItem {
                                // Not while projects are on it.
                                text: enabled ? "Remove" : "Remove (used by " + card.machine.projects.join(", ") + ")"
                                icon.name: "edit-delete"
                                enabled: card.machine.projects.length === 0
                                onTriggered: removeMachine.ask(card.name)
                            }
                        }
                    }
                }
            }

            NameField {
                id: nameField

                visible: card.editing
                label: "Name"
                value: card.name
                onAccepted: card.save()
            }

            NameField {
                id: sshField

                visible: card.editing
                label: "ssh destination"
                value: card.ssh
                onAccepted: card.save()
            }

            NameField {
                id: dataField

                visible: card.editing
                label: "Data on it"
                placeholderText: "default"
                value: card.dataName
                onAccepted: card.save()
            }

            FormCard.AbstractFormDelegate {
                visible: card.editing
                background: null
                focusPolicy: Qt.NoFocus

                contentItem: RowLayout {
                    spacing: Kirigami.Units.smallSpacing

                    Item {
                        Layout.fillWidth: true
                    }

                    QQC2.Button {
                        text: "Cancel"
                        icon.name: "dialog-cancel"
                        onClicked: card.cancel()
                    }

                    QQC2.Button {
                        text: "Save"
                        icon.name: "document-save"
                        enabled: nameField.value.trim() !== "" && sshField.value.trim() !== ""
                        onClicked: card.save()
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

            // What the last Test found, or why it couldn't ask.
            FormCard.FormDelegateSeparator {
                visible: card.machine.test !== null
            }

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
        }
    }

    FormCard.FormCard {
        Layout.topMargin: Kirigami.Units.largeSpacing
        visible: !page.addOpen

        FormCard.FormButtonDelegate {
            icon.name: "list-add"
            text: "Add machine…"
            trailingLogo.visible: false
            onClicked: {
                page.addOpen = true
                newName.takeFocus()
            }
        }
    }

    FormCard.FormCard {
        Layout.topMargin: Kirigami.Units.largeSpacing
        visible: page.addOpen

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

        FormCard.AbstractFormDelegate {
            background: null
            focusPolicy: Qt.NoFocus

            contentItem: RowLayout {
                spacing: Kirigami.Units.smallSpacing

                Item {
                    Layout.fillWidth: true
                }

                QQC2.Button {
                    text: "Cancel"
                    icon.name: "dialog-cancel"
                    onClicked: page.closeAdding()
                }

                QQC2.Button {
                    text: "Add"
                    icon.name: "list-add"
                    enabled: newName.value.trim() !== "" && newSsh.value.trim() !== ""
                    onClicked: page.addMachine()
                }
            }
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
