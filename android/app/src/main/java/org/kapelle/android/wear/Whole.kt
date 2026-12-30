package org.kapelle.android.wear

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.kapelle.android.model.Attached
import org.kapelle.android.model.Computers
import org.kapelle.android.model.DiffLine
import org.kapelle.android.model.FieldValue
import org.kapelle.android.model.Part
import org.kapelle.android.model.StepState
import org.kapelle.android.model.diffKinds
import org.kapelle.android.model.headOf
import org.kapelle.android.model.markdownBlocks
import org.kapelle.android.model.piecesOf
import org.kapelle.android.model.shownOf
import org.kapelle.android.model.splitAttached
import org.kapelle.android.protocol.ItemBody
import org.kapelle.wearlink.LABEL
import org.kapelle.wearlink.MdBlock
import org.kapelle.wearlink.Piece
import org.kapelle.wearlink.Rich
import org.kapelle.wearlink.RichSpan
import org.kapelle.wearlink.RichStyle
import org.kapelle.wearlink.WatchLook
import org.kapelle.wearlink.WholePage

/*
 * A message, a tool call or a request made into what the watch draws, which is blocks of Markdown
 * and nothing else: a call's parts become such blocks too.
 */

/** How long a page is, about: the watch has it in a moment, and an answer to it can't be over 100 KB. */
const val PAGE_LETTERS = 6_000

/** No piece is longer: each is a row of the watch's list, which is laid out whole. */
const val PIECE_LETTERS = 1_500

/** What a piece, and a stretch of it that is set differently, take of a page beside their letters. */
private const val PIECE_COST = 60
private const val SPAN_COST = 45

/** About how many letters a row of the watch's screen has: a line of code takes no less of it. */
private const val ROW_LETTERS = 24

/** A message, a call or a request, all of it, in the pages the watch asks for. */
class Whole(val label: String, val title: String = "", blocks: List<MdBlock>, val failed: Boolean = false, val going: Boolean = false) {
    private val pages = runs(blocks.flatMap(::pieces), PAGE_LETTERS) { costOf(it.block) }

    fun page(n: Int) = WholePage(label, title, failed, going, pages.getOrNull(n).orEmpty(), more = n < pages.lastIndex)
}

/** The pages the watch asks for of what is opened on it. One finished is kept, since its pages are asked for one after the other. */
class WatchLooks(private val computers: Computers) {
    private var kept: Pair<WatchLook, Whole>? = null

    suspend fun page(look: WatchLook): WholePage {
        val at = watched(look.thread) ?: return WholePage(problem = "Open the list again: this thread was shown by an older phone app.")
        val first = look.copy(page = 0)
        kept?.takeIf { look.page > 0 && it.first == first }?.let { return it.second.page(look.page) }
        return computers.reading(at.host, failed = { WholePage(problem = it) }) { session ->
            val found = session.look(at.thread, look.item) ?: return@reading WholePage(problem = "${session.host.name} didn't answer.")
            val item = found.firstOrNull() ?: return@reading WholePage(problem = "It isn't in the thread any more.")
            // A long output takes a moment, which the phone's own screen isn't to wait for.
            val whole = withContext(Dispatchers.Default) { wholeOf(item.body) }
            kept = if (whole.going) null else first to whole
            whole.page(look.page)
        }
    }
}

/** `things` in order, in runs that cost no more than `most` each, or are of one thing. */
private fun <T> runs(things: List<T>, most: Int, cost: (T) -> Int): List<List<T>> {
    val runs = mutableListOf<MutableList<T>>()
    var spent = 0
    for (thing in things) {
        val costs = cost(thing)
        if (runs.isEmpty() || spent + costs > most) {
            runs += mutableListOf<T>()
            spent = 0
        }
        runs.last() += thing
        spent += costs
    }
    return runs
}

private fun costOf(rich: Rich) = rich.text.length + SPAN_COST * rich.spans.size

