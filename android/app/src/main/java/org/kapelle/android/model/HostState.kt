package org.kapelle.android.model

import org.kapelle.android.protocol.Allows
import org.kapelle.android.protocol.BackgroundTask
import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.FileBody
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.ItemBody
import org.kapelle.android.protocol.MachineView
import org.kapelle.android.protocol.Profile
import org.kapelle.android.protocol.Project
import org.kapelle.android.protocol.ProviderInfo
import org.kapelle.android.protocol.QueuedMessage
import org.kapelle.android.protocol.SecretAsk
import org.kapelle.android.protocol.SettingsView
import org.kapelle.android.protocol.SlashCommand
import org.kapelle.android.protocol.ThreadView
import org.kapelle.android.protocol.UsageView

/** How the connection to a host is. */
sealed interface Link {
    data object Idle : Link
    /** Being dialled; `down`: how it was before this try, if it went down and hasn't been back. */
    data class Connecting(val attempt: Int, val down: Retrying? = null) : Link
    data class Online(val hostName: String, val version: String) : Link
    /**
     * Down since `since`; tried again at `at` (milliseconds since the epoch). `stopped`: the host
     * said it stops before it went, as it said.
     */
    data class Retrying(val at: Long, val problem: String, val since: Long = System.currentTimeMillis(), val stopped: HostStop? = null) : Link
    /** The host said no, or answered with another key: not tried again by itself. */
    data class Refused(val reason: String) : Link

    /** That it is down, whether a try is under way or not; null when it isn't, or nobody knows yet. */
    val gone: Retrying? get() = this as? Retrying ?: (this as? Connecting)?.down
}

/** Why a host went that said so: Kapelle there restarts, or was stopped. */
enum class HostStop { Restarting, Stopped }

/** How long a host that restarts is said to be restarting; after that it is just unreachable. */
const val RESTART_SHOWN_MS = 60_000L

/** How long after its connection broke a host is still given what is done here ([HostState.takes]). */
const val SHORT_BREAK_MS = 60_000L

/** The thread shown, with its rows. */
data class ChatState(
    val thread: String,
    /** For a thread not made yet: the project it will be made in. */
    val newIn: String? = null,
    /** Its items have come (`threadOpened`). */
    val loaded: Boolean = false,
    val items: List<Item> = emptyList(),
    val queue: List<QueuedMessage> = emptyList(),
    /** What its agent runs in the background now. */
    val background: List<BackgroundTask> = emptyList(),
    /**
     * What the pickers chose: for a new thread, what its first message goes with; for one that
     * is there, what was asked of the host until its sidebar shows it.
     */
    val picked: Choice? = null,
    /** By target as the chat wrote it: the images its replies show, as the host read them. */
    val images: Map<String, FileBody> = emptyMap(),
    /** The jobs whose output is watched, with what came of it (the last [JOB_OUTPUT_CHARS]). */
    val jobOutputs: Map<String, String> = emptyMap(),
    /** The host left out rows before these: they come as the list is scrolled up to them. */
    val earlier: Boolean = false,
    /** Earlier rows were asked for and haven't come yet. */
    val readingEarlier: Boolean = false,
)

/** A thread's rows: its items with no parent among them (a subagent's items sit under its tool call). */
fun rowsOf(items: List<Item>): List<Item> {
    val ids = items.mapTo(HashSet()) { it.id }
    return items.filter { it.parent == null || it.parent !in ids }
}

/** How much of a watched job's output is kept, as the desktop keeps it. */
const val JOB_OUTPUT_CHARS = 64 * 1024

/** A file the reader shows: asked for, then as the host read it. */
data class Reading(val request: String, val target: String, val opened: Event.FileOpened? = null)

/** A folder being browsed to add a project: on `machine` (`""`: the host itself), as the host listed it. */
data class Browsing(val request: String, val machine: String, val answer: Event.Folders? = null)

