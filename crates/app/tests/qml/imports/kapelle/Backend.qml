pragma Singleton
import QtQml

// In the tests, in place of the app's `Backend` (registered by qtbridge): it
// records what the QML under test calls.
QtObject {
    // What the chat's rows read of the session.
    property var session: ({ textSize: 0 })
    property var opened: []
    // What setWindowActive was told, in order.
    property var looking: []

    // What giveSecret and refuseSecret were told, in order: [ask, value] and [ask].
    property var given: []
    property var refused: []

    function giveSecret(ask, value) {
        given = given.concat([[ask, value]])
    }
    function refuseSecret(ask) {
        refused = refused.concat([ask])
    }
    function openNotified(thread, token) {
        opened = opened.concat([[thread, token]])
    }
    function setWindowActive(active) {
        looking = looking.concat([active])
    }
}
