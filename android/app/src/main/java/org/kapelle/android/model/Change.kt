package org.kapelle.android.model

import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import org.kapelle.android.protocol.wireJson

/*
 * What a file change changed, as the chat shows it opened: the lines it took out and put in,
 * worked out from what the tool was given (Claude Code's `Edit`, `Write` and `NotebookEdit`, and
 * Kapelle's own). As the desktop's `window::change`: a change belongs in both.
 */

/** `diff`: a unified diff's body, each line `+`, `-` or ` ` and the line; `every`: every occurrence was replaced. */
data class Change(val diff: String, val every: Boolean)

/**
 * Past this many lines on both sides of what an edit changed, working out which of them it kept
 * would take too long: the lines between the kept ends are shown as taken out, then put in.
 */
private const val LIMIT = 2000

/** The change a file-changing tool's input asks for; null for an input that isn't one (or was cut off). */
fun changeOf(input: String): Change? {
    val json = try {
        wireJson.parseToJsonElement(input) as? JsonObject
    } catch (e: Exception) {
        null
    } ?: return null
    fun string(key: String) = (json[key] as? JsonPrimitive)?.takeIf { it.isString }?.content
    // What the user made of an edit before it landed: the diff itself.
    string("landed")?.let { return Change(it, false) }
    val old = string("old_string")
    val new = string("new_string")
    if (old != null && new != null) return Change(diffLines(old, new), (json["replace_all"] as? JsonPrimitive)?.booleanOrNull == true)
    // Antigravity's.
    val target = string("Target")
    val replacement = string("Replacement")
    if (target != null && replacement != null) return Change(diffLines(target, replacement), (json["AllowMultiple"] as? JsonPrimitive)?.booleanOrNull == true)
    // A notebook's deleted cell: what it held isn't said.
    val written = string("content") ?: string("Content") ?: if (string("edit_mode") != "delete") string("new_source") ?: return null else return null
    return Change(diffLines("", written), false)
}

/** Lines as Rust's `str::lines` has them: no last empty one after a final newline. */
private fun linesOf(text: String): List<String> {
    if (text.isEmpty()) return emptyList()
    return text.removeSuffix("\n").split('\n').map { it.removeSuffix("\r") }
}

/** `old` turned into `new`, line by line. */
fun diffLines(old: String, new: String): String {
    val a = linesOf(old)
    val b = linesOf(new)
    // The lines at either end that it kept as they were.
    var start = 0
    while (start < a.size && start < b.size && a[start] == b[start]) start++
    var end = 0
    while (end < a.size - start && end < b.size - start && a[a.size - 1 - end] == b[b.size - 1 - end]) end++
    val out = ArrayList<String>(a.size + b.size)
    a.subList(0, start).mapTo(out) { " $it" }
    middle(a.subList(start, a.size - end), b.subList(start, b.size - end), out)
    a.subList(a.size - end, a.size).mapTo(out) { " $it" }
    return out.joinToString("\n")
}

/** `diff` with only the lines it changes and `around` of those next to them; `@@` stands for what is left out between. */
fun nearDiff(diff: String, around: Int): String {
    val lines = if (diff.isEmpty()) emptyList() else diff.split('\n')
    val out = mutableListOf<String>()
    var shown = 0
    for (at in lines.indices) {
        if (lines[at].startsWith(" ")) continue
        val from = maxOf(at - around, shown)
        if (from > shown && out.isNotEmpty()) out += "@@"
        val to = minOf(at + around + 1, lines.size)
        out += lines.subList(minOf(from, to), to)
        shown = maxOf(shown, to)
    }
    return out.joinToString("\n")
}

/** The lines `diff` puts in, by where they are in the new text, counted from 0. */
fun linesPutIn(diff: String): Set<Int> =
    if (diff.isEmpty()) emptySet()
    else diff.split('\n').filter { !it.startsWith("-") }.withIndex().filter { it.value.startsWith("+") }.mapTo(HashSet()) { it.index }

/** What lies between the kept ends: the longest run of lines both have is kept; in each stretch between, what was taken out comes first. */
private fun middle(old: List<String>, new: List<String>, out: MutableList<String>) {
    if (old.size.toLong() * new.size > LIMIT.toLong() * LIMIT) {
        old.mapTo(out) { "-$it" }
        new.mapTo(out) { "+$it" }
        return
    }
    // `lcs[i][j]`: the longest run in common of `old[i..]` and `new[j..]`.
    val lcs = Array(old.size + 1) { IntArray(new.size + 1) }
    for (i in old.indices.reversed()) for (j in new.indices.reversed()) {
        lcs[i][j] = if (old[i] == new[j]) lcs[i + 1][j + 1] + 1 else maxOf(lcs[i + 1][j], lcs[i][j + 1])
    }
    var i = 0
    var j = 0
    while (i < old.size || j < new.size) {
        if (i < old.size && j < new.size && old[i] == new[j]) {
            out += " ${old[i]}"
            i++
            j++
        } else if (j == new.size || (i < old.size && lcs[i + 1][j] >= lcs[i][j + 1])) {
            out += "-${old[i]}"
            i++
        } else {
            out += "+${new[j]}"
            j++
        }
    }
}

/** Whether `text` is a unified diff already: it has a hunk's header. */
fun isUnified(text: String): Boolean = text.lineSequence().any { it.startsWith("@@") }

enum class DiffLine { Kept, Added, Removed, Hunk, File }

/**
 * What each line of `diff` is. A unified diff's file headers (`--- a/x` then `+++ b/x`) and
 * `diff`/`index` lines aren't changes; a diff of Kapelle's own has none, so there `--- ` is a
 * removed `-- `.
 */
fun diffKinds(diff: String): List<DiffLine> {
    val lines = diff.split('\n')
    val unified = isUnified(diff)
    fun header(at: Int) = unified && when {
        lines[at].startsWith("--- ") -> lines.getOrNull(at + 1)?.startsWith("+++ ") == true
        lines[at].startsWith("+++ ") -> at > 0 && lines[at - 1].startsWith("--- ")
        else -> false
    }
    return lines.indices.map { at ->
        val line = lines[at]
        when {
            header(at) -> DiffLine.File
            unified && (line.startsWith("diff ") || line.startsWith("index ")) -> DiffLine.File
            unified && line.startsWith("@@") -> DiffLine.Hunk
            line.startsWith("+") -> DiffLine.Added
            line.startsWith("-") -> DiffLine.Removed
            else -> DiffLine.Kept
        }
    }
}
