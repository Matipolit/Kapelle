import QtQuick
import org.kde.notification
import kapelle

// Desktop notifications, one per thread at most. What notifies, and when, is
// decided in Rust; this only shows what `session.notify` says, closes what
// `session.unnotify` says, and reports a click on a notification.
QtObject {
    id: notifier

    property var session

    // The notification each thread has now, by thread.
    property var shown: ({})

    function show(thread, event, title, text) {
        close(thread)
        const notification = made.createObject(notifier, { thread: thread, eventId: event, title: title, text: text })
        shown[thread] = notification
        notification.sendEvent()
    }
    function close(thread) {
        const notification = shown[thread]
        if (notification)
            notification.close()
    }

    readonly property Connections connections: Connections {
        target: notifier.session

        function onNotify(thread, event, title, text) {
            notifier.show(thread, event, title, text)
        }
        function onUnnotify(thread) {
            notifier.close(thread)
        }
    }

    readonly property Component made: Component {
        Notification {
            id: notification

            property string thread

            componentName: "kapelle"
            iconName: "kapelle"
            // Destroyed here once closed, not by KNotification: a closed
            // notification isn't touched again.
            autoDelete: false
            defaultAction: NotificationAction {
                label: qsTr("Open")
                onActivated: Backend.openNotified(notification.thread, notification.xdgActivationToken)
            }
            onClosed: {
                if (notifier.shown[thread] === notification)
                    delete notifier.shown[thread]
                notification.destroy()
            }
        }
    }
}
