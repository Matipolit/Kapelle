package org.kapelle.android.ui

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.CloudQueue
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.ContentPaste
import androidx.compose.material.icons.filled.Key
import androidx.compose.material.icons.filled.Lan
import androidx.compose.material.icons.filled.Link
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.NotificationsActive
import androidx.compose.material.icons.filled.Palette
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExtendedFloatingActionButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import org.kapelle.android.KapelleApp
import org.kapelle.android.R
import org.kapelle.android.Screen
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostState
import org.kapelle.android.model.PairingLink
import org.kapelle.android.model.Reach
import org.kapelle.android.model.reach
import org.kapelle.android.noise.toHex

private fun Screen.depth(): Int = when (this) {
    Screen.Threads -> 0
    Screen.Computers, is Screen.Thread -> 1
}

@Composable
fun App(app: KapelleApp, incomingLink: MutableStateFlow<String?>, onExit: () -> Unit) {
    val screen by app.screen.collectAsState()
    val sessions by app.computers.sessions.collectAsState()
    BackHandler(enabled = screen != Screen.Threads) { app.back() }
    val link by incomingLink.collectAsState()
    val kept = rememberSaveableStateHolder()

    AnimatedContent(
        targetState = screen,
        transitionSpec = {
            val forward = targetState.depth() >= initialState.depth()
            val dir = if (forward) 1 else -1
            (slideInHorizontally(tween(220)) { full -> dir * (full / 6) } + fadeIn(tween(200)))
                .togetherWith(slideOutHorizontally(tween(180)) { full -> -dir * (full / 8) } + fadeOut(tween(160)))
        },
        label = "screen-transition",
    ) { at ->
        val session = (at as? Screen.Thread)?.let { thread -> sessions.firstOrNull { it.host.key == thread.at.host } }
        when {
            // The thread's own computer's session, whatever else is shown elsewhere.
            session != null -> ThreadScreen(app, session, (at as Screen.Thread).at.thread)
            at == Screen.Computers || sessions.isEmpty() -> ComputersScreen(app)
            // Where it was scrolled to, and what was folded in it, are there again after a thread.
            else -> kept.SaveableStateProvider("threads") { ThreadsScreen(app) }
        }
    }

    link?.let { text ->
        AddHostDialog(initial = text, onDismiss = { incomingLink.value = null }, onPair = {
            incomingLink.value = null
            app.pair(it)
        })
    }
}

