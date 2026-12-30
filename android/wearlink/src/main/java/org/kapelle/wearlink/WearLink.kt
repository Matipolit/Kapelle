package org.kapelle.wearlink

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/**
 * What the phone app and the watch app say to each other over the Wearable Data Layer. The watch
 * has no connection of its own: the phone keeps [WatchState] up to date as a data item, answers
 * the watch's requests for a thread's last lines and for one of them whole, and does what is tapped
 * on the watch through its own connection to the host.
 */
object Paths {
    /** The data item the phone keeps up to date: [WatchState] under [KEY_STATE]. */
    const val STATE = "/kapelle/state"
    const val KEY_STATE = "state"
    /** A request with a [WatchThread.id]; the answer is [ThreadLines]. */
    const val THREAD = "/kapelle/thread"
    /** A request with a [WatchLook]; the answer is a [WholePage]. */
    const val ITEM = "/kapelle/item"
    /** A request with a [WatchAction]; the answer is [Done]. */
    const val ACT = "/kapelle/act"
    /** What the phone app declares, so the watch finds it among the devices it is paired with. */
    const val PHONE_CAPABILITY = "kapelle_phone"
}

/** What the watch shows: the computers of the phone app, and their threads that matter now. */
@Serializable
data class WatchState(
    /** The computer's name, or "Kapelle" for several; null: the phone app has none. */
    val host: String? = null,
    /** The first one's key; null: nothing can be tapped. Whose a thread is, its own id says. */
    val hostKey: String? = null,
    /** Whether the phone is connected to any of them now. */
    val connected: Boolean = false,
    /** The names of those that can't be reached. */
    val away: List<String> = emptyList(),
    /** When the phone wrote this, in milliseconds. */
    val at: Long = 0,
    /** Waiting first, then working, then the latest. */
    val threads: List<WatchThread> = emptyList(),
    /** Whether the phone chose system colours instead of Kapelle's Swiss Signal palette. */
    val useSystemColors: Boolean = false,
) {
    /** What is wrong with the connections, if anything. */
    val trouble: String? get() = when {
        away.isNotEmpty() -> "${away.joinToString()} not reachable"
        host != null && !connected -> "Not connected"
        else -> null
    }
}

@Serializable
data class WatchThread(
    /**
     * What the phone knows it by, sent back as it is with what is tapped: its computer's key is in
     * it, so that even a watch app from before there were several asks the right one.
     */
    val id: String,
    val title: String,
    /** Its project's name ("Chats" for a scratch chat). */
    val project: String,
    val state: ThreadState,
    /** What it waits on, when it waits and the phone has learnt what. */
    val ask: WatchAsk? = null,
    /** Its computer's name, when the phone has several. */
    val computer: String? = null,
) {
    /** Where it is, for the line under its title. */
    val place get() = listOfNotNull(computer, project).filter { it.isNotBlank() }.joinToString(" · ")
}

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

/** A message, a tool call or a notice, cut to what a list of them has room for. */
@Serializable
data class Line(
    val kind: LineKind,
    /** In plain words, which is all a watch app before 0.11.8 shows. */
    val text: String,
    /** What to ask for to see it whole ([WatchLook]); null from a phone app that can't show it. */
    val item: String? = null,
    /** The same as its Markdown sets it; empty where `text` is as good. */
    val pieces: List<Piece> = emptyList(),
)

@Serializable
enum class LineKind {
    @SerialName("user") User,
    @SerialName("agent") Agent,
    @SerialName("tool") Tool,
    @SerialName("notice") Notice,
}

/** The [MdBlock.Heading.level] of a small label over what follows it, which no Markdown has. */
const val LABEL = 0

/** What the watch draws as one row: a block, or a part of one too long to be laid out at once. */
@Serializable
data class Piece(
    val block: MdBlock,
    /** It is the rest of the one before, with no gap between them. */
    val goesOn: Boolean = false,
    /** What each line of a diff is, a letter each: `+` put in, `-` taken out, `@` a place, `f` a file, else a space. */
    val lines: String = "",
)

/** Asks for a page, counted from 0, of the message, call or request `item` of the thread the phone knows as `thread`. */
@Serializable
data class WatchLook(val thread: String, val item: String, val page: Int = 0)

/** A page of a message, a call or a request that is shown whole (all of it at once could be too much), or why it couldn't be had. */
@Serializable
data class WholePage(
    /** What it is: `Agent`, `Command`. */
    val label: String = "",
    /** A call's title; empty where the pieces say it. */
    val title: String = "",
    val failed: Boolean = false,
    /** It isn't finished: there will be more of it. */
    val going: Boolean = false,
    val pieces: List<Piece> = emptyList(),
    /** There is a page after this one. */
    val more: Boolean = false,
    val problem: String? = null,
)

/**
 * What was tapped on the watch, for a thread of the computer with key `host`: from a watch,
 * [WatchState.hostKey] and the [WatchThread.id], which says better whose it is.
 */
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
