// Run with tools/qml-tests.sh.
import QtQuick
import QtQuick.Controls as QQC2
import QtTest
import "../../src/qml"

Item {
    width: 300
    height: 100

    QQC2.TextField {
        id: field

        width: 200
        text: "abc"
        cursorDelegate: TextCursor {
            objectName: "cursor"
            flashTime: 100
            blinkFor: 500
        }
    }

    QQC2.TextField {
        id: other

        y: 50
        width: 200
    }

    // A field new to the focus: it makes its cursor when the focus first
    // reaches it, so `visible` starts true and doesn't change.
    Component {
        id: freshField

        QQC2.TextField {
            cursorDelegate: TextCursor {
                objectName: "cursor"
                flashTime: 100
                blinkFor: 300
            }
        }
    }

    TestCase {
        name: "TextCursor"
        when: windowShown

        property Item cursor: null

        function init() {
            field.readOnly = false
            field.deselect()
            field.forceActiveFocus()
            cursor = findChild(field, "cursor")
            verify(cursor)
            tryCompare(cursor, "visible", true)
            cursor.wake()
        }

        function test_blinks() {
            tryCompare(cursor, "lit", false, 200)
            tryCompare(cursor, "lit", true, 200)
        }

        // Then it stays lit, and its timer stops.
        function test_rests() {
            tryCompare(cursor, "resting", true, 1000)
            verify(cursor.lit)
            wait(300)
            verify(cursor.lit)
        }

        function test_rests_on_the_first_focus() {
            const fresh = createTemporaryObject(freshField, parent, { y: 75 })
            fresh.forceActiveFocus()
            tryVerify(() => findChild(fresh, "cursor") !== null)
            const its = findChild(fresh, "cursor")
            verify(its.visible)
            tryCompare(its, "resting", true, 1000)
        }

        function test_typing_wakes_it() {
            tryCompare(cursor, "resting", true, 1000)
            field.insert(field.cursorPosition, "d")
            verify(!cursor.resting)
            verify(cursor.lit)
            tryCompare(cursor, "lit", false, 200)
        }

        function test_hidden() {
            field.selectAll()
            verify(!cursor.visible)
            field.deselect()
            verify(cursor.visible)
            field.readOnly = true
            verify(!cursor.visible)
            field.readOnly = false
            other.forceActiveFocus()
            verify(!cursor.visible)
        }

        // Shown again, it starts lit and blinks anew.
        function test_wakes_on_focus() {
            tryCompare(cursor, "resting", true, 1000)
            other.forceActiveFocus()
            field.forceActiveFocus()
            verify(!cursor.resting)
            verify(cursor.lit)
        }
    }
}
