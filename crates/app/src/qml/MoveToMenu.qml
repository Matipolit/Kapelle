import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami
import kapelle

// "Move to ▸": the profiles other than the one shown, for a project or a
// scratch chat. Put into a menu only while there are two profiles or more.
QQC2.Menu {
    id: menu

    signal picked(string profile)

    title: "Move to"
    icon.name: "transform-move"

    Repeater {
        model: Backend.session.profiles.filter(profile => profile.id !== Backend.session.profile)

        QQC2.MenuItem {
            id: item

            required property var modelData

            text: modelData.name
            onTriggered: menu.picked(modelData.id)

            // The name was typed by the user: plain text, whatever it holds.
            contentItem: QQC2.Label {
                textFormat: Text.PlainText
                text: item.text
                elide: Text.ElideRight
                leftPadding: Kirigami.Units.smallSpacing
            }
        }
    }
}
