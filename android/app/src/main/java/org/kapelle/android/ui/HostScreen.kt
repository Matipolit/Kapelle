package org.kapelle.android.ui

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Chat
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ChevronRight
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.CloudOff
import androidx.compose.material.icons.filled.CreateNewFolder
import androidx.compose.material.icons.filled.ErrorOutline
import androidx.compose.material.icons.filled.ExpandMore
import androidx.compose.material.icons.filled.FolderOpen
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material.icons.filled.Sync
import androidx.compose.material.icons.filled.Terminal
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.draw.scale
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.kapelle.android.KapelleApp
import org.kapelle.android.model.Dot
import org.kapelle.android.model.HostSession
import org.kapelle.android.model.HostState
import org.kapelle.android.model.HostStop
import org.kapelle.android.model.Link
import org.kapelle.android.model.ListRow
import org.kapelle.android.model.Notice
import org.kapelle.android.model.RESTART_SHOWN_MS
import org.kapelle.android.model.Reach
import org.kapelle.android.model.SideRow
import org.kapelle.android.model.ThreadRef
import org.kapelle.android.model.dotOf
import org.kapelle.android.model.foldKey
import org.kapelle.android.model.listRows
import org.kapelle.android.model.listed
import org.kapelle.android.model.profileOf
import org.kapelle.android.model.reach
import org.kapelle.android.model.waitingByProfile
import org.kapelle.android.protocol.Project
import org.kapelle.android.protocol.ThreadView

