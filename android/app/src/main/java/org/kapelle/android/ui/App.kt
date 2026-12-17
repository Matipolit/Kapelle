package org.kapelle.android.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Computer
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItem
import androidx.compose.material3.Switch
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.flow.MutableStateFlow
import org.kapelle.android.KapelleApp
import org.kapelle.android.Screen
import org.kapelle.android.model.Host
import org.kapelle.android.model.PairingLink
import org.kapelle.android.noise.toHex

@Composable
fun App(app: KapelleApp, incomingLink: MutableStateFlow<String?>, onExit: () -> Unit) {
    val screen by app.screen.collectAsState()
    val session by app.session.collectAsState()
    BackHandler(enabled = screen != Screen.Hosts) { app.back() }
    val link by incomingLink.collectAsState()
    when (val at = screen) {
        Screen.Hosts -> HostsScreen(app)
        is Screen.Host -> session?.let { HostScreen(app, it) } ?: HostsScreen(app)
        is Screen.Thread -> session?.let { ThreadScreen(app, it, at.thread) } ?: HostsScreen(app)
    }
    link?.let { text ->
        AddHostDialog(initial = text, onDismiss = { incomingLink.value = null }, onPair = {
            incomingLink.value = null
            app.pair(it)
        })
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun HostsScreen(app: KapelleApp) {
    val hosts by app.hosts.collectAsState()
    var adding by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf<Host?>(null) }
    Scaffold(
        topBar = { TopAppBar(title = { Text("Kapelle") }) },
        floatingActionButton = {
            ExtendedFloatingActionButton(onClick = { adding = true }, icon = { Icon(Icons.Default.Add, null) }, text = { Text("Add a Kapelle") })
        },
    ) { padding ->
        if (hosts.isEmpty()) {
            Column(
                Modifier.fillMaxSize().padding(padding).padding(32.dp),
                verticalArrangement = Arrangement.Center,
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Icon(Icons.Default.Computer, null, Modifier.padding(bottom = 16.dp), tint = MaterialTheme.colorScheme.primary)
                Text("No Kapelle paired yet", style = MaterialTheme.typography.titleMedium)
                Spacer(Modifier.height(8.dp))
                Text(
                    "On the computer, open Settings → Computers → Pair a phone or computer, then paste its link here or open it on this phone.",
                    textAlign = TextAlign.Center,
                    style = MaterialTheme.typography.bodyMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        } else {
            LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(top = padding.calculateTopPadding(), bottom = 96.dp)) {
                items(hosts, key = { it.key }) { host ->
                    var menu by remember { mutableStateOf(false) }
                    ListItem(
                        modifier = Modifier.clickable { app.openHost(host) },
                        leadingContent = { LetterTile(host.name, null) },
                        headlineContent = { Text(host.name) },
                        supportingContent = {
                            Text(
                                (host.direct + listOfNotNull(host.relay?.let { "relay $it" })).joinToString(" · "),
                                style = MaterialTheme.typography.bodySmall,
                                maxLines = 1,
                            )
                        },
                        trailingContent = {
                            Box {
                                IconButton(onClick = { menu = true }) { Icon(Icons.Default.MoreVert, "More") }
                                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                                    DropdownMenuItem(text = { Text("Remove") }, onClick = {
                                        menu = false
                                        removing = host
                                    })
                                }
                            }
                        },
                    )
                }
                item {
                    val settings by app.settings.collectAsState()
                    ListItem(
                        modifier = Modifier.clickable { app.setStayConnected(!settings.stayConnected) },
                        headlineContent = { Text("Stay connected in the background") },
                        supportingContent = {
                            Text(
                                if (settings.stayConnected) "The computer open stays connected while the app is away, so you hear at once when a thread wants you."
                                else "Connected while a thread works; afterwards Android cuts the app off within seconds, and what happens then waits until you open it.",
                                style = MaterialTheme.typography.bodySmall,
                            )
                        },
                        trailingContent = { Switch(checked = settings.stayConnected, onCheckedChange = { app.setStayConnected(it) }) },
                    )
                }
                item {
                    val key = remember { app.store.keyPair().public.toHex() }
                    Text(
                        "This phone's key: ${key.take(16)}…",
                        style = MaterialTheme.typography.labelSmall,
                        fontFamily = FontFamily.Monospace,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        modifier = Modifier.fillMaxWidth().padding(16.dp),
                    )
                }
            }
        }
    }
    if (adding) {
        AddHostDialog(initial = "", onDismiss = { adding = false }, onPair = {
            adding = false
            app.pair(it)
        })
    }
    removing?.let { host ->
        AlertDialog(
            onDismissRequest = { removing = null },
            title = { Text("Remove ${host.name}?") },
            text = { Text("This phone forgets it; pairing again needs a new link. To shut this phone out, remove it on the computer too.") },
            confirmButton = {
                TextButton(onClick = {
                    app.removeHost(host.key)
                    removing = null
                }) { Text("Remove") }
            },
            dismissButton = { TextButton(onClick = { removing = null }) { Text("Cancel") } },
        )
    }
}

@Composable
fun AddHostDialog(initial: String, onDismiss: () -> Unit, onPair: (PairingLink) -> Unit) {
    val clipboard = LocalClipboardManager.current
    var text by remember(initial) { mutableStateOf(initial.ifEmpty { clipboard.getText()?.text?.trim()?.takeIf { it.startsWith("kapelle://pair") } ?: "" }) }
    val parsed = remember(text) { if (text.isBlank()) null else PairingLink.parse(text) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Add a Kapelle") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("Paste the pairing link the computer shows (Settings → Computers → Pair a phone or computer). It works once, for 10 minutes.")
                OutlinedTextField(
                    value = text,
                    onValueChange = { text = it },
                    label = { Text("kapelle://pair?…") },
                    minLines = 2,
                    maxLines = 5,
                    isError = parsed?.isFailure == true,
                    supportingText = {
                        parsed?.fold(
                            onSuccess = { Text("${it.host.name}: ${(it.host.direct + listOfNotNull(it.host.relay?.let { r -> "relay $r" })).joinToString(", ")}") },
                            onFailure = { Text(it.message ?: "Not a pairing link.") },
                        )
                    },
                    modifier = Modifier.fillMaxWidth(),
                )
                TextButton(onClick = { clipboard.getText()?.text?.let { text = it.trim() } }) { Text("Paste") }
            }
        },
        confirmButton = {
            TextButton(enabled = parsed?.isSuccess == true, onClick = { parsed?.getOrNull()?.let(onPair) }) { Text("Pair") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}
