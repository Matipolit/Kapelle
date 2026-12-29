package org.kapelle.android

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import org.kapelle.android.model.Backoff
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostSession
import org.kapelle.android.model.HostStop
import org.kapelle.android.model.Link
import org.kapelle.android.model.Seen
import org.kapelle.android.model.seen
import org.kapelle.android.noise.HandshakeState
import org.kapelle.android.noise.KeyPair
import org.kapelle.android.noise.toHex
import org.kapelle.android.protocol.Allows
import org.kapelle.android.protocol.ItemBody
import org.kapelle.android.protocol.Profile
import org.kapelle.android.protocol.Project
import org.kapelle.android.transport.Identity
import org.kapelle.android.transport.SecureStream
import org.kapelle.android.transport.readFrame
import org.kapelle.android.transport.writeFrame
import java.io.ByteArrayOutputStream
import java.net.ServerSocket
import java.net.Socket
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

/**
 * A host made of this app's own Noise responder (checked against snow in
 * NoiseTest), speaking the spec's messages over a real socket. With
 * `relay`, it first takes a relay's `JOIN` line and answers `relay`'s
 * answer, as a relay splicing it to the host would.
 */
class FakeHost(
    val static: KeyPair = KeyPair.generate(),
    private val secret: String? = null,
    private val refuse: String? = null,
    private val relay: String? = null,
    /** What its welcome says it lets the client do, as JSON; null: it doesn't say. */
    @Volatile var allows: String? = null,
) {
    private val server = ServerSocket(0)
    val address get() = "127.0.0.1:${server.localPort}"
    val received = LinkedBlockingQueue<JsonObject>()
    val hellos = LinkedBlockingQueue<JsonObject>()
    val joins = LinkedBlockingQueue<String>()
    @Volatile var client: Socket? = null
    @Volatile var stream: SecureStream? = null
    val accepted = LinkedBlockingQueue<Unit>()

    init {
        thread(isDaemon = true) {
            while (!server.isClosed) {
                val socket = try { server.accept() } catch (_: Exception) { break }
                thread(isDaemon = true) { serve(socket) }
            }
        }
    }

    private fun serve(socket: Socket) {
        try {
            val input = socket.getInputStream()
            val output = socket.getOutputStream()
            if (relay != null) {
                val line = ByteArrayOutputStream()
                while (true) {
                    val b = input.read()
                    if (b < 0 || b == '\n'.code) break
                    line.write(b)
                }
                joins.put(line.toString())
                output.write("$relay\n".toByteArray())
                if (relay != "OK") {
                    socket.close()
                    return
                }
            }
            val hs = HandshakeState(false, static, "kapelle-remote-1".toByteArray())
            hs.readMessage(input.readFrame())
            output.writeFrame(hs.writeMessage(ByteArray(0)))
            hs.readMessage(input.readFrame())
            val s = SecureStream(input, output, hs.finish())
            val hello = Json.parseToJsonElement(String(s.receive())).jsonObject["hello"]!!.jsonObject
            hellos.put(hello)
            val pair = hello["pair"]?.let { if (it is kotlinx.serialization.json.JsonNull) null else it.jsonPrimitive.content }
            if (refuse != null || (secret != null && pair != secret)) {
                s.send("""{"refused":{"reason":"${refuse ?: "Not paired."}"}}""".toByteArray())
                socket.close()
                return
            }
            s.send("""{"welcome":{"protocol":1,"name":"laptop","kapelle":"0.8.0","key":"${static.public.toHex()}"${allows?.let { ",\"allows\":$it" } ?: ""}}}""".toByteArray())
            s.send("""{"event":{"type":"settings","settings":{"titleModel":null,"defaultModel":{"provider":"claude","model":"default","options":{}},"defaultPermissionMode":"fullAccess"}}}""".toByteArray())
            s.send(("""{"event":{"type":"sidebar","projects":[{"id":"p1","machine":"m","title":"garden","path":"/g","createdAt":1,"lastUsedAt":1}],""" +
                """"threads":[{"id":"t1","project":"p1","title":"Beds","titleSource":"firstLine","provider":"claude","session":null,""" +
                """"model":{"provider":"claude","model":"opus","options":{}},"permissionMode":"ask","createdAt":1,"lastActivityAt":1,""" +
                """"settledAt":null,"unsettledAt":null,"state":"active","needsUser":false,"failed":false}]}}""").toByteArray())
            client = socket
            stream = s
            accepted.put(Unit)
            while (true) {
                val message = Json.parseToJsonElement(String(s.receive())).jsonObject
                received.put(message)
            }
        } catch (_: Exception) {
        }
    }

    fun send(json: String) = stream!!.send(json.toByteArray())

    fun dropClient() = client?.close()

    fun close() = server.close()

    fun next(): JsonObject = received.poll(5, TimeUnit.SECONDS) ?: throw AssertionError("Nothing came from the app.")

    fun nextCommand(): JsonObject {
        while (true) {
            val message = next()
            message["command"]?.let { return it.jsonObject }
        }
    }
}