/**
 * The threads of every computer: those that work on any on top, then a section for each. With one
 * paired computer it is that computer's own screen, with nothing said of sections.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ThreadsScreen(app: KapelleApp) {
    val sessions by app.computers.sessions.collectAsState()
    val listed by app.computers.listed.collectAsState(sessions.map { it.state.value.listed })
    // A computer just removed is in neither.
    val computers = listed.filter { state -> sessions.any { it.host.key == state.host.key } }
    val only = computers.singleOrNull()
    val byKey = computers.associateBy { it.host.key }
    val palette = KapellePalette.colors
    var closedProjects by rememberSaveable { mutableStateOf(setOf<String>()) }
    var openSettled by rememberSaveable { mutableStateOf(setOf<String>()) }
    /** The key of the computer a project is being added on. */
    var adding by rememberSaveable { mutableStateOf<String?>(null) }
    /** What the list is narrowed to; null while the filter is put away. */
    var filter by rememberSaveable { mutableStateOf<String?>(null) }
    val rows = remember(computers, closedProjects, openSettled, filter) { listRows(computers, closedProjects, openSettled, filter ?: "") }
    BackHandler(enabled = filter != null) { filter = null }
    val snackbar = remember { SnackbarHostState() }
    val scope = rememberCoroutineScope()
    for (session in sessions) key(session) {
        val name = session.host.name.takeIf { sessions.size > 1 }
        LaunchedEffect(session, name) {
            session.notices.collect { if (it is Notice.Problem) snackbar.showSnackbar(listOfNotNull(name, it.message).joinToString(": ")) }
        }
    }
    fun retry(host: String) = app.computers.session(host)?.reconnectNow()
    /** Does `then` with the computer `row` is of, if it is there. */
    fun on(row: ListRow, then: () -> Unit) {
        if (row.away) scope.launch {
            snackbar.currentSnackbarData?.dismiss()
            snackbar.showSnackbar("${row.computer} isn't reachable.")
        } else then()
    }
    fun open(row: ListRow, thread: String) = on(row) { app.openThread(ThreadRef(row.host, thread)) }

    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        topBar = {
            Column {
                TopAppBar(
                    colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.background),
                    navigationIcon = {
                        if (filter != null) IconButton(onClick = { filter = null }) {
                            Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back")
                        } else if (only?.pairing == true) IconButton(onClick = { app.dropPairing(only.host.key) }) {
                            Icon(Icons.Default.Close, "Dismiss")
                        }
                    },
                    title = {
                        val words = filter
                        if (words != null) {
                            FilterField(words, onChange = { filter = it })
                        } else {
                            Column(verticalArrangement = Arrangement.spacedBy(1.dp)) {
                                Text(
                                    only?.host?.name ?: "Kapelle",
                                    style = MaterialTheme.typography.titleLarge,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Row(
                                    verticalAlignment = Alignment.CenterVertically,
                                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                                ) {
                                    only?.let { ConnectionDot(it) }
                                    Text(
                                        only?.let(::linkText) ?: connectedText(computers),
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                        maxLines = 1,
                                        overflow = TextOverflow.Ellipsis,
                                    )
                                }
                            }
                        }
                    },
                    actions = {
                        if (filter == null) {
                            if (only != null && only.link !is Link.Online) {
                                IconButton(onClick = { retry(only.host.key) }) {
                                    Icon(Icons.Default.Refresh, "Connect now")
                                }
                            }
                            if (computers.any { it.synced }) {
                                IconButton(onClick = { filter = "" }) {
                                    Icon(Icons.Default.Search, "Filter threads")
                                }
                            }
                            if (only != null && only.link is Link.Online && only.synced) {
                                IconButton(onClick = { adding = only.host.key }) {
                                    Icon(Icons.Default.CreateNewFolder, "Add a project")
                                }
                            }
                            IconButton(onClick = { app.showComputers() }) {
                                Icon(Icons.Default.Settings, "Computers and settings")
                            }
                        } else if (filter!!.isNotEmpty()) {
                            IconButton(onClick = { filter = "" }) {
                                Icon(Icons.Default.Close, "Clear")
                            }
                        }
                    },
                )
                HorizontalDivider(color = palette.cardBorder.copy(alpha = 0.65f))
            }
        },
        snackbarHost = { SnackbarHost(snackbar) },
        floatingActionButton = {
            NewChatButton(computers) { state -> state.scratch?.let { app.newThread(state.host.key, it) } }
        },
    ) { padding ->
        Column(Modifier.fillMaxSize().padding(top = padding.calculateTopPadding())) {
            if (only != null) {
                LinkBanner(only, onRetry = { retry(only.host.key) })
                if (!only.synced) {
                    Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        if (only.link !is Link.Refused) {
                            Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
                                CircularProgressIndicator(strokeWidth = 2.5.dp)
                                Text(
                                    linkText(only),
                                    style = MaterialTheme.typography.bodyMedium,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                )
                            }
                        }
                    }
                    return@Column
                }
                if (only.profiles.size > 1) ProfileChips(only, onShow = { app.showProfile(only.host.key, it) })
                UsageMeter(only.usage, only.settings)
            }
            if (rows.isEmpty() && !filter.isNullOrBlank()) {
                Column(
                    Modifier.fillMaxSize().padding(32.dp),
                    verticalArrangement = Arrangement.Center,
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Icon(Icons.Default.Search, null, Modifier.size(36.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.5f))
                    Spacer(Modifier.height(10.dp))
                    Text(
                        "No threads match “${filter!!.trim()}”",
                        style = MaterialTheme.typography.titleSmall,
                        textAlign = TextAlign.Center,
                    )
                    Spacer(Modifier.height(4.dp))
                    Text(
                        "Try another word from a thread or project title.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                    )
                }
            } else if (rows.isEmpty() && only != null) {
                Column(
                    Modifier.fillMaxSize().padding(32.dp),
                    verticalArrangement = Arrangement.Center,
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    Box(
                        Modifier
                            .size(60.dp)
                            .clip(RoundedCornerShape(SwissRadius.Modal))
                            .background(MaterialTheme.colorScheme.surfaceContainerLow)
                            .border(1.dp, palette.cardBorder, RoundedCornerShape(SwissRadius.Modal)),
                        contentAlignment = Alignment.Center,
                    ) {
                        Icon(Icons.Default.FolderOpen, null, Modifier.size(28.dp), tint = MaterialTheme.colorScheme.primary)
                    }
                    Spacer(Modifier.height(14.dp))
                    Text("No projects yet", style = MaterialTheme.typography.titleMedium)
                    Spacer(Modifier.height(4.dp))
                    Text(
                        "Add a folder from ${only.host.name} to start working with agents.",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        textAlign = TextAlign.Center,
                    )
                    if (only.link is Link.Online) {
                        Spacer(Modifier.height(16.dp))
                        Button(onClick = { adding = only.host.key }, shape = RoundedCornerShape(SwissRadius.Tight)) {
                            Icon(Icons.Default.CreateNewFolder, null, Modifier.size(18.dp))
                            Spacer(Modifier.width(8.dp))
                            Text("Add a project")
                        }
                    }
                }
            } else {
                LazyColumn(
                    Modifier.fillMaxSize(),
                    contentPadding = PaddingValues(top = 4.dp, bottom = 104.dp),
                ) {
                    itemsIndexed(rows, key = { _, it -> it.key }) { idx, at ->
                        // Greyed: nothing of a computer that isn't there can be opened.
                        Box(if (at.away && at.row != SideRow.Computer) Modifier.alpha(0.45f) else Modifier) {
                            when (val row = at.row) {
                                is SideRow.WorkingHeader -> SectionHeader("ACTIVE NOW", badge = row.count)
                                is SideRow.Working -> WorkingThreadCard(row.thread, row.project, at.computer) { open(at, row.thread.id) }
                                SideRow.Computer -> byKey[at.host]?.let { state ->
                                    ComputerHeader(
                                        state,
                                        divided = idx > 0,
                                        brief = !filter.isNullOrBlank(),
                                        onRetry = { retry(at.host) },
                                        onAdd = { adding = at.host },
                                        onProfile = { app.showProfile(at.host, it) },
                                        onDrop = { app.dropPairing(at.host) },
                                    )
                                }
                                SideRow.NoProjects -> Text(
                                    "No projects yet",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.padding(horizontal = 16.dp, vertical = 6.dp),
                                )
                                is SideRow.ProjectRow -> Column {
                                    if (idx > 0 && rows[idx - 1].row != SideRow.Computer) {
                                        HorizontalDivider(
                                            color = palette.cardBorder.copy(alpha = 0.75f),
                                            modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 8.dp, bottom = 4.dp),
                                        )
                                    }
                                    val state = byKey[at.host]
                                    val session = app.computers.session(at.host)
                                    val fold = foldKey(at.host, row.project.id)
                                    if (state != null && session != null) ProjectLine(
                                        row.project,
                                        row.open,
                                        state,
                                        session,
                                        onToggle = { closedProjects = if (row.open) closedProjects + fold else closedProjects - fold },
                                        onNew = { on(at) { app.newThread(at.host, row.project.id) } },
                                    )
                                }
                                is SideRow.ThreadRow -> ThreadLine(row.thread, null, indent = true) { open(at, row.thread.id) }
                                is SideRow.SettledHeader -> SettledLine(row.count, row.open) {
                                    val fold = foldKey(at.host, row.project)
                                    openSettled = if (row.open) openSettled - fold else openSettled + fold
                                }
                                is SideRow.Settled -> ThreadLine(row.thread, null, indent = true) { open(at, row.thread.id) }
                            }
                        }
                    }
                }
            }
        }
    }
    BatteryAsk(app)
    adding?.let { host -> app.computers.session(host) }?.let { session ->
        AddProjectDialog(
            session,
            several = only == null,
            onDone = { folder ->
                adding = null
                scope.launch { snackbar.showSnackbar("Added ${folder.trimEnd('/').substringAfterLast('/')}.") }
            },
            onDismiss = { adding = null },
        )
    }
}

