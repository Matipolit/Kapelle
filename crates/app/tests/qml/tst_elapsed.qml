// Run with tools/qml-tests.sh.
import QtQuick
import QtTest
import "../../src/qml"

Item {
    width: 100
    height: 100

    // Its duration shown.
    Elapsed {
        id: shown

        active: true
    }

    // How long ago, shown: "just now" for the whole first minute.
    Elapsed {
        id: ago

        showsAgo: true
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
            // Shown as how long ago, nothing changes before the minute.
            compare(ago.nextChange(1000), 59000)
            compare(ago.nextChange(59000), 1000)
            compare(ago.nextChange(870000), 30000)
            compare(ago.nextChange(-5000), 65000)
        }

        // The text changes when it should, by a single shot set for then.
        function test_followsTheClockWhileShown() {
            shown.since = Date.now() - 58700
            compare(shown.duration, "58 s")
            verify(shown.timer.running)
            verify(!shown.timer.repeat)
            verify(shown.timer.interval <= 300)
            // A second on, the next second.
            tryCompare(shown, "duration", "59 s", 2000)
            verify(shown.timer.interval > 900 && shown.timer.interval <= 1000)
            tryCompare(shown, "duration", "1 min", 2000)
            // Then not again for nearly a minute.
            verify(shown.timer.interval > 55000)
            verify(!hidden.timer.running)
        }

        // Shown as how long ago: one shot, at the minute, not one a second.
        function test_agoWaitsForTheMinute() {
            ago.since = Date.now() - 1000
            compare(ago.ago, "just now")
            verify(ago.timer.running)
            verify(!ago.timer.repeat)
            verify(ago.timer.interval > 58000 && ago.timer.interval <= 59000)
            ago.since = Date.now() - 59700
            compare(ago.ago, "just now")
            verify(ago.timer.interval <= 300)
            tryCompare(ago, "ago", "1 min ago", 2000)
            verify(ago.timer.interval > 55000)
        }
    }
}
