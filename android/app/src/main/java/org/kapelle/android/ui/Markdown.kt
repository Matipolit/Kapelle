package org.kapelle.android.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.VerticalDivider
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.rememberTextMeasurer
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import org.kapelle.android.model.CodeClass
import org.kapelle.android.model.MdBlock
import org.kapelle.android.model.PIECE_CHARS
import org.kapelle.android.model.Rich
import org.kapelle.android.model.RichStyle
import org.kapelle.android.model.highlight
import org.kapelle.android.model.markdownBlocks
import org.kapelle.android.model.piecesOf

/** What a chat's links reach: the host's files, through its reader. */
interface ChatLinks {
    /** Opens `target` (as the chat wrote it: `src/ui.rs:42`) in the reader. */
    fun openFile(target: String)
    /** The image `target` as the host read it, once it has. */
    fun image(target: String): org.kapelle.android.protocol.FileBody?
    /** Asks the host for the image `target` (once). */
    fun loadImage(target: String)
}

val LocalChatLinks = androidx.compose.runtime.compositionLocalOf<ChatLinks?> { null }

/** `rich` as Compose sets it. With `onFile`, a link to a file on the host opens it. */
fun styled(rich: Rich, codeBackground: Color, linkColor: Color, onFile: ((String) -> Unit)? = null): AnnotatedString = buildAnnotatedString {
    append(rich.text)
    for (span in rich.spans) {
        val target = span.target
        when (span.style) {
            RichStyle.Bold -> addStyle(SpanStyle(fontWeight = FontWeight.SemiBold), span.start, span.end)
            RichStyle.Italic -> addStyle(SpanStyle(fontStyle = FontStyle.Italic), span.start, span.end)
            RichStyle.Struck -> addStyle(SpanStyle(textDecoration = TextDecoration.LineThrough), span.start, span.end)
            RichStyle.Code -> addStyle(SpanStyle(fontFamily = FontFamily.Monospace, fontSize = 13.5.sp, background = codeBackground), span.start, span.end)
            RichStyle.Web -> if (target != null) addLink(LinkAnnotation.Url(target, TextLinkStyles(SpanStyle(color = linkColor, textDecoration = TextDecoration.Underline))), span.start, span.end)
            RichStyle.File -> {
                // A path in code is a link by its colour alone.
                val underlined = rich.spans.none { it.style == RichStyle.Code && it.start == span.start && it.end == span.end }
                val style = SpanStyle(color = linkColor, textDecoration = if (underlined) TextDecoration.Underline else null)
                if (onFile != null && target != null) addLink(LinkAnnotation.Clickable("file:$target", TextLinkStyles(style)) { onFile(target) }, span.start, span.end)
                else addStyle(style, span.start, span.end)
            }
        }
    }
}

@Composable
fun Markdown(source: String, modifier: Modifier = Modifier, style: TextStyle = MaterialTheme.typography.bodyLarge) {
    val blocks = remember(source) { markdownBlocks(source) }
    SelectionContainer(modifier) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            var at = 0
            while (at < blocks.size) {
                var end = at
                while (end < blocks.size && blocks[end].quoted == blocks[at].quoted) end++
                val together = blocks.subList(at, end)
                if (blocks[at].quoted) Quote { for (block in together) MarkdownBlock(block, style, MaterialTheme.colorScheme.onSurfaceVariant) }
                else for (block in together) MarkdownBlock(block, style, MaterialTheme.colorScheme.onSurface)
                at = end
            }
        }
    }
}

