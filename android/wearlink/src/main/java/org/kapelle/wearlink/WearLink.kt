package org.kapelle.wearlink

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/**
 * What the phone app and the watch app say to each other over the Wearable Data Layer. The watch
 * has no connection of its own: the phone keeps [WatchState] up to date as a data item, answers
 * the watch's requests for a thread's last lines, and does what is tapped on the watch through
 * its own connection to the host.
 */
object Paths {
    /** The data item the phone keeps up to date: [WatchState] under [KEY_STATE]. */
    const val STATE = "/kapelle/state"
    const val KEY_STATE = "state"
    /** A request with a thread's id; the answer is [ThreadLines]. */
    const val THREAD = "/kapelle/thread"
    /** A request with a [WatchAction]; the answer is [Done]. */
    const val ACT = "/kapelle/act"
    /** What the phone app declares, so the watch finds it among the devices it is paired with. */
    const val PHONE_CAPABILITY = "kapelle_phone"
}

/** What the watch shows: the computer open in the phone app, and its threads that matter now. */
@Serializable
data class WatchState(
    /** The computer's name; null: none is open in the phone app. */
    val host: String? = null,
    /** Its key, so that what is tapped goes to the computer it was shown for. */
    val hostKey: String? = null,
    /** Whether the phone is connected to it now. */
    val connected: Boolean = false,
    /** When the phone wrote this, in milliseconds. */
    val at: Long = 0,
    /** Waiting first, then working, then the latest. */
    val threads: List<WatchThread> = emptyList(),
    /** Whether the phone chose system colours instead of Kapelle's Swiss Signal palette. */
    val useSystemColors: Boolean = false,
)

@Serializable
data class WatchThread(
    val id: String,
    val title: String,
    /** Its project's name ("Chats" for a scratch chat). */
    val project: String,
    val state: ThreadState,
    /** What it waits on, when it waits and the phone has learnt what. */
    val ask: WatchAsk? = null,
)

@Serializable
enum class ThreadState {
    @SerialName("waiting") Waiting,
    @SerialName("working") Working,
    @SerialName("failed") Failed,
    @SerialName("idle") Idle,
}

/** A request the thread waits on that the watch can answer. */
@Serializable
sealed interface WatchAsk {
    val item: String

    @Serializable @SerialName("approval")
    data class Approval(override val item: String, val tool: String, val summary: String) : WatchAsk

    /** One question: answered with one of `options`, or words of the user's own. */
    @Serializable @SerialName("question")
    data class Question(override val item: String, val question: String, val options: List<String>) : WatchAsk
}

/** A thread's last lines, oldest first, and what it waits on; or why they couldn't be had. */
@Serializable
data class ThreadLines(
    val thread: String,
    val lines: List<Line> = emptyList(),
    val ask: WatchAsk? = null,
    val problem: String? = null,
)

@Serializable
data class Line(val kind: LineKind, val text: String)

@Serializable
enum class LineKind {
    @SerialName("user") User,
    @SerialName("agent") Agent,
    @SerialName("tool") Tool,
    @SerialName("notice") Notice,
}

/** What was tapped on the watch, for a thread of the computer with key `host`. */
@Serializable
data class WatchAction(
    val host: String,
    val thread: String,
    val kind: ActionKind,
    /** The approval or question answered. */
    val item: String? = null,
    val question: String? = null,
    val options: List<String> = emptyList(),
    /** An answer's or a reply's words. */
    val text: String? = null,
)

@Serializable
enum class ActionKind {
    @SerialName("allow") Allow,
    @SerialName("deny") Deny,
    @SerialName("answer") Answer,
    @SerialName("reply") Reply,
    @SerialName("stop") Stop,
}

/** How an action went: `problem` says why it didn't. */
@Serializable
data class Done(val ok: Boolean, val problem: String? = null)

val linkJson = Json {
    ignoreUnknownKeys = true
    encodeDefaults = true
    explicitNulls = false
    classDiscriminator = "type"
}

inline fun <reified T> T.toBytes(): ByteArray = linkJson.encodeToString(this).toByteArray(Charsets.UTF_8)

inline fun <reified T> ByteArray.read(): T = linkJson.decodeFromString(String(this, Charsets.UTF_8))
