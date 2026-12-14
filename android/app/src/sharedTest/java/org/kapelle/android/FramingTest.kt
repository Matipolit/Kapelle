package org.kapelle.android

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test
import org.kapelle.android.noise.HandshakeState
import org.kapelle.android.noise.KeyPair
import org.kapelle.android.noise.MAX_PLAINTEXT
import org.kapelle.android.noise.Transport
import org.kapelle.android.transport.MAX_JSON
import org.kapelle.android.transport.MessageDecoder
import org.kapelle.android.transport.ProtocolException
import org.kapelle.android.transport.SecureStream
import org.kapelle.android.transport.encodeMessage
import org.kapelle.android.transport.readFrame
import org.kapelle.android.transport.writeFrame
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import kotlin.random.Random

class FramingTest {
    private fun messages() = listOf("{\"ping\":1}", "", "{\"event\":{\"type\":\"problem\",\"message\":\"é ✓\"}}", "x".repeat(70_000))
        .map { it.toByteArray() }

    @Test
    fun a_stream_split_anywhere_gives_back_the_same_messages() {
        val stream = messages().fold(ByteArray(0)) { acc, m -> acc + encodeMessage(m) }
        val random = Random(7)
        repeat(50) {
            val decoder = MessageDecoder()
            val got = mutableListOf<ByteArray>()
            var at = 0
            while (at < stream.size) {
                val n = minOf(stream.size - at, if (random.nextInt(4) == 0) 1 else random.nextInt(1, 9000))
                got += decoder.feed(stream.copyOfRange(at, at + n))
                at += n
            }
            assertEquals(messages().size, got.size)
            messages().zip(got).forEach { (want, have) -> assertArrayEquals(want, have) }
        }
        // And all at once.
        assertEquals(messages().size, MessageDecoder().feed(stream).size)
    }

    @Test
    fun the_length_is_four_bytes_big_endian() {
        assertArrayEquals(byteArrayOf(0, 0, 1, 2) + ByteArray(258), encodeMessage(ByteArray(258)))
    }

    @Test
    fun a_message_over_64_mib_is_refused() {
        val head = byteArrayOf(0x04, 0, 0, 1) // 64 MiB + 1
        assertThrows(ProtocolException::class.java) { MessageDecoder().feed(head) }
        // Exactly 64 MiB is still a message's length.
        val decoder = MessageDecoder()
        assertEquals(0, decoder.feed(byteArrayOf(0x04, 0, 0, 0)).size)
        assertEquals(MAX_JSON, 0x04000000)
    }

    @Test
    fun frames_are_two_bytes_of_length_then_the_bytes() {
        val out = ByteArrayOutputStream()
        out.writeFrame(ByteArray(300) { 7 })
        val bytes = out.toByteArray()
        assertEquals(302, bytes.size)
        assertEquals(1, bytes[0].toInt())
        assertEquals(44, bytes[1].toInt())
        assertArrayEquals(ByteArray(300) { 7 }, ByteArrayInputStream(bytes).readFrame())
    }

    private fun pair(): Pair<Transport, Transport> {
        val prologue = "kapelle-remote-1".toByteArray()
        val a = HandshakeState(true, KeyPair.generate(), prologue)
        val b = HandshakeState(false, KeyPair.generate(), prologue)
        b.readMessage(a.writeMessage(ByteArray(0)))
        a.readMessage(b.writeMessage(ByteArray(0)))
        b.readMessage(a.writeMessage(ByteArray(0)))
        return a.finish() to b.finish()
    }

    @Test
    fun a_big_message_is_cut_into_transport_messages_and_put_back_together() {
        val (a, b) = pair()
        val wire = ByteArrayOutputStream()
        val sender = SecureStream(ByteArrayInputStream(ByteArray(0)), wire, a)
        val big = ByteArray(200_000) { (it % 251).toByte() }
        sender.send(big)
        sender.send("{}".toByteArray())
        val bytes = wire.toByteArray()
        // 4 + 200000 bytes in plaintexts of at most 65519: four frames, then one for "{}".
        var frames = 0
        var at = 0
        while (at < bytes.size) {
            val n = ((bytes[at].toInt() and 0xff) shl 8) or (bytes[at + 1].toInt() and 0xff)
            assert(n <= MAX_PLAINTEXT + 16)
            at += 2 + n
            frames++
        }
        assertEquals(5, frames)
        val receiver = SecureStream(ByteArrayInputStream(bytes), ByteArrayOutputStream(), b)
        assertArrayEquals(big, receiver.receive())
        assertEquals("{}", String(receiver.receive()))
    }
}
