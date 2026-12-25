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
import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.ItemBody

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

    private fun openIntent(host: String?, thread: String?, request: Int): PendingIntent {
        val intent = Intent(context, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
            if (host != null && thread != null) {
                action = ACTION_OPEN_THREAD
                putExtra(EXTRA_HOST, host)
                putExtra(EXTRA_THREAD, thread)
            }
        }
        return PendingIntent.getActivity(context, request, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
    }

    /** A button's intent: `what` done to `thread` (and its request `item`) of the host `host`. */
    private fun actionIntent(
        host: String,
        thread: String,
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
            data = android.net.Uri.parse("kapelle-notification://$host/$thread/$which")
            putExtra(EXTRA_HOST, host)
            putExtra(EXTRA_THREAD, thread)
            putExtra(EXTRA_ITEM, item)
            if (question != null) {
                putExtra(EXTRA_QUESTION, question.question)
                putExtra(EXTRA_OPTIONS, question.options.toTypedArray())
            }
            putExtra(EXTRA_CHOSEN, chosen)
        }
        // A reply's words are filled in by the system: the intent must be mutable for them.
        val mutability = if (typed) PendingIntent.FLAG_MUTABLE else PendingIntent.FLAG_IMMUTABLE
        return PendingIntent.getBroadcast(context, (thread + which).hashCode(), intent, mutability or PendingIntent.FLAG_UPDATE_CURRENT)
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
     * known (`ask`, posted again then, without a second sound); a finished one's, a reply.
     */
    fun thread(host: Host, event: Event.Notify, ask: Ask? = null) {
        if (!allowed()) return
        val id = event.thread.hashCode()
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
            // Posted again with its buttons: heard once.
            .setOnlyAlertOnce(ask != null)
            .setContentIntent(openIntent(host.key, event.thread, id))
        when (ask) {
            is Ask.Approval -> {
                builder.addAction(button("Allow", actionIntent(host.key, event.thread, ACTION_ALLOW, ask.item, false)))
                builder.addAction(button("Deny", actionIntent(host.key, event.thread, ACTION_DENY, ask.item, false)))
                builder.addAction(button("Stop", actionIntent(host.key, event.thread, ACTION_STOP, null, false)))
            }
            is Ask.Question -> {
                // Each option a button of its own: a watch shows buttons, but may leave out a reply's
                // suggestions (a Galaxy Watch offers its own canned replies instead). The phone has
                // room for three: two options and Answer, whose suggestions are all of them.
                fun option(label: String) = button(label, actionIntent(host.key, event.thread, ACTION_ANSWER, ask.item, false, ask, chosen = label))
                val answer = typed("Answer", ask.question, ask.options, actionIntent(host.key, event.thread, ACTION_ANSWER, ask.item, true, ask))
                val stop = button("Stop", actionIntent(host.key, event.thread, ACTION_STOP, null, false))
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
                builder.addAction(typed("Reply", "Reply", emptyList(), actionIntent(host.key, event.thread, ACTION_REPLY, null, true)))
            }
        }
        manager.notify(id, builder.build())
    }

    /** Says on `thread`'s notification that what the user did there didn't go through. */
    fun failed(host: Host, thread: String, message: String) {
        if (!allowed()) return
        val id = thread.hashCode()
        manager.notify(
            id,
            Notification.Builder(context, THREADS)
                .setSmallIcon(R.drawable.ic_notify)
                .setContentTitle("Couldn't send to ${host.name}")
                .setContentText(message)
                .setStyle(Notification.BigTextStyle().bigText(message))
                .setAutoCancel(true)
                .setOnlyAlertOnce(true)
                .setContentIntent(openIntent(host.key, thread, id))
                .build(),
        )
    }

    /** Whether `thread`'s notification is still shown. */
    fun shown(thread: String) = manager.activeNotifications.any { it.id == thread.hashCode() }

    fun cancel(thread: String) = manager.cancel(thread.hashCode())

    fun keeping(hostName: String, working: Int): Notification =
        Notification.Builder(context, KEEPING)
            .setSmallIcon(R.drawable.ic_notify)
            .setContentTitle(
                when (working) {
                    0 -> "Connected to ${hostName.ifEmpty { "Kapelle" }}"
                    1 -> "A thread is working"
                    else -> "$working threads are working"
                },
            )
            .setContentText(if (working == 0) "Tells you when a thread wants you" else "Connected to ${hostName.ifEmpty { "Kapelle" }}")
            .setOngoing(true)
            .setContentIntent(openIntent(null, null, 0))
            .build()

    fun updateKeeping(hostName: String, working: Int) {
        if (allowed() && manager.activeNotifications.any { it.id == KEEPING_ID }) manager.notify(KEEPING_ID, keeping(hostName, working))
    }

    companion object {
        const val THREADS = "threads"
        const val KEEPING = "keeping"
        const val KEEPING_ID = 1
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
        val action = intent.action ?: return
        val pending = goAsync()
        app.scope.launch {
            try {
                app.fromNotification(host, thread, action, item, question, options, text)
            } finally {
                pending.finish()
            }
        }
    }
}
