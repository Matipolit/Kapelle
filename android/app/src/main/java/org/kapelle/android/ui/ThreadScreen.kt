package org.kapelle.android.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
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
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Image
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.NotificationsActive
import androidx.compose.material.icons.filled.NotificationsNone
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.SmartToy
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.filter
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.kapelle.android.KapelleApp
import org.kapelle.android.model.Attachment
import org.kapelle.android.model.Dot
import org.kapelle.android.model.EFFORT
import org.kapelle.android.model.HostSession
import org.kapelle.android.model.HostState
import org.kapelle.android.model.Link
import org.kapelle.android.model.Notice
import org.kapelle.android.model.dotOf
import org.kapelle.android.model.label
import org.kapelle.android.model.modeName
import org.kapelle.android.model.model
import org.kapelle.android.model.profileOf
import org.kapelle.android.model.provider
import org.kapelle.android.model.withModel
import org.kapelle.android.model.withOption
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.QueuedMessage
import org.kapelle.android.protocol.SecretAsk

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ThreadScreen(app: KapelleApp, session: HostSession, thread: String) {
    val state by session.state.collectAsState()
    val palette = KapellePalette.colors
    val chat = state.chat?.takeIf { it.thread == thread }
    val view = state.thread(thread)
    val project = (view?.project ?: chat?.newIn)?.let { state.project(it) }
    val snackbar = remember { SnackbarHostState() }
    var draft by rememberSaveable(thread, stateSaver = TextFieldValue.Saver) { mutableStateOf(TextFieldValue("")) }
    val listState = rememberLazyListState()
    val attachments by session.attachments.byThread.collectAsState()
    val attached = attachments[thread] ?: emptyList()
    val watched by app.finishWatched.collectAsState()
    val tellsFinish = thread in (watched[state.host.key] ?: emptySet())
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        scope.launch {
            for (uri in uris) {
                withContext(Dispatchers.IO) { readAttachment(context, uri) }.fold(
                    onSuccess = { attachment -> session.attachments.add(thread, attachment)?.let { snackbar.showSnackbar(it) } },
                    onFailure = { snackbar.showSnackbar(it.message ?: "The file couldn't be read.") },
                )
            }
        }
    }
    var stick by remember(thread) { mutableStateOf(true) }
    var sent by remember(thread) { mutableStateOf(0) }
    LaunchedEffect(session, thread) {
        session.notices.collect { notice ->
            when (notice) {
                is Notice.Problem -> snackbar.showSnackbar(notice.message)
                is Notice.SendFailed -> if (notice.thread == thread) {
                    if (draft.text.isBlank()) draft = TextFieldValue(notice.text, TextRange(notice.text.length))
                    snackbar.showSnackbar(notice.message)
                }
            }
        }
    }
    val actions = remember(session, thread) {
        object : RowActions {
            override fun answerQuestion(item: String, answers: Map<String, List<String>>) = session.answerQuestion(thread, item, answers)
            override fun answerApproval(item: String, allow: Boolean) = session.answerApproval(thread, item, allow)
        }
    }
    val items = chat?.items ?: emptyList()
    val (top, children) = remember(items) {
        val ids = items.mapTo(HashSet()) { it.id }
        val byParent = items.filter { it.parent != null && it.parent in ids }.groupBy { it.parent!! }
        items.filter { it.parent == null || it.parent !in ids } to byParent
    }
    val childrenOf: (String) -> List<Item> = { children[it] ?: emptyList() }
    val working = view?.state == "working"
    val running = view?.turnRunning == true || (working && !view.needsUser)

    var asking by remember(thread) { mutableStateOf<String?>(null) }
    if (view != null) when (asking) {
        "rename" -> RenameDialog("Rename thread", view.title, onRename = {
            session.renameThread(thread, it)
            asking = null
        }, onDismiss = { asking = null })
        "move" -> ProfileDialog("Move to profile", state.profiles, profileOf(state.profiles, view, project), onPick = {
            session.moveThread(thread, it)
            asking = null
        }, onDismiss = { asking = null })
        "delete" -> ConfirmDialog(
            "Delete this thread?",
            "\"${view.title}\" and everything in it is deleted from Kapelle${if (working) "; its agent is stopped" else ""}. This can't be undone.",
            "Delete",
            onConfirm = {
                asking = null
                session.deleteThread(thread)
                app.back()
            },
            onDismiss = { asking = null },
        )
    }
    state.reading?.let { ReaderDialog(it, onClose = { session.closeFile() }) }

    val projectId = project?.id
    val images = chat?.images ?: emptyMap()
    val links = remember(session, thread, projectId, images, view != null) {
        object : ChatLinks {
            override fun openFile(target: String) {
                projectId?.let { session.openFile(it, if (view != null) thread else null, target) }
            }
            override fun image(target: String) = images[target]
            override fun loadImage(target: String) = session.readImage(target)
        }
    }
    LaunchedEffect(projectId, state.link is Link.Online) {
        if (projectId != null && state.link is Link.Online) session.listCommands(projectId)
    }
    val commands = projectId?.let { state.commands[it] } ?: emptyList()

    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        topBar = {
            Column {
                TopAppBar(
                    colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.background),
                    navigationIcon = {
                        IconButton(onClick = { app.back() }) {
                            Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back")
                        }
                    },
                    title = {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            view?.let { StateDot(dotOf(it)) }
                            Column(verticalArrangement = Arrangement.spacedBy(1.dp)) {
                                Text(
                                    view?.title ?: if (project?.scratch == true) "New chat" else "New thread",
                                    style = MaterialTheme.typography.titleMedium,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                val dot = view?.let { dotOf(it) }
                                val under = listOfNotNull(
                                    project?.let { if (it.scratch) "Chats" else it.title },
                                    dot?.let(::dotLabel),
                                    if (state.link !is Link.Online) linkText(state).lowercase() else null,
                                )
                                Text(
                                    under.joinToString(" · "),
                                    style = MaterialTheme.typography.labelSmall,
                                    color = when (dot) {
                                        Dot.Waiting -> palette.waiting
                                        Dot.Working -> palette.working
                                        Dot.Failed -> MaterialTheme.colorScheme.error
                                        else -> MaterialTheme.colorScheme.onSurfaceVariant
                                    },
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    },
                    actions = {
                        IconButton(onClick = {
                            app.setFinishWatched(state.host.key, thread, !tellsFinish)
                            scope.launch {
                                snackbar.currentSnackbarData?.dismiss()
                                snackbar.showSnackbar(
                                    if (!tellsFinish) "Notification enabled when turn finishes."
                                    else "Turn finish notification disabled.",
                                )
                            }
                        }) {
                            Icon(
                                if (tellsFinish) Icons.Default.NotificationsActive else Icons.Default.NotificationsNone,
                                if (tellsFinish) "Don't notify when its turn ends" else "Notify when its turn ends",
                                tint = if (tellsFinish) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                            )
                        }
                        if (view != null) {
                            var menu by remember { mutableStateOf(false) }
                            Box {
                                IconButton(onClick = { menu = true }) {
                                    Icon(Icons.Default.MoreVert, "Thread menu", tint = MaterialTheme.colorScheme.onSurfaceVariant)
                                }
                                SwissDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                                    val online = state.link is Link.Online
                                    if (view.state == "settled") {
                                        DropdownMenuItem(text = { Text("Unsettle") }, enabled = online, onClick = {
                                            menu = false
                                            session.unsettle(thread)
                                        })
                                    } else {
                                        DropdownMenuItem(text = { Text("Settle") }, enabled = online && !working, onClick = {
                                            menu = false
                                            session.settle(thread)
                                        })
                                    }
                                    DropdownMenuItem(text = { Text("Rename") }, enabled = online, onClick = {
                                        menu = false
                                        asking = "rename"
                                    })
                                    DropdownMenuItem(text = { Text("New title from the chat") }, enabled = online, onClick = {
                                        menu = false
                                        session.regenerateTitle(thread)
                                    })
                                    if (project?.scratch == true && state.profiles.size > 1) {
                                        DropdownMenuItem(text = { Text("Move to profile") }, enabled = online, onClick = {
                                            menu = false
                                            asking = "move"
                                        })
                                    }
                                    DropdownMenuItem(text = { Text("Delete", color = MaterialTheme.colorScheme.error) }, enabled = online, onClick = {
                                        menu = false
                                        asking = "delete"
                                    })
                                }
                            }
                        }
                    },
                )
                HorizontalDivider(color = palette.cardBorder.copy(alpha = 0.65f))
            }
        },
        snackbarHost = { SnackbarHost(snackbar) },
        bottomBar = {
            var composerFocused by remember { mutableStateOf(false) }
            Column(
                Modifier
                    .background(palette.dockSurface)
                    .navigationBarsPadding()
                    .imePadding(),
            ) {
                state.secrets[thread]?.let { asks -> asks.forEach { ask -> SecretCard(ask, session, thread) } }
                WorkPanel(
                    jobs = view?.pcJobs?.filter { !it.ended } ?: emptyList(),
                    tasks = chat?.background ?: emptyList(),
                    outputs = chat?.jobOutputs ?: emptyMap(),
                    machine = project?.let { state.machineOf(it) },
                    onWatch = { job, watch -> session.watchJob(thread, job, watch) },
                    onStop = { session.stopJob(thread, it) },
                )
                chat?.queue?.forEach { queued -> QueuedLine(queued, session, thread) }
                if (attached.isNotEmpty()) AttachmentChips(attached, onRemove = { session.attachments.remove(thread, it) })
                CommandSuggestions(
                    draft.text,
                    commands,
                    onPick = { "/${it.name} ".let { picked -> draft = TextFieldValue(picked, TextRange(picked.length)) } },
                )
                HorizontalDivider(
                    color = if (composerFocused) MaterialTheme.colorScheme.primary else palette.cardBorder,
                )
                Composer(
                    state = state,
                    thread = thread,
                    session = session,
                    text = draft,
                    onText = { draft = it },
                    onFocusChanged = { composerFocused = it },
                    canSend = state.link is Link.Online && (draft.text.isNotBlank() || attached.isNotEmpty()) && (view != null || state.settings != null),
                    running = running,
                    onAttach = { pick.launch(arrayOf("*/*")) },
                    onSend = {
                        if (session.send(draft.text.trim())) {
                            draft = TextFieldValue("")
                            stick = true
                            sent++
                        }
                    },
                    onStop = { session.stopThread(thread) },
                )
            }
        },
    ) { padding ->
        Column(Modifier.fillMaxSize().padding(padding)) {
            LinkBanner(state, onRetry = { session.reconnectNow() })
            Box(Modifier.weight(1f).fillMaxWidth()) {
                when {
                    chat == null || (!chat.loaded && items.isEmpty()) -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                        if (state.link is Link.Online) CircularProgressIndicator(strokeWidth = 2.5.dp)
                    }
                    items.isEmpty() -> Column(
                        Modifier.fillMaxSize().padding(32.dp),
                        verticalArrangement = Arrangement.Center,
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        project?.let { p ->
                            LetterTile(if (p.scratch) "Chats" else p.title, if (p.scratch) null else p.color, size = 48)
                            Spacer(Modifier.height(14.dp))
                        }
                        Text(
                            if (view == null) (if (project?.scratch == true) "Start a new chat" else "Start a thread in ${project?.title ?: "project"}")
                            else "Nothing here yet",
                            style = MaterialTheme.typography.titleMedium,
                            textAlign = TextAlign.Center,
                        )
                        Spacer(Modifier.height(6.dp))
                        Text(
                            "Pick your model below, attach files or images, or type / for commands.",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                            textAlign = TextAlign.Center,
                        )
                    }
                    else -> {
                        LaunchedEffect(listState) {
                            snapshotFlow { listState.isScrollInProgress }.filter { !it }.collect {
                                stick = listState.firstVisibleItemIndex == 0 && listState.firstVisibleItemScrollOffset < 80
                            }
                        }
                        val earlier = chat.earlier
                        LaunchedEffect(listState, earlier, top.size) {
                            if (earlier) snapshotFlow { listState.layoutInfo.visibleItemsInfo.lastOrNull()?.index ?: 0 }
                                .filter { it >= top.size - EARLIER_AHEAD }
                                .collect { session.readEarlier() }
                        }
                        LaunchedEffect(top.size, top.lastOrNull()?.id, sent) {
                            if (stick && top.isNotEmpty()) listState.scrollToItem(0)
                        }
                        CompositionLocalProvider(LocalChatLinks provides links) {
                            LazyColumn(
                                state = listState,
                                reverseLayout = true,
                                modifier = Modifier.fillMaxSize(),
                                contentPadding = PaddingValues(top = 12.dp, bottom = 12.dp),
                            ) {
                                items(top.asReversed(), key = { it.id }) { item ->
                                    ItemRow(item, childrenOf(item.id), childrenOf, actions)
                                }
                                if (earlier) item(key = "earlier") {
                                    Box(Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.Center) {
                                        CircularProgressIndicator(Modifier.size(22.dp), strokeWidth = 2.dp)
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

/** What waits to go with the next message, each with × to take it out. */
@Composable
private fun AttachmentChips(attached: List<Attachment>, onRemove: (String) -> Unit) {
    val palette = KapellePalette.colors
    Row(
        Modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState())
            .padding(horizontal = 12.dp, vertical = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        for (attachment in attached) {
            Surface(
                color = MaterialTheme.colorScheme.surfaceContainerLow,
                shape = RoundedCornerShape(SwissRadius.Tight),
                border = BorderStroke(1.dp, palette.cardBorder),
                modifier = Modifier.widthIn(max = 250.dp).clip(RoundedCornerShape(SwissRadius.Tight)).clickable { onRemove(attachment.id) },
            ) {
                Row(
                    Modifier.padding(horizontal = 8.dp, vertical = 5.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                ) {
                    Icon(
                        if (attachment.image != null) Icons.Default.Image else Icons.Default.AttachFile,
                        null,
                        Modifier.size(14.dp),
                        tint = MaterialTheme.colorScheme.primary,
                    )
                    Text(
                        "${attachment.name} · ${sizeText(attachment.size)}",
                        style = MaterialTheme.typography.labelMedium,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f, fill = false),
                    )
                    Icon(Icons.Default.Close, "Take out ${attachment.name}", Modifier.size(13.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                }
            }
        }
    }
}

/**
 * Compact scrollable pickers embedded inside the flush composer footer bar.
 */
@Composable
private fun PickersRow(state: HostState, thread: String, session: HostSession, modifier: Modifier = Modifier) {
    val choice = state.choice(thread) ?: return
    val providers = state.providers
    Row(
        modifier.horizontalScroll(rememberScrollState()),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        var models by remember { mutableStateOf(false) }
        Box {
            PickerPill(
                label = choice.label(providers),
                providerIcon = providerIconRes(choice.model.provider),
                fallbackIcon = Icons.Default.SmartToy,
            ) { models = true }
            SwissDropdownMenu(expanded = models, onDismissRequest = { models = false }) {
                for (provider in providers) {
                    Row(
                        Modifier.padding(horizontal = 14.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        providerIconRes(provider.id)?.let { res ->
                            Image(painterResource(res), null, Modifier.size(14.dp))
                        }
                        Text(
                            if (provider.available) provider.name else "${provider.name}: ${provider.problem.ifBlank { "not available" }}",
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.primary,
                        )
                    }
                    for (model in provider.models) {
                        val chosen = choice.model.provider == provider.id && choice.model.model == model.id
                        DropdownMenuItem(
                            text = { Text(model.name) },
                            enabled = provider.available,
                            leadingIcon = { if (chosen) Icon(Icons.Default.Check, null, tint = MaterialTheme.colorScheme.primary) },
                            onClick = {
                                models = false
                                session.choose(thread, choice.withModel(providers, provider.id, model.id))
                            },
                        )
                    }
                }
            }
        }
        val effort = providers.model(choice.model)?.options?.firstOrNull { it.id == EFFORT }
        if (effort != null && effort.values.isNotEmpty()) {
            var efforts by remember { mutableStateOf(false) }
            val current = choice.model.options[EFFORT] ?: effort.default ?: effort.values.first()
            Box {
                PickerPill(current.replaceFirstChar { it.uppercase() }, providerIcon = null, fallbackIcon = Icons.Default.Speed) { efforts = true }
                SwissDropdownMenu(expanded = efforts, onDismissRequest = { efforts = false }) {
                    for (value in effort.values) {
                        DropdownMenuItem(
                            text = { Text(value.replaceFirstChar { it.uppercase() }) },
                            leadingIcon = { if (value == current) Icon(Icons.Default.Check, null, tint = MaterialTheme.colorScheme.primary) },
                            onClick = {
                                efforts = false
                                session.choose(thread, choice.withOption(EFFORT, value))
                            },
                        )
                    }
                }
            }
        }
        val modes = providers.provider(choice.model.provider)?.permissionModes ?: emptyList()
        var access by remember { mutableStateOf(false) }
        Box {
            PickerPill(modeName(choice.mode), providerIcon = null, fallbackIcon = Icons.Default.Shield) { if (modes.isNotEmpty()) access = true }
            SwissDropdownMenu(expanded = access, onDismissRequest = { access = false }) {
                for (mode in modes) {
                    DropdownMenuItem(
                        text = { Text(modeName(mode)) },
                        leadingIcon = { if (mode == choice.mode) Icon(Icons.Default.Check, null, tint = MaterialTheme.colorScheme.primary) },
                        onClick = {
                            access = false
                            session.choose(thread, choice.copy(mode = mode))
                        },
                    )
                }
            }
        }
    }
}

@Composable
private fun PickerPill(label: String, providerIcon: Int?, fallbackIcon: ImageVector, onClick: () -> Unit) {
    val palette = KapellePalette.colors
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainer,
        shape = RoundedCornerShape(SwissRadius.Tight),
        border = BorderStroke(1.dp, palette.cardBorder),
        modifier = Modifier
            .height(30.dp)
            .widthIn(max = 180.dp)
            .clip(RoundedCornerShape(SwissRadius.Tight))
            .clickable(onClick = onClick),
    ) {
        Row(
            Modifier.padding(start = 7.dp, end = 5.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            if (providerIcon != null) {
                Image(painterResource(providerIcon), null, Modifier.size(12.dp))
            } else {
                Icon(fallbackIcon, null, Modifier.size(12.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Text(
                label,
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurface,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false),
            )
            Icon(Icons.Default.KeyboardArrowDown, null, Modifier.size(13.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

/**
 * Flush edge-to-edge Swiss composer matching desktop:
 * borderless input area directly under the top focus hairline + high-contrast 44dp toolbar footer.
 */
@Composable
private fun Composer(
    state: HostState,
    thread: String,
    session: HostSession,
    text: TextFieldValue,
    onText: (TextFieldValue) -> Unit,
    onFocusChanged: (Boolean) -> Unit,
    canSend: Boolean,
    running: Boolean,
    onAttach: () -> Unit,
    onSend: () -> Unit,
    onStop: () -> Unit,
) {
    val palette = KapellePalette.colors
    Column(Modifier.fillMaxWidth()) {
        Box(
            Modifier
                .fillMaxWidth()
                .padding(horizontal = 14.dp, vertical = 11.dp),
            contentAlignment = Alignment.CenterStart,
        ) {
            if (text.text.isEmpty()) {
                Text(
                    if (running) "Queue a message…" else "Message…",
                    style = MaterialTheme.typography.bodyLarge,
                    color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.72f),
                )
            }
            BasicTextField(
                value = text,
                onValueChange = onText,
                textStyle = MaterialTheme.typography.bodyLarge.copy(color = MaterialTheme.colorScheme.onSurface),
                cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                maxLines = 6,
                keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
                modifier = Modifier
                    .fillMaxWidth()
                    .onFocusChanged { onFocusChanged(it.isFocused) },
            )
        }
        HorizontalDivider(color = palette.cardBorder.copy(alpha = 0.6f))
        Row(
            Modifier
                .fillMaxWidth()
                .background(MaterialTheme.colorScheme.surfaceContainerLow)
                .padding(horizontal = 8.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Surface(
                color = Color.Transparent,
                shape = RoundedCornerShape(SwissRadius.Tight),
                modifier = Modifier
                    .size(32.dp)
                    .clip(RoundedCornerShape(SwissRadius.Tight))
                    .clickable(onClick = onAttach),
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(Icons.Default.AttachFile, "Attach files", tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(18.dp))
                }
            }
            PickersRow(state, thread, session, modifier = Modifier.weight(1f))
            if (running) {
                Surface(
                    color = MaterialTheme.colorScheme.errorContainer,
                    shape = RoundedCornerShape(SwissRadius.Tight),
                    border = BorderStroke(1.dp, MaterialTheme.colorScheme.error.copy(alpha = 0.55f)),
                    modifier = Modifier
                        .size(32.dp)
                        .clip(RoundedCornerShape(SwissRadius.Tight))
                        .clickable(onClick = onStop),
                ) {
                    Box(contentAlignment = Alignment.Center) {
                        Icon(Icons.Default.Stop, "Stop", tint = MaterialTheme.colorScheme.error, modifier = Modifier.size(17.dp))
                    }
                }
            }
            Surface(
                color = if (canSend) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.surfaceContainer,
                shape = RoundedCornerShape(SwissRadius.Tight),
                border = if (canSend) null else BorderStroke(1.dp, palette.cardBorder),
                modifier = Modifier
                    .height(32.dp)
                    .clip(RoundedCornerShape(SwissRadius.Tight))
                    .clickable(enabled = canSend, onClick = onSend),
            ) {
                Row(
                    Modifier.padding(horizontal = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp),
                ) {
                    Icon(
                        Icons.AutoMirrored.Filled.Send,
                        "Send",
                        tint = if (canSend) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.size(15.dp),
                    )
                    Text(
                        "Send",
                        style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold),
                        color = if (canSend) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        }
    }
}

@Composable
private fun SecretCard(ask: SecretAsk, session: HostSession, thread: String) {
    val palette = KapellePalette.colors
    var value by remember(ask.id) { mutableStateOf("") }
    var shown by remember(ask.id) { mutableStateOf(false) }

    Surface(
        color = palette.waitingContainer,
        shape = RoundedCornerShape(SwissRadius.Card),
        border = BorderStroke(1.dp, palette.waitingBorder),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 6.dp),
    ) {
        Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Box(
                    Modifier
                        .size(24.dp)
                        .clip(RoundedCornerShape(SwissRadius.Tight))
                        .background(palette.waiting.copy(alpha = 0.2f)),
                    contentAlignment = Alignment.Center,
                ) {
                    Icon(Icons.Default.Key, null, tint = palette.waiting, modifier = Modifier.size(14.dp))
                }
                Text(
                    "Secret requested: ${ask.label}",
                    style = MaterialTheme.typography.titleSmall,
                    color = palette.waiting,
                )
            }
            if (ask.reason.isNotBlank()) {
                Text(ask.reason, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            OutlinedTextField(
                value = value,
                onValueChange = { value = it },
                singleLine = true,
                shape = RoundedCornerShape(SwissRadius.Tight),
                placeholder = { Text(ask.placeholder ?: ask.label) },
                visualTransformation = if (shown) VisualTransformation.None else PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password, autoCorrectEnabled = false),
                trailingIcon = {
                    IconButton(onClick = { shown = !shown }) {
                        Icon(if (shown) Icons.Default.VisibilityOff else Icons.Default.Visibility, if (shown) "Hide" else "Show")
                    }
                },
                modifier = Modifier.fillMaxWidth(),
            )
            Row(Modifier.align(Alignment.End), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedButton(onClick = { session.refuseSecret(thread, ask.id) }, shape = RoundedCornerShape(SwissRadius.Tight)) {
                    Text("Refuse")
                }
                Button(
                    enabled = value.isNotEmpty(),
                    shape = RoundedCornerShape(SwissRadius.Tight),
                    onClick = {
                        session.giveSecret(thread, ask.id, value)
                        value = ""
                    },
                ) { Text("Give") }
            }
        }
    }
}

@Composable
private fun QueuedLine(queued: QueuedMessage, session: HostSession, thread: String) {
    val palette = KapellePalette.colors
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        shape = RoundedCornerShape(SwissRadius.Card),
        border = BorderStroke(1.dp, palette.cardBorder),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
    ) {
        Row(
            Modifier.fillMaxWidth().height(IntrinsicSize.Min),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(Modifier.width(2.5.dp).fillMaxHeight().background(MaterialTheme.colorScheme.primary))
            Row(
                Modifier.weight(1f).padding(start = 10.dp, end = 4.dp, top = 6.dp, bottom = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                    Text(
                        queued.note?.let { "Kapelle · $it" } ?: if (queued.held) "Held" else "Queued",
                        style = MaterialTheme.typography.labelSmall.copy(fontWeight = FontWeight.SemiBold),
                        color = MaterialTheme.colorScheme.primary,
                    )
                    Text(queued.text, maxLines = 2, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyMedium)
                }
                TextButton(onClick = { session.sendQueuedNow(thread, queued.id) }) { Text("Send now") }
                if (queued.note == null) {
                    IconButton(onClick = { session.removeQueued(thread, queued.id) }) {
                        Icon(Icons.Default.Close, "Remove", Modifier.size(18.dp))
                    }
                }
            }
        }
    }
}

/** How many rows before the oldest one shown the earlier ones are asked for. */
private const val EARLIER_AHEAD = 30
