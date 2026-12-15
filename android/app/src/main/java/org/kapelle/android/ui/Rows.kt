package org.kapelle.android.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Help
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.Build
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.Description
import androidx.compose.material.icons.filled.Edit
import androidx.compose.material.icons.filled.ErrorOutline
import androidx.compose.material.icons.filled.Image
import androidx.compose.material.icons.filled.Psychology
import androidx.compose.material.icons.filled.Public
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.SmartToy
import androidx.compose.material.icons.filled.Terminal
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontStyle
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.kapelle.android.model.Attached
import org.kapelle.android.model.splitAttached
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.ItemBody

/** What a row can ask the session to do. */
interface RowActions {
    fun answerQuestion(item: String, answers: Map<String, List<String>>)
    fun answerApproval(item: String, allow: Boolean)
}

/** A tool's output is shown up to this many lines until asked for all (as the desktop does). */
const val OUTPUT_LINES = 40

/** One item of the thread; `children`: a subagent's own items, under its tool row. */
@Composable
fun ItemRow(item: Item, children: List<Item>, childrenOf: (String) -> List<Item>, actions: RowActions, depth: Int = 0) {
    val pad = Modifier.padding(start = (16 + depth * 14).dp, end = 16.dp)
    when (val body = item.body) {
        is ItemBody.UserMessage -> UserMessage(body.text)
        is ItemBody.AssistantMessage -> Column(pad.padding(vertical = 6.dp)) {
            Markdown(body.text.ifEmpty { if (body.streaming) "…" else "" })
        }
        is ItemBody.Reasoning -> Foldable(
            item.id,
            pad,
            icon = Icons.Default.Psychology,
            title = if (body.streaming) "Thinking…" else "Thought",
            running = body.streaming,
        ) {
            Text(body.text, style = MaterialTheme.typography.bodyMedium, fontStyle = FontStyle.Italic, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        is ItemBody.ToolCall -> ToolRow(item, body, children, childrenOf, actions, depth, pad)
        is ItemBody.QuestionBody -> QuestionCard(item.id, body, actions, pad)
        is ItemBody.Approval -> ApprovalCard(item.id, body, actions, pad)
        is ItemBody.Error -> Row(pad.padding(vertical = 6.dp), verticalAlignment = Alignment.Top) {
            Icon(Icons.Default.ErrorOutline, null, tint = MaterialTheme.colorScheme.error, modifier = Modifier.size(18.dp))
            SelectionContainer { Text(body.message, color = MaterialTheme.colorScheme.error, modifier = Modifier.padding(start = 8.dp)) }
        }
        is ItemBody.Notice -> Row(Modifier.fillMaxWidth().padding(vertical = 6.dp, horizontal = 24.dp), horizontalArrangement = Arrangement.Center, verticalAlignment = Alignment.CenterVertically) {
            if (body.working) CircularProgressIndicator(Modifier.size(12.dp).padding(end = 0.dp), strokeWidth = 1.5.dp)
            Text(body.text, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center, modifier = Modifier.padding(start = 6.dp))
        }
        ItemBody.TurnStart -> Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            HorizontalDivider(Modifier.weight(1f))
            Text("The agent began a turn of its own", style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(horizontal = 8.dp))
            HorizontalDivider(Modifier.weight(1f))
        }
        is ItemBody.JobNote -> Foldable(item.id, pad, icon = Icons.Default.Build, title = "Kapelle · ${body.title}", running = false) {
            CodeBlock(body.text)
        }
        is ItemBody.Unknown -> Text(
            "Something this app can't show yet (${body.kind}).",
            style = MaterialTheme.typography.labelMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = pad.padding(vertical = 4.dp),
        )
    }
}

@Composable
private fun UserMessage(text: String) {
    // What went with it shows as chips under its text, not as the Markdown links the host keeps.
    val (shown, attached) = remember(text) { splitAttached(text) }
    Column(Modifier.fillMaxWidth().padding(start = 48.dp, end = 16.dp, top = 10.dp, bottom = 6.dp), horizontalAlignment = Alignment.End) {
        if (shown.isNotEmpty() || attached.isEmpty()) {
            Surface(color = MaterialTheme.colorScheme.primaryContainer, shape = RoundedCornerShape(16.dp, 16.dp, 4.dp, 16.dp)) {
                SelectionContainer {
                    Text(shown, color = MaterialTheme.colorScheme.onPrimaryContainer, style = MaterialTheme.typography.bodyLarge, modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp))
                }
            }
        }
        for (thing in attached) {
            Surface(
                color = MaterialTheme.colorScheme.secondaryContainer,
                shape = RoundedCornerShape(8.dp),
                modifier = Modifier.padding(top = 4.dp),
            ) {
                Row(Modifier.padding(horizontal = 10.dp, vertical = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                    Icon(if (thing is Attached.File) Icons.Default.AttachFile else Icons.Default.Image, null, Modifier.size(16.dp), tint = MaterialTheme.colorScheme.onSecondaryContainer)
                    Text(
                        when (thing) {
                            is Attached.File -> "${thing.name} · ${thing.size}"
                            Attached.Image -> "Image"
                        },
                        style = MaterialTheme.typography.labelLarge,
                        color = MaterialTheme.colorScheme.onSecondaryContainer,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.padding(start = 6.dp),
                    )
                }
            }
        }
    }
}

/** A one-line row that opens to show more. */
@Composable
private fun Foldable(
    /** What keeps it open: its item, so a title that changes ("Thinking…", "Thought") doesn't fold it. */
    key: String,
    modifier: Modifier,
    icon: ImageVector,
    title: String,
    running: Boolean,
    status: @Composable () -> Unit = {},
    titleColor: Color = MaterialTheme.colorScheme.onSurfaceVariant,
    content: @Composable () -> Unit,
) {
    var open by rememberSaveable(key) { mutableStateOf(false) }
    Column(modifier) {
        Row(
            Modifier.fillMaxWidth().clickable { open = !open }.padding(vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(icon, null, tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(18.dp))
            Text(
                title,
                style = MaterialTheme.typography.bodyMedium,
                color = titleColor,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(start = 8.dp).weight(1f),
            )
            status()
            if (running) CircularProgressIndicator(Modifier.padding(start = 6.dp).size(14.dp), strokeWidth = 1.5.dp)
            Icon(
                Icons.Default.ChevronRight,
                if (open) "Close" else "Open",
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(18.dp).rotate(if (open) 90f else 0f),
            )
        }
        if (open) Column(Modifier.padding(start = 26.dp, bottom = 6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) { content() }
    }
}

private fun toolIcon(tool: String): ImageVector = when (tool) {
    "command" -> Icons.Default.Terminal
    "fileRead" -> Icons.Default.Description
    "fileChange" -> Icons.Default.Edit
    "search" -> Icons.Default.Search
    "web" -> Icons.Default.Public
    "subagent" -> Icons.Default.SmartToy
    else -> Icons.Default.Build
}

@Composable
private fun ToolRow(item: Item, body: ItemBody.ToolCall, children: List<Item>, childrenOf: (String) -> List<Item>, actions: RowActions, depth: Int, modifier: Modifier) {
    val failed = body.status == "failed"
    Foldable(
        item.id,
        modifier,
        icon = toolIcon(body.tool),
        title = body.title.ifEmpty { body.tool },
        running = body.status == "running",
        titleColor = if (failed) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface,
        status = {
            if (body.added != null || body.removed != null) {
                Text("+${body.added ?: 0}", style = MaterialTheme.typography.labelMedium, color = Color(0xFF2E9E5B), modifier = Modifier.padding(start = 6.dp))
                Text("−${body.removed ?: 0}", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.error, modifier = Modifier.padding(start = 4.dp))
            }
            if (failed) Icon(Icons.Default.Warning, "Failed", tint = MaterialTheme.colorScheme.error, modifier = Modifier.padding(start = 6.dp).size(16.dp))
        },
    ) {
        if (body.input.isNotBlank()) {
            Text("Input", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            CodeBlock(body.input)
        }
        if (body.output.isNotBlank()) {
            Text("Output", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            Clipped(body.output)
        }
        if (children.isNotEmpty()) {
            Text("Its work", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            for (child in children) ItemRow(child, childrenOf(child.id), childrenOf, actions, depth = -1)
        }
        if (body.input.isBlank() && body.output.isBlank() && children.isEmpty()) {
            Text("Nothing went in or came out yet.", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/** Text shown up to [OUTPUT_LINES] lines, with a button for the rest. */
@Composable
private fun Clipped(text: String) {
    var all by remember { mutableStateOf(false) }
    val lines = remember(text) { text.trimEnd('\n').split('\n') }
    if (all || lines.size <= OUTPUT_LINES) CodeBlock(text.trimEnd('\n'))
    else {
        CodeBlock(lines.take(OUTPUT_LINES).joinToString("\n"))
        TextButton(onClick = { all = true }) { Text("Show all ${lines.size} lines") }
    }
}

@Composable
private fun QuestionCard(item: String, body: ItemBody.QuestionBody, actions: RowActions, modifier: Modifier) {
    val pending = body.state == "pending"
    // By question: the labels picked, and free text.
    val picked = remember(item) { mutableStateMapOf<String, Set<String>>() }
    val other = remember(item) { mutableStateMapOf<String, String>() }
    Card(
        modifier.fillMaxWidth().padding(vertical = 6.dp),
        colors = CardDefaults.cardColors(containerColor = if (pending) MaterialTheme.colorScheme.tertiaryContainer else MaterialTheme.colorScheme.surfaceContainer),
    ) {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.AutoMirrored.Filled.Help, null, modifier = Modifier.size(18.dp))
                Text(
                    when (body.state) {
                        "pending" -> "The agent asks"
                        "answered" -> "The agent asked"
                        else -> "The agent asked (cancelled)"
                    },
                    style = MaterialTheme.typography.labelLarge,
                    modifier = Modifier.padding(start = 8.dp),
                )
            }
            for (q in body.questions) {
                if (q.header.isNotBlank()) Text(q.header, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                Text(q.question, style = MaterialTheme.typography.bodyLarge)
                if (!pending) {
                    val answer = body.answers[q.question]
                    Text(
                        if (answer.isNullOrEmpty()) "No answer" else answer.joinToString(", "),
                        style = MaterialTheme.typography.bodyMedium,
                        color = MaterialTheme.colorScheme.primary,
                    )
                    continue
                }
                for (option in q.options) {
                    val chosen = option.label in (picked[q.question] ?: emptySet())
                    Row(
                        Modifier.fillMaxWidth().clickable {
                            val now = picked[q.question] ?: emptySet()
                            picked[q.question] = if (q.multiSelect) (if (chosen) now - option.label else now + option.label) else setOf(option.label)
                            if (!q.multiSelect) other.remove(q.question)
                        },
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        if (q.multiSelect) Checkbox(checked = chosen, onCheckedChange = null) else RadioButton(selected = chosen, onClick = null)
                        Column(Modifier.padding(start = 8.dp, top = 4.dp, bottom = 4.dp)) {
                            Text(option.label, style = MaterialTheme.typography.bodyMedium)
                            if (option.description.isNotBlank()) Text(option.description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
                OutlinedTextField(
                    value = other[q.question] ?: "",
                    onValueChange = {
                        other[q.question] = it
                        if (!q.multiSelect && it.isNotEmpty()) picked.remove(q.question)
                    },
                    label = { Text(if (q.options.isEmpty()) "Your answer" else "Or your own answer") },
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            if (pending) {
                // Each question: its labels, or one free text.
                val answers = body.questions.associate { q ->
                    val free = other[q.question]?.trim().orEmpty()
                    q.question to if (free.isNotEmpty()) listOf(free) else (picked[q.question] ?: emptySet()).toList()
                }
                Button(
                    enabled = answers.values.all { it.isNotEmpty() },
                    onClick = { actions.answerQuestion(item, answers) },
                    modifier = Modifier.align(Alignment.End),
                ) { Text("Answer") }
            }
        }
    }
}

@Composable
private fun ApprovalCard(item: String, body: ItemBody.Approval, actions: RowActions, modifier: Modifier) {
    val pending = body.state == "pending"
    Card(
        modifier.fillMaxWidth().padding(vertical = 6.dp),
        colors = CardDefaults.cardColors(containerColor = if (pending) MaterialTheme.colorScheme.tertiaryContainer else MaterialTheme.colorScheme.surfaceContainer),
    ) {
        Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(
                when (body.state) {
                    "pending" -> "Allow ${body.tool}?"
                    "allowed" -> "${body.tool}: allowed"
                    "denied" -> "${body.tool}: denied"
                    else -> "${body.tool}: cancelled"
                },
                style = MaterialTheme.typography.labelLarge,
            )
            if (body.summary.isNotBlank()) CodeBlock(body.summary)
            if (pending) {
                Row(Modifier.align(Alignment.End), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(onClick = { actions.answerApproval(item, false) }) { Text("Deny") }
                    Button(onClick = { actions.answerApproval(item, true) }) { Text("Allow") }
                }
            }
        }
    }
}
