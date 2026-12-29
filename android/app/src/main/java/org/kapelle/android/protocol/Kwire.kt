package org.kapelle.android.protocol

import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.JsonUnquotedLiteral
import java.io.ByteArrayOutputStream
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.zip.DataFormatException
import java.util.zip.Deflater
import java.util.zip.Inflater

/**
 * kwire: what the app and its host say after the welcome, as small as it can be made. The same
 * JSON messages, smaller in three steps: a message that is a new version of one the other side
 * has goes as a patch against it; the value is binary, with keys, short strings and ids numbered
 * the first time they go; and the frames are one deflate stream. The host's
 * `crates/core/src/access/kwire.rs` is the reference and `docs/kwire.md` the format: the frames
 * made here must be its frames byte for byte (the test against its fixture says so).
 */
object Kwire {
    const val NAME = "kwire1"
    /** The second one: two frames more, and batches of several messages (`transport/Steady.kt` carries them). */
    const val NAME2 = "kwire2"

    internal const val INTERN_BYTES = 40
    internal const val TABLE_MAX = 1 shl 16
    internal const val STATES_MAX = 4096
    internal const val KEPT_ITEMS_MAX = 2000
    internal const val TIME_FROM = 1_000_000_000_000L
    internal const val TIME_TO = 100_000_000_000_000L
    internal val FLUSH_END = byteArrayOf(0, 0, 0xff.toByte(), 0xff.toByte())
    /** A message is at most this long, read. */
    internal const val MAX_MESSAGE = 64 * 1024 * 1024

    internal const val WHOLE = 0
    internal const val PATCHED = 1
    /** kwire2: text added to a kept item's end. */
    internal const val TEXT = 2
    /** kwire2: an event that lists items, each against the version kept of it. */
    internal const val ITEMS = 3

    internal const val NULL = 0
    internal const val FALSE = 1
    internal const val TRUE = 2
    internal const val INT = 3
    internal const val NEG = 4
    internal const val FLOAT = 5
    internal const val STR = 6
    internal const val STR_REF = 7
    internal const val UUID_NEW = 8
    internal const val UUID_REF = 9
    internal const val ARR = 10
    internal const val OBJ = 11
    internal const val TIME = 12

    internal const val SAME = 13
    internal const val SET = 14
    internal const val FIELDS = 15
    internal const val APPEND = 16
    internal const val BY_ID = 17
    internal const val AT = 18
}

/** A frame that can't be read: the two sides are out of step, and the connection ends. */
class KwireException(message: String) : IOException("A kwire frame that can't be read: $message")

private fun broken(what: String): Nothing = throw KwireException(what)

/** Sends the messages of one direction of a connection; `second`: in kwire2. */
class KwireEncoder(private val second: Boolean = false) {
    private val writer = KwireWriter()
    private val states = KwireStates(second)
    private val deflater = Deflater(6, true)

    /** `message` as the next frame on the wire. */
    fun encode(message: JsonObject): ByteArray = compress(frame(message))

    /** kwire2: `messages` as the next batch on the wire, their frames back to back. */
    fun batch(messages: List<JsonObject>): ByteArray {
        val frames = ByteArrayOutputStream()
        messages.forEach { frames.write(frame(it)) }
        return compress(frames.toByteArray())
    }

    /** `event` as a frame only kwire2 has, if it is for one. */
    private fun secondFrame(event: JsonObject): Bytes? {
        val out = Bytes()
        if (event["type"].str() == "textAppended") {
            val item = event["item"].str() ?: return null
            val delta = event["delta"].str() ?: return null
            // What it leaves out must be what the other side puts back.
            if (event.size != 4 || event["thread"].str() != (states.textOf(item) ?: return null)) return null
            out.byte(Kwire.TEXT)
            writer.string(item, out)
            val bytes = delta.toByteArray(Charsets.UTF_8)
            out.varint(bytes.size.toLong())
            out.bytes(bytes)
            return out
        }
        val items = listed(event) ?: return null
        val ids = ids(items) ?: return null
        out.byte(Kwire.ITEMS)
        writer.value(JsonObject(event.filterKeys { it != "items" }), out)
        out.varint(items.size.toLong())
        for ((id, item) in ids.zip(items)) {
            writer.string(id, out)
            val was = states.item(id)
            if (was != null) writer.patch(was, item, out) else {
                out.byte(Kwire.SET)
                writer.value(item, out)
            }
        }
        return out
    }

