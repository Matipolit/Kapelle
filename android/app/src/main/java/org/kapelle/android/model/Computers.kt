package org.kapelle.android.model

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import org.kapelle.wearlink.ActionKind
import org.kapelle.wearlink.WatchAction

/** A thread by whose it is: two computers may have one of the same id, or of the same title. */
data class ThreadRef(val host: String, val thread: String)

/** How long after the app went away, or its link was last used, a computer is let go. */
const val IDLE_MS = 5 * 60_000L
/** How long a working thread's computer that went down is waited for while the app is away. */
const val KEEP_WHILE_DOWN_MS = 10 * 60_000L
/** How long a notification's button waits for the host: a broadcast may take about 10 s. */
const val ACTION_WAIT_MS = 8_000L

/**
 * The paired computers' sessions, one each and all live at once: none waits for another, and what
 * is done to a thread goes to the session of the computer it is on, by its key. Used on one
 * thread (the app's main one).
 */
class Computers(
    private val scope: CoroutineScope,
    /** Milliseconds, counted on while the phone sleeps. */
    private val clock: () -> Long,
    /** Whether the links are kept while the app is away ([AppSettings.stayConnected]). */
    private val stay: () -> Boolean,
    private val idleMs: Long = IDLE_MS,
    /** The session with a host; the secret of a pairing link when it is being paired. */
    private val make: (Host, String?) -> HostSession,
) {
    private class Held(val session: HostSession) {
        /** When the app went away, or the link was last used since. */
        var usedAt = 0L
        /** Lets the link go once it wasn't used for a while. */
        var idle: Job? = null
    }

    private val held = LinkedHashMap<String, Held>()
    private val _sessions = MutableStateFlow<List<HostSession>>(emptyList())
    val sessions: StateFlow<List<HostSession>> = _sessions.asStateFlow()

    /** Whether the app is shown. */
    var foreground = false
        private set

    /** The computers as their lists show them, in the order they were paired in. */
    @OptIn(ExperimentalCoroutinesApi::class)
    val listed: Flow<List<HostState>> = sessions.flatMapLatest { all ->
        if (all.isEmpty()) flowOf(emptyList())
        else combine(all.map { s -> s.state.map { it.listed }.distinctUntilChanged() }) { it.toList() }
    }

    fun session(host: String): HostSession? = held[host]?.session

    /** A session with `host`, in the place of the one there was; connecting at once if `connect`. */
    fun open(host: Host, secret: String? = null, connect: Boolean = true): HostSession {
        held[host.key]?.let(::end)
        val session = make(host, secret)
        held[host.key] = Held(session)
        _sessions.value = held.values.map { it.session }
        if (connect) session.start()
        return session
    }

    /** Lets the computer with key `host` go for good. */
    fun remove(host: String) {
        held.remove(host)?.let(::end)
        _sessions.value = held.values.map { it.session }
    }

    private fun end(one: Held) {
        one.idle?.cancel()
        one.session.stop()
    }

    /** `at` is the thread the user looks at (null: none): no other stays open on any computer. */
    fun looksAt(at: ThreadRef?) {
        for ((key, one) in held) if (key != at?.host) one.session.closeThread()
    }

    /** The phone's network changed: every link belonged to the last one. */
    fun networkChanged() = held.values.forEach { it.session.networkChanged() }

    /** The app is shown: every computer that isn't connected is tried now, but for one that refused. */
    fun wentForeground() {
        foreground = true
        for (one in held.values) {
            one.idle?.cancel()
            val link = one.session.state.value.link
            if (link is Link.Idle || link is Link.Retrying) one.session.reconnectNow()
        }
    }

    /**
     * The app went away. Unless the links are kept, each is dropped after a while, once nothing
     * works on its computer; it comes back with the app.
     */
    fun wentBackground() {
        foreground = false
        for (one in held.values) {
            one.usedAt = clock()
            letGoLater(one)
        }
    }

    /** The link to `host` was used while the app is away: it is let go [idleMs] after the last use. */
    private fun usedAway(host: String) {
        val one = held[host]?.takeIf { !foreground } ?: return
        one.usedAt = clock()
        if (one.idle?.isActive != true) letGoLater(one)
    }

    /**
     * Work going on is waited for, not judged once; and a computer gone for long counts as working
     * no more (its last sidebar's "working" is stale), so it isn't tried for ever in the background.
     */
    private fun letGoLater(one: Held) {
        one.idle?.cancel()
        // Staying connected, the app keeps its links while away; they are let go only when asked.
        if (stay()) return
        one.idle = scope.launch {
            while (true) {
                // Each use meanwhile puts it off.
                val left = one.usedAt + idleMs - clock()
                if (left > 0) {
                    delay(left)
                    continue
                }
                one.session.state.first { !it.anyWorking || goneTooLong(it.link) }
                if (one.usedAt + idleMs > clock()) continue
                if (one.session.running) one.session.pause()
                return@launch
            }
        }
    }

    /**
     * Does what was tapped on a notification or the watch, on the computer it was shown for and no
     * other, connecting to it first if need be. Null once done, else why it couldn't be.
     */
    suspend fun act(action: WatchAction, waitMs: Long = ACTION_WAIT_MS): String? {
        val session = session(action.host) ?: return "That computer isn't in the phone app any more."
        val name = session.host.name
        try {
            if (!session.ready(waitMs)) return "$name couldn't be reached. Open the thread to try again."
            val (thread, item, text) = Triple(action.thread, action.item, action.text)
            val question = action.question
            val done = when (action.kind) {
                ActionKind.Allow, ActionKind.Deny -> item != null && true.also { session.answerApproval(thread, item, action.kind == ActionKind.Allow) }
                ActionKind.Answer -> item != null && question != null && !text.isNullOrEmpty() && true.also {
                    // One of its options as it is named, else the user's own words.
                    val chosen = action.options.firstOrNull { it.equals(text, ignoreCase = true) } ?: text
                    session.answerQuestion(thread, item, mapOf(question to listOf(chosen)))
                }
                ActionKind.Reply -> !text.isNullOrEmpty() && session.sendTo(thread, text)
                ActionKind.Stop -> true.also { session.stopThread(thread) }
            }
            session.flush()
            return if (done) null else "That can't be done from here. Open the thread to see it."
        } finally {
            // Connected for this alone: let go after a while, as when the app goes away.
            usedAway(action.host)
        }
    }

    /** `read` through the session with `host`, connected first if need be; or `failed` with why not. */
    suspend fun <T> reading(host: String, failed: (String) -> T, read: suspend (HostSession) -> T): T {
        val session = session(host) ?: return failed("That computer isn't in the phone app any more.")
        return try {
            if (session.ready(ACTION_WAIT_MS)) read(session) else failed("${session.host.name} couldn't be reached.")
        } finally {
            usedAway(host)
        }
    }

    companion object {
        /** It has been unreachable for longer than a working thread is waited for. */
        fun goneTooLong(link: Link, now: Long = System.currentTimeMillis()) = link.gone?.let { now - it.since >= KEEP_WHILE_DOWN_MS } == true

        /**
         * Whether the link to a computer in `state` is to be kept while the app is away, which takes
         * the keeping service, since Android cuts a background app's network within seconds. With
         * `stay`, as long as the session tries (a host gone for long is tried slowly); without it,
         * only while a thread works there, and not for a host gone for long.
         */
        fun keeps(state: HostState, stay: Boolean, now: Long = System.currentTimeMillis()): Boolean {
            val alive = when (val link = state.link) {
                is Link.Online -> true
                is Link.Connecting, is Link.Retrying -> stay || !goneTooLong(link, now)
                is Link.Refused, Link.Idle -> false
            }
            return alive && (stay || state.anyWorking)
        }
    }
}
