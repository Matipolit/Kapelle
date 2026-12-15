import QtQuick
import org.kde.kirigami as Kirigami

// A question before doing something: the button that does it (`actionText`,
// `actionIcon`) and the one that doesn't (`cancelText`). `confirmed` comes
// once the user said yes; either button closes it.
Kirigami.PromptDialog {
    id: dialog

    property string actionText: "OK"
    property string actionIcon: "edit-delete"
    property string cancelText: "Cancel"

    signal confirmed()

    standardButtons: Kirigami.Dialog.NoButton
    customFooterActions: [
        Kirigami.Action {
            text: dialog.actionText
            icon.name: dialog.actionIcon
            onTriggered: {
                dialog.close()
                dialog.confirmed()
            }
        },
        Kirigami.Action {
            text: dialog.cancelText
            icon.name: "dialog-cancel"
            onTriggered: dialog.close()
        }
    ]
}
