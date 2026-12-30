package org.kapelle.wear

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.em
import androidx.compose.ui.unit.sp
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.material3.Text
import org.kapelle.wearlink.LABEL
import org.kapelle.wearlink.MdBlock
import org.kapelle.wearlink.Piece
import org.kapelle.wearlink.Rich
import org.kapelle.wearlink.RichStyle

/** A small label over what follows it: `YOU`, `OUTPUT`. */
@Composable
fun Overline(words: String, color: Color, modifier: Modifier = Modifier) = Text(
    words.uppercase(),
    style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.SemiBold, letterSpacing = 0.8.sp, fontSize = 9.sp),
    color = color,
    modifier = modifier,
)

/** `rich` as Compose sets it. A link is one by its looks alone: the watch has nowhere to open it. */
fun styled(rich: Rich, codeBackground: Color, linkColor: Color): AnnotatedString = buildAnnotatedString {
    append(rich.text)
    for (span in rich.spans) {
        val style = when (span.style) {
            RichStyle.Bold -> SpanStyle(fontWeight = FontWeight.Bold)
            RichStyle.Italic -> SpanStyle(fontStyle = FontStyle.Italic)
            RichStyle.Struck -> SpanStyle(textDecoration = TextDecoration.LineThrough)
            RichStyle.Code -> SpanStyle(background = codeBackground)
            RichStyle.Web, RichStyle.File -> SpanStyle(color = linkColor)
        }
        addStyle(style, span.start, span.end)
        if (span.style == RichStyle.Code) {
            // The space at each end of it is there for its background, and as wide as a letter if set as code.
            val words = rich.text.substring(span.start, span.end)
            val start = span.start + if (words.startsWith(' ')) 1 else 0
            val end = span.end - if (words.endsWith(' ')) 1 else 0
            if (start < end) addStyle(SpanStyle(fontFamily = FontFamily.Monospace, fontSize = 0.9.em), start, end)
        }
    }
}

/** `code` with each line's indent kept with its first word: a long one would leave a row with nothing but the indent. */
private fun indented(code: String): String = Regex("(?m)^[+-]?[ \\t]+").replace(code) { it.value.replace("\t", "\u00a0\u00a0").replace(' ', '\u00a0') }

/** A line down the left side, as high as what it is beside. Drawn: a table in it can't say beforehand how high it will be. */
fun Modifier.line(color: Color, width: Dp): Modifier = drawBehind { drawRect(color, size = Size(width.toPx(), size.height)) }

/** The gap over a piece that begins something new. */
private val GAP = 6.dp

/** One piece of a message or a call, under `before`; `after` comes next. */
@Composable
fun PieceRow(piece: Piece, before: Piece?, after: Piece?, style: TextStyle, modifier: Modifier = Modifier) {
    val palette = WearPalette.colors
    val block = piece.block
    val gap = if (before == null || piece.goesOn) 0.dp else GAP
    val quoted = if (!block.quoted) Modifier.padding(top = gap) else {
        // One line along all that is quoted together.
        val inside = before?.block?.quoted == true
        Modifier.padding(top = if (inside) 0.dp else gap).line(palette.signal.copy(alpha = 0.7f), 2.dp).padding(start = 8.dp, top = if (inside) gap else 0.dp)
    }
    Box(modifier.fillMaxWidth().then(quoted).padding(start = (block.depth * 10).dp)) {
        val color = if (block.quoted) palette.textSecondary else palette.textPrimary
        val set = if (block.quoted) style.copy(fontStyle = FontStyle.Italic) else style
        @Composable
        fun inline(rich: Rich) = remember(rich, palette) { styled(rich, palette.hairline, palette.signal) }
        when (block) {
            is MdBlock.Heading -> if (block.level == LABEL) Overline(block.text.text, palette.textSecondary, Modifier.padding(top = 2.dp)) else Text(
                inline(block.text),
                style = (if (block.level <= 2) MaterialTheme.typography.titleMedium else MaterialTheme.typography.titleSmall).copy(fontWeight = FontWeight.Bold),
                color = color,
                modifier = Modifier.padding(top = 2.dp),
            )
            is MdBlock.Paragraph -> Text(inline(block.text), style = set, color = color)
            is MdBlock.Item -> Row(horizontalArrangement = Arrangement.spacedBy(5.dp)) {
                Text(block.marker, style = style.copy(fontWeight = FontWeight.SemiBold), color = palette.signal)
                Text(inline(block.text), style = set, color = color)
            }
            is MdBlock.Code -> CodeBox(piece, block, last = after?.goesOn != true)
            is MdBlock.Table -> Table(remember(block, palette) { block.rows.map { row -> row.map { styled(it, palette.hairline, palette.signal) } } })
            is MdBlock.Rule -> Box(Modifier.fillMaxWidth().padding(vertical = 3.dp).height(1.dp).background(palette.borderStrong))
            is MdBlock.Image -> Text("▧ ${block.alt.ifBlank { "Image" }}", style = set, color = palette.textSecondary)
        }
    }
}

