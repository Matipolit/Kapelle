// Run with tools/qml-tests.sh.
import QtQuick
import QtTest
import "../../src/qml"

Item {
    id: top

    width: 500
    height: 400

    // Rows as the chat's: newest first, laid out from the bottom up. Reading
    // down: a speaker, a heading, a paragraph, code, a tool call, a paragraph.
    ListModel {
        id: rows

        function fill() {
            clear()
            append({ kind: "text", text: "<p>The end.</p>" })
            append({ kind: "tool", text: "" })
            append({ kind: "code", text: "let a = 1;\nlet b = 2;\n" })
            append({ kind: "text", text: "<p>Some <a href=\"https://example.org\">words</a> here.</p>" })
            append({ kind: "text", text: "<h2>Heading</h2>" })
            append({ kind: "speaker", text: "Claude" })
        }
    }

    ListView {
        id: list

        anchors.fill: parent
        model: rows
        verticalLayoutDirection: ListView.BottomToTop
        interactive: false

        WheelScroller {
            target: list
        }

        delegate: Item {
            id: row

            required property int index
            required property string kind
            required property string text

            readonly property TextEdit selectable: kind === "text" || kind === "code" ? edit : null
            readonly property var selection: area
            property string opened: ""
            function openLink(link) {
                opened = link
            }

            width: ListView.view.width
            height: kind === "tool" || kind === "speaker" ? 30 : edit.height + 10

            TextEdit {
                id: edit

                y: 5
                width: parent.width
                visible: row.selectable !== null
                readOnly: true
                textFormat: row.kind === "text" ? TextEdit.RichText : TextEdit.PlainText
                text: row.kind === "code" ? row.text.slice(0, -1) : row.kind === "text" ? row.text : ""
                font.pixelSize: 16
                onTextChanged: area.show(row)
            }

            Rectangle {
                visible: row.kind === "tool"
                anchors.fill: parent
                color: "#ddd"

                TapHandler {
                    onTapped: taps.count++
                }
            }

            Connections {
                target: area
                function onUpdated() {
                    area.show(row)
                }
            }
            onIndexChanged: area.show(row)
            Component.onCompleted: area.show(row)
        }
    }

    ChatSelection {
        id: area

        anchors.fill: list
        view: list
        rowAt: index => index >= 0 && index < rows.count ? rows.get(index) : null
    }

    QtObject {
        id: taps
        property int count: 0
    }

    SignalSpy {
        id: made

        target: area
        signalName: "selectionMade"
    }

    SignalSpy {
        id: copied

        target: area
        signalName: "copyRequested"
    }

    TestCase {
        name: "ChatSelection"
        when: windowShown

        function init() {
            rows.fill()
            area.clear()
            taps.count = 0
            copied.clear()
            made.clear()
            // Clicks of one test aren't taken with the last test's.
            wait(Qt.styleHints.mouseDoubleClickInterval + 50)
        }

        function rowOf(index) {
            return list.itemAtIndex(index)
        }

        // Where the `n`th character of row `index` is, in the area.
        function at(index, n) {
            const edit = rowOf(index).selectable
            const r = edit.positionToRectangle(n)
            return edit.mapToItem(area, r.x + 1, r.y + r.height / 2)
        }

        function drag(from, to) {
            mousePress(area, from.x, from.y)
            mouseMove(area, (from.x + to.x) / 2, (from.y + to.y) / 2)
            mouseMove(area, to.x, to.y)
            mouseRelease(area, to.x, to.y)
        }

        function test_dragsFromAHeadingIntoTheTextBelow() {
            drag(at(4, 0), at(3, 4))
            compare(area.text(), "Heading\n\nSome")
            compare(rowOf(4).selectable.selectedText, "Heading")
            compare(rowOf(3).selectable.selectedText, "Some")
        }

        function test_dragsUpTheSameAsDown() {
            drag(at(3, 4), at(4, 0))
            compare(area.text(), "Heading\n\nSome")
        }

        function test_takesInCodeAndPassesOverWhatIsNotText() {
            drag(at(4, 0), at(0, 3))
            compare(area.text(), "Heading\n\nSome words here.\n\nlet a = 1;\nlet b = 2;\n\nThe")
            compare(rowOf(2).selectable.selectedText, "let a = 1;\nlet b = 2;")
        }

        function test_overARowThatIsNotTextTakesWholeRows() {
            // From the code into the speaker's row: the heading is all in.
            const speaker = rowOf(5)
            drag(at(2, 4), speaker.mapToItem(area, 10, 10))
            compare(area.text(), "Heading\n\nSome words here.\n\nlet ")
        }

        function test_aClickEndsTheSelection() {
            drag(at(4, 0), at(3, 4))
            mouseClick(area, at(4, 2).x, at(4, 2).y)
            compare(area.text(), "")
            compare(rowOf(3).selectable.selectedText, "")
        }

        function test_aClickOnALinkOpensIt() {
            const p = at(3, 6)
            mouseClick(area, p.x, p.y)
            compare(rowOf(3).opened, "https://example.org")
        }

        function test_aDragFromALinkOpensNothing() {
            drag(at(3, 6), at(3, 12))
            compare(rowOf(3).opened, "")
            compare(area.text(), "ords h")
        }

        function test_aDoubleClickTakesAWord() {
            const p = at(3, 1)
            mouseDoubleClickSequence(area, p.x, p.y)
            compare(area.text(), "Some")
        }

        function test_aDragAfterADoubleClickTakesWholeWords() {
            // A click, and the second press held down.
            const p = at(3, 1)
            mouseClick(area, p.x, p.y)
            const q = at(3, 12)
            mousePress(area, p.x, p.y)
            mouseMove(area, (p.x + q.x) / 2, q.y)
            mouseMove(area, q.x, q.y)
            mouseRelease(area, q.x, q.y)
            compare(area.text(), "Some words here")
        }

        function test_aDragBackAfterADoubleClickKeepsTheWord() {
            // From "here" back into "words", and on up into the heading.
            const p = at(3, 12)
            mouseClick(area, p.x, p.y)
            mousePress(area, p.x, p.y)
            const q = at(3, 7)
            mouseMove(area, q.x - 20, q.y)
            mouseMove(area, q.x, q.y)
            compare(area.text(), "words here")
            const r = at(4, 2)
            mouseMove(area, r.x, r.y)
            mouseRelease(area, r.x, r.y)
            compare(area.text(), "Heading\n\nSome words here")
        }

        function test_aTripleClickTakesAParagraph() {
            rows.append({ kind: "text", text: "<ul><li>one</li><li>two</li></ul>" })
            wait(50)
            const p = at(6, 5)
            mouseDoubleClickSequence(area, p.x, p.y)
            mouseClick(area, p.x, p.y)
            compare(area.text(), "two")
            // And a drag with the third press held takes paragraphs.
            wait(Qt.styleHints.mouseDoubleClickInterval + 50)
            mouseClick(area, p.x, p.y)
            mouseClick(area, p.x, p.y)
            mousePress(area, p.x, p.y)
            const q = at(4, 2)
            mouseMove(area, p.x, (p.y + q.y) / 2)
            mouseMove(area, q.x, q.y)
            mouseRelease(area, q.x, q.y)
            compare(area.text(), "two\n\nHeading")
        }

        function test_whatIsSelectedGoesToTheMiddleClick() {
            drag(at(4, 0), at(3, 4))
            compare(made.count, 1)
            compare(made.signalArguments[0][0], "Heading\n\nSome")
            // A click selects nothing: what was there stays.
            mouseClick(area, at(4, 2).x, at(4, 2).y)
            compare(made.count, 1)
        }

        function test_shiftAndAClickReachesFurther() {
            drag(at(4, 0), at(4, 4))
            const p = at(3, 4)
            mouseClick(area, p.x, p.y, Qt.LeftButton, Qt.ShiftModifier)
            compare(area.text(), "Heading\n\nSome")
        }

        function test_whatIsNotTextStillTakesItsClicks() {
            const tool = rowOf(1)
            const p = tool.mapToItem(area, 10, 10)
            mouseClick(area, p.x, p.y)
            compare(taps.count, 1)
        }

        function test_copiesWithTheKeys() {
            drag(at(4, 0), at(3, 4))
            keySequence(StandardKey.Copy)
            compare(copied.count, 1)
            compare(copied.signalArguments[0][0], "Heading\n\nSome")
        }

        function test_staysOnItsRowsAsNewOnesArrive() {
            drag(at(4, 0), at(3, 4))
            rows.insert(0, { kind: "text", text: "<p>New.</p>" })
            wait(50)
            compare(area.text(), "Heading\n\nSome")
            compare(rowOf(5).selectable.selectedText, "Heading")
            compare(rowOf(0).selectable.selectedText, "")
        }

        function test_endsWhenItsRowGoes() {
            drag(at(4, 0), at(3, 4))
            rows.remove(4)
            compare(area.text(), "")
        }

        function test_copiesATableACellALine() {
            rows.append({ kind: "text", text: "<table><tr><td>a</td><td>b</td></tr><tr><td>c</td><td>d</td></tr></table>" })
            area.anchorRow = 6
            area.anchorPos = 0
            area.focusRow = 6
            area.focusPos = area.end
            compare(area.text(), "a\nb\nc\nd")
        }

        function test_theWheelStillScrolls() {
            for (let n = 0; n < 30; n++)
                rows.append({ kind: "text", text: "<p>More.</p>" })
            wait(50)
            const bottom = list.contentY
            const p = at(3, 2)
            mouseWheel(area, p.x, p.y, 0, 120, Qt.NoButton, Qt.NoModifier, 0)
            tryVerify(() => list.contentY < bottom - 10)
        }

        function test_copiesRowsOutOfView() {
            // Rows that have no delegate are read from the model.
            area.anchorRow = 4
            area.anchorPos = 0
            area.focusRow = 0
            area.focusPos = 3
            compare(area.text(), "Heading\n\nSome words here.\n\nlet a = 1;\nlet b = 2;\n\nThe")
        }
    }
}
