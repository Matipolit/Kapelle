// Run with tools/qml-tests.sh.
import QtQuick
import QtTest
import "../../src/qml/rows"

Item {
    width: 100
    height: 100

    StateMark {
        id: mark
    }

    TestCase {
        name: "StateMark"
        when: windowShown

        // A subagent's row and the strip show its state so.
        function test_each_state() {
            const shown = {
                "running": [true, ""],
                "needs the user": [false, "dialog-question"],
                "done": [false, "checkmark"],
                "failed": [false, "dialog-error"],
                "stopped": [false, "media-playback-stop"]
            }
            for (const status in shown) {
                mark.status = status
                compare(mark.spinner.visible, shown[status][0], status)
                compare(mark.icon.visible, !shown[status][0], status)
                if (!shown[status][0])
                    compare(mark.icon.source, shown[status][1], status)
            }
        }

        // Waiting for the user: no spinner, a question mark.
        function test_waiting_is_no_spinner() {
            mark.status = "needs the user"
            verify(mark.waiting)
            verify(!mark.spinner.running)
        }
    }
}
