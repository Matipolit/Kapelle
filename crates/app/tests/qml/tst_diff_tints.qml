// Run with tools/qml-tests.sh.
import QtQuick
import QtTest
import "../../src/qml/rows"

Item {
    width: 300
    height: 300

    TextEdit {
        id: edit

        width: 120
        wrapMode: TextEdit.WrapAnywhere
        font.family: "monospace"
    }

    DiffTints {
        id: tints

        width: edit.width
        edit: edit
    }

    TestCase {
        name: "DiffTints"
        when: windowShown

        function lineY(position) {
            return edit.positionToRectangle(position).y
        }

        // A run covers its lines, the rows they wrap to included, up to
        // where the next line starts or the text ends.
        function test_runsCoverTheirLines() {
            edit.text = " a\n-a removed line long enough to wrap\n-c\n+d"
            tints.runs = [{ first: 1, count: 2, added: false }, { first: 3, count: 1, added: true }]
            compare(tints.count, 2)
            const removed = tints.tint(0), added = tints.tint(1)
            compare(removed.y, lineY(3))
            compare(removed.y + removed.height, lineY(edit.text.indexOf("+d")))
            verify(removed.height > lineY(edit.text.indexOf("-c")) - lineY(3))
            compare(added.y, lineY(edit.text.indexOf("+d")))
            compare(added.y + added.height, edit.height)
            verify(added.added && !removed.added)
        }

        // A row is reused for a shorter diff, its text changed before its
        // runs: nothing is looked up past the end.
        function test_shorterTextWarnsOfNothing() {
            failOnWarning(/out of range/)
            edit.text = Array(30).fill("+a line").join("\n")
            tints.runs = [{ first: 20, count: 10, added: true }]
            edit.text = "-a\n+b"
            tints.runs = [{ first: 0, count: 1, added: false }, { first: 1, count: 1, added: true }]
            compare(tints.count, 2)
        }
    }
}
