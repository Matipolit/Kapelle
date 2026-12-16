package org.kapelle.android

import android.app.Application
import android.content.Intent
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.provider.Settings
import android.util.Log
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostSession
import org.kapelle.android.model.HostStore
import org.kapelle.android.model.Link
import org.kapelle.android.model.PairingLink
import org.kapelle.android.protocol.Event
import org.kapelle.android.service.ConnectionService
import org.kapelle.android.transport.Identity

/** Where the user is. */
sealed interface Screen {
    data object Hosts : Screen
    data class Host(val key: String) : Screen
    data class Thread(val key: String, val thread: String) : Screen
}

/** What the window would keep a pane of: the hosts, the session open, where the user is. */
class KapelleApp : Application() {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    lateinit var store: HostStore
        private set
    lateinit var notifications: Notifications
        private set
    private val identity by lazy {
        Identity(store.keyPair(), deviceName(), "Kapelle Android ${BuildConfig.VERSION_NAME}")
    }

    private val _hosts = MutableStateFlow<List<Host>>(emptyList())
    val hosts: StateFlow<List<Host>> = _hosts.asStateFlow()
    private val _session = MutableStateFlow<HostSession?>(null)
    val session: StateFlow<HostSession?> = _session.asStateFlow()
    private val _screen = MutableStateFlow<Screen>(Screen.Hosts)
    val screen: StateFlow<Screen> = _screen.asStateFlow()
    /**
     * A `kapelle://pair` link the phone opened, waiting for the user to take it: kept here, not in
     * the activity, so a rotation (which makes the activity anew) doesn't lose it.
     */
    val incomingLink = MutableStateFlow<String?>(null)
    private val _finishWatched = MutableStateFlow<Map<String, Set<String>>>(emptyMap())
    /** By host key: the threads whose turns ending are told of (each thread opts in). */
    val finishWatched: StateFlow<Map<String, Set<String>>> = _finishWatched.asStateFlow()
    private val _foreground = MutableStateFlow(false)
    val foreground: StateFlow<Boolean> = _foreground.asStateFlow()
    private var idleJob: Job? = null

