package org.kapelle.android.ui

import androidx.compose.animation.animateContentSize
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.SmartToy
import androidx.compose.material.icons.filled.Terminal
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import org.kapelle.android.model.NEEDS_USER
import org.kapelle.android.model.Native
import org.kapelle.android.model.TaskState
import org.kapelle.android.protocol.BackgroundTask
import org.kapelle.android.protocol.PcJob
import org.kapelle.android.protocol.SlashCommand

/** How many of a watched job's last lines show, in a box this high. */
private const val JOB_LINES = 10
private val JOB_BOX_HEIGHT = 190.dp

/** The commands `draft` asks for: those whose name starts with what follows its `/`, while it is one word. */
fun matchingCommands(draft: String, commands: List<SlashCommand>): List<SlashCommand> {
    if (!draft.startsWith("/") || draft.any { it.isWhitespace() }) return emptyList()
    val typed = draft.substring(1).lowercase()
    return commands.filter { it.name.lowercase().startsWith(typed) && it.name.lowercase() != typed }
        .sortedBy { it.name.lowercase() }
}

/** The commands the draft could be, above the composer: a tap puts one in. */
@Composable
fun CommandSuggestions(draft: String, commands: List<SlashCommand>, onPick: (SlashCommand) -> Unit) {
    val matching = remember(draft, commands) { matchingCommands(draft, commands) }
    if (matching.isEmpty()) return
    val palette = KapellePalette.colors
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(SwissRadius.Card),
        border = BorderStroke(1.dp, palette.cardBorder),
        shadowElevation = 4.dp,
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
    ) {
        Column(Modifier.heightIn(max = 220.dp).verticalScroll(rememberScrollState())) {
            matching.forEachIndexed { idx, command ->
                if (idx > 0) HorizontalDivider(color = palette.cardBorder, modifier = Modifier.padding(horizontal = 14.dp))
                Column(
                    Modifier
                        .fillMaxWidth()
                        .clickable { onPick(command) }
                        .padding(horizontal = 14.dp, vertical = 10.dp),
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        Text(
                            "/${command.name}",
                            fontFamily = FontFamily.Monospace,
                            style = MaterialTheme.typography.bodyMedium.copy(fontWeight = FontWeight.SemiBold),
                            color = MaterialTheme.colorScheme.primary,
                            maxLines = 1,
                        )
                        if (command.argumentHint.isNotBlank()) {
                            Text(
                                command.argumentHint,
                                fontFamily = FontFamily.Monospace,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                    }
                    if (command.description.isNotBlank()) {
                        Text(
                            command.description,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
    }
}

/**
 * What the thread runs besides its turn, above the composer: its jobs on the machine its project
 * is on (their output followed, or stopped), and what its agent runs in the background.
 */
@Composable
fun WorkPanel(
    jobs: List<PcJob>,
    tasks: List<BackgroundTask>,
    outputs: Map<String, String>,
    machine: String?,
    onWatch: (String, Boolean) -> Unit,
    onStop: (String) -> Unit,
    /** Opens the thread of a task handed to another agent, or stops it. */
    onOpenTask: (String) -> Unit,
    onStopTask: (String) -> Unit,
) {
    if (jobs.isEmpty() && tasks.isEmpty()) return
    val palette = KapellePalette.colors
    var open by rememberSaveable { mutableStateOf(false) }
    val chevronRotation by animateFloatAsState(if (open) 90f else 0f, label = "work-chevron")
    val where = machine ?: "the computer"
    // What waits for the user shows even while the rest is folded.
    val waiting = tasks.filter { it.state == NEEDS_USER }
    val summary = listOfNotNull(
        waiting.size.takeIf { it > 0 }?.let { if (it == 1) "1 waits for you" else "$it wait for you" },
        jobs.size.takeIf { it > 0 }?.let { "$it job${if (it == 1) "" else "s"} on $where" },
        (tasks.size - waiting.size).takeIf { it > 0 }?.let { "$it in the background" },
    ).joinToString(" · ")

    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(SwissRadius.Card),
        border = BorderStroke(1.dp, if (waiting.isNotEmpty()) palette.waitingBorder else palette.working.copy(alpha = 0.4f)),
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 4.dp)
            .animateContentSize(),
    ) {
        Column {
            Row(
                Modifier
                    .fillMaxWidth()
                    .clickable { open = !open }
                    .padding(horizontal = 12.dp, vertical = 9.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 1.75.dp, color = palette.working)
                Text(
                    summary,
                    style = MaterialTheme.typography.labelLarge,
                    color = MaterialTheme.colorScheme.onSurface,
                    modifier = Modifier.weight(1f),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Icon(
                    Icons.Default.ChevronRight,
                    if (open) "Close" else "Open",
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(18.dp).rotate(chevronRotation),
                )
            }
            val shown = if (open) tasks else waiting
            if (!open && shown.isEmpty()) return@Column
            Column(Modifier.heightIn(max = 360.dp).verticalScroll(rememberScrollState())) {
                if (open) for (job in jobs) {
                    HorizontalDivider(color = palette.cardBorder)
                    val watched = job.id in outputs
                    Column(
                        Modifier.padding(start = 12.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Box(
                                Modifier
                                    .size(26.dp)
                                    .clip(RoundedCornerShape(SwissRadius.Tight))
                                    .background(palette.workingContainer),
                                contentAlignment = Alignment.Center,
                            ) {
                                Icon(Icons.Default.Terminal, null, Modifier.size(14.dp), tint = palette.working)
                            }
                            Column(Modifier.weight(1f).padding(start = 10.dp)) {
                                Text(job.label.ifBlank { job.command }, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                if (job.label.isNotBlank() && job.command.isNotBlank()) {
                                    Text(
                                        job.command,
                                        fontFamily = FontFamily.Monospace,
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                            }
                            TextButton(onClick = { onWatch(job.id, !watched) }) { Text(if (watched) "Hide" else "Output") }
                            TextButton(onClick = { onStop(job.id) }) { Text("Stop", color = MaterialTheme.colorScheme.error) }
                        }
                        if (watched) {
                            val text = outputs[job.id].orEmpty()
                            CodeBlock(
                                if (text.isEmpty()) "Waiting for output…" else text.trimEnd('\n').lines().takeLast(JOB_LINES).joinToString("\n"),
                                Modifier.height(JOB_BOX_HEIGHT),
                            )
                        }
                    }
                }
                for (task in shown) {
                    HorizontalDivider(color = palette.cardBorder)
                    val handed = task.kind == "task"
                    Row(
                        Modifier
                            .then(if (handed) Modifier.clickable { onOpenTask(task.id) } else Modifier)
                            .padding(start = 12.dp, end = 8.dp, top = 9.dp, bottom = 9.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Box(
                            Modifier
                                .size(26.dp)
                                .clip(RoundedCornerShape(SwissRadius.Tight))
                                .background(MaterialTheme.colorScheme.secondaryContainer.copy(alpha = 0.6f)),
                            contentAlignment = Alignment.Center,
                        ) {
                            Icon(
                                if (task.kind == "command") Icons.Default.Terminal else Icons.Default.SmartToy,
                                null,
                                Modifier.size(14.dp),
                                tint = MaterialTheme.colorScheme.secondary,
                            )
                        }
                        Column(Modifier.weight(1f)) {
                            Text(
                                listOf(task.agent, task.description).filter { it.isNotBlank() }.joinToString(": ").ifEmpty { task.kind },
                                style = MaterialTheme.typography.bodyMedium,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            val under = listOfNotNull(
                                if (task.state == NEEDS_USER) TaskState.Waiting.words else task.state.takeIf { it.isNotBlank() && it != "running" },
                                task.lastTool.takeIf { it.isNotBlank() }?.let { "last: ${Native.alone(it) ?: it}" },
                            )
                            if (under.isNotEmpty()) {
                                Text(under.joinToString(" · "), style = MaterialTheme.typography.labelSmall, color = if (task.state == NEEDS_USER) palette.waiting else MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1)
                            }
                        }
                        if (handed) {
                            TextButton(onClick = { onOpenTask(task.id) }) { Text("Open") }
                            TextButton(onClick = { onStopTask(task.id) }) { Text("Stop", color = MaterialTheme.colorScheme.error) }
                        }
                    }
                }
            }
        }
    }
}
