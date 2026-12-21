package org.kapelle.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.kapelle.android.ui.MdBlock
import org.kapelle.android.ui.parseMarkdown
import org.kapelle.android.ui.tableColumns

class MarkdownTest {
    @Test
    fun blocks_are_found() {
        val source = """
            # Plan
            Some **bold** text
            that goes on.

            - one
              more of one
            - two
              1. nested

            ```rust
            fn main() {}
            ```
            > quoted
            ---
            | a | b |
            |---|---|
            | 1 | 22 |
        """.trimIndent()
        assertEquals(
            listOf(
                MdBlock.Heading(1, "Plan"),
                MdBlock.Paragraph("Some **bold** text that goes on."),
                MdBlock.ListItem(0, "•", "one more of one"),
                MdBlock.ListItem(0, "•", "two"),
                MdBlock.ListItem(1, "1.", "nested"),
                MdBlock.Code("rust", "fn main() {}"),
                MdBlock.Quote("quoted"),
                MdBlock.Rule,
                MdBlock.Table(listOf(listOf("a", "b"), listOf("1", "22"))),
            ),
            parseMarkdown(source),
        )
    }

    @Test
    fun a_fence_still_open_shows_what_came() {
        assertEquals(listOf(MdBlock.Paragraph("Look:"), MdBlock.Code("", "partial")), parseMarkdown("Look:\n```\npartial"))
    }

    @Test
    fun a_table_that_fits_keeps_its_cells_on_one_line() {
        assertEquals(listOf(40f, 100f), tableColumns(listOf(20f, 30f), listOf(40f, 100f), 300f, 80f))
    }

    @Test
    fun a_table_too_wide_shares_what_is_left_by_what_each_column_wants() {
        // The short column stays whole; the long one gets the rest.
        assertEquals(listOf(60f, 240f), tableColumns(listOf(20f, 80f), listOf(60f, 980f), 300f, 80f))
        // 100 left past the least: the first wants 100 more, the second 300.
        assertEquals(listOf(105f, 195f), tableColumns(listOf(20f, 120f), listOf(180f, 420f), 300f, 80f))
    }

    @Test
    fun a_table_is_shown_a_row_at_a_time_when_its_columns_cant_share_the_width() {
        // A word wider than the screen.
        assertNull(tableColumns(listOf(200f, 150f), listOf(400f, 400f), 300f, 80f))
        // Many columns that would wrap.
        assertNull(tableColumns(List(4) { 30f }, List(4) { 200f }, 300f, 80f))
        // A wrapping column squeezed too narrow.
        assertNull(tableColumns(listOf(20f, 20f), listOf(500f, 500f), 120f, 80f))
    }
}
