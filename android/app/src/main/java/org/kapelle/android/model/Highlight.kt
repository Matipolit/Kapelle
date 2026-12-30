package org.kapelle.android.model

/*
 * Code coloured by what each stretch is, by the desktop's own code (`crates/text/src/highlight.rs`).
 */

/** What a stretch of code is: in the order of the Rust's `Class`. */
enum class CodeClass {
    Keyword,
    /** A type's name: a language's own, or a capitalised word where those are types. */
    Type,
    String,
    Comment,
    Number,
    /** `true`, `false`, `null`, `None` and the like. */
    Literal,
}

/** `code[start, end)` is a `kind`. */
data class CodeStretch(val start: Int, val end: Int, val kind: CodeClass)

/** Longer code is shown plain: colouring it would hold the screen up. */
const val MOST_COLOURED = 200_000

/** The language a file is in, as [highlight] names it: by a few whole names, else its extension. */
fun languageOf(path: String): String = when (val name = path.substringAfterLast('/')) {
    "Makefile", "makefile", "GNUmakefile" -> "make"
    "Dockerfile", "Containerfile" -> "dockerfile"
    "CMakeLists.txt" -> "cmake"
    ".bashrc", ".bash_profile", ".profile", ".zshrc", ".zprofile", "PKGBUILD", ".envrc" -> "sh"
    "Gemfile", "Rakefile" -> "ruby"
    "Cargo.lock", "Pipfile" -> "toml"
    ".gitconfig", ".editorconfig" -> "ini"
    else -> if (name.lastIndexOf('.') > 0) name.substringAfterLast('.').lowercase() else ""
}

/** The coloured stretches of `code` in the language `name` (a fence's): sorted, apart. Empty for a language that isn't known. */
fun highlight(code: String, name: String): List<CodeStretch> {
    if (name.isEmpty() || code.length > MOST_COLOURED) return emptyList()
    return stretches(Native.highlight(code, name.lowercase()) ?: return emptyList(), 0)
}

/** The stretches in `said` from `from` on, three numbers each. */
internal fun stretches(said: IntArray, from: Int): List<CodeStretch> =
    List((said.size - from) / 3) { val at = from + it * 3; CodeStretch(said[at], said[at + 1], CodeClass.entries[said[at + 2]]) }
