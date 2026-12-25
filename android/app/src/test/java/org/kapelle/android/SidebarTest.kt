package org.kapelle.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.kapelle.android.model.Dot
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostState
import org.kapelle.android.model.HostStop
import org.kapelle.android.model.Link
import org.kapelle.android.model.SideRow
import org.kapelle.android.model.dotOf
import org.kapelle.android.model.foldKey
import org.kapelle.android.model.listRows
import org.kapelle.android.protocol.Allows
import org.kapelle.android.protocol.ModelChoice
import org.kapelle.android.protocol.Profile
import org.kapelle.android.protocol.Project
import org.kapelle.android.protocol.TaskLink
import org.kapelle.android.protocol.ThreadView
import org.kapelle.android.ui.allowsText
import org.kapelle.android.ui.reachText
import org.kapelle.android.ui.whyAway

class SidebarTest {
    private fun project(id: String, used: Long, scratch: Boolean = false) = Project(id = id, title = id, lastUsedAt = used, scratch = scratch)
    private fun thread(id: String, project: String, state: String, at: Long, needsUser: Boolean = false, task: Boolean = false) =
        ThreadView(id = id, project = project, title = id, model = ModelChoice("c", "m"), permissionMode = "ask", lastActivityAt = at,
            state = state, needsUser = needsUser, task = if (task) TaskLink("parent") else null)

    private val online = Link.Online("", "0.10.6")

    private fun computer(name: String, projects: List<Project>, threads: List<ThreadView>, link: Link = online) =
        HostState(Host(name, name.lowercase()), link = link, synced = true, projects = projects, threads = threads)

