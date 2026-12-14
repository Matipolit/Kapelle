import QtQuick
import org.kde.notification
import kapelle

// Desktop notifications, one per thread at most. What notifies, and when, is
// decided in Rust; this only shows what `session.notify` says, closes what
// `session.unnotify` says, reports a click on a notification (to Rust, and
// as `opened`), and tells Rust whether the user sees the chat.
QtObject {
    id: notifier

    property var session
    // The window's layers (`pageStack.layers`): the chat is under them.
    property var layers
    // The window is in front.
    property bool active

    // The user sees the chat: the window is in front, with no layer (the
    // reader, the settings) over it.
    readonly property bool looking: active && (layers?.depth ?? 1) <= 1
    onLookingChanged: Backend.setWindowActive(looking)
    Component.onCompleted: Backend.setWindowActive(looking)

    // A notification of `thread` was clicked: the thread is open, and the
    // layers that could go are gone.
    signal opened(string thread)

    // The notification each thread has now, by thread.
    property var shown: ({})

    function show(thread, event, title, text) {
        close(thread)
        const notification = made.createObject(notifier, { thread: thread, eventId: event, title: title, text: plain(text) })
        shown[thread] = notification
        notification.sendEvent()
    }
    // `text` as the notification server shows it: it reads the body as
    // markup, so a reply's `Vec<String>` or `a < b` would lose what looks
    // like a tag. KNotification turns the escapes back for a server that
    // reads none. The title Plasma shows as plain text, escapes and all, so
    // it goes as it is.
    function plain(text) {
        return text.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
    }
    function close(thread) {
        const notification = shown[thread]
        if (notification)
            notification.close()
    }
    // Back to the chat, as Esc leaves each layer in turn: one that asks
    // something, or an import under way, stays, and so does what is under it.
    function closeLayers() {
        while (layers && layers.depth > 1) {
            const top = layers.currentItem
            if ((top.asking ?? false) || (top.importing ?? false))
                return
            layers.pop()
        }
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
                // The thread first, then the layers go: the chat they uncover
                // is the clicked thread's.
                onActivated: {
                    Backend.openNotified(notification.thread, notification.xdgActivationToken)
                    notifier.closeLayers()
                    notifier.opened(notification.thread)
                }
            }
            onClosed: {
                if (notifier.shown[thread] === notification)
                    delete notifier.shown[thread]
                notification.destroy()
            }
        }
    }
}
