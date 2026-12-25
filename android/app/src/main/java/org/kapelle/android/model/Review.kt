package org.kapelle.android.model

import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.ItemBody

/** A file under an edit: as it is, as the edit makes it, and the first line that differs (from 0). */
data class EditedFile(val before: String, val after: String, val firstLine: Int)

/** What the app knows of an edit that waits ("Review edits"), as the desktop's `zwin::review` keeps it. */
data class EditDraft(
    /** Once the host said it. */
    val file: EditedFile? = null,
    /** The user's version, once it is another than the agent's. */
    val typed: String? = null,
    val editing: Boolean = false,
    /** Being rejected: `why` is asked. */
    val rejecting: Boolean = false,
    val why: String = "",
    /** The file changed after the user was shown it: what the edit makes of it as it is now. */
    val now: EditedFile? = null,
    /** Why its text can't be shown. */
    val whyNot: String = "",
) {
    /** What was typed can't land as it is: it would write over what changed, or its file is gone. */
    val stuck get() = typed != null && (now != null || whyNot.isNotEmpty())

    /** The file as it is now in place of the one shown, and with it the agent's version. */
    fun takeNow() = copy(file = now ?: file, now = null, typed = null)

    /** What the host says the edit makes of its file; only what was asked for here counts. */
    fun take(proposal: Event.Proposal): EditDraft {
        if (if (proposal.stale) typed == null else file != null) return this
        val body = proposal.body
        // What was typed stays to be seen.
        if (body.kind != "text") return copy(whyNot = body.why.ifEmpty { "The file can't be shown here." }, editing = editing && proposal.stale)
        val made = EditedFile(body.before, body.after, body.firstLine)
        return if (proposal.stale) copy(now = made) else copy(file = made)
    }
}

/** How many lines around a change its diff shows, as the host's. */
const val EDIT_AROUND = 2

/** The items of `items` that are edits under review, by the call each is. */
fun reviewsOf(items: List<Item>): Map<String, Item> = buildMap {
    for (item in items) (item.body as? ItemBody.Approval)?.edit?.call?.let { put(it, item) }
}

/** The edits that wait beside `item`, without those the user has begun to change or reject. */
fun List<Item>.besides(item: String, drafts: Map<String, EditDraft>): List<String> = filter { other ->
    val body = other.body as? ItemBody.Approval
    val draft = drafts[other.id]
    other.id != item && body?.edit != null && body.state == "pending" && (draft == null || draft.typed == null && !draft.editing && !draft.rejecting)
}.map { it.id }

/**
 * `items` without what an edit under review says twice: its call while it waits (the card shows
 * the change), the card once it is answered (the call's row does).
 */
fun withoutTwice(items: List<Item>): List<Item> {
    val reviews = reviewsOf(items)
    if (reviews.isEmpty()) return items
    val ids = items.mapTo(HashSet()) { it.id }
    return items.filter { item ->
        when (val body = item.body) {
            is ItemBody.ToolCall -> (reviews[item.id]?.body as? ItemBody.Approval)?.state != "pending"
            is ItemBody.Approval -> body.state == "pending" || body.edit?.call == null || body.edit.call !in ids
            else -> true
        }
    }
}

/** Whether the edits of `thread` (one not made yet: in `project`) can wait for the user, with the agent picked for it. */
fun HostState.canReview(thread: String): Boolean {
    val choice = choice(thread) ?: return false
    val agent = providers.provider(choice.model.provider)?.takeIf { it.reviewsEdits } ?: return false
    if (agent.reviewsEverywhere) return true
    val project = (thread(thread)?.project ?: chat?.takeIf { it.thread == thread }?.newIn)?.let(::project) ?: return false
    return !project.screen && (project.machine.isEmpty() || project.machine == here)
}

/** Whether the edits of `thread` wait for the user. */
fun HostState.reviews(thread: String): Boolean = thread(thread)?.reviewEdits ?: (thread in reviewNew)

/**
 * The drafts without those of edits `items` show answered; and without the file of one that waits still, where nothing
 * was typed: it was read before, and the card may be of another by now.
 */
internal fun Map<String, EditDraft>.stillWaiting(items: List<Item>): Map<String, EditDraft> {
    if (isEmpty()) return this
    val answered = items.filter { (it.body as? ItemBody.Approval)?.state?.let { state -> state != "pending" } == true }.mapTo(HashSet()) { it.id }
    val waiting = items.mapNotNullTo(HashSet()) { it.id.takeIf { id -> id !in answered } }
    fun old(entry: Map.Entry<String, EditDraft>) = entry.key in waiting && entry.value.typed == null && entry.value.file != null
    if (keys.none { it in answered } && entries.none(::old)) return this
    return filterKeys { it !in answered }.mapValues { if (old(it)) it.value.copy(file = null, editing = false) else it.value }
}
