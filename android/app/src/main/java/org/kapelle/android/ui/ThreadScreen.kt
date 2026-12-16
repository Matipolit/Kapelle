package org.kapelle.android.ui

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material.icons.filled.AttachFile
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Image
import androidx.compose.material.icons.filled.NotificationsActive
import androidx.compose.material.icons.filled.NotificationsNone
import androidx.compose.material.icons.filled.Shield
import androidx.compose.material.icons.filled.SmartToy
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material3.AssistChip
import androidx.compose.material3.InputChip
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.kapelle.android.model.Attachment
import org.kapelle.android.model.EFFORT
import org.kapelle.android.model.HostState
import org.kapelle.android.model.label
import org.kapelle.android.model.model
import org.kapelle.android.model.modeName
import org.kapelle.android.model.provider
import org.kapelle.android.model.withModel
import org.kapelle.android.model.withOption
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
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Stop
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledIconButton
import androidx.compose.material3.FilledTonalIconButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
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
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import kotlinx.coroutines.flow.filter
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.TextFieldValue
import org.kapelle.android.model.profileOf
import org.kapelle.android.KapelleApp
import org.kapelle.android.model.HostSession
import org.kapelle.android.model.Link
import org.kapelle.android.model.Notice
import org.kapelle.android.model.dotOf
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.QueuedMessage
import org.kapelle.android.protocol.SecretAsk

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ThreadScreen(app: KapelleApp, session: HostSession, thread: String) {
    val state by session.state.collectAsState()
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
    /** Counts the user's sends: each brings the list back to the bottom. */
    var sent by remember(thread) { mutableStateOf(0) }
    LaunchedEffect(session, thread) {
        session.notices.collect { notice ->
            when (notice) {
                is Notice.Problem -> snackbar.showSnackbar(notice.message)
                is Notice.SendFailed -> if (notice.thread == thread) {
                    // The message wasn't taken: it comes back to the composer.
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
    // A subagent's items sit under its tool call, not in the thread.
    val (top, children) = remember(items) {
        val ids = items.mapTo(HashSet()) { it.id }
        val byParent = items.filter { it.parent != null && it.parent in ids }.groupBy { it.parent!! }
        items.filter { it.parent == null || it.parent !in ids } to byParent
    }
    val childrenOf: (String) -> List<Item> = { children[it] ?: emptyList() }
    val working = view?.state == "working"
    val running = view?.turnRunning == true || (working && !view.needsUser)
    // The dialog open from the thread's menu: rename, move or delete.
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
    // Links to the host's files, and its images, in this thread's replies.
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
    // The commands the agent takes, for the composer's suggestions.
    LaunchedEffect(projectId, state.link is Link.Online) {
        if (projectId != null && state.link is Link.Online) session.listCommands(projectId)
    }
    val commands = projectId?.let { state.commands[it] } ?: emptyList()

    Scaffold(
        topBar = {
            TopAppBar(
                navigationIcon = { IconButton(onClick = { app.back() }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") } },
                title = {
                    Column {
                        Text(view?.title ?: if (project?.scratch == true) "New chat" else "New thread", maxLines = 1, overflow = TextOverflow.Ellipsis)
                        val under = listOfNotNull(
                            project?.let { if (it.scratch) "Chats" else it.title },
                            view?.let { dotLabel(dotOf(it)) },
                            if (state.link !is Link.Online) linkText(state).lowercase() else null,
                        )
                        Text(under.joinToString(" · "), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1)
                    }
                },
                actions = {
                    IconButton(onClick = {
                        app.setFinishWatched(state.host.key, thread, !tellsFinish)
                        scope.launch {
                            snackbar.currentSnackbarData?.dismiss()
                            snackbar.showSnackbar(if (!tellsFinish) "A notification will say when its turn ends." else "No notification when its turn ends.")
                        }
                    }) {
                        Icon(
                            if (tellsFinish) Icons.Default.NotificationsActive else Icons.Default.NotificationsNone,
                            if (tellsFinish) "Don't notify when its turn ends" else "Notify when its turn ends",
                        )
                    }
                    if (view != null) {
                        var menu by remember { mutableStateOf(false) }
                        Box {
                            IconButton(onClick = { menu = true }) { Icon(Icons.Default.MoreVert, "Thread menu") }
                            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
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
                                // A scratch chat has a profile of its own; other threads go with their project.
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
        },
        snackbarHost = { SnackbarHost(snackbar) },
        bottomBar = {
            Column(Modifier.navigationBarsPadding().imePadding()) {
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
                CommandSuggestions(draft.text, commands, onPick = { "/${it.name} ".let { picked -> draft = TextFieldValue(picked, TextRange(picked.length)) } })
                Pickers(state, thread, session)
                Composer(
                    text = draft,
                    onText = { draft = it },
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
        // The banner above the rows, not under them: it says why nothing comes, and "Now" is tapped.
        Column(Modifier.fillMaxSize().padding(padding)) {
            LinkBanner(state, onRetry = { session.reconnectNow() })
            Box(Modifier.weight(1f).fillMaxWidth()) { when {
                chat == null || (!chat.loaded && items.isEmpty()) -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    if (state.link is Link.Online) CircularProgressIndicator()
                }
                items.isEmpty() -> Box(Modifier.fillMaxSize().padding(32.dp), contentAlignment = Alignment.Center) {
                    Text(
                        if (view == null) "Write the first message below; it starts the thread in ${project?.let { if (it.scratch) "a new chat" else it.title } ?: "the project"}."
                        else "Nothing here yet.",
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                else -> {
                    // Newest at the bottom, kept there while the user is:
                    // only the user's own scrolling unsticks it.
                    LaunchedEffect(listState) {
                        snapshotFlow { listState.isScrollInProgress }.filter { !it }.collect {
                            stick = listState.firstVisibleItemIndex == 0 && listState.firstVisibleItemScrollOffset < 80
                        }
                    }
                    // When the rows were first drawn, against the log's "thread opened".
                    LaunchedEffect(Unit) {
                        androidx.compose.runtime.withFrameNanos {}
                        android.util.Log.i("Kapelle", "thread drawn: ${top.size} rows")
                    }
                    // Near the oldest row shown, the ones before it are asked for.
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
                            contentPadding = PaddingValues(vertical = 8.dp),
                        ) {
                            items(top.asReversed(), key = { it.id }) { item ->
                                ItemRow(item, childrenOf(item.id), childrenOf, actions)
                            }
                            if (earlier) item(key = "earlier") {
                                Box(Modifier.fillMaxWidth().padding(16.dp), contentAlignment = Alignment.Center) {
                                    CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
                                }
                            }
                        }
                    }
                }
            } }
        }
    }
}

/** What waits to go with the next message, each with × to take it out. */
@Composable
private fun AttachmentChips(attached: List<Attachment>, onRemove: (String) -> Unit) {
    Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 8.dp), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        for (attachment in attached) {
            InputChip(
                selected = false,
                onClick = { onRemove(attachment.id) },
                label = { Text("${attachment.name} · ${sizeText(attachment.size)}", maxLines = 1, overflow = TextOverflow.Ellipsis) },
                leadingIcon = { Icon(if (attachment.image != null) Icons.Default.Image else Icons.Default.AttachFile, null, Modifier.size(18.dp)) },
                trailingIcon = { Icon(Icons.Default.Close, "Take out ${attachment.name}", Modifier.size(18.dp)) },
                modifier = Modifier.widthIn(max = 260.dp),
            )
        }
    }
}

/**
 * The agent and model, the model's effort, and the permission mode the next message goes with:
 * for a thread that is there, a change is its own from then on; for a new one, its first
 * message's.
 */
@Composable
private fun Pickers(state: HostState, thread: String, session: HostSession) {
    val choice = state.choice(thread) ?: return
    val providers = state.providers
    Row(
        Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        var models by remember { mutableStateOf(false) }
        Box {
            PickerChip(choice.label(providers), Icons.Default.SmartToy) { models = true }
            DropdownMenu(expanded = models, onDismissRequest = { models = false }) {
                for (provider in providers) {
                    Text(
                        if (provider.available) provider.name else "${provider.name}: ${provider.problem.ifBlank { "not available" }}",
                        style = MaterialTheme.typography.labelMedium,
                        color = MaterialTheme.colorScheme.primary,
                        modifier = Modifier.padding(horizontal = 16.dp, vertical = 6.dp),
                    )
                    for (model in provider.models) {
                        val chosen = choice.model.provider == provider.id && choice.model.model == model.id
                        DropdownMenuItem(
                            text = { Text(model.name) },
                            enabled = provider.available,
                            leadingIcon = { if (chosen) Icon(Icons.Default.Check, null) },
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
                PickerChip(current.replaceFirstChar { it.uppercase() }, Icons.Default.Speed) { efforts = true }
                DropdownMenu(expanded = efforts, onDismissRequest = { efforts = false }) {
                    for (value in effort.values) {
                        DropdownMenuItem(
                            text = { Text(value.replaceFirstChar { it.uppercase() }) },
                            leadingIcon = { if (value == current) Icon(Icons.Default.Check, null) },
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
            PickerChip(modeName(choice.mode), Icons.Default.Shield) { if (modes.isNotEmpty()) access = true }
            DropdownMenu(expanded = access, onDismissRequest = { access = false }) {
                for (mode in modes) {
                    DropdownMenuItem(
                        text = { Text(modeName(mode)) },
                        leadingIcon = { if (mode == choice.mode) Icon(Icons.Default.Check, null) },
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
private fun PickerChip(label: String, icon: ImageVector, onClick: () -> Unit) {
    AssistChip(
        onClick = onClick,
        label = { Text(label, maxLines = 1, overflow = TextOverflow.Ellipsis) },
        leadingIcon = { Icon(icon, null, Modifier.size(18.dp)) },
        modifier = Modifier.widthIn(max = 240.dp),
    )
}

@Composable
private fun Composer(text: TextFieldValue, onText: (TextFieldValue) -> Unit, canSend: Boolean, running: Boolean, onAttach: () -> Unit, onSend: () -> Unit, onStop: () -> Unit) {
    Surface(tonalElevation = 2.dp) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 8.dp), verticalAlignment = Alignment.Bottom) {
            IconButton(onClick = onAttach, modifier = Modifier.padding(bottom = 4.dp)) { Icon(Icons.Default.AttachFile, "Attach files") }
            OutlinedTextField(
                value = text,
                onValueChange = onText,
                placeholder = { Text(if (running) "Queue a message…" else "Message…") },
                maxLines = 6,
                keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Sentences),
                modifier = Modifier.weight(1f),
            )
            if (running) {
                FilledTonalIconButton(
                    onClick = onStop,
                    modifier = Modifier.padding(start = 6.dp, bottom = 4.dp),
                    colors = IconButtonDefaults.filledTonalIconButtonColors(containerColor = MaterialTheme.colorScheme.errorContainer),
                ) { Icon(Icons.Default.Stop, "Stop") }
            }
            FilledIconButton(onClick = onSend, enabled = canSend, modifier = Modifier.padding(start = 6.dp, bottom = 4.dp)) {
                Icon(Icons.AutoMirrored.Filled.Send, "Send")
            }
        }
    }
}

@Composable
private fun SecretCard(ask: SecretAsk, session: HostSession, thread: String) {
    var value by remember(ask.id) { mutableStateOf("") }
    var shown by remember(ask.id) { mutableStateOf(false) }
    Card(
        Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 4.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.tertiaryContainer),
    ) {
        Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Icon(Icons.Default.Key, null, modifier = Modifier.size(18.dp))
                Text("The agent asks for ${ask.label}", style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(start = 8.dp))
            }
            if (ask.reason.isNotBlank()) Text(ask.reason, style = MaterialTheme.typography.bodyMedium)
            OutlinedTextField(
                value = value,
                onValueChange = { value = it },
                singleLine = true,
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
                OutlinedButton(onClick = { session.refuseSecret(thread, ask.id) }) { Text("Refuse") }
                Button(enabled = value.isNotEmpty(), onClick = {
                    session.giveSecret(thread, ask.id, value)
                    value = ""
                }) { Text("Give") }
            }
        }
    }
}

@Composable
private fun QueuedLine(queued: QueuedMessage, session: HostSession, thread: String) {
    Surface(color = MaterialTheme.colorScheme.surfaceContainerHigh, modifier = Modifier.fillMaxWidth()) {
        Row(Modifier.padding(start = 16.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f).padding(vertical = 6.dp)) {
                Text(
                    queued.note?.let { "Kapelle · $it" } ?: if (queued.held) "Held" else "Queued",
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Text(queued.text, maxLines = 2, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyMedium)
            }
            TextButton(onClick = { session.sendQueuedNow(thread, queued.id) }) { Text("Send now") }
            if (queued.note == null) IconButton(onClick = { session.removeQueued(thread, queued.id) }) { Icon(Icons.Default.Close, "Remove") }
        }
    }
}

/** How many rows before the oldest one shown the earlier ones are asked for. */
private const val EARLIER_AHEAD = 30