/** The paired computers, each with what it lets this phone do, and the app's own settings. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ComputersScreen(app: KapelleApp) {
    val kept by app.hosts.collectAsState()
    val screen by app.screen.collectAsState()
    val sessions by app.computers.sessions.collectAsState()
    val computers by app.computers.listed.collectAsState(emptyList())
    // What each lets this phone do may have changed there since it was connected.
    LaunchedEffect(sessions) { sessions.forEach { it.askAllows() } }
    val settings by app.settings.collectAsState()
    val palette = KapellePalette.colors
    var adding by remember { mutableStateOf(false) }
    var removing by remember { mutableStateOf<Host?>(null) }

    Scaffold(
        containerColor = MaterialTheme.colorScheme.background,
        topBar = {
            Column {
                TopAppBar(
                    colors = TopAppBarDefaults.topAppBarColors(containerColor = MaterialTheme.colorScheme.background),
                    navigationIcon = {
                        if (screen == Screen.Computers) IconButton(onClick = { app.back() }) {
                            Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back")
                        }
                    },
                    title = {
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            Image(
                                painter = painterResource(R.drawable.ic_kapelle_mark),
                                contentDescription = null,
                                modifier = Modifier.size(28.dp),
                            )
                            Column {
                                Text(if (kept.isEmpty()) "Kapelle" else "Computers", style = MaterialTheme.typography.titleLarge)
                                if (kept.isNotEmpty()) {
                                    Text(
                                        "${kept.size} paired ${if (kept.size == 1) "computer" else "computers"}",
                                        style = MaterialTheme.typography.labelSmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                            }
                        }
                    },
                )
                HorizontalDivider(color = palette.cardBorder.copy(alpha = 0.7f))
            }
        },
        floatingActionButton = {
            if (sessions.isNotEmpty()) {
                ExtendedFloatingActionButton(
                    onClick = { adding = true },
                    containerColor = MaterialTheme.colorScheme.primary,
                    contentColor = MaterialTheme.colorScheme.onPrimary,
                    shape = RoundedCornerShape(SwissRadius.Card),
                    icon = { Icon(Icons.Default.Add, null) },
                    text = { Text("Add a computer", fontWeight = FontWeight.SemiBold) },
                )
            }
        },
    ) { padding ->
        if (sessions.isEmpty()) {
            EmptyHostsHero(
                onPair = { adding = true },
                modifier = Modifier.fillMaxSize().padding(padding),
            )
        } else {
            LazyColumn(
                modifier = Modifier.fillMaxSize(),
                contentPadding = PaddingValues(
                    top = padding.calculateTopPadding() + 12.dp,
                    bottom = 104.dp,
                    start = 16.dp,
                    end = 16.dp,
                ),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                item(key = "header-computers") {
                    OverlineLabel("COMPUTERS", Modifier.padding(start = 2.dp, bottom = 2.dp))
                }
                item(key = "hosts-panel") {
                    Surface(
                        color = MaterialTheme.colorScheme.surfaceContainerLow,
                        shape = RoundedCornerShape(SwissRadius.Card),
                        border = BorderStroke(1.dp, palette.cardBorder),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column {
                            computers.forEachIndexed { idx, state ->
                                if (idx > 0) HorizontalDivider(color = palette.cardBorder)
                                val host = state.host
                                ComputerRow(
                                    state = state,
                                    onRetry = { app.computers.session(host.key)?.reconnectNow() },
                                    // One that never was paired is only let go.
                                    onRemove = { if (kept.any { it.key == host.key }) removing = host else app.dropPairing(host.key) },
                                )
                            }
                        }
                    }
                }
                item(key = "header-device") {
                    OverlineLabel("PREFERENCES & DEVICE", Modifier.padding(start = 2.dp, top = 12.dp, bottom = 2.dp))
                }
                item(key = "settings-card") {
                    val key = remember { app.store.keyPair().public.toHex() }
                    val clipboard = LocalClipboardManager.current
                    var copied by remember { mutableStateOf(false) }
                    LaunchedEffect(copied) {
                        if (copied) {
                            delay(1600)
                            copied = false
                        }
                    }
                    Surface(
                        color = MaterialTheme.colorScheme.surfaceContainerLow,
                        shape = RoundedCornerShape(SwissRadius.Card),
                        border = BorderStroke(1.dp, palette.cardBorder),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Column {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clickable { app.setStayConnected(!settings.stayConnected) }
                                    .padding(horizontal = 14.dp, vertical = 12.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(12.dp),
                            ) {
                                Icon(
                                    Icons.Default.NotificationsActive,
                                    contentDescription = null,
                                    tint = if (settings.stayConnected) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.size(19.dp),
                                )
                                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                    Text("Stay connected in the background", style = MaterialTheme.typography.titleSmall)
                                    Text(
                                        if (settings.stayConnected) "Every computer stays linked while away so alerts arrive immediately."
                                        else "Each computer stays connected while a thread works on it; Android disconnects shortly after.",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                                SwissSwitch(checked = settings.stayConnected, onCheckedChange = { app.setStayConnected(it) })
                            }
                            HorizontalDivider(color = palette.cardBorder)
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clickable { app.setUseSystemColors(!settings.useSystemColors) }
                                    .padding(horizontal = 14.dp, vertical = 12.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(12.dp),
                            ) {
                                Icon(
                                    Icons.Default.Palette,
                                    contentDescription = null,
                                    tint = if (settings.useSystemColors) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.size(19.dp),
                                )
                                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                    Text("Use system colours", style = MaterialTheme.typography.titleSmall)
                                    Text(
                                        if (settings.useSystemColors) "Following your Android & watch system colours."
                                        else "Using Kapelle's Swiss Signal monochrome palette.",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    )
                                }
                                SwissSwitch(checked = settings.useSystemColors, onCheckedChange = { app.setUseSystemColors(it) })
                            }
                            HorizontalDivider(color = palette.cardBorder)
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .clickable {
                                        clipboard.setText(AnnotatedString(key))
                                        copied = true
                                    }
                                    .padding(horizontal = 14.dp, vertical = 11.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(12.dp),
                            ) {
                                Icon(
                                    Icons.Default.Key,
                                    contentDescription = null,
                                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.size(18.dp),
                                )
                                Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                                    Text("This phone's key", style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    Text(
                                        "${key.take(20)}…",
                                        style = MaterialTheme.typography.bodySmall,
                                        fontFamily = FontFamily.Monospace,
                                        color = MaterialTheme.colorScheme.onSurface,
                                    )
                                }
                                Surface(
                                    color = if (copied) palette.onlineContainer else MaterialTheme.colorScheme.surfaceContainer,
                                    shape = RoundedCornerShape(SwissRadius.Tight),
                                    border = BorderStroke(1.dp, if (copied) palette.online.copy(alpha = 0.5f) else palette.cardBorder),
                                ) {
                                    Row(
                                        Modifier.padding(horizontal = 9.dp, vertical = 5.dp),
                                        verticalAlignment = Alignment.CenterVertically,
                                        horizontalArrangement = Arrangement.spacedBy(4.dp),
                                    ) {
                                        Icon(
                                            if (copied) Icons.Default.Check else Icons.Default.ContentCopy,
                                            contentDescription = "Copy key",
                                            tint = if (copied) palette.online else MaterialTheme.colorScheme.onSurfaceVariant,
                                            modifier = Modifier.size(13.dp),
                                        )
                                        Text(
                                            if (copied) "Copied" else "Copy",
                                            style = MaterialTheme.typography.labelSmall,
                                            color = if (copied) palette.online else MaterialTheme.colorScheme.onSurfaceVariant,
                                        )
                                    }
                                }
                            }
                        }
                    }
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
        ConfirmDialog(
            title = "Remove ${host.name}?",
            text = "This phone forgets it; pairing again needs a new link. To shut this phone out, remove it on the computer too.",
            confirm = "Remove",
            onConfirm = {
                app.removeHost(host.key)
                removing = null
            },
            onDismiss = { removing = null },
        )
    }
}

@Composable
private fun EmptyHostsHero(onPair: () -> Unit, modifier: Modifier = Modifier) {
    val palette = KapellePalette.colors
    Column(
        modifier = modifier.padding(horizontal = 24.dp, vertical = 24.dp),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Surface(
            color = MaterialTheme.colorScheme.surfaceContainerLow,
            shape = RoundedCornerShape(SwissRadius.Modal),
            border = BorderStroke(1.dp, palette.cardBorder),
            modifier = Modifier.size(72.dp),
        ) {
            Box(contentAlignment = Alignment.Center) {
                Image(
                    painter = painterResource(R.drawable.ic_kapelle_mark),
                    contentDescription = null,
                    modifier = Modifier.size(44.dp),
                )
            }
        }
        Spacer(Modifier.height(20.dp))
        Text(
            "Connect to your Kapelle",
            style = MaterialTheme.typography.headlineSmall,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(8.dp))
        Text(
            "Control your desktop coding agents, approve tools, and answer questions from anywhere.",
            textAlign = TextAlign.Center,
            style = MaterialTheme.typography.bodyMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 12.dp),
        )
        Spacer(Modifier.height(22.dp))
        Surface(
            color = MaterialTheme.colorScheme.surfaceContainerLow,
            shape = RoundedCornerShape(SwissRadius.Card),
            border = BorderStroke(1.dp, palette.cardBorder),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Column(Modifier.padding(14.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                StepRow("1", "Open Settings → Computers on your desktop")
                StepRow("2", "Choose Pair device")
                StepRow("3", "Paste the one-time link below or open it here")
            }
        }
        Spacer(Modifier.height(22.dp))
        Button(
            onClick = onPair,
            shape = RoundedCornerShape(SwissRadius.Tight),
            contentPadding = PaddingValues(horizontal = 24.dp, vertical = 13.dp),
            modifier = Modifier.fillMaxWidth(),
        ) {
            Icon(Icons.Default.Add, null, Modifier.size(18.dp))
            Spacer(Modifier.width(8.dp))
            Text("Pair a computer", style = MaterialTheme.typography.labelLarge)
        }
    }
}

@Composable
private fun StepRow(number: String, text: String) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
        Box(
            modifier = Modifier
                .size(22.dp)
                .clip(RoundedCornerShape(SwissRadius.Tight))
                .background(MaterialTheme.colorScheme.primaryContainer),
            contentAlignment = Alignment.Center,
        ) {
            Text(
                number,
                style = MaterialTheme.typography.labelSmall.copy(fontFeatureSettings = "tnum"),
                fontWeight = FontWeight.Bold,
                color = MaterialTheme.colorScheme.onPrimaryContainer,
            )
        }
        Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurface)
    }
}

/** A computer: how it is reached now, and what it lets this phone do, as it last said. */
@Composable
private fun ComputerRow(state: HostState, onRetry: () -> Unit, onRemove: () -> Unit) {
    var menu by remember { mutableStateOf(false) }
    val host = state.host
    val colorIndex = remember(host.key) { host.key.hashCode().and(0x7fffffff) % PROJECT_COLORS }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = 14.dp, end = 4.dp, top = 11.dp, bottom = 11.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        LetterTile(host.name, colorIndex, size = 36)
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Text(
                host.name,
                style = MaterialTheme.typography.titleMedium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                ConnectionDot(state)
                Text(
                    listOfNotNull(reachText(state), state.kapelle?.let { "Kapelle $it" }).joinToString(" · "),
                    style = MaterialTheme.typography.labelSmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f, fill = false),
                )
                if (state.reach == Reach.Away) RetryLink(state, onRetry)
            }
            whyAway(state)?.let {
                Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Text(
                allowsText(state),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurface,
                modifier = Modifier.padding(vertical = 2.dp),
            )
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (host.direct.isNotEmpty()) {
                    EndpointPill(Icons.Default.Lan, host.direct.first())
                }
                host.relay?.let { relay ->
                    EndpointPill(Icons.Default.CloudQueue, relay)
                }
            }
        }
        Box {
            IconButton(onClick = { menu = true }, modifier = Modifier.size(36.dp)) {
                Icon(Icons.Default.MoreVert, "More", tint = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.size(18.dp))
            }
            SwissDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                DropdownMenuItem(
                    text = { Text("Remove", color = MaterialTheme.colorScheme.error) },
                    onClick = {
                        menu = false
                        onRemove()
                    },
                )
            }
        }
    }
}

