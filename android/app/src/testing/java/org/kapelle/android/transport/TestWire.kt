package org.kapelle.android.transport

import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.EventReader
import kotlin.concurrent.thread

/** A host made of the same Rust as the app's connection (`crates/android/src/testing.rs`): not in a release. */
internal object TestWire {
    init {
        Wire
    }

    /** Listens on `port` (0: a free one) with a private key in hex: `<number> <port>`. */
    external fun listen(port: Int, private: ByteArray): ByteArray?
    /** Waits for the next client: `<number>\n<its key>\n<the line it said to `relay`>`; null: none that shook hands. */
    external fun accept(id: Int, relay: ByteArray): ByteArray?
    external fun stop(id: Int): IntArray?
    /** The next message of a host that is measured, sealed; of a new one unless `anew` is 0. */
    external fun seal(anew: Int, message: ByteArray): ByteArray?
    /** Those bytes as the app's connection hands them on. */
    external fun unseal(sealed: ByteArray): ByteArray?
}

/** Listens as a host with `key`, `serve` called on a thread of its own for each client. `relay`: it is reached through one, which gives this answer to the client's first line. */
class TestHost(private val key: AppKey, port: Int = 0, private val relay: String? = null, private val serve: (Client) -> Unit) {
    /** `line`: what it said first, to a relay. */
    class Client(private val id: Int, val peer: String, val line: String) {
        /** Whether it is let in: not by a relay that says no. */
        val joined get() = id != 0
        /** Its next message; null once it is gone. */
        fun receive(): String? = Wire.next(id)?.decodeToString()
        fun send(json: String) = check(Wire.send(id, json.encodeToByteArray()) != null) { "It is gone." }
        fun close() { Wire.close(id) }
    }

    private val id: Int
    val port: Int
    @Volatile private var stopped = false
    private val clients = mutableListOf<Client>()

    init {
        val (id, bound) = TestWire.listen(port, key.hex.encodeToByteArray())!!.decodeToString().split(' ').map { it.toInt() }
        this.id = id
        this.port = bound
        thread(isDaemon = true) {
            while (!stopped) {
                val (client, peer, line) = TestWire.accept(id, (relay ?: "").encodeToByteArray())?.decodeToString()?.split('\n') ?: continue
                val came = Client(client.toInt(), peer, line)
                synchronized(clients) { clients += came }
                thread(isDaemon = true) { runCatching { serve(came) } }
            }
        }
    }

    /** Goes away at once, its connections with it. */
    fun stop() {
        stopped = true
        TestWire.stop(id)
        synchronized(clients) { clients.toList().also { clients.clear() } }.forEach { it.close() }
    }
}

/** What a host sends, sealed, and how the app has it. */
class Sealed {
    private var anew = 1
    private val events = EventReader()

    fun seal(event: String): ByteArray = TestWire.seal(anew, """{"event":$event}""".encodeToByteArray())!!.also { anew = 0 }

    fun open(bytes: ByteArray): Event {
        val come = TestWire.unseal(bytes)!!
        val at = come.indexOf('\n'.code.toByte())
        return events.read(String(come, 0, at), String(come, at + 1, come.size - at - 1))
    }
}
