package org.kapelle.android

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.long
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.kapelle.android.model.Backoff
import org.kapelle.android.model.ChatState
import org.kapelle.android.model.Drafts
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostSession
import org.kapelle.android.model.HostState
import org.kapelle.android.model.Link
import org.kapelle.android.model.ThreadRef
import org.kapelle.android.model.apply
import org.kapelle.android.noise.HandshakeState
import org.kapelle.android.noise.KeyPair
import org.kapelle.android.noise.toHex
import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.ItemBody
import org.kapelle.android.protocol.KwireException
import org.kapelle.android.protocol.wireJson
import org.kapelle.android.transport.Dialer
import org.kapelle.android.transport.IDLE_MS
import org.kapelle.android.transport.Identity
import org.kapelle.android.transport.Line
import org.kapelle.android.transport.PATIENCE_MS
import org.kapelle.android.transport.SecureStream
import org.kapelle.android.transport.Steady
import org.kapelle.android.transport.TcpDialer
import org.kapelle.android.transport.readFrame
import org.kapelle.android.transport.writeFrame
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

private fun json(text: String) = wireJson.parseToJsonElement(text).jsonObject

/** A host that speaks kwire2 and keeps one conversation; `swallow`: what comes is lost. */
private class SteadyHost {
    private val static = KeyPair.generate()
    private val server = ServerSocket(0)
    val host = Host("laptop", static.public.toHex(), listOf("127.0.0.1:${server.localPort}"))
    val commands = LinkedBlockingQueue<JsonObject>()
    val hellos = LinkedBlockingQueue<JsonObject>()
    @Volatile var kept: Steady? = null
    @Volatile var swallow = false
    @Volatile var refuse: String? = null
    @Volatile private var stream: SecureStream? = null
    @Volatile private var socket: Socket? = null
    private var tokens = 0

    init {
        thread(isDaemon = true) {
            while (true) {
                val socket = try { server.accept() } catch (_: Exception) { break }
                thread(isDaemon = true) { runCatching { serve(socket) } }
            }
        }
    }

    private fun serve(socket: Socket) {
        val (input, output) = socket.getInputStream() to socket.getOutputStream()
        val hs = HandshakeState(false, static, "kapelle-remote-1".toByteArray())
        hs.readMessage(input.readFrame())
        output.writeFrame(hs.writeMessage(ByteArray(0)))
        hs.readMessage(input.readFrame())
        val stream = SecureStream(input, output, hs.finish())
        val hello = json(String(stream.receive()))["hello"]!!.jsonObject
        refuse?.let { return stream.send("""{"refused":{"reason":"$it"}}""".toByteArray()) }
        val resume = hello["resume"]?.jsonObject
        val steady = kept?.takeIf { resume?.get("session")?.jsonPrimitive?.content == it.session && it.resume(resume["have"]!!.jsonPrimitive.long) }
        val now = steady ?: Steady("s${tokens++}")
        val resumed = if (steady != null) ",\"resumed\":${steady.have}" else ""
        stream.send("""{"welcome":{"protocol":1,"name":"laptop","kapelle":"0.11.4","key":"${static.public.toHex()}","codec":"kwire2","session":"${now.session}"$resumed}}""".toByteArray())
        this.stream = stream
        this.socket = socket
        kept = now
        if (steady == null) say("""{"type":"sidebar","projects":[{"id":"p1","title":"garden"}],"threads":[{"id":"t1","project":"p1","title":"Beds","model":{"provider":"claude","model":"opus"},"permissionMode":"ask","state":"active"}]}""")
        else flush()
        hellos.put(hello)
        while (true) {
            val piece = stream.receivePiece()
            if (swallow) continue
            val taken = synchronized(now) { now.take(piece) }
            taken.messages.forEach { commands.put(it["command"]!!.jsonObject) }
            if (taken.ping || now.untold > 0) flush(if (taken.ping) 4 else 0)
        }
    }

    private fun flush(marks: Int = 0) = synchronized(kept!!) { stream!!.sendPiece(kept!!.record(marks)) }

    fun say(event: String) {
        kept!!.put(JsonObject(mapOf("event" to json(event))))
        flush()
    }

    fun cut() = socket?.close()

