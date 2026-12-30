package org.kapelle.android.model

import java.util.UUID
import java.util.concurrent.ConcurrentHashMap

/** What was typed for each thread and not sent, while the app runs. */
class Drafts {
    private val texts = ConcurrentHashMap<ThreadRef, String>()
    /** By where they are made: the threads begun and not sent to yet, so that what was typed for one is found again. */
    private val begun = ConcurrentHashMap<String, String>()

    operator fun get(at: ThreadRef): String = texts[at] ?: ""

    operator fun set(at: ThreadRef, text: String) {
        if (text.isEmpty()) texts.remove(at) else texts[at] = text
    }

    /** A message that wasn't taken, before what was typed since. */
    fun handBack(at: ThreadRef, text: String) {
        if (text.isNotBlank()) texts.merge(at, text) { since, back -> if (since.isBlank()) back else "$back\n$since" }
    }

    /** The new thread at `place`: the one begun there before, unless a message was sent in it (`exists`). */
    fun newThread(place: String, exists: (String) -> Boolean): String {
        begun[place]?.takeIf { !exists(it) }?.let { return it }
        return UUID.randomUUID().toString().also { begun[place] = it }
    }
}
