package org.kapelle.android.ui

import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.ErrorOutline
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import org.kapelle.android.model.cutText
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.draw.drawBehind
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import org.kapelle.android.model.Attached
import org.kapelle.android.model.Native
import org.kapelle.android.model.DiffLine
import org.kapelle.android.model.Task
import org.kapelle.android.model.TaskState
import org.kapelle.android.model.asksUnder
import org.kapelle.android.model.diffOf
import org.kapelle.android.model.splitAttached
import org.kapelle.android.model.turnTime
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.ItemBody

/** What a row can ask the session to do. */
interface RowActions {
    fun answerQuestion(item: String, answers: Map<String, List<String>>)
    fun answerApproval(item: String, allow: Boolean)
    /** Opens the thread of a task the agent handed to another. */
    fun openTask(thread: String)
    /** Asks for what the host left out of a tool call, which was unfolded. */
    fun readItem(item: String)
}

/**
 * What the rows show of the thread besides its items: its tasks, and its edits' reviews, by the call
 * each is; and whether its computer is reached, for what a row still has to ask it for.
 */
class RowInfo(val tasks: Map<String, Task> = emptyMap(), val reviews: Map<String, Item> = emptyMap(), val online: Boolean = true)

val LocalRowInfo = compositionLocalOf { RowInfo() }

/** A tool's output is shown up to this many lines until asked for all (as the desktop does). */
const val OUTPUT_LINES = 40

/** One item of the thread; `children`: a subagent's own items, under its tool row. */
@Composable
fun ItemRow(item: Item, children: List<Item>, childrenOf: (String) -> List<Item>, actions: RowActions, depth: Int = 0) {
    val startPad = if (depth < 0) 0.dp else (16 + depth * 12).dp
    val endPad = if (depth < 0) 0.dp else 16.dp
    val pad = Modifier.padding(start = startPad, end = endPad)
    when (val body = item.body) {
        is ItemBody.UserMessage -> UserMessage(body.text, item.createdAt, pad)
        is ItemBody.AssistantMessage -> Column(pad.padding(top = 8.dp, bottom = 6.dp)) {
            Markdown(body.text.ifEmpty { if (body.streaming) "…" else "" })
            if (!body.streaming && body.text.isNotBlank()) {
                Row(Modifier.fillMaxWidth().padding(top = 6.dp), horizontalArrangement = Arrangement.End) {
                    CopyPill(body.text, "Copy message")
                }
            }
        }
        is ItemBody.Reasoning -> TimelineFoldable(
            key = item.id,
            modifier = pad,
            dotColor = if (body.streaming) KapellePalette.colors.working else MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.55f),
            title = if (body.streaming) "Thinking…" else "Thought",
            running = body.streaming,
            muted = true,
        ) {
            Text(
                body.text,
                style = MaterialTheme.typography.bodyMedium,
                fontStyle = FontStyle.Italic,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        is ItemBody.ToolCall -> ToolRow(item, body, children, childrenOf, actions, depth, pad)
        is ItemBody.QuestionBody -> QuestionCard(item.id, body, actions, pad)
        is ItemBody.Approval ->
            if (body.edit != null && body.state == "pending") EditCard(item.id, body.edit, pad)
            else ApprovalCard(item.id, body, actions, pad)
        is ItemBody.Error -> Surface(
            color = MaterialTheme.colorScheme.errorContainer,
            shape = RoundedCornerShape(SwissRadius.Card),
            border = BorderStroke(1.dp, MaterialTheme.colorScheme.error.copy(alpha = 0.4f)),
            modifier = pad.fillMaxWidth().padding(vertical = 6.dp),
        ) {
            Row(Modifier.padding(12.dp), verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Icon(Icons.Default.ErrorOutline, null, tint = MaterialTheme.colorScheme.error, modifier = Modifier.size(18.dp))
                SelectionContainer {
                    Text(body.message, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onErrorContainer)
                }
            }
        }
        is ItemBody.Notice -> Row(
            Modifier.fillMaxWidth().padding(vertical = 8.dp, horizontal = 24.dp),
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (body.working) CircularProgressIndicator(Modifier.size(12.dp), strokeWidth = 1.5.dp)
            Text(
                body.text,
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
                modifier = Modifier.padding(start = if (body.working) 8.dp else 0.dp),
            )
        }
        ItemBody.TurnStart -> TurnLine(item.createdAt)
        is ItemBody.JobNote -> Column {
            // Kapelle's note begins a turn of the agent's, unless it came inside one.
            if (!body.inTurn) TurnLine(item.createdAt)
            TimelineFoldable(
                key = item.id,
                modifier = pad,
                dotColor = MaterialTheme.colorScheme.onSurfaceVariant,
                title = "Kapelle · ${body.title}",
                running = false,
                muted = true,
            ) {
                CodeBlock(body.text)
            }
        }
        is ItemBody.Unknown -> Text(
            "Something this app can't show yet (${body.kind}).",
            style = MaterialTheme.typography.labelMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = pad.padding(vertical = 4.dp),
        )
    }
}

/** Where a turn the agent began by itself starts, and when. */
@Composable
private fun TurnLine(at: Long) {
    Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
        HorizontalDivider(Modifier.weight(1f), color = KapellePalette.colors.cardBorder)
        Text(
            listOf("AGENT TURN", turnTime(at)).filter { it.isNotEmpty() }.joinToString(" · "),
            style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.SemiBold, letterSpacing = 1.sp),
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 10.dp),
        )
        HorizontalDivider(Modifier.weight(1f), color = KapellePalette.colors.cardBorder)
    }
}