    fun next(): JsonObject = commands.poll(5, TimeUnit.SECONDS) ?: throw AssertionError("No command came.")
    fun hello(): JsonObject = hellos.poll(5, TimeUnit.SECONDS) ?: throw AssertionError("The app didn't come.")
}

class SteadyTest {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    @After
    fun tearDown() = scope.cancel()

    private fun command(n: Int) = json("""{"command":{"type":"stop","thread":"6f1c0f3e-0000-4000-8000-000000000001","n":$n}}""")

    /** As the host's `a_cut_anywhere_loses_nothing_and_says_nothing_twice`. */
    @Test
    fun a_cut_anywhere_loses_nothing_and_says_nothing_twice() {
        val long = json("""{"command":{"type":"send","text":"${(0 until 30_000).joinToString("") { ('!' + (it * 7919 % 89)).let { c -> if (c == '"' || c == '\\') "a" else "$c" } }}"}}""")
        for (cut in 1..12) {
            val (a, b) = Steady("x") to Steady("x")
            val says = listOf((0 until 9).map(::command) + long + command(10), (20 until 40).map(::command))
            val got = listOf(ArrayList<JsonObject>(), ArrayList())
            val next = intArrayOf(0, 0)
            var connections = 0
            while (got[0].size < says[0].size || got[1].size < says[1].size) {
                assertTrue("it gets nowhere, cut after $cut", ++connections < 500)
                repeat(cut) {
                    for ((side, steady) in listOf(a, b).withIndex()) if (steady.unsent == 0 && next[side] < says[side].size) steady.put(says[side][next[side]++])
                    val (down, up) = a.record(0) to b.record(0)
                    got[0] += b.take(down).messages
                    got[1] += a.take(up).messages
                }
                // On their way, and lost.
                a.record(0)
                b.record(0)
                val (aHas, bHas) = a.have to b.have
                assertTrue(a.resume(bHas) && b.resume(aHas))
            }
            assertEquals("cut after $cut", says, got)
        }
    }

    @Test
    fun what_is_out_of_step_is_refused() {
        fun refused(vararg record: Int) = try {
            Steady("x").take(ByteArray(record.size) { record[it].toByte() })
            throw AssertionError("taken: ${record.toList()}")
        } catch (_: KwireException) {
        }
        refused()
        refused(16)
        refused(1, 1)
        refused(0, 3, 0xff, 0xff, 0xff)
        val steady = Steady("x")
        steady.put(command(1))
        assertFalse(steady.resume(10_000))
        assertEquals(1, steady.unconfirmed().size)
    }

    @Test
    fun a_line_pings_confirms_and_gives_up_in_time() {
        val steady = Steady("x")
        val line = Line(steady, 0)
        // A new connection is tried at once.
        assertEquals(2, line.next(0)!![0].toInt())
        assertNull(line.next(1))
        // Bytes that come, of whatever, are a sign of life; the pong ends the wait.
        line.heard = 20_000
        assertFalse(line.dead(PATIENCE_MS + 1))
        line.take(byteArrayOf(4), 21_000)
        line.heard = 21_000
        assertFalse(line.dead(21_000 + PATIENCE_MS + 1))
        // Quiet: pinged, and with no answer given up.
        assertNull(line.next(21_000 + IDLE_MS - 1))
        assertEquals(21_000 + IDLE_MS, line.lookAt())
        assertNotNull(line.next(21_000 + IDLE_MS))
        assertTrue(line.dead(21_000 + IDLE_MS + PATIENCE_MS))
        // What came is confirmed a second later, by itself.
        val other = Steady("x").apply { put(command(1)) }
        val fresh = Line(Steady("x"), 0).also { it.next(0) }
        fresh.take(other.record(0), 100)
        assertNull(fresh.next(1_000))
        val confirm = fresh.next(1_100)!!
        assertEquals(1, confirm[0].toInt())
        other.take(confirm)
        assertEquals(emptyList<JsonObject>(), other.unconfirmed())
    }

    private fun <T : Any> waitFor(session: HostSession, what: String, test: (HostState) -> T?): T = runBlocking {
        try {
            withTimeout(8_000) { session.state.first { test(it) != null }.let { test(it)!! } }
        } catch (e: Exception) {
            throw AssertionError("Waited for $what; the link is ${session.state.value.link}", e)
        }
    }

