package org.kapelle.android.ui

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
    var draft by rememberSaveable(thread) { mutableStateOf("") }
    val listState = rememberLazyListState()
    var stick by remember(thread) { mutableStateOf(true) }
    /** Counts the user's sends: each brings the list back to the bottom. */
    var sent by remember(thread) { mutableStateOf(0) }
    LaunchedEffect(session, thread) {
        session.notices.collect { notice ->
            when (notice) {
                is Notice.Problem -> snackbar.showSnackbar(notice.message)
                is Notice.SendFailed -> if (notice.thread == thread) {
                    // The message wasn't taken: it comes back to the composer.
                    if (draft.isBlank()) draft = notice.text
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
                    if (view != null) {
                        var menu by remember { mutableStateOf(false) }
                        Box {
                            IconButton(onClick = { menu = true }) { Icon(Icons.Default.MoreVert, "Thread menu") }
                            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                                if (view.state == "settled") {
                                    DropdownMenuItem(text = { Text("Unsettle") }, onClick = {
                                        menu = false
                                        session.unsettle(thread)
                                    })
                                } else {
                                    DropdownMenuItem(text = { Text("Settle") }, enabled = !working, onClick = {
                                        menu = false
                                        session.settle(thread)
                                    })
                                }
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
                chat?.queue?.forEach { queued -> QueuedLine(queued, session, thread) }
                Composer(
                    text = draft,
                    onText = { draft = it },
                    canSend = state.link is Link.Online && draft.isNotBlank() && (view != null || state.settings != null),
                    running = running,
                    onSend = {
                        if (session.send(draft.trim())) {
                            draft = ""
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
                    LaunchedEffect(top.size, top.lastOrNull()?.id, sent) {
                        if (stick && top.isNotEmpty()) listState.scrollToItem(0)
                    }
                    LazyColumn(
                        state = listState,
                        reverseLayout = true,
                        modifier = Modifier.fillMaxSize(),
                        contentPadding = PaddingValues(vertical = 8.dp),
                    ) {
                        items(top.asReversed(), key = { it.id }) { item ->
                            ItemRow(item, childrenOf(item.id), childrenOf, actions)
                        }
                    }
                }
            } }
        }
    }
}

@Composable
private fun Composer(text: String, onText: (String) -> Unit, canSend: Boolean, running: Boolean, onSend: () -> Unit, onStop: () -> Unit) {
    Surface(tonalElevation = 2.dp) {
        Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 8.dp), verticalAlignment = Alignment.Bottom) {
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
