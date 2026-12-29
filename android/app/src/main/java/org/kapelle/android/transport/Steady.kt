package org.kapelle.android.transport

import kotlinx.serialization.json.JsonObject
import org.kapelle.android.protocol.KwireDecoder
import org.kapelle.android.protocol.KwireEncoder
import org.kapelle.android.protocol.KwireException
import org.kapelle.android.protocol.Resume

private const val HAVE = 1
private const val PING = 2
private const val PONG = 4
private const val OVER = 8

/** The most of the stream in one record: what a break loses of what had arrived. */
internal const val RECORD = 8 * 1024
/** The most that is on its way at once. */
private const val SEND_WINDOW = 256 * 1024
/** What came is confirmed with whatever goes, or once there is this much of it, or after this long. */
private const val CONFIRM_BYTES = 16 * 1024
private const val CONFIRM_AFTER_MS = 1_000L
/** Waiting for an answer and hearing nothing for this long, the app takes the connection for dead. */
internal const val PATIENCE_MS = 25_000L
/** With nothing heard for this long, and nothing to say, it pings. */
internal const val IDLE_MS = 30_000L
/** How long the host keeps the app's place with no connection. */
const val KEPT_FOR_MS = 10 * 60_000L

/**
 * The app's side of a kwire2 conversation, which outlives its connection: what it says and what
 * it hears, each one stream of bytes, and what it said that the host isn't known to have. After a
 * break both say how much they have and go on from there, so nothing is lost or done twice. The
 * host's `crates/core/src/access/steady.rs` is the reference and `docs/kwire.md` the format.
 * Used under its own lock by the connection's threads.
 */
class Steady(
    /** What names it to the host, as its first welcome said. */
    val session: String,
) {
    private val encoder = KwireEncoder(second = true)
    private val decoder = KwireDecoder(second = true)

    /** Said and not known to have arrived: from `had` on in the stream. */
    private val kept = Pile()
    private var had = 0L
    private var sent = 0L

    /** What came of a batch not whole yet. */
    private val partial = Pile()
    /** How much of the host's stream came. */
    var have = 0L
        private set
    private var told = 0L
    /** Each command said and not known to have arrived, by where it ends. */
    private val said = ArrayDeque<Pair<Long, JsonObject>>()

    private val end get() = had + kept.size
    val unsent get() = (end - sent).toInt()
    val onItsWay get() = (sent - had).toInt()
    val untold get() = have - told

    @Synchronized
    fun put(message: JsonObject) {
        val batch = encoder.batch(listOf(message))
        kept.add(varint(batch.size.toLong()))
        kept.add(batch)
        said.addLast(end to message)
    }

    /** What was said and isn't known to have arrived. */
    @Synchronized
    fun unconfirmed(): List<JsonObject> = said.map { it.second }

    /** The next record, with `marks`: what there is to confirm, and the next piece of the stream. */
    @Synchronized
    internal fun record(marks: Int): ByteArray {
        val confirm = if (untold > 0) varint(untold) else ByteArray(0)
        told = have
        val at = onItsWay
        val piece = minOf(unsent, RECORD)
        val out = ByteArray(1 + confirm.size + piece)
        out[0] = (if (confirm.isNotEmpty()) marks or HAVE else marks).toByte()
        confirm.copyInto(out, 1)
        kept.copy(at, piece).copyInto(out, 1 + confirm.size)
        sent += piece
        return out
    }

    internal class Taken(val messages: List<JsonObject>, val ping: Boolean, val pong: Boolean, val over: Boolean)

    /** Takes a record; throws when the two sides are out of step and can't go on. */
    @Synchronized
    internal fun take(record: ByteArray): Taken {
        if (record.isEmpty()) throw KwireException("an empty record")
        val marks = record[0].toInt() and 0xff
        if (marks and (HAVE or PING or PONG or OVER).inv() != 0) throw KwireException("a record's mark this app doesn't know")
        var at = 1
        if (marks and HAVE != 0) {
            val (more, after) = varintAt(at) { record.getOrNull(it) } ?: throw KwireException("a record that ends early")
            if (more < 0 || more > onItsWay) throw KwireException("more is had than was sent")
            confirmed(had + more)
            at = after
        }
        have += record.size - at
        partial.add(record, at)
        val messages = ArrayList<JsonObject>()
        var read = 0
        while (true) {
            val (length, after) = varintAt(read) { partial.getOrNull(it) } ?: break
            if (length < 0 || length > MAX_JSON) throw KwireException("a batch over the limit")
            if (length > partial.size - after) break
            messages += decoder.readBatch(partial.copy(after, length.toInt()))
            read = after + length.toInt()
        }
        partial.drop(read)
        return Taken(messages, marks and PING != 0, marks and PONG != 0, marks and OVER != 0)
    }

    private fun confirmed(upTo: Long) {
        kept.drop((upTo - had).toInt())
        had = upTo
        while (said.isNotEmpty() && said.first().first <= upTo) said.removeFirst()
    }

    private var turns = 0L
    /**
     * Held while what came is taken and handed on: the reader of a connection let go finishes
     * before the next one's begins, or the older could undo the newer.
     */
    val hearing = Any()

    /** What a new connection's hello says to go on with it. The host takes none from before the last it took. */
    @Synchronized
    fun ask() = Resume(session, have, ++turns)

    /** Goes on over a new connection with a host that has `theirs` bytes of what was said; false when it can't have. */
    @Synchronized
    fun resume(theirs: Long): Boolean {
        if (theirs !in had..end) return false
        confirmed(theirs)
        sent = theirs
        told = have
        return true
    }

    private companion object {
        fun varint(n: Long): ByteArray {
            val out = ByteArray(10)
            var v = n
            var at = 0
            while (v and 0x7fL.inv() != 0L) {
                out[at++] = ((v and 0x7f) or 0x80).toByte()
                v = v ushr 7
            }
            out[at++] = v.toByte()
            return out.copyOf(at)
        }

        /** The varint at `at` and where it ends; null: more of it is to come. */
        fun varintAt(at: Int, byte: (Int) -> Byte?): Pair<Long, Int>? {
            var n = 0L
            for (i in 0 until 10) {
                val b = (byte(at + i) ?: return null).toInt() and 0xff
                n = n or ((b and 0x7f).toLong() shl (7 * i))
                if (b < 0x80) return n to at + i + 1
            }
            throw KwireException("a varint too long")
        }
    }
}

