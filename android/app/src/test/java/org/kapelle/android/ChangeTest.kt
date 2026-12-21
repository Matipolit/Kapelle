package org.kapelle.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.kapelle.android.model.Change
import org.kapelle.android.model.DiffLine
import org.kapelle.android.model.changeOf
import org.kapelle.android.model.diffKinds
import org.kapelle.android.model.diffLines

/** As the desktop's `window::change` tests: the two must agree. */
class ChangeTest {
    @Test
    fun an_edit_keeps_its_unchanged_lines_as_context() {
        assertEquals(" a\n-b\n+B\n c\n d\n+e", diffLines("a\nb\nc\nd", "a\nB\nc\nd\ne"))
    }

    @Test
    fun removed_lines_come_before_added_ones() {
        assertEquals("-x\n-y\n+p\n+q", diffLines("x\ny", "p\nq"))
    }

    @Test
    fun deleting_and_inserting_have_no_context_line() {
        assertEquals("-gone\n-also gone", diffLines("gone\nalso gone\n", ""))
        assertEquals("+new", diffLines("", "new\n"))
    }

    @Test
    fun past_the_size_limit_the_middle_is_removed_then_added() {
        val old = (0 until 3000).joinToString("") { "o$it\n" }
        val new = (0 until 3000).joinToString("") { "n$it\n" }
        val out = diffLines("top\n${old}end", "top\n${new}end")
        assertTrue(out.startsWith(" top\n-o0\n"))
        assertTrue(out.contains("\n-o2999\n+n0\n"))
        assertTrue(out.endsWith("+n2999\n end"))
    }

    @Test
    fun the_tools_inputs_are_read_by_their_keys() {
        assertEquals(Change(" a\n-b\n+c", false), changeOf("""{"file_path": "a.rs", "old_string": "a\nb", "new_string": "a\nc", "replace_all": false}"""))
        assertTrue(changeOf("""{"file_path": "a.rs", "old_string": "a", "new_string": "b", "replace_all": true}""")!!.every)
        assertEquals("+one\n+two", changeOf("""{"file_path": "a.rs", "content": "one\ntwo\n"}""")!!.diff)
        assertEquals("+x = 1", changeOf("""{"notebook_path": "n.ipynb", "new_source": "x = 1"}""")!!.diff)
        assertNull(changeOf("""{"notebook_path": "n.ipynb", "edit_mode": "delete", "cell_id": "3"}"""))
        assertNull(changeOf("""{"file_path": "a.rs"}"""))
        assertNull(changeOf("{\n  \"content\": \"cut off\n… (truncated)"))
    }

    @Test
    fun a_removed_comment_is_a_change_not_a_header() {
        // `-- ` taken out and put in, as SQL's and Lua's comments are.
        assertEquals(listOf(DiffLine.Kept, DiffLine.Removed, DiffLine.Added), diffKinds(" select 1;\n--- old note\n+-- new note"))
        assertEquals(listOf(DiffLine.Added), diffKinds("+++ x"))
    }

    @Test
    fun a_unified_diffs_headers_are_not_changes() {
        val diff = "diff --git a/x b/x\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n-a\n--- b\n+c\n end"
        assertEquals(
            listOf(DiffLine.File, DiffLine.File, DiffLine.File, DiffLine.Hunk, DiffLine.Removed, DiffLine.Removed, DiffLine.Added, DiffLine.Kept),
            diffKinds(diff),
        )
    }
}
