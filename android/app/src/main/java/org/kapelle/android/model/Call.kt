package org.kapelle.android.model

import kotlinx.serialization.ExperimentalSerializationApi
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonClassDiscriminator
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import org.kapelle.android.protocol.ItemBody

/*
 * What a tool call did, in parts, worked out by the desktop's own code (`crates/text/src/call.rs`,
 * whose types these are).
 */

@Serializable
data class Shown(val input: List<Part>, val output: List<Part>, val inputJson: Boolean, val outputJson: Boolean)

@OptIn(ExperimentalSerializationApi::class)
@Serializable
@JsonClassDiscriminator("part")
sealed interface Part {
    /** What the call is for (empty: its agent didn't say) and its options. */
    @Serializable @SerialName("line") data class Line(val said: String, val options: List<String>) : Part
    @Serializable @SerialName("code") data class Code(val text: String, val lang: String) : Part
    @Serializable @SerialName("diff") data class Diff(val title: String, val text: String) : Part
    @Serializable @SerialName("fields") data class Fields(val title: String, val fields: List<Field>) : Part
    @Serializable @SerialName("links") data class Links(val title: String, val links: List<FoundLink>) : Part
    @Serializable @SerialName("steps") data class Steps(val title: String, val steps: List<Step>) : Part
    @Serializable @SerialName("text") data class Text(val title: String, val text: String) : Part
}

/** A labelled value; what is under a group follows it, a step deeper. */
@Serializable data class Field(val depth: Int, val label: String, val value: FieldValue)
/** `kind`: group, none, plain, block (text of several lines). */
@Serializable data class FieldValue(@SerialName("is") val kind: String, val text: String = "")
/** `url` is empty for an address that isn't the web's, which isn't to be opened. */
@Serializable data class FoundLink(val title: String, val url: String, val site: String)
@Serializable data class Step(val title: String, val state: StepState)
@Serializable enum class StepState {
    @SerialName("done") Done,
    @SerialName("now") Now,
    @SerialName("next") Next,
}

private val partsJson = Json { ignoreUnknownKeys = true }

/** The parts in what the Rust wrote; null for what this app can't read. */
fun partsIn(json: String): Shown? = runCatching { partsJson.decodeFromString(Shown.serializer(), json) }.getOrNull()

/** An opened call's parts; null when they can't be had: what went in and came out is then shown as it is. */
fun shownOf(body: ItemBody.ToolCall): Shown? = Native.shown(body.tool, body.title, body.input, body.output)?.let(::partsIn)

/** What a call's row shows; `added` and `removed`: null when not known. */
data class CallHead(val kind: String, val title: String, val added: Int?, val removed: Int?)

/** Whether [headOf] has to go through the whole input, which may be long. */
fun readsInput(body: ItemBody.ToolCall): Boolean = named(body) || uncounted(body)

private fun named(body: ItemBody.ToolCall) = body.title.startsWith("File ") || body.title.startsWith("Run mcp_kapelle_")
private fun uncounted(body: ItemBody.ToolCall) =
    body.tool == "fileChange" && body.added == null && body.removed == null && body.status == "done" && ("\"Edits\"" in body.input || "\"Target\"" in body.input)

/** The row as it is stored. */
fun storedHead(body: ItemBody.ToolCall) = CallHead(body.tool, body.title.ifBlank { body.tool }, body.added, body.removed)

/** Asked for every row that shows, so the Rust is, and the input copied to it, only where it has something to add. */
fun headOf(body: ItemBody.ToolCall): CallHead {
    val uncounted = uncounted(body)
    val named = named(body)
    val asItIs = storedHead(body)
    if (body.title.isBlank() || !(body.tool == "other" || named || uncounted)) return asItIs
    val said = Native.head(body.tool, body.title, if (named || uncounted) body.input else "")?.split('\n', limit = 4) ?: return asItIs
    val count = { at: Int -> said[at].toInt().takeIf { uncounted && it >= 0 } }
    return CallHead(said[0], said[3], count(1) ?: body.added, count(2) ?: body.removed)
}

/** A line of text counts as no longer than this when it is cut: an endless one would take the screen's whole height many times over. */
const val LINE_CHARS = 100

/** `text`'s first `most` lines, no longer than so many lines of [LINE_CHARS], and how many lines are left out, one shown in part among them. */
fun cutText(text: String, most: Int): Pair<String, Int> {
    val all = text.trimEnd('\n')
    var end = 0
    var lines = 0
    while (lines < most) {
        val stop = all.indexOf('\n', end).let { if (it < 0) all.length else it }
        lines++
        end = stop
        if (stop == all.length || lines == most || end >= most * LINE_CHARS) break
        end++
    }
    val room = most * LINE_CHARS
    if (end > room) {
        end = if (all[room - 1].isHighSurrogate()) room - 1 else room
        lines = all.substring(0, end).count { it == '\n' }
    }
    if (end >= all.length) return all to 0
    return all.substring(0, end) to all.count { it == '\n' } + 1 - lines
}

/** Text longer than this is laid out in pieces: one endless line of 250 KB as one text took 2 GB, and Android ended the app. */
const val PIECE_CHARS = 4_000

/** Where to cut `text` into pieces of no more than [PIECE_CHARS]: between lines (the break is in neither), and within one that is longer. */
fun piecesOf(text: CharSequence): List<IntRange> {
    val pieces = mutableListOf<IntRange>()
    var start = 0
    while (text.length - start > PIECE_CHARS) {
        val most = start + PIECE_CHARS
        val line = (most downTo start + 1).firstOrNull { text[it] == '\n' }
        val end = line ?: if (text[most - 1].isHighSurrogate()) most - 1 else most
        pieces += start..<end
        start = if (line != null) end + 1 else end
    }
    pieces += start..<text.length
    return pieces
}

/** The first fields, up to `most` lines of them as [cutText] counts, and how many more lines there are. */
fun cutFields(fields: List<Field>, most: Int): Pair<List<Field>, Int> {
    var room = most
    var hidden = 0
    val kept = mutableListOf<Field>()
    for (field in fields) {
        val text = field.value.text
        if (room <= 0) {
            hidden += text.trimEnd('\n').count { it == '\n' } + 1
            continue
        }
        val (shown, more) = cutText(text, room)
        kept += if (more == 0) field else field.copy(value = field.value.copy(text = shown))
        hidden += more
        room -= maxOf(shown.count { it == '\n' } + 1, (shown.length + LINE_CHARS - 1) / LINE_CHARS)
    }
    return kept to hidden
}

private val readable = Json { prettyPrint = true }

/** The call as it was sent, to copy: its input and its output, as JSON where they were. */
fun jsonOf(body: ItemBody.ToolCall): String {
    fun read(text: String): JsonElement? = text.takeIf { it.isNotBlank() }?.let { sent ->
        runCatching { readable.parseToJsonElement(sent) }.getOrNull().takeIf { it is JsonObject || it is JsonArray } ?: JsonPrimitive(sent)
    }
    return readable.encodeToString(JsonObject.serializer(), buildJsonObject {
        read(body.input)?.let { put("input", it) }
        read(body.output)?.let { put("output", it) }
    })
}
