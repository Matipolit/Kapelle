import QtQml

// In the tests, in place of KNotification's own.
QtObject {
    property string label
    signal activated
}
