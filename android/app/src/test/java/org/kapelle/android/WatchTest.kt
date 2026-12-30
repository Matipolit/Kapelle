package org.kapelle.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostState
import org.kapelle.android.model.Link
import org.kapelle.android.model.ThreadRef
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.ItemBody
import org.kapelle.android.protocol.ModelChoice
import org.kapelle.android.protocol.Project
import org.kapelle.android.protocol.ThreadView
import org.kapelle.android.wear.WATCH_LINES
import org.kapelle.android.wear.WATCH_LINE_CHARS
import org.kapelle.android.wear.WATCH_THREADS
import org.kapelle.android.wear.watchLines
import org.kapelle.android.wear.watchState
import org.kapelle.android.wear.watched
import org.kapelle.wearlink.LineKind
import org.kapelle.wearlink.ThreadState
import org.kapelle.wearlink.WatchAsk

/** What the phone tells the watch app. */
class WatchTest {
    private val host = Host(name = "laptop", key = "ab")
    private val model = ModelChoice("claude", "opus")

    private fun view(id: String, state: String = "active", at: Long = 0, needsUser: Boolean = false, failed: Boolean = false, project: String = "p") =
        ThreadView(id = id, project = project, title = "T $id", model = model, permissionMode = "acceptEdits", lastActivityAt = at, state = state, needsUser = needsUser, failed = failed)

    @Test
    fun a_tool_is_titled_on_the_watch_as_everywhere() {
        val call = ItemBody.ToolCall(tool = "other", title = "Run mcp_kapelle_be5802e6_Read", input = """{"file_path":"/a/b.rs"}""")
        assertEquals("/a/b.rs", watchLines(listOf(Item(id = "i", thread = "t", body = call))).single().text)
    }

    @Test
    fun the_watch_gets_waiting_then_working_then_the_latest_threads() {
        val state = HostState(
            host = host,
            link = Link.Online("laptop", "0.8.10"),
            projects = listOf(Project(id = "p", title = "kapelle"), Project(id = "s", title = "Scratch", scratch = true)),
            threads = listOf(
                view("old", at = 1),
                view("new", at = 9, project = "s"),
                view("busy", state = "working", at = 2),
                view("asks", state = "working", at = 3, needsUser = true),
                view("broke", at = 4, failed = true),
                view("done", state = "settled", at = 10),
            ),
        )
        val ask = Ask.Approval("i", "Bash", "rm -rf build")
        val watch = watchState(listOf(state), mapOf(ThreadRef("ab", "asks") to ask, ThreadRef("ab", "old") to ask), 7)
        assertEquals("laptop", watch.host)
        assertEquals("ab", watch.hostKey)
        assertTrue(watch.connected)
        assertEquals(listOf("asks", "busy", "broke", "new", "old").map { ThreadRef("ab", it) }, watch.threads.map { watched(it.id) })
        assertEquals(listOf(ThreadState.Waiting, ThreadState.Working, ThreadState.Failed, ThreadState.Idle, ThreadState.Idle), watch.threads.map { it.state })
        // Only a waiting thread's request goes; a scratch chat is in "Chats".
        assertEquals(WatchAsk.Approval("i", "Bash", "rm -rf build"), watch.threads[0].ask)
        assertNull(watch.threads[4].ask)
        assertEquals("Chats", watch.threads[3].project)
        assertEquals("kapelle", watch.threads[4].project)
        // With one computer nothing names it but the list's top.
        assertTrue(watch.threads.all { it.computer == null })
    }

    @Test
    fun several_computers_threads_are_one_list() {
        val projects = listOf(Project(id = "p", title = "kapelle"))
        fun of(name: String, link: Link, vararg threads: ThreadView) = HostState(host = Host(name = name, key = name), link = link, synced = true, projects = projects, threads = threads.toList())
        val online = Link.Online("", "0.10.6")
        // The same ids on both.
        val laptop = of("laptop", online, view("a", state = "working", at = 5), view("b", at = 9))
        val pc = of("PC", online, view("a", state = "working", at = 1, needsUser = true), view("b", state = "working", at = 7))
        val asks = mapOf(ThreadRef("PC", "a") to Ask.Approval("i", "Bash", "ls"), ThreadRef("laptop", "a") to Ask.Approval("no", "Bash", "ls"))
        val watch = watchState(listOf(laptop, pc), asks, 1)
        // What waits, on any of them, then what works, then the latest: each named with its computer.
        assertEquals(listOf("PC" to "a", "PC" to "b", "laptop" to "a", "laptop" to "b").map { ThreadRef(it.first, it.second) }, watch.threads.map { watched(it.id) })
        assertEquals(listOf("PC", "PC", "laptop", "laptop"), watch.threads.map { it.computer })
        assertEquals("i", watch.threads[0].ask!!.item)
        assertEquals("Kapelle", watch.host)
        assertNull(watch.trouble)
        // One gone: its threads are still there, but nobody knows whether they wait.
        val gone = watchState(listOf(laptop, pc.copy(link = Link.Retrying(0, "no answer"))), asks, 1)
        assertEquals(listOf(ThreadState.Working, ThreadState.Idle, ThreadState.Idle, ThreadState.Idle), gone.threads.map { it.state })
        assertTrue(gone.connected)
        assertEquals("PC not reachable", gone.trouble)
        // One let go while the app is away isn't out of reach.
        assertNull(watchState(listOf(laptop, pc.copy(link = Link.Idle)), asks, 1).trouble)
    }

    @Test
    fun no_computer_and_many_threads() {
        val none = watchState(emptyList(), emptyMap(), 1)
        assertNull(none.host)
        assertTrue(none.threads.isEmpty())
        val many = HostState(host = host, threads = (1..40).map { view("t$it", at = it.toLong()) })
        val watch = watchState(listOf(many), emptyMap(), 1)
        assertFalse(watch.connected)
        assertEquals(WATCH_THREADS, watch.threads.size)
        assertEquals(ThreadRef("ab", "t40"), watched(watch.threads.first().id))
    }

    @Test
    fun a_threads_lines_are_its_messages_and_tools_without_a_subagents() {
        fun item(id: String, body: ItemBody, parent: String? = null) = Item(id = id, thread = "t", parent = parent, body = body)
        val items = listOf(
            item("u", ItemBody.UserMessage("Do it")),
            item("r", ItemBody.Reasoning("thinking")),
            item("s", ItemBody.ToolCall(tool = "subagent", title = "Explore")),
            item("c", ItemBody.ToolCall(tool = "command", title = "ls"), parent = "s"),
            item("a", ItemBody.AssistantMessage("x".repeat(WATCH_LINE_CHARS + 10))),
            item("e", ItemBody.AssistantMessage("")),
        )
        val lines = watchLines(items)
        assertEquals(listOf(LineKind.User, LineKind.Tool, LineKind.Agent), lines.map { it.kind })
        assertEquals("Explore", lines[1].text)
        assertEquals(WATCH_LINE_CHARS + 1, lines[2].text.length)
        val long = (1..50).map { item("m$it", ItemBody.UserMessage("m$it")) }
        assertEquals(WATCH_LINES, watchLines(long).size)
        assertEquals("m50", watchLines(long).last().text)
        // A reply comes without its Markdown; what the user wrote, as they wrote it.
        val marked = "## Done\n**All** of `it`"
        assertEquals(listOf("Done\nAll of it", marked), watchLines(listOf(item("a", ItemBody.AssistantMessage(marked)), item("u", ItemBody.UserMessage(marked)))).map { it.text })
    }
}
