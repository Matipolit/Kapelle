package org.kapelle.android

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import org.kapelle.android.model.Host
import org.kapelle.android.protocol.Event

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
                description = "Shown while the app keeps its connection for a working thread."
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

    fun thread(host: Host, event: Event.Notify) {
        if (!allowed()) return
        val id = event.thread.hashCode()
        val notification = Notification.Builder(context, THREADS)
            .setSmallIcon(R.drawable.ic_notify)
            .setContentTitle(event.title)
            .setContentText(event.body)
            .setStyle(Notification.BigTextStyle().bigText(event.body))
            .setSubText(host.name)
            .setCategory(if (event.kind == "waiting") Notification.CATEGORY_REMINDER else Notification.CATEGORY_STATUS)
            .setAutoCancel(true)
            .setContentIntent(openIntent(host.key, event.thread, id))
            .build()
        manager.notify(id, notification)
    }

    fun cancel(thread: String) = manager.cancel(thread.hashCode())

    fun keeping(hostName: String, working: Int): Notification =
        Notification.Builder(context, KEEPING)
            .setSmallIcon(R.drawable.ic_notify)
            .setContentTitle(if (working == 1) "A thread is working" else "$working threads are working")
            .setContentText("Connected to ${hostName.ifEmpty { "Kapelle" }}")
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
        const val EXTRA_HOST = "host"
        const val EXTRA_THREAD = "thread"
    }
}
