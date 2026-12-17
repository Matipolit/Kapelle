package org.kapelle.wear

import android.app.RemoteInput
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.repeatOnLifecycle
import androidx.lifecycle.lifecycleScope
import androidx.wear.compose.foundation.lazy.ScalingLazyColumn
import androidx.wear.compose.foundation.lazy.items
import androidx.wear.compose.foundation.lazy.rememberScalingLazyListState
import androidx.wear.compose.material3.AppScaffold
import androidx.wear.compose.material3.Button
import androidx.wear.compose.material3.ButtonDefaults
import androidx.wear.compose.material3.CircularProgressIndicator
import androidx.wear.compose.material3.ListHeader
import androidx.wear.compose.material3.MaterialTheme
import androidx.wear.compose.material3.ScreenScaffold
import androidx.wear.compose.material3.Text
import androidx.wear.compose.navigation.SwipeDismissableNavHost
import androidx.wear.compose.navigation.composable
import androidx.wear.compose.navigation.rememberSwipeDismissableNavController
import androidx.wear.input.RemoteInputIntentHelper
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import org.kapelle.wearlink.ActionKind
import org.kapelle.wearlink.Line
import org.kapelle.wearlink.LineKind
import org.kapelle.wearlink.ThreadLines
import org.kapelle.wearlink.ThreadState
import org.kapelle.wearlink.WatchAction
import org.kapelle.wearlink.WatchAsk
import org.kapelle.wearlink.WatchThread

class MainActivity : ComponentActivity() {
    private lateinit var link: WatchLink

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        link = WatchLink(this)
        setContent { KapelleWatch(link) }
    }

    override fun onStart() {
        super.onStart()
        link.listen()
        lifecycleScope.launch { link.load() }
    }

    override fun onStop() {
        link.stop()
        super.onStop()
    }
}

@Composable
fun KapelleWatch(link: WatchLink) {
    MaterialTheme {
        AppScaffold {
            val nav = rememberSwipeDismissableNavController()
            SwipeDismissableNavHost(navController = nav, startDestination = "list") {
                composable("list") { ThreadList(link, onOpen = { nav.navigate("thread/$it") }) }
                composable("thread/{id}") { entry -> ThreadScreen(link, entry.arguments?.getString("id") ?: "") }
            }
        }
    }
}

