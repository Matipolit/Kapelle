package org.kapelle.android.model

/*
 * Code coloured by what each stretch is, as the desktop colours it: a port of the core's
 * `highlight.rs`, with its words; a change belongs in both. It knows words, strings, comments and
 * numbers, not grammar: fast enough to run again on every streamed piece of a code block, and
 * wrong only in ways that colour a little less.
 */

/** What a stretch of code is. */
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

/** How a language is read. */
private class Lang(
    val lineComments: List<String> = emptyList(),
    val blockComment: Pair<String, String>? = null,
    /** Quotes that open and close a string; strings may hold `\`-escapes. */
    val quotes: String,
    val keywords: Set<String> = emptySet(),
    val types: Set<String> = emptySet(),
    val literals: Set<String> = emptySet(),
    /** A capitalised word is a type's name. */
    val capitalsAreTypes: Boolean = false,
    /** `-` belongs to words (shell options, CSS properties). */
    val dashesInWords: Boolean = false,
)

private fun words(all: String) = all.split(' ').toSet()

private val C_LIKE_LITERALS = words("true false null nullptr NULL undefined nil None Some Ok Err self Self this super")

private val RUST = Lang(
    lineComments = listOf("//"),
    blockComment = "/*" to "*/",
    quotes = "\"",
    keywords = words(
        "as async await break const continue crate dyn else enum extern fn for if impl in let loop match mod move mut " +
        "pub ref return static struct trait type unsafe use where while yield",
    ),
    types = words("bool char str u8 u16 u32 u64 u128 usize i8 i16 i32 i64 i128 isize f32 f64 String Vec Option Result Box Rc Arc"),
    literals = C_LIKE_LITERALS,
    capitalsAreTypes = true,
)

private val C_FAMILY = Lang(
    lineComments = listOf("//"),
    blockComment = "/*" to "*/",
    quotes = "\"'`",
    keywords = words(
        "abstract async await break case catch class const continue default defer delete do else enum export extends " +
        "final finally for from func function go if implements import in instanceof interface let namespace new of " +
        "override package private protected public return static struct switch template throw throws try typedef typeof " +
        "var virtual void while yield fun val when object data sealed property signal readonly required alias type auto " +
        "using include define ifdef ifndef endif pragma",
    ),
    types = words(
        "int long short char float double bool boolean string number unsigned signed size_t byte any unknown never real " +
        "var error rune uint int64 uint64 int32 uint32",
    ),
    literals = C_LIKE_LITERALS,
    capitalsAreTypes = true,
)

private val PYTHON = Lang(
    lineComments = listOf("#"),
    quotes = "\"'",
    keywords = words(
        "and as assert async await break class continue def del elif else except finally for from global if import in " +
        "is lambda nonlocal not or pass raise return try while with yield match case",
    ),
    types = words("int float str bytes bool list dict set tuple object"),
    literals = words("True False None self cls"),
    capitalsAreTypes = true,
)

private val SHELL = Lang(
    lineComments = listOf("#"),
    quotes = "\"'",
    keywords = words(
        "if then else elif fi for in do done while until case esac function return export local set unset readonly " +
        "source exit cd echo exec eval trap shift",
    ),
    literals = words("true false"),
    dashesInWords = true,
)

private val DATA = Lang(
    lineComments = listOf("#", "//"),
    quotes = "\"'",
    literals = words("true false null yes no on off ~"),
    dashesInWords = true,
)

private val SQL = Lang(
    lineComments = listOf("--"),
    blockComment = "/*" to "*/",
    quotes = "'\"",
    keywords = words(
        "select from where and or not insert into values update set delete create table index drop alter add join left " +
        "right inner outer on as group by order having limit offset union distinct primary key foreign references " +
        "default if exists begin commit rollback pragma with case when then else end is in like",
    ),
    types = words("integer int text real blob varchar boolean timestamp numeric"),
    literals = words("null true false"),
)

private val CSS = Lang(
    blockComment = "/*" to "*/",
    quotes = "\"'",
    keywords = words("important media import keyframes from to"),
    literals = words("none auto inherit initial"),
    dashesInWords = true,
)

private val LUA = Lang(
    lineComments = listOf("--"),
    blockComment = "--[[" to "]]",
    quotes = "\"'",
    keywords = words("and break do else elseif end for function goto if in local not or repeat return then until while"),
    literals = words("nil true false self"),
)

private val RUBY = Lang(
    lineComments = listOf("#"),
    blockComment = "=begin" to "=end",
    quotes = "\"'",
    keywords = words(
        "alias and begin break case class def defined? do else elsif end ensure for if in module next not or redo " +
        "rescue retry return then undef unless until when while yield require attr_reader attr_accessor puts",
    ),
    literals = words("nil true false self super"),
    capitalsAreTypes = true,
)