/** Bytes added at one end and dropped at the other; what is left moves only to make room. */
private class Pile {
    private var bytes = ByteArray(1024)
    private var from = 0
    private var to = 0

    val size get() = to - from

    fun add(more: ByteArray, at: Int = 0) {
        val length = more.size - at
        if (to + length > bytes.size) {
            val left = size
            val into = if (left + length > bytes.size / 2) ByteArray((left + length) * 2) else bytes
            bytes.copyInto(into, 0, from, to)
            bytes = into
            from = 0
            to = left
        }
        more.copyInto(bytes, to, at, more.size)
        to += length
    }

    fun drop(n: Int) {
        from += n
        // What a long message took isn't kept for the next.
        if (size == 0) {
            from = 0
            to = 0
            if (bytes.size > 256 * 1024) bytes = ByteArray(1024)
        }
    }

    fun copy(at: Int, n: Int): ByteArray = bytes.copyOfRange(from + at, from + at + n)
    fun getOrNull(at: Int): Byte? = if (at < size) bytes[from + at] else null
}

/**
 * When what of a [Steady] goes over one connection: its records, the confirmations of what came,
 * the pings, and when the connection is taken for dead. Told the time, it keeps none itself; the
 * times are milliseconds. Not thread safe: [Connection] uses it under its lock.
 */
internal class Line(private val steady: Steady, now: Long) {
    private var confirmBy: Long? = null
    private var pinged = false
    private var waitingSince: Long? = null
    private var answer = false
    /** A new connection is tried at once: one that carries nothing is known for it in seconds. */
    private var first = true
    /** When anything last came. */
    var heard = now

    /** The record to send now, if any. */
    fun next(now: Long): ByteArray? {
        val data = steady.unsent > 0 && steady.onItsWay < SEND_WINDOW
        val ping = !pinged && (first || now >= heard + IDLE_MS)
        val confirm = confirmBy?.let { now >= it } == true || steady.untold >= CONFIRM_BYTES
        if (!data && !ping && !answer && !confirm) return null
        val record = steady.record((if (ping) PING else 0) or (if (answer) PONG else 0))
        if (ping) pinged = true
        first = false
        answer = false
        confirmBy = null
        if (waitingSince == null && (steady.onItsWay > 0 || pinged)) waitingSince = now
        return record
    }

    /** Takes a record that came at `now`. */
    fun take(record: ByteArray, now: Long): Steady.Taken {
        val onItsWay = steady.onItsWay
        val taken = steady.take(record)
        if (taken.pong) pinged = false
        answer = answer || taken.ping
        if (steady.untold > 0 && confirmBy == null) confirmBy = now + CONFIRM_AFTER_MS
        if (steady.onItsWay == 0 && !pinged) waitingSince = null
        else if (steady.onItsWay < onItsWay || taken.pong) waitingSince = now
        return taken
    }

    private val giveUpAt get() = waitingSince?.let { maxOf(it, heard) + PATIENCE_MS }

    fun dead(now: Long) = giveUpAt?.let { now >= it } == true

    /** When [next] or [dead] may say something else, if nothing comes before. */
    fun lookAt(): Long = listOfNotNull(confirmBy, giveUpAt, (heard + IDLE_MS).takeIf { !pinged }).minOrNull() ?: (heard + IDLE_MS)
}
