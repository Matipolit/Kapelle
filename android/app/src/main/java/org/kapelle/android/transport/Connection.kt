package org.kapelle.android.transport

import kotlinx.serialization.json.JsonObject
import org.kapelle.android.model.Host
import org.kapelle.android.model.splitAddress
import org.kapelle.android.noise.HandshakeState
import org.kapelle.android.noise.KeyPair
import org.kapelle.android.noise.NoiseException
import org.kapelle.android.noise.toHex
import org.kapelle.android.protocol.Kwire
import org.kapelle.android.protocol.KwireDecoder
import org.kapelle.android.protocol.KwireEncoder
import org.kapelle.android.protocol.KwireException
import org.kapelle.android.protocol.Message
import org.kapelle.android.protocol.Resume
import java.io.IOException
import java.io.InputStream
import java.net.InetSocketAddress
import java.net.Socket
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.thread
import kotlin.concurrent.withLock

const val PROLOGUE = "kapelle-remote-1"
const val PING_AFTER_MS = 30_000L
const val CLOSE_AFTER_MS = 75_000L
/** Long enough for a connect whose first packets are lost: they go again after 1, 3 and 7 s. */
private const val CONNECT_TIMEOUT_MS = 10_000
/** The relay waits up to 10 s for the host to accept; give it a little more. */
private const val RELAY_ANSWER_MS = 15_000
private const val HANDSHAKE_TIMEOUT_MS = 15_000

/** The host said no: retrying won't help until something changes. */
class RefusedException(val reason: String) : IOException(reason)

/** The host answered with another key than the one pinned. */
class WrongKeyException(message: String) : IOException(message)

/** The host went on with a conversation from where this app can't: it is let go, and a new one begun. */
class OutOfStepException : IOException("The connection couldn't go on where it was.")

/** Who this app says it is in its hello. */
data class Identity(val keyPair: KeyPair, val deviceName: String, val client: String)

/** Opens a TCP connection to a host: its direct addresses in order, then its relay. */
fun interface Dialer {
    fun dial(host: Host): Socket
}

object TcpDialer : Dialer {
    /** How long the direct addresses have before the relay is tried beside them. */
    const val RELAY_HEAD_START_MS = 500L

    /**
     * Every direct address at once, and the relay after a head start; the first to answer is
     * kept, the rest closed. On mobile data the host's LAN addresses only time out, and tried one
     * by one they kept the relay waiting for seconds each.
     */
    override fun dial(host: Host): Socket {
        val relay = host.relay
        val attempts = host.direct.map { address -> address to { connect(address) } } +
            listOfNotNull(relay?.let { "relay $it" to { joinThroughRelay(it, host.key) } })
        if (attempts.isEmpty()) throw IOException("No address to reach ${host.name} at.")
        val results = java.util.concurrent.LinkedBlockingQueue<Pair<String, Result<Socket>>>()
        val won = AtomicBoolean(false)
        for ((label, attempt) in attempts) {
            thread(name = "kapelle-dial", isDaemon = true) {
                if (label.startsWith("relay ") && host.direct.isNotEmpty()) {
                    Thread.sleep(RELAY_HEAD_START_MS)
                    if (won.get()) {
                        results.put(label to Result.failure(IOException("not needed")))
                        return@thread
                    }
                }
                val result = runCatching { attempt() }
                val socket = result.getOrNull()
                if (socket != null && !won.compareAndSet(false, true)) {
                    // Another answered first.
                    runCatching { socket.close() }
                    results.put(label to Result.failure(IOException("not needed")))
                } else {
                    results.put(label to result)
                }
            }
        }
        val problems = mutableListOf<String>()
        repeat(attempts.size) {
            val (label, result) = results.take()
            result.getOrNull()?.let { return it }
            val e = result.exceptionOrNull()
            problems += "$label: ${if (e is RefusedException) e.reason else why(e as? Exception ?: IOException(e))}"
        }
        throw IOException(problems.joinToString("; "))
    }

    /** A socket connected to `address` and, with `greet`, greeted there; closed again when either fails. */
    private fun connect(address: String, greet: (Socket) -> Unit = {}): Socket {
        val (name, port) = splitAddress(address)
        val socket = Socket()
        try {
            socket.connect(InetSocketAddress(name, port), CONNECT_TIMEOUT_MS)
            socket.tcpNoDelay = true
            greet(socket)
            return socket
        } catch (e: Exception) {
            socket.close()
            throw e
        }
    }

