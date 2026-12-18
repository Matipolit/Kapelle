import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import kapelle

// Settings → Computers: this computer (whether paired devices and computers
// are let in, and how it is reached), every paired phone and computer once,
// with the three switches for what each may do here, pairing, and the
// computers reached over ssh.
FormCard.FormCardPage {
    id: page

    required property var session
    // The ssh computers' lists ask too: the one below and those on paired rows.
    readonly property bool asking: overSsh.asking || removePaired.visible
        || Array.from({ length: pairedRows.count }, (_, at) => pairedRows.itemAt(at)?.asking ?? false).includes(true)

    readonly property var access: session.remoteAccess ?? ({})
    readonly property var keep: access.keepRunning ?? ({})
    readonly property var paired: access.paired ?? []
    readonly property var pairing: access.pairing ?? null
    // The ssh computers that are a paired computer too: shown on its row.
    readonly property var twins: paired.filter(row => row.machine).map(row => row.machine)
    // Seconds left on the pairing link, counted down while it shows.
    property int secondsLeft: 0
    // How this computer is reached is open; the switches for a new device are.
    property bool reachOpen: false
    property bool pairOpen: false
    // What went wrong since a list of ssh computers last changed something
    // (the window's own message is under the page).
    property string machineProblem: ""

    function save(enabled) {
        Backend.setRemoteAccess(enabled, listen.value, relay.value)
    }
    // What a row's switches let, in words.
    function lets(allows) {
        const parts = []
        if (allows.steer)
            parts.push("see and steer threads")
        if (allows.files)
            parts.push("use files and run commands")
        if (allows.projects)
            parts.push("add projects there")
        return parts.join(" · ")
    }
    function detail(row) {
        const parts = [row.computer ? "computer" : "phone"]
        if (row.connected > 0)
            parts.push("connected")
        if (row.direct.length > 0 || row.relay)
            parts.push(row.direct.length > 0 ? "directly" : "through the relay")
        if (row.paired > 0)
            parts.push("paired " + Qt.formatDate(new Date(row.paired * 1000), Locale.ShortFormat))
        return parts.join(" · ")
    }

    title: "Computers"

    // What each computer lets this one do may have changed there.
    Component.onCompleted: Backend.checkComputers()

    Timer {
        running: page.pairing !== null
        repeat: true
        interval: 1000
        triggeredOnStart: true
        onTriggered: page.secondsLeft = page.pairing ? Math.max(0, page.pairing.until - Math.floor(Date.now() / 1000)) : 0
    }

    header: Kirigami.InlineMessage {
        position: Kirigami.InlineMessage.Position.Header
        type: Kirigami.MessageType.Error
        text: page.access.problem ?? page.machineProblem
        visible: text !== ""
    }

    FormCard.FormHeader {
        title: "This computer"
    }

    // Kapelle's service as a user unit: windows open onto it, and it goes on without them.
    FormCard.FormCard {
        visible: page.keep.offered ?? false

        FormCard.FormSwitchDelegate {
            text: "Keep running without a window"
            description: "Kapelle goes on working, and paired computers reach it, with no window open."
            checked: page.keep.on ?? false
            // The service says when it is so; until then the switch shows what is.
            onToggled: {
                Backend.setKeepRunning(checked)
                checked = Qt.binding(() => page.keep.on ?? false)
            }
        }

        FormCard.FormTextDelegate {
            visible: (page.keep.on ?? false) && !(page.keep.lingering ?? false)
            text: "Lingering is off: it stops when you log out of this computer."
            trailing: QQC2.Button {
                text: "Turn on"
                onClicked: Backend.enableLinger()
            }
        }

        // This window still runs its own service: the switch holds from the next start.
        FormCard.FormTextDelegate {
            visible: (page.keep.on ?? false) && !page.session.ontoService
            text: "From the next start of Kapelle"
            trailing: QQC2.Button {
                text: "Restart now"
                visible: page.session.workingCount === 0
                onClicked: {
                    Backend.restartOntoService()
                    applicationWindow().quit()
                }
            }
        }

        // Off, from a window onto the service running without one: it runs until stopped.
        FormCard.FormTextDelegate {
            visible: !(page.keep.on ?? false) && (page.keep.windowless ?? false)
            text: "Kapelle keeps running until it is stopped."
            trailing: QQC2.Button {
                text: "Stop now"
                onClicked: {
                    Backend.stopService()
                    applicationWindow().quit()
                }
            }
        }

        FormCard.FormTextDelegate {
            visible: text !== ""
            text: page.keep.problem ?? ""
            textItem.color: Kirigami.Theme.negativeTextColor
            textItem.wrapMode: Text.Wrap
        }
    }

    FormCard.FormCard {
        FormCard.FormSwitchDelegate {
            id: enabled

            text: "Let paired devices and computers in"
            description: "Each may do here only what its switches below allow."
            checked: page.access.enabled ?? false
            onToggled: page.save(checked)
        }

        FormCard.FormButtonDelegate {
            text: "Reaching this computer"
            description: [(page.access.listen ?? "") !== "" ? "directly on " + page.access.listen : "",
                (page.access.relay ?? "") !== "" ? "relay " + page.access.relay : ""].filter(part => part !== "").join(" · ")
            icon.name: page.reachOpen ? "arrow-up" : "arrow-down"
            trailingLogo.visible: false
            onClicked: page.reachOpen = !page.reachOpen
        }

        NameField {
            id: listen

            visible: page.reachOpen
            label: "Listen for direct connections on"
            placeholderText: "0.0.0.0:47100 (empty: none)"
            value: page.access.listen ?? ""
            // Enter too: it finishes the editing.
            onEditingFinished: if (value !== (page.access.listen ?? "")) page.save(enabled.checked)
        }

        NameField {
            id: relay

            visible: page.reachOpen
            label: "Relay"
            placeholderText: "relay.example.org:47101 (empty: none)"
            value: page.access.relay ?? ""
            onEditingFinished: if (value !== (page.access.relay ?? "")) page.save(enabled.checked)
        }

        // The password itself never comes back from the service: the field is empty, and
        // says whether one is kept. Enter saves what is typed; the button below forgets it.
        NameField {
            id: relayPassword

            visible: page.reachOpen && relay.value.trim() !== ""
            label: "Relay password"
            echoMode: TextInput.Password
            placeholderText: (page.access.relayPasswordSet ?? false) ? "Kept; type a new one to change it" : "Only if the relay wants one"
            onEditingFinished: if (value !== "") {
                Backend.setRelayPassword(value)
                value = ""
            }
        }

        FormCard.FormButtonDelegate {
            visible: page.reachOpen && relay.value.trim() !== "" && (page.access.relayPasswordSet ?? false)
            icon.name: "edit-clear"
            text: "Forget the relay's password"
            trailingLogo.visible: false
            onClicked: Backend.setRelayPassword("")
        }

        FormCard.FormTextDelegate {
            visible: (page.access.relay ?? "") !== "" && page.access.enabled === true
            text: page.access.relayUp === true ? "Reachable through the relay"
                : page.access.relayUp === false ? "Not reachable through the relay" : "Registering at the relay…"
            description: page.access.relayUp === false ? (page.access.relayReason ?? "") : ""
        }

        FormCard.FormTextDelegate {
            visible: page.reachOpen && (page.access.key ?? "") !== ""
            text: "This computer's key"
            description: page.access.key ?? ""
        }
    }

    FormCard.FormHeader {
        title: "Paired"
    }

    FormCard.FormCard {
        visible: page.paired.length === 0

        FormCard.FormTextDelegate {
            text: "No phones or computers paired yet"
            description: "Pair one with a link it is given once: this computer shows it, and its QR code, for ten minutes."
        }
    }

    Repeater {
        id: pairedRows

        model: page.paired

        ColumnLayout {
            id: row

            required property var modelData
            required property int index
            readonly property var may: modelData.may
            readonly property bool asking: twin.item?.asking ?? false
            // What this computer is let do there.
            readonly property string letsHere: modelData.allows ? page.lets(modelData.allows) : ""

            Layout.fillWidth: true
            Layout.topMargin: index > 0 ? Kirigami.Units.largeSpacing : 0
            spacing: 0

            FormCard.FormCard {
                FormCard.AbstractFormDelegate {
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
                            color: row.modelData.connected > 0 ? Kirigami.Theme.positiveTextColor : Kirigami.Theme.disabledTextColor
                        }

                        ColumnLayout {
                            Layout.fillWidth: true
                            spacing: 0

                            QQC2.Label {
                                id: nameLabel

                                Layout.fillWidth: true
                                textFormat: Text.PlainText
                                text: row.modelData.name
                                font.weight: Font.DemiBold
                                elide: Text.ElideRight
                            }

                            QQC2.Label {
                                Layout.fillWidth: true
                                textFormat: Text.PlainText
                                text: page.detail(row.modelData)
                                color: Kirigami.Theme.disabledTextColor
                                elide: Text.ElideRight
                            }

                            QQC2.Label {
                                Layout.fillWidth: true
                                Layout.topMargin: Kirigami.Units.smallSpacing
                                visible: row.modelData.host
                                textFormat: Text.PlainText
                                wrapMode: Text.Wrap
                                text: row.modelData.said ? row.modelData.said
                                    : row.modelData.allows === null ? "Asking what it lets this computer do…"
                                    : row.letsHere !== "" ? "It lets this computer: " + row.letsHere
                                    : "It lets this computer do nothing yet; turn that on there."
                            }
                        }

                        QQC2.Button {
                            Layout.alignment: Qt.AlignTop
                            visible: row.modelData.host
                            icon.name: "window-new"
                            text: "Open"
                            onClicked: Backend.openRemoteHost(row.modelData.name)
                        }

                        QQC2.Button {
                            Layout.alignment: Qt.AlignTop
                            icon.name: "list-remove"
                            text: "Remove"
                            onClicked: removePaired.ask(row.modelData)
                        }
                    }
                }

                FormCard.FormDelegateSeparator {}

                FormCard.FormTextDelegate {
                    text: row.modelData.name + " may, on this computer"
                }

                FormCard.FormSwitchDelegate {
                    text: "See and steer threads"
                    description: "Its projects and threads: send, answer, stop; read a project's files."
                    checked: row.may.steer
                    onToggled: Backend.setAllows(row.modelData.key, checked, row.may.files, row.may.projects)
                }

                FormCard.FormSwitchDelegate {
                    text: "Use files and run commands"
                    description: "Anywhere you can, for agents that run on its side."
                    checked: row.may.files
                    onToggled: Backend.setAllows(row.modelData.key, row.may.steer, checked, row.may.projects)
                }

                FormCard.FormSwitchDelegate {
                    text: "Add projects (this computer's usage)"
                    description: "Add, rename and remove projects here, browsing this computer's folders."
                    checked: row.may.projects
                    onToggled: Backend.setAllows(row.modelData.key, row.may.steer, row.may.files, checked)
                }

                FormCard.FormTextDelegate {
                    readonly property var held: (page.session.machines ?? []).find(machine => machine.name === row.modelData.machine) ?? null

                    visible: held !== null
                    text: held !== null && held.ssh !== "" ? "Also reached over ssh" : "Holds folders of projects here"
                    description: held === null ? ""
                        : held.ssh !== "" ? "As " + held.name + ", below: its projects with files there use the paired way when it lets this computer, ssh otherwise."
                        : "As " + held.name + ", below: their files and commands are there, their agents here."
                }
            }

            // The same computer, over ssh: its card here, not in the list below.
            Loader {
                id: twin

                Layout.fillWidth: true
                active: !!row.modelData.machine
                visible: active

                sourceComponent: MachineList {
                    session: page.session
                    only: [row.modelData.machine]
                    offersAdding: false
                    onChanging: page.machineProblem = ""
                }
            }
        }
    }

    FormCard.FormCard {
        Layout.topMargin: Kirigami.Units.largeSpacing

        FormCard.FormTextDelegate {
            text: "Steering is not a wall"
            description: "A device that may steer a thread in Full access mode can have its agent run any command here. The switches say what a device may do itself."
        }
    }

    FormCard.FormHeader {
        title: "Pair"
    }

    FormCard.FormCard {
        FormCard.FormButtonDelegate {
            visible: page.pairing === null && !page.pairOpen
            enabled: page.access.enabled === true
            icon.name: "list-add"
            text: "Pair a phone or computer…"
            description: page.access.enabled === true ? "It takes a link this computer shows once." : "Let paired devices and computers in first."
            trailingLogo.visible: false
            onClicked: page.pairOpen = true
        }

        FormCard.FormTextDelegate {
            visible: page.pairing === null && page.pairOpen
            text: "What the new device may do here"
            description: "Preset for a phone; you can change it on its row later."
        }

        FormCard.FormSwitchDelegate {
            id: pairSteer

            visible: page.pairing === null && page.pairOpen
            text: "See and steer threads"
            checked: true
        }

        FormCard.FormSwitchDelegate {
            id: pairFiles

            visible: page.pairing === null && page.pairOpen
            text: "Use files and run commands"
            checked: false
        }

        FormCard.FormSwitchDelegate {
            id: pairProjects

            visible: page.pairing === null && page.pairOpen
            text: "Add projects (this computer's usage)"
            checked: true
        }

        FormCard.AbstractFormDelegate {
            visible: page.pairing === null && page.pairOpen
            background: null
            focusPolicy: Qt.NoFocus

            contentItem: RowLayout {
                Item {
                    Layout.fillWidth: true
                }

                QQC2.Button {
                    text: "Cancel"
                    icon.name: "dialog-cancel"
                    onClicked: page.pairOpen = false
                }

                QQC2.Button {
                    text: "Show the link"
                    icon.name: "view-barcode-qr"
                    onClicked: {
                        Backend.pairDevice(pairSteer.checked, pairFiles.checked, pairProjects.checked)
                        page.pairOpen = false
                    }
                }
            }
        }

        FormCard.AbstractFormDelegate {
            visible: page.pairing !== null
            background: null
            focusPolicy: Qt.NoFocus

            contentItem: ColumnLayout {
                spacing: Kirigami.Units.smallSpacing

                QQC2.Label {
                    Layout.fillWidth: true
                    wrapMode: Text.Wrap
                    textFormat: Text.PlainText
                    text: "On the phone or computer, open this link or scan the code: in the Android app, Add host; in another Kapelle, Settings → Computers → Add a computer by link. Good for one, " + Math.floor(page.secondsLeft / 60) + ":" + String(page.secondsLeft % 60).padStart(2, "0") + " more."
                }

                Image {
                    Layout.alignment: Qt.AlignHCenter
                    Layout.preferredWidth: Kirigami.Units.gridUnit * 12
                    Layout.preferredHeight: Kirigami.Units.gridUnit * 12
                    fillMode: Image.PreserveAspectFit
                    smooth: false
                    source: page.pairing?.qr ?? ""
                }

                QQC2.TextField {
                    id: linkField

                    Layout.fillWidth: true
                    readOnly: true
                    text: page.pairing?.link ?? ""
                    font.family: "monospace"
                }

                RowLayout {
                    QQC2.Button {
                        icon.name: "edit-copy"
                        text: "Copy link"
                        onClicked: {
                            linkField.selectAll()
                            linkField.copy()
                            linkField.deselect()
                        }
                    }
                    QQC2.Button {
                        icon.name: "dialog-cancel"
                        text: "Cancel"
                        onClicked: Backend.cancelPairing()
                    }
                }
            }
        }

        FormCard.FormDelegateSeparator {}

        NameField {
            id: newLink

            label: "Add a computer by link"
            placeholderText: "kapelle://pair?…"
            onAccepted: if (value.trim() !== "") Backend.pairWithHost(value.trim())
        }

        FormCard.FormButtonDelegate {
            enabled: newLink.value.trim() !== "" && !(page.access.pairingWithHost ?? false)
            icon.name: "list-add"
            text: (page.access.pairingWithHost ?? false) ? "Pairing…" : "Add"
            description: "The computer that shows the link is the one used: its projects, its usage."
            trailingLogo.visible: false
            onClicked: Backend.pairWithHost(newLink.value.trim())
        }

        FormCard.FormTextDelegate {
            visible: (page.access.pairedWithHost ?? "") !== ""
            text: page.access.pairedWithHost ?? ""
        }
    }

    FormCard.FormHeader {
        title: "Over ssh"
    }

    MachineList {
        id: overSsh

        Layout.fillWidth: true
        session: page.session
        hidden: page.twins
        onChanging: page.machineProblem = ""
    }

    Connections {
        target: page.session

        function onProblemChanged() {
            page.machineProblem = page.session.problem
        }

        // A pairing that went through empties the field.
        function onRemoteAccessChanged() {
            if ((page.access.pairedWithHost ?? "").startsWith("Paired"))
                newLink.value = ""
        }
    }

    ConfirmDialog {
        id: removePaired

        property var paired: null

        function ask(row) {
            removePaired.paired = row
            open()
        }

        title: "Remove “" + (paired?.name ?? "") + "”?"
        subtitle: "It can't come in or be opened from here any more; pairing again takes a new link. Nothing on it is deleted."
        actionText: "Remove"
        onConfirmed: {
            if (paired.host)
                Backend.removeRemoteHost(paired.name)
            Backend.removeDevice(paired.key)
        }
    }
}
