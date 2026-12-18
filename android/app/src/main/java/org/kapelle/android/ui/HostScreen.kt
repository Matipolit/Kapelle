package org.kapelle.android.ui

import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Chat
import androidx.compose.material.icons.filled.ExpandLess
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.FilterChip
import androidx.compose.material.icons.filled.CreateNewFolder
import androidx.compose.runtime.rememberCoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.kapelle.android.model.inProfile
import org.kapelle.android.model.profileOf
import org.kapelle.android.model.waitingByProfile
import org.kapelle.android.KapelleApp
import org.kapelle.android.model.Dot
import org.kapelle.android.model.HostSession
import org.kapelle.android.model.HostState
import org.kapelle.android.model.Link
import org.kapelle.android.model.Notice
import org.kapelle.android.model.SideRow
import org.kapelle.android.model.dotOf
import org.kapelle.android.model.sidebarRows
import org.kapelle.android.protocol.Project
import org.kapelle.android.protocol.ThreadView

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HostScreen(app: KapelleApp, session: HostSession) {
    val state by session.state.collectAsState()
    var closedProjects by rememberSaveable { mutableStateOf(setOf<String>()) }
    var openSettled by rememberSaveable { mutableStateOf(setOf<String>()) }
    var adding by rememberSaveable { mutableStateOf(false) }
    val shown = state.shownProfile
    val rows = remember(state.projects, state.threads, state.settings, shown, closedProjects, openSettled) {
        val (projects, threads) = inProfile(state.projects, state.threads, state.profiles, shown)
        sidebarRows(projects, threads, closedProjects, openSettled)
    }
    val snackbar = remember { SnackbarHostState() }
    val scope = rememberCoroutineScope()
    LaunchedEffect(session) {
        session.notices.collect { if (it is Notice.Problem) snackbar.showSnackbar(it.message) }
    }
    Scaffold(
        topBar = {
            TopAppBar(
                navigationIcon = { IconButton(onClick = { app.back() }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
                title = {
                    Column {
                        Text(state.host.name, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(linkText(state), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1)
                    }
                },
                actions = {
                    if (state.link !is Link.Online) IconButton(onClick = { session.reconnectNow() }) { Icon(Icons.Default.Refresh, "Connect now") }
                    if (state.link is Link.Online && state.synced) {
                        IconButton(onClick = { adding = true }) { Icon(Icons.Default.CreateNewFolder, "Add a project") }
                    }
                },
            )
        },
        snackbarHost = { SnackbarHost(snackbar) },
        floatingActionButton = {
            val scratch = state.scratch
            if (scratch != null && state.link is Link.Online) {
                ExtendedFloatingActionButton(onClick = { app.newThread(scratch) }, icon = { Icon(Icons.AutoMirrored.Filled.Chat, null) }, text = { Text("New chat") })
            }
        },
    ) { padding ->
        Column(Modifier.fillMaxSize().padding(top = padding.calculateTopPadding())) {
            LinkBanner(state, onRetry = { session.reconnectNow() })
            if (!state.synced) {
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    if (state.link !is Link.Refused) CircularProgressIndicator()
                }
                return@Column
            }
            if (state.profiles.size > 1) ProfileChips(state, onShow = { app.showProfile(it) })
            UsageMeter(state.usage, state.settings)
            if (rows.isEmpty()) {
                Column(Modifier.fillMaxSize().padding(32.dp), verticalArrangement = Arrangement.Center, horizontalAlignment = Alignment.CenterHorizontally) {
                    Text("No projects yet.", color = MaterialTheme.colorScheme.onSurfaceVariant)
                    if (state.link is Link.Online) TextButton(onClick = { adding = true }) { Text("Add a project") }
                }
            } else LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 96.dp)) {
                items(rows, key = { it.key }) { row ->
                    when (row) {
                        is SideRow.WorkingHeader -> SectionHeader("Working")
                        is SideRow.Working -> ThreadLine(row.thread, row.project, indent = false) { app.openThread(row.thread.id) }
                        is SideRow.ProjectRow -> ProjectLine(
                            row.project,
                            row.open,
                            state,
                            session,
                            onToggle = { closedProjects = if (row.open) closedProjects + row.project.id else closedProjects - row.project.id },
                            onNew = { app.newThread(row.project.id) },
                        )
                        is SideRow.ThreadRow -> ThreadLine(row.thread, null, indent = true) { app.openThread(row.thread.id) }
                        is SideRow.SettledHeader -> SettledLine(row.count, row.open) {
                            openSettled = if (row.open) openSettled - row.project else openSettled + row.project
                        }
                        is SideRow.Settled -> ThreadLine(row.thread, null, indent = true) { app.openThread(row.thread.id) }
                    }
                }
            }
        }
    }
    BatteryAsk(app)
    if (adding) {
        AddProjectDialog(
            session,
            onDone = { folder ->
                adding = false
                scope.launch { snackbar.showSnackbar("Added ${folder.trimEnd('/').substringAfterLast('/')}.") }
            },
            onDismiss = { adding = false },
        )
    }
}

