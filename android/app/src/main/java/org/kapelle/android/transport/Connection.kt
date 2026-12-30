package org.kapelle.android.transport

import android.util.Log
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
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

/** The host went on with a conversation from where this app can't: it is let go, and a new one begun. */
class OutOfStepException(message: String) : IOException(message)

/** How long the host keeps the app's place in a conversation with no connection. */
const val KEPT_FOR_MS = 10 * 60_000L

/** Who this app says it is in its hello. */
data class Identity(val key: AppKey, val deviceName: String, val client: String)

/** `command` as a message to the host. */
private fun messageOf(command: JsonObject) = buildJsonObject { put("command", command) }.toString().encodeToByteArray()

/**
 * A kwire2 conversation with a host, which outlives its connections (`crates/android/src/talk.rs`):
 * what is said in it arrives, whatever becomes of the connection there is, or [over] gives it back.
 */
class Talk internal constructor(internal val id: Int) {
    /** What it has read stays known from one connection to the next, as Rust takes it to. */
    internal val events = EventReader()
    /** Held while an event is taken and handled: the reader of a connection let go ends before the next one's begins. */
    internal val hearing = Any()

    /** Says `command`, connected or not. */
    fun say(command: JsonObject) {
        Wire.say(id, messageOf(command))
    }

    /** Waits, at most `timeout`, until the host has all that was said so far. */
    fun arrived(timeout: Long) {
        Wire.arrived(id, "$timeout".encodeToByteArray())
    }

    /** Lets go of it: the commands that aren't known to have arrived. */
    fun over(): List<JsonObject> =
        Wire.over(id)?.decodeToString()?.let { wireJson.parseToJsonElement(it).jsonArray.mapNotNull { said -> said.jsonObject["command"] as? JsonObject } } ?: emptyList()
}

/**
 * One connection to a host, after the welcome. Events arrive on a thread of its own, through
 * `onEvent`; `onClosed` is called once, with why. Pings are answered, and a host gone quiet is
 * given up, in Rust.
 */
class Connection private constructor(
    private val id: Int,
    val welcome: Welcome,
    /** In kwire2: the conversation held over it, which may go on over another. */
    val talk: Talk?,
    /** It goes on with the conversation that was: the host has the thread open, and nothing is sent anew. */
    val resumed: Boolean,
) {
    private val closed = AtomicBoolean(false)
    val isOpen get() = !closed.get()
    /** The conversation can't go on over another connection: the host ended it, or the two are out of step. */
    @Volatile var over = false
        private set

    /** Sends `command`, waiting until it is written; in a conversation, which brings it, at once. */
    fun send(command: JsonObject) {
        if (talk != null) return talk.say(command)
        if (closed.get() || Wire.send(id, messageOf(command)) == null) throw IOException("The connection is closed.")
    }

    fun start(onEvent: (Event) -> Unit, onClosed: (Throwable?) -> Unit) {
        thread(name = "kapelle-reader", isDaemon = true) {
            val events = talk?.events ?: EventReader()
            val why = try {
                synchronized(talk?.hearing ?: this) {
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
                }
                Wire.why(id)?.decodeToString()?.let(::problem)
            } catch (e: Throwable) {
                // One too large for the memory there is ends the connection, not the app.
                over = true
                IOException("What came couldn't be taken: ${e.message}", e)
            }
            if (why is OutOfStepException) over = true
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

    /** Closes one that nobody wants any more, and the conversation it began. */
    fun drop() {
        close()
        if (!resumed) talk?.over()
    }

    companion object {
        /**
         * Reaches `host` at any of its addresses or through its relay, checks that its key is the
         * pinned one, says hello (with `pairSecret` when pairing) and waits for the welcome. Blocks.
         * `going`: the conversation to go on with, if the host still has it; of several dials that
         * would, those of the latest `run` may. `asking`: only for the welcome; the host sends
         * nothing after it.
         */
        fun open(host: Host, identity: Identity, pairSecret: String?, going: Talk? = null, run: Int = 0, asking: Boolean = false): Connection {
            val asked = buildJsonObject {
                put("key", host.key)
                putJsonArray("direct") { host.direct.forEach { add(JsonPrimitive(it)) } }
                put("relay", host.relay)
                put("name", identity.deviceName)
                put("client", identity.client)
                put("pair", pairSecret)
                put("going", going?.id ?: 0)
                put("run", run)
                put("asking", asking)
            }
            val said = Wire.open(asked.toString().encodeToByteArray(), identity.key.hex.encodeToByteArray())?.decodeToString() ?: throw IOException("It couldn't be tried.")
            val numbers = said.substringBefore('\n').split(' ').map { it.toIntOrNull() ?: throw problem(said, host) }
            val (id, talk, resumed) = numbers
            val held = if (resumed == 1) going else talk.takeIf { it != 0 }?.let(::Talk)
            val welcome = try {
                wireJson.decodeFromString(Welcome.serializer(), said.substringAfter('\n'))
            } catch (e: Exception) {
                Wire.close(id)
                if (resumed == 0) held?.over()
                throw IOException("Its welcome couldn't be read: ${e.message}", e)
            }
            return Connection(id, welcome, held, resumed == 1)
        }

        private fun problem(said: String, host: Host? = null): IOException {
            val words = said.substringAfter('\n')
            return when (said.substringBefore('\n')) {
                "refused" -> RefusedException(words)
                "key" -> WrongKeyException("${host?.name} answered with another key than the one paired: not the same Kapelle, or someone in between.")
                "over" -> OutOfStepException(words)
                else -> IOException(words)
            }
        }
    }
}
