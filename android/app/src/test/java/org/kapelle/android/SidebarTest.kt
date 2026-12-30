package org.kapelle.android

import java.io.File
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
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

    @Serializable data class Case(
        val about: String, val computers: List<CaseComputer>, val closed: List<String> = emptyList(), val openSettled: List<String> = emptyList(),
        val filter: String = "", val rows: List<String>,
    )
    @Serializable data class CaseComputer(val name: String, val away: Boolean = false, val projects: List<CaseProject>, val threads: List<CaseThread>)
    @Serializable data class CaseProject(val id: String, val title: String? = null, val used: Long, val scratch: Boolean = false)
    @Serializable data class CaseThread(
        val id: String, val title: String? = null, val project: String, val state: String, val at: Long, val needsUser: Boolean = false, val task: Boolean = false,
    )

    /** The desktop's own tests read the same cases (`window/sidebar.rs`): neither list can go its own way. */
    @Test
    fun rows_are_laid_out_as_the_desktop_lays_them() {
        val cases = Json.decodeFromString<List<Case>>(File("../../crates/core/tests/fixtures/sidebar.json").readText())
        assertTrue(cases.isNotEmpty())
        for (case in cases) {
            val computers = case.computers.map { with ->
                computer(
                    with.name,
                    with.projects.map { project(it.id, it.used, it.scratch).copy(title = it.title ?: it.id) },
                    with.threads.map { thread(it.id, it.project, it.state, it.at, it.needsUser, it.task).copy(title = it.title ?: it.id) },
                    if (with.away) Link.Retrying(0, "no answer") else online,
                )
            }
            fun folds(all: List<String>) = computers.flatMap { computer -> all.map { foldKey(computer.host.key, it) } }.toSet()
            val names = computers.associate { it.host.key to it.host.name }
            val said = listRows(computers, folds(case.closed), folds(case.openSettled), case.filter).map {
                val row = it.row
                if (row is SideRow.WorkingHeader) "working ${row.count}"
                else "${names[it.host]}/${row.key}${if (row is SideRow.SettledHeader) " ${row.count}" else ""}${if (it.away) " away" else ""}"
            }
            assertEquals(case.about, case.rows, said)
        }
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
