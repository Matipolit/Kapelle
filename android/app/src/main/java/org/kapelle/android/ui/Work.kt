package org.kapelle.android.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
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
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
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
    Surface(color = MaterialTheme.colorScheme.surfaceContainerHigh, modifier = Modifier.fillMaxWidth()) {
        Column(Modifier.heightIn(max = 220.dp).verticalScroll(rememberScrollState())) {
            for (command in matching) {
                Column(Modifier.fillMaxWidth().clickable { onPick(command) }.padding(horizontal = 16.dp, vertical = 8.dp)) {
                    Text(
                        "/${command.name}" + if (command.argumentHint.isNotBlank()) " ${command.argumentHint}" else "",
                        fontFamily = FontFamily.Monospace,
                        style = MaterialTheme.typography.bodyMedium,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (command.description.isNotBlank()) {
                        Text(command.description, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 2, overflow = TextOverflow.Ellipsis)
                    }
                }
            }
        }
    }
}

/**
 * What the thread runs besides its turn, above the composer: its jobs on the machine its project
 * is on (their output followed, or stopped), and what its agent runs in the background. One line
 * that opens to the list.
 */
@Composable
fun WorkPanel(
    jobs: List<PcJob>,
    tasks: List<BackgroundTask>,
    outputs: Map<String, String>,
    machine: String?,
    onWatch: (String, Boolean) -> Unit,
    onStop: (String) -> Unit,
) {
    if (jobs.isEmpty() && tasks.isEmpty()) return
    var open by rememberSaveable { mutableStateOf(false) }
    val where = machine ?: "the computer"
    val summary = listOfNotNull(
        jobs.size.takeIf { it > 0 }?.let { "$it job${if (it == 1) "" else "s"} on $where" },
        tasks.size.takeIf { it > 0 }?.let { "$it in the background" },
    ).joinToString(" · ")
    Surface(color = MaterialTheme.colorScheme.surfaceContainer, modifier = Modifier.fillMaxWidth()) {
        Column {
            Row(Modifier.fillMaxWidth().clickable { open = !open }.padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 1.5.dp)
                Text(summary, style = MaterialTheme.typography.labelLarge, modifier = Modifier.weight(1f).padding(start = 10.dp), maxLines = 1, overflow = TextOverflow.Ellipsis)
                Icon(Icons.Default.ChevronRight, if (open) "Close" else "Open", Modifier.size(18.dp).rotate(if (open) 90f else 0f))
            }
            if (!open) return@Column
            Column(Modifier.heightIn(max = 360.dp).verticalScroll(rememberScrollState())) {
                for (job in jobs) {
                    HorizontalDivider()
                    val watched = job.id in outputs
                    Column(Modifier.padding(start = 16.dp, end = 8.dp, top = 6.dp, bottom = 6.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Icon(Icons.Default.Terminal, null, Modifier.size(16.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                            Column(Modifier.weight(1f).padding(start = 8.dp)) {
                                Text(job.label.ifBlank { job.command }, style = MaterialTheme.typography.bodyMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                if (job.label.isNotBlank() && job.command.isNotBlank()) {
                                    Text(job.command, fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                }
                            }
                            TextButton(onClick = { onWatch(job.id, !watched) }) { Text(if (watched) "Hide output" else "Output") }
                            TextButton(onClick = { onStop(job.id) }) { Text("Stop", color = MaterialTheme.colorScheme.error) }
                        }
                        if (watched) {
                            val text = outputs[job.id].orEmpty()
                            // Its last lines, the newest being what matters, in a box that doesn't grow as they come
                            // (the buttons above it stay where they are).
                            CodeBlock(
                                if (text.isEmpty()) "Waiting for output…" else text.trimEnd('\n').lines().takeLast(JOB_LINES).joinToString("\n"),
                                Modifier.height(JOB_BOX_HEIGHT),
                            )
                        }
                    }
                }
                for (task in tasks) {
                    HorizontalDivider()
                    Row(Modifier.padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                        Icon(if (task.kind == "command") Icons.Default.Terminal else Icons.Default.SmartToy, null, Modifier.size(16.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                        Column(Modifier.weight(1f).padding(start = 8.dp)) {
                            Text(
                                listOf(task.agent, task.description).filter { it.isNotBlank() }.joinToString(": ").ifEmpty { task.kind },
                                style = MaterialTheme.typography.bodyMedium,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            val under = listOfNotNull(task.state.takeIf { it.isNotBlank() && it != "running" }, task.lastTool.takeIf { it.isNotBlank() }?.let { "last: $it" })
                            if (under.isNotEmpty()) Text(under.joinToString(" · "), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1)
                        }
                    }
                }
            }
        }
    }
}
