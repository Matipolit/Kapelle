package org.kapelle.android

import android.app.Application
import android.content.Intent
import android.net.ConnectivityManager
import android.net.Network
import android.os.Build
import android.os.SystemClock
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
import org.kapelle.android.model.AppSettings
import org.kapelle.android.model.Drafts
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostState
import org.kapelle.android.model.HostSession
import org.kapelle.android.model.HostStore
import org.kapelle.android.model.Link
import org.kapelle.android.model.PairingLink
import org.kapelle.android.protocol.Event
import org.kapelle.android.service.ConnectionService
import org.kapelle.android.transport.Identity
import org.kapelle.android.wear.WatchBridge
import org.kapelle.android.wear.threadLines
import org.kapelle.wearlink.ActionKind
import org.kapelle.wearlink.Done
import org.kapelle.wearlink.ThreadLines
import org.kapelle.wearlink.WatchAction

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
    private val _settings = MutableStateFlow(AppSettings())
    val settings: StateFlow<AppSettings> = _settings.asStateFlow()
    private val _foreground = MutableStateFlow(false)
    val foreground: StateFlow<Boolean> = _foreground.asStateFlow()
    private var idleJob: Job? = null
    /** What was typed and not sent, by thread. */
    val drafts = Drafts()
    /** What the waiting threads ask: for their notifications' buttons and the watch. */
    val asks = Asks(scope)

    override fun onCreate() {
        super.onCreate()
        store = HostStore(filesDir)
        notifications = Notifications(this)
        _hosts.value = store.hosts()
        _finishWatched.value = store.finishWatched()
        _settings.value = store.settings()
        ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) = wentForeground()
            override fun onStop(owner: LifecycleOwner) = wentBackground()
        })
        watchWork()
        // The watch app's list, kept up to date while the app runs.
        WatchBridge(this, scope).start()
        // Started anew (an update, Android making room, the keeping service brought back): the
        // computer last open is connected again, as if the app had never stopped.
        val last = _settings.value.lastHost?.let { key -> _hosts.value.firstOrNull { it.key == key } }
        if (last != null && _settings.value.stayConnected) {
            Log.i("Kapelle", "app: connecting again to ${last.name}")
            newSession(last, null)
            _screen.value = Screen.Host(last.key)
        }
        // A connection belongs to the network it was made on: when the phone's default network
        // changes (Wi-Fi off, mobile data on) it is dead without knowing it, so the host is
        // dialled again on the new one at once.
        getSystemService(ConnectivityManager::class.java).registerDefaultNetworkCallback(object : ConnectivityManager.NetworkCallback() {
            private var current: Network? = null
            private var first = true

            override fun onAvailable(network: Network) {
                val before = current
                current = network
                Log.i("Kapelle", "network: $network available (it was $before)")
                // The first call names the network there already is.
                if (first) {
                    first = false
                    return
                }
                if (before == network) return
                scope.launch { _session.value?.networkChanged() }
            }

            override fun onLost(network: Network) {
                Log.i("Kapelle", "network: $network lost (the current one is $current)")
                if (network != current) return
                current = null
                scope.launch { _session.value?.networkChanged() }
            }
        })
    }

    private fun deviceName(): String =
        Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME)?.takeIf { it.isNotBlank() } ?: Build.MODEL

    /**
     * Whether the keeping service is wanted with the session in `state`: the connection kept while
     * the app is away, since Android cuts a background app's network within seconds. With
     * [AppSettings.stayConnected], as long as the session tries (a host gone for long is tried
     * slowly); without it, only while a thread works, and not for a host gone for long.
     */
    private fun wanted(state: HostState, stay: Boolean): Boolean {
        val alive = when (val link = state.link) {
            is Link.Online, is Link.Connecting -> true
            is Link.Retrying -> stay || System.currentTimeMillis() - link.since < KEEP_WHILE_DOWN_MS
            else -> false
        }
        return alive && (stay || state.anyWorking)
    }

    /** Whether the keeping service is wanted now: it asks as it starts. */
    fun wantsKeeping(): Boolean = _session.value?.state?.value?.let { wanted(it, _settings.value.stayConnected) } ?: false

    @OptIn(ExperimentalCoroutinesApi::class)
    private fun watchWork() {
        scope.launch {
            combine(_session.flatMapLatest { s -> s?.state ?: flowOf(null) }, _settings) { st, settings -> st != null && wanted(st, settings.stayConnected) }
                .distinctUntilChanged()
                .collect { keep -> if (keep) startKeeping() else stopKeeping() }
        }
        scope.launch {
            _session.flatMapLatest { s -> s?.state?.map { st -> st.working to st.host.name } ?: flowOf(0 to "") }
                .distinctUntilChanged()
                .collect { (count, name) -> notifications.updateKeeping(name, count) }
        }
    }

    /** Whether the connection is kept while the app is away, even with nothing working. */
    fun setStayConnected(stay: Boolean) = changeSettings { it.copy(stayConnected = stay) }

    /** The user was asked to let the app off battery optimization: not asked again. */
    fun askedBattery() = changeSettings { it.copy(askedBattery = true) }

    /** Whether to use Android's Material You dynamic colours instead of Swiss Signal. */
    fun setUseSystemColors(use: Boolean) = changeSettings { it.copy(useSystemColors = use) }

    private fun changeSettings(change: (AppSettings) -> AppSettings) {
        val next = change(_settings.value)
        _settings.value = next
        scope.launch(Dispatchers.IO) { store.saveSettings(next) }
    }

    /**
     * Asks the service to stop itself. Never `stopService`: a service started with
     * `startForegroundService` that is stopped before it called `startForeground` crashes the app,
     * and work that starts and ends within milliseconds did just that. The service goes to the
     * foreground first, then stops.
     */
    private fun stopKeeping() {
        Log.i("Kapelle", "keeping: stop")
        try {
            startService(Intent(this, ConnectionService::class.java).setAction(ConnectionService.ACTION_STOP))
        } catch (e: Exception) {
            // Not running, and not allowed to start from the background: nothing to stop.
        }
    }

    private fun startKeeping() {
        Log.i("Kapelle", "keeping: start")
        try {
            startForegroundService(Intent(this, ConnectionService::class.java))
        } catch (e: Exception) {
            // Not allowed from the background on newer Androids: the
            // connection lasts as long as the process does.
            Log.w("Kapelle", "The keeping service couldn't start: ${e.message}")
        }
    }

    private fun wentForeground() {
        Log.i("Kapelle", "app: foreground")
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
        Log.i("Kapelle", "app: background")
        _foreground.value = false
        usedAt = SystemClock.elapsedRealtime()
        letGoLater()
    }

    /**
     * The link was used while the app is away (a notification's button, the watch): it is let go
     * [IDLE_MS] after the last such use, as after the app went away.
     */
    private fun usedAway() {
        if (_foreground.value) return
        usedAt = SystemClock.elapsedRealtime()
        if (idleJob?.isActive != true) letGoLater()
    }

    /** When the app went away, or the link was last used since. */
    private var usedAt = 0L

    private fun letGoLater() {
        idleJob?.cancel()
        // Staying connected, the app keeps its link while away; it is let go only when asked.
        if (_settings.value.stayConnected) return
        idleJob = scope.launch {
            while (true) {
                // Each use meanwhile puts it off.
                val left = usedAt + IDLE_MS - SystemClock.elapsedRealtime()
                if (left > 0) {
                    delay(left)
                    continue
                }
                val s = _session.value ?: return@launch
                s.state.first { !it.anyWorking || goneTooLong(it.link) }
                if (usedAt + IDLE_MS > SystemClock.elapsedRealtime()) continue
                if (!_foreground.value && _session.value === s) s.pause()
                return@launch
            }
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
            away = { !_foreground.value },
        )
        _session.value = session
        session.start()
        return session
    }

    private fun keep(host: Host) {
        store.put(host)
        _hosts.value = store.hosts()
        changeSettings { it.copy(lastHost = host.key) }
    }

    fun openHost(host: Host) {
        val current = _session.value
        if (current == null || current.host.key != host.key) newSession(host, null)
        else if (current.state.value.link is Link.Idle || current.state.value.link is Link.Refused) current.reconnectNow()
        current?.takeIf { it.host.key == host.key }?.closeThread()
        _screen.value = Screen.Host(host.key)
        changeSettings { it.copy(lastHost = host.key) }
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
        if (_settings.value.lastHost == key) changeSettings { it.copy(lastHost = null) }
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
        val state = s.state.value
        // A scratch chat is begun in the profile shown.
        val place = listOfNotNull(s.host.key, project, state.shownProfile?.takeIf { state.project(project)?.scratch == true }).joinToString(" ")
        val thread = s.newThread(project, drafts.newThread(place) { state.thread(it) != null })
        _screen.value = Screen.Thread(s.host.key, thread)
    }

    /** One step back; false at the hosts list. */
    fun back(): Boolean = when (val at = _screen.value) {
        is Screen.Thread -> {
            val state = _session.value?.state?.value
            val parent = state?.thread(at.thread)?.task?.parent?.takeIf { state.thread(it) != null }
            if (parent != null) {
                // A task's thread is reached through the one whose agent gave it.
                openThread(parent)
            } else {
                _session.value?.closeThread()
                _screen.value = Screen.Host(at.key)
            }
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
        // It waits anew: what it asked before is no more.
        if (event.kind == "waiting") asks.forget(session, event.thread)
        // A thread waiting for the user always says so; one whose turn ended only if asked to.
        if (event.kind != "waiting" && event.thread !in (_finishWatched.value[session.host.key] ?: emptySet())) return
        // The user is looking at that thread: nothing to say.
        val at = _screen.value
        if (_foreground.value && at is Screen.Thread && at.thread == event.thread) return
        notifications.thread(session.host, event)
        // What it waits on gives the notification its buttons (Allow, Deny, an answer), once known.
        if (event.kind == "waiting") {
            scope.launch {
                val ask = asks.of(session, event.thread) ?: return@launch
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
        when (val problem = act(host, thread, action, item, question, options, text)) {
            null -> notifications.cancel(thread)
            else -> notifications.failed(host, thread, problem)
        }
    }

    /** What was tapped on the watch, done as a notification's button is. */
    suspend fun fromWatch(action: WatchAction): Done {
        val host = _hosts.value.firstOrNull { it.key == action.host } ?: return Done(false, "That computer isn't in the phone app any more.")
        val kind = when (action.kind) {
            ActionKind.Allow -> Notifications.ACTION_ALLOW
            ActionKind.Deny -> Notifications.ACTION_DENY
            ActionKind.Answer -> Notifications.ACTION_ANSWER
            ActionKind.Reply -> Notifications.ACTION_REPLY
            ActionKind.Stop -> Notifications.ACTION_STOP
        }
        val problem = act(host, action.thread, kind, action.item, action.question, action.options, action.text)
        // Answered on the watch: the phone's notification has nothing more to say.
        if (problem == null) notifications.cancel(action.thread)
        return Done(problem == null, problem)
    }

    /** A thread's last lines, for the watch: through the open computer's session. */
    suspend fun watchLines(thread: String): ThreadLines {
        val session = _session.value ?: return ThreadLines(thread, problem = "No computer is open in the phone app.")
        val start = System.nanoTime()
        if (!session.ready(NOTIFICATION_WAIT_MS)) return ThreadLines(thread, problem = "${session.host.name} couldn't be reached.")
        val ready = (System.nanoTime() - start) / 1_000_000
        if (ready >= org.kapelle.android.wear.SLOW_MS) Log.i("Kapelle", "watch: the computer was ready after $ready ms")
        return try {
            threadLines(session, thread)
        } finally {
            // Connected for the watch alone: let go after a while, as when the app goes away.
            usedAway()
        }
    }

    /**
     * `action` on `thread` of `host` (its request `item`, the words in `text`), connecting to the
     * host first if need be; null once done, else why it couldn't be.
     */
    private suspend fun act(host: Host, thread: String, action: String, item: String?, question: String?, options: List<String>, text: String?): String? {
        val key = host.key
        val session = _session.value?.takeIf { it.host.key == key } ?: newSession(host, null).also {
            // What was shown belonged to the other host's session.
            if (_screen.value != Screen.Hosts) _screen.value = Screen.Hosts
        }
        try {
            if (!session.ready(NOTIFICATION_WAIT_MS)) return "${host.name} couldn't be reached. Open the thread to try again."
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
            return if (done) null else "That can't be done from here. Open the thread to see it."
        } finally {
            // Connected for the button alone: let go after a while, as when the app goes away.
            usedAway()
        }
    }

    companion object {
        const val IDLE_MS = 5 * 60_000L
        const val KEEP_WHILE_DOWN_MS = 10 * 60_000L
        /** How long a notification's button waits for the host: a broadcast may take about 10 s. */
        const val NOTIFICATION_WAIT_MS = 8_000L
    }
}
