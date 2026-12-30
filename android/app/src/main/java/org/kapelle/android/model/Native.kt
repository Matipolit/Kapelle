package org.kapelle.android.model

/**
 * Kapelle's Rust in the app (`crates/android`, over `crates/text`): what the desktop makes of text
 * too, written once. Text crosses as UTF-8 bytes, places are counted in UTF-16 as Kotlin does.
 * Null comes back when there is nothing, when the Rust failed, or when the library isn't there;
 * the text is then shown as it is. Each call copies what it is given: ask once for a whole thing,
 * and keep the answer.
 */
object Native {
    private val loaded = try {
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
    private external fun nearBytes(diff: ByteArray, around: Int): ByteArray?
    private external fun putInBytes(diff: ByteArray): IntArray?

    /** How long `text` is, asked of Rust: only to measure what a call costs. */
    fun echo(text: String): IntArray? = if (loaded) echoBytes(text.encodeToByteArray()) else null

    /** The coloured stretches of `code`: start, end and [CodeClass], over and over. */
    fun highlight(code: String, lang: String): IntArray? = if (loaded) highlightBytes(code.encodeToByteArray(), lang.encodeToByteArray()) else null

    /** How many lines `diff` has, each one's [DiffLine], then its code's stretches as [highlight] has them. */
    fun diff(diff: String, lang: String): IntArray? = if (loaded) diffBytes(diff.encodeToByteArray(), lang.encodeToByteArray()) else null

    /** An edit's change: `<1 for every occurrence, else 0> <how many places>`, a line break, its diff. */
    fun change(input: String): String? = if (loaded) changeBytes(input.encodeToByteArray())?.decodeToString() else null

    fun lines(old: String, new: String): String? = if (loaded) linesBytes(old.encodeToByteArray(), new.encodeToByteArray())?.decodeToString() else null

    fun near(diff: String, around: Int): String? = if (loaded) nearBytes(diff.encodeToByteArray(), around)?.decodeToString() else null

    /** The runs of lines `diff` puts in: the first and how many, over and over. */
    fun putIn(diff: String): IntArray? = if (loaded) putInBytes(diff.encodeToByteArray()) else null
}
