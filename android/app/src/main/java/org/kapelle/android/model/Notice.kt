package org.kapelle.android.model

/** Something to tell the user once: a problem, or a message handed back. */
sealed interface Notice {
    data class Problem(val message: String) : Notice
    data class SendFailed(val thread: String, val text: String, val message: String) : Notice
}
