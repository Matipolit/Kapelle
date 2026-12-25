package org.kapelle.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Test
import org.kapelle.android.model.Drafts
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostState
import org.kapelle.android.model.Task
import org.kapelle.android.model.TaskState
import org.kapelle.android.model.ThreadRef
import org.kapelle.android.model.asksUnder
import org.kapelle.android.model.tasksOf
import org.kapelle.android.model.tokens
import org.kapelle.android.model.turnTime
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.ItemBody
import org.kapelle.android.protocol.ModelChoice
import org.kapelle.android.protocol.TaskLink
import org.kapelle.android.protocol.ThreadView
import java.time.LocalDateTime
import java.time.ZoneId

/** Tasks handed to other agents, and what the thread screen keeps and says beside its rows. */
class TasksTest {
    private fun task(id: String, item: String?, state: String = "active", needsUser: Boolean = false, ended: String? = null, parent: String = "t") =
        ThreadView(id = id, project = "p", title = id, model = ModelChoice("codex", "x"), permissionMode = "ask", state = state, needsUser = needsUser, task = TaskLink(parent, id, item, ended))

    @Test
    fun a_threads_tasks_are_found_by_the_calls_that_started_them() {
        val state = HostState(
            Host("h", "k"),
            threads = listOf(
                task("asks", "c1", state = "working", needsUser = true),
                task("runs", "c2", state = "working"),
                task("done", "c3", ended = "done"),
                task("stopped", "c4", ended = "stopped"),
                task("unplaced", null),
                task("another's", "c5", parent = "u"),
            ),
        )
        assertEquals(
            mapOf("c1" to Task("asks", TaskState.Waiting), "c2" to Task("runs", TaskState.Running), "c3" to Task("done", TaskState.Done), "c4" to Task("stopped", TaskState.Stopped)),
            state.tasksOf("t"),
        )
    }

    @Test
    fun what_a_subagent_asks_is_found_however_deep_until_it_is_answered() {
        fun item(id: String, parent: String?, body: ItemBody) = Item(id = id, thread = "t", parent = parent, body = body)
        val children = listOf(
            item("inner", "call", ItemBody.ToolCall(tool = "subagent")),
            item("asked", "inner", ItemBody.Approval("Bash", "ls")),
            item("answered", "call", ItemBody.Approval("Bash", "ls", "allowed")),
        ).groupBy { it.parent }
        assertEquals(listOf("asked"), asksUnder("call") { children[it] ?: emptyList() }.map { it.id })
    }

    @Test
    fun a_draft_is_found_again_and_so_is_the_new_thread_it_was_typed_for() {
        val drafts = Drafts()
        val first = drafts.newThread("host p") { false }
        drafts[ThreadRef("h", first)] = "half a thought"
        assertEquals(first, drafts.newThread("host p") { false })
        assertEquals("half a thought", drafts[ThreadRef("h", first)])
        assertEquals("another computer's", "", drafts[ThreadRef("other", first)])
        assertNotEquals(first, drafts.newThread("host q") { false })
        // Sent to, it is a thread like any other.
        assertNotEquals(first, drafts.newThread("host p") { it == first })
        drafts[ThreadRef("h", first)] = ""
        assertEquals("", drafts[ThreadRef("h", first)])
    }

    @Test
    fun a_turns_time_says_its_day_unless_it_is_today() {
        val zone = ZoneId.of("Europe/Warsaw")
        fun ms(at: String) = LocalDateTime.parse(at).atZone(zone).toInstant().toEpochMilli()
        val now = ms("2026-12-23T00:30:00")
        assertEquals("00:05", turnTime(ms("2026-12-23T00:05:00"), now, zone))
        assertEquals("Tue 23:59", turnTime(ms("2026-12-22T23:59:00"), now, zone))
        assertEquals("1 Dec 14:02", turnTime(ms("2026-12-01T14:02:00"), now, zone))
        assertEquals("31 Dec 2025 08:00", turnTime(ms("2025-12-31T08:00:00"), now, zone))
        assertEquals("", turnTime(0, now, zone))
    }

    @Test
    fun tokens_are_counted_short() {
        assertEquals(listOf("950", "62k", "1.2M"), listOf(950L, 62_400L, 1_200_000L).map(::tokens))
    }
}