    override fun onCreate() {
        super.onCreate()
        store = HostStore(filesDir)
        notifications = Notifications(this)
        _hosts.value = store.hosts()
        _finishWatched.value = store.finishWatched()
        ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) = wentForeground()
            override fun onStop(owner: LifecycleOwner) = wentBackground()
        })
        watchWork()
        // A connection belongs to the network it was made on: when the phone's default network
        // changes (Wi-Fi off, mobile data on) it is dead without knowing it, so the host is
        // dialled again on the new one at once.
        getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
            private var current: Network? = null
            private var first = true

            override fun onAvailable(network: Network) {
                val before = current
                current = network
                // The first call names the network there already is.
                if (first) {
                    first = false
                    return
                }
                if (before == network) return
                scope.launch { _session.value?.networkChanged() }
            }

            override fun onLost(network: Network) {
                if (network != current) return
                current = null
                scope.launch { _session.value?.networkChanged() }
            }
        })
    }

    private fun deviceName(): String =
        Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME)?.takeIf { it.isNotBlank() } ?: Build.MODEL

    /** The keeping service runs while a thread works and the session is up. */
    @OptIn(ExperimentalCoroutinesApi::class)
    private fun watchWork() {
        scope.launch {
            _session.flatMapLatest { s ->
                s?.state?.map { st ->
                    // A host gone for long isn't waited for in the foreground.
                    val link = st.link
                    st.anyWorking && when (link) {
                        is Link.Online, is Link.Connecting -> true
                        is Link.Retrying -> System.currentTimeMillis() - link.since < KEEP_WHILE_DOWN_MS
                        else -> false
                    }
                } ?: flowOf(false)
            }.distinctUntilChanged().collect { working ->
                keeping = working
                if (working) startKeeping() else stopKeeping()
            }
        }
        scope.launch {
            combine(_session.flatMapLatest { s -> s?.state?.map { st -> st.threads.count { it.state == "working" } to st.host.name } ?: flowOf(0 to "") }, _foreground) { a, _ -> a }
                .distinctUntilChanged()
                .collect { (count, name) -> if (count > 0) notifications.updateKeeping(name, count) }
        }
    }

    /** Whether the keeping service is wanted now: it reads this as it starts. */
    @Volatile var keeping = false
        private set

    /**
     * Asks the service to stop itself. Never `stopService`: a service started with
     * `startForegroundService` that is stopped before it called `startForeground` crashes the app,
     * and work that starts and ends within milliseconds did just that. The service goes to the
     * foreground first, then stops.
     */
    private fun stopKeeping() {
        try {
            startService(Intent(this, ConnectionService::class.java).setAction(ConnectionService.ACTION_STOP))
        } catch (e: Exception) {
            // Not running, and not allowed to start from the background: nothing to stop.
        }
    }

    private fun startKeeping() {
        try {
            startForegroundService(Intent(this, ConnectionService::class.java))
        } catch (e: Exception) {
            // Not allowed from the background on newer Androids: the
            // connection lasts as long as the process does.
            Log.w("Kapelle", "The keeping service couldn't start: ${e.message}")
        }
    }

    private fun wentForeground() {
        _foreground.value = true
        idleJob?.cancel()
        val s = _session.value ?: return
        if (s.state.value.link is Link.Idle || s.state.value.link is Link.Retrying) s.reconnectNow()
        // The user sees the thread now: its notification has done its work.
        (screen.value as? Screen.Thread)?.let { notifications.cancel(it.thread) }
    }

    /**
     * After a while away the link is dropped, once nothing works; it comes back with the app. Work
     * going on then is waited for, not judged once; and a host gone for long counts as working no
     * more (its last sidebar's "working" is stale), so the app stops retrying it in the background.
     */
    private fun wentBackground() {
        _foreground.value = false
        idleJob?.cancel()
        idleJob = scope.launch {
            delay(IDLE_MS)
            val s = _session.value ?: return@launch
            s.state.first { !it.anyWorking || goneTooLong(it.link) }
            if (!_foreground.value && _session.value === s) s.pause()
        }
    }

    /** The host has been unreachable for longer than a working thread is waited for. */
    private fun goneTooLong(link: Link) = link is Link.Retrying && System.currentTimeMillis() - link.since >= KEEP_WHILE_DOWN_MS

    private fun newSession(host: Host, secret: String?): HostSession {
        _session.value?.stop()
        val session = HostSession(
            host,
            identity,
            secret,
            scope,
            onPaired = { paired -> scope.launch { keep(paired) } },
            onNotify = { s, event -> scope.launch { notified(s, event) } },
            profile = store.profiles()[host.key],
        )
        _session.value = session
        session.start()
        return session
    }

    private fun keep(host: Host) {
        store.put(host)
        _hosts.value = store.hosts()
    }

    fun openHost(host: Host) {
        val current = _session.value
        if (current == null || current.host.key != host.key) newSession(host, null)
        else if (current.state.value.link is Link.Idle || current.state.value.link is Link.Refused) current.reconnectNow()
        current?.takeIf { it.host.key == host.key }?.closeThread()
        _screen.value = Screen.Host(host.key)
    }

    /** Takes a pairing link: connects with its secret, and keeps the host once welcomed. */
    fun pair(link: PairingLink) {
        newSession(link.host, link.secret)
        _screen.value = Screen.Host(link.host.key)
    }

    fun removeHost(key: String) {
        if (_session.value?.host?.key == key) {
            _session.value?.stop()
            _session.value = null
        }
        store.remove(key)
        _hosts.value = store.hosts()
        if (_screen.value != Screen.Hosts) _screen.value = Screen.Hosts
    }

    fun openThread(thread: String) {
        val s = _session.value ?: return
        s.openThread(thread)
        notifications.cancel(thread)
        _screen.value = Screen.Thread(s.host.key, thread)
    }

    fun newThread(project: String) {
        val s = _session.value ?: return
        val thread = s.newThread(project)
        _screen.value = Screen.Thread(s.host.key, thread)
    }

    /** One step back; false at the hosts list. */
    fun back(): Boolean = when (val at = _screen.value) {
        is Screen.Thread -> {
            _session.value?.closeThread()
            _screen.value = Screen.Host(at.key)
            true
        }
        is Screen.Host -> {
            // A pairing that didn't go through leaves nothing behind.
            if (_hosts.value.none { it.key == at.key }) {
                _session.value?.stop()
                _session.value = null
            }
            _screen.value = Screen.Hosts
            true
        }
        Screen.Hosts -> false
    }

    /** A notification's tap: the host and the thread. */
    fun openFromNotification(key: String, thread: String) {
        val host = _hosts.value.firstOrNull { it.key == key } ?: return
        if (_session.value?.host?.key != key) newSession(host, null)
        openThread(thread)
    }

    /** Whether `thread` of the host with `key` tells when its turn ends. */
    fun setFinishWatched(key: String, thread: String, watched: Boolean) {
        val all = _finishWatched.value
        val threads = (all[key] ?: emptySet()).let { if (watched) it + thread else it - thread }
        val next = all + (key to threads)
        _finishWatched.value = next
        scope.launch(kotlinx.coroutines.Dispatchers.IO) { store.saveFinishWatched(next) }
    }

    /** Shows `profile`'s projects on the open host, and keeps it as that host's. */
    fun showProfile(profile: String) {
        val s = _session.value ?: return
        s.showProfile(profile)
        scope.launch(Dispatchers.IO) { store.saveProfile(s.host.key, profile) }
    }

    private fun notified(session: HostSession, event: Event.Notify) {
        if (_session.value !== session) return
        // A thread waiting for the user always says so; one whose turn ended only if asked to.
        if (event.kind != "waiting" && event.thread !in (_finishWatched.value[session.host.key] ?: emptySet())) return
        // The user is looking at that thread: nothing to say.
        val at = _screen.value
        if (_foreground.value && at is Screen.Thread && at.thread == event.thread) return
        notifications.thread(session.host, event)
        // What it waits on gives the notification its buttons (Allow, Deny, an answer), once known.
        if (event.kind == "waiting") {
            scope.launch {
                val ask = session.peek(event.thread)?.let(::pendingAsk) ?: return@launch
                if (_session.value === session && notifications.shown(event.thread)) notifications.thread(session.host, event, ask)
            }
        }
    }

    /**
     * A notification's button: `action` on `thread` of the host with key `key` (its request `item`,
     * the words typed in `text`), connecting to the host first if need be. The notification goes
     * once done, or says why it couldn't be.
     */
    suspend fun fromNotification(key: String, thread: String, action: String, item: String?, question: String?, options: List<String>, text: String?) {
        val host = _hosts.value.firstOrNull { it.key == key } ?: return notifications.cancel(thread)
        val session = _session.value?.takeIf { it.host.key == key } ?: newSession(host, null).also {
            // What was shown belonged to the other host's session.
            if (_screen.value != Screen.Hosts) _screen.value = Screen.Hosts
        }
        try {
            if (!session.ready(NOTIFICATION_WAIT_MS)) return notifications.failed(host, thread, "${host.name} couldn't be reached. Open the thread to try again.")
            val done = when (action) {
                Notifications.ACTION_ALLOW, Notifications.ACTION_DENY -> item != null && true.also { session.answerApproval(thread, item, action == Notifications.ACTION_ALLOW) }
                Notifications.ACTION_ANSWER -> item != null && question != null && !text.isNullOrEmpty() && true.also {
                    // One of its options as it is named, else the user's own words.
                    val chosen = options.firstOrNull { it.equals(text, ignoreCase = true) } ?: text
                    session.answerQuestion(thread, item, mapOf(question to listOf(chosen)))
                }
                Notifications.ACTION_REPLY -> !text.isNullOrEmpty() && session.sendTo(thread, text)
                Notifications.ACTION_STOP -> true.also { session.stopThread(thread) }
                else -> false
            }
            session.flush()
            if (done) notifications.cancel(thread) else notifications.failed(host, thread, "That can't be done from here. Open the thread to see it.")
        } finally {
            // Connected for the button alone: let go after a while, as when the app goes away.
            if (!_foreground.value) wentBackground()
        }
    }

    companion object {
        const val IDLE_MS = 5 * 60_000L
        const val KEEP_WHILE_DOWN_MS = 10 * 60_000L
        /** How long a notification's button waits for the host: a broadcast may take about 10 s. */
        const val NOTIFICATION_WAIT_MS = 8_000L
    }
}
