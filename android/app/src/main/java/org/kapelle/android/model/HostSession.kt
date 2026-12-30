package org.kapelle.android.model

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonPrimitive
import org.kapelle.android.protocol.Commands
import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.ItemBody
import org.kapelle.android.protocol.wireJson
import org.kapelle.android.transport.Connection
import org.kapelle.android.transport.Identity
import org.kapelle.android.transport.KEPT_FOR_MS
import org.kapelle.android.transport.OutOfStepException
import org.kapelle.android.transport.RefusedException
import org.kapelle.android.transport.Talk
import org.kapelle.android.transport.WrongKeyException
import org.kapelle.android.transport.isSince
import java.util.UUID
import java.util.concurrent.atomic.AtomicInteger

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
    /** A message for a thread wasn't taken, or may not have arrived: its text, to be kept for the composer. */
    private val onHandedBack: (HostSession, String, String) -> Unit = { _, _, _ -> },
    private val backoff: Backoff = Backoff(),
    /** The profile the user last picked to see on this host. */
    profile: String? = null,
    /** What it said of itself in an earlier run. */
    seen: Seen? = null,
    /** Whether the app is away: a host gone for long is then tried only every [GONE_RETRY_MS]. */
    private val away: () -> Boolean = { false },
) {
    private val _state = MutableStateFlow(
        HostState(
            host,
            pairing = pairSecret != null,
            profile = profile,
            kapelle = seen?.kapelle,
            allows = seen?.allows,
            projects = seen?.projects ?: emptyList(),
            seenProfiles = seen?.profiles ?: emptyList(),
        ),
    )
    val state: StateFlow<HostState> = _state.asStateFlow()
    private val _notices = MutableSharedFlow<Notice>(extraBufferCapacity = 16)
    val notices: SharedFlow<Notice> = _notices.asSharedFlow()

    val host get() = _state.value.host
    private var job: Job? = null
    /**
     * Which run of the connection loop is the current one. A run that was let go (a pause, a
     * network change) may still be blocked dialling; when it wakes it changes nothing.
     */
    private val generation = AtomicInteger()
    @Volatile private var connection: Connection? = null
    /** The conversation with the host, kept while its connection is broken: the next one goes on with it. */
    private var going: Talk? = null
    /** The thread the host was last told is open, in [going]. */
    private var openThere: String? = null
    /** Since when [going] has had no connection. */
    private var brokeAt = 0L
    /** Of the three above. */
    private val goingLock = Any()
    /** What the host said of its stopping before it went; kept until it is back. */
    @Volatile private var stopping: HostStop? = null
    /** When the link went down: kept across tries (each first shows [Link.Connecting]) until it is back. */
    @Volatile private var downAt: Long? = null
    private val wake = Channel<Unit>(Channel.CONFLATED)
    val attachments = Attachments()
    private val outbox = Channel<JsonObject>(Channel.UNLIMITED)
    /** How many commands went into the outbox, and how many of them it has handled. */
    private val queued = java.util.concurrent.atomic.AtomicLong()
    private val handled = MutableStateFlow(0L)

    private fun queue(json: JsonObject) {
        queued.incrementAndGet()
        if (outbox.trySend(json).isFailure) handled.update { it + 1 }
    }

    /** Waits (at most `timeout`) until what was queued so far has been written, and where the host says so, has arrived. */
    suspend fun flush(timeout: Long = 3_000) {
        val until = queued.get()
        val from = System.currentTimeMillis()
        withTimeoutOrNull(timeout) { handled.first { it >= until } } ?: return
        val left = timeout - (System.currentTimeMillis() - from)
        if (left > 0) withContext(Dispatchers.IO) { connection?.talk?.arrived(left) }
    }

    val running get() = job?.isActive == true

    /** Writes what is queued, from the first connection on until [stop]. */
    private var sender: Job? = null
    private var stopped = false

    /** A new run of the loop, the one before let go. */
    private fun startLoop() {
        // The host was removed: a request still waiting for it doesn't bring it back.
        if (stopped) return
        if (sender == null) sender = scope.launch(Dispatchers.IO) { sendQueued() }
        job?.cancel()
        val gen = generation.incrementAndGet()
        job = scope.launch(Dispatchers.IO) { run(gen) }
    }

    fun start() {
        if (!running) startLoop()
    }

    private suspend fun sendQueued() {
        for (command in outbox) {
            val conn = connection
            try {
                if (!say(command) && conn != null && conn.isOpen) conn.send(command)
            } catch (e: Exception) {
                conn?.close()
            } finally {
                handled.update { it + 1 }
            }
        }
    }

    /** Says `command` in the conversation there is, connected or not: it arrives, or is handed back. False: there is none. */
    private fun say(command: JsonObject): Boolean = synchronized(goingLock) {
        val talk = going ?: return false
        when (command["type"]?.jsonPrimitive?.content) {
            "openThread", "openThreadEnd" -> openThere = command["thread"]?.jsonPrimitive?.content
            "closeThread" -> openThere = null
        }
        talk.say(command)
        return true
    }

    /** Lets go of the conversation there was, which the host doesn't have any more: what may not have arrived is told. */
    private fun giveUp() {
        _state.update { it.copy(goesOn = false) }
        val commands = synchronized(goingLock) { going.also { going = null } }?.over() ?: return
        val (messages, others) = commands.partition { it["type"]?.jsonPrimitive?.content == "send" }
        for (command in messages) {
            val sent = runCatching { wireJson.decodeFromJsonElement(Event.SendFailed.serializer(), JsonObject(command + ("message" to JsonPrimitive("")))) }.getOrNull() ?: continue
            handBack(sent.copy(message = "The connection to ${host.name} broke, and this may not have arrived: look in the thread before you send it again."))
        }
        if (others.any { it["type"]?.jsonPrimitive?.content !in LOOKS }) {
            _notices.tryEmit(Notice.Problem("The connection to ${host.name} broke, and the last thing you did there may not have arrived."))
        }
    }

    /** What went with a message comes back to the composer, and its text. */
    private fun handBack(event: Event.SendFailed) {
        attachments.handBack(event.thread, event.images, event.files)
        onHandedBack(this, event.thread, event.text)
        _notices.tryEmit(Notice.SendFailed(event.thread, event.text, event.message))
    }

    /** Ends the connection and stops trying, for good. */
    fun stop() {
        synchronized(goingLock) { stopped = true }
        pause()
        outbox.close()
        val talk = synchronized(goingLock) { going.also { going = null } } ?: return
        scope.launch(Dispatchers.IO) { talk.over() }
    }

    /** Drops the connection for now, keeping what is shown; [reconnectNow] resumes. */
    fun pause() {
        android.util.Log.i("Kapelle", "session: ${host.name} paused")
        generation.incrementAndGet()
        job?.cancel()
        job = null
        connection?.close()
        connection = null
        synchronized(goingLock) { brokeAt = System.currentTimeMillis() }
        downAt = null
        stopping = null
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
        android.util.Log.i("Kapelle", "session: the network changed, dialling ${host.name} again")
        connection?.close()
        synchronized(goingLock) { brokeAt = System.currentTimeMillis() }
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
            _state.update { it.copy(link = Link.Connecting(attempt, it.link.gone)) }
            // The host has let its place go by now.
            if (synchronized(goingLock) { going != null && System.currentTimeMillis() - brokeAt > KEPT_FOR_MS }) giveUp()
            val conn = try {
                // Blocks (at most the dial and handshake timeouts); a run let go meanwhile is seen
                // right after.
                Connection.open(host, identity, pairSecret, going = synchronized(goingLock) { going }, run = gen).also {
                    if (!currentCoroutineContext().isActive || !current()) {
                        it.drop()
                        return
                    }
                }
            } catch (e: OutOfStepException) {
                if (!current()) return
                giveUp()
                continue
            } catch (e: RefusedException) {
                if (current()) {
                    // Nobody goes on with what was said: it isn't tried again by itself.
                    giveUp()
                    _state.update { it.copy(link = Link.Refused(e.reason)) }
                }
                return
            } catch (e: WrongKeyException) {
                if (current()) giveUp()
                if (current()) _state.update { it.copy(link = Link.Refused(e.message ?: "Another key answered.")) }
                return
            } catch (e: Exception) {
                if (e is CancellationException) throw e
                if (!current()) return
                val wait = retryWait()
                _state.update { it.copy(link = Link.Retrying(System.currentTimeMillis() + wait, e.message ?: e.javaClass.simpleName, downSince(), stopping)) }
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
            stopping = null
            downAt = null
            if (!conn.resumed) {
                giveUp()
                val kept = synchronized(goingLock) {
                    if (!stopped) {
                        going = conn.talk
                        openThere = null
                    }
                    !stopped
                }
                // Stopped just now: nobody lets go of the conversation but this.
                if (!kept) return conn.drop()
            }
            connection = conn
            _state.update { it.copy(link = Link.Online(conn.welcome.name, conn.welcome.kapelle), goesOn = conn.talk != null, kapelle = conn.welcome.kapelle, allows = conn.welcome.allows) }
            val closed = CompletableDeferred<Throwable?>()
            conn.start(onEvent = ::received, onClosed = { closed.complete(it) })
            // The thread shown is opened again: its rows come anew and
            // replace the ones shown meanwhile.
            // As many rows as were shown, so that what was scrolled back to stays.
            // One that goes on where it was has the thread open, unless another was opened since, or
            // it anew, in a break too long for that to be said.
            val chat = _state.value.chat
            val open = synchronized(goingLock) { openThere }
            if (chat != null && (!conn.resumed || !chat.loaded || open != chat.thread)) queue(opening(chat.thread, maxOf(PAGE_ROWS, rowsOf(chat.items).size)))
            else if (chat == null && conn.resumed && open != null) queue(Commands.closeThread())
            val why = try {
                closed.await()
            } finally {
                conn.close()
                // A newer run may have its own connection by now.
                if (connection === conn) {
                    connection = null
                    synchronized(goingLock) { brokeAt = System.currentTimeMillis() }
                }
            }
            if (conn.over && current()) giveUp()
            if (!current()) return
            if (why is RefusedException) {
                _state.update { it.copy(link = Link.Refused(why.reason)) }
                return
            }
            val wait = retryWait()
            _state.update { it.copy(link = Link.Retrying(System.currentTimeMillis() + wait, why?.message ?: "The connection closed.", downSince(), stopping)) }
            withTimeoutOrNull(wait) { wake.receive() }
        }
    }

    /**
     * How long until the next try: the backoff's, but with the app away and the host gone for
     * [GONE_AFTER_MS] (a laptop asleep for the night) only every [GONE_RETRY_MS], not every 30 s.
     */
    private fun retryWait(): Long {
        val wait = backoff.next()
        val gone = System.currentTimeMillis() - downSince() >= GONE_AFTER_MS
        return if (gone && away()) maxOf(wait, GONE_RETRY_MS) else wait
    }

    /** When the link went down, from now if it just did. */
    private fun downSince(): Long = downAt ?: System.currentTimeMillis().also { downAt = it }

    private fun received(event: Event) {
        _state.update { it.apply(event) }
        when (event) {
            is Event.ItemsRead -> peeking[event.thread]?.complete(event.items)
            is Event.ItemRead -> looking?.takeIf { it.thread == event.thread && (event.items.isEmpty() || event.items[0].id == it.item) }?.got?.complete(event.items)
            is Event.ThreadOpened -> {
                peeking[event.thread]?.complete(event.items)
                // Opening a thread ends the watches of the one before: the shown thread's go on.
                val chat = _state.value.chat
                if (chat?.thread == event.thread) chat.jobOutputs.keys.forEach { queue(Commands.watchJob(chat.thread, it, true)) }
            }
            is Event.Problem -> _notices.tryEmit(Notice.Problem(event.message))
            is Event.SendFailed -> {
                handBack(event)
            }
            is Event.Notify -> onNotify(this, event)
            is Event.Stopping -> stopping = if (event.restart) HostStop.Restarting else HostStop.Stopped
            else -> {}
        }
    }

    val online get() = _state.value.link is Link.Online

    /**
     * Asks the host again what it lets this phone do, which only a welcome says: over a connection
     * of its own, let go at once, since a switch turned there doesn't end the one there is.
     */
    fun askAllows() {
        if (!online) return
        scope.launch(Dispatchers.IO) {
            val welcome = runCatching { Connection.open(host, identity, null, asking = true).run { drop(); welcome } }.getOrNull() ?: return@launch
            _state.update { it.copy(kapelle = welcome.kapelle, allows = welcome.allows) }
        }
    }

    private fun command(json: JsonObject): Boolean {
        if (!_state.value.takes()) return false
        queue(json)
        return true
    }

    fun openThread(thread: String) {
        imagesAsked.clear()
        _state.update { it.copy(chat = ChatState(thread)) }
        command(opening(thread))
    }

    /** Whether the host sends a thread a part at a time (Kapelle 0.8.10 and later). */
    private val inParts get() = hostIsSince("0.8.10")

    private fun hostIsSince(version: String) = _state.value.run { (link as? Link.Online)?.version ?: kapelle }?.let { isSince(it, version) } == true

    /** What opens `thread`: its last `rows` rows where the host can, else all of it. */
    private fun opening(thread: String, rows: Int = PAGE_ROWS) = if (inParts) Commands.openThreadEnd(thread, rows) else Commands.openThread(thread)

    /** Asks for the rows before the ones shown, unless they are all there or already asked for. */
    fun readEarlier() {
        val chat = _state.value.chat ?: return
        val first = chat.items.firstOrNull() ?: return
        if (!chat.loaded || !chat.earlier || chat.readingEarlier || !online) return
        _state.update { state -> state.copy(chat = state.chat?.takeIf { it.thread == chat.thread }?.copy(readingEarlier = true) ?: state.chat) }
        queue(Commands.readItems(chat.thread, first.id, PAGE_ROWS))
    }

    /** Asks for what the host left out of the item `item` of `thread`, whose row was unfolded. */
    fun readItem(thread: String, item: String) {
        command(Commands.readItem(thread, item))
    }

    /** An empty thread in `project`; it is made by its first message. */
    fun newThread(project: String, thread: String = UUID.randomUUID().toString()): String {
        _state.update { it.copy(chat = ChatState(thread, newIn = project, loaded = true)) }
        command(opening(thread))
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
        val attached = attachments.of(chat.thread)
        val images = attached.mapNotNull { it.image }
        val files = attached.mapNotNull { it.file }
        // A new scratch chat is in the profile shown.
        val profile = if (view == null && s.project(project)?.scratch == true) s.shownProfile else null
        if (!command(Commands.send(chat.thread, project, text, choice.model, choice.mode, images, files, profile))) {
            _notices.tryEmit(Notice.Problem("Not connected to ${s.host.name}."))
            return false
        }
        attachments.sent(chat.thread)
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

    private fun act(json: JsonObject) {
        if (!command(json)) _notices.tryEmit(Notice.Problem("Not connected to ${host.name}."))
    }

    fun stopThread(thread: String) = act(Commands.stop(thread))
    fun answerQuestion(thread: String, item: String, answers: Map<String, List<String>>) = act(Commands.answerQuestion(thread, item, answers))
    fun answerApproval(thread: String, item: String, allow: Boolean) = act(Commands.answerApproval(thread, item, allow))

    /** Changes what is done here with the edit `item`, which waits. */
    fun changeEdit(item: String, change: (EditDraft) -> EditDraft) =
        _state.update { it.copy(edits = it.edits + (item to change(it.edits[item] ?: EditDraft()))) }

    /** Opens the editor of the edit `item` of `thread`, asking for its file the first time. */
    fun editEdit(thread: String, item: String) {
        changeEdit(item) { it.copy(editing = true) }
        if (_state.value.edits[item]?.file == null) act(Commands.readProposal(thread, item))
    }

    /** Lets the edit land: the user's version of it, if there is one. Not while that is stuck. */
    fun acceptEdit(thread: String, item: String) {
        val draft = _state.value.edits[item]
        val (typed, file) = draft?.typed to draft?.file
        when {
            draft?.stuck == true -> {}
            typed != null && file != null -> act(Commands.landEdit(thread, item, typed, file.before))
            else -> act(Commands.acceptEdit(thread, item))
        }
    }
    /** Lets the edit land, and those after it; those that wait beside it too, but for one the user is at work on. */
    fun acceptRest(thread: String, item: String) {
        act(Commands.acceptRest(thread, item))
        val state = _state.value
        state.chat?.takeIf { it.thread == thread }?.items?.besides(item, state.edits)?.forEach { act(Commands.acceptEdit(thread, it)) }
    }
    fun rejectEdit(thread: String, item: String) = act(Commands.rejectEdit(thread, item, _state.value.edits[item]?.why?.trim() ?: ""))

    /** Turns the review of `thread`'s edits on or off; a new one's before its first message. */
    fun setReview(thread: String, on: Boolean) {
        if (_state.value.thread(thread) == null) _state.update { it.copy(reviewNew = if (on) it.reviewNew + thread else it.reviewNew - thread) }
        act(Commands.setReviewEdits(thread, on))
    }

    fun giveSecret(thread: String, ask: String, value: String) = act(Commands.giveSecret(thread, ask, value))
    fun refuseSecret(thread: String, ask: String) = act(Commands.refuseSecret(thread, ask))
    fun settle(thread: String) = act(Commands.settle(thread))
    fun unsettle(thread: String) = act(Commands.unsettle(thread))
    fun sendQueuedNow(thread: String, queued: String) = act(Commands.sendQueuedNow(thread, queued))
    fun removeQueued(thread: String, queued: String) = act(Commands.removeQueued(thread, queued))

    fun renameThread(thread: String, title: String) = act(Commands.renameThread(thread, title))
    fun regenerateTitle(thread: String) = act(Commands.regenerateTitle(thread))
    fun deleteThread(thread: String) = act(Commands.deleteThread(thread))
    fun moveThread(thread: String, profile: String) = act(Commands.moveThread(thread, profile))
    fun renameProject(project: String, title: String) = act(Commands.renameProject(project, title))
    fun setProjectColor(project: String, color: Int) = act(Commands.setProjectColor(project, color))
    fun removeProject(project: String) = act(Commands.removeProject(project))
    fun moveProject(project: String, profile: String) = act(Commands.moveProject(project, profile))
    fun stopJob(thread: String, job: String) = act(Commands.stopJob(thread, job))

    /** Shows `profile`'s projects and threads (kept by the app, not the host). */
    fun showProfile(profile: String) = _state.update { it.copy(profile = profile) }

    /** Adds the folder `path` on `machine` (`null`: the host itself) as a project, in the profile shown. */
    fun addProject(path: String, machine: String?) = act(Commands.addProject(path, _state.value.shownProfile, machine))

    /** Lists the folders in `path` (`""`: home) on `machine` (`""`: the host itself), for [HostState.browsing]. */
    fun browse(machine: String, path: String) {
        val request = UUID.randomUUID().toString()
        _state.update { it.copy(browsing = Browsing(request, machine)) }
        act(Commands.listFolders(request, machine, path))
    }

    fun stopBrowsing() = _state.update { it.copy(browsing = null) }

    /** Asks for the file `target` (as the chat wrote it) of `thread`'s, for [HostState.reading]. */
    fun openFile(project: String, thread: String?, target: String) {
        val request = UUID.randomUUID().toString()
        _state.update { it.copy(reading = Reading(request, target)) }
        act(Commands.readFile(request, project, thread, target))
    }

    fun closeFile() = _state.update { it.copy(reading = null) }

    /** Asks once for the image `target` of the open thread's replies, for [ChatState.images]. */
    fun readImage(target: String) {
        val s = _state.value
        val chat = s.chat ?: return
        val project = s.thread(chat.thread)?.project ?: chat.newIn ?: return
        if (target in chat.images || target in imagesAsked) return
        imagesAsked += target
        if (!command(Commands.readImage(project, chat.thread, target))) imagesAsked -= target
    }

    private val imagesAsked = java.util.Collections.synchronizedSet(HashSet<String>())

    /** Asks for the commands the agent `provider` takes in `project`, unless they came already. */
    fun listCommands(project: String, provider: String) {
        if ((project to provider) in _state.value.commands) return
        command(Commands.listCommands(project, provider))
    }

    /** Streams the output of the open thread's job `job` into [ChatState.jobOutputs], or stops. */
    fun watchJob(thread: String, job: String, watch: Boolean) {
        _state.update { s ->
            val chat = s.chat?.takeIf { it.thread == thread } ?: return@update s
            s.copy(chat = chat.copy(jobOutputs = if (watch) chat.jobOutputs + (job to "") else chat.jobOutputs - job))
        }
        act(Commands.watchJob(thread, job, watch))
    }

    /** By thread: a look at its items under way ([peek]). */
    private val peeking = java.util.concurrent.ConcurrentHashMap<String, CompletableDeferred<List<org.kapelle.android.protocol.Item>>>()
    private val peekLock = kotlinx.coroutines.sync.Mutex()

    /**
     * `thread`'s items, for a notification's buttons: the open thread's as they are, another's by
     * opening it for a moment and then opening again the one that was (or none). `null` when they
     * didn't come in `timeout`.
     */
    suspend fun peek(thread: String, timeout: Long = 10_000): List<org.kapelle.android.protocol.Item>? = peekLock.withLock {
        _state.value.chat?.takeIf { it.thread == thread && it.loaded }?.let { return@withLock it.items }
        if (!online) return@withLock null
        val got = CompletableDeferred<List<org.kapelle.android.protocol.Item>>()
        peeking[thread] = got
        // A newer host reads it without opening it, and the shown thread isn't sent again.
        if (inParts) return@withLock try {
            queue(Commands.readItems(thread, null, PEEK_ROWS))
            withTimeoutOrNull(timeout) { got.await() }
        } finally {
            peeking.remove(thread)
        }
        try {
            queue(Commands.openThread(thread))
            withTimeoutOrNull(timeout) { got.await() }
        } finally {
            peeking.remove(thread)
            val shown = _state.value.chat?.thread
            if (shown != thread) queue(if (shown != null) Commands.openThread(shown) else Commands.closeThread())
        }
    }

    private class Looking(val thread: String, val item: String, val got: CompletableDeferred<List<org.kapelle.android.protocol.Item>> = CompletableDeferred())

    /** The look at an item under way ([look]). */
    @Volatile private var looking: Looking? = null
    private val lookLock = kotlinx.coroutines.sync.Mutex()

    /** The item `item` of `thread`, whole; none when it is gone, `null` when it didn't come in `timeout`. */
    suspend fun look(thread: String, item: String, timeout: Long = 10_000): List<org.kapelle.android.protocol.Item>? = lookLock.withLock {
        val here = _state.value.chat?.takeIf { it.thread == thread }?.items?.firstOrNull { it.id == item }
        // What the open thread has of a call may be only its title.
        if (here != null && (here.body as? ItemBody.ToolCall)?.more != true) return@withLock listOf(here)
        // An older host leaves nothing out of a thread's last items.
        if (!hostIsSince("0.11.7")) return@withLock peek(thread, timeout)?.filter { it.id == item }
        if (!online) return@withLock null
        val asked = Looking(thread, item).also { looking = it }
        try {
            queue(Commands.readItem(thread, item))
            // Those under it come with it.
            withTimeoutOrNull(timeout) { asked.got.await() }?.take(1)
        } finally {
            looking = null
        }
    }

    /** Waits until the host is connected and its sidebar has come; false after `timeout`. */
    suspend fun ready(timeout: Long = 20_000): Boolean {
        // A wake while online would be left queued, and the next drop retried at once.
        if (!online) reconnectNow()
        return withTimeoutOrNull(timeout) { state.first { it.link is Link.Online && it.synced } } != null
    }

    /** Sends `text` in `thread`, which is there, with its own model and mode: a notification's reply. */
    fun sendTo(thread: String, text: String): Boolean {
        val view = _state.value.thread(thread) ?: return false
        return command(Commands.send(thread, view.project, text, view.model, view.permissionMode))
    }
}

/** How many rows of a thread come at a time: a long thread's 30 MB took seconds to come whole. */
const val PAGE_ROWS = 150

/** The commands that only ask to be shown something: one that didn't arrive is no loss to tell of. */
private val LOOKS = setOf("openThread", "openThreadEnd", "closeThread", "readItems", "readItem", "readFile", "readImage", "readProposal", "listFolders", "listCommands", "watchJob")

/** How many of a thread's last rows a notification looks through for what it waits on. */
const val PEEK_ROWS = 40
