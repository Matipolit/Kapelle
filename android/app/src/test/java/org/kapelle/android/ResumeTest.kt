package org.kapelle.android

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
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
import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.ItemBody
import org.kapelle.android.protocol.eventOf
import org.kapelle.android.protocol.wireJson
import org.kapelle.android.transport.AppKey
import org.kapelle.android.transport.Identity
import org.kapelle.android.transport.TestHost
import java.util.UUID
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit

private fun json(text: String) = wireJson.parseToJsonElement(text).jsonObject

/** A host that speaks kwire2 and keeps one conversation. */
private class SteadyHost {
    private val key = AppKey.generate()
    private val name = UUID.randomUUID().toString()
    private var begun = 0
    /** The conversation it knows of. */
    @Volatile var kept: String? = null
    @Volatile var refuse: String? = null
    @Volatile private var client: TestHost.Client? = null
    val commands = LinkedBlockingQueue<JsonObject>()
    val hellos = LinkedBlockingQueue<JsonObject>()
    private val server = TestHost(key, serve = ::serve)
    val host = Host("laptop", key.public, listOf("127.0.0.1:${server.port}"))

    private fun serve(client: TestHost.Client) {
        val hello = json(client.receive() ?: return)["hello"]!!.jsonObject
        refuse?.let { return client.send("""{"refused":{"reason":"$it"}}""") }
        val resumed = kept != null && hello["resume"]?.jsonObject?.get("session")?.jsonPrimitive?.content == kept
        val session = if (resumed) kept!! else "$name-${begun++}"
        kept = session
        client.send("""{"welcome":{"protocol":1,"name":"laptop","kapelle":"0.11.4","key":"${key.public}","codec":"kwire2","session":"$session"${if (resumed) ",\"resumed\":0" else ""}}}""")
        this.client = client
        if (!resumed) say("""{"type":"sidebar","projects":[{"id":"p1","title":"garden"}],"threads":[{"id":"t1","project":"p1","title":"Beds","model":{"provider":"claude","model":"opus"},"permissionMode":"ask","state":"active"}]}""")
        hellos.put(hello)
        while (true) commands.put(json(client.receive() ?: break)["command"]!!.jsonObject)
    }

    fun say(event: String) = client!!.send("""{"event":$event}""")
    /** What comes over the connection there is from now on is lost. */
    fun swallow() = client!!.send("""{"swallow":true}""")
    fun cut() = client!!.close()
    fun stop() = server.stop()

    fun next(): JsonObject = commands.poll(5, TimeUnit.SECONDS) ?: throw AssertionError("No command came.")
    fun hello(): JsonObject = hellos.poll(5, TimeUnit.SECONDS) ?: throw AssertionError("The app didn't come.")
}

/** A connection that breaks, and the next that goes on where it was. */
class ResumeTest {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val host = SteadyHost()
    private val back = LinkedBlockingQueue<String>()

    @After
    fun tearDown() {
        scope.cancel()
        host.stop()
    }

    private fun <T : Any> waitFor(session: HostSession, what: String, test: (HostState) -> T?): T = runBlocking {
        try {
            withTimeout(8_000) { session.state.first { test(it) != null }.let { test(it)!! } }
        } catch (e: Exception) {
            throw AssertionError("Waited for $what; the link is ${session.state.value.link}", e)
        }
    }

    private fun session(): HostSession {
        val session = HostSession(host.host, Identity(AppKey.generate(), "Pixel", "test"), null, scope, onHandedBack = { _, _, text -> back.put(text) }, backoff = Backoff(50, 200))
        session.start()
        waitFor(session, "the sidebar") { it.takeIf { s -> s.synced } }
        return session
    }

    /** The app came again: what it said, once it takes itself for connected. */
    private fun again(session: HostSession): JsonObject {
        val hello = host.hello()
        waitFor(session, "the link") { it.link as? Link.Online }
        return hello
    }

    @Test
    fun a_connection_that_broke_goes_on_where_it_was() {
        val session = session()
        assertEquals("true", host.hello()["lean"]!!.jsonPrimitive.content)
        session.openThread("t1")
        assertEquals("openThreadEnd", host.next()["type"]!!.jsonPrimitive.content)
        host.say("""{"type":"threadOpened","thread":"t1","items":[{"id":"a","thread":"t1","body":{"kind":"assistantMessage","text":"one","streaming":true}}]}""")
        waitFor(session, "the thread") { it.chat?.takeIf { chat -> chat.loaded } }
        // The host's connection dies with a command on its way, and says more meanwhile.
        host.swallow()
        session.stopThread("t1")
        Thread.sleep(200)
        host.cut()
        assertNotNull(again(session)["resume"])
        host.say("""{"type":"textAppended","thread":"t1","item":"a","delta":" two"}""")
        waitFor(session, "the text") { s -> (s.chat?.items?.single()?.body as? ItemBody.AssistantMessage)?.takeIf { it.text == "one two" } }
        // Done once, and the thread isn't opened again.
        assertEquals("stop", host.next()["type"]!!.jsonPrimitive.content)
        assertNull(host.commands.poll(500, TimeUnit.MILLISECONDS))
        // Of the list, what the app had is told by its id, over the new connection too.
        host.say("""{"type":"sidebar","projects":[{"id":"p1","title":"garden"}],"threads":[]}""")
        assertEquals("garden", waitFor(session, "the list") { it.takeIf { s -> s.threads.isEmpty() } }.projects.single().title)
        session.stop()
    }

    @Test
    fun a_message_that_may_not_have_arrived_is_handed_back() {
        val session = session()
        host.hello()
        host.swallow()
        assertTrue(session.sendTo("t1", "lost?"))
        Thread.sleep(200)
        // The host was restarted: it knows of no conversation.
        host.kept = null
        host.cut()
        assertEquals("lost?", back.poll(8, TimeUnit.SECONDS))
        assertNull(host.commands.poll(500, TimeUnit.MILLISECONDS))
        session.stop()
    }

    @Test
    fun another_thread_opened_meanwhile_is_the_one_open_after() {
        val session = session()
        host.hello()
        session.openThread("t1")
        host.next()
        session.pause()
        session.openThread("t2")
        session.reconnectNow()
        again(session)
        assertEquals("t2", host.next()["thread"]!!.jsonPrimitive.content)
        session.pause()
        session.closeThread()
        session.reconnectNow()
        again(session)
        assertEquals(json("""{"type":"closeThread"}"""), host.next())
        session.stop()
    }

    @Test
    fun a_thread_left_and_opened_again_while_away_is_asked_for() {
        val session = session()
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
        again(session)
        assertEquals("openThreadEnd", host.next()["type"]!!.jsonPrimitive.content)
        session.stop()
    }

    @Test
    fun what_was_said_in_a_break_comes_back_when_the_host_then_refuses() {
        val session = session()
        host.hello()
        host.swallow()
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

    @Test
    fun a_network_change_takes_the_conversation_along() {
        val session = session()
        val first = host.kept
        host.hello()
        repeat(5) {
            session.networkChanged()
            session.networkChanged()
        }
        waitFor(session, "the link") { it.link as? Link.Online }
        session.stopThread("t1")
        assertEquals("stop", host.next()["type"]!!.jsonPrimitive.content)
        assertEquals(first, host.kept)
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
        val event = eventOf("itemRead", """{"type":"itemRead","thread":"$t","items":[{"id":"a","thread":"$t","body":{"kind":"toolCall","tool":"command","title":"ls","status":"done","more":true}}]}""")
        assertTrue(((event as Event.ItemRead).items.single().body as ItemBody.ToolCall).more)
    }
}
