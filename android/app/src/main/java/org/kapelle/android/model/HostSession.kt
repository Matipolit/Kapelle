package org.kapelle.android.model

import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.JsonObject
import org.kapelle.android.protocol.Commands
import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.Message
import org.kapelle.android.transport.Connection
import org.kapelle.android.transport.Dialer
import org.kapelle.android.transport.Identity
import org.kapelle.android.transport.RefusedException
import org.kapelle.android.transport.TcpDialer
import org.kapelle.android.transport.WrongKeyException
import java.util.UUID

/** Something waiting in the composer to go with the next message: an image or a file, as bytes. */
data class Attachment(
    val name: String,
    /** Its size in bytes, as sent. */
    val size: Long,
    val image: org.kapelle.android.protocol.PastedImage? = null,
    val file: org.kapelle.android.protocol.AttachedFile? = null,
    val id: String = UUID.randomUUID().toString(),
) {
    /** How much it adds to the message: its base64. */
    val weight get() = (image?.data ?: file?.data ?: "").length
}

/** The most base64 one message's attachments may come to, as the desktop's composer allows. */
const val MAX_ATTACHED_DATA = 14 * 1024 * 1024

/** Something to tell the user once: a problem, or a message handed back. */
sealed interface Notice {
    data class Problem(val message: String) : Notice
    data class SendFailed(val thread: String, val text: String, val message: String) : Notice
}

/**
 * The app's link to one host: connects (and reconnects with a backoff),
 * keeps the host's state from its events, and sends the user's commands.
 */