class SessionTest {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val identity = Identity(KeyPair.generate(), "Pixel", "Kapelle Android test")
    private val hosts = mutableListOf<FakeHost>()

    @After
    fun tearDown() {
        scope.cancel()
        hosts.forEach { it.close() }
    }

    private fun host(fake: FakeHost, key: String = fake.static.public.toHex(), relay: Boolean = false) =
        Host("link name", key, if (relay) emptyList() else listOf(fake.address), if (relay) fake.address else null)

    private fun session(host: Host, secret: String? = null, paired: (Host) -> Unit = {}) =
        HostSession(host, identity, secret, scope, onPaired = paired, backoff = Backoff(50, 200)).also { it.start() }

    private fun <T> waitFor(session: HostSession, what: String, test: (org.kapelle.android.model.HostState) -> T?): T = runBlocking {
        try {
            withTimeout(5_000) { session.state.first { test(it) != null }.let { test(it)!! } }
        } catch (e: Exception) {
            throw AssertionError("Waited for $what; the state is ${session.state.value.link}", e)
        }
    }

    @Test
    fun pairing_says_hello_with_the_secret_and_keeps_the_host_by_its_name() {
        val fake = FakeHost(secret = "00ff").also { hosts += it }
        var kept: Host? = null
        val session = session(host(fake), secret = "00ff") { kept = it }
        waitFor(session, "online") { it.link as? Link.Online }
        val hello = fake.hellos.poll(5, TimeUnit.SECONDS)!!
        assertEquals("00ff", hello["pair"]!!.jsonPrimitive.content)
        assertEquals("Pixel", hello["name"]!!.jsonPrimitive.content)
        assertEquals("1", hello["protocol"]!!.jsonPrimitive.content)
        waitFor(session, "the sidebar") { it.takeIf { s -> s.synced } }
        assertEquals("laptop", kept!!.name)
        assertEquals("Beds", session.state.value.threads.single().title)
        session.stop()
    }

    @Test
    fun what_a_computer_lets_the_phone_do_is_what_it_last_said() {
        val fake = FakeHost(allows = """{"steer":true,"projects":true}""").also { hosts += it }
        // As an earlier run wrote it down, until it is reached.
        val before = Seen("0.7.0", Allows(files = true), listOf(Project(id = "p0", title = "shed")), listOf(Profile("w", "Work")))
        val session = HostSession(host(fake), identity, null, scope, seen = before)
        assertEquals(before, session.state.value.seen)
        session.start()
        assertEquals(Allows(steer = true, projects = true), waitFor(session, "the sidebar") { it.takeIf { s -> s.synced } }.allows)
        assertEquals("0.8.0", session.state.value.kapelle)
        assertEquals(listOf("garden"), session.state.value.projects.map { it.title })
        // A switch turned there, which the connection there is doesn't say.
        fake.allows = """{"steer":true}"""
        session.askAllows()
        waitFor(session, "the change") { s -> s.allows?.takeIf { it == Allows(steer = true) } }
        assertTrue(session.online)
        // One from before the switches doesn't say.
        fake.allows = null
        session.askAllows()
        waitFor(session, "nothing said") { s -> s.takeIf { it.allows == null } }
        session.stop()
    }