private val PHP = Lang(
    lineComments = listOf("//", "#"),
    blockComment = "/*" to "*/",
    quotes = "\"'",
    keywords = words(
        "abstract and as break case catch class const continue default do echo else elseif extends final finally fn for " +
        "foreach function global if implements include interface match namespace new or private protected public " +
        "require return static switch throw trait try use var while yield",
    ),
    types = words("int float string bool array void mixed object"),
    literals = words("null true false NULL TRUE FALSE self parent this"),
    capitalsAreTypes = true,
)

/** Markup (HTML, XML, SVG): its comments and its attributes' values. */
private val MARKUP = Lang(
    blockComment = "<!--" to "-->",
    quotes = "\"'",
    dashesInWords = true,
)

/** How a fence's language is read; null for one this doesn't know (shown plain). */
private fun lang(name: String): Lang? = when (name) {
    "rust", "rs" -> RUST
    "c", "h", "cpp", "c++", "cc", "hpp", "cxx", "go", "golang", "java", "kotlin", "kt", "kts", "js", "javascript", "jsx", "mjs", "ts", "typescript", "tsx", "qml", "swift", "cs", "csharp", "dart", "scala", "zig", "glsl", "wgsl", "hlsl", "proto" -> C_FAMILY
    "python", "py", "python3" -> PYTHON
    "sh", "bash", "zsh", "shell", "console", "fish", "ps1", "powershell" -> SHELL
    "json", "jsonc", "json5", "toml", "yaml", "yml", "ini", "cfg", "conf", "env", "dockerfile", "make", "makefile", "cmake", "nix" -> DATA
    "sql", "sqlite", "postgres", "postgresql", "mysql" -> SQL
    "css", "scss", "less" -> CSS
    "lua" -> LUA
    "ruby", "rb", "gemfile", "rake" -> RUBY
    "php" -> PHP
    "html", "htm", "xml", "svg", "xhtml", "vue", "plist", "ui", "qrc", "xsd", "kcfg" -> MARKUP
    "perl", "pl", "r", "awk", "tcl", "properties" -> SHELL
    else -> null
}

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

/** The coloured stretches of `code` in the language `name` (a fence's): sorted, apart. Empty for a language this doesn't know. */
fun highlight(code: String, name: String): List<CodeStretch> {
    val lang = lang(name.lowercase()) ?: return emptyList()
    if (code.length > MOST_COLOURED) return emptyList()
    val out = mutableListOf<CodeStretch>()
    fun wordChar(c: Char) = c.isLetterOrDigit() || c == '_' || (c == '-' && lang.dashesInWords)
    var at = 0
    while (at < code.length) {
        val c = code[at]
        val comment = lang.lineComments.firstOrNull { code.startsWith(it, at) }
        // `#` inside a word (`a#b`) or `//` after `:` (a URL) is no comment.
        if (comment != null && !(at > 0 && wordChar(code[at - 1])) && !(comment == "//" && at > 0 && code[at - 1] == ':')) {
            val end = code.indexOf('\n', at).let { if (it < 0) code.length else it }
            out += CodeStretch(at, end, CodeClass.Comment)
            at = end
            continue
        }
        val block = lang.blockComment
        if (block != null && code.startsWith(block.first, at)) {
            val close = code.indexOf(block.second, at + block.first.length)
            val end = if (close < 0) code.length else close + block.second.length
            out += CodeStretch(at, end, CodeClass.Comment)
            at = end
            continue
        }
        if (c in lang.quotes) {
            val end = stringEnd(code, at, c)
            out += CodeStretch(at, end, CodeClass.String)
            at = end
            continue
        }
        if (c in '0'..'9') {
            var end = at
            while (end < code.length && (code[end] in '0'..'9' || code[end] in 'a'..'z' || code[end] in 'A'..'Z' || code[end] == '.' || code[end] == '_')) end++
            out += CodeStretch(at, end, CodeClass.Number)
            at = end
            continue
        }
        if (c.isLetter() || c == '_' || c == '@' || (c == '$' && lang.dashesInWords)) {
            var end = at + 1
            while (end < code.length && wordChar(code[end])) end++
            val word = code.substring(at, end)
            val known = if (lang === SQL) word.lowercase() else word
            val kind = when {
                known in lang.keywords -> CodeClass.Keyword
                word in lang.literals -> CodeClass.Literal
                known in lang.types || (lang.capitalsAreTypes && word[0].isUpperCase() && word.any { it.isLowerCase() }) -> CodeClass.Type
                else -> null
            }
            if (kind != null) out += CodeStretch(at, end, kind)
            at = end
            continue
        }
        at++
    }
    return out
}

/** Where a string opened by `quote` at `start` ends: after its closing quote, or at the end of its line when it has none (one still streaming in). */
private fun stringEnd(code: String, start: Int, quote: Char): Int {
    var escaped = false
    for (at in start + 1 until code.length) {
        val c = code[at]
        when {
            c == '\\' && !escaped -> escaped = true
            c == quote && !escaped -> return at + 1
            // Only backticks and triple quotes span lines; this is near enough.
            c == '\n' && quote != '`' -> return at
            else -> escaped = false
        }
    }
    return code.length
}
