package org.kapelle.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.kapelle.android.model.CallHead
import org.kapelle.android.model.Part
import org.kapelle.android.model.StepState
import org.kapelle.android.model.LINE_CHARS
import org.kapelle.android.model.PIECE_CHARS
import org.kapelle.android.model.cutFields
import org.kapelle.android.model.cutText
import org.kapelle.android.model.headOf
import org.kapelle.android.model.jsonOf
import org.kapelle.android.model.partsIn
import org.kapelle.android.model.piecesOf
import org.kapelle.android.model.shownOf
import org.kapelle.android.protocol.ItemBody

/** A tool call as the Rust works it out, read here: what each becomes is tested there. */
class CallTest {
    private fun call(tool: String, title: String, input: String, output: String = "") = ItemBody.ToolCall(tool, title, input, output)

    @Test
    fun a_command_is_its_text_under_what_it_is_for() {
        val shown = shownOf(call("command", "a", """{"command":"echo żółw 🐢\nb","description":"Do it","timeout":600000}""", "done"))!!
        assertEquals(listOf(Part.Line("Do it", listOf("timeout 10 min")), Part.Code("echo żółw 🐢\nb", "sh")), shown.input)
        assertEquals(listOf(Part.Text("Output", "done")), shown.output)
        assertTrue(shown.inputJson && !shown.outputJson)
    }

    @Test
    fun a_json_reply_is_labelled() {
        val shown = shownOf(call("other", "mcp__atlassian__getJiraIssue", """{"issueIdOrKey":"A-1"}""", """{"data":{"key":"A-1","fields":{"summary":"x\ny","assignee":null}}}"""))!!
        val fields = (shown.output.single() as Part.Fields).fields
        assertEquals(listOf("Key" to "plain", "Fields" to "group", "Assignee" to "none", "Summary" to "block"), fields.map { it.label to it.value.kind })
        assertEquals(listOf(0, 0, 1, 1), fields.map { it.depth })
        assertTrue(shown.outputJson)
    }

    @Test
    fun links_steps_and_edits_are_read() {
        val web = shownOf(call("web", "cats", """{"query":"cats"}""", """Links: [{"title":"Cats","url":"https://www.cats.org/a"}]"""))!!
        assertEquals("cats.org", (web.output.single() as Part.Links).links.single().site)
        val plan = shownOf(call("other", "update_steps", """{"steps":[{"title":"A","status":"done"},{"title":"B","status":"in_progress"}]}"""))!!
        assertEquals(listOf(StepState.Done, StepState.Now), (plan.input.single() as Part.Steps).steps.map { it.state })
        val edit = shownOf(call("fileChange", "a", """{"file_path":"a","old_string":"x","new_string":"y"}""", "{}"))!!
        assertEquals(listOf(Part.Diff("Change", "-x\n+y")) to emptyList<Part>(), edit.input to edit.output)
    }

    @Test
    fun a_part_this_app_doesnt_know_leaves_the_call_as_it_is() {
        assertNull(partsIn("""{"input":[{"part":"hologram"}],"output":[],"inputJson":true,"outputJson":false}"""))
        assertNull(partsIn("not json"))
        assertNull(shownOf(call("a kind from later", "x", "{}")))
    }

    @Test
    fun a_row_is_titled_as_on_the_desktop() {
        assertEquals(CallHead("fileRead", "/a/b.rs", null, null), headOf(call("other", "Run mcp_kapelle_be5802e6_Read", """{"file_path":"/a/b.rs"}""")))
        assertEquals("Atlassian · Get Jira issue", headOf(call("other", "mcp__atlassian__getJiraIssue", "{}")).title)
        val edits = """{"Path":"/a","Edits":[{"Target":"a","Replacement":"b"},{"Target":"c","Replacement":""}]}"""
        assertEquals(CallHead("fileChange", "/a", 1, 2), headOf(call("fileChange", "File ../a", edits)))
        assertEquals(CallHead("fileChange", "/a", null, null), headOf(call("fileChange", "/a", edits).copy(status = "failed")))
        assertEquals(CallHead("fileChange", "/a", 7, 8), headOf(call("fileChange", "/a", edits).copy(added = 7, removed = 8)))
        assertEquals("ls", headOf(call("command", "ls", "{}")).title)
        assertEquals("command", headOf(call("command", "", "{}")).title)
    }

    @Test
    fun what_is_copied_is_what_was_sent() {
        val body = call("command", "ls", """{"command":"ls"}""", "a\nb")
        assertEquals("{\n    \"input\": {\n        \"command\": \"ls\"\n    },\n    \"output\": \"a\\nb\"\n}", jsonOf(body))
        assertEquals("{\n    \"output\": [\n        1\n    ]\n}", jsonOf(call("other", "x", "", "[1]")))
    }

    @Test
    fun many_fields_are_cut_as_lines_are() {
        val many = (1..50).joinToString(",", "{", "}") { "\"k$it\":$it" }
        val fields = (shownOf(call("other", "x", "", many))!!.output.single() as Part.Fields).fields
        val (kept, hidden) = cutFields(fields, 40)
        assertEquals(40 to 10, kept.size to hidden)
        assertEquals(50 to 0, cutFields(fields, 500).let { it.first.size to it.second })
        // A long value counts as the lines it takes, and is cut within them.
        val long = (shownOf(call("other", "x", "", """{"a":1,"b":"${"y".repeat(50_000)}","c":{"d":2,"e":3}}"""))!!.output.single() as Part.Fields).fields
        val (first, more) = cutFields(long, 40)
        assertEquals(listOf("A", "B"), first.map { it.label })
        assertEquals(39 * LINE_CHARS, first[1].value.text.length)
        assertEquals(4, more)
    }

    @Test
    fun long_text_is_laid_out_in_pieces() {
        assertEquals(listOf(0..<5), piecesOf("a\nb\nc"))
        assertEquals(listOf(0..<0), piecesOf(""))
        // Between lines where it can be: the break itself is in neither piece.
        val lines = (1..100).joinToString("\n") { "x".repeat(99) }
        val pieces = piecesOf(lines)
        assertEquals(lines, pieces.joinToString("\n") { lines.substring(it) })
        assertTrue(pieces.size > 1 && pieces.all { it.count() <= PIECE_CHARS })
        // An endless line where it must, never through the middle of a letter.
        val line = "🐢".repeat(5_000)
        val cut = piecesOf("a$line")
        assertEquals("a$line", cut.joinToString("") { "a$line".substring(it) })
        assertTrue(cut.all { it.count() <= PIECE_CHARS && !"a$line"[it.last].isHighSurrogate() })
    }

    @Test
    fun text_is_cut_by_its_lines_and_by_its_length() {
        assertEquals("a\nb" to 0, cutText("a\nb\n", 40))
        assertEquals((1..40).joinToString("\n") to 10, cutText((1..50).joinToString("\n"), 40))
        // One endless line: no more of it than so many lines' worth, and the rest is a line still to show.
        assertEquals("z".repeat(40 * LINE_CHARS) to 1, cutText("z".repeat(256_000), 40))
        assertEquals("z".repeat(256_000) to 0, cutText("z".repeat(256_000), 10_000))
        // Never through the middle of a letter.
        val (cut, _) = cutText("z".repeat(40 * LINE_CHARS - 1) + "🐢🐢", 40)
        assertEquals(40 * LINE_CHARS - 1, cut.length)
    }
}
