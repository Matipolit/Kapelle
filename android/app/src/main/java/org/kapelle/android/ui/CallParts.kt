package org.kapelle.android.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalUriHandler
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import org.kapelle.android.model.Field
import org.kapelle.android.model.FoundLink
import org.kapelle.android.model.Part
import org.kapelle.android.model.Shown
import org.kapelle.android.model.Step
import org.kapelle.android.model.StepState
import org.kapelle.android.model.cutFields
import org.kapelle.android.model.jsonOf
import org.kapelle.android.model.shownOf
import org.kapelle.android.protocol.ItemBody

/** More than this in and out of a call is worked out off the screen's thread. */
private const val SMALL_CALL = 16 * 1024

/** What working a call out gave: its parts, or null when they can't be had. */
class WorkedCall(val shown: Shown?)

/** An opened call's parts, worked out once for what it holds; null while a big one is being worked out. */
@Composable
fun workedOut(body: ItemBody.ToolCall): WorkedCall? =
    if (body.input.length + body.output.length <= SMALL_CALL) {
        remember(body.tool, body.title, body.input, body.output) { WorkedCall(shownOf(body)) }
    } else {
        produceState<WorkedCall?>(null, body.tool, body.title, body.input, body.output) {
            value = withContext(Dispatchers.Default) { WorkedCall(shownOf(body)) }
        }.value
    }

/** One part of an opened call; `lang`: the language of the file it is about. */
@Composable
fun CallPart(part: Part, lang: String) {
    when (part) {
        is Part.Line -> SelectionContainer { QuietLine(part) }
        is Part.Code -> Clipped(part.text, lang = part.lang, wrap = true)
        is Part.Diff -> {
            OverlineLabel(part.title.uppercase().replace(", ", " · "))
            Clipped(part.text, diff = true, lang = lang)
        }
        is Part.Text -> {
            OverlineLabel(part.title.uppercase())
            Clipped(part.text, wrap = true)
        }
        is Part.Fields -> {
            OverlineLabel(part.title.uppercase())
            var all by remember { mutableStateOf(false) }
            val (kept, hidden) = remember(part, all) { cutFields(part.fields, if (all) Int.MAX_VALUE else OUTPUT_LINES) }
            SelectionContainer { FieldList(kept, 0) }
            ShowAll(hidden) { all = true }
        }
        is Part.Links -> Listed(part.title, part.links) { FoundLinkRow(it) }
        is Part.Steps -> Listed(part.title, part.steps) { StepRow(it) }
    }
}

@Composable
private fun <T> Listed(title: String, things: List<T>, row: @Composable (T) -> Unit) {
    var all by remember { mutableStateOf(false) }
    OverlineLabel(title.uppercase())
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        for (thing in if (all) things else things.take(OUTPUT_LINES)) row(thing)
    }
    ShowAll(if (all) 0 else things.size - OUTPUT_LINES) { all = true }
}

@Composable
private fun ShowAll(hidden: Int, onAll: () -> Unit) {
    if (hidden > 0) TextButton(onClick = onAll) { Text("Show all ($hidden more ${if (hidden == 1) "line" else "lines"})") }
}

/** What the call is for, and its options after it, dim. */
@Composable
private fun QuietLine(line: Part.Line) {
    val plain = MaterialTheme.colorScheme.onSurface
    Text(
        buildAnnotatedString {
            if (line.said.isNotEmpty()) withStyle(SpanStyle(color = plain)) { append(line.said) }
            if (line.said.isNotEmpty() && line.options.isNotEmpty()) append(" · ")
            append(line.options.joinToString(" · "))
        },
        style = MaterialTheme.typography.bodySmall.copy(fontSize = 13.sp, lineHeight = 18.sp),
        color = MaterialTheme.colorScheme.onSurfaceVariant,
    )
}

