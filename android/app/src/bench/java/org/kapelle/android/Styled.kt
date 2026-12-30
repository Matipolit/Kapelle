package org.kapelle.android

import androidx.compose.ui.graphics.Color
import org.kapelle.android.model.MdBlock
import org.kapelle.android.model.Rich
import org.kapelle.android.model.markdownBlocks
import org.kapelle.android.ui.styled

/** `reply` read, and its words styled, as the chat does it; how many letters came of it. */
fun styled(reply: String): Int {
    fun inline(rich: Rich) = styled(rich, Color.Black, Color.Red) {}.length
    return markdownBlocks(reply).sumOf { block ->
        when (block) {
            is MdBlock.Heading -> inline(block.text)
            is MdBlock.Paragraph -> inline(block.text)
            is MdBlock.Item -> inline(block.text)
            is MdBlock.Table -> block.rows.sumOf { row -> row.sumOf(::inline) }
            is MdBlock.Code -> block.text.length
            else -> 0
        }
    }
}
