package org.kapelle.android.model

/** 1 s, doubling, to 30 s. */
class Backoff(private val first: Long = 1_000, private val most: Long = 30_000) {
    private var next = first

    fun next(): Long = next.also { next = minOf(most, next * 2) }

    fun reset() {
        next = first
    }
}