/**
 * Editorial Stream prompt block: quiet left vermilion signal bar + crisp sans `YOU` overline +
 * clean sans prose — no loud messenger bubbles, matching desktop 1:1.
 */
@Composable
private fun UserMessage(text: String, at: Long, modifier: Modifier = Modifier) {
    val (shown, attached) = remember(text) { splitAttached(text) }
    val palette = KapellePalette.colors
    val links = LocalChatLinks.current
    Column(modifier.fillMaxWidth().padding(top = 14.dp, bottom = 8.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (shown.isNotEmpty() || attached.isEmpty()) {
            Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min)) {
                Box(
                    Modifier
                        .width(2.dp)
                        .fillMaxHeight()
                        .background(MaterialTheme.colorScheme.primary),
                )
                Column(Modifier.weight(1f).padding(start = 12.dp), verticalArrangement = Arrangement.spacedBy(3.dp)) {
                    Text(
                        listOf("YOU", turnTime(at)).filter { it.isNotEmpty() }.joinToString(" · "),
                        style = MaterialTheme.typography.labelSmall.copy(
                            fontWeight = FontWeight.SemiBold,
                            letterSpacing = 1.1.sp,
                            fontSize = 10.sp,
                        ),
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    SelectionContainer {
                        Text(
                            shown,
                            color = MaterialTheme.colorScheme.onSurface,
                            style = MaterialTheme.typography.bodyLarge,
                        )
                    }
                }
            }
        }
        if (attached.isNotEmpty()) {
            Column(Modifier.padding(start = 14.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                for (thing in attached) {
                    if (thing is Attached.Image) HostImage("Attached image", thing.path, links, tallest = 220.dp)
                    if (thing is Attached.File) Surface(
                        onClick = { links?.openFile(thing.path) },
                        color = MaterialTheme.colorScheme.surfaceContainerLow,
                        shape = RoundedCornerShape(SwissRadius.Tight),
                        border = BorderStroke(1.dp, palette.cardBorder),
                    ) {
                        Row(
                            Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(6.dp),
                        ) {
                            Icon(
                                Icons.Default.AttachFile,
                                null,
                                Modifier.size(14.dp),
                                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                            Text(
                                "${thing.name} · ${thing.size}",
                                style = MaterialTheme.typography.labelMedium,
                                color = MaterialTheme.colorScheme.onSurface,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                }
            }
        }
    }
}

/**
 * A line down the left side, as high as what it is beside. Drawn, not laid out: a `Row` told to be
 * as high as its content fails on content higher than Compose can say (262,143 px), as a long
 * output's is.
 */
fun Modifier.line(color: Color, width: Dp): Modifier = drawBehind { drawRect(color, size = Size(width.toPx(), size.height)) }

/**
 * H1 Editorial Timeline row: quiet single-line strip with a minimal status dot that unfolds cleanly
 * with a left hairline guide into code/diff/subagent details.
 */
@Composable
private fun TimelineFoldable(
    key: String,
    modifier: Modifier,
    dotColor: Color,
    title: String,
    running: Boolean,
    muted: Boolean = false,
    /** Opens something of its own in place of what is under it. */
    onOpen: (() -> Unit)? = null,
    titleColor: Color = if (muted) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
    status: @Composable () -> Unit = {},
    content: @Composable () -> Unit,
) {
    val palette = KapellePalette.colors
    var open by rememberSaveable(key) { mutableStateOf(false) }
    val chevronRotation by animateFloatAsState(if (open) 90f else 0f, label = "timeline-chevron")

    Column(modifier.fillMaxWidth().animateContentSize()) {
        Row(
            Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(SwissRadius.Tight))
                .clickable { if (onOpen != null) onOpen() else open = !open }
                .padding(horizontal = 2.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(9.dp),
        ) {
            if (running) {
                val pulse = rememberInfiniteTransition(label = "tool-pulse")
                val alpha by pulse.animateFloat(0.3f, 1f, infiniteRepeatable(tween(800), RepeatMode.Reverse), label = "a")
                Box(Modifier.size(7.dp).alpha(alpha).background(dotColor, CircleShape))
            } else {
                Box(Modifier.size(6.dp).background(dotColor, CircleShape))
            }
            Text(
                title,
                style = MaterialTheme.typography.bodySmall.copy(
                    fontWeight = if (muted) FontWeight.Normal else FontWeight.Medium,
                    fontSize = 13.sp,
                ),
                color = titleColor,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            status()
            Icon(
                Icons.Default.ChevronRight,
                if (open) "Close" else "Open",
                tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.7f),
                modifier = Modifier.size(16.dp).rotate(chevronRotation),
            )
        }
        if (open && onOpen == null) {
            Column(
                Modifier.fillMaxWidth().padding(start = 2.dp, bottom = 8.dp, top = 2.dp).line(palette.cardBorder, 1.dp).padding(start = 13.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                content()
            }
        }
    }
}

@Composable
private fun ToolRow(item: Item, body: ItemBody.ToolCall, children: List<Item>, childrenOf: (String) -> List<Item>, actions: RowActions, depth: Int, modifier: Modifier) {
    val failed = body.status == "failed"
    val running = body.status == "running"
    val palette = KapellePalette.colors
    val info = LocalRowInfo.current
    val task = info.tasks[item.id]
    val review = info.reviews[item.id]?.body as? ItemBody.Approval
    // What a subagent asks is asked under its row too, until answered.
    val asks = remember(children) { asksUnder(item.id, childrenOf) }
    val dotColor = when {
        task?.state == TaskState.Waiting || asks.isNotEmpty() -> palette.waiting
        failed -> MaterialTheme.colorScheme.error
        running -> palette.working
        else -> palette.online
    }
    val head = headIn(body)
    TimelineFoldable(
        key = item.id,
        modifier = modifier,
        dotColor = dotColor,
        title = head.title,
        running = running || task?.state == TaskState.Running,
        onOpen = task?.let { { actions.openTask(it.thread) } },
        titleColor = if (failed) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface.copy(alpha = 0.88f),
        status = {
            if (task != null) {
                Text(
                    task.state.words,
                    style = MaterialTheme.typography.labelSmall,
                    color = if (task.state == TaskState.Waiting) palette.waiting else MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            review?.edit?.let { ReviewTag(review.state, it.changed) }
            LineCounts(head.added, head.removed)
        },
    ) {
        // The user's version of an edit that then failed: it is nowhere else.
        val lost = review?.takeIf { failed && it.state == "allowed" && it.edit?.changed == true }?.edit?.diff
        val lang = remember(head, review?.edit?.path) { if (head.kind == "fileChange") Native.language(review?.edit?.path ?: head.title) else "" }
        if (lost != null) {
            OverlineLabel("YOUR VERSION, WHICH DIDN'T LAND")
            Clipped(lost, diff = true, lang = lang)
        }
        val worked = workedOut(body)
        val shown = worked?.shown
        if (shown != null) {
            if (lost == null) for (part in shown.input) CallPart(part, lang)
            for (part in shown.output) CallPart(part, lang)
        } else if (worked != null) {
            if (lost == null && body.input.isNotBlank()) {
                OverlineLabel("INPUT")
                Clipped(body.input)
            }
            if (body.output.isNotBlank()) {
                OverlineLabel("OUTPUT")
                Clipped(body.output)
            }
        }
        if (children.isNotEmpty()) {
            OverlineLabel("SUBAGENT")
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                for (child in children) if (child !in asks) ItemRow(child, childrenOf(child.id), childrenOf, actions, depth = -1)
            }
        }
        // Left out until it is looked at; asked for again when the connection starts anew.
        if (body.more) LaunchedEffect(item.id, info.online) { if (info.online) actions.readItem(item.id) }
        if (body.more || (body.input.isBlank() && body.output.isBlank() && children.isEmpty())) {
            Text(if (body.more && !info.online) "Its details come once the computer is reached again." else if (body.more) "Loading…" else "Waiting for details…", style =MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        // Where it was JSON, and for what is too long to be shown whole.
        val long = remember(body.input, body.output) { maxOf(body.input.length, body.output.length) >= MOST_LINES && maxOf(cutText(body.input, MOST_LINES).second, cutText(body.output, MOST_LINES).second) > 0 }
        if (long || shown != null && (shown.inputJson || shown.outputJson)) CopyCall(body)
    }
    for (ask in asks) ItemRow(ask, emptyList(), childrenOf, actions, depth = depth)
}

/** Text shown up to [OUTPUT_LINES] lines, with a button for the rest; as code in `lang`, or `diff`: as a diff of it. `wrap`: its long lines wrapped, not scrolled (a diff's always are). */
@Composable
fun Clipped(text: String, diff: Boolean = false, lang: String = "", wrap: Boolean = false) {
    var most by remember { mutableIntStateOf(OUTPUT_LINES) }
    val (shown, hidden) = remember(text, most) { cutText(text, most) }
    if (diff) DiffBlock(shown, lang) else CodeBlock(shown, lang = lang, wrap = wrap)
    ShowMore(hidden, most, { cutText(text, it).second }) { most = it }
}

/**
 * A diff: the lines it took out on red, the ones it put in on green, between the ones it kept,
 * wrapped rather than scrolled; its code coloured as `lang`, a line at a time.
 */
@Composable
fun DiffBlock(diff: String, lang: String = "") {
    val colors = codeColors()
    // Asked of Rust once for the whole of it; its lines and its stretches are both in order.
    val (kinds, lines) = remember(diff, lang, colors) {
        val said = diffOf(diff, lang)
        var start = 0
        var next = 0
        said.kinds to diff.split('\n').map { line ->
            val end = start + line.length
            buildAnnotatedString {
                append(line)
                while (next < said.stretches.size && said.stretches[next].start < end) {
                    val stretch = said.stretches[next++]
                    addStyle(SpanStyle(color = colors.of(stretch.kind)), stretch.start - start, stretch.end - start)
                }
            }.also { start = end + 1 }
        }
    }
    val palette = KapellePalette.colors
    val style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace, lineHeight = 18.sp)
    Surface(
        color = palette.codeBg,
        shape = RoundedCornerShape(SwissRadius.Card),
        border = BorderStroke(1.dp, palette.codeBorder),
        modifier = Modifier.fillMaxWidth(),
    ) {
        Column(Modifier.padding(vertical = 6.dp)) {
            lines.forEachIndexed { n, line ->
                val kind = kinds[n]
                val background = when (kind) {
                    DiffLine.Added -> palette.addedBg
                    DiffLine.Removed -> palette.removedBg
                    DiffLine.Hunk -> MaterialTheme.colorScheme.surfaceContainerHigh
                    else -> Color.Transparent
                }
                val accent = when (kind) {
                    DiffLine.Added -> palette.added
                    DiffLine.Removed -> palette.removed
                    DiffLine.Hunk -> MaterialTheme.colorScheme.onSurfaceVariant
                    else -> Color.Transparent
                }
                val color = when (kind) {
                    DiffLine.Hunk -> MaterialTheme.colorScheme.onSurfaceVariant
                    DiffLine.File -> MaterialTheme.colorScheme.onSurfaceVariant
                    else -> MaterialTheme.colorScheme.onSurface
                }
                Row(
                    Modifier
                        .fillMaxWidth()
                        .background(background)
                        .line(accent, 2.5.dp)
                        .padding(start = 2.5.dp),
                ) {
                    Box(Modifier.weight(1f).padding(horizontal = 9.dp, vertical = 1.dp)) {
                        InPieces(if (line.isEmpty()) AnnotatedString(" ") else line, wrap = true) { Text(it, style = style, color = color) }
                    }
                }
            }
        }
    }
}

/** The green of lines put in, as the counts beside a file change have it. */
val ADDED_GREEN = Color(0xFF3BB273)

@Composable
private fun QuestionCard(item: String, body: ItemBody.QuestionBody, actions: RowActions, modifier: Modifier) {
    val pending = body.state == "pending"
    val palette = KapellePalette.colors
    val picked = remember(item) { mutableStateMapOf<String, Set<String>>() }
    val other = remember(item) { mutableStateMapOf<String, String>() }

    Surface(
        color = if (pending) palette.waitingContainer else MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(SwissRadius.Card),
        border = BorderStroke(1.dp, if (pending) palette.waitingBorder else palette.cardBorder),
        modifier = modifier.fillMaxWidth().padding(vertical = 8.dp),
    ) {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Text(
                when (body.state) {
                    "pending" -> "QUESTION FROM AGENT"
                    "answered" -> "ANSWERED"
                    else -> "QUESTION CANCELLED"
                },
                style = MaterialTheme.typography.labelSmall.copy(
                    fontWeight = FontWeight.SemiBold,
                    letterSpacing = 0.9.sp,
                ),
                color = if (pending) palette.waiting else MaterialTheme.colorScheme.onSurfaceVariant,
            )
            for (q in body.questions) {
                if (q.header.isNotBlank()) OverlineLabel(q.header.uppercase())
                Text(q.question, style = MaterialTheme.typography.bodyLarge, fontWeight = FontWeight.Medium)
                if (!pending) {
                    val answer = body.answers[q.question]
                    Text(
                        if (answer.isNullOrEmpty()) "No answer" else answer.joinToString(", "),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                    continue
                }
                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    for (option in q.options) {
                        val chosen = option.label in (picked[q.question] ?: emptySet())
                        Surface(
                            color = if (chosen) MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.5f) else MaterialTheme.colorScheme.surfaceContainerLow,
                            shape = RoundedCornerShape(SwissRadius.Tight),
                            border = BorderStroke(1.dp, if (chosen) MaterialTheme.colorScheme.primary else palette.cardBorder),
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(SwissRadius.Tight))
                                .clickable {
                                    val now = picked[q.question] ?: emptySet()
                                    picked[q.question] = if (q.multiSelect) (if (chosen) now - option.label else now + option.label) else setOf(option.label)
                                    if (!q.multiSelect) other.remove(q.question)
                                },
                        ) {
                            Row(
                                Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 5.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                if (q.multiSelect) Checkbox(checked = chosen, onCheckedChange = null)
                                else RadioButton(selected = chosen, onClick = null)
                                Column(Modifier.padding(start = 6.dp, end = 6.dp, top = 2.dp, bottom = 2.dp)) {
                                    Text(option.label, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.Medium)
                                    if (option.description.isNotBlank()) {
                                        Text(option.description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    }
                                }
                            }
                        }
                    }
                }
                OutlinedTextField(
                    value = other[q.question] ?: "",
                    onValueChange = {
                        other[q.question] = it
                        if (!q.multiSelect && it.isNotEmpty()) picked.remove(q.question)
                    },
                    shape = RoundedCornerShape(SwissRadius.Tight),
                    label = { Text(if (q.options.isEmpty()) "Your answer" else "Or type your own answer") },
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            if (pending) {
                val answers = body.questions.associate { q ->
                    val free = other[q.question]?.trim().orEmpty()
                    q.question to if (free.isNotEmpty()) listOf(free) else (picked[q.question] ?: emptySet()).toList()
                }
                Button(
                    enabled = answers.values.all { it.isNotEmpty() },
                    shape = RoundedCornerShape(SwissRadius.Tight),
                    contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp),
                    onClick = { actions.answerQuestion(item, answers) },
                    modifier = Modifier.align(Alignment.End),
                ) {
                    Icon(Icons.Default.Check, null, Modifier.size(15.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Submit")
                }
            }
        }
    }
}

@Composable
private fun ApprovalCard(item: String, body: ItemBody.Approval, actions: RowActions, modifier: Modifier) {
    val pending = body.state == "pending"
    val palette = KapellePalette.colors
    val badgeColor = when (body.state) {
        "allowed" -> palette.online
        "denied" -> MaterialTheme.colorScheme.error
        "pending" -> palette.waiting
        else -> MaterialTheme.colorScheme.onSurfaceVariant
    }

    Surface(
        color = if (pending) palette.waitingContainer else MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(SwissRadius.Card),
        border = BorderStroke(1.dp, if (pending) palette.waitingBorder else palette.cardBorder),
        modifier = modifier.fillMaxWidth().padding(vertical = 8.dp),
    ) {
        Column(Modifier.padding(13.dp), verticalArrangement = Arrangement.spacedBy(9.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.SpaceBetween, modifier = Modifier.fillMaxWidth()) {
                Text(
                    if (pending) "ALLOW ${body.tool.uppercase()}?" else body.tool.uppercase(),
                    style = MaterialTheme.typography.labelSmall.copy(
                        fontWeight = FontWeight.SemiBold,
                        letterSpacing = 0.8.sp,
                    ),
                    color = badgeColor,
                )
                if (!pending) {
                    Text(
                        when (body.state) {
                            "allowed" -> "ALLOWED"
                            "denied" -> "DENIED"
                            else -> "CANCELLED"
                        },
                        style = MaterialTheme.typography.labelSmall.copy(
                            fontWeight = FontWeight.SemiBold,
                            letterSpacing = 0.6.sp,
                        ),
                        color = badgeColor,
                    )
                }
            }
            if (body.summary.isNotBlank()) CodeBlock(body.summary)
            if (pending) {
                Row(Modifier.align(Alignment.End), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(
                        onClick = { actions.answerApproval(item, false) },
                        shape = RoundedCornerShape(SwissRadius.Tight),
                        border = BorderStroke(1.dp, palette.cardBorder),
                        contentPadding = PaddingValues(horizontal = 14.dp, vertical = 6.dp),
                    ) { Text("Deny", color = MaterialTheme.colorScheme.onSurface) }
                    Button(
                        onClick = { actions.answerApproval(item, true) },
                        shape = RoundedCornerShape(SwissRadius.Tight),
                        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 6.dp),
                    ) { Text("Allow") }
                }
            }
        }
    }
}
