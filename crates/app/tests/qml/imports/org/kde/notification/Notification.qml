import QtQml

// In the tests, in place of KNotification's own: it only records what is
// asked of it (`sent`, `closedByCall`), and like the real one, `close()`
// ends in `closed`.
QtObject {
    id: self

    property string eventId
    property string title
    property string text
    property string iconName
    property string componentName
    property bool autoDelete: true
    property string xdgActivationToken
    property QtObject defaultAction

    property int sent: 0
    property int closedByCall: 0

    signal closed

    function sendEvent() {
        sent++
    }
    function close() {
        closedByCall++
        closed()
    }

    Component.onCompleted: NotificationLog.made = NotificationLog.made.concat([self])
    Component.onDestruction: NotificationLog.destroyed++
}
