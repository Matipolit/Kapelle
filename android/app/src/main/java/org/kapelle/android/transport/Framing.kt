package org.kapelle.android.transport

import org.kapelle.android.noise.MAX_MESSAGE
import org.kapelle.android.noise.MAX_PLAINTEXT
import org.kapelle.android.noise.Transport
import java.io.EOFException
import java.io.IOException
import java.io.InputStream
import java.io.OutputStream

/** A JSON message is at most this long. */
const val MAX_JSON = 64 * 1024 * 1024

class ProtocolException(message: String) : IOException(message)

/** Reads exactly `n` bytes, or throws at the end of the stream. */
fun InputStream.readExactly(n: Int): ByteArray {
    val out = ByteArray(n)
    var at = 0
    while (at < n) {
        val read = read(out, at, n - at)
        if (read < 0) throw EOFException("The connection closed.")
        at += read
    }
    return out
}

/** A Noise message on the wire: a 2-byte big-endian length, then the bytes. */
fun OutputStream.writeFrame(bytes: ByteArray) {
    require(bytes.size <= MAX_MESSAGE)
    val frame = ByteArray(2 + bytes.size)
    frame[0] = (bytes.size ushr 8).toByte()
    frame[1] = bytes.size.toByte()
    bytes.copyInto(frame, 2)
    write(frame)
    flush()
}

fun InputStream.readFrame(): ByteArray {
    val head = readExactly(2)
    val length = ((head[0].toInt() and 0xff) shl 8) or (head[1].toInt() and 0xff)
    return readExactly(length)
}

/** A message in the stream: its length as 4 big-endian bytes, then its bytes. */
fun encodeMessage(json: ByteArray): ByteArray {
    if (json.size > MAX_JSON) throw ProtocolException("A message over 64 MiB.")
    val out = ByteArray(4 + json.size)
    val n = json.size
    out[0] = (n ushr 24).toByte()
    out[1] = (n ushr 16).toByte()
    out[2] = (n ushr 8).toByte()
    out[3] = n.toByte()
    json.copyInto(out, 4)
    return out
}

/**
 * Cuts the byte stream back into messages, however it was split into
 * transport messages.
 */
class MessageDecoder {
    private val head = ByteArray(4)
    private var headFilled = 0
    private var body: ByteArray? = null
    private var bodyFilled = 0

    /** The messages `bytes` completes, in order. */
    fun feed(bytes: ByteArray): List<ByteArray> {
        val messages = mutableListOf<ByteArray>()
        var at = 0
        while (at < bytes.size || (body != null && bodyFilled == body!!.size)) {
            val current = body
            if (current == null) {
                val n = minOf(4 - headFilled, bytes.size - at)
                bytes.copyInto(head, headFilled, at, at + n)
                headFilled += n
                at += n
                if (headFilled < 4) break
                val length = ((head[0].toLong() and 0xff) shl 24) or ((head[1].toLong() and 0xff) shl 16) or
                    ((head[2].toLong() and 0xff) shl 8) or (head[3].toLong() and 0xff)
                if (length > MAX_JSON) throw ProtocolException("A message over 64 MiB.")
                body = ByteArray(length.toInt())
                bodyFilled = 0
                headFilled = 0
            } else if (bodyFilled == current.size) {
                messages += current
                body = null
            } else {
                val n = minOf(current.size - bodyFilled, bytes.size - at)
                bytes.copyInto(current, bodyFilled, at, at + n)
                bodyFilled += n
                at += n
            }
        }
        return messages
    }
}

/**
 * The encrypted stream after the handshake: messages go out cut into
 * transport messages, and come in decrypted and cut back into messages.
 */
class SecureStream(private val input: InputStream, private val output: OutputStream, private val transport: Transport) {
    private val decoder = MessageDecoder()
    private val ready = ArrayDeque<ByteArray>()
    private val writeLock = Any()

    fun send(json: ByteArray) {
        val bytes = encodeMessage(json)
        synchronized(writeLock) {
            var at = 0
            while (at < bytes.size) {
                val end = minOf(bytes.size, at + MAX_PLAINTEXT)
                output.writeFrame(transport.encrypt(bytes.copyOfRange(at, end)))
                at = end
            }
        }
    }

    /** Sends `piece`, at most [MAX_PLAINTEXT] bytes, as one transport message with no length of its own. */
    fun sendPiece(piece: ByteArray) = synchronized(writeLock) { output.writeFrame(transport.encrypt(piece)) }

    /** The next transport message's bytes; blocks. Not mixed with [receive] inside a message. */
    fun receivePiece(): ByteArray = transport.decrypt(input.readFrame())

    /** The next whole message; blocks. */
    fun receive(): ByteArray {
        while (ready.isEmpty()) ready.addAll(decoder.feed(transport.decrypt(input.readFrame())))
        return ready.removeFirst()
    }
}
