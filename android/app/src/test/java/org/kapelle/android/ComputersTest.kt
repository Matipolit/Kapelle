package org.kapelle.android

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.kapelle.android.model.Backoff
import org.kapelle.android.model.Computers
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostSession
import org.kapelle.android.model.HostState
import org.kapelle.android.model.HostStop
import org.kapelle.android.model.KEEP_WHILE_DOWN_MS
import org.kapelle.android.model.Link
import org.kapelle.android.model.PairingLink
import org.kapelle.android.model.Reach
import org.kapelle.android.model.ThreadRef
import org.kapelle.android.model.reach
import org.kapelle.android.transport.AppKey
import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.ItemBody
import org.kapelle.android.protocol.ModelChoice
import org.kapelle.android.protocol.ThreadView
import org.kapelle.android.transport.Identity
import org.kapelle.android.wear.WatchLooks
import org.kapelle.android.wear.watchId
import org.kapelle.android.wear.watched
import org.kapelle.wearlink.ActionKind
import org.kapelle.wearlink.WatchAction
import org.kapelle.wearlink.WatchLook

/** The demo host twice, as two computers: they have the same ids, so what mixes them up shows. */
class ComputersTest {
    private val laptop = DemoComputer("laptop", "127.0.0.1").start()
    private val pc = DemoComputer("PC", "127.0.0.1", other = true, version = "0.11.7").start()
    private val identity = Identity(AppKey.generate(), "Pixel", "Kapelle Android test")
    private val told = java.util.concurrent.LinkedBlockingQueue<Pair<String, Event.Notify>>()
    private val waiting = "6f1c0f3e-0000-4000-8000-0000000000b1"
    private val garden = "6f1c0f3e-0000-4000-8000-0000000000b5"

    @After
    fun tearDown() {
        laptop.stop()
        pc.stop()
    }

    /** Runs `test` on one thread, as the app does on its main one, with both computers paired. */
    private fun both(stay: Boolean = true, idleMs: Long = 60_000, test: suspend CoroutineScope.(Computers) -> Unit) = runBlocking {
        val scope = CoroutineScope(coroutineContext + kotlinx.coroutines.Job())
        val computers = Computers(scope, { System.nanoTime() / 1_000_000 }, { stay }, idleMs) { host, secret ->
            HostSession(host, identity, secret, scope, onNotify = { s, event -> told += s.host.key to event }, backoff = Backoff(50, 200))
        }
        try {
            for (computer in listOf(laptop, pc)) PairingLink.parse(computer.link).getOrThrow().let { computers.open(it.host, it.secret) }
            computers.wentForeground()
            for (computer in listOf(laptop, pc)) computers.until(computer) { it.link is Link.Online && it.synced }
            test(computers)
        } finally {
            computers.sessions.value.forEach { it.stop() }
            scope.cancel()
        }
    }

    private suspend fun Computers.until(computer: DemoComputer, what: (HostState) -> Boolean): HostState =
        withTimeout(10_000) { session(computer.key)!!.state.first(what) }

    private suspend fun DemoComputer.next(type: String): JsonObject = withTimeout(5_000) {
        while (true) {
            val command = commands.poll()
            if (command == null) delay(10) else if (command["type"]!!.jsonPrimitive.content == type) return@withTimeout command
        }
        error("not reached")
    }

    private fun JsonObject.s(key: String) = this[key]!!.jsonPrimitive.content

    @Test
    fun each_computers_threads_are_its_own() = both { computers ->
        val all = computers.listed.first { all -> all.size == 2 && all.all { it.synced } }
        assertEquals(listOf("laptop", "PC"), all.map { it.host.name })
        assertEquals(listOf("Android client: the thread view", "Track fusion rewrite"), all.map { it.thread(waiting)!!.title })
        // Renamed on one: the other's, of the same id, keeps its title.
        computers.session(pc.key)!!.renameThread(waiting, "Fusion")
        assertEquals("Fusion", computers.until(pc) { it.thread(waiting)!!.title != "Track fusion rewrite" }.thread(waiting)!!.title)
        assertEquals("Android client: the thread view", computers.session(laptop.key)!!.state.value.thread(waiting)!!.title)
    }

    @Test
    fun a_message_goes_only_to_the_computer_whose_thread_is_open() = both { computers ->
        val at = ThreadRef(pc.key, garden)
        computers.session(laptop.key)!!.openThread(garden)
        computers.looksAt(at)
        computers.session(at.host)!!.openThread(at.thread)
        // The laptop's thread isn't followed any more.
        laptop.next("closeThread")
        assertNull(computers.session(laptop.key)!!.state.value.chat)
        assertTrue(computers.session(at.host)!!.send("hello PC"))
        assertEquals("hello PC", pc.next("send").s("text"))
        computers.until(pc) { s -> s.chat!!.items.any { (it.body as? ItemBody.UserMessage)?.text == "hello PC" } }
        assertTrue(laptop.commands.none { it.s("type") == "send" })
    }

