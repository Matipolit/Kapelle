package org.kapelle.android

import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.kapelle.android.model.MdBlock
import org.kapelle.android.model.Rich
import org.kapelle.android.model.RichSpan
import org.kapelle.android.model.RichStyle
import org.kapelle.android.model.markdownBlocks
import org.kapelle.android.ui.styled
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

            ![the plot](out/plot.png)
        """.trimIndent()
        assertEquals(
            listOf(
                MdBlock.Heading(1, Rich("Plan")),
                MdBlock.Paragraph(Rich("Some bold text that goes on.", listOf(RichSpan(5, 9, RichStyle.Bold)))),
                MdBlock.Item("•", Rich("one more of one")),
                MdBlock.Item("•", Rich("two")),
                MdBlock.Item("1.", Rich("nested"), depth = 1),
                MdBlock.Code("rust", "fn main() {}"),
                MdBlock.Paragraph(Rich("quoted"), quoted = true),
                MdBlock.Rule(),
                MdBlock.Table(listOf(listOf(Rich("a"), Rich("b")), listOf(Rich("1"), Rich("22")))),
                MdBlock.Image("the plot", "out/plot.png"),
            ),
            markdownBlocks(source),
        )
    }

    @Test
    fun words_are_styled_where_they_stand() {
        val source = "🐢 **a _b_** ~~c~~ `d` [web](https://a.org) [plan](a/b.md) `src/ui.rs:42`"
        val opened = mutableListOf<String>()
        val text = styled((markdownBlocks(source).single() as MdBlock.Paragraph).text, Color.Black, Color.Red, opened::add)
        assertEquals("🐢 a b c  d  web plan  src/ui.rs:42 ", text.text)
        fun words(test: (SpanStyle) -> Boolean) = text.spanStyles.filter { test(it.item) }.map { text.text.substring(it.start, it.end) }
        assertEquals(listOf("a b"), words { it.fontWeight == FontWeight.SemiBold })
        assertEquals(listOf("b"), words { it.fontStyle == FontStyle.Italic })
        assertEquals(listOf("c"), words { it.textDecoration == TextDecoration.LineThrough })
        assertEquals(listOf(" d ", " src/ui.rs:42 "), words { it.fontFamily == FontFamily.Monospace })
        val links = text.getLinkAnnotations(0, text.length)
        assertEquals(listOf("web", "plan", " src/ui.rs:42 "), links.map { text.text.substring(it.start, it.end) })
        assertEquals("https://a.org", (links[0].item as LinkAnnotation.Url).url)
        for (link in links.drop(1)) (link.item as LinkAnnotation.Clickable).let { it.linkInteractionListener!!.onClick(it) }
        assertEquals(listOf("a/b.md", "src/ui.rs:42"), opened)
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