/** How many of several computers are connected. */
fun connectedText(computers: List<HostState>): String {
    val on = computers.count { it.link is Link.Online }
    return if (on == computers.size) "$on computers connected" else "$on of ${computers.size} computers connected"
}

/** Begins a scratch chat: with several computers, on the one picked of those that are there. */
@Composable
private fun NewChatButton(computers: List<HostState>, onNew: (HostState) -> Unit) {
    val there = computers.filter { it.scratch != null && it.link is Link.Online }
    if (there.isEmpty()) return
    var picking by remember { mutableStateOf(false) }
    Box {
        ExtendedFloatingActionButton(
            onClick = { if (computers.size == 1) onNew(there.single()) else picking = true },
            containerColor = MaterialTheme.colorScheme.primary,
            contentColor = MaterialTheme.colorScheme.onPrimary,
            shape = RoundedCornerShape(SwissRadius.Card),
            icon = { Icon(Icons.AutoMirrored.Filled.Chat, null) },
            text = { Text("New chat", fontWeight = FontWeight.SemiBold) },
        )
        SwissDropdownMenu(expanded = picking, onDismissRequest = { picking = false }) {
            for (state in there) DropdownMenuItem(text = { Text("On ${state.host.name}") }, onClick = {
                picking = false
                onNew(state)
            })
        }
    }
}

