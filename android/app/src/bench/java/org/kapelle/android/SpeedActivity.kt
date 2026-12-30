package org.kapelle.android

import android.app.Activity
import android.os.Bundle
import android.util.Log
import org.kapelle.android.model.Native
import org.kapelle.android.model.changeOf
import org.kapelle.android.model.diffOf
import org.kapelle.android.model.headOf
import org.kapelle.android.model.highlight
import org.kapelle.android.model.shownOf
import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.ItemBody
import org.kapelle.android.transport.Sealed
import kotlin.concurrent.thread

/**
 * How long the app's text work takes on this phone, for `tools/perf/phone.py`: each piece run
 * [ROUNDS] times after as many to warm up, its median and 95th percentile logged in microseconds
 * as `KapelleSpeed: <piece>|<median>|<95th>`, then `done`.
 */
class SpeedActivity : Activity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        thread(priority = Thread.MAX_PRIORITY) { measure() }
    }

    private var sink = 0

    private fun time(piece: String, rounds: Int = ROUNDS, work: (Int) -> Int) {
        repeat(rounds) { sink += work(it) }
        val took = LongArray(rounds) {
            val from = System.nanoTime()
            sink += work(it)
            System.nanoTime() - from
        }
        took.sort()
        Log.i(TAG, "$piece|${took[rounds / 2] / 1000.0}|${took[rounds * 95 / 100] / 1000.0}")
    }

    private fun measure() {
        val line = "    pub fn render(&self, at: usize) -> Vec<ChatRow> { let x = \"a string\"; 42 } // zażółć\n"
        val block = line.repeat(4096 / line.length)
        val file = line.repeat(199_000 / line.length)
        val old = (1..20).joinToString("\\n") { "let line_$it = old($it);" }
        val new = (1..20).joinToString("\\n") { if (it % 2 == 0) "let line_$it = new($it);" else "let line_$it = old($it);" }
        val edit = """{"file_path":"/a/b.rs","old_string":"$old","new_string":"$new"}"""
        val diff = changeOf(edit)!!.diff
        // A digit of its own each round, so that nothing is remembered from the one before.
        time("colour 4 KB, a streamed block") { highlight("$block$it", "rust").size }
        time("colour a diff, its lines' kinds too") { diffOf("$diff\n $it", "rust").run { kinds.size + stretches.size } }
        time("colour a 200 KB file", 40) { highlight("$file$it", "rust").size }
        time("an edit as a diff") { changeOf(edit)!!.diff.length }
        val command = """{"command":"${"echo \\\"zażółć\\\" | grep -c ż\\n".repeat(100)}","description":"Count them","timeout":600000}"""
        time("open a command of 100 lines") { shownOf(ItemBody.ToolCall("command", "echo", command, "$it"))!!.input.size }
        val issues = (1..60).joinToString(",", "{\"data\":[", "]}") { """{"key":"A-$it","fields":{"summary":"Something to do, number $it","status":{"name":"To do"},"assignee":null,"labels":["one","two"]}}""" }
        time("open a JSON reply of ${issues.length / 1024} KB") { shownOf(ItemBody.ToolCall("other", "mcp__x__y", "{\"n\":$it}", issues))!!.output.size }
        time("a row's title") { headOf(ItemBody.ToolCall("other", "mcp__atlassian__getJiraIssue$it", "{}")).title.length }
        wire()
        markdown()
        val small = "x".repeat(100)
        time("a bare call, 100 bytes") { Native.echo(small)!![0] }
        time("a bare call, 4 KB") { Native.echo(block)!![0] }
        time("a bare call, 200 KB") { Native.echo(file)!![0] }
        Log.i(TAG, "done|$sink|0")
    }

    private val words = "The list asks for **one page at a time**, and a page above what shows is put in without keeping its place, as `src/view.rs:212` says; zażółć gęślą jaźń. "

    /** What comes from a host, from the sealed bytes to an event of the app's. Each round's is another, as the host would patch one sent again. */
    private fun wire() {
        val sealed = Sealed()
        fun id(n: Int) = "6f1c0f3e-0000-4000-8000-%012d".format(n)
        fun item(thread: Int, n: Int): String {
            val body = when (n % 3) {
                0 -> """{"kind":"userMessage","text":"${words.repeat(2)}"}"""
                1 -> """{"kind":"toolCall","tool":"command","title":"cargo test $n","input":"{\\\"command\\\":\\\"cargo test $n\\\"}","output":"${"test view::case_$n ... ok\\n".repeat(60)}","status":"done","added":null,"removed":null}"""
                else -> """{"kind":"assistantMessage","text":"${words.repeat(20)}","streaming":false}"""
            }
            return """{"id":"${id(thread * 1000 + n)}","thread":"${id(thread)}","parent":null,"createdAt":${1_790_000_000_000 + n},"updatedAt":${1_790_000_000_000 + n},"body":$body}"""
        }
        val opened = List(60) { t -> sealed.seal("""{"type":"threadOpened","thread":"${id(t + 1)}","items":[${(0 until 150).joinToString(",") { item(t + 1, it) }}],"queue":[],"earlier":true}""") }
        time("open a thread of 150 rows", 30, inTurn = opened) { (sealed.open(it) as Event.ThreadOpened).items.size }
        fun sidebar(round: Int): String {
            val threads = (0 until 200).joinToString(",") { t ->
                """{"id":"${id(900_000 + t)}","project":"${id(800_000 + t % 18)}","title":"Thread number $t","titleSource":"generated","provider":"claude","session":null,"model":{"provider":"claude","model":"opus","options":{"effort":"high"}},"permissionMode":"acceptEdits","createdAt":1790000000000,"lastActivityAt":${1_790_000_000_000 + if (t == 7) round else t},"settledAt":null,"unsettledAt":null,"state":"active","needsUser":false,"failed":false,"turnRunning":false,"jobsRunning":0}"""
            }
            val projects = (0 until 18).joinToString(",") { """{"id":"${id(800_000 + it)}","machine":"m","title":"project $it","path":"/p/$it","createdAt":1,"lastUsedAt":$it,"color":2,"scratch":false,"profile":null}""" }
            return """{"type":"sidebar","projects":[$projects],"threads":[$threads],"scratch":null,"here":"m"}"""
        }
        time("a thread's step in a list of 200", inTurn = List(600) { sealed.seal(sidebar(it)) }) { (sealed.open(it) as Event.Sidebar).threads.size }
        time("a streamed word", inTurn = List(600) { sealed.seal("""{"type":"textAppended","thread":"${id(1)}","item":"${id(1002)}","delta":"word $it "}""") }) { (sealed.open(it) as Event.TextAppended).delta.length }
    }

    /** A reply of 6 KB, read and styled, as at each of its pieces that comes. */
    private fun markdown() {
        val reply = "## What happens\n\n${words.repeat(4)}\n\n- one *thing*\n- another, [linked](https://example.com)\n  1. nested\n\n```rust\n${"let line = render(1);\n".repeat(20)}```\n\n| a | b |\n|---|---|\n| 1 | **2** |\n\n> ${words}\n\n".repeat(4)
        time("read and style a reply of ${reply.length / 1024} KB") { styled("$reply$it") }
    }

    /** Each of `inTurn` once, in order: the first half to warm up. */
    private fun time(piece: String, rounds: Int = ROUNDS, inTurn: List<ByteArray>, work: (ByteArray) -> Int) {
        var next = 0
        time(piece, rounds) { work(inTurn[next++]) }
    }

    private companion object {
        const val ROUNDS = 300
        const val TAG = "KapelleSpeed"
    }
}