data class HostState(
    val host: Host,
    val link: Link = Link.Idle,
    /** Being paired: its link's secret hasn't been taken yet, or was refused. */
    val pairing: Boolean = false,
    /** Its Kapelle's version and what it lets this phone do, as it last said; null: not known. */
    val kapelle: String? = null,
    val allows: Allows? = null,
    /** The sidebar has come at least once; before, [projects] are those of an earlier run ([Seen]). */
    val synced: Boolean = false,
    val projects: List<Project> = emptyList(),
    val threads: List<ThreadView> = emptyList(),
    val scratch: String? = null,
    val settings: SettingsView? = null,
    val providers: List<ProviderInfo> = emptyList(),
    val chat: ChatState? = null,
    /** By thread: the secrets its agent waits for. */
    val secrets: Map<String, List<SecretAsk>> = emptyMap(),
    /** The host's own machine id, as its projects have it. */
    val here: String? = null,
    val machines: List<MachineView> = emptyList(),
    val usage: UsageView? = null,
    /** By project and agent (`null`: not said whose): the commands it takes there, once asked for. */
    val commands: Map<Pair<String, String?>, List<SlashCommand>> = emptyMap(),
    /** The profile the user picked to see; [shownProfile] is the one shown. */
    val profile: String? = null,
    val reading: Reading? = null,
    val browsing: Browsing? = null,
    /** Its profiles as an earlier run saw them, until its settings come. */
    val seenProfiles: List<Profile> = emptyList(),
    /** By item: what was done here with the edits that wait for the user. */
    val edits: Map<String, EditDraft> = emptyMap(),
    /** The threads not made yet whose agents' edits are to be reviewed. */
    val reviewNew: Set<String> = emptySet(),
    /** What is said to it outlasts a broken connection: the next one goes on where it was. */
    val goesOn: Boolean = false,
) {
    /**
     * Whether it takes what is done here now: it is connected, or its connection just broke (or is
     * changed for another) and what is done goes with the next one. After a longer break it might
     * not be what is wanted any more.
     */
    fun takes(now: Long = System.currentTimeMillis()): Boolean = when (link) {
        is Link.Online -> true
        is Link.Connecting, is Link.Retrying -> goesOn && link.gone.let { it == null || now - it.since < SHORT_BREAK_MS }
        Link.Idle, is Link.Refused -> false
    }

    fun thread(id: String): ThreadView? = threads.firstOrNull { it.id == id }
    fun project(id: String): Project? = projects.firstOrNull { it.id == id }

    val profiles get() = settings?.profiles ?: seenProfiles

    /** The profile shown: the one picked if it is there, else the first. */
    val shownProfile get() = resolveProfile(profiles, profile)

    /** The name of the machine `project` is on; `null`: the host itself (or one it doesn't name). */
    fun machineOf(project: Project): String? =
        if (project.machine.isEmpty() || project.machine == here) null else machines.firstOrNull { it.id == project.machine }?.name

    /** How many threads work (a turn, background work, or waiting for the user). */
    val working get() = threads.count { it.state == "working" }

    val anyWorking get() = working > 0

    /** The commands the agent `provider` takes in `project`, as far as they are known. */
    fun commandsOf(project: String, provider: String): List<SlashCommand> =
        commands[project to provider] ?: commands[project to null] ?: emptyList()

    /** What the next message in `thread` goes with: what was picked, else the thread's, else the defaults. */
    fun choice(thread: String): Choice? {
        chat?.takeIf { it.thread == thread }?.picked?.let { return it }
        thread(thread)?.let { return Choice(it.model, it.permissionMode) }
        val defaults = settings ?: return null
        return Choice(defaults.defaultModel, defaults.defaultPermissionMode)
    }
}

/** What is kept of it between runs. */
val HostState.seen get() = Seen(kapelle, allows, projects, profiles)

/** It as the list and the watch have it, without what only its open thread changes: the same while a reply streams. */
val HostState.listed get() = copy(chat = null, secrets = emptyMap(), commands = emptyMap(), reading = null, browsing = null, edits = emptyMap(), reviewNew = emptySet())

