package org.kapelle.android

import org.junit.Assert.assertEquals
import org.junit.Test
import org.kapelle.android.ui.MdBlock
import org.kapelle.android.ui.parseMarkdown
import org.kapelle.android.ui.tableText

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
    fun a_table_is_aligned() {
        assertEquals("a  b\n─  ──\n1  22", tableText(listOf(listOf("a", "b"), listOf("1", "22"))))
    }
}