private fun costOf(block: MdBlock): Int = PIECE_COST + when (block) {
    is MdBlock.Heading -> costOf(block.text)
    is MdBlock.Paragraph -> costOf(block.text)
    is MdBlock.Item -> costOf(block.text)
    is MdBlock.Code -> block.text.length
    is MdBlock.Table -> block.rows.sumOf(::costOf)
    is MdBlock.Rule, is MdBlock.Image -> 0
}

@JvmName("costOfRow")
private fun costOf(row: List<Rich>) = row.sumOf(::costOf)

/** `body` as the watch shows it whole; without blocks where there is nothing to show. */
fun wholeOf(body: ItemBody): Whole = when (body) {
    is ItemBody.UserMessage -> Whole("You", blocks = written(body.text))
    is ItemBody.AssistantMessage -> Whole("Agent", blocks = markdownBlocks(body.text), going = body.streaming)
    is ItemBody.ToolCall -> wholeCall(body)
    is ItemBody.Approval -> {
        val edit = body.edit
        val blocks = if (edit != null) listOf(label("${edit.path}  +${edit.added} −${edit.removed}"), MdBlock.Code(DIFF, edit.diff)) else listOf(MdBlock.Code("", body.summary))
        Whole(if (body.state == "pending") "Allow ${body.tool}?" else body.tool, blocks = blocks)
    }
    is ItemBody.QuestionBody -> Whole("Question", blocks = body.questions.flatMap { q ->
        listOf(MdBlock.Paragraph(Rich(q.question))) +
            q.options.map { MdBlock.Item("•", pair(it.label, it.description, "\n")) } +
            listOfNotNull(body.answers[q.question]?.takeIf { it.isNotEmpty() }?.let { MdBlock.Paragraph(pair("Answered:", it.joinToString(), " ")) })
    })
    is ItemBody.Error -> Whole("Error", blocks = listOf(MdBlock.Paragraph(Rich(body.message))), failed = true)
    is ItemBody.Notice -> Whole("Notice", blocks = listOf(MdBlock.Paragraph(Rich(body.text))), going = body.working)
    else -> Whole("", blocks = emptyList())
}

/** What the user sent, as it was written, and what went with it. */
private fun written(text: String): List<MdBlock> {
    val (words, brought) = splitAttached(text)
    return listOfNotNull(words.takeIf { it.isNotEmpty() || brought.isEmpty() }?.let { MdBlock.Paragraph(Rich(it)) }) + brought.map {
        when (it) {
            is Attached.Image -> MdBlock.Image("Attached image", it.path)
            is Attached.File -> MdBlock.Item("+", Rich("${it.name} · ${it.size}"))
        }
    }
}

private const val DIFF = "diff"

/** What a kind of tool is called over a call of it. */
private fun nameOf(kind: String) = when (kind) {
    "command" -> "Command"
    "fileRead" -> "Read"
    "fileChange" -> "Edit"
    "search" -> "Search"
    "web" -> "Web"
    "subagent" -> "Subagent"
    else -> "Tool"
}

private fun wholeCall(body: ItemBody.ToolCall): Whole {
    val parts = shownOf(body)?.let { it.input + it.output }
        // As it was sent and answered, when it can't be read.
        ?: listOf(Part.Text("Input", body.input), Part.Text("Output", body.output)).filter { it.text.isNotBlank() }
    val head = headOf(body)
    // A command's title is the command, which is there whole.
    val said = parts.any { it is Part.Code && it.text.startsWith(head.title.removeSuffix("…")) }
    return Whole(nameOf(head.kind), if (said) "" else head.title, parts.flatMap(::blocksOf), failed = body.status == "failed", going = body.status == "running")
}

private fun label(words: String) = MdBlock.Heading(LABEL, Rich(words))

/** `first` in bold, then `second` after `between`, where there is one. */
private fun pair(first: String, second: String, between: String) =
    Rich(if (second.isEmpty()) first else first + between + second, if (first.isEmpty()) emptyList() else listOf(RichSpan(0, first.length, RichStyle.Bold)))