/** What `event` changes. */
fun HostState.apply(event: Event): HostState = when (event) {
    is Event.Sidebar -> copy(synced = true, projects = event.projects, threads = event.threads, scratch = event.scratch, here = event.here ?: here).let { next ->
        // A choice the host now shows is its own again.
        val chat = next.chat
        val view = chat?.let { c -> event.threads.firstOrNull { it.id == c.thread } }
        if (chat?.picked != null && view != null && view.model == chat.picked.model && view.permissionMode == chat.picked.mode) next.copy(chat = chat.copy(picked = null)) else next
    }
    is Event.Settings -> copy(settings = event.settings)
    is Event.Providers -> copy(providers = event.providers)
    is Event.ThreadOpened ->
        if (chat?.thread != event.thread) this
        // Watched output starts again from the job's last 64 KiB.
        else copy(edits = edits.stillWaiting(event.items), chat = chat.copy(loaded = true, items = event.items, queue = event.queue, jobOutputs = chat.jobOutputs.mapValues { "" }, earlier = event.earlier, readingEarlier = false))
    // Earlier rows go before the ones shown; a read for a notification is no business of the chat's.
    is Event.ItemsRead -> withChat(event.thread) { chat ->
        if (!chat.readingEarlier) chat
        else {
            val shown = chat.items.mapTo(HashSet()) { it.id }
            chat.copy(items = event.items.filter { it.id !in shown } + chat.items, earlier = event.earlier, readingEarlier = false)
        }
    }
    is Event.ItemRead -> withChat(event.thread) { it.copy(items = it.items.withRead(event.items)) }
    is Event.ItemAdded -> withItem(event.item)
    is Event.ItemChanged -> withItem(event.item).copy(edits = edits.stillWaiting(listOf(event.item)))
    is Event.Proposal -> edits[event.item]?.let { copy(edits = edits + (event.item to it.take(event))) } ?: this
    is Event.TextAppended -> withChat(event.thread) { chat ->
        val at = chat.items.indexOfFirst { it.id == event.item }
        if (at < 0) chat
        else {
            val item = chat.items[at]
            val body = when (val b = item.body) {
                is ItemBody.AssistantMessage -> b.copy(text = b.text + event.delta)
                is ItemBody.Reasoning -> b.copy(text = b.text + event.delta)
                else -> b
            }
            chat.copy(items = chat.items.replaced(at, item.copy(body = body)))
        }
    }
    is Event.QueueChanged -> withChat(event.thread) { it.copy(queue = event.queue) }
    is Event.Background -> withChat(event.thread) { it.copy(background = event.tasks) }
    is Event.Secrets -> copy(secrets = if (event.asks.isEmpty()) secrets - event.thread else secrets + (event.thread to event.asks))
    is Event.Usage -> copy(usage = event.usage)
    is Event.Commands -> copy(commands = commands + ((event.project to event.provider) to event.commands))
    is Event.Machines -> copy(machines = event.machines)
    is Event.Folders -> if (browsing?.request == event.request) copy(browsing = browsing.copy(answer = event)) else this
    is Event.FileOpened -> if (reading?.request == event.request) copy(reading = reading.copy(opened = event)) else this
    is Event.ImageRead -> withChat(event.thread ?: "") { it.copy(images = it.images + (event.target to event.body)) }
    is Event.JobOutput -> withChat(event.thread) { chat ->
        val before = chat.jobOutputs[event.job] ?: return@withChat chat
        chat.copy(jobOutputs = chat.jobOutputs + (event.job to (before + event.text).takeLast(JOB_OUTPUT_CHARS)))
    }
    is Event.SendFailed, is Event.Problem, is Event.Notify, is Event.Stopping, is Event.Other -> this
}

private inline fun HostState.withChat(thread: String, change: (ChatState) -> ChatState): HostState {
    val chat = chat ?: return this
    if (chat.thread != thread) return this
    return copy(chat = change(chat))
}

/**
 * `item` in its place in the thread shown, or at its end: one that is added may be there already
 * (sent again after a reconnect), and one that changed may not have come yet.
 */
private fun HostState.withItem(item: Item): HostState = withChat(item.thread) { chat ->
    val at = chat.items.indexOfFirst { it.id == item.id }
    chat.copy(items = if (at >= 0) chat.items.replaced(at, item) else chat.items + item)
}

/**
 * These with `read`, an item and those right under it, in place of what was there of them. The
 * item is shown already, or was let go since (its thread opened anew): then nothing changes. New
 * ones go right after it, so that the last item stays the last.
 */
internal fun List<Item>.withRead(read: List<Item>): List<Item> {
    val item = read.firstOrNull() ?: return this
    if (none { it.id == item.id }) return this
    val byId = read.associateBy { it.id }
    val shown = mapTo(HashSet()) { it.id }
    return flatMap { old ->
        val now = byId[old.id] ?: old
        // Those not shown yet, in their order, under the item they are under.
        if (old.id == item.id) listOf(now) + read.filter { it.id !in shown } else listOf(now)
    }
}

private fun <T> List<T>.replaced(at: Int, value: T): List<T> = toMutableList().also { it[at] = value }
