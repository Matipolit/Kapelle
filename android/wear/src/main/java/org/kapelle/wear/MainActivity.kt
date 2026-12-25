package org.kapelle.wear

import android.app.RemoteInput
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import androidx.wear.compose.foundation.lazy.ScalingLazyColumn
import androidx.wear.compose.foundation.lazy.itemsIndexed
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
    val state by link.state.collectAsStateWithLifecycle()
    KapelleWearTheme(useSystemColors = state?.useSystemColors == true) {
        AppScaffold {
            val nav = rememberSwipeDismissableNavController()
            SwipeDismissableNavHost(navController = nav, startDestination = "list") {
                composable("list") { ThreadList(link, onOpen = { nav.navigate("thread/$it") }) }
                composable("thread/{id}") { entry -> ThreadScreen(link, entry.arguments?.getString("id") ?: "") }
            }
        }
    }
}

/** Ultra-Minimal Signal thread list: frameless high-contrast rows separated by 1dp OLED hairlines. */
@Composable
fun ThreadList(link: WatchLink, onOpen: (String) -> Unit) {
    val state by link.state.collectAsStateWithLifecycle()
    val palette = WearPalette.colors
    val list = rememberScalingLazyListState()
    ScreenScaffold(scrollState = list) { padding ->
        ScalingLazyColumn(
            state = list,
            contentPadding = padding,
            verticalArrangement = Arrangement.spacedBy(0.dp),
            modifier = Modifier.fillMaxSize().background(palette.background),
        ) {
            val s = state
            item {
                ListHeader {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                    ) {
                        if (s?.host != null) {
                            Box(
                                Modifier
                                    .size(6.dp)
                                    .clip(CircleShape)
                                    .background(if (s.connected) palette.online else palette.signal),
                            )
                        }
                        Text(
                            (s?.host ?: "KAPELLE").uppercase(),
                            style = MaterialTheme.typography.labelSmall.copy(
                                fontWeight = FontWeight.SemiBold,
                                letterSpacing = 1.2.sp,
                            ),
                            color = palette.textSecondary,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
            when {
                s == null -> item { EmptyWatchState("Syncing", "Waiting for the phone app…") }
                s.host == null -> item { EmptyWatchState("No computer", "Pair a computer in the phone app.") }
                else -> {
                    s.trouble?.let { trouble ->
                        item {
                            Text(
                                trouble.uppercase(),
                                style = MaterialTheme.typography.labelSmall.copy(
                                    fontWeight = FontWeight.SemiBold,
                                    letterSpacing = 0.9.sp,
                                ),
                                color = palette.signal,
                                textAlign = TextAlign.Center,
                                modifier = Modifier.fillMaxWidth().padding(bottom = 6.dp),
                            )
                        }
                    }
                    if (s.threads.isEmpty()) {
                        item { EmptyWatchState("All quiet", "No active threads on ${s.host}.") }
                    } else {
                        itemsIndexed(s.threads, key = { _, t -> t.id }) { index, thread ->
                            MinimalThreadRow(
                                thread = thread,
                                showDivider = index < s.threads.lastIndex,
                                onClick = { onOpen(thread.id) },
                            )
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun EmptyWatchState(title: String, detail: String) {
    val palette = WearPalette.colors
    Column(
        Modifier.fillMaxWidth().padding(horizontal = TEXT_INSET, vertical = 10.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Image(painterResource(R.drawable.ic_kapelle_mark), null, Modifier.size(28.dp))
        Text(title, style = MaterialTheme.typography.titleSmall, color = palette.textPrimary, textAlign = TextAlign.Center)
        Text(detail, style = MaterialTheme.typography.bodySmall, color = palette.textSecondary, textAlign = TextAlign.Center)
    }
}

@Composable
private fun MinimalThreadRow(thread: WatchThread, showDivider: Boolean, onClick: () -> Unit) {
    val palette = WearPalette.colors
    val waiting = thread.state == ThreadState.Waiting
    val idle = thread.state == ThreadState.Idle
    Column(
        Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(horizontal = 8.dp),
    ) {
        Row(
            Modifier.fillMaxWidth().padding(vertical = 9.dp, horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            SignalDot(thread.state)
            Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    thread.title,
                    style = MaterialTheme.typography.bodyMedium.copy(
                        fontWeight = if (waiting) FontWeight.SemiBold else FontWeight.Medium,
                    ),
                    color = if (idle) palette.textSecondary else palette.textPrimary,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                val hint = askHint(thread)
                if (hint != null) {
                    Text(
                        listOfNotNull(hint, thread.computer).joinToString(" · ").uppercase(),
                        style = MaterialTheme.typography.labelSmall.copy(
                            fontWeight = FontWeight.Bold,
                            letterSpacing = 0.7.sp,
                            fontSize = 9.5.sp,
                        ),
                        color = palette.signal,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                } else {
                    val sub = subtitle(thread)
                    if (sub.isNotBlank()) {
                        Text(
                            sub,
                            style = MaterialTheme.typography.labelSmall,
                            color = when (thread.state) {
                                ThreadState.Waiting -> palette.signal
                                ThreadState.Failed -> palette.error
                                else -> palette.textSecondary
                            },
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
        if (showDivider) {
            Box(Modifier.fillMaxWidth().height(1.dp).background(palette.hairline))
        }
    }
}

private fun askHint(thread: WatchThread): String? = when (val ask = thread.ask) {
    is WatchAsk.Approval -> "Approve ${ask.tool}"
    is WatchAsk.Question -> "Question"
    null -> null
}

fun subtitle(thread: WatchThread): String {
    val state = when (thread.state) {
        ThreadState.Waiting -> "Waiting"
        ThreadState.Working -> "Working"
        ThreadState.Failed -> "Failed"
        ThreadState.Idle -> null
    }
    return listOfNotNull(state, thread.place.ifBlank { null }).joinToString(" · ")
}

@Composable
private fun SignalDot(state: ThreadState) {
    val palette = WearPalette.colors
    when (state) {
        ThreadState.Waiting -> Box(Modifier.size(8.dp).background(palette.signal, CircleShape))
        ThreadState.Working -> {
            val pulse = rememberInfiniteTransition(label = "wear-working")
            val alpha by pulse.animateFloat(0.35f, 1f, infiniteRepeatable(tween(850), RepeatMode.Reverse), label = "a")
            Box(Modifier.size(8.dp).alpha(alpha).border(1.8.dp, palette.textPrimary, CircleShape))
        }
        ThreadState.Failed -> Box(Modifier.size(8.dp).background(palette.error, CircleShape))
        ThreadState.Idle -> Box(Modifier.size(6.dp).padding(1.dp).background(palette.textFaint, CircleShape))
    }
}

/**
 * WB Ultra-Minimal Thread Screen:
 * Compact side-by-side Deny | Allow (and Reply | Stop) so conversation lines stay immediately visible.
 */
@Composable
fun ThreadScreen(link: WatchLink, id: String) {
    val state by link.state.collectAsStateWithLifecycle()
    val palette = WearPalette.colors
    val thread = state?.threads?.firstOrNull { it.id == id }
    var lines by remember { mutableStateOf<ThreadLines?>(null) }
    var status by remember { mutableStateOf<String?>(null) }
    var statusError by remember { mutableStateOf(false) }
    var busy by remember { mutableStateOf(false) }
    var asked by remember { mutableIntStateOf(0) }
    val scope = rememberCoroutineScope()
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
            statusError = false
            status = "Sending…"
            val done = link.act(WatchAction(host, id, kind, item, question, options, text))
            busy = false
            statusError = !done.ok
            status = if (done.ok) "Sent" else done.problem ?: "Failed"
            if (done.ok) asked++
        }
    }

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
        ScalingLazyColumn(
            state = list,
            contentPadding = padding,
            verticalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.fillMaxSize().background(palette.background),
        ) {
            val ask = lines?.ask ?: thread?.ask
            item {
                ListHeader {
                    Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(
                            thread?.title ?: "Thread",
                            style = MaterialTheme.typography.titleSmall,
                            color = palette.textPrimary,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                            textAlign = TextAlign.Center,
                        )
                        thread?.let { t ->
                            val sub = subtitle(t)
                            if (sub.isNotBlank()) {
                                Text(
                                    sub.uppercase(),
                                    style = MaterialTheme.typography.labelSmall.copy(
                                        fontWeight = FontWeight.SemiBold,
                                        letterSpacing = 0.8.sp,
                                        fontSize = 9.5.sp,
                                    ),
                                    color = if (t.state == ThreadState.Waiting) palette.signal else palette.textSecondary,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                }
            }

            when (ask) {
                is WatchAsk.Approval -> {
                    item {
                        Column(
                            Modifier.fillMaxWidth().padding(horizontal = TEXT_INSET),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Text(
                                "ALLOW ${ask.tool.uppercase()}",
                                style = MaterialTheme.typography.labelSmall.copy(
                                    fontWeight = FontWeight.Bold,
                                    letterSpacing = 0.9.sp,
                                ),
                                color = palette.signal,
                            )
                            if (ask.summary.isNotBlank()) {
                                Text(
                                    ask.summary,
                                    style = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                                    color = palette.textPrimary,
                                    textAlign = TextAlign.Center,
                                    maxLines = 4,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                    // WB: compact side-by-side Deny | Allow so recent context stays visible below.
                    item {
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                            PillButton(
                                label = "Deny",
                                enabled = !busy,
                                background = palette.surface,
                                contentColor = palette.textPrimary,
                                borderColor = palette.borderStrong,
                                modifier = Modifier.weight(1f),
                                onClick = { act(ActionKind.Deny, item = ask.item) },
                            )
                            PillButton(
                                label = "Allow",
                                enabled = !busy,
                                background = palette.signal,
                                contentColor = palette.onSignal,
                                borderColor = palette.signal,
                                bold = true,
                                modifier = Modifier.weight(1f),
                                onClick = { act(ActionKind.Allow, item = ask.item) },
                            )
                        }
                    }
                }
                is WatchAsk.Question -> {
                    item {
                        Column(
                            Modifier.fillMaxWidth().padding(horizontal = TEXT_INSET),
                            horizontalAlignment = Alignment.CenterHorizontally,
                            verticalArrangement = Arrangement.spacedBy(4.dp),
                        ) {
                            Text(
                                "QUESTION",
                                style = MaterialTheme.typography.labelSmall.copy(
                                    fontWeight = FontWeight.Bold,
                                    letterSpacing = 0.9.sp,
                                ),
                                color = palette.signal,
                            )
                            Text(
                                ask.question,
                                style = MaterialTheme.typography.bodySmall,
                                color = palette.textPrimary,
                                textAlign = TextAlign.Center,
                            )
                        }
                    }
                    items(ask.options) { option ->
                        Wide(option, enabled = !busy) {
                            act(ActionKind.Answer, item = ask.item, question = ask.question, options = ask.options, text = option)
                        }
                    }
                    item {
                        PillButton(
                            label = "Answer…",
                            enabled = !busy,
                            background = palette.surface,
                            contentColor = palette.textPrimary,
                            borderColor = palette.borderStrong,
                            modifier = Modifier.fillMaxWidth(),
                            onClick = {
                                words(ask.question) { act(ActionKind.Answer, item = ask.item, question = ask.question, options = ask.options, text = it) }
                            },
                        )
                    }
                }
                null -> {}
            }

            status?.let { s ->
                item {
                    Text(
                        s.uppercase(),
                        style = MaterialTheme.typography.labelSmall.copy(
                            fontWeight = FontWeight.SemiBold,
                            letterSpacing = 0.8.sp,
                        ),
                        color = if (statusError) palette.error else palette.online,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }

            // When not currently answering an approval, show Reply (and Stop while working) right up front.
            if (ask !is WatchAsk.Approval) {
                item {
                    val canReply = !busy && state?.hostKey != null
                    if (working) {
                        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(7.dp)) {
                            PillButton(
                                label = "Reply",
                                enabled = canReply,
                                background = palette.surface,
                                contentColor = palette.textPrimary,
                                borderColor = palette.borderStrong,
                                modifier = Modifier.weight(1f),
                                onClick = { words("Reply") { act(ActionKind.Reply, text = it) } },
                            )
                            StopPillButton(
                                enabled = !busy,
                                modifier = Modifier.weight(1f),
                                onClick = { act(ActionKind.Stop) },
                            )
                        }
                    } else {
                        PillButton(
                            label = "Reply",
                            enabled = canReply,
                            background = palette.surface,
                            contentColor = palette.textPrimary,
                            borderColor = palette.borderStrong,
                            modifier = Modifier.fillMaxWidth(),
                            onClick = { words("Reply") { act(ActionKind.Reply, text = it) } },
                        )
                    }
                }
            }

            val shown = lines
            when {
                shown == null -> item {
                    Box(Modifier.fillMaxWidth().padding(vertical = 10.dp), contentAlignment = Alignment.Center) {
                        CircularProgressIndicator()
                    }
                }
                shown.problem != null -> item { Note(shown.problem!!) }
                else -> {
                    if (shown.lines.isNotEmpty()) {
                        item { Box(Modifier.fillMaxWidth().padding(horizontal = 12.dp).height(1.dp).background(palette.hairline)) }
                    }
                    items(shown.lines.asReversed()) { StreamLine(it) }
                }
            }

            if (ask is WatchAsk.Approval) {
                item {
                    PillButton(
                        label = "Reply",
                        enabled = !busy && state?.hostKey != null,
                        background = palette.surface,
                        contentColor = palette.textPrimary,
                        borderColor = palette.borderStrong,
                        modifier = Modifier.fillMaxWidth(),
                        onClick = { words("Reply") { act(ActionKind.Reply, text = it) } },
                    )
                }
            }
        }
    }
}

@Composable
private fun PillButton(
    label: String,
    enabled: Boolean,
    background: Color,
    contentColor: Color,
    borderColor: Color,
    bold: Boolean = false,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    val palette = WearPalette.colors
    val shape = RoundedCornerShape(8.dp)
    Box(
        modifier = modifier
            .height(40.dp)
            .clip(shape)
            .background(if (enabled) background else Color(0xFF0E0E10))
            .border(1.dp, if (enabled) borderColor else palette.hairline, shape)
            .clickable(enabled = enabled, onClick = onClick)
            .padding(horizontal = 10.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            label,
            style = MaterialTheme.typography.labelMedium.copy(fontWeight = if (bold) FontWeight.Bold else FontWeight.SemiBold),
            color = if (enabled) contentColor else palette.textFaint,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun StopPillButton(enabled: Boolean, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val palette = WearPalette.colors
    val shape = RoundedCornerShape(8.dp)
    Box(
        modifier = modifier
            .height(40.dp)
            .clip(shape)
            .background(if (enabled) palette.signalContainer else Color(0xFF0E0E10))
            .border(1.dp, if (enabled) palette.signalBorder else palette.hairline, shape)
            .clickable(enabled = enabled, onClick = onClick)
            .padding(horizontal = 10.dp),
        contentAlignment = Alignment.Center,
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(5.dp)) {
            Box(Modifier.size(8.dp).clip(RoundedCornerShape(1.5.dp)).background(if (enabled) palette.signal else palette.textFaint))
            Text(
                "Stop",
                style = MaterialTheme.typography.labelMedium.copy(fontWeight = FontWeight.SemiBold),
                color = if (enabled) palette.signal else palette.textFaint,
                maxLines = 1,
            )
        }
    }
}

const val KEY_TEXT = "text"
const val FOLLOW_MS = 2_000L
val TEXT_INSET = 16.dp

@Composable
fun Wide(label: String, enabled: Boolean = true, tonal: Boolean = false, onClick: () -> Unit) {
    Button(
        onClick = onClick,
        enabled = enabled,
        shape = RoundedCornerShape(8.dp),
        modifier = Modifier.fillMaxWidth(),
        contentPadding = PaddingValues(horizontal = 14.dp, vertical = 9.dp),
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
        color = WearPalette.colors.textSecondary,
        textAlign = TextAlign.Center,
        modifier = Modifier.fillMaxWidth().padding(horizontal = TEXT_INSET, vertical = 3.dp),
    )
}

/** Ultra-minimal left-accented conversation stream matching Desktop & Android. */
@Composable
fun StreamLine(line: Line) {
    val palette = WearPalette.colors
    val text = plain(line.text)
    when (line.kind) {
        LineKind.User -> {
            Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min).padding(horizontal = 12.dp, vertical = 2.dp)) {
                Box(Modifier.width(2.dp).fillMaxHeight().background(palette.signal))
                Column(Modifier.weight(1f).padding(start = 8.dp), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                    Text(
                        "YOU",
                        style = MaterialTheme.typography.labelSmall.copy(
                            fontWeight = FontWeight.SemiBold,
                            letterSpacing = 0.8.sp,
                            fontSize = 9.sp,
                        ),
                        color = palette.signal,
                    )
                    Text(text, style = MaterialTheme.typography.bodySmall, color = palette.textPrimary)
                }
            }
        }
        LineKind.Agent -> {
            Row(Modifier.fillMaxWidth().height(IntrinsicSize.Min).padding(horizontal = 12.dp, vertical = 2.dp)) {
                Box(Modifier.width(2.dp).fillMaxHeight().background(palette.textPrimary))
                Column(Modifier.weight(1f).padding(start = 8.dp), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                    Text(
                        "AGENT",
                        style = MaterialTheme.typography.labelSmall.copy(
                            fontWeight = FontWeight.SemiBold,
                            letterSpacing = 0.8.sp,
                            fontSize = 9.sp,
                        ),
                        color = palette.textSecondary,
                    )
                    Text(text, style = MaterialTheme.typography.bodySmall, color = palette.textPrimary)
                }
            }
        }
        LineKind.Tool -> {
            Text(
                "• $text",
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                style = MaterialTheme.typography.labelSmall,
                color = palette.textSecondary,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 14.dp, vertical = 1.dp),
            )
        }
        LineKind.Notice -> Note(text)
    }
}

/** Markdown's marks taken out, for a screen this small. */
fun plain(markdown: String): String = markdown
    .replace(Regex("```[a-zA-Z0-9]*\\n?"), "")
    .replace("**", "")
    .replace("`", "")
    .replace(Regex("^#+ ", RegexOption.MULTILINE), "")
    .trim()
