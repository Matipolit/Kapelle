// Run with tools/qml-tests.sh.
import QtQuick
import QtTest
import "../../src/qml"

Item {
    width: 100
    height: 100

    // A minute nearly gone.
    Elapsed {
        id: shown

        active: true
    }

    // Not shown: nothing is kept up to date.
    Elapsed {
        id: hidden

        since: Date.now()
    }

    TestCase {
        name: "Elapsed"

        function test_describe() {
            compare(shown.describe(0), { duration: "0 s", ago: "just now" })
            compare(shown.describe(59999), { duration: "59 s", ago: "just now" })
            compare(shown.describe(840000), { duration: "14 min", ago: "14 min ago" })
            compare(shown.describe(11520000).duration, "3 h 12 min")
            // Clocks that disagree.
            compare(shown.describe(-5000).duration, "0 s")
        }

        function test_nextChange() {
            compare(shown.nextChange(59000), 1000)
            compare(shown.nextChange(870000), 30000)
        }

        // The text changes when it should, by a single shot set for then.
        function test_followsTheClockWhileShown() {
            shown.since = Date.now() - 59700
            compare(shown.duration, "59 s")
            compare(shown.ago, "just now")
            verify(shown.timer.running)
            verify(!shown.timer.repeat)
            verify(shown.timer.interval <= 300)
            tryCompare(shown, "ago", "1 min ago", 2000)
            compare(shown.duration, "1 min")
            // Then not again for nearly a minute.
            verify(shown.timer.interval > 55000)
            verify(!hidden.timer.running)
        }
    }
}
