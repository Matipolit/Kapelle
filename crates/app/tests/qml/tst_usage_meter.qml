// Run with tools/qml-tests.sh.
import QtQuick
import QtQuick.Controls as QQC2
import QtTest
import "../../src/qml"

Item {
    id: window

    width: 300
    height: 400

    readonly property var reading: ({
        limits: [
            { kind: "session", label: "Claude · 5-hour", percent: 26, resetsAt: null },
            { kind: "weekly_all", label: "Claude · weekly", percent: 8, resetsAt: null }
        ],
        codex: [],
        antigravity: [
            { kind: "antigravity", label: "Antigravity · Gemini 5-hour", percent: 0, resetsAt: null },
            { kind: "antigravity", label: "Antigravity · Gemini weekly", percent: 68, resetsAt: null },
            { kind: "antigravity", label: "Antigravity · Claude/GPT weekly", percent: 93, resetsAt: null }
        ],
        fetchedAt: Date.now() / 1000,
        error: null
    })

    UsageMeter {
        id: meter

        width: parent.width
        usage: window.reading
    }

    SignalSpy {
        id: fold

        target: meter
        signalName: "foldRequested"
    }

    // Every label shown under `item`, in order.
    function labels(item, found) {
        for (const child of item.children) {
            if (!child.visible)
                continue
            if (child instanceof QQC2.Label)
                found.push(child.text)
            labels(child, found)
        }
        return found
    }

    // The provider's line: the button whose name says whose limits it folds.
    function heading(item, title) {
        for (const child of item.children) {
            if (child instanceof QQC2.AbstractButton && child.Accessible.name.includes(title))
                return child
            const found = heading(child, title)
            if (found)
                return found
        }
        return null
    }

    TestCase {
        name: "UsageMeter"
        when: windowShown

        function init() {
            meter.folded = []
            fold.clear()
            // Each test starts from the meter laid out unfolded, not from the last test's height.
            verify(waitForPolish(meter.Window.window))
        }

        function test_names_say_the_window_the_same_way() {
            compare(meter.shortName("Codex · 5-hour"), "5h")
            compare(meter.shortName("Codex · weekly"), "Week")
            compare(meter.shortName("Antigravity · Gemini 5-hour"), "Gemini 5h")
            compare(meter.shortName("Antigravity · Gemini weekly"), "Gemini week")
            compare(meter.shortName("Antigravity · Claude/GPT 5-hour"), "Others 5h")
            compare(meter.shortName("Antigravity · Claude/GPT weekly"), "Others week")
            verify(meter.nameWidth > 0)
        }

        function test_a_providers_line_asks_to_fold_it_and_to_open_it() {
            mouseClick(window.heading(meter, "Antigravity"))
            compare(fold.count, 1)
            compare(fold.signalArguments[0][0], "antigravity")
            compare(fold.signalArguments[0][1], true)
            meter.folded = ["antigravity"]
            mouseClick(window.heading(meter, "Antigravity"))
            compare(fold.count, 2)
            compare(fold.signalArguments[1][1], false)
        }

        function test_folded_it_is_one_line_with_its_fullest_limit() {
            verify(window.labels(meter, []).includes("Gemini week"))
            const open = meter.height
            meter.folded = ["antigravity"]
            waitForRendering(meter)
            const shown = window.labels(meter, [])
            verify(!shown.includes("Gemini week"), shown.join(", "))
            verify(shown.includes("Antigravity"))
            verify(shown.includes("93%"), shown.join(", "))
            // Claude's limits are still there.
            verify(shown.includes("Week"))
            verify(meter.height < open)
        }
    }
}
