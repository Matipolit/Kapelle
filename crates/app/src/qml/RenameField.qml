import QtQuick
import QtQuick.Controls as QQC2

// A title being typed over, in place. Enter keeps it, Escape or leaving
// the field doesn't.
QQC2.TextField {
    id: field

    cursorDelegate: TextCursor {}

    // The title as it is.
    property string was: ""

    signal done(string title)
    signal cancelled

    onVisibleChanged: {
        if (visible) {
            text = was
            selectAll()
            forceActiveFocus()
        }
    }
    onAccepted: done(text)
    Keys.onEscapePressed: cancelled()
    onActiveFocusChanged: {
        if (!activeFocus && visible)
            cancelled()
    }
}
