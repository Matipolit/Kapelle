import QtQuick
import org.kde.kirigami as Kirigami

// Under a thread's tool bar: the machine its project is on is disconnected,
// since when and how many of its jobs still run there; or it was refused,
// with what it said.
Kirigami.InlineMessage {
    id: away

    property bool shown: false
    property string machine
    // When it was lost (ms since the epoch).
    property real since
    // The refusal; empty while it is only disconnected.
    property string problem
    // The thread's own jobs there.
    property int jobs

    signal reconnectRequested()

    readonly property Elapsed gone: Elapsed {
        since: away.since
        showsAgo: true
        active: away.shown && away.problem === ""
    }

    type: Kirigami.MessageType.Warning
    visible: shown
    text: problem !== "" ? problem
        : machine + " disconnected " + gone.ago
          + (jobs === 1 ? " · 1 job running there" : jobs > 1 ? " · " + jobs + " jobs running there" : "")
    actions: [
        Kirigami.Action {
            text: "Reconnect"
            icon.name: "view-refresh"
            onTriggered: away.reconnectRequested()
        }
    ]
}