/** The open computer's threads: the waiting ones first. */
@Composable
fun ThreadList(link: WatchLink, onOpen: (String) -> Unit) {
    val state by link.state.collectAsStateWithLifecycle()
    val list = rememberScalingLazyListState()
    ScreenScaffold(scrollState = list) { padding ->
        ScalingLazyColumn(state = list, contentPadding = padding, modifier = Modifier.fillMaxSize()) {
            val s = state
            item { ListHeader { Text(s?.host ?: "Kapelle", maxLines = 1, overflow = TextOverflow.Ellipsis) } }
            when {
                s == null -> item { Note("Waiting for the Kapelle app on the phone…") }
                s.host == null -> item { Note("Open a computer in the Kapelle app on the phone.") }
                else -> {
                    if (!s.connected) item { Note("The phone isn't connected to ${s.host} now.") }
                    if (s.threads.isEmpty()) item { Note("No threads.") }
                    items(s.threads, key = { it.id }) { thread ->
                        Button(
                            onClick = { onOpen(thread.id) },
                            modifier = Modifier.fillMaxWidth(),
                            colors = if (thread.state == ThreadState.Waiting) ButtonDefaults.buttonColors() else ButtonDefaults.filledTonalButtonColors(),
                            secondaryLabel = { Text(subtitle(thread), maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        ) {
                            Text(thread.title, maxLines = 2, overflow = TextOverflow.Ellipsis)
                        }
                    }
                }
            }
        }
    }
}

fun subtitle(thread: WatchThread): String {
    val state = when (thread.state) {
        ThreadState.Waiting -> "Waits for you"
        ThreadState.Working -> "Working"
        ThreadState.Failed -> "Failed"
        ThreadState.Idle -> null
    }
    return listOfNotNull(state, thread.project.ifBlank { null }).joinToString(" · ")
}

/** One thread: what it asks, Reply and Stop, and its last lines, newest first. */
@Composable
fun ThreadScreen(link: WatchLink, id: String) {
    val state by link.state.collectAsStateWithLifecycle()
    val thread = state?.threads?.firstOrNull { it.id == id }
    var lines by remember { mutableStateOf<ThreadLines?>(null) }
    var status by remember { mutableStateOf<String?>(null) }
    var busy by remember { mutableStateOf(false) }
    var asked by remember { mutableIntStateOf(0) }
    val scope = rememberCoroutineScope()
    // Read again when the thread moves on (a request answered, a turn ended), and every little
    // while as it works, while it is on screen: the host tells the phone only of the thread the
    // phone has open, so what the agent writes meanwhile is asked for.
    val lifecycle = LocalLifecycleOwner.current.lifecycle
    val working = thread?.state == ThreadState.Working
    LaunchedEffect(id, asked, thread?.state) {
        lifecycle.repeatOnLifecycle(Lifecycle.State.STARTED) {
            if (lines != null) delay(300)
            while (true) {
                lines = link.lines(id)
                if (!working) break
                delay(FOLLOW_MS)
            }
        }
    }

    fun act(kind: ActionKind, item: String? = null, question: String? = null, options: List<String> = emptyList(), text: String? = null) {
        val host = state?.hostKey ?: return
        scope.launch {
            busy = true
            status = "Sending…"
            val done = link.act(WatchAction(host, id, kind, item, question, options, text))
            busy = false
            status = if (done.ok) "Sent." else done.problem ?: "It didn't go."
            if (done.ok) asked++
        }
    }

    // Words said or typed: for Answer or Reply, whichever asked for them.
    var withWords by remember { mutableStateOf<(String) -> Unit>({}) }
    val input = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        val text = result.data?.let { RemoteInput.getResultsFromIntent(it) }?.getCharSequence(KEY_TEXT)?.toString()?.trim()
        if (!text.isNullOrEmpty()) withWords(text)
    }
    fun words(label: String, then: (String) -> Unit) {
        withWords = then
        val intent = RemoteInputIntentHelper.createActionRemoteInputIntent()
        RemoteInputIntentHelper.putRemoteInputsExtra(intent, listOf(RemoteInput.Builder(KEY_TEXT).setLabel(label).build()))
        input.launch(intent)
    }

    val list = rememberScalingLazyListState()
    ScreenScaffold(scrollState = list) { padding ->
        ScalingLazyColumn(state = list, contentPadding = padding, modifier = Modifier.fillMaxSize()) {
            item { ListHeader { Text(thread?.title ?: "Thread", maxLines = 2, overflow = TextOverflow.Ellipsis, textAlign = TextAlign.Center) } }
            thread?.let { item { Note(subtitle(it)) } }
            when (val ask = lines?.ask ?: thread?.ask) {
                is WatchAsk.Approval -> {
                    item { Text("${ask.tool}: ${ask.summary}", style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(horizontal = TEXT_INSET)) }
                    item { Wide("Allow", enabled = !busy) { act(ActionKind.Allow, item = ask.item) } }
                    item { Wide("Deny", enabled = !busy, tonal = true) { act(ActionKind.Deny, item = ask.item) } }
                }
                is WatchAsk.Question -> {
                    item { Text(ask.question, style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(horizontal = TEXT_INSET)) }
                    items(ask.options) { option ->
                        Wide(option, enabled = !busy) { act(ActionKind.Answer, item = ask.item, question = ask.question, options = ask.options, text = option) }
                    }
                    item {
                        Wide("Answer…", enabled = !busy, tonal = true) {
                            words(ask.question) { act(ActionKind.Answer, item = ask.item, question = ask.question, options = ask.options, text = it) }
                        }
                    }
                }
                null -> {}
            }
            status?.let { item { Note(it) } }
            item { Wide("Reply", enabled = !busy && state?.hostKey != null, tonal = true) { words("Reply") { act(ActionKind.Reply, text = it) } } }
            if (thread?.state == ThreadState.Working) item { Wide("Stop", enabled = !busy, tonal = true) { act(ActionKind.Stop) } }
            val shown = lines
            when {
                shown == null -> item { CircularProgressIndicator() }
                shown.problem != null -> item { Note(shown.problem!!) }
                else -> items(shown.lines.asReversed()) { LineText(it) }
            }
        }
    }
}

const val KEY_TEXT = "text"

/** How often a working thread on screen is read again. */
const val FOLLOW_MS = 2_000L

/** How far text keeps from the screen's sides: a round screen cuts what is wider than its middle. */
val TEXT_INSET = 18.dp

@Composable
fun Wide(label: String, enabled: Boolean = true, tonal: Boolean = false, onClick: () -> Unit) {
    Button(
        onClick = onClick,
        enabled = enabled,
        modifier = Modifier.fillMaxWidth(),
        colors = if (tonal) ButtonDefaults.filledTonalButtonColors() else ButtonDefaults.buttonColors(),
    ) {
        Text(label, maxLines = 2, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
fun Note(text: String) {
    Text(
        text,
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        textAlign = TextAlign.Center,
        modifier = Modifier.fillMaxWidth().padding(horizontal = TEXT_INSET),
    )
}

/** A line of the thread: who said it, then what. */
@Composable
fun LineText(line: Line) {
    val who = when (line.kind) {
        LineKind.User -> "You"
        LineKind.Agent -> "Agent"
        LineKind.Tool -> "Tool"
        LineKind.Notice -> "Note"
    }
    val text = plain(line.text)
    val aside = line.kind == LineKind.Tool || line.kind == LineKind.Notice
    Text(
        "$who: $text",
        // A tool's line is a glance at what it did; a message is read whole.
        maxLines = if (aside) 2 else Int.MAX_VALUE,
        overflow = TextOverflow.Ellipsis,
        style = if (aside) MaterialTheme.typography.labelSmall else MaterialTheme.typography.bodySmall,
        color = if (aside) MaterialTheme.colorScheme.onSurfaceVariant else MaterialTheme.colorScheme.onSurface,
        modifier = Modifier.fillMaxWidth().padding(horizontal = TEXT_INSET, vertical = 2.dp),
    )
}

/** Markdown's marks taken out, for a screen this small. */
fun plain(markdown: String): String = markdown
    .replace(Regex("```[a-zA-Z0-9]*\\n?"), "")
    .replace("**", "")
    .replace("`", "")
    .replace(Regex("^#+ ", RegexOption.MULTILINE), "")
    .trim()
