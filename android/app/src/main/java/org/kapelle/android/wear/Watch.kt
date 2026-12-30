package org.kapelle.android.wear

import android.util.Log
import com.google.android.gms.tasks.Task
import com.google.android.gms.tasks.TaskCompletionSource
import com.google.android.gms.wearable.PutDataMapRequest
import com.google.android.gms.wearable.Wearable
import com.google.android.gms.wearable.WearableListenerService
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.tasks.await
import kotlinx.coroutines.withContext
import org.kapelle.android.Ask
import org.kapelle.android.KapelleApp
import org.kapelle.android.model.Attached
import org.kapelle.android.model.HostSession
import org.kapelle.android.model.HostState
import org.kapelle.android.model.Link
import org.kapelle.android.model.Native
import org.kapelle.android.model.headOf
import org.kapelle.android.model.Reach
import org.kapelle.android.model.ThreadRef
import org.kapelle.android.model.knownThreads
import org.kapelle.android.model.markdownBlocks
import org.kapelle.android.model.reach
import org.kapelle.android.model.splitAttached
import org.kapelle.android.pendingAsk
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.ItemBody
import org.kapelle.wearlink.Done
import org.kapelle.wearlink.Line
import org.kapelle.wearlink.LineKind
import org.kapelle.wearlink.MdBlock
import org.kapelle.wearlink.Paths
import org.kapelle.wearlink.Piece
import org.kapelle.wearlink.ThreadLines
import org.kapelle.wearlink.ThreadState
import org.kapelle.wearlink.WatchAction
import org.kapelle.wearlink.WatchAsk
import org.kapelle.wearlink.WatchState
import org.kapelle.wearlink.WatchThread
import org.kapelle.wearlink.read
import org.kapelle.wearlink.toBytes

/** A watch request that takes this long is logged, with where its time went. */
const val SLOW_MS = 1_000L

/** How many threads the watch is shown: the waiting and working ones first, then the latest. */
const val WATCH_THREADS = 12

/** How many of a thread's last lines the watch is sent, and how long each may be. */
const val WATCH_LINES = 12
const val WATCH_LINE_CHARS = 600

/** What the watch knows the thread `at` by ([WatchThread.id]); it goes into a route there, so no `/`. */
fun watchId(at: ThreadRef) = "${at.host}.${at.thread}"

/** The thread the watch names `id`; null for one shown by a phone app that had one computer. */
fun watched(id: String): ThreadRef? = id.indexOf('.').takeIf { it > 0 }?.let { ThreadRef(id.take(it), id.substring(it + 1)) }

/** What the watch shows of `computers`: their threads that matter now, with what the waiting ones ask. */
fun watchState(computers: List<HostState>, asks: Map<ThreadRef, Ask>, now: Long, useSystemColors: Boolean = false): WatchState {
    val first = computers.firstOrNull() ?: return WatchState(at = now, useSystemColors = useSystemColors)
    val several = computers.size > 1
    fun stateOf(view: org.kapelle.android.protocol.ThreadView) = when {
        view.needsUser -> ThreadState.Waiting
        view.state == "working" -> ThreadState.Working
        view.failed -> ThreadState.Failed
        else -> ThreadState.Idle
    }
    val threads = knownThreads(computers)
        .flatMap { state -> state.threads.filter { it.state != "settled" }.map { Triple(state, it, stateOf(it)) } }
        .sortedWith(compareBy<Triple<HostState, org.kapelle.android.protocol.ThreadView, ThreadState>> { it.third.ordinal }.thenByDescending { it.second.lastActivityAt })
        .take(WATCH_THREADS)
        .map { (state, view, threadState) ->
            val project = state.project(view.project)
            val at = ThreadRef(state.host.key, view.id)
            WatchThread(
                id = watchId(at),
                title = view.title,
                project = if (project?.scratch == true) "Chats" else project?.title ?: "",
                state = threadState,
                ask = if (threadState == ThreadState.Waiting) asks[at]?.let(::watchAsk) else null,
                computer = state.host.name.takeIf { several },
            )
        }
    return WatchState(
        host = if (several) "Kapelle" else first.host.name,
        hostKey = first.host.key,
        connected = computers.any { it.link is Link.Online },
        // One let go (the app is away and nothing works there) is connected when something is tapped.
        away = computers.filter { it.reach == Reach.Away && it.link !is Link.Idle }.map { it.host.name },
        at = now,
        threads = threads,
        useSystemColors = useSystemColors,
    )
}

fun watchAsk(ask: Ask): WatchAsk = when (ask) {
    is Ask.Approval -> WatchAsk.Approval(ask.item, ask.tool, ask.summary)
    is Ask.Question -> WatchAsk.Question(ask.item, ask.question, ask.options)
}