class HostSession(
    host: Host,
    private val identity: Identity,
    private var pairSecret: String?,
    private val scope: CoroutineScope,
    /** A pairing went through: the host to keep. */
    private val onPaired: (Host) -> Unit = {},
    private val onNotify: (HostSession, Event.Notify) -> Unit = { _, _ -> },
    private val dialer: Dialer = TcpDialer,
    private val backoff: Backoff = Backoff(),
) {
    private val _state = MutableStateFlow(HostState(host, pairing = pairSecret != null))
    val state: StateFlow<HostState> = _state.asStateFlow()
    private val _notices = MutableSharedFlow<Notice>(extraBufferCapacity = 16)
    val notices: SharedFlow<Notice> = _notices.asSharedFlow()

    val host get() = _state.value.host
    private var job: Job? = null
    /**
     * Which run of the connection loop is the current one. A run that was let go (a pause, a
     * network change) may still be blocked dialling; when it wakes it changes nothing.
     */
    private val generation = java.util.concurrent.atomic.AtomicInteger()
    @Volatile private var connection: Connection? = null
    private val wake = Channel<Unit>(Channel.CONFLATED)
    private val _attachments = MutableStateFlow<Map<String, List<Attachment>>>(emptyMap())
    /** By thread: what waits in its composer to go with the next message. */
    val attachments: StateFlow<Map<String, List<Attachment>>> = _attachments.asStateFlow()
    private val outbox = Channel<JsonObject>(Channel.UNLIMITED)

    val running get() = job?.isActive == true

    /** A new run of the loop, the one before let go. */
    private fun startLoop() {
        job?.cancel()
        val gen = generation.incrementAndGet()
        job = scope.launch(Dispatchers.IO) { run(gen) }
    }

    fun start() {
        if (running) return
        startLoop()
        scope.launch(Dispatchers.IO) {
            for (command in outbox) {
                val conn = connection
                if (conn == null || !conn.isOpen) continue
                try {
                    conn.send(command)
                } catch (e: Exception) {
                    conn.close()
                }
            }
        }
    }

    /** Ends the connection and stops trying. */
    fun stop() {
        generation.incrementAndGet()
        job?.cancel()
        job = null
        connection?.close()
        connection = null
        outbox.close()
        _state.update { it.copy(link = Link.Idle) }
    }

    /** Drops the connection for now, keeping what is shown; [reconnectNow] resumes. */
    fun pause() {
        generation.incrementAndGet()
        job?.cancel()
        job = null
        connection?.close()
        connection = null
        _state.update { it.copy(link = Link.Idle) }
    }

    /** Tries now instead of at the next backoff (also after a refusal). */
    fun reconnectNow() {
        if (!running) {
            startLoop()
        } else {
            wake.trySend(Unit)
        }
    }

    /**
     * The phone's network changed (Wi-Fi gone, mobile data come): the connection on the old
     * network is dead without knowing it, and a dial under way may be stuck on it. Both are let
     * go and the host is dialled again at once, from the first backoff step. Nothing happens
     * while paused or refused.
     */
    fun networkChanged() {
        val link = _state.value.link
        if (link is Link.Refused || (link is Link.Idle && !running)) return
        connection?.close()
        backoff.reset()
        startLoop()
    }

    private suspend fun run(gen: Int) {
        // Every change below is this run's only while it is the current one.
        fun current() = gen == generation.get() && job?.isActive != false
        var attempt = 0
        while (currentCoroutineContext().isActive && current()) {
            attempt++
            // A wake asked for before this try is answered by it.
            wake.tryReceive()
            _state.update { it.copy(link = Link.Connecting(attempt)) }
            val conn = try {
                // Blocks (at most the dial and handshake timeouts); a run let go meanwhile is seen
                // right after.
                Connection.open(host, identity, pairSecret, dialer).also {
                    if (!currentCoroutineContext().isActive || !current()) {
                        it.close()
                        return
                    }
                }
            } catch (e: RefusedException) {
                if (current()) _state.update { it.copy(link = Link.Refused(e.reason), pairing = false) }
                return
            } catch (e: WrongKeyException) {
                if (current()) _state.update { it.copy(link = Link.Refused(e.message ?: "Another key answered.")) }
                return
            } catch (e: Exception) {
                if (e is kotlinx.coroutines.CancellationException) throw e
                if (!current()) return
                val wait = backoff.next()
                _state.update { it.copy(link = Link.Retrying(System.currentTimeMillis() + wait, e.message ?: e.javaClass.simpleName, downSince(it))) }
                withTimeoutOrNull(wait) { wake.receive() }
                continue
            }
            backoff.reset()
            attempt = 0
            if (pairSecret != null) {
                pairSecret = null
                val paired = host.copy(name = conn.welcome.name.ifBlank { host.name })
                _state.update { it.copy(host = paired, pairing = false) }
                onPaired(paired)
            }
            connection = conn
            _state.update { it.copy(link = Link.Online(conn.welcome.name, conn.welcome.kapelle)) }
            val closed = CompletableDeferred<Throwable?>()
            conn.start(onMessage = ::received, onClosed = { closed.complete(it) })
            // The thread shown is opened again: its rows come anew and
            // replace the ones shown meanwhile.
            _state.value.chat?.let { chat -> outbox.trySend(Commands.openThread(chat.thread)) }
            val why = try {
                closed.await()
            } finally {
                conn.close()
                // A newer run may have its own connection by now.
                if (connection === conn) connection = null
            }
            if (!current()) return
            if (why is RefusedException) {
                _state.update { it.copy(link = Link.Refused(why.reason)) }
                return
            }
            val wait = backoff.next()
            _state.update { it.copy(link = Link.Retrying(System.currentTimeMillis() + wait, why?.message ?: "The connection closed.", downSince(it))) }
            withTimeoutOrNull(wait) { wake.receive() }
        }
    }

    /** When the link went down: kept across tries. */
    private fun downSince(state: HostState): Long = (state.link as? Link.Retrying)?.since ?: System.currentTimeMillis()

    private fun received(message: Message) {
        val event = (message as? Message.EventMessage)?.event ?: return
        _state.update { it.apply(event) }
        when (event) {
            is Event.Problem -> _notices.tryEmit(Notice.Problem(event.message))
            is Event.SendFailed -> {
                // What went with it comes back to the composer too.
                val back = event.images.map { Attachment("Image", it.data.length * 3L / 4, image = it) } +
                    event.files.map { Attachment(it.name, it.data.length * 3L / 4, file = it) }
                if (back.isNotEmpty()) _attachments.update { it + (event.thread to (back + (it[event.thread] ?: emptyList()))) }
                _notices.tryEmit(Notice.SendFailed(event.thread, event.text, event.message))
            }
            is Event.Notify -> onNotify(this, event)
            else -> {}
        }
    }

    val online get() = _state.value.link is Link.Online

    private fun command(json: JsonObject): Boolean {
        if (!online) return false
        outbox.trySend(json)
        return true
    }

    fun openThread(thread: String) {
        _state.update { it.copy(chat = ChatState(thread)) }
        command(Commands.openThread(thread))
    }

    /** An empty thread in `project`; it is made by its first message. */
    fun newThread(project: String): String {
        val thread = UUID.randomUUID().toString()
        _state.update { it.copy(chat = ChatState(thread, newIn = project, loaded = true)) }
        command(Commands.openThread(thread))
        return thread
    }

    fun closeThread() {
        if (_state.value.chat == null) return
        _state.update { it.copy(chat = null) }
        command(Commands.closeThread())
    }

    /**
     * Sends `text` in the open thread, with what waits in its composer, and the model and
     * permission mode the pickers show: the thread's own, what was picked, or for a new thread
     * the settings' defaults. False, with a notice, when it can't go.
     */
    fun send(text: String): Boolean {
        val s = _state.value
        val chat = s.chat ?: return false
        val view = s.thread(chat.thread)
        val project = view?.project ?: chat.newIn
        val choice = s.choice(chat.thread)
        if (project == null || choice == null) {
            _notices.tryEmit(Notice.Problem("Kapelle isn't ready yet."))
            return false
        }
        val attached = _attachments.value[chat.thread] ?: emptyList()
        val images = attached.mapNotNull { it.image }
        val files = attached.mapNotNull { it.file }
        if (!command(Commands.send(chat.thread, project, text, choice.model, choice.mode, images, files))) {
            _notices.tryEmit(Notice.Problem("Not connected to ${s.host.name}."))
            return false
        }
        _attachments.update { it - chat.thread }
        return true
    }

    /**
     * The pickers' new choice for `thread`: a thread that is there takes it from its next message
     * on (the host keeps it); a new one keeps it for its first message.
     */
    fun choose(thread: String, choice: Choice) {
        _state.update { s -> s.chat?.takeIf { it.thread == thread }?.let { s.copy(chat = it.copy(picked = choice)) } ?: s }
        if (_state.value.thread(thread) != null) act(Commands.setThreadOptions(thread, choice.model, choice.mode))
    }

    /** Adds `attachment` to what goes with `thread`'s next message; why not, when it doesn't fit. */
    fun attach(thread: String, attachment: Attachment): String? {
        val held = (_attachments.value[thread] ?: emptyList()).sumOf { it.weight }
        if (held + attachment.weight > MAX_ATTACHED_DATA) {
            return "${attachment.name} doesn't fit in this message: one message takes about 10 MB in all."
        }
        _attachments.update { it + (thread to ((it[thread] ?: emptyList()) + attachment)) }
        return null
    }

    fun detach(thread: String, id: String) = _attachments.update { all -> all + (thread to (all[thread] ?: emptyList()).filter { it.id != id }) }

    private fun act(json: JsonObject) {
        if (!command(json)) _notices.tryEmit(Notice.Problem("Not connected to ${host.name}."))
    }

    fun stopThread(thread: String) = act(Commands.stop(thread))
    fun answerQuestion(thread: String, item: String, answers: Map<String, List<String>>) = act(Commands.answerQuestion(thread, item, answers))
    fun answerApproval(thread: String, item: String, allow: Boolean) = act(Commands.answerApproval(thread, item, allow))
    fun giveSecret(thread: String, ask: String, value: String) = act(Commands.giveSecret(thread, ask, value))
    fun refuseSecret(thread: String, ask: String) = act(Commands.refuseSecret(thread, ask))
    fun settle(thread: String) = act(Commands.settle(thread))
    fun unsettle(thread: String) = act(Commands.unsettle(thread))
    fun sendQueuedNow(thread: String, queued: String) = act(Commands.sendQueuedNow(thread, queued))
    fun removeQueued(thread: String, queued: String) = act(Commands.removeQueued(thread, queued))
}

/** 1 s, doubling, to 30 s. */
class Backoff(private val first: Long = 1_000, private val most: Long = 30_000) {
    private var next = first

    fun next(): Long = next.also { next = minOf(most, next * 2) }

    fun reset() {
        next = first
    }
}
