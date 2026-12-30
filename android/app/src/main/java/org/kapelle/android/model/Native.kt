package org.kapelle.android.model

/**
 * Kapelle's Rust in the app (`crates/android`, over `crates/text`): what the desktop makes of text
 * too, written once. Text crosses as UTF-8 bytes, places are counted in UTF-16 as Kotlin does.
 * Null comes back when there is nothing, when the Rust failed, or when the library isn't there;
 * the text is then shown as it is. Each call copies what it is given: ask once for a whole thing,
 * and keep the answer.
 */
object Native {
    internal val loaded = try {
        System.loadLibrary("kapelle_android")
        true
    } catch (e: UnsatisfiedLinkError) {
        false
    }

    private external fun echoBytes(text: ByteArray): IntArray?
    private external fun highlightBytes(code: ByteArray, lang: ByteArray): IntArray?
    private external fun diffBytes(diff: ByteArray, lang: ByteArray): IntArray?
    private external fun changeBytes(input: ByteArray): ByteArray?
    private external fun linesBytes(old: ByteArray, new: ByteArray): ByteArray?
    private external fun nearBytes(around: Int, diff: ByteArray): ByteArray?
    private external fun putInBytes(diff: ByteArray): IntArray?
    private external fun headBytes(kind: ByteArray, title: ByteArray, input: ByteArray): ByteArray?
    private external fun markdownBytes(source: ByteArray): ByteArray?
    private external fun plainBytes(source: ByteArray): ByteArray?
    private external fun cutBytes(most: Int, texts: ByteArray): IntArray?
    private external fun broughtBytes(text: ByteArray): ByteArray?
    private external fun languageBytes(path: ByteArray): ByteArray?
    private external fun limitBytes(label: ByteArray): ByteArray?
    private external fun untilBytes(seconds: Int): ByteArray?
    private external fun tokensBytes(count: Int): ByteArray?
    private external fun aloneBytes(title: ByteArray): ByteArray?
    private external fun shownBytes(kind: ByteArray, title: ByteArray, input: ByteArray, output: ByteArray): ByteArray?

    /** How long `text` is, asked of Rust: only to measure what a call costs. */
    fun echo(text: String): IntArray? = if (loaded) echoBytes(text.encodeToByteArray()) else null

    /** The coloured stretches of `code`: start, end and [CodeClass], over and over. */
    fun highlight(code: String, lang: String): IntArray? = if (loaded) highlightBytes(code.encodeToByteArray(), lang.encodeToByteArray()) else null

    /** How many lines `diff` has, each one's [DiffLine], then its code's stretches as [highlight] has them. */
    fun diff(diff: String, lang: String): IntArray? = if (loaded) diffBytes(diff.encodeToByteArray(), lang.encodeToByteArray()) else null

    /** An edit's change: `<1 for every occurrence, else 0> <how many places>`, a line break, its diff. */
    fun change(input: String): String? = if (loaded) changeBytes(input.encodeToByteArray())?.decodeToString() else null

    fun lines(old: String, new: String): String? = if (loaded) linesBytes(old.encodeToByteArray(), new.encodeToByteArray())?.decodeToString() else null

    fun near(diff: String, around: Int): String? = if (loaded) nearBytes(around, diff.encodeToByteArray())?.decodeToString() else null

    /** The runs of lines `diff` puts in: the first and how many, over and over. */
    fun putIn(diff: String): IntArray? = if (loaded) putInBytes(diff.encodeToByteArray()) else null

    /** What a call's row shows, a line each: its kind, lines added, lines removed (-1: not known), its title. */
    fun head(kind: String, title: String, input: String): String? =
        if (loaded) headBytes(kind.encodeToByteArray(), title.encodeToByteArray(), input.encodeToByteArray())?.decodeToString() else null

    /** Markdown as blocks of styled words, as JSON: [MdBlock]s. */
    fun markdown(source: String): String? = if (loaded) markdownBytes(source.encodeToByteArray())?.decodeToString() else null

    /** A reply's words without its Markdown, a line a block. */
    fun plain(source: String): String? = if (loaded) plainBytes(source.encodeToByteArray())?.decodeToString() else null

    /** How many lines are left out of `texts` under each other when `most` are shown, then where each text that is shown ends. */
    fun cut(texts: List<String>, most: Int): IntArray? =
        if (loaded) cutBytes(most, texts.joinToString("\u0000") { it.replace('\u0000', ' ') }.encodeToByteArray()) else null

    /** A message's words without what it brought, and that, as JSON: [Brought]. */
    fun brought(text: String): String? = if (loaded) broughtBytes(text.encodeToByteArray())?.decodeToString() else null

    /** The language a file is in, as [highlight] names it: by a few whole names, else its extension. */
    fun language(path: String): String = (if (loaded) languageBytes(path.encodeToByteArray())?.decodeToString() else null).orEmpty()

    /** A usage limit's short name: `Codex · 5-hour` → `5h`. */
    fun limitName(label: String): String = (if (loaded) limitBytes(label.encodeToByteArray())?.decodeToString() else null) ?: label

    /** How long until what is `seconds` from now: `45m`, `2h 10m`, `6d 23h`. */
    fun until(seconds: Long): String = (if (loaded) untilBytes(seconds.coerceIn(0, Int.MAX_VALUE.toLong()).toInt())?.decodeToString() else null).orEmpty()

    /** A count of tokens, short: `950`, `62k`, `1.2M`. */
    fun tokens(count: Long): String = (if (loaded) tokensBytes(count.coerceIn(0, Int.MAX_VALUE.toLong()).toInt())?.decodeToString() else null) ?: "$count"

    /** A call's title, in words, where nothing else of it is known. */
    fun alone(title: String): String? = if (loaded) aloneBytes(title.encodeToByteArray())?.decodeToString() else null

    /** An opened call's parts, as JSON: [Shown]. */
    fun shown(kind: String, title: String, input: String, output: String): String? =
        if (loaded) shownBytes(kind.encodeToByteArray(), title.encodeToByteArray(), input.encodeToByteArray(), output.encodeToByteArray())?.decodeToString() else null
}