private fun blocksOf(part: Part): List<MdBlock> = when (part) {
    is Part.Line -> listOf(MdBlock.Paragraph(Rich((listOf(part.said) + part.options).filter { it.isNotEmpty() }.joinToString(" · "))))
    is Part.Code -> listOf(MdBlock.Code("", part.text))
    is Part.Diff -> listOf(label(part.title), MdBlock.Code(DIFF, part.text))
    is Part.Text -> listOf(label(part.title), MdBlock.Code("", part.text))
    is Part.Fields -> listOf(label(part.title)) + part.fields.flatMap { field ->
        val named = MdBlock.Paragraph(pair(field.label, shortOf(field.value), " "), field.depth)
        if (field.value.kind == "block") listOfNotNull(named.takeIf { field.label.isNotEmpty() }, MdBlock.Code("", field.value.text, field.depth)) else listOf(named)
    }
    is Part.Links -> listOf(label(part.title)) + part.links.map { link ->
        val web = if (link.url.isEmpty()) emptyList() else listOf(RichSpan(0, link.title.length, RichStyle.Web, link.url))
        MdBlock.Item("•", Rich("${link.title}\n${link.site}", web))
    }
    is Part.Steps -> listOf(label(part.title)) + part.steps.map { step ->
        val marker = when (step.state) {
            StepState.Done -> "✓"
            StepState.Now -> "▸"
            StepState.Next -> "·"
        }
        MdBlock.Item(marker, Rich(step.title))
    }
}

/** What stands beside a field's label: a group's fields and text of several lines come under it. */
private fun shortOf(value: FieldValue) = when (value.kind) {
    "group", "block" -> ""
    "none" -> "none"
    else -> value.text
}

/** `block` in pieces of no more than [PIECE_LETTERS], cut between lines where they aren't endless. */
fun pieces(block: MdBlock): List<Piece> = when (block) {
    is MdBlock.Heading -> textPieces(block.text) { text, first -> if (first) block.copy(text = text) else MdBlock.Paragraph(text, block.depth, block.quoted) }
    is MdBlock.Paragraph -> textPieces(block.text) { text, _ -> block.copy(text = text) }
    is MdBlock.Item -> textPieces(block.text) { text, first -> if (first) block.copy(text = text) else MdBlock.Paragraph(text, block.depth + 1, block.quoted) }
    is MdBlock.Code -> codePieces(block)
    // Each with the head, which says what its cells are.
    is MdBlock.Table -> runs(block.rows.drop(1), PIECE_LETTERS, ::costOf).ifEmpty { listOf(emptyList()) }.mapIndexed { n, rows -> Piece(block.copy(rows = block.rows.take(1) + rows), goesOn = n > 0) }
    is MdBlock.Rule, is MdBlock.Image -> listOf(Piece(block))
}

private fun textPieces(rich: Rich, make: (Rich, Boolean) -> MdBlock) =
    piecesOf(rich.text, PIECE_LETTERS).map { Piece(make(rich.part(it.first, it.last + 1), it.first == 0), goesOn = it.first > 0) }

/** The words from `start` to `end`, set as they are in the whole. */
private fun Rich.part(start: Int, end: Int): Rich = if (start == 0 && end == text.length) this else Rich(
    text.substring(start, end),
    spans.mapNotNull { span -> span.copy(start = maxOf(span.start, start) - start, end = minOf(span.end, end) - start).takeIf { it.start < it.end } },
)

private fun codePieces(block: MdBlock.Code): List<Piece> {
    val kinds = if (block.lang == DIFF) diffKinds(block.text).joinToString("") { it.letter } else ""
    var line = 0
    return piecesOf(block.text, PIECE_LETTERS).map { at ->
        val text = block.text.substring(at.first, at.last + 1)
        val last = line + text.count { it == '\n' }
        val piece = Piece(block.copy(text = text), goesOn = at.first > 0, lines = if (kinds.isEmpty()) "" else kinds.substring(line, last + 1))
        // One too long for a piece goes on in the next.
        line = if (block.text.getOrNull(at.last + 1) == '\n') last + 1 else last
        piece
    }
}