/** Code, or a diff, in a box that pieces of one share; long lines wrap, since swiping sideways goes back. */
@Composable
private fun CodeBox(piece: Piece, block: MdBlock.Code, last: Boolean) {
    val palette = WearPalette.colors
    val top = if (piece.goesOn) 0.dp else 6.dp
    val bottom = if (last) 6.dp else 0.dp
    val style = TextStyle(fontFamily = FontFamily.Monospace, fontSize = 10.5.sp, lineHeight = 14.sp)
    Column(
        Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(topStart = top, topEnd = top, bottomStart = bottom, bottomEnd = bottom))
            .background(palette.surface)
            .padding(top = top, bottom = bottom),
    ) {
        if (piece.lines.isEmpty()) {
            if (block.lang.isNotBlank() && !piece.goesOn) Overline(block.lang, palette.textFaint, Modifier.padding(horizontal = 7.dp).padding(bottom = 2.dp))
            Text(remember(block.text) { indented(block.text) }, style = style, color = palette.textPrimary, modifier = Modifier.padding(horizontal = 7.dp))
        } else {
            val lines = remember(block.text) { indented(block.text).split('\n') }
            lines.forEachIndexed { n, line ->
                val accent = when (piece.lines.getOrElse(n) { ' ' }) {
                    '+' -> palette.online
                    '-' -> palette.error
                    '@', 'f' -> palette.textFaint
                    else -> null
                }
                val place = accent == palette.textFaint
                Text(
                    line.ifEmpty { " " },
                    style = style,
                    color = if (place) palette.textSecondary else palette.textPrimary,
                    modifier = Modifier
                        .fillMaxWidth()
                        .then(if (accent == null || place) Modifier else Modifier.background(accent.copy(alpha = 0.2f)).line(accent, 2.dp))
                        .padding(horizontal = 7.dp),
                )
            }
        }
    }
}

private val CELL = 5.dp

/** A table: a grid where each row fits on one line, else a card for each row, its cells named by the head. */
@Composable
private fun Table(rows: List<List<AnnotatedString>>) {
    val palette = WearPalette.colors
    val columns = rows.maxOfOrNull { it.size } ?: return
    val style = MaterialTheme.typography.bodySmall
    val head = style.copy(fontWeight = FontWeight.Bold)
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val widths = remember(rows, constraints.maxWidth, density) {
            val widest = (0 until columns).map { c ->
                rows.withIndex().maxOf { (r, row) -> row.getOrNull(c)?.let { measurer.measure(it, if (r == 0) head else style, softWrap = false, maxLines = 1).size.width } ?: 0 } + 1
            }
            widest.takeIf { it.sum() + with(density) { (CELL * 2 * columns).roundToPx() } <= constraints.maxWidth }
        }
        val box = Modifier.clip(RoundedCornerShape(6.dp)).background(palette.surface)
        if (widths != null) {
            Column(box) {
                rows.forEachIndexed { r, row ->
                    if (r > 0) Box(Modifier.width(with(density) { widths.sum().toDp() } + CELL * 2 * columns).height(1.dp).background(palette.borderStrong))
                    Row {
                        for (c in 0 until columns) {
                            Text(row.getOrElse(c) { AnnotatedString("") }, style = if (r == 0) head else style, color = palette.textPrimary, modifier = Modifier.padding(horizontal = CELL, vertical = 3.dp).width(with(density) { widths[c].toDp() }))
                        }
                    }
                }
            }
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                for (row in rows.drop(1)) {
                    Column(box.fillMaxWidth().padding(horizontal = 8.dp, vertical = 5.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        row.forEachIndexed { c, cell ->
                            if (cell.isBlank()) return@forEachIndexed
                            val named = rows[0].getOrNull(c)?.takeIf { c > 0 && it.isNotBlank() }
                            val text = if (named == null) cell else buildAnnotatedString {
                                withStyle(SpanStyle(color = palette.textSecondary)) {
                                    append(named)
                                    append(": ")
                                }
                                append(cell)
                            }
                            Text(text, style = if (c == 0) head else style, color = palette.textPrimary)
                        }
                    }
                }
            }
        }
    }
}
