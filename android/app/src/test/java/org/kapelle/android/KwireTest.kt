package org.kapelle.android

import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.put
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.kapelle.android.protocol.KwireDecoder
import org.kapelle.android.protocol.KwireEncoder
import org.kapelle.android.protocol.KwireException
import org.kapelle.android.protocol.wireJson
import java.io.File

/**
 * The app's kwire codec against the host's: the fixture `crates/core/tests/fixtures/kwire` is
 * what the host's codec makes of its messages. This one must make the same frames, byte for
 * byte, read the host's compressed stream, and read its own.
 */
class KwireTest {
    private val dir = File("../../crates/core/tests/fixtures/kwire")
    private val messages by lazy { File(dir, "messages.jsonl").readLines().map { wireJson.parseToJsonElement(it).jsonObject } }
    private fun hex(name: String) = File(dir, name).readLines().map { line -> ByteArray(line.length / 2) { line.substring(it * 2, it * 2 + 2).toInt(16).toByte() } }

    @Test
    fun the_frames_are_the_hosts_byte_for_byte() {
        val encoder = KwireEncoder()
        for ((n, pair) in messages.zip(hex("frames.hex")).withIndex()) {
            assertArrayEquals("frame $n: ${messages[n]}", pair.second, encoder.frame(pair.first))
        }
    }

    @Test
    fun the_hosts_frames_are_read() {
        val decoder = KwireDecoder()
        for ((n, pair) in messages.zip(hex("frames.hex")).withIndex()) {
            assertSame("frame $n", pair.first, decoder.readFrame(pair.second))
        }
    }

    @Test
    fun the_hosts_stream_is_read() {
        val decoder = KwireDecoder()
        for ((n, pair) in messages.zip(hex("stream.hex")).withIndex()) {
            assertSame("message $n", pair.first, decoder.decode(pair.second))
        }
    }

    @Test
    fun its_own_stream_is_read_and_smaller() {
        val encoder = KwireEncoder()
        val decoder = KwireDecoder()
        var json = 0
        var sent = 0
        repeat(3) {
            for (message in messages) {
                val bytes = encoder.encode(message)
                json += message.toString().length
                sent += bytes.size
                assertSame("again", message, decoder.decode(bytes))
            }
        }
        assertTrue("$sent of $json", sent * 5 < json)
    }

    @Test
    fun a_frame_out_of_step_ends_it() {
        // A patch of a sidebar never sent.
        val patch = byteArrayOf(1, 6, 7) + "sidebar".toByteArray() + byteArrayOf(0, 13)
        try {
            KwireDecoder().readFrame(patch)
            fail("read")
        } catch (_: KwireException) {
        }
        try {
            KwireDecoder().decode(byteArrayOf(-1, -1, -1))
            fail("read")
        } catch (_: KwireException) {
        }
    }

    @Test
    fun commands_go_too() {
        val encoder = KwireEncoder()
        val decoder = KwireDecoder()
        val command = buildJsonObject { put("command", buildJsonObject { put("type", "stop"); put("thread", "6f1c0f3e-0000-4000-8000-000000000001") }) }
        assertSame("command", command, decoder.decode(encoder.encode(command)))
        assertSame("command", command, decoder.decode(encoder.encode(command)))
    }

    /** The same JSON: numbers by their value, as each side writes them its own way (1e300, 1.0E300). */
    private fun assertSame(what: String, expected: JsonElement, actual: JsonElement) {
        if (!same(expected, actual)) assertEquals(what, expected, actual)
    }

    private fun same(a: JsonElement, b: JsonElement): Boolean = when {
        a is JsonObject && b is JsonObject -> a.keys == b.keys && a.keys.all { same(a[it]!!, b[it]!!) }
        a is JsonArray && b is JsonArray -> a.size == b.size && a.indices.all { same(a[it], b[it]) }
        a is JsonPrimitive && b is JsonPrimitive && !a.isString && !b.isString && a.content != b.content ->
            a.content.toBigDecimalOrNull()?.compareTo(b.content.toBigDecimalOrNull() ?: return false) == 0
        else -> a == b
    }
}
