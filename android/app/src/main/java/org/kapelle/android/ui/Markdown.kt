package org.kapelle.android.ui

import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.LinkAnnotation
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.TextLinkStyles
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextDecoration
import androidx.compose.ui.text.withLink
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp

/** A block of Markdown, as the app shows it. */
sealed interface MdBlock {
    data class Heading(val level: Int, val text: String) : MdBlock
    data class Paragraph(val text: String) : MdBlock
    data class Code(val lang: String, val text: String) : MdBlock
    /** `marker`: `•` or `1.`; `depth`: how far it is indented. */
    data class ListItem(val depth: Int, val marker: String, val text: String) : MdBlock
    data class Quote(val text: String) : MdBlock
    data class Table(val rows: List<List<String>>) : MdBlock
    data object Rule : MdBlock
    /** An image on its own line whose address is a file on the host: shown as the host reads it. */
    data class Image(val alt: String, val target: String) : MdBlock
}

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

private val IMAGE_LINE = Regex("^\\s*!\\[([^\\]\\n]*)]\\(\\s*<?([^)>]+?)>?\\s*\\)\\s*$")

/** A bare file name in inline code is a link only with one of these extensions (one with a `/` always is), as on the desktop. */
private val TEXT_EXTENSIONS = setOf(
    "md", "markdown", "txt", "rs", "toml", "json", "yaml", "yml", "qml", "py", "js", "ts", "tsx", "jsx", "c", "h", "cpp",
    "hpp", "go", "java", "kt", "sh", "css", "html", "xml", "sql", "lock", "cfg", "ini", "conf", "log", "diff", "patch",
)

/** `https` of `https://…`; a name with a dot before the colon is a file with a line (`Cargo.toml:5`), not a scheme. */
private fun scheme(target: String): String? {
    val name = target.substringBefore(':', "")
    if (name.isEmpty() || !name[0].isLetter() || !name.all { it.isLetterOrDigit() || it == '+' || it == '-' } || !name.all { it.code < 128 }) return null
    return name
}

/** Whether a link's or an image's address is a file on the host: a path, or `file:`. */
fun isFileTarget(target: String): Boolean {
    val t = target.trim()
    if (t.isEmpty() || t.startsWith("#")) return false
    return when (scheme(t)?.lowercase()) {
        null, "file" -> true
        else -> false
    }
}

