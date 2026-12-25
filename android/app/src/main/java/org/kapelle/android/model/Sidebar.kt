package org.kapelle.android.model

import org.kapelle.android.protocol.Project
import org.kapelle.android.protocol.ThreadView

/** A row of the sidebar, as the desktop's `view::sidebar` lays them out. */
sealed interface SideRow {
    val key: String

    /** A computer's section begins: only with several. */
    data object Computer : SideRow {
        override val key get() = "computer"
    }
    /** Under the header of a computer that has no project in the profile shown. */
    data object NoProjects : SideRow {
        override val key get() = "none"
    }
    data class WorkingHeader(val count: Int) : SideRow {
        override val key get() = "working"
    }
    /** A working thread in the section on top, its project named under it. */
    data class Working(val thread: ThreadView, val project: Project) : SideRow {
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
 * One computer's rows: its working threads, for the top; then each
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
private fun sectionRows(projects: List<Project>, threads: List<ThreadView>, closedProjects: Set<String>, openSettled: Set<String>, filter: String): Pair<List<SideRow.Working>, List<SideRow>> {
    val words = filter.lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }
    val filtering = words.isNotEmpty()
    val shown = threads.filter { it.task == null }.filter { t ->
        if (!filtering) return@filter true
        val title = t.title.lowercase()
        val projectTitle = projects.firstOrNull { it.id == t.project }?.title?.lowercase() ?: ""
        words.all { it in title || it in projectTitle }
    }
    val newestFirst = compareByDescending<ThreadView> { it.lastActivityAt }.thenBy { it.id }
    val working = shown.filter { it.state == "working" }.mapNotNull { t -> projects.firstOrNull { it.id == t.project }?.let { SideRow.Working(t, it) } }
    val rows = mutableListOf<SideRow>()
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
    return working to rows
}

/** Whether a computer can be reached now. */
enum class Reach {
    /** On the first try: not known yet. */
    Connecting,
    Connected,
    /** Tried again by itself, or let go; it isn't there now. */
    Away,
}

val HostState.reach: Reach get() = when (val link = link) {
    is Link.Online -> Reach.Connected
    // A try after it went down says nothing new until it succeeds.
    is Link.Connecting -> if (link.down == null) Reach.Connecting else Reach.Away
    is Link.Retrying, is Link.Refused, Link.Idle -> Reach.Away
}

/** A row of the list over every computer, with whose it is: two of them may have a thread of one id. */
data class ListRow(
    /** The computer's key; empty for the header of what works on any. */
    val host: String,
    val row: SideRow,
    /** The computer's name, with several. */
    val computer: String? = null,
    /** It can't be reached, or hasn't said yet what it has: nothing of it can be opened. */
    val away: Boolean = false,
) {
    val key get() = "$host/${row.key}"
}

/** What of a computer is folded, by `key/project`. */
fun foldKey(host: String, project: String) = "$host/$project"

/**
 * The computers as their threads are listed: with several, nothing is said to work or wait on one
 * that can't be reached, as nobody knows (the desktop's `sections`).
 */
fun knownThreads(computers: List<HostState>): List<HostState> =
    if (computers.size < 2) computers
    else computers.map { state ->
        if (state.reach != Reach.Away) state
        else state.copy(threads = state.threads.map { if (it.state == "working") it.copy(state = "active", needsUser = false) else it })
    }

/**
 * The list over `computers`, each in the profile picked there: what works on any of them first,
 * those that wait for the user before the others; then a section for each. With one there is no
 * header. A filter leaves out the sections with no match.
 */
fun listRows(computers: List<HostState>, closedProjects: Set<String> = emptySet(), openSettled: Set<String> = emptySet(), filter: String = ""): List<ListRow> {
    val several = computers.size > 1
    val working = mutableListOf<Pair<ListRow, ThreadView>>()
    val sections = mutableListOf<ListRow>()
    for (state in knownThreads(computers)) {
        val key = state.host.key
        val name = state.host.name.takeIf { several }
        val away = several && (state.reach == Reach.Away || !state.synced)
        fun folds(all: Set<String>) = all.filter { it.startsWith("$key/") }.mapTo(HashSet()) { it.removePrefix("$key/") }
        val (projects, threads) = inProfile(state.projects, state.threads, state.profiles, state.shownProfile)
        val (theirs, rest) = sectionRows(projects, threads, folds(closedProjects), folds(openSettled), filter)
        working += theirs.map { ListRow(key, it, name, away) to it.thread }
        if (several) {
            if (filter.isNotBlank() && rest.isEmpty()) continue
            sections += ListRow(key, SideRow.Computer, name, away)
            if (rest.isEmpty() && state.synced) sections += ListRow(key, SideRow.NoProjects, name, away)
        }
        sections += rest.map { ListRow(key, it, name, away) }
    }
    if (working.isEmpty()) return sections
    working.sortWith(compareBy<Pair<ListRow, ThreadView>> { !it.second.needsUser }.thenByDescending { it.second.lastActivityAt }.thenBy { it.second.id })
    return listOf(ListRow("", SideRow.WorkingHeader(working.size))) + working.map { it.first } + sections
}