    /** `message` as the next frame, before compression. */
    fun frame(message: JsonObject): ByteArray {
        if (second) (message["event"] as? JsonObject)?.let { event ->
            secondFrame(event)?.let {
                states.after(event)
                return it.toByteArray()
            }
        }
        val out = Bytes()
        val event = message["event"]
        val key = (event as? JsonObject)?.let(::keyOf)
        val old = key?.let { states.get(it.name) }
        if (event != null && key != null && old != null) {
            out.byte(Kwire.PATCHED)
            writer.string(key.kind, out)
            if (key.subject != null) writer.string(key.subject, out) else out.byte(Kwire.NULL)
            writer.patch(old, event, out)
        } else {
            out.byte(Kwire.WHOLE)
            writer.value(message, out)
        }
        (event as? JsonObject)?.let(states::after)
        return out.toByteArray()
    }

    private fun compress(frame: ByteArray): ByteArray {
        deflater.setInput(frame)
        val out = ByteArrayOutputStream(frame.size / 2 + 64)
        val buffer = ByteArray(8192)
        while (true) {
            val n = deflater.deflate(buffer, 0, buffer.size, Deflater.SYNC_FLUSH)
            out.write(buffer, 0, n)
            // A flush that didn't fill the buffer is done.
            if (n < buffer.size && deflater.needsInput()) break
        }
        val bytes = out.toByteArray()
        return if (bytes.endsWith(Kwire.FLUSH_END)) bytes.copyOf(bytes.size - Kwire.FLUSH_END.size) else bytes
    }
}

/** Reads the messages of one direction of a connection; `second`: in kwire2. */
class KwireDecoder(private val second: Boolean = false) {
    private val reader = KwireReader()
    private val states = KwireStates(second)
    private val inflater = Inflater(true)

    /** The next frame off the wire, as the message it is. */
    fun decode(bytes: ByteArray): JsonObject = readFrame(decompress(bytes))

    /** kwire2: the next batch off the wire, as the messages in it. */
    fun readBatch(bytes: ByteArray): List<JsonObject> {
        val frames = decompress(bytes)
        val at = Cursor(frames)
        return buildList { while (at.at < frames.size) add(nextFrame(at)) }
    }

    /** The next frame, before compression, as the message it is. */
    fun readFrame(frame: ByteArray): JsonObject {
        val at = Cursor(frame)
        val message = nextFrame(at)
        if (at.at != frame.size) broken("bytes after the message")
        return message
    }

    private fun nextFrame(at: Cursor): JsonObject {
        val kind = at.byte()
        val message = when {
            kind == Kwire.WHOLE -> reader.value(at) as? JsonObject ?: broken("a message that isn't an object")
            kind == Kwire.TEXT && second -> {
                val item = reader.string(at)
                val thread = states.textOf(item) ?: broken("text for $item, which isn't kept")
                eventOf(linkedMapOf("type" to JsonPrimitive("textAppended"), "thread" to JsonPrimitive(thread), "item" to JsonPrimitive(item), "delta" to JsonPrimitive(at.text())))
            }
            kind == Kwire.ITEMS && second -> {
                val event = LinkedHashMap(reader.value(at) as? JsonObject ?: broken("a list of items that isn't an event"))
                event["items"] = JsonArray(List(at.count()) { reader.patch(states.item(reader.string(at)), at) })
                eventOf(event)
            }
            kind == Kwire.PATCHED -> {
                val name = reader.string(at)
                val key = when (val subject = reader.value(at)) {
                    JsonNull -> name
                    is JsonPrimitive -> if (subject.isString) "$name:${subject.content}" else broken("a key's subject that isn't a string")
                    else -> broken("a key's subject that isn't a string")
                }
                val old = states.get(key) ?: broken("nothing kept as $key")
                JsonObject(mapOf("event" to reader.patch(old, at)))
            }
            else -> broken("a frame of kind $kind")
        }
        (message["event"] as? JsonObject)?.let(states::after)
        return message
    }