/** The profiles, the one shown picked: a tap shows another. Each says how many of its threads wait for the user. */
@Composable
private fun ProfileChips(state: HostState, onShow: (String) -> Unit) {
    val waiting = remember(state.projects, state.threads, state.settings) { waitingByProfile(state.projects, state.threads, state.profiles) }
    val shown = state.shownProfile
    Row(
        Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        for (profile in state.profiles) {
            val count = waiting[profile.id] ?: 0
            FilterChip(
                selected = profile.id == shown,
                onClick = { onShow(profile.id) },
                label = {
                    Text(profile.name, maxLines = 1)
                    if (count > 0) Text(" · $count waiting", color = waitingColor(), maxLines = 1)
                },
            )
        }
    }
}

fun linkText(state: HostState): String = when (val link = state.link) {
    Link.Idle -> "Not connected"
    is Link.Connecting -> if (state.pairing) "Pairing…" else "Connecting…"
    is Link.Online -> "Connected · Kapelle ${link.version}"
    is Link.Retrying -> "Offline"
    is Link.Refused -> "Refused"
}

@Composable
fun LinkBanner(state: HostState, onRetry: () -> Unit) {
    val link = state.link
    if (link is Link.Online || (link is Link.Connecting && link.attempt <= 1 && !state.synced)) return
    var now by remember { mutableStateOf(System.currentTimeMillis()) }
    // Only a retry's countdown reads the time.
    if (link is Link.Retrying) LaunchedEffect(link) {
        while (true) {
            now = System.currentTimeMillis()
            delay(1000)
        }
    }
    val (text, error) = when (link) {
        is Link.Refused -> "${state.host.name} refused: ${link.reason}" to true
        is Link.Retrying -> {
            val seconds = ((link.at - now) / 1000).coerceAtLeast(0)
            "Can't reach ${state.host.name}: ${link.problem}. Trying again in $seconds s." to false
        }
        is Link.Connecting -> "Connecting to ${state.host.name}…" to false
        else -> "Not connected." to false
    }
    Surface(
        color = if (error) MaterialTheme.colorScheme.errorContainer else MaterialTheme.colorScheme.secondaryContainer,
        modifier = Modifier.fillMaxWidth(),
    ) {
        Row(Modifier.padding(start = 16.dp, end = 8.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(text, style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
            if (link !is Link.Connecting) TextButton(onClick = onRetry) { Text(if (link is Link.Refused) "Try again" else "Now") }
        }
    }
}

@Composable
fun SectionHeader(title: String) {
    Text(
        title,
        style = MaterialTheme.typography.labelLarge,
        color = MaterialTheme.colorScheme.primary,
        modifier = Modifier.padding(start = 16.dp, top = 16.dp, bottom = 4.dp),
    )
}

@Composable
fun LetterTile(title: String, color: Int?, size: Int = 28) {
    Box(
        Modifier.size(size.dp).background(projectColor(color), RoundedCornerShape((size / 5).dp)),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            title.trim().firstOrNull()?.uppercase() ?: "?",
            color = Color.White,
            fontWeight = FontWeight.Bold,
            fontSize = (size * 0.5).sp,
        )
    }
}

@Composable
fun ProjectLine(project: Project, open: Boolean, state: HostState, session: HostSession, onToggle: () -> Unit, onNew: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    // The dialog open from its menu: rename, colour, move or remove.
    var asking by remember { mutableStateOf<String?>(null) }
    when (asking) {
        "rename" -> RenameDialog("Rename project", project.title, onRename = {
            session.renameProject(project.id, it)
            asking = null
        }, onDismiss = { asking = null })
        "colour" -> ColourDialog(project.color, onPick = {
            session.setProjectColor(project.id, it)
            asking = null
        }, onDismiss = { asking = null })
        "move" -> ProfileDialog("Move to profile", state.profiles, profileOf(state.profiles, project), onPick = {
            session.moveProject(project.id, it)
            asking = null
        }, onDismiss = { asking = null })
        "remove" -> ConfirmDialog(
            "Remove ${project.title}?",
            "Its threads are deleted from Kapelle. The folder and its files stay as they are.",
            "Remove",
            onConfirm = {
                session.removeProject(project.id)
                asking = null
            },
            onDismiss = { asking = null },
        )
    }
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onToggle).padding(start = 16.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        LetterTile(if (project.scratch) "Chats" else project.title, if (project.scratch) null else project.color)
        Text(
            if (project.scratch) "Chats" else project.title,
            style = MaterialTheme.typography.titleSmall,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(start = 12.dp).weight(1f),
        )
        Icon(if (open) Icons.Default.ExpandLess else Icons.Default.ExpandMore, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Box {
            IconButton(onClick = { menu = true }) { Icon(Icons.Default.MoreVert, "Project menu") }
            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                DropdownMenuItem(text = { Text(if (project.scratch) "New chat" else "New thread") }, onClick = {
                    menu = false
                    onNew()
                })
                // Scratch is Kapelle's own: it can't be renamed or removed.
                if (!project.scratch) {
                    val online = state.link is Link.Online
                    for ((key, label) in listOfNotNull("rename" to "Rename", "colour" to "Colour", ("move" to "Move to profile").takeIf { state.profiles.size > 1 }, "remove" to "Remove")) {
                        DropdownMenuItem(text = { Text(label) }, enabled = online, onClick = {
                            menu = false
                            asking = key
                        })
                    }
                }
            }
        }
    }
}

