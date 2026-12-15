package org.kapelle.android.model

/**
 * What the desktop writes into a sent message for what went with it: a line
 * `![Pasted image](<…/pasted/<id>.png>)` per image, and `[name](<…/attached/<thread>/name> "12.3 KB")`
 * per file (the name with Markdown's punctuation escaped). Shown as chips, not as Markdown.
 */
sealed interface Attached {
    data object Image : Attached
    data class File(val name: String, val size: String) : Attached
}

private val IMAGE = Regex("""^!\[[^\]]*]\(<([^>]*)>\)$""")
private val FILE = Regex("""^\[((?:\\.|[^\]\\])*)]\(<([^>]*)> "([^"]*)"\)$""")

/** The folder's name `levels` above the file `path`'s. */
private fun parentName(path: String, levels: Int): String? {
    val parts = path.trimEnd('/').split('/')
    return parts.getOrNull(parts.size - 1 - levels)
}

/** `text` without the lines that name what went with it, and those things, in order. */
fun splitAttached(text: String): Pair<String, List<Attached>> {
    val found = mutableListOf<Attached>()
    val kept = text.lines().filter { line ->
        val trimmed = line.trim()
        val image = IMAGE.matchEntire(trimmed)?.takeIf { parentName(it.groupValues[1], 1) == "pasted" }
        val file = FILE.matchEntire(trimmed)?.takeIf { parentName(it.groupValues[2], 2) == "attached" }
        when {
            image != null -> found += Attached.Image
            file != null -> found += Attached.File(file.groupValues[1].replace(Regex("""\\(.)"""), "$1"), file.groupValues[3])
            else -> return@filter true
        }
        false
    }
    return kept.joinToString("\n").trim() to found
}
