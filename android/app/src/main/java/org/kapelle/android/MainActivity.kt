package org.kapelle.android

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.SystemBarStyle
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import org.kapelle.android.model.ThreadRef
import org.kapelle.android.ui.App
import org.kapelle.android.ui.KapelleTheme

class MainActivity : ComponentActivity() {
    private val askNotifications = registerForActivityResult(ActivityResultContracts.RequestPermission()) {}

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge(
            statusBarStyle = SystemBarStyle.auto(Color.TRANSPARENT, Color.TRANSPARENT),
            navigationBarStyle = SystemBarStyle.auto(Color.TRANSPARENT, Color.TRANSPARENT),
        )
        super.onCreate(savedInstanceState)
        val app = application as KapelleApp
        if (savedInstanceState == null) handle(intent)
        if (checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            askNotifications.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
        setContent {
            val settings by app.settings.collectAsState()
            KapelleTheme(useSystemColors = settings.useSystemColors) {
                App(app, app.incomingLink, onExit = { finish() })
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
            Intent.ACTION_VIEW -> intent.dataString?.takeIf { it.startsWith("kapelle://pair") }?.let { app.incomingLink.value = it }
            Notifications.ACTION_OPEN_THREAD -> {
                val host = intent.getStringExtra(Notifications.EXTRA_HOST)
                val thread = intent.getStringExtra(Notifications.EXTRA_THREAD)
                if (host != null && thread != null) app.openThread(ThreadRef(host, thread))
            }
        }
    }
}
