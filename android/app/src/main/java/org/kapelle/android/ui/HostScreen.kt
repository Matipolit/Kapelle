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
import kotlinx.coroutines.delay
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
    val rows = remember(state.projects, state.threads, closedProjects, openSettled) {
        sidebarRows(state.projects, state.threads, closedProjects, openSettled)
    }
    val snackbar = remember { SnackbarHostState() }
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
            if (rows.isEmpty()) {
                Box(Modifier.fillMaxSize().padding(32.dp), contentAlignment = Alignment.Center) {
                    Text("No projects yet: add one on the computer.", color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                return@Column
            }
            LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 96.dp)) {
                items(rows, key = { it.key }) { row ->
                    when (row) {
                        is SideRow.WorkingHeader -> SectionHeader("Working")
                        is SideRow.Working -> ThreadLine(row.thread, row.project, indent = false) { app.openThread(row.thread.id) }
                        is SideRow.ProjectRow -> ProjectLine(
                            row.project,
                            row.open,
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
    LaunchedEffect(link) {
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
fun ProjectLine(project: Project, open: Boolean, onToggle: () -> Unit, onNew: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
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
