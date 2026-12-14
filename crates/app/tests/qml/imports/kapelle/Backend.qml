pragma Singleton
import QtQml

// In the tests, in place of the app's `Backend` (registered by qtbridge): it
// records what the QML under test calls.
QtObject {
    property var opened: []

    function openNotified(thread, token) {
        opened = opened.concat([[thread, token]])
    }
    function setWindowActive(active) {
    }
}
