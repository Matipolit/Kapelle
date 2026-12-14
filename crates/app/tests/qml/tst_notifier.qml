// Run with tools/qml-tests.sh.
import QtQuick
import QtTest
import org.kde.notification
import kapelle
import "../../src/qml"

Item {
    id: root

    QtObject {
        id: session

        signal notify(string thread, string event, string title, string text)
        signal unnotify(string thread)
    }

    // In place of the window's pageStack.layers: the chat at the bottom, and
    // what the test puts over it.
    QtObject {
        id: layers

        property var items: [chat]
        readonly property int depth: items.length
        readonly property var currentItem: items[items.length - 1]

        function pop() {
            items = items.slice(0, -1)
        }
    }
    QtObject {
        id: chat
    }
    component Layer: QtObject {
        property bool asking: false
    }
    Layer {
        id: settings
    }
    Layer {
        id: machines
    }
    Layer {
        id: reader
    }
    QtObject {
        id: importing

        property bool importing: true
    }

    Notifier {
        id: notifier

        // The threads clicked, as it said once the layers went.
        property var clicked: []

        session: session
        layers: layers
        active: false
        onOpened: thread => clicked = clicked.concat([[thread, layers.depth]])
    }

    TestCase {
        name: "Notifier"
        when: windowShown

        function init() {
            session.unnotify("a")
            session.unnotify("b")
            // Destroying is done a moment later.
            tryCompare(NotificationLog, "destroyed", NotificationLog.made.length)
            NotificationLog.made = []
            NotificationLog.destroyed = 0
            Backend.opened = []
            notifier.clicked = []
            notifier.active = false
            layers.items = [chat]
            machines.asking = false
            Backend.looking = []
        }

        function test_notify_sends_one_notification() {
            session.notify("a", "waiting", "Fix the bug", "Asks to run Bash")
            compare(NotificationLog.made.length, 1)
            const n = NotificationLog.made[0]
            compare(n.componentName, "kapelle")
            compare(n.eventId, "waiting")
            compare(n.title, "Fix the bug")
            compare(n.text, "Asks to run Bash")
            compare(n.iconName, "kapelle")
            compare(n.autoDelete, false)
            compare(n.sent, 1)
        }

        function test_a_newer_one_replaces_the_older() {
            session.notify("a", "waiting", "T", "first")
            const first = NotificationLog.made[0]
            session.notify("a", "finished", "T", "second")
            compare(NotificationLog.made.length, 2)
            compare(first.closedByCall, 1)
            const second = NotificationLog.made[1]
            compare(second.eventId, "finished")
            compare(second.text, "second")
            compare(second.sent, 1)
            compare(second.closedByCall, 0)
            // Closing the first doesn't make the second forgotten.
            session.unnotify("a")
            compare(second.closedByCall, 1)
        }

        function test_threads_have_their_own() {
            session.notify("a", "waiting", "A", "x")
            session.notify("b", "waiting", "B", "y")
            compare(NotificationLog.made[0].closedByCall, 0)
            session.unnotify("b")
            compare(NotificationLog.made[0].closedByCall, 0)
            compare(NotificationLog.made[1].closedByCall, 1)
        }

        function test_unnotify_closes_it() {
            session.notify("a", "finished", "T", "x")
            session.unnotify("a")
            compare(NotificationLog.made[0].closedByCall, 1)
            // Nothing to close the second time.
            session.unnotify("a")
            compare(NotificationLog.made[0].closedByCall, 1)
        }

        function test_unnotify_without_one_does_nothing() {
            session.unnotify("nobody")
            compare(NotificationLog.made.length, 0)
        }

        function test_the_default_action_opens_the_thread() {
            session.notify("a", "waiting", "T", "x")
            const n = NotificationLog.made[0]
            compare(n.defaultAction.label, "Open")
            n.xdgActivationToken = "tok-1"
            n.defaultAction.activated()
            compare(Backend.opened.length, 1)
            compare(Backend.opened[0][0], "a")
            compare(Backend.opened[0][1], "tok-1")
        }

        function test_the_text_is_not_read_as_markup() {
            session.notify("a", "finished", "Vec<String> & co", "Vec<String> & a < b > c")
            const n = NotificationLog.made[0]
            compare(n.text, "Vec&lt;String&gt; &amp; a &lt; b &gt; c")
            // The title is shown as it is, escapes and all: it goes as it is.
            compare(n.title, "Vec<String> & co")
        }

        function test_a_late_closed_leaves_the_newer_one_tracked() {
            session.notify("a", "waiting", "T", "first")
            const first = NotificationLog.made[0]
            first.closesLater = true
            session.notify("a", "finished", "T", "second")
            const second = NotificationLog.made[1]
            compare(first.closedByCall, 1)
            // The server says the first is closed only now.
            first.closed()
            tryCompare(NotificationLog, "destroyed", 1)
            session.unnotify("a")
            compare(second.closedByCall, 1)
        }

        function test_a_click_closes_the_layers_over_the_chat() {
            session.notify("a", "waiting", "T", "x")
            layers.items = [chat, settings, reader]
            NotificationLog.made[0].defaultAction.activated()
            compare(layers.depth, 1)
            compare(Backend.opened.length, 1)
        }

        // The window is told after the layers went, so that what the thread
        // waits for (a secret's card) can take the focus, even when it was
        // open already.
        function test_a_click_says_which_thread_was_opened() {
            session.notify("a", "waiting", "T", "Asks for a secret: sudo password")
            layers.items = [chat, settings]
            NotificationLog.made[0].defaultAction.activated()
            compare(notifier.clicked, [["a", 1]])
        }

        function test_a_click_leaves_a_layer_that_asks_something() {
            session.notify("a", "waiting", "T", "x")
            machines.asking = true
            layers.items = [chat, machines, reader]
            NotificationLog.made[0].defaultAction.activated()
            // The reader goes; the question stays, and what is under it.
            compare(layers.depth, 2)
            compare(layers.currentItem, machines)
            compare(Backend.opened.length, 1)
            // An import under way stays too.
            session.notify("b", "waiting", "T", "y")
            layers.items = [chat, importing]
            NotificationLog.made[1].defaultAction.activated()
            compare(layers.depth, 2)
        }

        function test_the_chat_is_looked_at_only_in_front_with_no_layer_over_it() {
            notifier.active = true
            compare(Backend.looking, [true])
            layers.items = [chat, settings]
            compare(Backend.looking, [true, false])
            layers.items = [chat]
            compare(Backend.looking, [true, false, true])
            notifier.active = false
            compare(Backend.looking, [true, false, true, false])
            // Not in front, a layer coming or going changes nothing.
            layers.items = [chat, settings]
            compare(Backend.looking, [true, false, true, false])
        }

        function test_one_closed_by_the_user_is_forgotten() {
            session.notify("a", "waiting", "T", "x")
            NotificationLog.made[0].closed()
            tryCompare(NotificationLog, "destroyed", 1)
            // A later unnotify finds nothing: it doesn't touch the deleted
            // object, which would be a warning.
            session.unnotify("a")
            compare(NotificationLog.destroyed, 1)
            // And a new one for the thread is a plain new one.
            session.notify("a", "finished", "T", "y")
            compare(NotificationLog.made.length, 2)
            compare(NotificationLog.made[1].sent, 1)
        }
    }
}
