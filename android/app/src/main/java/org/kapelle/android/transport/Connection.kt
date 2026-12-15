package org.kapelle.android.transport

import kotlinx.serialization.json.JsonObject
import org.kapelle.android.model.Host
import org.kapelle.android.model.splitAddress
import org.kapelle.android.noise.HandshakeState
import org.kapelle.android.noise.KeyPair
import org.kapelle.android.noise.NoiseException
import org.kapelle.android.noise.toHex
import org.kapelle.android.protocol.Message
import java.io.IOException
import java.io.InputStream
import java.net.InetSocketAddress
import java.net.Socket
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong
import kotlin.concurrent.thread

const val PROLOGUE = "kapelle-remote-1"
const val PING_AFTER_MS = 30_000L
const val CLOSE_AFTER_MS = 75_000L
private const val CONNECT_TIMEOUT_MS = 5_000
/** The relay waits up to 10 s for the host to accept; give it a little more. */
private const val RELAY_ANSWER_MS = 15_000
private const val HANDSHAKE_TIMEOUT_MS = 15_000

/** The host said no: retrying won't help until something changes. */
class RefusedException(val reason: String) : IOException(reason)

/** The host answered with another key than the one pinned. */
class WrongKeyException(message: String) : IOException(message)

/** Who this app says it is in its hello. */
data class Identity(val keyPair: KeyPair, val deviceName: String, val client: String)

/** Opens a TCP connection to a host: its direct addresses in order, then its relay. */
fun interface Dialer {
    fun dial(host: Host): Socket
}

object TcpDialer : Dialer {
    override fun dial(host: Host): Socket {
        val problems = mutableListOf<String>()
        for (address in host.direct) {
            try {
                val (name, port) = splitAddress(address)
                val socket = Socket()
                try {
                    socket.connect(InetSocketAddress(name, port), CONNECT_TIMEOUT_MS)
                    socket.tcpNoDelay = true
                    return socket
                } catch (e: IOException) {
                    socket.close()
                    throw e
                }
            } catch (e: Exception) {
                problems += "$address: ${why(e)}"
            }
        }
        val relay = host.relay
        if (relay != null) {
            try {
                return joinThroughRelay(relay, host.key)
            } catch (e: RefusedException) {
                problems += "relay $relay: ${e.reason}"
            } catch (e: Exception) {
                problems += "relay $relay: ${why(e)}"
            }
        }
        throw IOException(if (problems.isEmpty()) "No address to reach ${host.name} at." else problems.joinToString("; "))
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
    fun joinThroughRelay(relay: String, hostKey: String): Socket {
        val (name, port) = splitAddress(relay)
        val socket = Socket()
        try {
            socket.connect(InetSocketAddress(name, port), CONNECT_TIMEOUT_MS)
            socket.tcpNoDelay = true
            socket.soTimeout = RELAY_ANSWER_MS
            socket.getOutputStream().apply {
                write("JOIN $hostKey\n".toByteArray(Charsets.US_ASCII))
                flush()
            }
            val line = readLine(socket.getInputStream())
            when {
                line == "OK" -> return socket
                line.startsWith("NO") -> throw RefusedException(line.removePrefix("NO").trim().ifEmpty { "the relay doesn't know the host" })
                else -> throw IOException("The relay answered \"$line\".")
            }
        } catch (e: Exception) {
            socket.close()
            throw e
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

/**
 * One connection to a host, after the handshake and the welcome. Messages
 * arrive on a thread of its own, through `onMessage`; `onClosed` is called
 * once, with why.
 */
class Connection private constructor(
    private val socket: Socket,
    private val stream: SecureStream,
    val welcome: Message.Welcome,
) {
    private val closed = AtomicBoolean(false)
    private val lastReceived = AtomicLong(System.currentTimeMillis())
    private val lastPing = AtomicLong(0)
    private var pings = 0L

    fun send(command: JsonObject) = sendRaw(Message.command(command))

    private fun sendRaw(text: String) {
        if (closed.get()) throw IOException("The connection is closed.")
        stream.send(text.toByteArray(Charsets.UTF_8))
    }

    /** Starts reading; events and the end go to the callbacks. */
    fun start(onMessage: (Message) -> Unit, onClosed: (Throwable?) -> Unit) {
        thread(name = "kapelle-reader", isDaemon = true) {
            var why: Throwable? = null
            try {
                while (!closed.get()) {
                    val bytes = stream.receive()
                    lastReceived.set(System.currentTimeMillis())
                    val message = try {
                        Message.parse(String(bytes, Charsets.UTF_8))
                    } catch (e: Exception) {
                        // One message this app can't read doesn't end the connection.
                        android.util.Log.w("Kapelle", "A message that couldn't be read: ${e.message}")
                        continue
                    }
                    when (message) {
                        is Message.Ping -> runCatching { sendRaw(Message.pong(message.n)) }
                        is Message.Refused -> throw RefusedException(message.reason)
                        else -> onMessage(message)
                    }
                }
            } catch (e: Throwable) {
                why = e
            } finally {
                val first = closed.compareAndSet(false, true)
                runCatching { socket.close() }
                if (first) onClosed(why) else onClosed(null)
            }
        }
        thread(name = "kapelle-pinger", isDaemon = true) {
            while (!closed.get()) {
                try {
                    Thread.sleep(1_000)
                } catch (_: InterruptedException) {
                    break
                }
                val now = System.currentTimeMillis()
                val quiet = now - lastReceived.get()
                if (quiet >= CLOSE_AFTER_MS) {
                    android.util.Log.w("Kapelle", "Nothing from the host for ${quiet / 1000} s; closing.")
                    runCatching { socket.close() }
                    break
                }
                if (quiet >= PING_AFTER_MS && now - lastPing.get() >= PING_AFTER_MS) {
                    lastPing.set(now)
                    runCatching { sendRaw(Message.ping(++pings)) }
                }
            }
        }
    }

    fun close() {
        closed.set(true)
        runCatching { socket.close() }
    }

    val isOpen get() = !closed.get()

    companion object {
        /**
         * Dials `host`, runs the handshake, checks the host's key is the
         * pinned one, says hello (with `pairSecret` when pairing) and waits
         * for the welcome. Blocks.
         */
        fun open(host: Host, identity: Identity, pairSecret: String?, dialer: Dialer = TcpDialer): Connection {
            val socket = dialer.dial(host)
            try {
                socket.soTimeout = HANDSHAKE_TIMEOUT_MS
                val input = socket.getInputStream()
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
                stream.send(Message.hello(identity.deviceName, identity.client, pairSecret).toByteArray(Charsets.UTF_8))
                while (true) {
                    when (val answer = Message.parse(String(stream.receive(), Charsets.UTF_8))) {
                        is Message.Welcome -> {
                            socket.soTimeout = 0
                            return Connection(socket, stream, answer)
                        }
                        is Message.Refused -> throw RefusedException(answer.reason)
                        is Message.Ping -> stream.send(Message.pong(answer.n).toByteArray(Charsets.UTF_8))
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
