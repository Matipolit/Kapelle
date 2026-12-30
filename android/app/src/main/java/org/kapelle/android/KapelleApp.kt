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
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import org.kapelle.android.model.AppSettings
import org.kapelle.android.model.Computers
import org.kapelle.android.model.Drafts
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostSession
import org.kapelle.android.model.HostStore
import org.kapelle.android.model.PairingLink
import org.kapelle.android.model.ThreadRef
import org.kapelle.android.model.seen
import org.kapelle.android.protocol.Event
import org.kapelle.android.service.ConnectionService
import org.kapelle.android.transport.Identity
import org.kapelle.android.wear.WatchBridge
import org.kapelle.android.wear.threadLines
import org.kapelle.android.wear.watched
import org.kapelle.wearlink.Done
import org.kapelle.wearlink.ThreadLines
import org.kapelle.wearlink.WatchAction

/** Where the user is. */
sealed interface Screen {
    /** The projects and threads of every computer. */
    data object Threads : Screen
    /** The paired computers, and the app's settings. */
    data object Computers : Screen
    data class Thread(val at: ThreadRef) : Screen
}

/** What the window would keep a pane of: the computers, each with its session, and where the user is. */
class KapelleApp : Application() {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    lateinit var store: HostStore
        private set
    lateinit var notifications: Notifications
        private set
    private val identity by lazy {
        Identity(store.key(), deviceName(), "Kapelle Android ${BuildConfig.VERSION_NAME}")
    }