/** The last lines of `items` a watch shows: messages, and one line for each tool; a subagent's own items left out. */
fun watchLines(items: List<Item>): List<Line> {
    val ids = items.mapTo(HashSet()) { it.id }
    // From the last back, to work out no more than show.
    return items.asReversed().asSequence()
        .filter { it.parent == null || it.parent !in ids }
        .mapNotNull { item ->
            when (val body = item.body) {
                is ItemBody.UserMessage -> Line(LineKind.User, saidIn(body.text), item.id)
                is ItemBody.AssistantMessage -> body.text.takeIf { it.isNotBlank() }?.let { said ->
                    val pieces = beginning(markdownBlocks(said), WATCH_LINE_CHARS)
                    Line(LineKind.Agent, Native.plain(said) ?: said, item.id, if (isPlain(pieces)) emptyList() else pieces)
                }
                is ItemBody.ToolCall -> Line(LineKind.Tool, headOf(body).title, item.id)
                is ItemBody.Error -> Line(LineKind.Notice, body.message, item.id)
                is ItemBody.Notice -> Line(LineKind.Notice, body.text, item.id)
                else -> null
            }
        }
        .take(WATCH_LINES)
        .toList()
        .asReversed()
        .map { it.copy(text = if (it.text.length > WATCH_LINE_CHARS) it.text.take(WATCH_LINE_CHARS) + "…" else it.text) }
}

/** What the user wrote, or, of a message without words, what it brought. */
private fun saidIn(text: String): String {
    val (words, brought) = splitAttached(text)
    return words.ifEmpty { brought.joinToString { if (it is Attached.File) it.name else "Attached image" } }
}

/** Whether `pieces` say no more than their plain words. */
private fun isPlain(pieces: List<Piece>) = (pieces.singleOrNull()?.block as? MdBlock.Paragraph)?.let { it.text.spans.isEmpty() && !it.quoted } == true

/**
 * Keeps the watch's data item up to date with every computer's threads. What a waiting thread
 * asks is learnt through [KapelleApp.asks], once each time it starts waiting, and only while a watch
 * is connected: without one the state is still written (a watch connecting later reads it there),
 * but no thread is looked at for it.
 */
class WatchBridge(private val app: KapelleApp, private val scope: CoroutineScope) {
    @OptIn(FlowPreview::class)
    fun start() {
        scope.launch {
            combine(
                app.computers.listed,
                app.asks.known,
                app.settings.map { it.useSystemColors }.distinctUntilChanged(),
            ) { computers, known, useSystemColors -> Triple(computers, known, useSystemColors) }
                .debounce(PUBLISH_AFTER_MS)
                .collect { (computers, known, useSystemColors) ->
                    computers.forEach(::learnAsks)
                    publish(watchState(computers, known, 0, useSystemColors))
                }
        }
    }

    /** Looks at what waiting threads not looked at yet wait on, when a watch is there to show it. */
    private fun learnAsks(state: HostState) {
        val session = app.computers.session(state.host.key) ?: return
        val waiting = state.threads.filter { it.needsUser }.mapTo(HashSet()) { it.id }
        app.asks.keep(session, waiting)
        if (state.link !is Link.Online) return
        val unknown = waiting.filter { !app.asks.looked(session, it) }
        if (unknown.isEmpty()) return
        scope.launch {
            if (watchConnected()) for (thread in unknown) launch { app.asks.of(session, thread) }
        }
    }

    /** Whether a watch is connected to the phone now: false without Google Play services. */
    private suspend fun watchConnected(): Boolean = try {
        Wearable.getNodeClient(app).connectedNodes.await().isNotEmpty()
    } catch (e: Exception) {
        false
    }

    private var published: WatchState? = null

    private suspend fun publish(state: WatchState) {
        // Only what changed goes out: the time it was written is no change.
        if (state == published) return
        published = state
        val request = PutDataMapRequest.create(Paths.STATE).apply {
            dataMap.putByteArray(Paths.KEY_STATE, state.copy(at = System.currentTimeMillis()).toBytes())
        }.asPutDataRequest().setUrgent()
        try {
            Wearable.getDataClient(app).putDataItem(request).await()
        } catch (e: Exception) {
            // No Google Play services, or no watch: nothing to tell.
            Log.i("Kapelle", "watch: not told: ${e.message}")
        }
    }

    companion object {
        /** Changes that come together go to the watch as one. */
        const val PUBLISH_AFTER_MS = 400L
    }
}

/** The watch's requests: a thread's last lines, one of them whole, and what was tapped. */
class WatchService : WearableListenerService() {
    override fun onRequest(nodeId: String, path: String, request: ByteArray): Task<ByteArray>? {
        val app = applicationContext as KapelleApp
        val answer = TaskCompletionSource<ByteArray>()
        app.scope.launch {
            val start = System.nanoTime()
            val bytes = try {
                when (path) {
                    Paths.THREAD -> app.watchLines(String(request, Charsets.UTF_8)).toBytes()
                    Paths.ITEM -> app.watchLooks.page(request.read()).toBytes()
                    Paths.ACT -> app.fromWatch(request.read<WatchAction>()).toBytes()
                    else -> Done(false, "This phone app doesn't know \"$path\"; update it.").toBytes()
                }
            } catch (e: Exception) {
                Log.w("Kapelle", "watch: $path failed", e)
                Done(false, e.message ?: e.javaClass.simpleName).toBytes()
            }
            val took = (System.nanoTime() - start) / 1_000_000
            if (took >= SLOW_MS) Log.i("Kapelle", "watch: $path answered in $took ms, ${bytes.size} bytes")
            answer.setResult(bytes)
        }
        return answer.task
    }
}

/** A thread's last lines and what it waits on, read through `session`. */
suspend fun threadLines(session: HostSession, thread: String): ThreadLines {
    val items = session.peek(thread) ?: return ThreadLines(thread, problem = "${session.host.name} didn't answer.")
    return withContext(Dispatchers.Default) { ThreadLines(thread, watchLines(items), pendingAsk(items)?.let(::watchAsk)) }
}
