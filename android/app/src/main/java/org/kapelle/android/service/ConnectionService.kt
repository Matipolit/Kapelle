package org.kapelle.android.service

import android.app.Service
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import org.kapelle.android.KapelleApp
import org.kapelle.android.Notifications

/**
 * Keeps the app's process, and with it the connection, while a thread
 * works and the app is away. The connection itself is the session's; this
 * only holds the process in the foreground. The app starts and stops it.
 */
class ConnectionService : Service() {
    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val app = application as KapelleApp
        val state = app.session.value?.state?.value
        val working = state?.threads?.count { it.state == "working" } ?: 0
        val notification = app.notifications.keeping(state?.host?.name ?: "", maxOf(1, working))
        if (Build.VERSION.SDK_INT >= 34) {
            startForeground(Notifications.KEEPING_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_REMOTE_MESSAGING)
        } else {
            startForeground(Notifications.KEEPING_ID, notification)
        }
        return START_NOT_STICKY
    }

    override fun onBind(intent: Intent?): IBinder? = null
}
