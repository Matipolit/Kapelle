package org.kapelle.android

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.kapelle.android.model.HostSession
import org.kapelle.android.model.ThreadRef

/**
 * What the computers' waiting threads ask, each learnt by one look at its last rows
 * ([HostSession.peek]) that the notification and the watch share. A thread is looked at once each
 * time it starts waiting: one whose request can't be answered from here (a secret, several
 * questions, one further back than the rows looked at) isn't looked at again on every change.
 * Only a look whose rows didn't come is tried again. Used on the main thread only.
 */
class Asks(private val scope: CoroutineScope) {
    /** A look's end: what the rows ask, if anything a notification can answer. */
    private class Looked(val ask: Ask?)

    /** By computer: the session its looks went through. */
    private val sessions = HashMap<String, HostSession>()
    /** By thread: its look, done or under way; null at its end when the rows didn't come. */
    private val looks = HashMap<ThreadRef, Deferred<Looked?>>()
    private val _known = MutableStateFlow<Map<ThreadRef, Ask>>(emptyMap())
    /** The requests learnt, by thread. */
    val known: StateFlow<Map<ThreadRef, Ask>> = _known.asStateFlow()

    private fun at(session: HostSession, thread: String) = ThreadRef(session.host.key, thread)

    /** What `thread` of `session` asks: looked at unless it was already, or is being. */
    suspend fun of(session: HostSession, thread: String): Ask? {
        follow(session)
        val at = at(session, thread)
        val look = looks.getOrPut(at) { scope.async { session.peek(thread)?.let { Looked(pendingAsk(it)) } } }
        val looked = look.await()
        // Forgotten meanwhile: what it found belongs to a wait that is over.
        if (looks[at] !== look) return looked?.ask
        if (looked == null) looks.remove(at)
        else looked.ask?.let { ask -> if (_known.value[at] != ask) _known.value += at to ask }
        return looked?.ask
    }

    /** Whether `thread` of `session` was looked at during its wait, or is being. */
    fun looked(session: HostSession, thread: String) = at(session, thread).let { sessions[it.host] === session && it in looks }

    /** `thread` of `session` waits anew: what it asked before is no more. */
    fun forget(session: HostSession, thread: String) {
        follow(session)
        drop { it == at(session, thread) }
    }

    /** Forgets the threads of `session` that don't wait any more. */
    fun keep(session: HostSession, waiting: Set<String>) {
        follow(session)
        drop { it.host == session.host.key && it.thread !in waiting }
    }

    /** Another session with its computer: the last one's looks are let go. */
    private fun follow(session: HostSession) {
        if (sessions.put(session.host.key, session) !== session) drop { it.host == session.host.key }
    }

    private fun drop(which: (ThreadRef) -> Boolean) {
        looks.keys.removeAll(which)
        if (_known.value.keys.any(which)) _known.value = _known.value.filterKeys { !which(it) }
    }
}