    private val back = LinkedBlockingQueue<String>()

    private fun session(host: SteadyHost): HostSession {
        val session = HostSession(host.host, Identity(KeyPair.generate(), "Pixel", "test"), null, scope, onHandedBack = { _, _, text -> back.put(text) }, backoff = Backoff(50, 200))
        session.start()
        waitFor(session, "the sidebar") { it.takeIf { s -> s.synced } }
        return session
    }

    /** The app came again: what it said, once it takes itself for connected. */
    private fun again(session: HostSession, host: SteadyHost): JsonObject {
        val hello = host.hello()
        waitFor(session, "the link") { it.link as? Link.Online }
        return hello
    }

    @Test
    fun a_connection_that_broke_goes_on_where_it_was() {
        val host = SteadyHost()
        val session = session(host)
        assertEquals("true", host.hello()["lean"]!!.jsonPrimitive.content)
        session.openThread("t1")
        assertEquals("openThreadEnd", host.next()["type"]!!.jsonPrimitive.content)
        host.say("""{"type":"threadOpened","thread":"t1","items":[{"id":"a","thread":"t1","body":{"kind":"assistantMessage","text":"one","streaming":true}}]}""")
        waitFor(session, "the thread") { it.chat?.takeIf { chat -> chat.loaded } }
        // The host's connection dies with a command on its way, and says more meanwhile.
        host.swallow = true
        session.stopThread("t1")
        Thread.sleep(200)
        host.cut()
        host.swallow = false
        assertNotNull(again(session, host)["resume"])
        host.say("""{"type":"textAppended","thread":"t1","item":"a","delta":" two"}""")
        waitFor(session, "the text") { s -> (s.chat?.items?.single()?.body as? ItemBody.AssistantMessage)?.takeIf { it.text == "one two" } }
        // Done once, and the thread isn't opened again.
        assertEquals("stop", host.next()["type"]!!.jsonPrimitive.content)
        assertNull(host.commands.poll(500, TimeUnit.MILLISECONDS))
        session.stop()
    }

    @Test
    fun a_message_that_may_not_have_arrived_is_handed_back() {
        val host = SteadyHost()
        val session = session(host)
        host.hello()
        host.swallow = true
        assertTrue(session.sendTo("t1", "lost?"))
        Thread.sleep(200)
        // The host was restarted: it knows of no conversation.
        host.kept = null
        host.cut()
        host.swallow = false
        assertEquals("lost?", back.poll(8, TimeUnit.SECONDS))
        assertNull(host.commands.poll(500, TimeUnit.MILLISECONDS))
        session.stop()
    }

    @Test
    fun another_thread_opened_meanwhile_is_the_one_open_after() {
        val host = SteadyHost()
        val session = session(host)
        host.hello()
        session.openThread("t1")
        host.next()
        session.pause()
        session.openThread("t2")
        session.reconnectNow()
        again(session, host)
        assertEquals("t2", host.next()["thread"]!!.jsonPrimitive.content)
        session.pause()
        session.closeThread()
        session.reconnectNow()
        again(session, host)
        assertEquals(json("""{"type":"closeThread"}"""), host.next())
        session.stop()
    }

    @Test
    fun a_thread_left_and_opened_again_while_away_is_asked_for() {
        val host = SteadyHost()
        val session = session(host)
        host.hello()
        session.openThread("t1")
        host.next()
        host.say("""{"type":"threadOpened","thread":"t1","items":[]}""")
        waitFor(session, "the thread") { it.chat?.takeIf { chat -> chat.loaded } }
        // Paused, nothing is taken: the host has it open still, and the app shows it empty.
        session.pause()
        session.closeThread()
        session.openThread("t1")
        session.reconnectNow()
        again(session, host)
        assertEquals("openThreadEnd", host.next()["type"]!!.jsonPrimitive.content)
        session.stop()
    }