    private fun eventOf(event: Map<String, JsonElement>) = JsonObject(mapOf("event" to JsonObject(event)))

    private fun decompress(bytes: ByteArray): ByteArray {
        inflater.setInput(bytes + Kwire.FLUSH_END)
        val out = ByteArrayOutputStream(bytes.size * 4 + 64)
        val buffer = ByteArray(16384)
        try {
            while (true) {
                val n = inflater.inflate(buffer)
                out.write(buffer, 0, n)
                if (out.size() > Kwire.MAX_MESSAGE) broken("a message over the limit")
                if (inflater.finished()) broken("the stream ended")
                if (n < buffer.size && inflater.needsInput()) break
                if (n == 0 && !inflater.needsInput()) broken("the stream is stuck")
            }
        } catch (e: DataFormatException) {
            broken("deflate: ${e.message}")
        }
        return out.toByteArray()
    }
}

private fun ByteArray.endsWith(end: ByteArray) = size >= end.size && (end.indices).all { this[size - end.size + it] == end[it] }

/** What an event is kept under: a kind, and for some kinds what of it. */
internal data class KwireKey(val kind: String, val subject: String?) {
    val name get() = if (subject != null) "$kind:$subject" else kind
}

private fun JsonElement?.str(): String? = (this as? JsonPrimitive)?.takeIf { it.isString }?.content

internal fun keyOf(event: JsonObject): KwireKey? {
    fun of(kind: String, subject: JsonElement?) = subject.str()?.let { KwireKey(kind, it) }
    return when (event["type"].str()) {
        "itemAdded", "itemChanged" -> of("item", (event["item"] as? JsonObject)?.get("id"))
        "threadOpened" -> of("opened", event["thread"])
        "itemsRead" -> of("read", event["thread"])
        "sidebar", "settings", "providers", "machines", "usage" -> KwireKey(event["type"].str()!!, null)
        else -> null
    }
}

/** The items of an event that lists some, as kwire2 sends it item by item. */
private fun listed(event: JsonObject): JsonArray? =
    if (event["type"].str() in setOf("threadOpened", "itemsRead", "itemRead")) event["items"] as? JsonArray else null

/** The values one side keeps to patch against, the same on both sides; `second`: kwire2's, which keep a list's items alone. */
internal class KwireStates(private val second: Boolean = false) {
    /** In the order first kept: updates keep their place, the oldest goes first. */
    private val kept = LinkedHashMap<String, JsonElement>()

    fun get(key: String): JsonElement? = kept[key]

    val size get() = kept.size

    /** The item `id` as last kept. */
    fun item(id: String): JsonElement? = (kept["item:$id"] as? JsonObject)?.get("item")

    /** The thread of the kept item `id`, if it is one with text. */
    fun textOf(id: String): String? {
        val item = item(id) as? JsonObject ?: return null
        (item["body"] as? JsonObject)?.get("text").str() ?: return null
        return item["thread"].str()
    }

    fun put(key: String, value: JsonElement) {
        if (key !in kept && kept.size == Kwire.STATES_MAX) {
            kept.remove(kept.keys.first())
        }
        kept[key] = value
    }

    fun after(event: JsonObject) {
        val kind = event["type"].str()
        if (kind == "textAppended") {
            val item = event["item"].str()
            val delta = event["delta"].str()
            val key = "item:$item"
            val state = kept[key] as? JsonObject
            val itemObj = state?.get("item") as? JsonObject
            val body = itemObj?.get("body") as? JsonObject
            val text = body?.get("text").str()
            if (item != null && delta != null && state != null && itemObj != null && body != null && text != null) {
                kept[key] = state.with("item", itemObj.with("body", body.with("text", JsonPrimitive(text + delta))))
            }
        }
        val items = if (second) listed(event) else if (kind == "threadOpened" || kind == "itemsRead") event["items"] as? JsonArray else null
        if (items != null && items.size > Kwire.KEPT_ITEMS_MAX) return
        if (!second || items == null) keyOf(event)?.let { put(it.name, event) }
        items?.forEach { item ->
            val id = (item as? JsonObject)?.get("id").str() ?: return@forEach
            put("item:$id", JsonObject(linkedMapOf("type" to JsonPrimitive("itemAdded"), "item" to item)))
        }
    }

