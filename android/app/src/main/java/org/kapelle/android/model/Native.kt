package org.kapelle.android.model

/**
 * Kapelle's Rust in the app (`crates/android`). Text crosses as UTF-8 bytes; null comes back when
 * the Rust failed, or the library isn't there, and the text is then shown as it is.
 */
object Native {
    private val loaded = try {
        System.loadLibrary("kapelle_android")
        true
    } catch (e: UnsatisfiedLinkError) {
        false
    }

    private external fun echoBytes(text: ByteArray): IntArray?

    /** How long `text` is, asked of Rust: only to measure what a call costs. */
    fun echo(text: String): IntArray? = if (loaded) echoBytes(text.encodeToByteArray()) else null
}
