package org.kapelle.android

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostSession
import org.kapelle.android.transport.AppKey
import org.kapelle.android.transport.Identity

class AsksTest {
    private fun session(scope: kotlinx.coroutines.CoroutineScope, key: String = "ab") =
        HostSession(Host("laptop", key.repeat(32)), Identity(AppKey.generate(), "phone", "test"), null, scope)

    @Test
    fun a_thread_is_looked_at_once_while_it_waits() = runBlocking {
        val asks = Asks(this)
        val s = session(this)
        // The open thread's rows are there without asking the host, and ask nothing answerable.
        val thread = s.newThread("p")
        assertNull(asks.of(s, thread))
        assertTrue(asks.looked(s, thread))
        // Not open any more, and offline: looking again would find nothing, but it isn't looked at again.
        s.closeThread()
        assertNull(asks.of(s, thread))
        assertTrue(asks.looked(s, thread))
        // Waiting anew, it is; rows that don't come aren't kept, so it's tried again later.
        asks.forget(s, thread)
        assertFalse(asks.looked(s, thread))
        assertNull(asks.of(s, thread))
        assertFalse(asks.looked(s, thread))
    }

    @Test
    fun what_stops_waiting_or_another_session_is_forgotten() = runBlocking {
        val asks = Asks(this)
        val s = session(this)
        val a = s.newThread("p")
        asks.of(s, a)
        val b = s.newThread("p")
        asks.of(s, b)
        asks.keep(s, setOf(b))
        assertEquals(listOf(false, true), listOf(asks.looked(s, a), asks.looked(s, b)))
        val other = session(this)
        asks.keep(other, setOf(b))
        assertFalse(asks.looked(s, b))
        assertFalse(asks.looked(other, b))
    }

    @Test
    fun two_computers_threads_of_one_id_are_looked_at_each_for_itself() = runBlocking {
        val asks = Asks(this)
        val laptop = session(this)
        val pc = session(this, "cd")
        val thread = laptop.newThread("p")
        pc.newThread("p", thread)
        asks.of(laptop, thread)
        assertEquals(listOf(true, false), listOf(laptop, pc).map { asks.looked(it, thread) })
        asks.of(pc, thread)
        // Neither's waits, nor their ends, are the other's.
        asks.keep(pc, emptySet())
        assertEquals(listOf(true, false), listOf(laptop, pc).map { asks.looked(it, thread) })
        asks.of(pc, thread)
        asks.forget(laptop, thread)
        assertEquals(listOf(false, true), listOf(laptop, pc).map { asks.looked(it, thread) })
    }
}