/** The fields from `depth` on, those under each group beside a hairline; the labels of one depth as wide as the widest, within reason. */
@Composable
private fun FieldList(fields: List<Field>, depth: Int) {
    val style = MaterialTheme.typography.bodySmall.copy(fontSize = 13.sp, lineHeight = 18.sp)
    val dim = MaterialTheme.colorScheme.onSurfaceVariant
    val widest = fields.filter { it.depth == depth && (it.value.kind == "plain" || it.value.kind == "none") }.maxOfOrNull { it.label.length } ?: 0
    val width = (widest * 7.4f).coerceAtMost(132f).dp
    Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        var at = 0
        while (at < fields.size) {
            val field = fields[at++]
            when (field.value.kind) {
                "group" -> {
                    var end = at
                    while (end < fields.size && fields[end].depth > depth) end++
                    Text(field.label, style = style, color = dim)
                    if (end > at) {
                        Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min).padding(start = 3.dp)) {
                            Box(Modifier.width(1.dp).fillMaxHeight().background(MaterialTheme.colorScheme.outlineVariant))
                            Box(Modifier.weight(1f).padding(start = 12.dp)) { FieldList(fields.subList(at, end), depth + 1) }
                        }
                    }
                    at = end
                }
                "block" -> {
                    if (field.label.isNotEmpty()) Text(field.label, style = style, color = dim)
                    CodeBlock(field.value.text, wrap = true)
                }
                else -> Row(horizontalArrangement = Arrangement.spacedBy(14.dp)) {
                    if (field.label.isNotEmpty()) Text(field.label, Modifier.width(width), style = style, color = dim)
                    val none = field.value.kind == "none"
                    Text(
                        if (none) "none" else field.value.text,
                        Modifier.weight(1f),
                        style = style,
                        color = if (none) dim.copy(alpha = 0.65f) else MaterialTheme.colorScheme.onSurface,
                    )
                }
            }
        }
    }
}

/** One of a search's results: its title over its site; a tap opens it, unless its address isn't the web's. */
@Composable
private fun FoundLinkRow(link: FoundLink) {
    val opener = LocalUriHandler.current
    val web = link.url.startsWith("https://", ignoreCase = true) || link.url.startsWith("http://", ignoreCase = true)
    Column(Modifier.fillMaxWidth().then(if (web) Modifier.clickable { runCatching { opener.openUri(link.url) } } else Modifier).padding(vertical = 2.dp)) {
        Text(
            link.title,
            style = MaterialTheme.typography.bodySmall.copy(fontSize = 13.sp, lineHeight = 18.sp),
            color = if (web) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface,
        )
        Text(link.site, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

/** A step of an agent's plan: done, the one it is at, or one to come. */
@Composable
private fun StepRow(step: Step) {
    val palette = KapellePalette.colors
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        Box(Modifier.size(width = 14.dp, height = 18.dp), contentAlignment = Alignment.Center) {
            when (step.state) {
                StepState.Done -> Icon(Icons.Default.Check, "Done", Modifier.size(14.dp), tint = palette.online)
                StepState.Now -> Box(Modifier.size(7.dp).background(palette.working, CircleShape))
                StepState.Next -> Box(Modifier.size(7.dp).border(1.dp, MaterialTheme.colorScheme.outline, CircleShape))
            }
        }
        Text(
            step.title,
            style = MaterialTheme.typography.bodySmall.copy(fontSize = 13.sp, lineHeight = 18.sp),
            color = if (step.state == StepState.Next) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
        )
    }
}

/** "Copy as JSON" at the end of an opened call: what was sent and what came back, as they were. */
@Composable
fun CopyCall(body: ItemBody.ToolCall) {
    val clipboard = LocalClipboardManager.current
    var copied by remember { mutableStateOf(false) }
    LaunchedEffect(copied) {
        if (copied) {
            delay(1500)
            copied = false
        }
    }
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
        TextButton(onClick = {
            clipboard.setText(AnnotatedString(jsonOf(body)))
            copied = true
        }) {
            Text(
                if (copied) "Copied" else "Copy as JSON",
                style = MaterialTheme.typography.labelSmall,
                color = if (copied) KapellePalette.colors.online else MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}
