import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// A button that opens a list to pick from: what is picked now, and a small
// arrow that says there is more behind it. Its text gives way when the row
// is short of room: cut with an ellipsis, or left out (`compact`) where its
// icon says enough.
QQC2.ToolButton {
    id: button

    // Short of room: a button with an icon shows only that.
    property bool compact: false

    readonly property bool hasIcon: icon.name !== "" || icon.source.toString() !== ""

    Accessible.name: text

    contentItem: RowLayout {
        spacing: Kirigami.Units.smallSpacing

        Kirigami.Icon {
            visible: button.hasIcon
            source: button.icon.name !== "" ? button.icon.name : button.icon.source
            implicitWidth: Kirigami.Units.iconSizes.small
            implicitHeight: Kirigami.Units.iconSizes.small
        }

        QQC2.Label {
            Layout.fillWidth: true
            visible: !(button.compact && button.hasIcon)
            textFormat: Text.PlainText
            text: button.text
            elide: Text.ElideRight
        }

        Kirigami.Icon {
            source: "arrow-down"
            implicitWidth: Math.round(Kirigami.Units.iconSizes.small * 0.6)
            implicitHeight: Math.round(Kirigami.Units.iconSizes.small * 0.6)
            opacity: button.hovered || button.down ? 1 : 0.6
        }
    }
}