    @Test
    fun a_session_ended_for_good_stays_so() {
        val fake = FakeHost().also { hosts += it }
        val session = session(host(fake))
        waitFor(session, "online") { it.link as? Link.Online }
        fake.accepted.poll(5, TimeUnit.SECONDS)
        session.stop()
        session.reconnectNow()
        assertEquals(null, fake.accepted.poll(500, TimeUnit.MILLISECONDS))
        assertEquals(Link.Idle, session.state.value.link)
    }

    @Test
    fun another_key_than_the_pinned_one_is_refused() {
        val fake = FakeHost().also { hosts += it }
        val session = session(host(fake, key = KeyPair.generate().public.toHex()))
        val refused = waitFor(session, "refused") { it.link as? Link.Refused }
        assertTrue(refused.reason, refused.reason.contains("another key"))
    }

    @Test
    fun a_refusal_is_shown_and_not_retried() {
        val fake = FakeHost(refuse = "This device isn't paired.").also { hosts += it }
        val session = session(host(fake))
        assertEquals("This device isn't paired.", waitFor(session, "refused") { it.link as? Link.Refused }.reason)
        assertEquals(1, fake.hellos.size)
    }

    @Test
    fun the_open_thread_is_opened_again_after_a_reconnect() {
        val fake = FakeHost().also { hosts += it }
        val session = session(host(fake))
        waitFor(session, "the sidebar") { it.takeIf { s -> s.synced && s.link is Link.Online } }
        fake.accepted.poll(5, TimeUnit.SECONDS)
        session.openThread("t1")
        assertEquals("openThread", fake.nextCommand()["type"]!!.jsonPrimitive.content)
        fake.send("""{"event":{"type":"threadOpened","thread":"t1","items":[{"id":"i1","thread":"t1","parent":null,"createdAt":1,"updatedAt":1,"body":{"kind":"userMessage","text":"hi"}}],"queue":[]}}""")
        waitFor(session, "the items") { it.chat?.takeIf { c -> c.loaded && c.items.isNotEmpty() } }
        fake.dropClient()
        waitFor(session, "a retry") { it.link as? Link.Retrying }
        fake.accepted.poll(5, TimeUnit.SECONDS) ?: throw AssertionError("No reconnect.")
        val again = fake.nextCommand()
        assertEquals("openThread", again["type"]!!.jsonPrimitive.content)
        assertEquals("t1", again["thread"]!!.jsonPrimitive.content)
        // The items stay shown meanwhile.
        assertEquals(ItemBody.UserMessage("hi"), session.state.value.chat!!.items.single().body)
        session.stop()
    }

    @Test
    fun a_host_that_said_it_restarts_is_shown_restarting_until_it_is_back() {
        val fake = FakeHost().also { hosts += it }
        val session = session(host(fake))
        waitFor(session, "the sidebar") { it.takeIf { s -> s.synced && s.link is Link.Online } }
        fake.accepted.poll(5, TimeUnit.SECONDS)
        fake.send("""{"event":{"type":"stopping","restart":true}}""")
        fake.dropClient()
        assertEquals(HostStop.Restarting, waitFor(session, "a retry") { (it.link as? Link.Retrying)?.stopped })
        fake.accepted.poll(5, TimeUnit.SECONDS) ?: throw AssertionError("No reconnect.")
        waitFor(session, "the host again") { it.link as? Link.Online }
        // A drop it didn't announce is no restart.
        fake.dropClient()
        assertEquals(null, waitFor(session, "a retry") { it.link as? Link.Retrying }.stopped)
        session.stop()
    }

