// Run with tools/qml-tests.sh.
import QtQuick
import QtQuick.Controls as QQC2
import QtTest
import "../../src/qml"

Item {
    width: 700
    height: 400

    PcJobs {
        id: strip

        width: parent.width
        machine: "PC"
    }

    SignalSpy {
        id: watched

        target: strip
        signalName: "watchRequested"
    }

    SignalSpy {
        id: shownThere

        target: strip
        signalName: "showMeRequested"
    }

    SignalSpy {
        id: stopped

        target: strip
        signalName: "stopRequested"
    }

    TestCase {
        name: "PcJobs"
        when: windowShown

        readonly property real started: Date.now() - (2 * 60 + 3) * 60000 - 30000

        function init() {
            strip.away = false
            strip.since = 0
            strip.outputs = {}
            strip.jobs = [
                { id: "j-train", label: "train", command: "python train.py --epochs 40", startedAt: started },
                { id: "j-eval", label: "eval", command: "python eval.py", startedAt: Date.now() - 14 * 60000 - 30000 },
            ]
            strip.showMeMissing = ""
            watched.clear()
            shownThere.clear()
            stopped.clear()
        }

        function test_a_line_each() {
            verify(strip.visible)
            compare(strip.rows.count, 2)
            compare(strip.rows.itemAt(0).ran, "2 h 3 min")
            compare(strip.rows.itemAt(1).ran, "14 min")
            strip.jobs = []
            verify(!strip.visible)
        }

        function test_show_and_hide_output() {
            const train = strip.rows.itemAt(0)
            compare(train.showButton.text, "Show output")
            verify(!train.outputView.visible)
            train.showButton.clicked()
            compare(watched.count, 1)
            compare(Array.from(watched.signalArguments[0]), ["j-train", true])
            strip.outputs = { "j-train": "epoch 1\nepoch 2\n" }
            compare(train.showButton.text, "Hide output")
            verify(train.outputView.visible)
            compare(train.outputText.text, "epoch 1\nepoch 2")
            compare(strip.rows.itemAt(1).showButton.text, "Show output")
            train.showButton.clicked()
            compare(Array.from(watched.signalArguments[1]), ["j-train", false])
        }

        function test_the_last_40_lines() {
            const lines = []
            for (let n = 1; n <= 50; n++)
                lines.push("line " + n)
            const shown = strip.lastLines(lines.join("\n") + "\n", 40)
            compare(shown.split("\n").length, 40)
            verify(shown.startsWith("line 11\n"))
            verify(shown.endsWith("line 50"))
            // A progress bar redrawn with carriage returns: its last state.
            compare(strip.lastLines("a\r\nepoch 1 10%\repoch 1 50%\repoch 1 90%\nb", 40), "a\nepoch 1 90%\nb")
        }

        // What comes is added to what is shown: the row stays, and so do
        // a selection and where it is scrolled to.
        function test_streaming_keeps_the_selection_and_the_scroll() {
            const lines = n => Array.from({ length: n }, (_, i) => "line " + (i + 1)).join("\n") + "\n"
            strip.outputs = { "j-train": lines(30) }
            const train = strip.rows.itemAt(0)
            const tail = train.outputView
            waitForRendering(tail)
            verify(tail.contentHeight > tail.height)
            tryVerify(() => tail.atYEnd)
            // Scrolled up a little, with a word picked.
            tail.contentY = tail.contentHeight - tail.height - 40
            tail.following = false
            const at = tail.contentY
            train.outputText.select(7, 13)
            compare(train.outputText.selectedText, "line 2")
            strip.outputs = { "j-train": lines(31) }
            compare(strip.rows.itemAt(0), train)
            verify(train.outputText.text.endsWith("line 30\nline 31"))
            compare(train.outputText.selectedText, "line 2")
            compare(tail.contentY, at)
            // Past 40 lines the first go; the same lines stay in view.
            const top = train.outputText.positionAt(0, tail.contentY)
            const shownAt = train.outputText.getText(top, top + 7)
            strip.outputs = { "j-train": lines(45) }
            verify(train.outputText.text.startsWith("line 6\n"))
            compare(train.outputText.getText(train.outputText.positionAt(0, tail.contentY), train.outputText.positionAt(0, tail.contentY) + 7), shownAt)
            // A line redrawn with a carriage return is redrawn in place.
            strip.outputs = { "j-train": lines(45) + "50%\r90%" }
            verify(train.outputText.text.endsWith("line 45\n90%"))
            compare(train.outputText.text.split("\n").length, 40)
        }

        // Another job starting or ending leaves the rows of the others as
        // they were.
        function test_other_jobs_coming_and_going_keep_a_row() {
            strip.outputs = { "j-eval": "loss 0.3\nloss 0.2\n" }
            const evalRow = strip.rows.itemAt(1)
            evalRow.outputText.select(0, 4)
            strip.jobs = [strip.jobs[1]]
            compare(strip.rows.count, 1)
            compare(strip.rows.itemAt(0), evalRow)
            compare(evalRow.outputText.selectedText, "loss")
            const started = { id: "j-new", label: "new", command: "make", startedAt: Date.now() }
            strip.jobs = [started, strip.jobs[0]]
            compare(strip.rows.count, 2)
            compare(strip.rows.itemAt(1), evalRow)
            compare(strip.rows.itemAt(0).label.text, "new")
            compare(evalRow.outputText.selectedText, "loss")
        }

        function test_stop_asks_first() {
            const train = strip.rows.itemAt(0)
            train.stopButton.clicked()
            compare(strip.stopping.title, "Stop job `train` on PC?")
            compare(strip.stopping.subtitle, "It is stopped there, and the agent is told.")
            const actions = strip.stopping.customFooterActions
            compare(actions[0].text, "Stop job")
            compare(actions[1].text, "Keep it running")
            actions[1].trigger()
            compare(stopped.count, 0)
            train.stopButton.clicked()
            actions[0].trigger()
            compare(stopped.count, 1)
            compare(stopped.signalArguments[0][0], "j-train")
        }

        // A job that ends takes its question along.
        function test_the_question_goes_with_its_job() {
            strip.rows.itemAt(0).stopButton.clicked()
            tryCompare(strip.stopping, "opened", true)
            strip.jobs = [strip.jobs[1]]
            tryCompare(strip.stopping, "visible", false)
            // Another job's end leaves it open.
            strip.rows.itemAt(0).stopButton.clicked()
            tryCompare(strip.stopping, "opened", true)
            compare(strip.stopping.job.label, "eval")
            strip.jobs = [{ id: "j-eval", label: "eval", command: "python eval.py", startedAt: Date.now() }]
            verify(strip.stopping.opened)
            strip.jobs = []
            tryCompare(strip.stopping, "visible", false)
        }

        // A long name is cut; the command, the time and the buttons stay.
        function test_a_long_label_is_cut() {
            strip.jobs = [{ id: "j-long", label: "a-very-long-label-".repeat(12), command: "python train.py", startedAt: Date.now() - 42000 }]
            const row = strip.rows.itemAt(0)
            waitForRendering(row)
            verify(row.label.truncated)
            verify(row.label.width <= strip.width / 4)
            const stop = row.stopButton
            verify(stop.mapToItem(strip, stop.width, 0).x <= strip.width)
        }

        // Disconnected: how long they had run then, and nothing to do.
        function test_while_the_machine_is_away() {
            // 25 s ago.
            strip.since = started + (2 * 60 + 3) * 60000 + 5000
            strip.away = true
            const train = strip.rows.itemAt(0)
            compare(train.ran, "2 h 3 min when PC disconnected")
            compare(strip.rows.itemAt(1).ran, "14 min when PC disconnected")
            verify(!train.showButton.enabled)
            verify(!train.showMeButton.enabled)
            verify(!train.stopButton.enabled)
            compare(train.showButton.parent.QQC2.ToolTip.text, "PC is disconnected")
            strip.away = false
            verify(train.showButton.enabled)
            compare(train.ran, "2 h 3 min")
        }

        function test_show_me_starts_the_job_again_here() {
            const eval_ = strip.rows.itemAt(1)
            compare(eval_.showMeButton.text, "Show me")
            verify(eval_.showMeButton.enabled)
            compare(eval_.showMeButton.QQC2.ToolTip.text, "Show me: start this command again on PC, with its window here")
            eval_.showMeButton.clicked()
            compare(shownThere.count, 1)
            compare(Array.from(shownThere.signalArguments[0]), ["j-eval"])
            // Without waypipe on either end it says what is missing, and can't be pressed.
            strip.showMeMissing = "waypipe isn't installed on PC"
            verify(!eval_.showMeButton.enabled)
            compare(eval_.showMeButton.QQC2.ToolTip.text, "Show me: waypipe isn't installed on PC")
        }
    }
}
