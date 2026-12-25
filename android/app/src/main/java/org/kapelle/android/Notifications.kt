package org.kapelle.android

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.drawable.Icon
import kotlinx.coroutines.launch
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostState
import org.kapelle.android.model.Link
import org.kapelle.android.model.ThreadRef
import org.kapelle.android.model.knownThreads
import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.ItemBody
import org.kapelle.wearlink.ActionKind
import org.kapelle.wearlink.WatchAction

/** What a waiting thread asks, for its notification's buttons. */
sealed interface Ask {
    val item: String

    data class Approval(override val item: String, val tool: String, val summary: String) : Ask
    /** One question: answered with one of `options`' labels or words of the user's own. */
    data class Question(override val item: String, val question: String, val options: List<String>) : Ask
}

/** The request `items` wait on that a notification can answer: the last pending approval, or a question asking one thing. */
fun pendingAsk(items: List<Item>): Ask? {
    for (item in items.asReversed()) {
        when (val body = item.body) {
            is ItemBody.Approval -> if (body.state == "pending") {
                // An edit under review: its input, as JSON, says little; its file and size do.
                val summary = body.edit?.let { "${it.path}  +${it.added} −${it.removed}" } ?: body.summary
                return Ask.Approval(item.id, body.tool, summary)
            }
            is ItemBody.QuestionBody -> if (body.state == "pending") {
                val q = body.questions.singleOrNull() ?: return null
                return Ask.Question(item.id, q.question, q.options.map { it.label })
            }
            else -> {}
        }
    }
    return null
}

/** What the keeping service's notification says: the computers connected, those tried again, and how many threads work. */
data class Keeping(val online: List<String>, val trying: List<String>, val working: Int) {
    private fun names(all: List<String>) = if (all.size < 2) all.firstOrNull() ?: "Kapelle" else all.dropLast(1).joinToString() + " and " + all.last()

    private val where get() = if (online.isEmpty() && trying.isNotEmpty()) "Trying to reach ${names(trying)}" else "Connected to ${names(online)}"

    val title get() = when (working) {
        0 -> where
        1 -> "A thread is working"
        else -> "$working threads are working"
    }
    val text get() = if (working == 0) "Tells you when a thread wants you" else where
}

fun keepingOf(computers: List<HostState>): Keeping {
    val known = knownThreads(computers)
    return Keeping(
        online = known.filter { it.link is Link.Online }.map { it.host.name },
        trying = known.filter { it.link is Link.Connecting || it.link is Link.Retrying }.map { it.host.name },
        working = known.sumOf { it.working },
    )
}

/** The tag a thread's notification goes by: its computer's key in it, so that no two computers' share one. */
fun notificationTag(at: ThreadRef) = "${at.host}/${at.thread}"

/** What tells a notification's intents apart: whose thread, and which button (`which`; each option's too). */
fun notificationUri(at: ThreadRef, which: String) = "kapelle-notification://${notificationTag(at)}/$which"

/** The app's notifications: a thread that wants the user, and the keeping service's own. */
class Notifications(private val context: Context) {
    private val manager = context.getSystemService(NotificationManager::class.java)

    init {
        manager.createNotificationChannel(
            NotificationChannel(THREADS, "Threads", NotificationManager.IMPORTANCE_HIGH).apply {
                description = "A thread waits for you or ended its turn."
            },
        )
        manager.createNotificationChannel(
            NotificationChannel(KEEPING, "Connection", NotificationManager.IMPORTANCE_LOW).apply {
                description = "Shown while the app keeps its connection to a computer, to tell you when a thread wants you."
                setShowBadge(false)
            },
        )
    }

    private fun allowed() = context.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED

