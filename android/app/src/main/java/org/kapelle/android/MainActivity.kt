package org.kapelle.android

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import kotlinx.coroutines.flow.MutableStateFlow
import org.kapelle.android.ui.App
import org.kapelle.android.ui.KapelleTheme

class MainActivity : ComponentActivity() {
    /** A `kapelle://pair` link the phone opened, waiting for the user to take it. */
    val incomingLink = MutableStateFlow<String?>(null)

    private val askNotifications = registerForActivityResult(ActivityResultContracts.RequestPermission()) {}

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        val app = application as KapelleApp
        if (savedInstanceState == null) handle(intent)
        if (checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            askNotifications.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
        setContent {
            KapelleTheme {
                App(app, incomingLink, onExit = { finish() })
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    private fun handle(intent: Intent?) {
        intent ?: return
        val app = application as KapelleApp
        when (intent.action) {
            Intent.ACTION_VIEW -> intent.dataString?.takeIf { it.startsWith("kapelle://pair") }?.let { incomingLink.value = it }
            Notifications.ACTION_OPEN_THREAD -> {
                val host = intent.getStringExtra(Notifications.EXTRA_HOST)
                val thread = intent.getStringExtra(Notifications.EXTRA_THREAD)
                if (host != null && thread != null) app.openFromNotification(host, thread)
            }
        }
    }
}