/**
 * A computer's section begins: its name and how it is reached, and while it is, what is its own:
 * adding a project there, its profiles and its usage (not when `brief`, over what a filter found).
 * One still being paired can be let go of.
 */
@Composable
private fun ComputerHeader(state: HostState, divided: Boolean, brief: Boolean, onRetry: () -> Unit, onAdd: () -> Unit, onProfile: (String) -> Unit, onDrop: () -> Unit) {
    val there = state.link is Link.Online && state.synced
    Column {
        if (divided) HorizontalDivider(color = KapellePalette.colors.cardBorder, modifier = Modifier.padding(top = 12.dp))
        Row(
            Modifier.fillMaxWidth().padding(start = 16.dp, end = 10.dp).heightIn(min = 44.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                state.host.name,
                style = MaterialTheme.typography.titleMedium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            ConnectionDot(state)
            Text(reachText(state), style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            if (state.reach == Reach.Away) RetryLink(state, onRetry)
            if (there) IconButton(onClick = onAdd, modifier = Modifier.size(36.dp)) {
                Icon(Icons.Default.CreateNewFolder, "Add a project on ${state.host.name}", tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(18.dp))
            }
            if (state.pairing) IconButton(onClick = onDrop, modifier = Modifier.size(36.dp)) {
                Icon(Icons.Default.Close, "Dismiss", tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(18.dp))
            }
        }
        (state.link as? Link.Refused)?.let {
            Text(
                it.reason,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.error,
                modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 6.dp),
            )
        }
        if (there && !brief) {
            if (state.profiles.size > 1) ProfileChips(state, onShow = onProfile)
            UsageMeter(state.usage, state.settings)
        }
    }
}

@Composable
fun ConnectionDot(state: HostState) {
    val palette = KapellePalette.colors
    val link = state.link
    val color = when (state.reach) {
        Reach.Connected -> palette.online
        Reach.Connecting -> palette.working
        Reach.Away -> when (link) {
            is Link.Refused -> MaterialTheme.colorScheme.error
            Link.Idle -> MaterialTheme.colorScheme.outline
            else -> palette.waiting
        }
    }
    if (link is Link.Connecting) {
        val pulse = rememberInfiniteTransition(label = "conn")
        val alpha by pulse.animateFloat(0.35f, 1f, infiniteRepeatable(tween(750), RepeatMode.Reverse), label = "alpha")
        Box(Modifier.size(7.dp).alpha(alpha).background(color, CircleShape))
    } else {
        Box(Modifier.size(7.dp).background(color, CircleShape))
    }
}

/** The words the list is narrowed to, in the top bar, typed into at once. */
@Composable
private fun FilterField(words: String, onChange: (String) -> Unit) {
    val focus = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current
    LaunchedEffect(Unit) { focus.requestFocus() }
    TextField(
        words,
        onChange,
        placeholder = { Text("Filter threads…", style = MaterialTheme.typography.bodyLarge) },
        singleLine = true,
        textStyle = MaterialTheme.typography.bodyLarge,
        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
        keyboardActions = KeyboardActions(onSearch = { keyboard?.hide() }),
        colors = TextFieldDefaults.colors(
            focusedContainerColor = Color.Transparent,
            unfocusedContainerColor = Color.Transparent,
            focusedIndicatorColor = Color.Transparent,
            unfocusedIndicatorColor = Color.Transparent,
        ),
        modifier = Modifier.fillMaxWidth().focusRequester(focus),
    )
}

/** The profiles, the one shown picked: a tap shows another. Each says how many of its threads wait for the user. */
@Composable
private fun ProfileChips(state: HostState, onShow: (String) -> Unit) {
    val waiting = remember(state.projects, state.threads, state.settings) { waitingByProfile(state.projects, state.threads, state.profiles) }
    val shown = state.shownProfile
    val palette = KapellePalette.colors
    Row(
        Modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState())
            .padding(horizontal = 16.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        for (profile in state.profiles) {
            val selected = profile.id == shown
            val count = waiting[profile.id] ?: 0
            Surface(
                color = if (selected) MaterialTheme.colorScheme.primaryContainer else MaterialTheme.colorScheme.surfaceContainerLow,
                shape = RoundedCornerShape(SwissRadius.Tight),
                border = BorderStroke(1.dp, if (selected) MaterialTheme.colorScheme.primary.copy(alpha = 0.7f) else palette.cardBorder),
                modifier = Modifier.clip(RoundedCornerShape(SwissRadius.Tight)).clickable { onShow(profile.id) },
            ) {
                Row(
                    Modifier.padding(horizontal = 11.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Text(
                        profile.name,
                        style = MaterialTheme.typography.labelLarge,
                        color = if (selected) MaterialTheme.colorScheme.onPrimaryContainer else MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                    )
                    if (count > 0) {
                        Surface(
                            color = palette.waiting,
                            shape = RoundedCornerShape(3.dp),
                        ) {
                            Text(
                                count.toString(),
                                style = MaterialTheme.typography.labelSmall.copy(
                                    fontWeight = FontWeight.Bold,
                                    fontFeatureSettings = "tnum",
                                ),
                                color = Color(0xFF1F1400),
                                modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                            )
                        }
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
    is Link.Retrying -> when (link.stopped) {
        HostStop.Restarting -> "Restarting…"
        HostStop.Stopped -> "Stopped"
        null -> "Offline"
    }
    is Link.Refused -> "Refused"
}

@Composable
fun LinkBanner(state: HostState, onRetry: () -> Unit) {
    val link = state.link
    if (link is Link.Online || (link is Link.Connecting && link.attempt <= 1 && !state.synced)) return
    val palette = KapellePalette.colors
    var now by remember { mutableStateOf(System.currentTimeMillis()) }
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
            when {
                link.stopped == HostStop.Restarting && now - link.since < RESTART_SHOWN_MS ->
                    "Kapelle on ${state.host.name} is restarting. Reconnecting in ${seconds}s."
                link.stopped == HostStop.Stopped ->
                    "Kapelle on ${state.host.name} was stopped. Retrying in ${seconds}s."
                else -> "Can't reach ${state.host.name}: ${link.problem}. Retrying in ${seconds}s."
            } to false
        }
        is Link.Connecting -> "Connecting to ${state.host.name}…" to false
        else -> "Not connected." to false
    }
    val bg = if (error) MaterialTheme.colorScheme.errorContainer else palette.waitingContainer
    val border = if (error) MaterialTheme.colorScheme.error.copy(alpha = 0.4f) else palette.waitingBorder
    val fg = if (error) MaterialTheme.colorScheme.onErrorContainer else MaterialTheme.colorScheme.onSurface
    val icon = when {
        error -> Icons.Default.ErrorOutline
        link is Link.Connecting -> Icons.Default.Sync
        else -> Icons.Default.CloudOff
    }
    val iconTint = if (error) MaterialTheme.colorScheme.error else palette.waiting

    Surface(
        color = bg,
        shape = RoundedCornerShape(SwissRadius.Card),
        border = BorderStroke(1.dp, border),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 6.dp),
    ) {
        Row(
            Modifier.padding(start = 12.dp, end = 6.dp, top = 8.dp, bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Icon(icon, null, tint = iconTint, modifier = Modifier.size(18.dp))
            Text(text, style = MaterialTheme.typography.bodySmall, color = fg, modifier = Modifier.weight(1f))
            if (link !is Link.Connecting) {
                TextButton(onClick = onRetry, contentPadding = PaddingValues(horizontal = 10.dp, vertical = 4.dp)) {
                    Text(
                        if (link is Link.Refused) "Try again" else "Now",
                        style = MaterialTheme.typography.labelLarge,
                        color = iconTint,
                    )
                }
            }
        }
    }
}

@Composable
fun SectionHeader(title: String, badge: Int? = null) {
    Row(
        modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 10.dp, bottom = 5.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(7.dp),
    ) {
        OverlineLabel(title)
        if (badge != null && badge > 0) {
            Surface(
                color = MaterialTheme.colorScheme.primaryContainer,
                shape = RoundedCornerShape(3.dp),
            ) {
                Text(
                    badge.toString(),
                    style = MaterialTheme.typography.labelSmall.copy(fontFeatureSettings = "tnum", fontWeight = FontWeight.Bold),
                    color = MaterialTheme.colorScheme.onPrimaryContainer,
                    modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp),
                )
            }
        }
    }
}

@Composable
fun LetterTile(title: String, color: Int?, size: Int = 24) {
    val radius = (size * 0.17f).coerceAtLeast(3.5f).dp
    Box(
        Modifier
            .size(size.dp)
            .clip(RoundedCornerShape(radius))
            .background(projectBrush(color)),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            title.trim().firstOrNull()?.uppercase() ?: "?",
            color = Color.White,
            fontWeight = FontWeight.Bold,
            fontSize = (size * 0.48f).sp,
        )
    }
}

@Composable
private fun WorkingThreadCard(thread: ThreadView, project: Project, computer: String?, onClick: () -> Unit) {
    val dot = dotOf(thread)
    val palette = KapellePalette.colors
    val waiting = dot == Dot.Waiting
    val bg = if (waiting) palette.waitingContainer else MaterialTheme.colorScheme.surfaceContainerLow
    val border = if (waiting) palette.waitingBorder else palette.cardBorder
    val accent = if (waiting) palette.waiting else palette.working

    Surface(
        color = bg,
        shape = RoundedCornerShape(SwissRadius.Card),
        border = BorderStroke(1.dp, border),
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 3.dp)
            .clip(RoundedCornerShape(SwissRadius.Card))
            .clickable(onClick = onClick),
    ) {
        Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min)) {
            Box(Modifier.width(2.5.dp).fillMaxHeight().background(accent))
            Row(
                Modifier.weight(1f).padding(start = 11.dp, end = 12.dp, top = 10.dp, bottom = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                StateDot(dot)
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        thread.title,
                        style = MaterialTheme.typography.titleSmall,
                        color = MaterialTheme.colorScheme.onSurface,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        Text(
                            listOfNotNull(computer, if (project.scratch) "Chats" else project.title).joinToString(" · "),
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.weight(1f, fill = false),
                        )
                        if (thread.jobsRunning > 0) {
                            JobPill(thread.jobsRunning)
                        }
                    }
                }
                Surface(
                    color = if (waiting) palette.waiting else palette.workingContainer,
                    shape = RoundedCornerShape(SwissRadius.Tight),
                    border = if (waiting) null else BorderStroke(1.dp, palette.working.copy(alpha = 0.4f)),
                ) {
                    Text(
                        if (waiting) "WAITING" else "RUNNING",
                        style = MaterialTheme.typography.labelSmall.copy(
                            fontWeight = FontWeight.SemiBold,
                            letterSpacing = 0.6.sp,
                            fontSize = 10.sp,
                        ),
                        color = if (waiting) Color(0xFF1F1400) else palette.working,
                        modifier = Modifier.padding(horizontal = 7.dp, vertical = 3.dp),
                    )
                }
            }
        }
    }
}

