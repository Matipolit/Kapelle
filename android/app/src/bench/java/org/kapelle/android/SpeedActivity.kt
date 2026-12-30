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
import org.kapelle.android.protocol.ItemBody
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
        val small = "x".repeat(100)
        time("a bare call, 100 bytes") { Native.echo(small)!![0] }
        time("a bare call, 4 KB") { Native.echo(block)!![0] }
        time("a bare call, 200 KB") { Native.echo(file)!![0] }
        Log.i(TAG, "done|$sink|0")
    }

    private companion object {
        const val ROUNDS = 300
        const val TAG = "KapelleSpeed"
    }
}
