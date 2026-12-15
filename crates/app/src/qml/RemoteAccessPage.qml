import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import kapelle

// Remote access, from the settings: whether this Kapelle takes clients
// (another Kapelle's window, the Android app) and where, pairing a device
// with a one-time link and its QR code, the devices paired; and the other
// Kapelles this one opens, added by their pairing links.
FormCard.FormCardPage {
    id: page

    required property var session
    readonly property bool asking: false

    readonly property var access: session.remoteAccess ?? ({})
    readonly property var devices: access.devices ?? []
    readonly property var hosts: access.hosts ?? []
    readonly property var pairing: access.pairing ?? null
    // Seconds left on the pairing link, counted down while it shows.
    property int secondsLeft: 0

    function save(enabled) {
        Backend.setRemoteAccess(enabled, listen.value, relay.value)
    }
    function ago(seconds) {
        return seconds > 0 ? Qt.formatDate(new Date(seconds * 1000), Locale.ShortFormat) : ""
    }

    title: "Remote access"

    // When it is a layer of its own: Esc closes it.
    Shortcut {
        sequences: [StandardKey.Cancel]
        enabled: applicationWindow()?.pageStack.layers.currentItem === page
        onActivated: applicationWindow().pageStack.layers.pop()
    }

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
        text: page.access.problem ?? ""
        visible: text !== ""
    }

    FormCard.FormHeader {
        title: "This Kapelle"
    }

    FormCard.FormCard {
        FormCard.FormSwitchDelegate {
            id: enabled

            text: "Let paired devices in"
            description: "Another Kapelle's window, or the Android app, can show and drive this Kapelle's threads. The agents keep running here."
            checked: page.access.enabled ?? false
            onToggled: page.save(checked)
        }

        NameField {
            id: listen

            label: "Listen for direct connections on"
            placeholderText: "0.0.0.0:47100 (empty: none)"
            value: page.access.listen ?? ""
            onAccepted: page.save(enabled.checked)
            onEditingFinished: if (value !== (page.access.listen ?? "")) page.save(enabled.checked)
        }

        NameField {
            id: relay

            label: "Relay"
            placeholderText: "relay.example.org:47101 (empty: none)"
            value: page.access.relay ?? ""
            onAccepted: page.save(enabled.checked)
            onEditingFinished: if (value !== (page.access.relay ?? "")) page.save(enabled.checked)
        }

        // The password itself never comes back from the service: the field is empty, and
        // says whether one is kept. Enter saves what is typed; emptied with one kept, the
        // button below forgets it.
        NameField {
            id: relayPassword

            visible: relay.value.trim() !== ""
            label: "Relay password"
            echoMode: TextInput.Password
            placeholderText: (page.access.relayPasswordSet ?? false) ? "Kept; type a new one to change it" : "Only if the relay wants one"
            onAccepted: if (value !== "") {
                Backend.setRelayPassword(value)
                value = ""
            }
            onEditingFinished: if (value !== "") {
                Backend.setRelayPassword(value)
                value = ""
            }
        }

        FormCard.FormButtonDelegate {
            visible: relay.value.trim() !== "" && (page.access.relayPasswordSet ?? false)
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
            visible: (page.access.key ?? "") !== ""
            text: "This Kapelle's key"
            description: page.access.key ?? ""
        }
    }

    FormCard.FormHeader {
        title: "Devices"
    }

    FormCard.FormCard {
        FormCard.FormTextDelegate {
            visible: page.devices.length === 0 && page.pairing === null
            text: "No devices paired yet"
            description: "Pair one with a link it is given once: Kapelle shows it, and its QR code, for ten minutes."
        }

        Repeater {
            model: page.devices

            FormCard.FormTextDelegate {
                required property var modelData

                text: modelData.name
                description: (modelData.connected > 0 ? "Connected" : "Not connected") + (modelData.paired > 0 ? " · paired " + page.ago(modelData.paired) : "")
                    + " · key " + modelData.key.substring(0, 8)
                trailing: QQC2.Button {
                    icon.name: "list-remove"
                    text: "Remove"
                    onClicked: Backend.removeDevice(modelData.key)
                }
            }
        }

        FormCard.FormButtonDelegate {
            visible: page.pairing === null
            enabled: page.access.enabled === true
            icon.name: "list-add"
            text: "Pair a device…"
            description: page.access.enabled === true ? "" : "Turn remote access on first."
            trailingLogo.visible: false
            onClicked: Backend.pairDevice()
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
                    text: "On the device, open this link or scan the code: in the Android app, Add host; in another Kapelle, Settings → Remote access → Add. Good for one device, " + Math.floor(page.secondsLeft / 60) + ":" + String(page.secondsLeft % 60).padStart(2, "0") + " more."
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
    }

    FormCard.FormHeader {
        title: "Other Kapelles"
    }

    FormCard.FormCard {
        FormCard.FormTextDelegate {
            visible: page.hosts.length === 0
            text: "None yet"
            description: "Add another Kapelle by the pairing link it shows, to open its threads in a window here."
        }

        Repeater {
            model: page.hosts

            FormCard.FormTextDelegate {
                required property var modelData

                text: modelData.name
                description: modelData.direct.concat(modelData.relay ? ["relay " + modelData.relay] : []).join(", ")
                trailing: RowLayout {
                    QQC2.Button {
                        icon.name: "window-new"
                        text: "Open"
                        onClicked: Backend.openRemoteHost(modelData.name)
                    }
                    QQC2.Button {
                        icon.name: "list-remove"
                        text: "Remove"
                        onClicked: Backend.removeRemoteHost(modelData.name)
                    }
                }
            }
        }

        NameField {
            id: newLink

            label: "Add by pairing link"
            placeholderText: "kapelle://pair?…"
            onAccepted: if (value.trim() !== "") Backend.pairWithHost(value.trim())
        }

        FormCard.FormButtonDelegate {
            enabled: newLink.value.trim() !== "" && !(page.access.pairingWithHost ?? false)
            icon.name: "list-add"
            text: (page.access.pairingWithHost ?? false) ? "Pairing…" : "Add"
            trailingLogo.visible: false
            onClicked: Backend.pairWithHost(newLink.value.trim())
        }

        FormCard.FormTextDelegate {
            visible: (page.access.pairedWithHost ?? "") !== ""
            text: page.access.pairedWithHost ?? ""
        }
    }

    Connections {
        target: page.session

        // A pairing that went through empties the field.
        function onRemoteAccessChanged() {
            if ((page.access.pairedWithHost ?? "").startsWith("Paired"))
                newLink.value = ""
        }
    }
}