    @Test
    fun send_uses_the_threads_model_or_for_a_new_thread_the_defaults() {
        val fake = FakeHost().also { hosts += it }
        val session = session(host(fake))
        waitFor(session, "settings") { it.takeIf { s -> s.synced && s.settings != null && s.link is Link.Online } }
        session.openThread("t1")
        fake.nextCommand()
        assertTrue(session.send("hello"))
        val send = fake.nextCommand()
        assertEquals("send", send["type"]!!.jsonPrimitive.content)
        assertEquals("opus", send["model"]!!.jsonObject["model"]!!.jsonPrimitive.content)
        assertEquals("ask", send["permissionMode"]!!.jsonPrimitive.content)
        assertEquals("p1", send["project"]!!.jsonPrimitive.content)

        val fresh = session.newThread("p1")
        assertEquals(fresh, fake.nextCommand()["thread"]!!.jsonPrimitive.content)
        assertTrue(session.send("a new one"))
        val first = fake.nextCommand()
        assertEquals(fresh, first["thread"]!!.jsonPrimitive.content)
        assertEquals("default", first["model"]!!.jsonObject["model"]!!.jsonPrimitive.content)
        assertEquals("fullAccess", first["permissionMode"]!!.jsonPrimitive.content)
        session.stop()
    }

    @Test
    fun a_ping_is_answered_with_a_pong() {
        val fake = FakeHost().also { hosts += it }
        val session = session(host(fake))
        waitFor(session, "online") { it.link as? Link.Online }
        fake.accepted.poll(5, TimeUnit.SECONDS)
        fake.send("""{"ping":42}""")
        var message = fake.next()
        while (message["pong"] == null) message = fake.next()
        assertEquals("42", message["pong"]!!.jsonPrimitive.content)
        session.stop()
    }

    @Test
    fun through_a_relay_the_app_joins_then_shakes_hands() {
        val fake = FakeHost(relay = "OK").also { hosts += it }
        val session = session(host(fake, relay = true))
        waitFor(session, "online") { it.link as? Link.Online }
        assertEquals("JOIN ${fake.static.public.toHex()}", fake.joins.poll(5, TimeUnit.SECONDS))
        session.stop()

        val away = FakeHost(relay = "NO host not registered").also { hosts += it }
        val other = session(host(away, relay = true))
        val retry = waitFor(other, "a retry") { it.link as? Link.Retrying }
        assertTrue(retry.problem, retry.problem.contains("host not registered"))
        other.stop()
    }

    @Test
    fun a_network_change_lets_a_dead_connection_go_and_dials_again_at_once() {
        // Wi-Fi turned off: the connection made on it never hears of it (the host doesn't drop
        // it here either), and the app must not wait for its 75 s of silence.
        val fake = FakeHost().also { hosts += it }
        val session = HostSession(host(fake), identity, null, scope, backoff = Backoff(30_000, 30_000)).also { it.start() }
        waitFor(session, "online") { it.link as? Link.Online }
        fake.accepted.poll(5, TimeUnit.SECONDS) ?: throw AssertionError("No first connection.")
        session.networkChanged()
        fake.accepted.poll(3, TimeUnit.SECONDS) ?: throw AssertionError("No new connection after the network changed.")
        waitFor(session, "online again") { it.link as? Link.Online }
        session.stop()
    }

    @Test
    fun a_network_change_while_paused_dials_nothing() {
        val fake = FakeHost().also { hosts += it }
        val session = session(host(fake))
        waitFor(session, "online") { it.link as? Link.Online }
        fake.accepted.poll(5, TimeUnit.SECONDS)
        session.pause()
        session.networkChanged()
        assertEquals(null, fake.accepted.poll(500, TimeUnit.MILLISECONDS))
        assertEquals(Link.Idle, session.state.value.link)
        session.stop()
    }

    @Test
    fun a_direct_address_that_never_answers_doesnt_keep_the_relay_waiting() {
        // On mobile data the host's LAN addresses only time out (5 s each).
        val silent = ServerSocket(0, 1).also { it.soTimeout = 1 }
        // A listener that never accepts, its backlog filled: a connect to it hangs.
        val filler = List(4) { runCatching { Socket().apply { connect(java.net.InetSocketAddress("127.0.0.1", silent.localPort), 200) } }.getOrNull() }
        val fake = FakeHost(relay = "OK").also { hosts += it }
        val started = System.currentTimeMillis()
        val session = session(Host("link name", fake.static.public.toHex(), listOf("10.255.255.1:47100", "127.0.0.1:${silent.localPort}"), fake.address))
        waitFor(session, "online through the relay") { it.link as? Link.Online }
        val took = System.currentTimeMillis() - started
        assertTrue("took $took ms", took < 4_000)
        session.stop()
        filler.forEach { runCatching { it?.close() } }
        silent.close()
    }

