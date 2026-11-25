// Run with tools/qml-tests.sh.
import QtQuick
import QtTest
import org.kde.kirigami as Kirigami
import "../../src/qml"

Item {
    width: 600
    height: 600

    ListView {
        id: list

        anchors.fill: parent
        model: 100000
        delegate: Rectangle {
            width: ListView.view.width
            height: 40
            color: index % 2 ? "#ddd" : "#bbb"
        }
        boundsBehavior: Flickable.StopAtBounds

        WheelScroller {
            id: scroller
            target: list
        }
    }

    // A wide page, like the reader's source of long lines.
    Flickable {
        id: wide

        x: 0
        y: 0
        width: 200
        height: 200
        z: 1
        contentWidth: 3000
        contentHeight: 3000
        boundsBehavior: Flickable.StopAtBounds

        WheelScroller {
            id: sideways
            target: wide
        }
    }

    // Laid out from the bottom up, as the chat is: it starts at the bottom.
    ListView {
        id: upward

        x: 400
        y: 0
        width: 200
        height: 200
        z: 1
        model: 1000
        verticalLayoutDirection: ListView.BottomToTop
        delegate: Rectangle {
            width: ListView.view.width
            height: 40
        }
        boundsBehavior: Flickable.StopAtBounds

        WheelScroller {
            target: upward
        }
    }

    TestCase {
        name: "WheelScroller"
        when: windowShown

        function test_scrollsAListFromTheBottomUp() {
            wait(800)
            const bottom = upward.contentY
            // Down at the bottom: nowhere to go.
            mouseWheel(upward, 100, 100, 0, -120, Qt.NoButton, Qt.NoModifier, 0)
            wait(800)
            compare(upward.contentY, bottom)
            // Up, by notches and by a fast hi-res wheel.
            mouseWheel(upward, 100, 100, 0, 120, Qt.NoButton, Qt.NoModifier, 0)
            wait(800)
            compare(upward.contentY, bottom - 60)
            for (let i = 0; i < 40; ++i)
                mouseWheel(upward, 100, 100, 0, 15, Qt.NoButton, Qt.NoModifier, 4)
            const during = bottom - 60 - upward.contentY
            wait(800)
            verify(during >= 300 * 0.6, `moved ${during} of 300 while the wheel turned`)
            fuzzyCompare(upward.contentY, bottom - 360, 2)
        }

        // Sideways too: a tilting wheel, or Alt with the wheel, as Kirigami.
        function test_scrollsSideways() {
            wait(800)
            const step = sideways.horizontalStepSize
            mouseWheel(wide, 100, 100, -120, 0, Qt.NoButton, Qt.NoModifier, 0)
            wait(800)
            compare(wide.contentX, step)
            compare(wide.contentY, 0)
            mouseWheel(wide, 100, 100, 0, -120, Qt.NoButton, Qt.AltModifier, 0)
            wait(800)
            compare(wide.contentX, 2 * step)
            compare(wide.contentY, 0)
        }

        // Turns the wheel down by `count` steps of `delta` (120 is one notch),
        // `gap` ms apart, and gives how far the view had gone when the last
        // step came and once it has settled.
        function turn(count, delta, gap) {
            wait(800)
            const start = list.contentY
            for (let i = 0; i < count; ++i)
                mouseWheel(list, 300, 300, 0, -delta, Qt.NoButton, Qt.NoModifier, gap)
            const during = list.contentY - start
            wait(800)
            return { during: during, settled: list.contentY - start }
        }

        function test_keepsUpWithTheWheel_data() {
            return [
                { tag: "slow hi-res", count: 40, delta: 15, gap: 30 },
                { tag: "hi-res, one per frame", count: 40, delta: 15, gap: 16 },
                { tag: "fast hi-res", count: 40, delta: 15, gap: 8 },
                { tag: "faster hi-res", count: 80, delta: 15, gap: 4 },
                { tag: "fastest hi-res", count: 160, delta: 15, gap: 2 },
                { tag: "notches", count: 10, delta: 120, gap: 50 },
            ]
        }

        // A high-resolution wheel turned fast sends a step every few
        // milliseconds; the view moves all the while, not once it slows.
        function test_keepsUpWithTheWheel(data) {
            const expected = data.count * data.delta / 120 * scroller.verticalStepSize
            const moved = turn(data.count, data.delta, data.gap)
            verify(moved.during >= expected * 0.6, `moved ${moved.during} of ${expected} while the wheel turned`)
            fuzzyCompare(moved.settled, expected, 2)
        }

        function test_stopsAtTheEnds() {
            list.positionViewAtEnd()
            const end = list.contentY
            turn(10, 120, 20)
            compare(list.contentY, end)
            list.positionViewAtBeginning()
            const top = list.contentY
            wait(100)
            for (let i = 0; i < 10; ++i)
                mouseWheel(list, 300, 300, 0, 120, Qt.NoButton, Qt.NoModifier, 20)
            wait(800)
            compare(list.contentY, top)
        }

        // Something else moving the view (the chat following its end, a
        // reader jumping to a line) wins over a scroll still under way.
        function test_givesWayToOtherMoves() {
            wait(800)
            const start = list.contentY
            mouseWheel(list, 300, 300, 0, -120 * 5, Qt.NoButton, Qt.NoModifier, 0)
            wait(20)
            list.contentY = start + 5000
            wait(800)
            compare(list.contentY, start + 5000)
        }
    }
}
