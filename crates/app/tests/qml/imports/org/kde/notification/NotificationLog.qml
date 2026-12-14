pragma Singleton
import QtQml

// In the tests: every stand-in Notification made, in order, so that a test
// can see what was sent and closed, and how many were destroyed.
QtObject {
    property var made: []
    property int destroyed: 0
}
