package org.kapelle.android.model

import org.kapelle.android.protocol.Project
import org.kapelle.android.protocol.ThreadView

/** A row of the sidebar, as the desktop's `view::sidebar` lays them out. */
sealed interface SideRow {
    val key: String

    data class WorkingHeader(val count: Int) : SideRow {
        override val key get() = "working"
    }
    /** A working thread in the section on top, its project named under it. */
    data class Working(val thread: ThreadView, val project: Project?) : SideRow {
        override val key get() = "working:${thread.id}"
    }
    data class ProjectRow(val project: Project, val open: Boolean) : SideRow {
        override val key get() = "project:${project.id}"
    }
    data class ThreadRow(val thread: ThreadView) : SideRow {
        override val key get() = "thread:${thread.id}"
    }
    data class SettledHeader(val project: String, val count: Int, val open: Boolean) : SideRow {
        override val key get() = "settled:$project"
    }
    data class Settled(val thread: ThreadView) : SideRow {
        override val key get() = "thread:${thread.id}"
    }
}

/** How a thread is, for its dot. */
enum class Dot { Waiting, Working, Failed, Active, Settled }

fun dotOf(thread: ThreadView): Dot = when {
    thread.state == "working" && thread.needsUser -> Dot.Waiting
    thread.state == "working" -> Dot.Working
    thread.failed -> Dot.Failed
    thread.state == "settled" -> Dot.Settled
    else -> Dot.Active
}

/**
 * Working threads on top (those waiting for the user first), then each
 * project, most recently used first, with its active threads and its
 * settled ones folded under "Settled". Tasks are shown in their parents,
 * not here; scratch only while it has chats. Projects are open and
 * "Settled" groups closed unless listed.
 *
 * With words in `filter`, only the threads whose title or project's title
 * holds every one of them (in any case) are listed, every group with one
 * open whatever is folded, and projects without one left out, as the
 * desktop's filter does.
 */
fun sidebarRows(projects: List<Project>, threads: List<ThreadView>, closedProjects: Set<String> = emptySet(), openSettled: Set<String> = emptySet(), filter: String = ""): List<SideRow> {
    val words = filter.lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }
    val filtering = words.isNotEmpty()
    val shown = threads.filter { it.task == null }.filter { t ->
        if (!filtering) return@filter true
        val title = t.title.lowercase()
        val projectTitle = projects.firstOrNull { it.id == t.project }?.title?.lowercase() ?: ""
        words.all { it in title || it in projectTitle }
    }
    val newestFirst = compareByDescending<ThreadView> { it.lastActivityAt }.thenBy { it.id }
    val rows = mutableListOf<SideRow>()
    val working = shown.filter { t -> t.state == "working" && projects.any { it.id == t.project } }
        .sortedWith(newestFirst).sortedBy { !it.needsUser }
    if (working.isNotEmpty()) {
        rows += SideRow.WorkingHeader(working.size)
        working.forEach { t -> rows += SideRow.Working(t, projects.firstOrNull { it.id == t.project }) }
    }
    for (project in projects.sortedWith(compareByDescending<Project> { it.lastUsedAt }.thenBy { it.id })) {
        if ((project.scratch || filtering) && shown.none { it.project == project.id }) continue
        val open = filtering || project.id !in closedProjects
        rows += SideRow.ProjectRow(project, open)
        if (!open) continue
        val mine = shown.filter { it.project == project.id }.sortedWith(newestFirst)
        mine.filter { it.state == "active" }.forEach { rows += SideRow.ThreadRow(it) }
        val settled = mine.filter { it.state == "settled" }
        if (settled.isNotEmpty()) {
            val unfolded = filtering || project.id in openSettled
            rows += SideRow.SettledHeader(project.id, settled.size, unfolded)
            if (unfolded) settled.forEach { rows += SideRow.Settled(it) }
        }
    }
    return rows
}