/** What is quoted: in italics, beside a line. */
@Composable
private fun Quote(content: @Composable ColumnScope.() -> Unit) = Surface(
    color = MaterialTheme.colorScheme.surfaceContainerLow,
    shape = RoundedCornerShape(topEnd = SwissRadius.Tight, bottomEnd = SwissRadius.Tight, topStart = 2.dp, bottomStart = 2.dp),
    modifier = Modifier.fillMaxWidth(),
) {
    Column(
        Modifier.line(MaterialTheme.colorScheme.primary.copy(alpha = 0.7f), 2.dp).padding(start = 14.dp, end = 12.dp, top = 8.dp, bottom = 8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
        content = content,
    )
}

/** One block, made again only when it is another: of a reply that streams in, the last. */
@Composable
private fun MarkdownBlock(block: MdBlock, style: TextStyle, color: Color) {
    val codeBackground = MaterialTheme.colorScheme.surfaceContainerHigh
    val link = MaterialTheme.colorScheme.primary
    val links = LocalChatLinks.current
    val onFile: ((String) -> Unit)? = remember(links) { links?.let { l -> { target -> l.openFile(target) } } }
    @Composable
    fun inline(rich: Rich) = remember(rich, codeBackground, link, onFile) { styled(rich, codeBackground, link, onFile) }
    val set = if (block.quoted) style.copy(fontStyle = FontStyle.Italic) else style
    Box(Modifier.padding(start = (block.depth * 16).dp)) {
        when (block) {
            is MdBlock.Heading -> Text(
                inline(block.text),
                style = when (block.level) {
                    1 -> MaterialTheme.typography.titleLarge
                    2 -> MaterialTheme.typography.titleMedium
                    else -> MaterialTheme.typography.titleSmall
                },
                fontWeight = FontWeight.SemiBold,
                color = color,
                modifier = Modifier.padding(top = 6.dp),
            )
            is MdBlock.Paragraph -> Text(inline(block.text), style = set, color = color)
            is MdBlock.Code -> CodeBlock(block.text, header = block.lang)
            is MdBlock.Item -> Row {
                Text(
                    block.marker,
                    style = style,
                    color = link,
                    fontWeight = FontWeight.SemiBold,
                    modifier = Modifier.widthIn(min = if (block.marker == "•") 16.dp else 26.dp).padding(end = 4.dp),
                )
                Text(inline(block.text), style = set, color = color)
            }
            is MdBlock.Table -> MdTable(remember(block, codeBackground, link, onFile) { block.rows.map { row -> row.map { styled(it, codeBackground, link, onFile) } } })
            is MdBlock.Rule -> HorizontalDivider(color = KapellePalette.colors.cardBorder, modifier = Modifier.padding(vertical = 4.dp))
            is MdBlock.Image -> HostImage(block.alt, block.target, links)
        }
    }
}

/** More columns than this make a grid only when every cell fits on one line. */
private const val WRAPPING_COLUMNS = 3
/** A column whose cells wrap is never narrower than this. */
private val NARROWEST_WRAPPING = 88.dp
private val CELL_PADDING = 9.dp

fun tableColumns(narrowest: List<Float>, widest: List<Float>, available: Float, narrowestWrapping: Float): List<Float>? {
    if (narrowest.isEmpty()) return null
    val widestSum = widest.sum()
    if (widestSum <= available) return widest
    if (narrowest.size > WRAPPING_COLUMNS) return null
    val least = narrowest.indices.map { c -> maxOf(narrowest[c], minOf(widest[c], narrowestWrapping)) }
    val spare = available - least.sum()
    if (spare < 0) return null
    val wants = widestSum - least.sum()
    return least.indices.map { c -> least[c] + spare * (widest[c] - least[c]) / wants }
}

/** A table: a grid whose cells wrap, or, when its columns can't share the width, one card a row. */
@Composable
private fun MdTable(rows: List<List<AnnotatedString>>) {
    val columns = rows.maxOfOrNull { it.size } ?: 0
    if (columns == 0) return
    val palette = KapellePalette.colors
    val cellStyle = MaterialTheme.typography.bodyMedium
    val headStyle = cellStyle.copy(fontWeight = FontWeight.SemiBold)
    val cells = rows.mapIndexed { r, row -> (0 until columns).map { c -> row.getOrElse(c) { AnnotatedString("") } to if (r == 0) headStyle else cellStyle } }
    val measurer = rememberTextMeasurer()
    val density = LocalDensity.current
    val line = palette.codeBorder
    BoxWithConstraints(Modifier.fillMaxWidth()) {
        val widths = remember(rows, constraints.maxWidth, cellStyle, density) {
            fun width(text: AnnotatedString, style: TextStyle) = measurer.measure(text, style, softWrap = false, maxLines = 1).size.width.toFloat()
            val narrowest = FloatArray(columns)
            val widest = FloatArray(columns)
            for (row in cells) for (c in 0 until columns) {
                val (text, style) = row[c]
                widest[c] = maxOf(widest[c], width(text, style))
                Regex("\\S+").findAll(text.text).forEach { word ->
                    narrowest[c] = maxOf(narrowest[c], width(text.subSequence(word.range.first, word.range.last + 1), style))
                }
            }
            fun ceil(values: FloatArray) = values.map { kotlin.math.ceil(it) + 1f }
            val chrome = with(density) { (CELL_PADDING * 2 * columns + 1.dp * (columns + 1)).toPx() }
            tableColumns(ceil(narrowest), ceil(widest), constraints.maxWidth - chrome, with(density) { NARROWEST_WRAPPING.toPx() })
        }
        if (widths != null) {
            Column(
                Modifier
                    .width(IntrinsicSize.Max)
                    .border(1.dp, line, RoundedCornerShape(SwissRadius.Card))
                    .clip(RoundedCornerShape(SwissRadius.Card))
                    .background(MaterialTheme.colorScheme.surfaceContainerLow),
            ) {
                cells.forEachIndexed { r, row ->
                    if (r > 0) HorizontalDivider(color = line)
                    Row(Modifier.height(IntrinsicSize.Min).then(if (r == 0) Modifier.background(palette.codeHeaderBg) else Modifier)) {
                        row.forEachIndexed { c, (text, style) ->
                            if (c > 0) VerticalDivider(color = line)
                            Text(text, style = style, modifier = Modifier.padding(CELL_PADDING).width(with(density) { widths[c].toDp() }))
                        }
                    }
                }
            }
        } else {
            val heads = rows.first()
            val label = SpanStyle(color = MaterialTheme.colorScheme.onSurfaceVariant, fontWeight = FontWeight.SemiBold)
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                for (row in cells.drop(1)) {
                    Surface(
                        color = MaterialTheme.colorScheme.surfaceContainerLow,
                        shape = RoundedCornerShape(SwissRadius.Card),
                        border = BorderStroke(1.dp, palette.cardBorder),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column(Modifier.padding(horizontal = 12.dp, vertical = 10.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                            if (row[0].first.isNotBlank()) Text(row[0].first, style = headStyle)
                            for (c in 1 until columns) {
                                if (row[c].first.isBlank()) continue
                                val text = buildAnnotatedString {
                                    val head = heads.getOrNull(c)
                                    if (!head.isNullOrBlank()) {
                                        withStyle(label) { append(head) }
                                        append(": ")
                                    }
                                    append(row[c].first)
                                }
                                Text(text, style = cellStyle)
                            }
                        }
                    }
                }
            }
        }
    }
}

/** `code` in the language `lang`, coloured by what each stretch is; plain in one that isn't known. */
fun coloured(code: String, lang: String, colors: CodeColors): AnnotatedString = buildAnnotatedString {
    append(code)
    for (stretch in highlight(code, lang)) addStyle(SpanStyle(color = colors.of(stretch.kind)), stretch.start, stretch.end)
}

fun CodeColors.of(kind: CodeClass): Color = when (kind) {
    CodeClass.Keyword -> keyword
    CodeClass.Type -> type
    CodeClass.String -> string
    CodeClass.Comment -> comment
    CodeClass.Number, CodeClass.Literal -> number
}

/** Code, scrolled sideways (or its long lines wrapped, with `wrap`), coloured as `lang`, else as `header`'s language; with a `header` (a reply's code: its language, perhaps `""`), a header bar with Copy. */
@Composable
fun CodeBlock(text: String, modifier: Modifier = Modifier, header: String? = null, lang: String = header ?: "", wrap: Boolean = false) {
    val palette = KapellePalette.colors
    Surface(
        color = palette.codeBg,
        shape = RoundedCornerShape(SwissRadius.Card),
        border = BorderStroke(1.dp, palette.codeBorder),
        modifier = modifier.fillMaxWidth(),
    ) {
        Column {
            if (header != null) {
                Row(
                    Modifier
                        .fillMaxWidth()
                        .background(palette.codeHeaderBg)
                        .padding(start = 12.dp, end = 6.dp, top = 4.dp, bottom = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        header.ifBlank { "code" }.uppercase(),
                        style = MaterialTheme.typography.labelSmall.copy(
                            fontWeight = FontWeight.SemiBold,
                            letterSpacing = 0.8.sp,
                        ),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.weight(1f),
                    )
                    CopyPill(text = text, description = "Copy code")
                }
                HorizontalDivider(color = palette.codeBorder)
            }
            Box(
                (if (wrap) Modifier else Modifier.horizontalScroll(rememberScrollState()))
                    .padding(horizontal = 12.dp, vertical = 10.dp),
            ) {
                val colors = codeColors()
                val shown = remember(text, lang, colors) { coloured(text, lang, colors) }
                InPieces(shown, wrap) {
                    Text(
                        it,
                        fontFamily = FontFamily.Monospace,
                        style = MaterialTheme.typography.bodySmall.copy(lineHeight = 19.sp),
                        color = MaterialTheme.colorScheme.onSurface,
                    )
                }
            }
        }
    }
}

/** `text` as one `piece`, or, wrapped and long, as several under each other ([piecesOf]). */
@Composable
fun InPieces(text: AnnotatedString, wrap: Boolean, piece: @Composable (AnnotatedString) -> Unit) {
    val pieces = remember(text, wrap) { if (wrap && text.length > PIECE_CHARS) piecesOf(text).map { text.subSequence(it.first, it.last + 1) } else listOf(text) }
    if (pieces.size == 1) piece(pieces[0]) else Column { pieces.forEach { piece(it) } }
}

/** Compact pill copy control with brief "Copied" feedback. */
@Composable
fun CopyPill(text: String, description: String, modifier: Modifier = Modifier) {
    val clipboard = LocalClipboardManager.current
    val palette = KapellePalette.colors
    var copied by remember(text) { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            delay(1500)
            copied = false
        }
    }
    Surface(
        color = if (copied) palette.onlineContainer else Color.Transparent,
        shape = RoundedCornerShape(SwissRadius.Tight),
        modifier = modifier.clip(RoundedCornerShape(SwissRadius.Tight)).clickable {
            clipboard.setText(AnnotatedString(text))
            copied = true
        },
    ) {
        Row(
            Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Icon(
                if (copied) Icons.Default.Check else Icons.Default.ContentCopy,
                description,
                Modifier.size(14.dp),
                tint = if (copied) palette.online else MaterialTheme.colorScheme.onSurfaceVariant,
            )
            Text(
                if (copied) "Copied" else "Copy",
                style = MaterialTheme.typography.labelSmall,
                color = if (copied) palette.online else MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

/** Puts `text` on the clipboard; Android says it was copied. */
@Composable
fun CopyButton(text: String, description: String, modifier: Modifier = Modifier) {
    val clipboard = LocalClipboardManager.current
    val palette = KapellePalette.colors
    var copied by remember(text) { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            delay(1500)
            copied = false
        }
    }
    IconButton(
        onClick = {
            clipboard.setText(AnnotatedString(text))
            copied = true
        },
        modifier = modifier.size(34.dp),
    ) {
        Icon(
            if (copied) Icons.Default.Check else Icons.Default.ContentCopy,
            description,
            Modifier.size(16.dp),
            tint = if (copied) palette.online else MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}
