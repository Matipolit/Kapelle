import QtQuick
import QtQuick.Controls as QQC2
import QtQuick.Layouts
import org.kde.kirigami as Kirigami

// In a subagent's view, before its title: the way back to the thread it
// is a subagent of, and whose subagent it is. Not there elsewhere.
RowLayout {
    id: root

    // The title of the thread it is a subagent of; empty in a thread's own
    // view.
    property string of: ""
    // Its agent, as the user knows it.
    property string agent: ""

    readonly property alias backButton: back
    readonly property alias whose: whose

    signal backRequested()

    visible: of !== ""
    spacing: Kirigami.Units.smallSpacing

    QQC2.ToolButton {
        id: back

        Layout.maximumWidth: Kirigami.Units.gridUnit * 12
        icon.name: "go-previous"
        text: root.of
        focusPolicy: Qt.NoFocus
        onClicked: root.backRequested()

        QQC2.ToolTip.text: "Back to " + root.of
        QQC2.ToolTip.visible: hovered
        QQC2.ToolTip.delay: Kirigami.Units.toolTipDelay
    }

    QQC2.Label {
        id: whose

        textFormat: Text.PlainText
        text: root.agent !== "" ? "Subagent · " + root.agent : "Subagent"
        color: Kirigami.Theme.disabledTextColor
    }
}
