// Run with tools/qml-tests.sh.
import QtQuick
import QtTest
import "../../src/qml"

Item {
    width: 600
    height: 100

    SubagentBar {
        id: bar
    }

    SignalSpy {
        id: back

        target: bar
        signalName: "backRequested"
    }

    TestCase {
        name: "SubagentBar"
        when: windowShown

        function init() {
            bar.of = ""
            bar.agent = ""
            back.clear()
        }

        // A thread's own view has no way back.
        function test_only_in_a_subagents_view() {
            verify(!bar.visible)
            bar.of = "Plan the beds"
            bar.agent = "Codex"
            verify(bar.visible)
            compare(bar.backButton.text, "Plan the beds")
            compare(bar.whose.text, "Subagent · Codex")
            bar.of = ""
            verify(!bar.visible)
        }

        function test_back() {
            bar.of = "Plan the beds"
            bar.agent = "Claude"
            mouseClick(bar.backButton)
            compare(back.count, 1)
        }
    }
}