    @Test
    fun what_was_said_in_a_break_comes_back_when_the_host_then_refuses() {
        val host = SteadyHost()
        val session = session(host)
        host.hello()
        host.swallow = true
        assertTrue(session.sendTo("t1", "one"))
        assertTrue(session.sendTo("t1", "two"))
        host.refuse = "Not any more."
        host.cut()
        assertEquals(listOf("one", "two"), List(2) { back.poll(8, TimeUnit.SECONDS) })
        waitFor(session, "the refusal") { it.link as? Link.Refused }
        // Both are in the composer, before what was typed since.
        val drafts = Drafts()
        val at = ThreadRef("k", "t1")
        drafts[at] = "typed since"
        drafts.handBack(at, "one")
        assertEquals("one\ntyped since", drafts[at])
        session.stop()
    }

    /** A dial that was overtaken by another says no hello: the host would give it the conversation. */
    @Test
    fun a_dial_overtaken_leaves_the_conversation_alone() {
        val host = SteadyHost()
        val held = LinkedBlockingQueue<Unit>()
        val dials = java.util.concurrent.atomic.AtomicInteger()
        // The second dial hangs until the third has come through.
        val dialer = Dialer { to -> if (dials.incrementAndGet() == 2) held.poll(10, TimeUnit.SECONDS); TcpDialer.dial(to) }
        val session = HostSession(host.host, Identity(KeyPair.generate(), "Pixel", "test"), null, scope, dialer = dialer, backoff = Backoff(50, 200))
        session.start()
        waitFor(session, "the sidebar") { it.takeIf { s -> s.synced } }
        host.hello()
        session.networkChanged()
        while (dials.get() < 2) Thread.sleep(10)
        session.networkChanged()
        assertEquals("1", host.hello()["resume"]!!.jsonObject["turn"]!!.jsonPrimitive.content)
        held.put(Unit)
        assertNull("it says hello", host.hellos.poll(1, TimeUnit.SECONDS))
        assertTrue(session.online)
        session.stopThread("t1")
        assertEquals("stop", host.next()["type"]!!.jsonPrimitive.content)
        session.stop()
    }

    @Test
    fun a_network_change_takes_the_conversation_along() {
        val host = SteadyHost()
        val session = session(host)
        host.hello()
        repeat(5) {
            session.networkChanged()
            session.networkChanged()
        }
        waitFor(session, "the link") { it.link as? Link.Online }
        session.stopThread("t1")
        assertEquals("stop", host.next()["type"]!!.jsonPrimitive.content)
        host.say("""{"type":"notify","thread":"t1","kind":"finished","title":"x","body":"y"}""")
        assertEquals("s0", host.kept!!.session)
        session.stop()
    }

    @Test
    fun an_unfolded_row_gets_what_was_left_out() {
        val t = "6f1c0f3e-0000-4000-8000-000000000001"
        fun tool(id: String, parent: String? = null, more: Boolean = false, output: String = "") = Item(id, t, parent, 0, ItemBody.ToolCall(title = id, output = output, more = more))
        val ask = Item("ask", t, "sub", 0, ItemBody.Approval(state = "pending"))
        val state = HostState(host = Host("h", "k", emptyList(), null), chat = ChatState(t, loaded = true, items = listOf(tool("sub", more = true), ask, tool("last", more = true))))
        val read = state.apply(Event.ItemRead(t, listOf(tool("sub", output = "done"), tool("step", "sub", more = true), ask.copy(parent = "sub")))).chat!!.items
        assertEquals(listOf("sub", "step", "ask", "last"), read.map { it.id })
        assertEquals("done", (read[0].body as ItemBody.ToolCall).output)
        assertFalse((read[0].body as ItemBody.ToolCall).more)
        // Of an item let go meanwhile, or of none, nothing.
        assertEquals(state, state.apply(Event.ItemRead(t, listOf(tool("gone"), tool("under", "gone")))))
        assertEquals(state, state.apply(Event.ItemRead(t, emptyList())))
        assertEquals(JsonPrimitive(true), json("""{"more":true}""")["more"])
        val event = wireJson.decodeFromString(Event.serializer(), """{"type":"itemAdded","item":{"id":"a","thread":"$t","body":{"kind":"toolCall","tool":"command","title":"ls","status":"done","more":true}}}""")
        assertTrue(((event as Event.ItemAdded).item.body as ItemBody.ToolCall).more)
    }
}
