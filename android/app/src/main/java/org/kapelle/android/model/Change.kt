package org.kapelle.android.model

/*
 * What a file change changed, worked out by the desktop's own code (`crates/text/src/change.rs`).
 */

/** A diff's body (each line `+`, `-` or ` ` and the line); `every`: every occurrence was replaced; `places`: how many edits it is made of. */
data class Change(val diff: String, val every: Boolean, val places: Int = 1)

/** The change a file-changing tool's input asks for; null for an input that isn't one (or was cut off). */
fun changeOf(input: String): Change? {
    val said = Native.change(input) ?: return null
    val (every, places) = said.substringBefore('\n').split(' ')
    return Change(said.substringAfter('\n'), every == "1", places.toInt())
}

/** `old` turned into `new`, line by line. */
fun diffLines(old: String, new: String): String =
    Native.lines(old, new) ?: (old.lines().map { "-$it" } + new.lines().map { "+$it" }).joinToString("\n")

/** `diff` with only the lines it changes and `around` of those next to them; `@@` stands for what is left out between. */
fun nearDiff(diff: String, around: Int): String = Native.near(diff, around) ?: diff

/** The lines `diff` puts in, by where they are in the new text, counted from 0. */
fun linesPutIn(diff: String): Set<Int> {
    val runs = Native.putIn(diff) ?: return emptySet()
    return (runs.indices step 2).flatMapTo(HashSet()) { runs[it] until runs[it] + runs[it + 1] }
}

/** Whether `text` is a unified diff already: it has a hunk's header. */
fun isUnified(text: String): Boolean = text.lineSequence().any { it.startsWith("@@") }

/** What a line of a diff is: in the order of the Rust's `LineKind`. */
enum class DiffLine { Kept, Added, Removed, Hunk, File }

/** A diff's lines, as `split('\n')` cuts them, by what each is, and the coloured stretches of the code in them, placed in the whole. */
class ColouredDiff(val kinds: List<DiffLine>, val stretches: List<CodeStretch>)

/** `diff` of code in `lang`, asked for whole: a call for each line would cost more than the colouring. */
fun diffOf(diff: String, lang: String): ColouredDiff {
    val lang = if (diff.length > MOST_COLOURED) "" else lang
    val said = Native.diff(diff, lang) ?: return ColouredDiff(List(diff.count { it == '\n' } + 1) { DiffLine.Kept }, emptyList())
    val lines = said[0]
    return ColouredDiff(List(lines) { DiffLine.entries[said[1 + it]] }, stretches(said, 1 + lines))
}

/** What each line of `diff` is. */
fun diffKinds(diff: String): List<DiffLine> = diffOf(diff, "").kinds
