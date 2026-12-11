import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import org.kde.kirigamiaddons.formcard as FormCard
import kapelle

// The profiles, a row each: its name to type over, the Plasma activity it
// is tied to, and a way to remove it; and a row to add one.
FormCard.FormCardPage {
    id: page

    required property var session
    readonly property bool asking: removeProfile.visible

    // Plasma's activities, for tying a profile to: `[{id, name}]`, asked for
    // when the page opens; empty without Plasma's activity manager.
    readonly property var plasmaActivities: session.activities
    readonly property var activityChoices: [{ id: "", name: "No activity" }].concat(plasmaActivities)
    readonly property bool withActivities: plasmaActivities.length > 0

    function addProfile() {
        if (newProfile.text.trim() === "")
            return
        Backend.addProfile(newProfile.text)
        newProfile.text = ""
    }

    title: "Profiles"

    Component.onCompleted: Backend.loadActivities()

    // When it is a layer of its own (a narrow window) and asks nothing: Esc
    // closes it.
    Shortcut {
        sequences: [StandardKey.Cancel]
        enabled: applicationWindow()?.pageStack.layers.currentItem === page && !page.asking
        onActivated: applicationWindow().pageStack.layers.pop()
    }

    FormCard.FormCard {
        Layout.topMargin: Kirigami.Units.largeSpacing

        Repeater {
            // Not `profiles`: its counts change as chats wait, which would make
            // the rows again under the user's hands.
            model: page.session.profileSettings

            FormCard.AbstractFormDelegate {
                id: row

                required property var modelData

                background: null
                focusPolicy: Qt.NoFocus

                contentItem: RowLayout {
                    spacing: Kirigami.Units.smallSpacing

                    QQC2.TextField {
                        Layout.fillWidth: true
                        cursorDelegate: TextCursor {}
                        text: row.modelData.name
                        onEditingFinished: {
                            if (text.trim() !== "" && text !== row.modelData.name)
                                Backend.renameProfile(row.modelData.id, text)
                        }
                    }

                    QQC2.ComboBox {
                        id: activityBox

                        // Set once the box has its list, which it forgets its place in.
                        function showActivity() {
                            activityBox.currentIndex = Math.max(0, page.activityChoices.findIndex(activity => activity.id === row.modelData.activity))
                        }

                        visible: page.withActivities
                        model: page.activityChoices
                        textRole: "name"
                        implicitContentWidthPolicy: QQC2.ComboBox.WidestText
                        onActivated: Backend.setProfileActivity(row.modelData.id, page.activityChoices[currentIndex].id)
                        Component.onCompleted: Qt.callLater(showActivity)
                        // The list comes once the page has asked for it.
                        onModelChanged: Qt.callLater(showActivity)
                    }

                    QQC2.ToolButton {
                        icon.name: "edit-delete"
                        text: "Remove"
                        display: QQC2.AbstractButton.IconOnly
                        onClicked: removeProfile.ask(row.modelData)

                        QQC2.ToolTip.text: text
                        QQC2.ToolTip.visible: hovered
                        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
                    }
                }
            }
        }

        FormCard.FormDelegateSeparator {
            visible: page.session.profileSettings.length > 0
        }

        FormCard.AbstractFormDelegate {
            background: null
            focusPolicy: Qt.NoFocus

            contentItem: RowLayout {
                spacing: Kirigami.Units.smallSpacing

                QQC2.TextField {
                    id: newProfile

                    Layout.fillWidth: true
                    cursorDelegate: TextCursor {}
                    placeholderText: "New profile"
                    onAccepted: page.addProfile()
                }

                QQC2.Button {
                    text: "Add"
                    icon.name: "list-add"
                    enabled: newProfile.text.trim() !== ""
                    onClicked: page.addProfile()
                }
            }
        }
    }

    FormCard.FormSectionText {
        text: page.withActivities
            ? "The sidebar shows the projects of the profile picked in it. A profile tied to an activity is picked when you switch to that activity."
            : "The sidebar shows the projects of the profile picked in it."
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
}