@Composable
private fun EndpointPill(icon: androidx.compose.ui.graphics.vector.ImageVector, label: String) {
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Icon(icon, null, Modifier.size(13.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(
            label,
            style = MaterialTheme.typography.labelSmall,
            fontFamily = FontFamily.Monospace,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
fun OverlineLabel(text: String, modifier: Modifier = Modifier) {
    Text(
        text = text,
        style = MaterialTheme.typography.labelSmall.copy(
            letterSpacing = 1.1.sp,
            fontWeight = FontWeight.SemiBold,
        ),
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        modifier = modifier,
    )
}

@Composable
fun AddHostDialog(initial: String, onDismiss: () -> Unit, onPair: (PairingLink) -> Unit) {
    val clipboard = LocalClipboardManager.current
    val palette = KapellePalette.colors
    var text by remember(initial) {
        mutableStateOf(initial.ifEmpty { clipboard.getText()?.text?.trim()?.takeIf { it.startsWith("kapelle://pair") } ?: "" })
    }
    val parsed = remember(text) { if (text.isBlank()) null else PairingLink.parse(text) }

    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(SwissRadius.Modal),
        containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        icon = {
            Box(
                Modifier
                    .size(40.dp)
                    .clip(RoundedCornerShape(SwissRadius.Card))
                    .background(MaterialTheme.colorScheme.primaryContainer),
                contentAlignment = Alignment.Center,
            ) {
                Icon(Icons.Default.Link, null, tint = MaterialTheme.colorScheme.primary)
            }
        },
        title = { Text("Add a computer", style = MaterialTheme.typography.titleLarge) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Text(
                    "Paste the one-time pairing link shown under Settings → Computers → Pair device. Valid for 10 minutes.",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                OutlinedTextField(
                    value = text,
                    onValueChange = { text = it },
                    label = { Text("kapelle://pair?…") },
                    minLines = 2,
                    maxLines = 4,
                    shape = RoundedCornerShape(SwissRadius.Tight),
                    isError = parsed?.isFailure == true,
                    supportingText = {
                        parsed?.exceptionOrNull()?.let { err ->
                            Text(err.message ?: "Not a pairing link.")
                        }
                    },
                    modifier = Modifier.fillMaxWidth(),
                )
                parsed?.getOrNull()?.let { valid ->
                    Surface(
                        color = palette.onlineContainer,
                        shape = RoundedCornerShape(SwissRadius.Card),
                        border = BorderStroke(1.dp, palette.online.copy(alpha = 0.35f)),
                        modifier = Modifier.fillMaxWidth(),
                    ) {
                        Row(
                            Modifier.padding(10.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            Icon(Icons.Default.Check, null, tint = palette.online, modifier = Modifier.size(18.dp))
                            Column(Modifier.weight(1f)) {
                                Text(valid.host.name, style = MaterialTheme.typography.titleSmall, color = MaterialTheme.colorScheme.onSurface)
                                Text(
                                    (valid.host.direct + listOfNotNull(valid.host.relay?.let { "relay $it" })).joinToString(" · "),
                                    style = MaterialTheme.typography.labelSmall,
                                    fontFamily = FontFamily.Monospace,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    maxLines = 2,
                                    overflow = TextOverflow.Ellipsis,
                                )
                            }
                        }
                    }
                }
                OutlinedButton(
                    onClick = { clipboard.getText()?.text?.let { text = it.trim() } },
                    shape = RoundedCornerShape(SwissRadius.Tight),
                    modifier = Modifier.align(Alignment.Start),
                ) {
                    Icon(Icons.Default.ContentPaste, null, Modifier.size(16.dp))
                    Spacer(Modifier.width(6.dp))
                    Text("Paste from clipboard")
                }
            }
        },
        confirmButton = {
            Button(
                enabled = parsed?.isSuccess == true,
                shape = RoundedCornerShape(SwissRadius.Tight),
                onClick = { parsed?.getOrNull()?.let(onPair) },
            ) { Text("Pair") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Cancel") } },
    )
}