    @Test
    fun attachments_go_with_the_message_and_come_back_when_it_isnt_taken() {
        val fake = FakeHost().also { hosts += it }
        val session = session(host(fake))
        waitFor(session, "settings") { it.takeIf { s -> s.synced && s.settings != null && s.link is Link.Online } }
        session.openThread("t1")
        fake.nextCommand()
        assertEquals(null, session.attachments.add("t1", org.kapelle.android.model.Attachment("a.png", 3, image = org.kapelle.android.protocol.PastedImage("image/png", "AAAA"))))
        assertEquals(null, session.attachments.add("t1", org.kapelle.android.model.Attachment("b.txt", 3, file = org.kapelle.android.protocol.AttachedFile("b.txt", "YWJj"))))
        // One message's attachments can't go past what the host takes.
        val big = org.kapelle.android.model.Attachment("big.bin", 0, file = org.kapelle.android.protocol.AttachedFile("big.bin", "A".repeat(org.kapelle.android.model.MAX_ATTACHED_DATA)))
        assertTrue(session.attachments.add("t1", big) != null)
        assertTrue(session.send(""))
        val send = fake.nextCommand()
        assertEquals("image/png", send["images"]!!.jsonArray.single().jsonObject["mediaType"]!!.jsonPrimitive.content)
        assertEquals("b.txt", send["files"]!!.jsonArray.single().jsonObject["name"]!!.jsonPrimitive.content)
        assertTrue(session.attachments.byThread.value["t1"].isNullOrEmpty())
        fake.send("""{"event":{"type":"sendFailed","thread":"t1","text":"","message":"no","images":[{"mediaType":"image/png","data":"AAAA"}],"files":[{"name":"b.txt","data":"YWJj"}]}}""")
        // Not part of the session's state, which stays as it was.
        val back = runBlocking { withTimeout(5_000) { session.attachments.byThread.first { it["t1"]?.size == 2 }["t1"]!! } }
        assertEquals(listOf("Image", "b.txt"), back.map { it.name })
        session.stop()
    }

    @Test
    fun a_choice_for_a_thread_is_sent_and_a_new_threads_goes_with_its_first_message() {
        val fake = FakeHost().also { hosts += it }
        val session = session(host(fake))
        waitFor(session, "settings") { it.takeIf { s -> s.synced && s.settings != null && s.link is Link.Online } }
        session.openThread("t1")
        fake.nextCommand()
        val picked = org.kapelle.android.model.Choice(org.kapelle.android.protocol.ModelChoice("codex", "gpt", mapOf("effort" to "low")), "fullAccess")
        session.choose("t1", picked)
        val set = fake.nextCommand()
        assertEquals("setThreadOptions", set["type"]!!.jsonPrimitive.content)
        assertEquals("gpt", set["model"]!!.jsonObject["model"]!!.jsonPrimitive.content)
        assertEquals("low", set["model"]!!.jsonObject["options"]!!.jsonObject["effort"]!!.jsonPrimitive.content)
        assertEquals(picked, session.state.value.choice("t1"))

        val fresh = session.newThread("p1")
        fake.nextCommand()
        session.choose(fresh, picked)
        assertTrue(session.send("first"))
        // Nothing was asked of the host for a thread it hasn't got: the send carries the choice.
        val send = fake.nextCommand()
        assertEquals("send", send["type"]!!.jsonPrimitive.content)
        assertEquals("codex", send["model"]!!.jsonObject["provider"]!!.jsonPrimitive.content)
        assertEquals("fullAccess", send["permissionMode"]!!.jsonPrimitive.content)
        session.stop()
    }
}