    /** This object with `key` set to `value`, in its place. */
    private fun JsonObject.with(key: String, value: JsonElement) = JsonObject(LinkedHashMap(this).also { it[key] = value })
}

/** Bytes being written. */
internal class Bytes {
    private val out = ByteArrayOutputStream()
    fun byte(b: Int) = out.write(b)
    fun bytes(b: ByteArray) = out.write(b)
    fun varint(n: Long) {
        var v = n
        while (v and 0x7fL.inv() != 0L) {
            out.write(((v and 0x7f) or 0x80).toInt())
            v = v ushr 7
        }
        out.write(v.toInt())
    }
    fun toByteArray(): ByteArray = out.toByteArray()
}

/** An id as Kapelle writes them: 36 characters, lowercase hex and four dashes; its 16 bytes. */
internal fun uuidBytes(text: String): ByteArray? {
    if (text.length != 36) return null
    val out = ByteArray(16)
    var nibble = 0
    for ((at, c) in text.withIndex()) {
        if (at == 8 || at == 13 || at == 18 || at == 23) {
            if (c != '-') return null
            continue
        }
        val v = when (c) {
            in '0'..'9' -> c - '0'
            in 'a'..'f' -> c - 'a' + 10
            else -> return null
        }
        out[nibble / 2] = (out[nibble / 2].toInt() or if (nibble % 2 == 0) v shl 4 else v).toByte()
        nibble++
    }
    return out
}

internal fun uuidText(b: ByteArray): String {
    val hex = b.joinToString("") { "%02x".format(it) }
    return "${hex.substring(0, 8)}-${hex.substring(8, 12)}-${hex.substring(12, 16)}-${hex.substring(16, 20)}-${hex.substring(20)}"
}

/** The ids of a list whose elements are all objects with a string `id`. */
private fun ids(list: JsonArray): List<String>? = list.map { (it as? JsonObject)?.get("id").str() ?: return null }

internal class KwireWriter {
    private val keys = HashMap<String, Long>()
    private val strings = HashMap<String, Long>()
    private val uuids = HashMap<String, Long>()
    private var lastTime = 0L

    fun value(v: JsonElement, out: Bytes) {
        when (v) {
            JsonNull -> out.byte(Kwire.NULL)
            is JsonPrimitive -> when {
                v.isString -> string(v.content, out)
                v.content == "true" -> out.byte(Kwire.TRUE)
                v.content == "false" -> out.byte(Kwire.FALSE)
                else -> number(v.content, out)
            }
            is JsonArray -> {
                out.byte(Kwire.ARR)
                out.varint(v.size.toLong())
                v.forEach { value(it, out) }
            }
            is JsonObject -> {
                out.byte(Kwire.OBJ)
                out.varint(v.size.toLong())
                for ((k, x) in v) {
                    key(k, out)
                    value(x, out)
                }
            }
        }
    }

    private fun number(text: String, out: Bytes) {
        val n = text.toLongOrNull()
        when {
            n != null && n >= 0 && n >= Kwire.TIME_FROM && n < Kwire.TIME_TO -> {
                out.byte(Kwire.TIME)
                val delta = n - lastTime
                out.varint((delta shl 1) xor (delta shr 63))
                lastTime = n
            }
            n != null && n >= 0 -> {
                out.byte(Kwire.INT)
                out.varint(n)
            }
            // The magnitude, as an unsigned 64 bits: Long.MIN_VALUE's is 2^63.
            n != null -> {
                out.byte(Kwire.NEG)
                out.varint(-n)
            }
            text.toULongOrNull() != null -> {
                out.byte(Kwire.INT)
                out.varint(text.toULong().toLong())
            }
            else -> {
                out.byte(Kwire.FLOAT)
                out.bytes(ByteBuffer.allocate(8).order(ByteOrder.LITTLE_ENDIAN).putDouble(text.toDouble()).array())
            }
        }
    }

    fun key(k: String, out: Bytes) {
        val at = keys[k]
        if (at != null) {
            out.varint(at + 1)
            return
        }
        out.byte(0)
        val bytes = k.toByteArray(Charsets.UTF_8)
        out.varint(bytes.size.toLong())
        out.bytes(bytes)
        if (keys.size < Kwire.TABLE_MAX) keys[k] = keys.size.toLong()
    }

