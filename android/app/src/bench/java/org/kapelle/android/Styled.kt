package org.kapelle.android

import androidx.compose.ui.graphics.Color
import org.kapelle.android.ui.MdBlock
import org.kapelle.android.ui.inlineMarkdown
import org.kapelle.android.ui.parseMarkdown

/** `reply` read, and its words styled, as the chat does it; how many letters came of it. */
fun styled(reply: String): Int {
    fun inline(text: String) = inlineMarkdown(text, Color.Black, Color.Red) {}.length
    return parseMarkdown(reply).sumOf { block ->
        when (block) {
            is MdBlock.Heading -> inline(block.text)
            is MdBlock.Paragraph -> inline(block.text)
            is MdBlock.ListItem -> inline(block.text)
            is MdBlock.Quote -> inline(block.text)
            is MdBlock.Table -> block.rows.sumOf { row -> row.sumOf(::inline) }
            is MdBlock.Code -> block.text.length
            else -> 0
        }
    }
}