@Composable
fun SettledLine(count: Int, open: Boolean, onToggle: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onToggle).padding(start = 56.dp, end = 16.dp, top = 8.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text("Settled ($count)", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.weight(1f))
        Icon(if (open) Icons.Default.ExpandLess else Icons.Default.ExpandMore, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
fun StateDot(dot: Dot, modifier: Modifier = Modifier) {
    val size = 10.dp
    when (dot) {
        Dot.Working -> {
            val pulse = rememberInfiniteTransition(label = "working")
            val alpha by pulse.animateFloat(0.35f, 1f, infiniteRepeatable(tween(900), RepeatMode.Reverse), label = "alpha")
            Box(modifier.size(size).alpha(alpha).background(MaterialTheme.colorScheme.primary, CircleShape))
        }
        Dot.Waiting -> Box(modifier.size(size).background(waitingColor(), CircleShape))
        Dot.Failed -> Box(modifier.size(size).background(MaterialTheme.colorScheme.error, CircleShape))
        Dot.Active -> Box(modifier.size(size).border(1.5.dp, MaterialTheme.colorScheme.outline, CircleShape))
        Dot.Settled -> Box(modifier.size(size).background(MaterialTheme.colorScheme.outlineVariant, CircleShape))
    }
}

fun dotLabel(dot: Dot): String = when (dot) {
    Dot.Waiting -> "waiting for you"
    Dot.Working -> "working"
    Dot.Failed -> "failed"
    Dot.Active -> "active"
    Dot.Settled -> "settled"
}

@Composable
fun ThreadLine(thread: ThreadView, project: Project?, indent: Boolean, onClick: () -> Unit) {
    val dot = dotOf(thread)
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).padding(start = if (indent) 18.dp else 16.dp, end = 16.dp, top = 8.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.width(30.dp), contentAlignment = Alignment.Center) { StateDot(dot) }
        Column(Modifier.padding(start = 6.dp).weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
            Text(
                thread.title,
                style = MaterialTheme.typography.bodyLarge,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                color = if (dot == Dot.Settled) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
            )
            val under = listOfNotNull(
                project?.let { if (it.scratch) "Chats" else it.title },
                if (dot == Dot.Waiting) "waiting for you" else null,
                if (thread.jobsRunning > 0) "${thread.jobsRunning} job${if (thread.jobsRunning == 1) "" else "s"}" else null,
            )
            if (under.isNotEmpty()) {
                Text(
                    under.joinToString(" · "),
                    style = MaterialTheme.typography.bodySmall,
                    color = if (dot == Dot.Waiting) waitingColor() else MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                )
            }
        }
    }
}

/**
 * Asks once, while staying connected, to let the app off battery optimization: Android's own way
 * for a messaging app that has no Google push (as Signal does without it). Samsung's sleeping apps
 * are a list of its own, which only its settings change.
 */
@Composable
private fun BatteryAsk(app: KapelleApp) {
    val settings by app.settings.collectAsState()
    val context = androidx.compose.ui.platform.LocalContext.current
    val power = remember { context.getSystemService(android.os.PowerManager::class.java) }
    if (!settings.stayConnected || settings.askedBattery || power.isIgnoringBatteryOptimizations(context.packageName)) return
    androidx.compose.material3.AlertDialog(
        onDismissRequest = { app.askedBattery() },
        title = { Text("Stay connected in the background") },
        text = {
            Text(
                "To tell you when a thread wants you, the app keeps its connection while it's away. " +
                    "Let it run without battery restrictions, or Android may still cut it off.\n\n" +
                    "On a Samsung phone, also keep Kapelle out of Settings → Battery → Background usage limits → Sleeping and Deep sleeping apps.",
            )
        },
        confirmButton = {
            TextButton(onClick = {
                app.askedBattery()
                runCatching {
                    context.startActivity(
                        android.content.Intent(android.provider.Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, android.net.Uri.parse("package:${context.packageName}")),
                    )
                }
            }) { Text("Allow") }
        },
        dismissButton = { TextButton(onClick = { app.askedBattery() }) { Text("Not now") } },
    )
}