    fun string(s: String, out: Bytes) {
        val uuid = uuidBytes(s)
        if (uuid != null) {
            val at = uuids[s]
            if (at != null) {
                out.byte(Kwire.UUID_REF)
                out.varint(at)
            } else {
                out.byte(Kwire.UUID_NEW)
                out.bytes(uuid)
                if (uuids.size < Kwire.TABLE_MAX) uuids[s] = uuids.size.toLong()
            }
            return
        }
        val bytes = s.toByteArray(Charsets.UTF_8)
        if (bytes.size <= Kwire.INTERN_BYTES) {
            val at = strings[s]
            if (at != null) {
                out.byte(Kwire.STR_REF)
                out.varint(at)
                return
            }
            if (strings.size < Kwire.TABLE_MAX) strings[s] = strings.size.toLong()
        }
        out.byte(Kwire.STR)
        out.varint(bytes.size.toLong())
        out.bytes(bytes)
    }

    /** What turns `old` into `new`. */
    fun patch(old: JsonElement, new: JsonElement, out: Bytes) {
        if (old == new) return out.byte(Kwire.SAME)
        when {
            old is JsonObject && new is JsonObject -> {
                out.byte(Kwire.FIELDS)
                val changed = new.entries.filter { (k, v) -> old[k] != v }
                out.varint(changed.size.toLong())
                for ((k, v) in changed) {
                    key(k, out)
                    val before = old[k]
                    if (before != null) patch(before, v, out) else {
                        out.byte(Kwire.SET)
                        value(v, out)
                    }
                }
                val gone = old.keys.filter { it !in new }
                out.varint(gone.size.toLong())
                gone.forEach { key(it, out) }
            }
            old is JsonPrimitive && new is JsonPrimitive && old.isString && new.isString && old.content.isNotEmpty() && new.content.startsWith(old.content) -> {
                out.byte(Kwire.APPEND)
                string(new.content.substring(old.content.length), out)
            }
            old is JsonArray && new is JsonArray -> {
                val before = ids(old)
                val after = ids(new)
                when {
                    before != null && after != null && before == after -> {
                        out.byte(Kwire.AT)
                        val changed = old.indices.filter { old[it] != new[it] }
                        out.varint(changed.size.toLong())
                        for (at in changed) {
                            out.varint(at.toLong())
                            patch(old[at], new[at], out)
                        }
                    }
                    before != null && after != null -> {
                        out.byte(Kwire.BY_ID)
                        val byId = old.associateBy { (it as JsonObject)["id"].str()!! }
                        out.varint(new.size.toLong())
                        for ((id, element) in after.zip(new)) {
                            string(id, out)
                            val was = byId[id]
                            if (was != null) patch(was, element, out) else {
                                out.byte(Kwire.SET)
                                value(element, out)
                            }
                        }
                    }
                    else -> {
                        out.byte(Kwire.SET)
                        value(new, out)
                    }
                }
            }
            else -> {
                out.byte(Kwire.SET)
                value(new, out)
            }
        }
    }
}

internal class Cursor(private val bytes: ByteArray) {
    var at = 0

    fun byte(): Int {
        if (at >= bytes.size) broken("it ends early")
        return bytes[at++].toInt() and 0xff
    }

    fun take(n: Int): ByteArray {
        if (n < 0 || n > bytes.size - at) broken("it ends early")
        return bytes.copyOfRange(at, at + n).also { at += n }
    }

    fun varint(): Long {
        var n = 0L
        var shift = 0
        while (shift < 64) {
            val b = byte()
            n = n or ((b and 0x7f).toLong() shl shift)
            if (b < 0x80) return n
            shift += 7
        }
        broken("a varint too long")
    }

    /** A count of things to come: each takes a byte at least, so one past the end is a lie. */
    fun count(): Int {
        val n = varint()
        if (n < 0 || n > bytes.size - at) broken("a count past the end")
        return n.toInt()
    }

    fun text(): String = String(take(count()), Charsets.UTF_8)
}

internal class KwireReader {
    private val keys = ArrayList<String>()
    private val strings = ArrayList<String>()
    private val uuids = ArrayList<String>()
    private var lastTime = 0L