    /** What went wrong, in a few words for the user. */
    fun why(e: Exception): String = when (e) {
        is java.net.ConnectException -> "nothing listens there"
        is java.net.SocketTimeoutException -> "no answer"
        is java.net.UnknownHostException -> "unknown address"
        is java.net.NoRouteToHostException -> "no route"
        is NumberFormatException, is IllegalArgumentException -> "not an address"
        else -> e.message ?: e.javaClass.simpleName
    }

    /** `JOIN <key>\n`, then `OK\n` (the host is on the line) or `NO <reason>\n`. */
    private fun joinThroughRelay(relay: String, hostKey: String): Socket = connect(relay) { socket ->
        socket.soTimeout = RELAY_ANSWER_MS
        socket.getOutputStream().apply {
            write("JOIN $hostKey\n".toByteArray(Charsets.US_ASCII))
            flush()
        }
        val line = readLine(socket.getInputStream())
        when {
            line == "OK" -> {}
            line.startsWith("NO") -> throw RefusedException(line.removePrefix("NO").trim().ifEmpty { "the relay doesn't know the host" })
            else -> throw IOException("The relay answered \"$line\".")
        }
    }

    /** One line, without its `\n`, read a byte at a time so nothing after it is taken. */
    private fun readLine(input: InputStream): String {
        val bytes = java.io.ByteArrayOutputStream()
        while (true) {
            val b = input.read()
            if (b < 0) throw IOException("The relay closed the connection.")
            if (b == '\n'.code) break
            if (bytes.size() >= 200) throw IOException("The relay's answer is too long.")
            bytes.write(b)
        }
        return bytes.toString(Charsets.US_ASCII.name()).trimEnd('\r')
    }
}

/** `input`, noting when bytes last came: a message that takes long to arrive is no silence. */
private class HeardStream(private val input: InputStream) : InputStream() {
    val last = AtomicLong(System.currentTimeMillis())

    override fun read(): Int = input.read().also { if (it >= 0) last.set(System.currentTimeMillis()) }
    override fun read(b: ByteArray, off: Int, len: Int): Int = input.read(b, off, len).also { if (it > 0) last.set(System.currentTimeMillis()) }
}

/**
 * One connection to a host, after the handshake and the welcome. Messages
 * arrive on a thread of its own, through `onMessage`; `onClosed` is called
 * once, with why.
 */