    /** Opens the app, at the thread `at` if there is one. */
    private fun openIntent(at: ThreadRef?): PendingIntent {
        val intent = Intent(context, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
            if (at != null) {
                action = ACTION_OPEN_THREAD
                data = android.net.Uri.parse(notificationUri(at, "open"))
                putExtra(EXTRA_HOST, at.host)
                putExtra(EXTRA_THREAD, at.thread)
            }
        }
        // The data tells one thread's from another's, so the request's number needn't.
        return PendingIntent.getActivity(context, 0, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    /** A button's intent: `what` done to the thread `at` (and its request `item`). */
    private fun actionIntent(
        at: ThreadRef,
        what: String,
        item: String?,
        typed: Boolean,
        question: Ask.Question? = null,
        /** For an option's own button: the option it answers with. */
        chosen: String? = null,
    ): PendingIntent {
        // Each thread and button (each option's too) its own intent, so one doesn't stand in for another.
        val which = what + (chosen?.let { "/" + android.net.Uri.encode(it) } ?: "")
        val intent = Intent(context, NotificationActions::class.java).apply {
            action = what
            data = android.net.Uri.parse(notificationUri(at, which))
            putExtra(EXTRA_HOST, at.host)
            putExtra(EXTRA_THREAD, at.thread)
            putExtra(EXTRA_ITEM, item)
            if (question != null) {
                putExtra(EXTRA_QUESTION, question.question)
                putExtra(EXTRA_OPTIONS, question.options.toTypedArray())
            }
            putExtra(EXTRA_CHOSEN, chosen)
        }
        // A reply's words are filled in by the system: the intent must be mutable for them.
        val mutability = if (typed) PendingIntent.FLAG_MUTABLE else PendingIntent.FLAG_IMMUTABLE
        return PendingIntent.getBroadcast(context, 0, intent, mutability or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    private fun button(title: String, intent: PendingIntent) =
        Notification.Action.Builder(Icon.createWithResource(context, R.drawable.ic_notify), title, intent).build()

    private fun typed(title: String, label: String, choices: List<String>, intent: PendingIntent): Notification.Action {
        val input = RemoteInput.Builder(KEY_TEXT).setLabel(label).apply { if (choices.isNotEmpty()) setChoices(choices.take(5).toTypedArray()) }.build()
        return Notification.Action.Builder(Icon.createWithResource(context, R.drawable.ic_notify), title, intent)
            .addRemoteInput(input)
            .setAllowGeneratedReplies(false)
            .build()
    }

    /**
     * `event`'s notification. A waiting thread's gets the buttons of what it asks once that is
     * known (`ask`, posted `again` then, without a second sound); a finished one's, a reply.
     */
    fun thread(host: Host, event: Event.Notify, ask: Ask? = null, again: Boolean = false) {
        if (!allowed()) return
        val at = ThreadRef(host.key, event.thread)
        val body = when (ask) {
            is Ask.Approval -> listOf(event.body, ask.summary).filter { it.isNotBlank() }.joinToString("\n")
            else -> event.body
        }
        val builder = Notification.Builder(context, THREADS)
            .setSmallIcon(R.drawable.ic_notify)
            .setContentTitle(event.title)
            .setContentText(body)
            .setStyle(Notification.BigTextStyle().bigText(body))
            .setSubText(host.name)
            .setCategory(if (event.kind == "waiting") Notification.CATEGORY_REMINDER else Notification.CATEGORY_STATUS)
            .setAutoCancel(true)
            .setOnlyAlertOnce(again)
            .setContentIntent(openIntent(at))
        when (ask) {
            is Ask.Approval -> {
                builder.addAction(button("Allow", actionIntent(at, ACTION_ALLOW, ask.item, false)))
                builder.addAction(button("Deny", actionIntent(at, ACTION_DENY, ask.item, false)))
                builder.addAction(button("Stop", actionIntent(at, ACTION_STOP, null, false)))
            }
            is Ask.Question -> {
                // Each option a button of its own: a watch shows buttons, but may leave out a reply's
                // suggestions (a Galaxy Watch offers its own canned replies instead). The phone has
                // room for three: two options and Answer, whose suggestions are all of them.
                fun option(label: String) = button(label, actionIntent(at, ACTION_ANSWER, ask.item, false, ask, chosen = label))
                val answer = typed("Answer", ask.question, ask.options, actionIntent(at, ACTION_ANSWER, ask.item, true, ask))
                val stop = button("Stop", actionIntent(at, ACTION_STOP, null, false))
                ask.options.take(PHONE_OPTIONS).forEach { builder.addAction(option(it)) }
                builder.addAction(answer)
                if (ask.options.isEmpty()) builder.addAction(stop)
                // A watch lists its own: every option, then Answer and Stop.
                builder.extend(
                    Notification.WearableExtender().apply {
                        ask.options.take(WATCH_OPTIONS).forEach { addAction(option(it)) }
                        addAction(answer)
                        addAction(stop)
                    },
                )
            }
            null -> if (event.kind != "waiting") {
                builder.addAction(typed("Reply", "Reply", emptyList(), actionIntent(at, ACTION_REPLY, null, true)))
            }
        }
        manager.notify(notificationTag(at), THREAD_ID, builder.build())
    }

    /** Says on `thread`'s notification that what the user did there didn't go through. */
    fun failed(host: Host, thread: String, message: String) {
        if (!allowed()) return
        val at = ThreadRef(host.key, thread)
        manager.notify(
            notificationTag(at),
            THREAD_ID,
            Notification.Builder(context, THREADS)
                .setSmallIcon(R.drawable.ic_notify)
                .setContentTitle("Couldn't send to ${host.name}")
                .setContentText(message)
                .setStyle(Notification.BigTextStyle().bigText(message))
                .setAutoCancel(true)
                .setOnlyAlertOnce(true)
                .setContentIntent(openIntent(at))
                .build(),
        )
    }

    /** Whether the notification of the thread `at` is still shown. */
    fun shown(at: ThreadRef) = notificationTag(at).let { tag -> manager.activeNotifications.any { it.tag == tag } }

    fun cancel(at: ThreadRef) = manager.cancel(notificationTag(at), THREAD_ID)

    /** Takes away what the threads of the computer with key `host` said. */
    fun cancelAll(host: String) = manager.activeNotifications
        .filter { it.tag?.startsWith("$host/") == true }
        .forEach { manager.cancel(it.tag, it.id) }

    fun keeping(now: Keeping): Notification =
        Notification.Builder(context, KEEPING)
            .setSmallIcon(R.drawable.ic_notify)
            .setContentTitle(now.title)
            .setContentText(now.text)
            .setOngoing(true)
            .setContentIntent(openIntent(null))
            .build()

    fun updateKeeping(now: Keeping) {
        if (allowed() && manager.activeNotifications.any { it.id == KEEPING_ID }) manager.notify(KEEPING_ID, keeping(now))
    }

    companion object {
        const val THREADS = "threads"
        const val KEEPING = "keeping"
        const val KEEPING_ID = 1
        /** Every thread's: their tags tell them apart. */
        const val THREAD_ID = 2
        const val ACTION_OPEN_THREAD = "org.kapelle.android.OPEN_THREAD"
        const val ACTION_ALLOW = "org.kapelle.android.ALLOW"
        const val ACTION_DENY = "org.kapelle.android.DENY"
        const val ACTION_ANSWER = "org.kapelle.android.ANSWER"
        const val ACTION_REPLY = "org.kapelle.android.REPLY"
        const val ACTION_STOP = "org.kapelle.android.STOP"
        const val EXTRA_HOST = "host"
        const val EXTRA_THREAD = "thread"
        const val EXTRA_ITEM = "item"
        const val EXTRA_QUESTION = "question"
        const val EXTRA_OPTIONS = "options"
        const val EXTRA_CHOSEN = "chosen"
        /** How many of a question's options get buttons on the phone, beside Answer, and on a watch. */
        const val PHONE_OPTIONS = 2
        const val WATCH_OPTIONS = 6
        const val KEY_TEXT = "text"
    }
}

/** A notification's button: done through the host's session, connected for it if need be. */
class NotificationActions : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val app = context.applicationContext as KapelleApp
        val host = intent.getStringExtra(Notifications.EXTRA_HOST) ?: return
        val thread = intent.getStringExtra(Notifications.EXTRA_THREAD) ?: return
        val item = intent.getStringExtra(Notifications.EXTRA_ITEM)
        val question = intent.getStringExtra(Notifications.EXTRA_QUESTION)
        val options = intent.getStringArrayExtra(Notifications.EXTRA_OPTIONS)?.toList() ?: emptyList()
        // Words typed (or said) for Answer, or the option whose own button it was.
        val text = RemoteInput.getResultsFromIntent(intent)?.getCharSequence(Notifications.KEY_TEXT)?.toString()?.trim()
            ?: intent.getStringExtra(Notifications.EXTRA_CHOSEN)
        val kind = when (intent.action) {
            Notifications.ACTION_ALLOW -> ActionKind.Allow
            Notifications.ACTION_DENY -> ActionKind.Deny
            Notifications.ACTION_ANSWER -> ActionKind.Answer
            Notifications.ACTION_REPLY -> ActionKind.Reply
            Notifications.ACTION_STOP -> ActionKind.Stop
            else -> return
        }
        val pending = goAsync()
        app.scope.launch {
            try {
                app.fromNotification(WatchAction(host, thread, kind, item, question, options, text))
            } finally {
                pending.finish()
            }
        }
    }
}
