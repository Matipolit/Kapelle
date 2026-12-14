// Run with tools/qml-tests.sh.
import QtQuick
import QtTest
import "../../src/qml"

Item {
    width: 600
    height: 200

    MachineAway {
        id: away

        width: parent.width
        machine: "PC"
        shown: true
    }

    SignalSpy {
        id: reconnect

        target: away
        signalName: "reconnectRequested"
    }

    TestCase {
        name: "MachineAway"
        when: windowShown

        function init() {
            away.problem = ""
            away.unknown = false
            away.since = Date.now() - 14 * 60000 - 30000
            away.jobs = 0
        }

        function test_disconnected() {
            compare(away.text, "PC disconnected 14 min ago")
            away.jobs = 1
            compare(away.text, "PC disconnected 14 min ago · 1 job running there")
            away.jobs = 2
            compare(away.text, "PC disconnected 14 min ago · 2 jobs running there")
            away.since = Date.now() - 2000
            compare(away.text, "PC disconnected just now · 2 jobs running there")
        }

        // The refusal says it all; nothing counts the time then.
        function test_refused() {
            away.jobs = 2
            away.problem = "PC answers as another computer."
            compare(away.text, "PC answers as another computer.")
            verify(!away.gone.active)
            away.problem = ""
            verify(away.gone.active)
        }

        function test_reconnect() {
            compare(away.actions[0].text, "Reconnect")
            verify(away.actions[0].visible)
            away.actions[0].trigger()
            compare(reconnect.count, 1)
        }

        // A machine not in the settings: nothing to reconnect to.
        function test_unknown() {
            away.problem = "This project's machine isn't in Kapelle's settings any more."
            away.unknown = true
            compare(away.text, "This project's machine isn't in Kapelle's settings any more.")
            verify(!away.actions[0].visible)
        }
    }
}