class Connection private constructor(
    private val socket: Socket,
    private val stream: SecureStream,
    val welcome: Message.Welcome,
    private val lastReceived: AtomicLong,
    /** In kwire2: the conversation held over it, which may go on over another. */
    val steady: Steady?,
    /** It goes on with the conversation that was: the host has the thread open, and nothing is sent anew. */
    val resumed: Boolean,
) {
    private val closed = AtomicBoolean(false)
    /** The conversation can't go on over another connection: the host ended it, or the two are out of step. */
    @Volatile var over = false
        private set
    private val line = steady?.let { Line(it, System.currentTimeMillis()) }
    /** [line]'s, and `turn` its waking: there is something to send, or to wait for. */
    private val lock = ReentrantLock()
    private val turn = lock.newCondition()
    private val lastPing = AtomicLong(0)
    private var pings = 0L
    /** Sends the pings, and closes a connection the host has gone quiet on. */
    @Volatile private var pinger: Thread? = null
    /** After the welcome, when the host speaks kwire: one encoder and one decoder for the connection. */
    private val encoder = if (welcome.codec == Kwire.NAME) KwireEncoder() else null
    private val decoder = if (welcome.codec == Kwire.NAME) KwireDecoder() else null
    /** A frame is encoded and sent in one go: the other side reads them in the order encoded. */
    private val sendLock = Any()

    /** Sends `command`. In kwire2 it is said whatever becomes of this connection: the next one brings it. */
    fun send(command: JsonObject) {
        if (steady == null) return sendMessage(Message.command(command))
        steady.put(Message.command(command))
        wake()
    }

    private fun wake() = lock.withLock { turn.signalAll() }

    /** Waits, at most `timeout`, until the host has all that was sent, as far as that can be known. */
    fun arrived(timeout: Long) {
        val until = System.currentTimeMillis() + timeout
        lock.withLock {
            while (steady != null && !closed.get() && steady.unconfirmed().isNotEmpty()) {
                val left = until - System.currentTimeMillis()
                if (left <= 0) return
                turn.await(left, TimeUnit.MILLISECONDS)
            }
        }
    }

    /** Takes a record of the host's; its messages. */
    private fun heard(record: ByteArray): List<JsonObject> {
        val taken = try {
            lock.withLock {
                // Let go of, it leaves the conversation alone: another connection may have it.
                if (closed.get()) throw IOException("The connection is closed.")
                line!!.take(record, System.currentTimeMillis()).also { turn.signalAll() }
            }
        } catch (e: KwireException) {
            over = true
            throw e
        }
        if (taken.over) over = true
        return taken.messages
    }

    /** Sends what [line] says is to go, until the connection ends. */
    private fun sendRecords() {
        try {
            while (true) {
                val record = lock.withLock {
                    if (closed.get()) return
                    val now = System.currentTimeMillis()
                    line!!.heard = lastReceived.get()
                    if (line.dead(now)) throw IOException("Nothing from the host for ${PATIENCE_MS / 1000} s.")
                    line.next(now).also { if (it == null) turn.await((line.lookAt() - now).coerceAtLeast(1), TimeUnit.MILLISECONDS) }
                }
                if (record != null) stream.sendPiece(record)
            }
        } catch (_: InterruptedException) {
        } catch (e: IOException) {
            if (!closed.get()) android.util.Log.w("Kapelle", "connection: ${e.message}; closing")
        } finally {
            // The reader sees it, and says that it ended.
            runCatching { socket.close() }
        }
    }

    private fun sendMessage(message: JsonObject) {
        if (closed.get()) throw IOException("The connection is closed.")
        synchronized(sendLock) {
            stream.send(encoder?.encode(message) ?: message.toString().toByteArray(Charsets.UTF_8))
        }
    }

    /** Starts reading; events and the end go to the callbacks. */
    fun start(onMessage: (Message) -> Unit, onClosed: (Throwable?) -> Unit) {
        thread(name = "kapelle-reader", isDaemon = true) {
            var why: Throwable? = null
            try {
                while (steady != null && !closed.get() && !over) {
                    val record = stream.receivePiece()
                    synchronized(steady.hearing) {
                        for (element in heard(record)) {
                            runCatching { Message.from(element) }
                                .onFailure { android.util.Log.w("Kapelle", "A message that couldn't be read: ${it.message}") }
                                .onSuccess(onMessage)
                        }
                    }
                }
                while (steady == null && !closed.get()) {
                    val bytes = stream.receive()
                    // A kwire frame that can't be read ends the connection: what follows can't be read either.
                    val element = decoder?.decode(bytes)
                    val message = try {
                        if (element != null) Message.from(element) else Message.parse(String(bytes, Charsets.UTF_8))
                    } catch (e: Exception) {
                        // One message this app can't read doesn't end the connection.
                        android.util.Log.w("Kapelle", "A message that couldn't be read: ${e.message}")
                        continue
                    }
                    when (message) {
                        is Message.Ping -> runCatching { sendMessage(Message.pong(message.n)) }
                        is Message.Refused -> throw RefusedException(message.reason)
                        else -> onMessage(message)
                    }
                }
            } catch (e: Throwable) {
                why = e
            } finally {
                val first = closed.compareAndSet(false, true)
                runCatching { socket.close() }
                pinger?.interrupt()
                wake()
                if (first) android.util.Log.i("Kapelle", "connection: ended: ${why?.toString() ?: "the host closed it"}")
                if (first) onClosed(why) else onClosed(null)
            }
        }
        pinger = thread(name = if (steady != null) "kapelle-writer" else "kapelle-pinger", isDaemon = true) {
            if (steady != null) sendRecords()
            else while (!closed.get()) {
                val now = System.currentTimeMillis()
                val heard = lastReceived.get()
                val quiet = now - heard
                if (quiet >= CLOSE_AFTER_MS) {
                    android.util.Log.w("Kapelle", "Nothing from the host for ${quiet / 1000} s; closing.")
                    runCatching { socket.close() }
                    break
                }
                if (quiet >= PING_AFTER_MS && now - lastPing.get() >= PING_AFTER_MS) {
                    lastPing.set(now)
                    runCatching { sendMessage(Message.ping(++pings)) }
                }
                // Asleep until a ping may be due or the host has been quiet too long; what comes
                // meanwhile only moves those on, seen on waking.
                val next = minOf(heard + CLOSE_AFTER_MS, maxOf(heard, lastPing.get()) + PING_AFTER_MS)
                try {
                    Thread.sleep((next - System.currentTimeMillis()).coerceAtLeast(1))
                } catch (_: InterruptedException) {
                    break
                }
            }
        }
    }

    fun close() {
        // Who let it go, with the stack: a connection dropped in the background is otherwise a mystery.
        if (!closed.get()) android.util.Log.i("Kapelle", "connection: closed by the app", Throwable("closed here"))
        // Under the lock: once this returns, the conversation is as this connection leaves it.
        lock.withLock {
            closed.set(true)
            turn.signalAll()
        }
        runCatching { socket.close() }
        pinger?.interrupt()
    }

    val isOpen get() = !closed.get()

    companion object {
        /**
         * Dials `host`, runs the handshake, checks the host's key is the
         * pinned one, says hello (with `pairSecret` when pairing) and waits
         * for the welcome. Blocks. `going`: the conversation to go on with, if the host still has
         * it: `ask` says from where just before the hello, or null when another dial has
         * overtaken this one, which then ends; `resume` goes on, unless it was meanwhile.
         * `asking`: only for the welcome; the host sends nothing after it.
         */
        fun open(
            host: Host,
            identity: Identity,
            pairSecret: String?,
            dialer: Dialer = TcpDialer,
            going: Steady? = null,
            asking: Boolean = false,
            ask: (Steady) -> Resume? = { it.ask() },
            resume: (Steady, Long) -> Boolean = { steady, theirs -> steady.resume(theirs) },
        ): Connection {
            val socket = dialer.dial(host)
            try {
                socket.soTimeout = HANDSHAKE_TIMEOUT_MS
                val input = HeardStream(socket.getInputStream())
                val output = socket.getOutputStream()
                val handshake = HandshakeState(true, identity.keyPair, PROLOGUE.toByteArray(Charsets.US_ASCII))
                output.writeFrame(handshake.writeMessage(ByteArray(0)))
                handshake.readMessage(input.readFrame())
                val theirs = handshake.remoteStatic!!.toHex()
                if (theirs != host.key.lowercase()) {
                    throw WrongKeyException("${host.name} answered with another key than the one paired: not the same Kapelle, or someone in between.")
                }
                output.writeFrame(handshake.writeMessage(ByteArray(0)))
                val stream = SecureStream(input, output, handshake.finish())
                val hello = Message.hello(identity.deviceName, identity.client, pairSecret, resume = going?.let { ask(it) ?: throw IOException("Another connection took over.") }, asking = asking)
                stream.send(hello.toString().toByteArray(Charsets.UTF_8))
                while (true) {
                    when (val answer = Message.parse(String(stream.receive(), Charsets.UTF_8))) {
                        is Message.Welcome -> {
                            socket.soTimeout = 0
                            // The writer may be stuck in a send when the network dies; so the reader too gives up.
                            // An idle connection is pinged, and answered, well before.
                            if (answer.codec == Kwire.NAME2) socket.soTimeout = (IDLE_MS + PATIENCE_MS + 5_000).toInt()
                            if (answer.codec != Kwire.NAME2) return Connection(socket, stream, answer, input.last, null, false)
                            val resumed = going != null && answer.resumed != null && resume(going, answer.resumed)
                            // The host goes on with what this app can't: not over this connection.
                            if (answer.resumed != null && !resumed) throw OutOfStepException()
                            val steady = going?.takeIf { resumed } ?: Steady(answer.session ?: throw IOException("The host named no conversation."))
                            return Connection(socket, stream, answer, input.last, steady, resumed)
                        }
                        is Message.Refused -> throw RefusedException(answer.reason)
                        is Message.Ping -> stream.send(Message.pong(answer.n).toString().toByteArray(Charsets.UTF_8))
                        else -> {}
                    }
                }
            } catch (e: NoiseException) {
                socket.close()
                throw IOException("The handshake failed: ${e.message}", e)
            } catch (e: Throwable) {
                socket.close()
                throw e
            }
        }
    }
}