/** Whether inline code is a file's path, perhaps with `:line` or `:line:column`: `src/ui.rs:42`, `Cargo.toml`. */
fun looksLikeAFile(code: String): Boolean {
    var path = code
    repeat(2) {
        val colon = path.lastIndexOf(':')
        val digits = if (colon >= 0) path.substring(colon + 1) else ""
        if (colon >= 0 && digits.isNotEmpty() && digits.all { it in '0'..'9' }) path = path.substring(0, colon)
    }
    if (path.isEmpty() || !path.all { it.isLetterOrDigit() || it in "_./~+-" }) return false
    val dot = path.lastIndexOf('.')
    if (dot < 0) return false
    val stem = path.substring(0, dot)
    val extension = path.substring(dot + 1)
    if (stem.isEmpty() || stem.endsWith('/') || extension.isEmpty() || extension.length > 8) return false
    if (!extension.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' }) return false
    return '/' in path || extension.lowercase() in TEXT_EXTENSIONS
}

private val HEADING = Regex("^(#{1,6})\\s+(.*?)\\s*#*\\s*$")
private val BULLET = Regex("^(\\s*)[-*+]\\s+(.*)$")
private val ORDERED = Regex("^(\\s*)(\\d{1,9})[.)]\\s+(.*)$")
private val RULE = Regex("^\\s{0,3}([-*_])(\\s*\\1){2,}\\s*$")
private val FENCE = Regex("^\\s{0,3}(```+|~~~+)\\s*([^`\\s]*).*$")
private val TABLE_SEPARATOR = Regex("^\\s*\\|?\\s*:?-{2,}:?\\s*(\\|\\s*:?-{2,}:?\\s*)*\\|?\\s*$")

/** The blocks of `source`: enough Markdown for an agent's answers. */
fun parseMarkdown(source: String): List<MdBlock> {
    val lines = source.replace("\r\n", "\n").split('\n')
    val blocks = mutableListOf<MdBlock>()
    val paragraph = mutableListOf<String>()
    fun flush() {
        if (paragraph.isNotEmpty()) {
            blocks += MdBlock.Paragraph(joinLines(paragraph))
            paragraph.clear()
        }
    }
    var i = 0
    while (i < lines.size) {
        val line = lines[i]
        val fence = FENCE.matchEntire(line)
        if (fence != null) {
            flush()
            val mark = fence.groupValues[1]
            val body = mutableListOf<String>()
            i++
            while (i < lines.size && !lines[i].trimStart().startsWith(mark)) {
                body += lines[i]
                i++
            }
            // A fence still open (the answer is streaming) shows what came.
            blocks += MdBlock.Code(fence.groupValues[2], body.joinToString("\n"))
            i++
            continue
        }
        if (line.isBlank()) {
            flush()
            i++
            continue
        }
        val heading = HEADING.matchEntire(line)
        if (heading != null) {
            flush()
            blocks += MdBlock.Heading(heading.groupValues[1].length, heading.groupValues[2])
            i++
            continue
        }
        if (RULE.matches(line)) {
            flush()
            blocks += MdBlock.Rule
            i++
            continue
        }
        val image = IMAGE_LINE.matchEntire(line)
        if (image != null && isFileTarget(image.groupValues[2])) {
            flush()
            blocks += MdBlock.Image(image.groupValues[1], image.groupValues[2].trim())
            i++
            continue
        }
        if (line.trimStart().startsWith("|") && i + 1 < lines.size && TABLE_SEPARATOR.matches(lines[i + 1])) {
            flush()
            val rows = mutableListOf(cells(line))
            i += 2
            while (i < lines.size && lines[i].trimStart().startsWith("|")) {
                rows += cells(lines[i])
                i++
            }
            blocks += MdBlock.Table(rows)
            continue
        }
        val bullet = BULLET.matchEntire(line)
        val ordered = ORDERED.matchEntire(line)
        if (bullet != null || ordered != null) {
            flush()
            val indent = (bullet ?: ordered)!!.groupValues[1].replace("\t", "    ").length
            val marker = if (bullet != null) "•" else "${ordered!!.groupValues[2]}."
            val text = mutableListOf(if (bullet != null) bullet.groupValues[2] else ordered!!.groupValues[3])
            i++
            // Lines that carry on the item: indented, and not an item themselves.
            while (i < lines.size && lines[i].isNotBlank() && lines[i].startsWith(" ") &&
                !BULLET.matches(lines[i]) && !ORDERED.matches(lines[i]) && !FENCE.matches(lines[i])
            ) {
                text += lines[i].trim()
                i++
            }
            blocks += MdBlock.ListItem(indent / 2, marker, joinLines(text))
            continue
        }
        if (line.trimStart().startsWith(">")) {
            flush()
            val quoted = mutableListOf<String>()
            while (i < lines.size && lines[i].trimStart().startsWith(">")) {
                quoted += lines[i].trimStart().removePrefix(">").removePrefix(" ")
                i++
            }
            blocks += MdBlock.Quote(joinLines(quoted))
            continue
        }
        paragraph += line
        i++
    }
    flush()
    return blocks
}

/** Lines of a paragraph: joined by spaces, except after a hard break. */
private fun joinLines(lines: List<String>): String = buildString {
    lines.forEachIndexed { n, line ->
        if (n > 0) append(if (lines[n - 1].endsWith("  ") || lines[n - 1].endsWith("\\")) "\n" else " ")
        append(line.trim().removeSuffix("\\"))
    }
}

private fun cells(line: String): List<String> =
    line.trim().removePrefix("|").removeSuffix("|").split('|').map { it.trim() }

/**
 * Inline Markdown: code, bold, italics, strikethrough, links. With `onFile`, a link to a file on
 * the host, an image's, and inline code naming a file open it.
 */
fun inlineMarkdown(text: String, codeBackground: Color, linkColor: Color, onFile: ((String) -> Unit)? = null): AnnotatedString = buildAnnotatedString {
    fun fileLink(target: String, style: SpanStyle, label: String) {
        if (onFile == null) {
            withStyle(style) { append(label) }
            return
        }
        withLink(LinkAnnotation.Clickable("file:$target", TextLinkStyles(style)) { onFile(target) }) { append(label) }
    }
    var i = 0
    val plain = StringBuilder()
    fun flushPlain() {
        if (plain.isNotEmpty()) {
            append(plain.toString())
            plain.clear()
        }
    }
    while (i < text.length) {
        val c = text[i]
        when {
            c == '\\' && i + 1 < text.length && text[i + 1] in "\\`*_[]()#+-.!~|<>" -> {
                plain.append(text[i + 1])
                i += 2
            }
            c == '`' -> {
                val ticks = text.substring(i).takeWhile { it == '`' }.length
                val end = text.indexOf("`".repeat(ticks), i + ticks)
                if (end < 0) {
                    plain.append(text, i, i + ticks)
                    i += ticks
                } else {
                    flushPlain()
                    val code = text.substring(i + ticks, end).trim()
                    if (looksLikeAFile(code)) {
                        fileLink(code, SpanStyle(fontFamily = FontFamily.Monospace, background = codeBackground, color = linkColor), " $code ")
                    } else {
                        withStyle(SpanStyle(fontFamily = FontFamily.Monospace, background = codeBackground)) { append(" $code ") }
                    }
                    i = end + ticks
                }
            }
            (c == '*' || c == '_') && text.startsWith("$c$c", i) -> {
                val end = text.indexOf("$c$c", i + 2)
                if (end > i + 2) {
                    flushPlain()
                    withStyle(SpanStyle(fontWeight = FontWeight.Bold)) { append(inlineMarkdown(text.substring(i + 2, end), codeBackground, linkColor, onFile)) }
                    i = end + 2
                } else {
                    plain.append(c).append(c)
                    i += 2
                }
            }
            c == '~' && text.startsWith("~~", i) -> {
                val end = text.indexOf("~~", i + 2)
                if (end > i + 2) {
                    flushPlain()
                    withStyle(SpanStyle(textDecoration = TextDecoration.LineThrough)) { append(inlineMarkdown(text.substring(i + 2, end), codeBackground, linkColor, onFile)) }
                    i = end + 2
                } else {
                    plain.append("~~")
                    i += 2
                }
            }
            (c == '*' || c == '_') && i + 1 < text.length && !text[i + 1].isWhitespace() &&
                (c == '*' || i == 0 || !text[i - 1].isLetterOrDigit()) -> {
                var end = text.indexOf(c, i + 1)
                // `_` closes only at a word's end, so snake_case stays as it is.
                while (c == '_' && end > 0 && end + 1 < text.length && text[end + 1].isLetterOrDigit()) end = text.indexOf(c, end + 1)
                if (end > i + 1 && !text[end - 1].isWhitespace()) {
                    flushPlain()
                    withStyle(SpanStyle(fontStyle = FontStyle.Italic)) { append(inlineMarkdown(text.substring(i + 1, end), codeBackground, linkColor, onFile)) }
                    i = end + 1
                } else {
                    plain.append(c)
                    i++
                }
            }
            c == '[' || (c == '!' && text.startsWith("![", i)) -> {
                val start = if (c == '!') i + 1 else i
                val close = text.indexOf("](", start)
                val end = if (close > 0) text.indexOf(')', close + 2) else -1
                if (close > 0 && end > 0 && !text.substring(start + 1, close).contains('\n')) {
                    flushPlain()
                    val label = text.substring(start + 1, close)
                    val url = text.substring(close + 2, end).trim().removePrefix("<").removeSuffix(">")
                    val shown = if (c == '!') "[image: ${label.ifEmpty { url }}]" else label.ifEmpty { url }
                    val lower = url.lowercase()
                    when {
                        lower.startsWith("http://") || lower.startsWith("https://") || lower.startsWith("mailto:") ->
                            withLink(LinkAnnotation.Url(url, TextLinkStyles(SpanStyle(color = linkColor, textDecoration = TextDecoration.Underline)))) {
                                append(shown)
                            }
                        // A file on the host: the reader opens it.
                        isFileTarget(url) -> fileLink(url, SpanStyle(color = linkColor, textDecoration = TextDecoration.Underline), shown)
                        else -> withStyle(SpanStyle(color = linkColor)) { append(shown) }
                    }
                    i = end + 1
                } else {
                    plain.append(c)
                    i++
                }
            }
            else -> {
                plain.append(c)
                i++
            }
        }
    }
    flushPlain()
}

@Composable
fun Markdown(source: String, modifier: Modifier = Modifier, style: TextStyle = MaterialTheme.typography.bodyLarge) {
    val blocks = remember(source) { parseMarkdown(source) }
    val codeBackground = MaterialTheme.colorScheme.surfaceVariant
    val link = MaterialTheme.colorScheme.primary
    val links = LocalChatLinks.current
    val onFile: ((String) -> Unit)? = links?.let { l -> { target: String -> l.openFile(target) } }
    fun inline(text: String) = inlineMarkdown(text, codeBackground, link, onFile)
    SelectionContainer(modifier) {
        Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
            for (block in blocks) {
                when (block) {
                    is MdBlock.Heading -> Text(
                        inline(block.text),
                        style = when (block.level) {
                            1 -> MaterialTheme.typography.titleLarge
                            2 -> MaterialTheme.typography.titleMedium
                            else -> MaterialTheme.typography.titleSmall
                        },
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.padding(top = 4.dp),
                    )
                    is MdBlock.Paragraph -> Text(inline(block.text), style = style)
                    is MdBlock.Code -> CodeBlock(block.text)
                    is MdBlock.ListItem -> Row(Modifier.padding(start = (block.depth * 16).dp)) {
                        Text(block.marker, style = style, modifier = Modifier.width(if (block.marker == "•") 16.dp else 26.dp))
                        Text(inline(block.text), style = style)
                    }
                    is MdBlock.Quote -> Row(Modifier.height(IntrinsicSize.Min)) {
                        Box(Modifier.width(3.dp).fillMaxHeight().padding(vertical = 2.dp)) {
                            Surface(color = MaterialTheme.colorScheme.outlineVariant, modifier = Modifier.fillMaxWidth().fillMaxHeight()) {}
                        }
                        Text(inline(block.text), style = style, fontStyle = FontStyle.Italic, modifier = Modifier.padding(start = 10.dp))
                    }
                    is MdBlock.Table -> CodeBlock(tableText(block.rows))
                    MdBlock.Rule -> HorizontalDivider(Modifier.padding(vertical = 4.dp))
                    is MdBlock.Image -> HostImage(block.alt, block.target, links)
                }
            }
        }
    }
}

/** A table as aligned columns of plain text. */
fun tableText(rows: List<List<String>>): String {
    val columns = rows.maxOfOrNull { it.size } ?: 0
    val widths = (0 until columns).map { c -> rows.maxOf { it.getOrElse(c) { "" }.length } }
    return rows.mapIndexed { r, row ->
        val line = (0 until columns).joinToString("  ") { c -> row.getOrElse(c) { "" }.padEnd(widths[c]) }.trimEnd()
        if (r == 0) line + "\n" + widths.joinToString("  ") { "─".repeat(it) } else line
    }.joinToString("\n")
}

@Composable
fun CodeBlock(text: String, modifier: Modifier = Modifier) {
    Surface(color = MaterialTheme.colorScheme.surfaceContainerHighest, shape = RoundedCornerShape(8.dp), modifier = modifier.fillMaxWidth()) {
        Box(Modifier.horizontalScroll(rememberScrollState()).padding(10.dp)) {
            Text(text, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
        }
    }
}