    @Test
    fun what_is_tapped_goes_only_to_the_computer_it_was_shown_for() = both { computers ->
        assertNull(computers.act(WatchAction(pc.key, waiting, ActionKind.Allow, item = "a1")))
        assertEquals("a1", pc.next("answerApproval").s("item"))
        assertNull(computers.act(WatchAction(laptop.key, garden, ActionKind.Reply, text = "water them")))
        assertEquals("water them", laptop.next("send").s("text"))
        assertNull(computers.act(WatchAction(pc.key, waiting, ActionKind.Stop)))
        assertEquals(waiting, pc.next("stop").s("thread"))
        assertTrue(laptop.commands.none { it.s("type") in setOf("answerApproval", "stop") })
        assertTrue(pc.commands.none { it.s("type") == "send" })
        // One since removed, whoever else has a thread of that id.
        computers.remove(pc.key)
        assertEquals("That computer isn't in the phone app any more.", computers.act(WatchAction(pc.key, waiting, ActionKind.Stop)))
        assertTrue(laptop.commands.none { it.s("type") == "stop" })
    }

    @Test
    fun the_watch_names_a_thread_with_its_computer() = both { computers ->
        val at = watched(watchId(ThreadRef(pc.key, waiting)))!!
        assertEquals(ThreadRef(pc.key, waiting), at)
        // Its route on the watch is this, and mustn't be cut.
        assertFalse('/' in watchId(at))
        assertNull(watched(waiting))
        val lines = computers.reading(at.host, failed = { throw AssertionError(it) }) { org.kapelle.android.wear.threadLines(it, at.thread) }
        assertNull(lines.problem)
        assertEquals(waiting, pc.next("readItems").s("thread"))
        assertTrue(laptop.commands.none { it.s("type") == "readItems" })
    }

    @Test
    fun what_is_opened_on_the_watch_is_asked_of_its_computer_once() = both { computers ->
        val looks = WatchLooks(computers)
        val long = pc.add(waiting, """{"kind":"assistantMessage","text":"${"word ".repeat(4_000)}"}""").s("id")
        val look = WatchLook(watchId(ThreadRef(pc.key, waiting)), long)
        val first = looks.page(look)
        assertNull(first.problem)
        assertTrue(first.more)
        assertEquals(long, pc.next("readItem").s("item"))
        // Its next page is of what came.
        assertTrue(looks.page(look.copy(page = 1)).pieces.isNotEmpty())
        assertTrue(pc.commands.none { it.s("type") == "readItem" })
        assertEquals("It isn't in the thread any more.", looks.page(look.copy(item = "gone")).problem)
        assertTrue(laptop.commands.none { it.s("type") == "readItem" })
        // An older one has no way to be asked for one item: its last ones have it whole.
        val said = laptop.add(garden, """{"kind":"assistantMessage","text":"Twice a week."}""").s("id")
        assertNull(looks.page(WatchLook(watchId(ThreadRef(laptop.key, garden)), said)).problem)
        assertEquals(garden, laptop.next("readItems").s("thread"))
        // One of the thread open on the phone is there already.
        val session = computers.session(laptop.key)!!
        session.openThread(garden)
        val chat = computers.until(laptop) { it.chat?.loaded == true }.chat!!
        assertNull(looks.page(WatchLook(watchId(ThreadRef(laptop.key, garden)), chat.items.first().id)).problem)
        assertTrue(laptop.commands.none { it.s("type") == "readItem" })
    }

    @Test
    fun one_going_away_leaves_the_other_working_and_comes_back() = both { computers ->
        pc.stop()
        val gone = computers.until(pc) { it.reach == Reach.Away }
        assertEquals("what it last said is kept", "gta 6", gone.projects.first { it.title.startsWith("gta") }.title)
        assertEquals("PC couldn't be reached. Open the thread to try again.", computers.act(WatchAction(pc.key, garden, ActionKind.Reply, text = "there?"), waitMs = 300))
        assertNull(computers.act(WatchAction(laptop.key, garden, ActionKind.Reply, text = "here?")))
        assertEquals("here?", laptop.next("send").s("text"))
        assertEquals(Reach.Connected, computers.session(laptop.key)!!.state.value.reach)
        // Tries that fail say nothing new.
        withTimeout(5_000) { repeat(3) { computers.session(pc.key)!!.state.first { it.link is Link.Connecting }.also { assertEquals(Reach.Away, it.reach) }; computers.session(pc.key)!!.state.first { it.link is Link.Retrying } } }
        pc.start()
        computers.until(pc) { it.reach == Reach.Connected }
        assertNull(computers.act(WatchAction(pc.key, garden, ActionKind.Reply, text = "back")))
        assertEquals("back", pc.next("send").s("text"))
    }

