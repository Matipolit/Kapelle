package org.kapelle.android.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowForward
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.ArrowUpward
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Folder
import androidx.compose.material.icons.filled.Home
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import org.kapelle.android.model.HostSession

/** The folder above `path`: `/` at the top. */
fun parentFolder(path: String): String {
    val trimmed = path.trimEnd('/')
    val cut = trimmed.substringBeforeLast('/', "")
    return cut.ifEmpty { "/" }
}

/**
 * Adds a project: a folder on the host, or on one of its machines, browsed from its home folder
 * or typed; it goes into the profile shown. With `several` computers it says on which.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun AddProjectDialog(session: HostSession, several: Boolean, onDone: (String) -> Unit, onDismiss: () -> Unit) {
    val state by session.state.collectAsState()
    val palette = KapellePalette.colors
    var machine by rememberSaveable { mutableStateOf("") }
    var typed by rememberSaveable { mutableStateOf("") }
    var hidden by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(machine) { session.browse(machine, "") }
    val close = {
        session.stopBrowsing()
        onDismiss()
    }
    Dialog(onDismissRequest = close, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        val browsing = state.browsing
        val answer = browsing?.answer
        // The folder listed; where none could be (an older host), the full path typed.
        val path = answer?.path?.takeIf { it.isNotEmpty() } ?: typed.trim().takeIf { answer?.problem != null && it.startsWith("/") }
        Scaffold(
            containerColor = MaterialTheme.colorScheme.background,
            topBar = {
                Column {
                    TopAppBar(
                        colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.background),
                        navigationIcon = { IconButton(onClick = close) { Icon(Icons.Default.Close, "Cancel") } },
                        title = { Text(if (several) "Add a project on ${state.host.name}" else "Add a project", style = MaterialTheme.typography.titleLarge) },
                    )
                    HorizontalDivider(color = palette.cardBorder.copy(alpha = 0.65f))
                }
            },
            bottomBar = {
                Column(
                    Modifier
                        .fillMaxWidth()
                        .background(palette.dockSurface)
                        .navigationBarsPadding()
                        .imePadding(),
                ) {
                    HorizontalDivider(color = palette.cardBorder)
                    Row(
                        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(12.dp),
                    ) {
                        Column(Modifier.weight(1f)) {
                            Text(
                                "Selected folder",
                                style = MaterialTheme.typography.labelSmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                            Text(
                                path ?: "No folder chosen",
                                style = MaterialTheme.typography.bodySmall,
                                fontFamily = FontFamily.Monospace,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        Button(
                            enabled = path != null,
                            shape = RoundedCornerShape(SwissRadius.Tight),
                            onClick = {
                                val folder = path ?: return@Button
                                session.addProject(folder, machine.ifEmpty { null })
                                session.stopBrowsing()
                                onDone(folder)
                            },
                        ) { Text("Add folder") }
                    }
                }
            },
        ) { padding ->
            Column(Modifier.fillMaxSize().padding(padding)) {
                if (state.machines.isNotEmpty()) {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .horizontalScroll(rememberScrollState())
                            .padding(horizontal = 16.dp, vertical = 8.dp),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        MachineChip(state.host.name, selected = machine == "") { machine = "" }
                        for (m in state.machines) {
                            MachineChip(
                                label = if (m.connected) m.name else "${m.name} (offline)",
                                selected = machine == m.name,
                            ) { machine = m.name }
                        }
                    }
                }
                OutlinedTextField(
                    value = typed,
                    onValueChange = { typed = it },
                    singleLine = true,
                    shape = RoundedCornerShape(SwissRadius.Tight),
                    label = { Text("Go to a folder") },
                    placeholder = { Text("~/work or /srv/project") },
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Go, autoCorrectEnabled = false),
                    keyboardActions = KeyboardActions(onGo = { if (typed.isNotBlank()) session.browse(machine, typed.trim()) }),
                    trailingIcon = {
                        IconButton(enabled = typed.isNotBlank(), onClick = { session.browse(machine, typed.trim()) }) {
                            Icon(Icons.AutoMirrored.Filled.ArrowForward, "Go")
                        }
                    },
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp),
                )
                Surface(
                    color = MaterialTheme.colorScheme.surfaceContainerLow,
                    shape = RoundedCornerShape(SwissRadius.Card),
                    border = BorderStroke(1.dp, palette.cardBorder),
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp),
                ) {
                    Row(
                        Modifier.fillMaxWidth().padding(horizontal = 6.dp, vertical = 4.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        IconButton(onClick = { session.browse(machine, "") }) {
                            Icon(Icons.Default.Home, "Home folder", tint = MaterialTheme.colorScheme.primary)
                        }
                        IconButton(enabled = path != null && path != "/", onClick = { path?.let { session.browse(machine, parentFolder(it)) } }) {
                            Icon(Icons.Default.ArrowUpward, "Up")
                        }
                        Text(
                            "Show hidden",
                            style = MaterialTheme.typography.labelLarge,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            modifier = Modifier.weight(1f).padding(start = 8.dp),
                            maxLines = 1,
                        )
                        SwissSwitch(checked = hidden, onCheckedChange = { hidden = it }, modifier = Modifier.padding(end = 8.dp))
                    }
                }
                Box(Modifier.weight(1f).fillMaxWidth()) {
                    when {
                        answer == null -> CircularProgressIndicator(Modifier.align(Alignment.Center))
                        answer.problem != null -> Text(
                            folderProblem(answer.problem, machine),
                            color = MaterialTheme.colorScheme.error,
                            style = MaterialTheme.typography.bodyMedium,
                            modifier = Modifier.align(Alignment.Center).padding(32.dp),
                        )
                        else -> {
                            val shown = answer.folders.filter { hidden || !it.startsWith(".") }
                            if (shown.isEmpty()) {
                                Text(
                                    "No subfolders here.",
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    style = MaterialTheme.typography.bodyMedium,
                                    modifier = Modifier.align(Alignment.Center).padding(32.dp),
                                )
                            } else {
                                key(answer.path) {
                                    LazyColumn(
                                        Modifier.fillMaxSize(),
                                        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 8.dp),
                                        verticalArrangement = Arrangement.spacedBy(4.dp),
                                    ) {
                                        items(shown, key = { it }) { name ->
                                            Surface(
                                                color = MaterialTheme.colorScheme.surfaceContainerLow,
                                                shape = RoundedCornerShape(SwissRadius.Tight),
                                                border = BorderStroke(1.dp, palette.cardBorder),
                                                modifier = Modifier
                                                    .fillMaxWidth()
                                                    .clip(RoundedCornerShape(SwissRadius.Tight))
                                                    .clickable { session.browse(machine, answer.path.trimEnd('/') + "/" + name) },
                                            ) {
                                                Row(
                                                    Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                                                    verticalAlignment = Alignment.CenterVertically,
                                                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                                                ) {
                                                    Icon(Icons.Default.Folder, null, Modifier.size(18.dp), tint = MaterialTheme.colorScheme.primary)
                                                    Text(
                                                        name,
                                                        style = MaterialTheme.typography.bodyLarge,
                                                        maxLines = 1,
                                                        overflow = TextOverflow.Ellipsis,
                                                        modifier = Modifier.weight(1f),
                                                    )
                                                    Icon(
                                                        Icons.AutoMirrored.Filled.KeyboardArrowRight,
                                                        null,
                                                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                                        modifier = Modifier.size(18.dp),
                                                    )
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun MachineChip(label: String, selected: Boolean, onClick: () -> Unit) {
    val palette = KapellePalette.colors
    Surface(
        color = if (selected) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(SwissRadius.Tight),
        border = BorderStroke(1.dp, if (selected) MaterialTheme.colorScheme.primary.copy(alpha = 0.7f) else palette.cardBorder),
        modifier = Modifier.clip(RoundedCornerShape(SwissRadius.Tight)).clickable(onClick = onClick),
    ) {
        Text(
            label,
            style = MaterialTheme.typography.labelLarge,
            color = if (selected) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
            maxLines = 1,
        )
    }
}

/** What a listing's problem says; an older host doesn't list its own folders, but takes one typed. */
private fun folderProblem(problem: String, machine: String): String =
    if (machine.isEmpty() && problem.startsWith("No machine is named")) {
        "This Kapelle is too old to list its own folders. Update it, or type a folder's full path above."
    } else problem
