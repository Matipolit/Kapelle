package org.kapelle.android

import org.junit.Assert.assertEquals
import org.junit.Test
import org.kapelle.android.model.Dot
import org.kapelle.android.model.SideRow
import org.kapelle.android.model.dotOf
import org.kapelle.android.model.sidebarRows
import org.kapelle.android.protocol.ModelChoice
import org.kapelle.android.protocol.Project
import org.kapelle.android.protocol.TaskLink
import org.kapelle.android.protocol.ThreadView

class SidebarTest {
    private fun project(id: String, used: Long, scratch: Boolean = false) = Project(id = id, title = id, lastUsedAt = used, scratch = scratch)
    private fun thread(id: String, project: String, state: String, at: Long, needsUser: Boolean = false, task: Boolean = false) =
        ThreadView(id = id, project = project, title = id, model = ModelChoice("c", "m"), permissionMode = "ask", lastActivityAt = at,
            state = state, needsUser = needsUser, task = if (task) TaskLink("parent") else null)

    @Test
    fun rows_are_laid_out_as_the_desktop_lays_them() {
        val projects = listOf(project("a", 1), project("b", 2), project("chats", 3, scratch = true))
        val threads = listOf(
            thread("w1", "a", "working", 10),
            thread("w2", "b", "working", 5, needsUser = true),
            thread("t1", "a", "active", 3),
            thread("t2", "a", "active", 4),
            thread("s1", "a", "settled", 1),
            thread("task", "a", "working", 20, task = true),
        )
        val rows = sidebarRows(projects, threads)
        assertEquals(
            listOf("working", "working:w2", "working:w1", "project:b", "project:a", "thread:t2", "thread:t1", "settled:a"),
            rows.map { it.key },
        )
        assertEquals(2, (rows[0] as SideRow.WorkingHeader).count)
        // Unfolded settled, and a closed project.
        val open = sidebarRows(projects, threads, openSettled = setOf("a"))
        assertEquals("thread:s1", open.last().key)
        val closed = sidebarRows(projects, threads, closedProjects = setOf("a"))
        assertEquals("project:a", closed.last().key)
    }

    @Test
    fun a_filter_keeps_the_threads_that_match_and_opens_their_groups() {
        val projects = listOf(Project(id = "k", title = "Kapelle", lastUsedAt = 2), Project(id = "g", title = "Garden", lastUsedAt = 1))
        fun titled(id: String, project: String, state: String, title: String) = thread(id, project, state, 1).copy(title = title)
        val threads = listOf(
            titled("a", "k", "active", "Fix the usage meter"),
            titled("b", "k", "settled", "Usage of the relay"),
            titled("c", "g", "active", "Plan the beds"),
        )
        // Every word, in any case, in the thread's title or its project's; folds are ignored.
        assertEquals(
            listOf("project:k", "thread:a", "settled:k", "thread:b"),
            sidebarRows(projects, threads, closedProjects = setOf("k"), filter = "USAGE kapelle").map { it.key },
        )
        // A project with no thread that matches is left out.
        assertEquals(listOf("project:g", "thread:c"), sidebarRows(projects, threads, filter = "garden beds").map { it.key })
        assertEquals(emptyList<String>(), sidebarRows(projects, threads, filter = "nothing").map { it.key })
        // Spaces alone are no filter.
        assertEquals(sidebarRows(projects, threads), sidebarRows(projects, threads, filter = "  "))
    }

    @Test
    fun a_dot_for_each_state() {
        assertEquals(Dot.Waiting, dotOf(thread("x", "a", "working", 0, needsUser = true)))
        assertEquals(Dot.Working, dotOf(thread("x", "a", "working", 0)))
        assertEquals(Dot.Active, dotOf(thread("x", "a", "active", 0)))
        assertEquals(Dot.Settled, dotOf(thread("x", "a", "settled", 0)))
    }
}