    private val _hosts = MutableStateFlow<List<Host>>(emptyList())
    val hosts: StateFlow<List<Host>> = _hosts.asStateFlow()
    /** A session for each of [hosts], and for one being paired. */
    val computers: Computers = Computers(scope, SystemClock::elapsedRealtime, { _settings.value.stayConnected }, make = ::newSession)
    private val _screen = MutableStateFlow<Screen>(Screen.Threads)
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
            override fun onStop(owner: LifecycleOwner) {
                Log.i("Kapelle", "app: background")
                computers.wentBackground()
            }
        })
        watchWork()
        // Started anew (an update, Android making room, the keeping service brought back): staying
        // connected, every computer is connected again, as if the app had never stopped; else they
        // are once the app is shown, or one of them is asked for something.
        for (host in _hosts.value) computers.open(host, connect = _settings.value.stayConnected)
        keepSeen()
        // The watch app's list, kept up to date while the app runs.
        WatchBridge(this, scope).start()
        // A connection belongs to the network it was made on: when the phone's default network
        // changes (Wi-Fi off, mobile data on) it is dead without knowing it, so every computer is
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
                scope.launch { computers.networkChanged() }
            }

            override fun onLost(network: Network) {
                Log.i("Kapelle", "network: $network lost (the current one is $current)")
                if (network != current) return
                current = null
                scope.launch { computers.networkChanged() }
            }
        })
    }

    private fun deviceName(): String =
        Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME)?.takeIf { it.isNotBlank() } ?: Build.MODEL

    /** Whether the keeping service is wanted now, for any of the computers: it asks as it starts. */
    fun wantsKeeping(): Boolean = computers.sessions.value.any { Computers.keeps(it.state.value, _settings.value.stayConnected) }

    /** What the keeping service's notification says now. */
    fun keeping(): Keeping = keepingOf(computers.sessions.value.map { it.state.value })

    private fun watchWork() {
        scope.launch {
            combine(computers.listed, _settings) { all, settings -> all.any { Computers.keeps(it, settings.stayConnected) } }
                .distinctUntilChanged()
                .collect { keep -> if (keep) startKeeping() else stopKeeping() }
        }
        scope.launch {
            computers.listed.map(::keepingOf).distinctUntilChanged().collect { notifications.updateKeeping(it) }
        }
    }

    /** Writes down what each computer says of itself, for the next start of the app. */
    @OptIn(FlowPreview::class)
    private fun keepSeen() {
        scope.launch {
            computers.listed
                .map { all -> all.filter { it.synced }.associate { it.host.key to it.seen } }
                .distinctUntilChanged()
                .debounce(SEEN_AFTER_MS)
                .collect { seen -> if (seen.isNotEmpty()) launch(Dispatchers.IO) { store.saveSeen(seen) } }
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
        computers.wentForeground()
        // The user sees the thread now: its notification has done its work.
        (screen.value as? Screen.Thread)?.let { notifications.cancel(it.at) }
    }

    private fun newSession(host: Host, secret: String?): HostSession = HostSession(
        host,
        identity,
        secret,
        scope,
        onPaired = { paired -> scope.launch { keep(paired) } },
        onNotify = { s, event -> scope.launch { notified(s, event) } },
        // The thread's composer has it, before what was typed there since.
        onHandedBack = { s, thread, text -> drafts.handBack(ThreadRef(s.host.key, thread), text) },
        profile = store.profiles()[host.key],
        seen = store.seen()[host.key],
        away = { !computers.foreground },
    )

    private fun keep(host: Host) {
        store.put(host)
        _hosts.value = store.hosts()
    }

    /**
     * Takes a pairing link: connects with its secret, and keeps the host once welcomed. How it goes
     * is seen in its row among the others, or, the first one, on its own screen.
     */
    fun pair(link: PairingLink) {
        computers.open(link.host, link.secret)
        _screen.value = if (computers.sessions.value.size > 1) Screen.Computers else Screen.Threads
    }

    /** Lets go of a pairing that didn't go through: nothing is left of it, or the computer as it was paired before. */
    fun dropPairing(key: String) {
        val before = _hosts.value.firstOrNull { it.key == key }
        if (before != null) computers.open(before) else computers.remove(key)
    }

    fun removeHost(key: String) {
        computers.remove(key)
        store.remove(key)
        _hosts.value = store.hosts()
        _finishWatched.value -= key
        notifications.cancelAll(key)
        if ((_screen.value as? Screen.Thread)?.at?.host == key) _screen.value = Screen.Threads
    }

    fun openThread(at: ThreadRef) {
        val s = computers.session(at.host) ?: return
        computers.looksAt(at)
        s.openThread(at.thread)
        notifications.cancel(at)
        _screen.value = Screen.Thread(at)
    }

    fun newThread(host: String, project: String) {
        val s = computers.session(host) ?: return
        val state = s.state.value
        // A scratch chat is begun in the profile shown.
        val place = listOfNotNull(host, project, state.shownProfile?.takeIf { state.project(project)?.scratch == true }).joinToString(" ")
        val at = ThreadRef(host, drafts.newThread(place) { state.thread(it) != null })
        computers.looksAt(at)
        s.newThread(project, at.thread)
        _screen.value = Screen.Thread(at)
    }

    fun showComputers() {
        _screen.value = Screen.Computers
    }

    /** One step back; false at the list of threads. */
    fun back(): Boolean = when (val screen = _screen.value) {
        is Screen.Thread -> {
            val at = screen.at
            val state = computers.session(at.host)?.state?.value
            val parent = state?.thread(at.thread)?.task?.parent?.takeIf { state.thread(it) != null }
            if (parent != null) {
                // A task's thread is reached through the one whose agent gave it.
                openThread(at.copy(thread = parent))
            } else {
                computers.looksAt(null)
                _screen.value = Screen.Threads
            }
            true
        }
        Screen.Computers -> {
            _screen.value = Screen.Threads
            true
        }
        Screen.Threads -> false
    }

    /** Whether the thread `at` tells when its turn ends. */
    fun setFinishWatched(at: ThreadRef, watched: Boolean) {
        val (key, thread) = at
        val all = _finishWatched.value
        val threads = (all[key] ?: emptySet()).let { if (watched) it + thread else it - thread }
        val next = all + (key to threads)
        _finishWatched.value = next
        scope.launch(Dispatchers.IO) { store.saveFinishWatched(next) }
    }

    /** Shows `profile`'s projects of the host with key `host`, and keeps it as that host's. */
    fun showProfile(host: String, profile: String) {
        val s = computers.session(host) ?: return
        s.showProfile(profile)
        scope.launch(Dispatchers.IO) { store.saveProfile(host, profile) }
    }

    private fun notified(session: HostSession, event: Event.Notify) {
        val at = ThreadRef(session.host.key, event.thread)
        if (computers.session(at.host) !== session) return
        // It waits anew: what it asked before is no more.
        if (event.kind == "waiting") asks.forget(session, event.thread)
        // A thread waiting for the user always says so; one whose turn ended only if asked to.
        if (event.kind != "waiting" && event.thread !in (_finishWatched.value[at.host] ?: emptySet())) return
        // The user is looking at that thread: nothing to say.
        if (computers.foreground && _screen.value == Screen.Thread(at)) return
        // What it waits on gives the notification its buttons (Allow, Deny, an answer): at once for
        // the thread left open, whose rows are here, else once they were read.
        val here = if (event.kind == "waiting") session.state.value.chat?.takeIf { it.thread == event.thread }?.let { pendingAsk(it.items) } else null
        notifications.thread(session.host, event, here)
        if (event.kind == "waiting" && here == null) {
            scope.launch {
                val ask = asks.of(session, event.thread) ?: return@launch
                if (computers.session(at.host) === session && notifications.shown(at)) notifications.thread(session.host, event, ask, again = true)
            }
        }
    }

    /**
     * A notification's button, done on the computer it was shown for, connecting to it first if need
     * be. The notification goes once done, or says why it couldn't be.
     */
    suspend fun fromNotification(action: WatchAction) {
        val at = ThreadRef(action.host, action.thread)
        val problem = computers.act(action)
        val host = _hosts.value.firstOrNull { it.key == at.host }
        if (problem == null || host == null) notifications.cancel(at) else notifications.failed(host, at.thread, problem)
    }

    /** What was tapped on the watch, done as a notification's button is. */
    suspend fun fromWatch(tapped: WatchAction): Done {
        val at = watched(tapped.thread) ?: ThreadRef(tapped.host, tapped.thread)
        val problem = computers.act(tapped.copy(host = at.host, thread = at.thread))
        // Answered on the watch: the phone's notification has nothing more to say.
        if (problem == null) notifications.cancel(at)
        return Done(problem == null, problem)
    }

    /** The last lines of the thread the watch names `id`, through its computer's session. */
    suspend fun watchLines(id: String): ThreadLines {
        val at = watched(id) ?: return ThreadLines(id, problem = "Open the list again: this thread was shown by an older phone app.")
        val start = System.nanoTime()
        return computers.reading(at.host, failed = { ThreadLines(id, problem = it) }) { session ->
            val ready = (System.nanoTime() - start) / 1_000_000
            if (ready >= org.kapelle.android.wear.SLOW_MS) Log.i("Kapelle", "watch: ${session.host.name} was ready after $ready ms")
            threadLines(session, at.thread).copy(thread = id)
        }
    }

    /** What is opened on the watch, whole. */
    val watchLooks by lazy { org.kapelle.android.wear.WatchLooks(computers) }

    companion object {
        /** What the computers say of themselves is written down once it stays the same this long. */
        const val SEEN_AFTER_MS = 2_000L
    }
}
