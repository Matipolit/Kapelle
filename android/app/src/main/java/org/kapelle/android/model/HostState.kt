package org.kapelle.android.model

import org.kapelle.android.protocol.BackgroundTask
import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.ItemBody
import org.kapelle.android.protocol.Project
import org.kapelle.android.protocol.ProviderInfo
import org.kapelle.android.protocol.QueuedMessage
import org.kapelle.android.protocol.SecretAsk
import org.kapelle.android.protocol.SettingsView
import org.kapelle.android.protocol.ThreadView

/** How the connection to a host is. */
sealed interface Link {
    data object Idle : Link
    data class Connecting(val attempt: Int) : Link
    data class Online(val hostName: String, val version: String) : Link
    /** Down since `since`; tried again at `at` (milliseconds since the epoch). */
    data class Retrying(val at: Long, val problem: String, val since: Long = System.currentTimeMillis()) : Link
    /** The host said no, or answered with another key: not tried again by itself. */
    data class Refused(val reason: String) : Link
}

/** The thread shown, with its rows. */
data class ChatState(
    val thread: String,
    /** For a thread not made yet: the project it will be made in. */
    val newIn: String? = null,
    /** Its items have come (`threadOpened`). */
    val loaded: Boolean = false,
    val items: List<Item> = emptyList(),
    val queue: List<QueuedMessage> = emptyList(),
    val background: List<BackgroundTask> = emptyList(),
    /**
     * What the pickers chose: for a new thread, what its first message goes with; for one that
     * is there, what was asked of the host until its sidebar shows it.
     */
    val picked: Choice? = null,
)

data class HostState(
    val host: Host,
    val link: Link = Link.Idle,
    /** Connecting with a pairing secret, not welcomed yet. */
    val pairing: Boolean = false,
    /** The sidebar has come at least once. */
    val synced: Boolean = false,
    val projects: List<Project> = emptyList(),
    val threads: List<ThreadView> = emptyList(),
    val scratch: String? = null,
    val settings: SettingsView? = null,
    val providers: List<ProviderInfo> = emptyList(),
    val chat: ChatState? = null,
    /** By thread: the secrets its agent waits for. */
    val secrets: Map<String, List<SecretAsk>> = emptyMap(),
) {
    fun thread(id: String): ThreadView? = threads.firstOrNull { it.id == id }
    fun project(id: String): Project? = projects.firstOrNull { it.id == id }

    /** A thread works (a turn, background work, or waiting for the user). */
    val anyWorking get() = threads.any { it.state == "working" }

    /** What the next message in `thread` goes with: what was picked, else the thread's, else the defaults. */
    fun choice(thread: String): Choice? {
        chat?.takeIf { it.thread == thread }?.picked?.let { return it }
        thread(thread)?.let { return Choice(it.model, it.permissionMode) }
        val defaults = settings ?: return null
        return Choice(defaults.defaultModel, defaults.defaultPermissionMode)
    }
}

/** What `event` changes. */
fun HostState.apply(event: Event): HostState = when (event) {
    is Event.Sidebar -> copy(synced = true, projects = event.projects, threads = event.threads, scratch = event.scratch).let { next ->
        // A choice the host now shows is its own again.
        val chat = next.chat
        val view = chat?.let { c -> event.threads.firstOrNull { it.id == c.thread } }
        if (chat?.picked != null && view != null && view.model == chat.picked.model && view.permissionMode == chat.picked.mode) next.copy(chat = chat.copy(picked = null)) else next
    }
    is Event.Settings -> copy(settings = event.settings)
    is Event.Providers -> copy(providers = event.providers)
    is Event.ThreadOpened ->
        if (chat?.thread != event.thread) this
        else copy(chat = chat.copy(loaded = true, items = event.items, queue = event.queue))
    is Event.ItemAdded -> withChat(event.item.thread) { chat ->
        // An item that is already there (sent again after a reconnect) is replaced.
        val at = chat.items.indexOfFirst { it.id == event.item.id }
        if (at >= 0) chat.copy(items = chat.items.replaced(at, event.item)) else chat.copy(items = chat.items + event.item)
    }
    is Event.ItemChanged -> withChat(event.item.thread) { chat ->
        val at = chat.items.indexOfFirst { it.id == event.item.id }
        if (at >= 0) chat.copy(items = chat.items.replaced(at, event.item)) else chat.copy(items = chat.items + event.item)
    }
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
    is Event.SendFailed, is Event.Problem, is Event.Notify, is Event.Other -> this
}

private inline fun HostState.withChat(thread: String, change: (ChatState) -> ChatState): HostState {
    val chat = chat ?: return this
    if (chat.thread != thread) return this
    return copy(chat = change(chat))
}

private fun <T> List<T>.replaced(at: Int, value: T): List<T> = toMutableList().also { it[at] = value }