    @Test
    fun each_computers_notifications_are_its_own() = both {
        pc.waits(waiting, "Track fusion rewrite")
        laptop.waits(waiting, "Android client: the thread view")
        val said = withTimeout(5_000) { while (told.size < 2) delay(10); told.toList() }
        assertEquals(mapOf(pc.key to "Track fusion rewrite", laptop.key to "Android client: the thread view"), said.associate { it.first to it.second.title })
        val tags = said.map { (host, event) -> notificationTag(ThreadRef(host, event.thread)) }
        assertEquals("neither takes the other's place", 2, tags.toSet().size)
        assertEquals(2, said.map { (host, event) -> notificationUri(ThreadRef(host, event.thread), "allow") }.toSet().size)
    }

    @Test
    fun without_staying_connected_each_is_let_go_once_nothing_works_there() = both(stay = false, idleMs = 200) { computers ->
        // Everything on the laptop stops; the PC's threads go on.
        val busy = computers.session(laptop.key)!!.state.value.threads.filter { it.state == "working" }
        busy.forEach { computers.session(laptop.key)!!.stopThread(it.id) }
        computers.until(laptop) { !it.anyWorking }
        computers.wentBackground()
        computers.until(laptop) { it.link is Link.Idle }
        delay(300)
        assertTrue(computers.session(pc.key)!!.online)
        // A button on the one let go connects it, and lets it go again; the other isn't touched.
        assertNull(computers.act(WatchAction(laptop.key, garden, ActionKind.Stop)))
        assertTrue(computers.session(laptop.key)!!.online)
        computers.until(laptop) { it.link is Link.Idle }
        // Both are there again with the app.
        computers.wentForeground()
        computers.until(laptop) { it.link is Link.Online }
        delay(400)
        assertTrue(computers.session(laptop.key)!!.online)
    }

    @Test
    fun staying_connected_no_computer_is_let_go() = both(stay = true, idleMs = 50) { computers ->
        computers.wentBackground()
        delay(300)
        assertTrue(computers.sessions.value.all { it.online })
    }

    @Test
    fun a_network_change_dials_every_computer_again() = both { computers ->
        computers.networkChanged()
        withTimeout(5_000) { while (listOf(laptop, pc).any { it.welcomed.get() < 2 }) delay(10) }
        for (computer in listOf(laptop, pc)) computers.until(computer) { it.link is Link.Online }
    }

    @Test
    fun a_computer_paired_anew_keeps_its_place() = both { computers ->
        val before = computers.session(laptop.key)
        computers.open(before!!.host)
        assertEquals(listOf(laptop.key, pc.key), computers.sessions.value.map { it.host.key })
        assertTrue(before !== computers.session(laptop.key))
        assertFalse(before.running)
    }

    @Test
    fun a_link_is_kept_while_away_as_its_own_computer_needs_it() {
        val now = 100 * 60_000L
        val busy = ThreadView(id = "t", project = "p", title = "T", model = ModelChoice("c", "m"), permissionMode = "ask", state = "working")
        fun state(link: Link, works: Boolean) = HostState(Host("h", "k"), link = link, threads = if (works) listOf(busy) else emptyList())
        val online = Link.Online("h", "0.10.6")
        val lately = Link.Retrying(now, "no answer", since = now - 60_000)
        val long = Link.Retrying(now, "no answer", since = now - KEEP_WHILE_DOWN_MS)
        fun keeps(link: Link, works: Boolean, stay: Boolean) = Computers.keeps(state(link, works), stay, now)
        assertEquals(listOf(true, true, true, true), listOf(online, lately, long, Link.Connecting(3, long)).map { keeps(it, works = false, stay = true) })
        assertEquals(listOf(false, false), listOf(Link.Idle, Link.Refused("no")).map { keeps(it, works = true, stay = true) })
        assertFalse(keeps(online, works = false, stay = false))
        // What a computer gone for long last said to work is stale, a try under way or not.
        assertEquals(listOf(true, true, false, false), listOf(online, lately, long, Link.Connecting(3, long)).map { keeps(it, works = true, stay = false) })
    }

    @Test
    fun the_keeping_notification_names_the_computers() {
        fun state(name: String, link: Link, threads: List<ThreadView> = emptyList()) = HostState(Host(name, name), link = link, threads = threads)
        val busy = ThreadView(id = "t", project = "p", title = "T", model = ModelChoice("c", "m"), permissionMode = "ask", state = "working")
        val online = Link.Online("", "0.10.6")
        val down = Link.Retrying(0, "no answer", since = 0, stopped = HostStop.Stopped)
        assertEquals("Connected to laptop", keepingOf(listOf(state("laptop", online))).title)
        assertEquals("Connected to laptop and PC", keepingOf(listOf(state("laptop", online), state("PC", online))).title)
        assertEquals("Trying to reach PC", keepingOf(listOf(state("PC", down))).title)
        val some = keepingOf(listOf(state("laptop", online, listOf(busy)), state("PC", down, listOf(busy))))
        assertEquals("A thread is working" to "Connected to laptop", some.title to some.text)
    }
}
