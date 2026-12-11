import QtQuick
import kapelle.cursor

// A field's text cursor, as its `cursorDelegate`: on and off, not fading,
// and in time at rest.
//
// The cursor Qt draws itself fades in and out, an animation that draws the
// window again at every frame of the screen, all of it (Qt Quick draws a
// window whole): 100 times a second on a 100 Hz screen for as long as a
// field has the focus, and the composer nearly always has it. This one is
// switched by a timer, two frames a second, and after a while with nothing
// typed and the cursor not moved it stops blinking and stays lit, as GTK's
// does: no frames at all. Qt's own blink is turned off for the whole app
// (`cursor_blink.h`), which is why the field doesn't blink by itself.
Rectangle {
    id: cursor

    // The field this is the cursor of: Qt makes the delegate its child, and
    // places it and sets its height.
    readonly property Item field: parent
    // The system's blink time, on and off; 0 means no blinking.
    property int flashTime: Blink.flashTime
    // How long it blinks after the last key or move.
    property int blinkFor: 10000

    property bool lit: true
    property bool resting: false

    function wake() {
        lit = true
        resting = false
        rest.restart()
        blink.restart()
    }

    width: 1
    color: field ? field.color : "black"
    visible: field !== null && field.activeFocus && !field.readOnly && field.selectionStart === field.selectionEnd
    opacity: lit ? 1 : 0
    onVisibleChanged: if (visible) wake()

    Connections {
        target: cursor.field

        function onCursorPositionChanged() { cursor.wake() }
        function onTextChanged() { cursor.wake() }
    }

    Timer {
        id: blink

        interval: cursor.flashTime / 2
        running: cursor.visible && !cursor.resting && interval > 0
        repeat: true
        onTriggered: cursor.lit = !cursor.lit
    }

    // Bound, not only restarted: a field makes its cursor when the focus
    // first reaches it, so `visible` starts true and doesn't change then.
    Timer {
        id: rest

        interval: cursor.blinkFor
        running: cursor.visible && !cursor.resting
        onTriggered: {
            cursor.lit = true
            cursor.resting = true
        }
    }
}
