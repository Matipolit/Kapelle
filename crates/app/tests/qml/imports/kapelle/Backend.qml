pragma Singleton
import QtQml

// In the tests, in place of the app's `Backend` (registered by qtbridge): it
// records what the QML under test calls.
QtObject {
    property var opened: []
    // What setWindowActive was told, in order.
    property var looking: []

    function openNotified(thread, token) {
        opened = opened.concat([[thread, token]])
    }
    function setWindowActive(active) {
        looking = looking.concat([active])
    }
}
