package org.kapelle.android.model

/** After how long down a host counts as gone, and how often one gone is tried with the app away. */
const val GONE_AFTER_MS = 10 * 60_000L
const val GONE_RETRY_MS = 5 * 60_000L

/** 1 s, doubling, to 30 s. */
class Backoff(private val first: Long = 1_000, private val most: Long = 30_000) {
    private var next = first

    fun next(): Long = next.also { next = minOf(most, next * 2) }

    fun reset() {
        next = first
    }
}
