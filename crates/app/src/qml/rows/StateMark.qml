import QtQuick
import org.kde.kirigami as Kirigami
import ".."

// How something the agent runs is, as one small mark: a spinner while it
// runs; a question mark while it waits for the user, as the sidebar's;
// once it ended, a check, a cross, or a stop sign.
Item {
    id: mark

    // `running`, `needs the user`, `done`, `failed` or `stopped` (a tool's
    // status, or a subagent's state: `kapelle_core::window::chat::SubagentState`).
    property string status: ""

    readonly property alias spinner: spinner
    readonly property alias icon: icon
    readonly property bool waiting: status === "needs the user"

    implicitWidth: Kirigami.Units.iconSizes.small
    implicitHeight: Kirigami.Units.iconSizes.small

    // Turned in steps, not by the style's animator: see Spinner.qml.
    Spinner {
        id: spinner

        anchors.fill: parent
        visible: mark.status === "running"
        running: visible
    }

    Kirigami.Icon {
        id: icon

        anchors.fill: parent
        visible: !spinner.visible
        source: mark.waiting ? "question" : mark.status === "failed" ? "dialog-error" : mark.status === "stopped" ? "media-playback-stop" : "checkmark"
        fallback: mark.waiting ? "dialog-question" : "unknown"
        color: mark.waiting ? Kirigami.Theme.neutralTextColor : Kirigami.Theme.textColor
    }
}
