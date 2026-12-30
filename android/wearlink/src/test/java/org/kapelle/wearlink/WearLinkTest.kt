package org.kapelle.wearlink

import org.junit.Assert.assertEquals
import org.junit.Test

class WearLinkTest {
    @Test
    fun what_goes_between_them_round_trips() {
        val state = WatchState(
            host = "laptop",
            hostKey = "ab",
            connected = true,
            at = 5,
            away = listOf("PC"),
            threads = listOf(
                WatchThread("t1", "Fix it", "kapelle", ThreadState.Waiting, WatchAsk.Question("q", "Which?", listOf("A", "B"))),
                WatchThread("t2", "Plan", "garden", ThreadState.Working, WatchAsk.Approval("a", "Bash", "rm -rf build"), computer = "PC"),
                WatchThread("t3", "Chat", "Chats", ThreadState.Idle),
            ),
        )
        assertEquals(state, state.toBytes().read<WatchState>())
        val lines = ThreadLines("t1", listOf(Line(LineKind.User, "hi"), Line(LineKind.Agent, "hello")), problem = null)
        assertEquals(lines, lines.toBytes().read<ThreadLines>())
        val pieces = listOf(
            Piece(MdBlock.Heading(LABEL, Rich("Output"))),
            Piece(MdBlock.Item("•", Rich("bold", listOf(RichSpan(0, 4, RichStyle.Bold))), depth = 1, quoted = true)),
            Piece(MdBlock.Code("diff", "+a\n-b"), goesOn = true, lines = "+-"),
            Piece(MdBlock.Table(listOf(listOf(Rich("a"), Rich("b"))))),
            Piece(MdBlock.Rule()),
        )
        val page = WholePage("Command", "ls", failed = true, going = true, pieces = pieces, more = true)
        assertEquals(page, page.toBytes().read<WholePage>())
        val set = ThreadLines("t1", listOf(Line(LineKind.Agent, "Output", "i", pieces)))
        assertEquals(set, set.toBytes().read<ThreadLines>())
        assertEquals(WatchLook("ab.t1", "i", 2), WatchLook("ab.t1", "i", 2).toBytes().read<WatchLook>())
        val action = WatchAction("ab", "t1", ActionKind.Answer, item = "q", question = "Which?", options = listOf("A", "B"), text = "A")
        assertEquals(action, action.toBytes().read<WatchAction>())
        assertEquals(Done(false, "no"), Done(false, "no").toBytes().read<Done>())
    }

    @Test
    fun a_thread_says_its_computer_and_the_list_what_cant_be_reached() {
        val thread = WatchThread("t", "T", "garden", ThreadState.Idle)
        assertEquals("garden", thread.place)
        assertEquals("PC · garden", thread.copy(computer = "PC").place)
        assertEquals("PC", thread.copy(computer = "PC", project = "").place)
        val state = WatchState(host = "Kapelle", hostKey = "ab", connected = true)
        assertEquals(null, state.trouble)
        assertEquals("PC, lab not reachable", state.copy(away = listOf("PC", "lab")).trouble)
        assertEquals("Not connected", state.copy(connected = false).trouble)
        assertEquals(null, WatchState().trouble)
    }

    @Test
    fun an_older_phone_is_still_read() {
        val read = """{"host":"laptop","hostKey":"ab","connected":true,"at":1,"threads":[{"id":"t","title":"T","project":"p","state":"idle"}]}""".toByteArray().read<WatchState>()
        assertEquals("p", read.threads.single().place)
        assertEquals(null, read.trouble)
        // Its lines can't be opened; one that is asked says that it can't.
        assertEquals(Line(LineKind.Tool, "ls"), """{"thread":"t","lines":[{"kind":"tool","text":"ls"}]}""".toByteArray().read<ThreadLines>().lines.single())
        assertEquals("Update it.", Done(false, "Update it.").toBytes().read<WholePage>().problem)
    }

    @Test
    fun a_newer_phone_is_still_read() {
        val read = """{"host":"laptop","connected":true,"at":1,"later":1,"threads":[{"id":"t","title":"T","project":"p","state":"idle","more":2}]}""".toByteArray().read<WatchState>()
        assertEquals("T", read.threads.single().title)
    }
}