    fun value(at: Cursor): JsonElement = tagged(at.byte(), at)

    @OptIn(ExperimentalSerializationApi::class)
    private fun tagged(tag: Int, at: Cursor): JsonElement = when (tag) {
        Kwire.NULL -> JsonNull
        Kwire.FALSE -> JsonPrimitive(false)
        Kwire.TRUE -> JsonPrimitive(true)
        Kwire.INT -> at.varint().let { if (it >= 0) JsonPrimitive(it) else JsonUnquotedLiteral(it.toULong().toString()) }
        Kwire.NEG -> JsonPrimitive(-at.varint())
        Kwire.TIME -> {
            val zigzag = at.varint()
            lastTime += (zigzag ushr 1) xor -(zigzag and 1)
            JsonPrimitive(lastTime)
        }
        Kwire.FLOAT -> JsonPrimitive(ByteBuffer.wrap(at.take(8)).order(ByteOrder.LITTLE_ENDIAN).double)
        Kwire.STR, Kwire.STR_REF, Kwire.UUID_NEW, Kwire.UUID_REF -> JsonPrimitive(stringTagged(tag, at))
        Kwire.ARR -> JsonArray(List(at.count()) { value(at) })
        Kwire.OBJ -> {
            val n = at.count()
            val map = LinkedHashMap<String, JsonElement>(n)
            repeat(n) {
                val k = key(at)
                map[k] = value(at)
            }
            JsonObject(map)
        }
        else -> broken("a value of tag $tag")
    }

    fun key(at: Cursor): String {
        val n = at.varint()
        if (n == 0L) {
            val k = at.text()
            if (keys.size < Kwire.TABLE_MAX) keys.add(k)
            return k
        }
        return keys.getOrNull((n - 1).toInt()) ?: broken("no key $n")
    }

    fun string(at: Cursor): String = stringTagged(at.byte(), at)

    private fun stringTagged(tag: Int, at: Cursor): String = when (tag) {
        Kwire.STR -> at.text().also {
            if (it.toByteArray(Charsets.UTF_8).size <= Kwire.INTERN_BYTES && strings.size < Kwire.TABLE_MAX) strings.add(it)
        }
        Kwire.STR_REF -> at.varint().let { strings.getOrNull(it.toInt()) ?: broken("no string $it") }
        Kwire.UUID_NEW -> uuidText(at.take(16)).also { if (uuids.size < Kwire.TABLE_MAX) uuids.add(it) }
        Kwire.UUID_REF -> at.varint().let { uuids.getOrNull(it.toInt()) ?: broken("no id $it") }
        else -> broken("a string of tag $tag")
    }

    /** `old` (null: there was none) as the patch at `at` changes it. */
    fun patch(old: JsonElement?, at: Cursor): JsonElement = when (val tag = at.byte()) {
        Kwire.SAME -> old ?: broken("a patch of nothing")
        Kwire.SET -> value(at)
        Kwire.APPEND -> {
            val text = (old as? JsonPrimitive)?.takeIf { it.isString }?.content ?: broken("an end added to what isn't a string")
            JsonPrimitive(text + string(at))
        }
        Kwire.FIELDS -> {
            val obj = old as? JsonObject ?: broken("fields of what isn't an object")
            val map = LinkedHashMap(obj)
            repeat(at.count()) {
                val k = key(at)
                map[k] = patch(obj[k], at)
            }
            repeat(at.count()) { map.remove(key(at)) }
            JsonObject(map)
        }
        Kwire.AT -> {
            val list = old as? JsonArray ?: broken("elements of what isn't a list")
            val out = list.toMutableList()
            repeat(at.count()) {
                val n = at.varint()
                if (n < 0 || n >= list.size) broken("no element $n")
                out[n.toInt()] = patch(list[n.toInt()], at)
            }
            JsonArray(out)
        }
        Kwire.BY_ID -> {
            val list = old as? JsonArray ?: broken("elements of what isn't a list")
            val byId = list.mapNotNull { e -> (e as? JsonObject)?.get("id").str()?.let { it to e } }.toMap()
            JsonArray(List(at.count()) { patch(byId[string(at)], at) })
        }
        else -> broken("a patch of tag $tag")
    }
}