@Composable
private fun JobPill(count: Int) {
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
        shape = RoundedCornerShape(SwissRadius.Tight),
        border = BorderStroke(1.dp, KapellePalette.colors.cardBorder),
    ) {
        Row(
            Modifier.padding(horizontal = 5.dp, vertical = 1.5.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            Icon(Icons.Default.Terminal, null, Modifier.size(11.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
            Text(
                "$count job${if (count == 1) "" else "s"}",
                style = MaterialTheme.typography.labelSmall.copy(fontFeatureSettings = "tnum"),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
fun ProjectLine(project: Project, open: Boolean, state: HostState, session: HostSession, onToggle: () -> Unit, onNew: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    var asking by remember { mutableStateOf<String?>(null) }
    val chevronRotation by animateFloatAsState(if (open) 180f else 0f, label = "project-chevron")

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
        Modifier
            .fillMaxWidth()
            .padding(start = 12.dp, end = 6.dp, top = 2.dp, bottom = 2.dp)
            .clip(RoundedCornerShape(SwissRadius.Tight))
            .clickable(onClick = onToggle)
            .padding(start = 4.dp, end = 0.dp, top = 4.dp, bottom = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        LetterTile(if (project.scratch) "Chats" else project.title, if (project.scratch) null else project.color, size = 24)
        Text(
            if (project.scratch) "Chats" else project.title,
            style = MaterialTheme.typography.titleSmall,
            color = MaterialTheme.colorScheme.onSurface,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.padding(start = 10.dp).weight(1f),
        )
        if (state.link is Link.Online) {
            IconButton(onClick = onNew, modifier = Modifier.size(32.dp)) {
                Icon(
                    Icons.Default.Add,
                    if (project.scratch) "New chat" else "New thread",
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
        Icon(
            Icons.Default.ExpandMore,
            null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.size(18.dp).rotate(chevronRotation),
        )
        Box {
            IconButton(onClick = { menu = true }, modifier = Modifier.size(32.dp)) {
                Icon(Icons.Default.MoreVert, "Project menu", tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(17.dp))
            }
            SwissDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                DropdownMenuItem(text = { Text(if (project.scratch) "New chat" else "New thread") }, onClick = {
                    menu = false
                    onNew()
                })
                if (!project.scratch) {
                    val online = state.link is Link.Online
                    for ((key, label) in listOfNotNull(
                        "rename" to "Rename",
                        "colour" to "Colour",
                        ("move" to "Move to profile").takeIf { state.profiles.size > 1 },
                        "remove" to "Remove",
                    )) {
                        DropdownMenuItem(
                            text = { Text(label, color = if (key == "remove") MaterialTheme.colorScheme.error else Color.Unspecified) },
                            enabled = online,
                            onClick = {
                                menu = false
                                asking = key
                            },
                        )
                    }
                }
            }
        }
    }
}

@Composable
fun SettledLine(count: Int, open: Boolean, onToggle: () -> Unit) {
    val palette = KapellePalette.colors
    val rotation by animateFloatAsState(if (open) 90f else 0f, label = "settled-chevron")
    Row(
        Modifier
            .fillMaxWidth()
            .height(IntrinsicSize.Min)
            .padding(end = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier
                .padding(start = 27.5.dp, end = 12.dp)
                .width(1.dp)
                .fillMaxHeight()
                .background(palette.cardBorder),
        )
        Row(
            Modifier
                .weight(1f)
                .clip(RoundedCornerShape(SwissRadius.Tight))
                .clickable(onClick = onToggle)
                .padding(horizontal = 6.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            Icon(
                Icons.Default.ChevronRight,
                null,
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(14.dp).rotate(rotation),
            )
            Text(
                "Settled · $count",
                style = MaterialTheme.typography.labelSmall.copy(
                    fontFeatureSettings = "tnum",
                    fontWeight = FontWeight.Medium,
                ),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
fun StateDot(dot: Dot, modifier: Modifier = Modifier) {
    val palette = KapellePalette.colors
    when (dot) {
        Dot.Working -> {
            val pulse = rememberInfiniteTransition(label = "working")
            val scale by pulse.animateFloat(0.85f, 1.45f, infiniteRepeatable(tween(950), RepeatMode.Reverse), label = "scale")
            val haloAlpha by pulse.animateFloat(0.45f, 0.1f, infiniteRepeatable(tween(950), RepeatMode.Reverse), label = "alpha")
            Box(modifier.size(16.dp), contentAlignment = Alignment.Center) {
                Box(Modifier.size(12.dp).scale(scale).alpha(haloAlpha).background(palette.working, CircleShape))
                Box(Modifier.size(8.dp).background(palette.working, CircleShape))
            }
        }
        Dot.Waiting -> Box(modifier.size(16.dp), contentAlignment = Alignment.Center) {
            Box(Modifier.size(14.dp).background(palette.waiting.copy(alpha = 0.25f), CircleShape))
            Box(Modifier.size(8.dp).background(palette.waiting, CircleShape))
        }
        Dot.Failed -> Box(modifier.size(16.dp), contentAlignment = Alignment.Center) {
            Box(Modifier.size(13.dp).background(MaterialTheme.colorScheme.error.copy(alpha = 0.22f), CircleShape))
            Box(Modifier.size(8.dp).background(MaterialTheme.colorScheme.error, CircleShape))
        }
        Dot.Active -> Box(modifier.size(16.dp), contentAlignment = Alignment.Center) {
            Box(Modifier.size(8.dp).border(1.5.dp, MaterialTheme.colorScheme.primary.copy(alpha = 0.7f), CircleShape))
        }
        Dot.Settled -> Box(modifier.size(16.dp), contentAlignment = Alignment.Center) {
            Box(Modifier.size(6.dp).background(MaterialTheme.colorScheme.outline.copy(alpha = 0.55f), CircleShape))
        }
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
    val palette = KapellePalette.colors
    val railColor = when (dot) {
        Dot.Waiting -> palette.waiting
        Dot.Working -> palette.working
        Dot.Failed -> MaterialTheme.colorScheme.error
        else -> palette.cardBorder
    }
    val railWidth = if (dot == Dot.Waiting || dot == Dot.Working || dot == Dot.Failed) 2.dp else 1.dp

    Row(
        Modifier
            .fillMaxWidth()
            .height(IntrinsicSize.Min)
            .padding(start = if (indent) 0.dp else 12.dp, end = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (indent) {
            Box(
                Modifier
                    .padding(start = if (railWidth == 2.dp) 27.dp else 27.5.dp, end = 10.dp)
                    .width(railWidth)
                    .fillMaxHeight()
                    .background(railColor),
            )
        }
        Row(
            Modifier
                .weight(1f)
                .clip(RoundedCornerShape(SwissRadius.Tight))
                .clickable(onClick = onClick)
                .padding(horizontal = 8.dp, vertical = if (dot == Dot.Settled) 6.dp else 7.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(9.dp),
        ) {
            StateDot(dot)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                Text(
                    thread.title,
                    style = MaterialTheme.typography.bodyMedium.copy(
                        fontWeight = if (dot == Dot.Settled) FontWeight.Normal else FontWeight.Medium,
                    ),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    color = if (dot == Dot.Settled) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
                )
                val under = listOfNotNull(
                    project?.let { if (it.scratch) "Chats" else it.title },
                    if (dot == Dot.Waiting) "waiting for you" else null,
                    if (dot == Dot.Failed) "failed" else null,
                )
                if (under.isNotEmpty() || thread.jobsRunning > 0) {
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        if (under.isNotEmpty()) {
                            Text(
                                under.joinToString(" · "),
                                style = MaterialTheme.typography.labelSmall,
                                color = when (dot) {
                                    Dot.Waiting -> palette.waiting
                                    Dot.Failed -> MaterialTheme.colorScheme.error
                                    else -> MaterialTheme.colorScheme.onSurfaceVariant
                                },
                                maxLines = 1,
                            )
                        }
                        if (thread.jobsRunning > 0) JobPill(thread.jobsRunning)
                    }
                }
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
    AlertDialog(
        onDismissRequest = { app.askedBattery() },
        shape = RoundedCornerShape(SwissRadius.Modal),
        containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        title = { Text("Stay connected in the background", style = MaterialTheme.typography.titleLarge) },
        text = {
            Text(
                "To tell you when a thread wants you, the app keeps its connection while it's away. " +
                    "Let it run without battery restrictions, or Android may still cut it off.\n\n" +
                    "On a Samsung phone, also keep Kapelle out of Settings → Battery → Background usage limits → Sleeping and Deep sleeping apps.",
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        },
        confirmButton = {
            Button(
                shape = RoundedCornerShape(SwissRadius.Tight),
                onClick = {
                    app.askedBattery()
                    runCatching {
                        context.startActivity(
                            android.content.Intent(
                                android.provider.Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS,
                                android.net.Uri.parse("package:${context.packageName}"),
                            ),
                        )
                    }
                },
            ) { Text("Allow") }
        },
        dismissButton = { TextButton(onClick = { app.askedBattery() }) { Text("Not now") } },
    )
}
