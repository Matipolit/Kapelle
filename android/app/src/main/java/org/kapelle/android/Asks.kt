package org.kapelle.android

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.async
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.kapelle.android.model.HostSession

/**
 * What the open session's waiting threads ask, each learnt by one look at its last rows
 * ([HostSession.peek]) that the notification and the watch share. A thread is looked at once each
 * time it starts waiting: one whose request can't be answered from here (a secret, several
 * questions, one further back than the rows looked at) isn't looked at again on every change.
 * Only a look whose rows didn't come is tried again. Used on the main thread only.
 */
class Asks(private val scope: CoroutineScope) {
    /** A look's end: what the rows ask, if anything a notification can answer. */
    private class Looked(val ask: Ask?)

    private var session: HostSession? = null
    /** By thread: its look, done or under way; null at its end when the rows didn't come. */
    private val looks = HashMap<String, Deferred<Looked?>>()
    private val _known = MutableStateFlow<Map<String, Ask>>(emptyMap())
    /** The requests learnt, by thread. */
    val known: StateFlow<Map<String, Ask>> = _known.asStateFlow()

    /** What `thread` of `session` asks: looked at unless it was already, or is being. */
    suspend fun of(session: HostSession, thread: String): Ask? {
        follow(session)
        val look = looks.getOrPut(thread) { scope.async { session.peek(thread)?.let { Looked(pendingAsk(it)) } } }
        val looked = look.await()
        // Forgotten meanwhile: what it found belongs to a wait that is over.
        if (looks[thread] !== look) return looked?.ask
        if (looked == null) looks.remove(thread)
        else looked.ask?.let { ask -> if (_known.value[thread] != ask) _known.value += thread to ask }
        return looked?.ask
    }

    /** Whether `thread` of `session` was looked at during its wait, or is being. */
    fun looked(session: HostSession, thread: String) = session === this.session && thread in looks

    /** `thread` of `session` waits anew: what it asked before is no more. */
    fun forget(session: HostSession, thread: String) {
        follow(session)
        looks.remove(thread)
        if (thread in _known.value) _known.value -= thread
    }

    /** Forgets the threads of `session` that don't wait any more. */
    fun keep(session: HostSession, waiting: Set<String>) {
        follow(session)
        looks.keys.retainAll(waiting)
        if (_known.value.keys.any { it !in waiting }) _known.value = _known.value.filterKeys { it in waiting }
    }

    /** Another session: the last one's looks are let go. */
    private fun follow(session: HostSession) {
        if (session === this.session) return
        this.session = session
        looks.clear()
        _known.value = emptyMap()
    }
}
