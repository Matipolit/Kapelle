package org.kapelle.android.model

import java.util.UUID
import java.util.concurrent.ConcurrentHashMap

/** What was typed for each thread and not sent, while the app runs. */
class Drafts {
    private val texts = ConcurrentHashMap<String, String>()
    /** By where they are made: the threads begun and not sent to yet, so that what was typed for one is found again. */
    private val begun = ConcurrentHashMap<String, String>()

    operator fun get(thread: String): String = texts[thread] ?: ""

    operator fun set(thread: String, text: String) {
        if (text.isEmpty()) texts.remove(thread) else texts[thread] = text
    }

    /** The new thread at `place`: the one begun there before, unless a message was sent in it (`exists`). */
    fun newThread(place: String, exists: (String) -> Boolean): String {
        begun[place]?.takeIf { !exists(it) }?.let { return it }
        return UUID.randomUUID().toString().also { begun[place] = it }
    }
}