    /** The rows of the only computer paired: nothing in them says there could be others. */
    private fun rows(projects: List<Project>, threads: List<ThreadView>, closedProjects: Set<String> = emptySet(), openSettled: Set<String> = emptySet(), filter: String = ""): List<SideRow> {
        fun folds(all: Set<String>) = all.mapTo(HashSet()) { foldKey("laptop", it) }
        val rows = listRows(listOf(computer("laptop", projects, threads)), folds(closedProjects), folds(openSettled), filter)
        assertTrue(rows.all { it.computer == null && !it.away })
        return rows.map { it.row }
    }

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
        val rows = rows(projects, threads)
        assertEquals(
            listOf("working", "working:w2", "working:w1", "project:b", "project:a", "thread:t2", "thread:t1", "settled:a"),
            rows.map { it.key },
        )
        assertEquals(2, (rows[0] as SideRow.WorkingHeader).count)
        // Unfolded settled, and a closed project.
        val open = rows(projects, threads, openSettled = setOf("a"))
        assertEquals("thread:s1", open.last().key)
        val closed = rows(projects, threads, closedProjects = setOf("a"))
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
            rows(projects, threads, closedProjects = setOf("k"), filter = "USAGE kapelle").map { it.key },
        )
        // A project with no thread that matches is left out.
        assertEquals(listOf("project:g", "thread:c"), rows(projects, threads, filter = "garden beds").map { it.key })
        assertEquals(emptyList<String>(), rows(projects, threads, filter = "nothing").map { it.key })
        // Spaces alone are no filter.
        assertEquals(rows(projects, threads), rows(projects, threads, filter = "  "))
    }

    @Test
    fun several_computers_are_a_section_each_with_what_works_on_top() {
        // The same ids and titles on both.
        val laptop = computer("laptop", listOf(project("a", 1)), listOf(thread("w", "a", "working", 9), thread("t", "a", "active", 3)))
        val pc = computer("PC", listOf(project("a", 1), project("b", 5)), listOf(thread("w", "a", "working", 2, needsUser = true), thread("s", "a", "settled", 1)))
        val rows = listRows(listOf(laptop, pc))
        assertEquals(
            listOf(
                "/working", "pc/working:w", "laptop/working:w",
                "laptop/computer", "laptop/project:a", "laptop/thread:t",
                "pc/computer", "pc/project:b", "pc/project:a", "pc/settled:a",
            ),
            rows.map { it.key },
        )
        assertEquals(listOf(null, "PC", "laptop"), rows.take(3).map { it.computer })
        assertEquals(2, (rows[0].row as SideRow.WorkingHeader).count)
        // What is folded on one isn't on the other.
        val folded = listRows(listOf(laptop, pc), closedProjects = setOf(foldKey("laptop", "a")), openSettled = setOf(foldKey("pc", "a")))
        assertFalse("laptop/thread:t" in folded.map { it.key })
        assertTrue("pc/thread:s" in folded.map { it.key })
    }

    @Test
    fun one_that_cant_be_reached_keeps_its_section_and_nothing_works_there() {
        val laptop = computer("laptop", listOf(project("a", 1)), listOf(thread("w", "a", "working", 9)))
        val down = Link.Retrying(0, "no answer")
        val pc = computer("PC", listOf(project("a", 1)), listOf(thread("w", "a", "working", 2, needsUser = true)), down)
        val rows = listRows(listOf(laptop, pc))
        assertEquals(listOf("/working", "laptop/working:w", "laptop/computer", "laptop/project:a", "pc/computer", "pc/project:a", "pc/thread:w"), rows.map { it.key })
        assertEquals(setOf("pc"), rows.filter { it.away }.map { it.host }.toSet())
        assertEquals(Dot.Active, dotOf((rows.last().row as SideRow.ThreadRow).thread))
        // Neither does a try under way change that, nor its order.
        assertEquals(rows, listRows(listOf(laptop, pc.copy(link = Link.Connecting(4, down)))))
        // Never reached since the app started: its projects as last seen, greyed until it says them.
        val unseen = pc.copy(link = Link.Connecting(1), synced = false, threads = emptyList())
        assertEquals(listOf("pc/computer" to true, "pc/project:a" to true), listRows(listOf(laptop, unseen)).filter { it.host == "pc" }.map { it.key to it.away })
        // The only computer there is stays as it was: its banner says it is away.
        assertEquals(listOf("/working", "pc/working:w", "pc/project:a"), listRows(listOf(pc)).map { it.key })
    }

    @Test
    fun sections_with_nothing_to_show_say_so_or_are_left_out_of_a_filter() {
        val laptop = computer("laptop", listOf(project("a", 1)), listOf(thread("t", "a", "active", 9)))
        val empty = computer("PC", emptyList(), emptyList())
        assertEquals(listOf("pc/computer", "pc/none"), listRows(listOf(laptop, empty)).filter { it.host == "pc" }.map { it.key })
        assertEquals(listOf("laptop/computer", "laptop/project:a", "laptop/thread:t"), listRows(listOf(laptop, empty), filter = "t").map { it.key })
        assertEquals(emptyList<String>(), listRows(listOf(laptop, empty), filter = "nothing").map { it.key })
    }

    @Test
    fun each_section_shows_the_profile_picked_there() {
        fun of(name: String, picked: String?) = computer(name, listOf(project("a", 2), project("b", 1).copy(profile = "home")), emptyList())
            .copy(seenProfiles = listOf(Profile("work", "Work"), Profile("home", "Home")), profile = picked)
        assertEquals(
            listOf("laptop/computer", "laptop/project:a", "pc/computer", "pc/project:b"),
            listRows(listOf(of("laptop", null), of("PC", "home"))).map { it.key },
        )
    }

    @Test
    fun a_section_says_how_its_computer_is_reached() {
        val pc = computer("PC", emptyList(), emptyList())
        fun said(link: Link) = reachText(pc.copy(link = link), now = 1_000)
        assertEquals("connected", said(online))
        assertEquals("connecting…", said(Link.Connecting(1)))
        val down = Link.Retrying(5, "no answer", since = 0)
        assertEquals("not reachable" to "no answer", said(down) to whyAway(pc.copy(link = down)))
        assertEquals("not reachable" to "no answer", said(Link.Connecting(2, down)) to whyAway(pc.copy(link = Link.Connecting(2, down))))
        assertEquals("restarting…", said(down.copy(stopped = HostStop.Restarting)))
        assertEquals("not reachable", reachText(pc.copy(link = down.copy(stopped = HostStop.Restarting)), now = 10 * 60_000))
        assertEquals("refused" to "no", said(Link.Refused("no")) to whyAway(pc.copy(link = Link.Refused("no"))))
    }

    @Test
    fun a_computers_row_says_what_it_lets_this_phone_do() {
        val pc = computer("PC", emptyList(), emptyList()).copy(kapelle = "0.10.6")
        assertEquals("It lets this phone: see and steer threads · add projects there", allowsText(pc.copy(allows = Allows(steer = true, projects = true))))
        assertEquals("It lets this phone: use its files and commands", allowsText(pc.copy(allows = Allows(files = true))))
        assertEquals("It lets this phone do nothing yet; turn it on there.", allowsText(pc.copy(allows = Allows())))
        assertEquals("It runs Kapelle 0.8.14, which doesn't say what it lets this phone do.", allowsText(pc.copy(kapelle = "0.8.14")))
        assertEquals("What it lets this phone do is known once it is reached.", allowsText(pc.copy(kapelle = null)))
    }

    @Test
    fun a_dot_for_each_state() {
        assertEquals(Dot.Waiting, dotOf(thread("x", "a", "working", 0, needsUser = true)))
        assertEquals(Dot.Working, dotOf(thread("x", "a", "working", 0)))
        assertEquals(Dot.Active, dotOf(thread("x", "a", "active", 0)))
        assertEquals(Dot.Settled, dotOf(thread("x", "a", "settled", 0)))
    }
}
