package org.kapelle.android.transport

import android.util.Log
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import org.kapelle.android.model.Host
import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.Welcome
import org.kapelle.android.protocol.EventReader
import org.kapelle.android.protocol.wireJson
import java.io.IOException
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

/** The host said no: retrying won't help until something changes. */
class RefusedException(val reason: String) : IOException(reason)

/** Another key than the one pinned answered. */
class WrongKeyException(message: String) : IOException(message)

/** Who this app says it is in its hello. */
data class Identity(val key: AppKey, val deviceName: String, val client: String)

/**
 * One connection to a host, after the welcome. Events arrive on a thread of its own, through
 * `onEvent`; `onClosed` is called once, with why. Pings are answered, and a host gone quiet is
 * given up, in Rust.
 */
class Connection private constructor(private val id: Int, val welcome: Welcome) {
    private val closed = AtomicBoolean(false)
    val isOpen get() = !closed.get()

    /** Sends `command`, waiting until it is written. */
    fun send(command: JsonObject) {
        val message = buildJsonObject { put("command", command) }
        if (closed.get() || Wire.send(id, message.toString().encodeToByteArray()) == null) throw IOException("The connection is closed.")
    }

    fun start(onEvent: (Event) -> Unit, onClosed: (Throwable?) -> Unit) {
        thread(name = "kapelle-reader", isDaemon = true) {
            val events = EventReader()
            val why = try {
                while (true) {
                    val come = Wire.next(id) ?: break
                    val at = come.indexOf('\n'.code.toByte())
                    try {
                        onEvent(events.read(String(come, 0, at), String(come, at + 1, come.size - at - 1)))
                    } catch (e: Exception) {
                        // One event this app can't read doesn't end the connection.
                        Log.w("Kapelle", "An event that couldn't be read: ${e.message}")
                    }
                }
                Wire.why(id)?.decodeToString()?.let(::problem)
            } catch (e: Throwable) {
                // One too large for the memory there is ends the connection, not the app.
                IOException("What came couldn't be taken: ${e.message}", e)
            }
            if (closed.compareAndSet(false, true)) {
                Log.i("Kapelle", "connection: ended: $why")
                Wire.close(id)
                onClosed(why)
            } else onClosed(null)
        }
    }

    fun close() {
        if (!closed.compareAndSet(false, true)) return
        // Who let it go, with the stack: a connection dropped in the background is otherwise a mystery.
        Log.i("Kapelle", "connection: closed by the app", Throwable("closed here"))
        Wire.close(id)
    }

    companion object {
        /**
         * Reaches `host` at any of its addresses or through its relay, checks that its key is the
         * pinned one, says hello (with `pairSecret` when pairing) and waits for the welcome. Blocks.
         */
        fun open(host: Host, identity: Identity, pairSecret: String?): Connection {
            val asked = buildJsonObject {
                put("key", host.key)
                putJsonArray("direct") { host.direct.forEach { add(kotlinx.serialization.json.JsonPrimitive(it)) } }
                put("relay", host.relay)
                put("name", identity.deviceName)
                put("client", identity.client)
                put("pair", pairSecret)
            }
            val said = Wire.open(asked.toString().encodeToByteArray(), identity.key.hex.encodeToByteArray())?.decodeToString() ?: throw IOException("It couldn't be tried.")
            val id = said.substringBefore('\n').toIntOrNull() ?: throw problem(said, host)
            val welcome = try {
                wireJson.decodeFromString(Welcome.serializer(), said.substringAfter('\n'))
            } catch (e: Exception) {
                Wire.close(id)
                throw IOException("Its welcome couldn't be read: ${e.message}", e)
            }
            return Connection(id, welcome)
        }

        private fun problem(said: String, host: Host? = null): IOException {
            val words = said.substringAfter('\n')
            return when (said.substringBefore('\n')) {
                "refused" -> RefusedException(words)
                "key" -> WrongKeyException("${host?.name} answered with another key than the one paired: not the same Kapelle, or someone in between.")
                else -> IOException(words)
            }
        }
    }
}