private val DiffLine.letter get() = when (this) {
    DiffLine.Kept -> " "
    DiffLine.Added -> "+"
    DiffLine.Removed -> "-"
    DiffLine.Hunk -> "@"
    DiffLine.File -> "f"
}

/** The beginning of `blocks`, `most` letters of it, with "…" where the rest was. */
fun beginning(blocks: List<MdBlock>, most: Int): List<Piece> {
    val kept = mutableListOf<Piece>()
    var left = most
    for (piece in blocks.asSequence().flatMap(::pieces)) {
        // What began a row may fill it.
        val cut = if (left > 0) cut(piece, maxOf(left, ROW_LETTERS)) else Piece(MdBlock.Paragraph(Rich("…")))
        kept += cut
        if (cut !== piece) break
        left -= screenOf(piece.block)
    }
    return kept
}

/** How many letters' room `block` takes on the screen. */
private fun screenOf(block: MdBlock): Int = when (block) {
    is MdBlock.Code -> block.text.lineSequence().sumOf { maxOf(it.length, ROW_LETTERS) }
    is MdBlock.Table -> block.rows.sumOf(::screenOf)
    is MdBlock.Heading -> maxOf(block.text.text.length, ROW_LETTERS)
    is MdBlock.Paragraph -> maxOf(block.text.text.length, ROW_LETTERS)
    is MdBlock.Item -> maxOf(block.text.text.length, ROW_LETTERS)
    is MdBlock.Rule, is MdBlock.Image -> ROW_LETTERS
}

@JvmName("screenOfRow")
private fun screenOf(row: List<Rich>) = row.sumOf { maxOf(it.text.length, ROW_LETTERS) }

/** `piece` itself where it takes no more than `most`, else as much of it. */
private fun cut(piece: Piece, most: Int): Piece {
    val block = piece.block
    if (screenOf(block) <= most) return piece
    fun short(rich: Rich) = rich.part(0, wordEnd(rich.text, most)).let { it.copy(text = it.text + "…") }
    return when (block) {
        is MdBlock.Heading -> piece.copy(block = block.copy(text = short(block.text)))
        is MdBlock.Paragraph -> piece.copy(block = block.copy(text = short(block.text)))
        is MdBlock.Item -> piece.copy(block = block.copy(text = short(block.text)))
        is MdBlock.Code -> {
            val lines = block.text.split('\n')
            val fits = fitting(lines, most) { maxOf(it.length, ROW_LETTERS) }
            if (fits == 0) piece.copy(block = block.copy(text = lines[0].take(wordEnd(lines[0], most)) + "…"), lines = piece.lines.take(1))
            else piece.copy(block = block.copy(text = lines.take(fits).joinToString("\n") + "\n…"), lines = if (piece.lines.isEmpty()) "" else piece.lines.take(fits) + " ")
        }
        is MdBlock.Table -> {
            // The head, and the first row at least.
            val fits = maxOf(2, fitting(block.rows, most, ::screenOf))
            if (fits >= block.rows.size) piece else piece.copy(block = block.copy(rows = block.rows.take(fits) + listOf(listOf(Rich("…")))))
        }
        is MdBlock.Rule, is MdBlock.Image -> piece
    }
}

/** How many of `things` come before `most` is spent. */
private fun <T> fitting(things: List<T>, most: Int, cost: (T) -> Int): Int {
    var spent = 0
    return things.indexOfFirst { spent += cost(it); spent > most }.let { if (it < 0) things.size else it }
}

/** Where to end `text` after no more than `most` letters: after a word, unless that is far back. */
private fun wordEnd(text: String, most: Int): Int {
    if (text.length <= most) return text.length
    val space = text.lastIndexOf(' ', most)
    return if (space > most / 2) space else if (text[most - 1].isHighSurrogate()) most - 1 else most
}
