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
import org.kapelle.android.model.markdownBlocks
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.ItemBody
import org.kapelle.android.protocol.ModelChoice
import org.kapelle.android.protocol.Project
import org.kapelle.android.protocol.ThreadView
import org.kapelle.android.wear.PIECE_LETTERS
import org.kapelle.android.wear.WATCH_LINES
import org.kapelle.android.wear.WATCH_LINE_CHARS
import org.kapelle.android.wear.WATCH_THREADS
import org.kapelle.android.wear.Whole
import org.kapelle.android.wear.beginning
import org.kapelle.android.wear.pieces
import org.kapelle.android.wear.watchLines
import org.kapelle.android.wear.watchState
import org.kapelle.android.wear.watched
import org.kapelle.android.wear.wholeOf
import org.kapelle.wearlink.LineKind
import org.kapelle.wearlink.MdBlock
import org.kapelle.wearlink.Piece
import org.kapelle.wearlink.RichStyle
import org.kapelle.wearlink.ThreadState
import org.kapelle.wearlink.WatchAsk
import org.kapelle.wearlink.WholePage
import org.kapelle.wearlink.toBytes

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
        assertEquals(listOf("u", "s", "a"), lines.map { it.item })
        // A reply comes in plain words and as its Markdown sets it; what the user wrote, as it was written.
        val marked = "## Done\n**All** of it"
        val (reply, asked, plain) = watchLines(listOf(item("a", ItemBody.AssistantMessage(marked)), item("u", ItemBody.UserMessage(marked)), item("p", ItemBody.AssistantMessage("All of it"))))
        assertEquals("Done\nAll of it", reply.text)
        assertEquals(listOf("Done", "All of it"), reply.pieces.map(::textOf))
        assertEquals(marked, asked.text)
        assertTrue(asked.pieces.isEmpty() && plain.pieces.isEmpty())
        assertEquals("notes.md", watchLines(listOf(item("f", ItemBody.UserMessage("[notes.md](</d/attached/t/notes.md> \"2 KB\")")))).single().text)
    }

    private fun textOf(piece: Piece): String = when (val block = piece.block) {
        is MdBlock.Heading -> block.text.text
        is MdBlock.Paragraph -> block.text.text
        is MdBlock.Item -> block.text.text
        is MdBlock.Code -> block.text
        is MdBlock.Table -> block.rows.joinToString("\n") { row -> row.joinToString("|") { it.text } }
        else -> ""
    }

    private fun all(whole: Whole): List<Piece> = generateSequence(0) { it + 1 }.map(whole::page).run {
        val pages = mutableListOf<WholePage>()
        for (page in this) { pages += page; if (!page.more) break }
        pages
    }.flatMap { it.pieces }

    @Test
    fun the_beginning_of_a_reply_is_cut_where_it_is_too_long() {
        fun begun(source: String, most: Int = 60) = beginning(markdownBlocks(source), most)
        val long = begun("**" + "word ".repeat(40).trim() + "**").single()
        assertEquals("word ".repeat(12).trim() + "…", textOf(long))
        assertEquals(59, (long.block as MdBlock.Paragraph).text.spans.single().end)
        // Code between its lines, a table between its rows, and what comes after as one mark.
        assertEquals(listOf("a\nb\n…"), begun("```\na\nb\nc\nd\n```\nafter").map(::textOf))
        assertEquals(listOf("h\n1\n2\n…"), begun("|h|\n|-|\n|1|\n|2|\n|3|", 72).map(::textOf))
        assertEquals(listOf("one", "two", "three", "…"), begun("one\n\ntwo\n\nthree\n\nfour").map(::textOf))
        assertEquals(listOf("one", "two"), begun("one\n\ntwo").map(::textOf))
        assertEquals(listOf("x".repeat(60) + "…"), begun("```\n" + "x".repeat(90) + "\n```").map(::textOf))
    }

    @Test
    fun what_is_opened_comes_whole_in_pages() {
        val code = (1..2_000).joinToString("\n") { "line $it" }
        val whole = wholeOf(ItemBody.AssistantMessage("# Title\n```kotlin\n$code\n```\n" + "**" + "x".repeat(4_000) + "**"))
        assertEquals("Agent", whole.label)
        assertTrue(whole.page(0).more)
        val pieces = all(whole)
        assertTrue(pieces.all { textOf(it).length <= PIECE_LETTERS })
        assertEquals(code, pieces.filter { it.block is MdBlock.Code }.joinToString("\n", transform = ::textOf))
        // What goes on from the piece before says so, and is set as it was.
        assertEquals(listOf(false, true, true), pieces.takeLast(3).map { it.goesOn })
        assertEquals(4_000, pieces.takeLast(3).sumOf { textOf(it).length })
        assertTrue(pieces.takeLast(3).all { (it.block as MdBlock.Paragraph).text.spans.single().run { start == 0 && style == RichStyle.Bold } })
        // Every page fits in what the Data Layer takes, whatever is in it.
        val worst = wholeOf(ItemBody.ToolCall(tool = "command", title = "x", output = "\u0001\"漢".repeat(40_000)))
        assertTrue(generateSequence(0) { it + 1 }.map(worst::page).take(20).all { it.toBytes().size < 60_000 })
        assertTrue(whole.page(99).pieces.isEmpty())
    }

    @Test
    fun a_call_is_opened_as_the_phone_shows_it() {
        val run = wholeOf(ItemBody.ToolCall(tool = "command", title = "git status", input = """{"command":"git status","description":"See what changed","timeout":5000}""", output = "clean", status = "failed"))
        assertEquals("Command", run.label)
        // The command is there whole: no title says it again.
        assertEquals("", run.page(0).title)
        assertTrue(run.page(0).failed)
        val said = all(run).map(::textOf)
        assertTrue(said.toString(), said.first().startsWith("See what changed") && "git status" in said && "clean" in said)

        val edit = wholeOf(ItemBody.ToolCall(tool = "fileChange", title = "/a/b.rs", input = """{"file_path":"/a/b.rs","old_string":"one\ntwo","new_string":"one\nthree"}"""))
        assertEquals("/a/b.rs", edit.page(0).title)
        val diff = all(edit).single { it.block is MdBlock.Code }
        assertEquals(textOf(diff).split('\n').map { it.take(1) }.joinToString(""), diff.lines)
        assertTrue(diff.lines, '+' in diff.lines && '-' in diff.lines)
        // A long one's lines keep what they are across the pieces.
        val lines = (1..900).joinToString("\n") { if (it % 3 == 0) "+put in $it" else " kept $it" }
        val cut = pieces(MdBlock.Code("diff", lines))
        assertTrue(cut.size > 1)
        assertTrue(cut.all { piece -> textOf(piece).split('\n').map { it[0] } == piece.lines.toList() })

        assertEquals(true, wholeOf(ItemBody.ToolCall(tool = "command", title = "sleep 9", status = "running")).page(0).going)
        val asked = wholeOf(ItemBody.Approval("Bash", "rm -rf build")).page(0)
        assertEquals("Allow Bash?", asked.label)
        assertEquals("rm -rf build", textOf(asked.pieces.single()))
    }
}
