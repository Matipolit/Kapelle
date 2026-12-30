package org.kapelle.android.transport

import org.kapelle.android.model.Native

/**
 * The connections to hosts, in Rust (`crates/android/src/net.rs`, over the desktop's own
 * `crates/wire`): dialling, the encryption, the messages' codec, the pings. A connection is a
 * number; what is asked of one that is gone gives null.
 */
internal object Wire {
    init {
        if (!Native.loaded) throw UnsatisfiedLinkError("Kapelle's own part for this kind of phone is missing: it needs a 64-bit one.")
    }

    /** A new private key: 32 bytes. */
    external fun newKey(): ByteArray?
    /** The public key, in hex, of a private one in hex. */
    external fun publicKey(private: ByteArray): ByteArray?
    /**
     * Dials, shakes hands, says hello and waits for the answer: `<number> <its conversation's, or 0>
     * <1 if it goes on with the one asked for, else 0>\n<the welcome's JSON>`, or [why]'s words. Blocks.
     */
    external fun open(asked: ByteArray, private: ByteArray): ByteArray?
    /** The next event: `<its type>\n<its JSON>`; null at the end. Blocks. */
    external fun next(id: Int): ByteArray?
    /** Why it ended: `refused`, `key`, `failed` or `over` (its conversation is, too), a line break, and the words. */
    external fun why(id: Int): ByteArray?
    /** Says a message in a conversation, connected or not; null when there is none such. */
    external fun say(talk: Int, message: ByteArray): IntArray?
    /** Waits, at most `patience` milliseconds, until all that was said there has arrived. */
    external fun arrived(talk: Int, patience: ByteArray): IntArray?
    /** Lets go of a conversation: a list of the messages that aren't known to have arrived. */
    external fun over(talk: Int): ByteArray?
    /** Sends a message, waiting until it is written; null when it can't be. */
    external fun send(id: Int, message: ByteArray): IntArray?
    /** Ends it, and lets go whoever waits for it. */
    external fun close(id: Int): IntArray?
    /** A pairing link as JSON, or `!` and why it isn't one. */
    external fun pairingLink(link: ByteArray): ByteArray?
    /** Whether a Kapelle of `version` can what came with the version `since`; null when it can't. */
    external fun isSince(version: ByteArray, since: ByteArray): IntArray?
}

/** Whether Kapelle `version` ("0.8.10", "0.9.0+2026…") is `since` or newer. */
fun isSince(version: String, since: String): Boolean = Wire.isSince(version.encodeToByteArray(), since.encodeToByteArray()) != null

/** The app's key: its private half as it is kept, its public one, in hex, as hosts know it. */
class AppKey(val private: ByteArray) {
    internal val hex = private.joinToString("") { "%02x".format(it) }
    val public: String by lazy { Wire.publicKey(hex.encodeToByteArray())!!.decodeToString() }

    companion object {
        fun generate() = AppKey(Wire.newKey()!!)
    }
}
