package org.kapelle.android.protocol

import kotlinx.serialization.DeserializationStrategy
import kotlinx.serialization.Serializable
import kotlinx.serialization.builtins.ListSerializer
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonContentPolymorphicSerializer
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonObjectBuilder
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonObject

/*
 * Kapelle's `Command`s and `Event`s (crates/core/src/protocol.rs and
 * model.rs), as JSON: tagged by "type" (an item body by "kind"), names in
 * camelCase. Only what the app uses is read; the rest is ignored.
 */

val wireJson = Json {
    ignoreUnknownKeys = true
    explicitNulls = false
    coerceInputValues = true
    encodeDefaults = true
}

@Serializable
data class ModelChoice(val provider: String, val model: String, val options: Map<String, String> = emptyMap())

/** `fullAccess`, `acceptEdits` or `ask`, kept as written. */
typealias PermissionMode = String

@Serializable
data class Project(
    val id: String,
    /** The machine it is on, by id: the host's own (`Sidebar.here`) or one of its machines. */
    val machine: String = "",
    val title: String,
    val lastUsedAt: Long = 0,
    val color: Int? = null,
    val scratch: Boolean = false,
    /** The profile it is in; `null`: the first. */
    val profile: String? = null,
    /** Its programs open on an invisible screen: its agent works through the machine service. */
    val screen: Boolean = false,
)

@Serializable
data class TaskLink(
    /** The thread whose agent gave it. */
    val parent: String,
    val title: String = "",
    /** The parent's tool call that started it, once known. */
    val item: String? = null,
    /** How its last turn ended: `done`, `failed` or `stopped`; null while it runs. */
    val ended: String? = null,
)

/** How much of the model's context a conversation fills, in tokens. */
@Serializable
data class ContextUse(val used: Long, val window: Long)

/** A thread's job on the machine its project is on (`model::PcJob`). */
@Serializable
data class PcJob(
    val id: String,
    val label: String = "",
    val command: String = "",
    /** By the other machine's clock, in ms. */
    val startedAt: Long = 0,
    /** It ended, and the thread hasn't had its note yet. */
    val ended: Boolean = false,
)

/** A thread as the sidebar has it: `Thread`'s fields beside the view's. */
@Serializable
data class ThreadView(
    val id: String,
    val project: String,
    val title: String,
    val model: ModelChoice,
    val permissionMode: PermissionMode,
    val lastActivityAt: Long = 0,
    val task: TaskLink? = null,
    /** A scratch chat's profile; other threads are in their project's. */
    val profile: String? = null,
    val pcJobs: List<PcJob> = emptyList(),
    /** The context its conversation fills, as last said. */
    val context: ContextUse? = null,
    /** "Review edits": its agent's edits of the project's files wait for the user. */
    val reviewEdits: Boolean = false,
    /** `working`, `active` or `settled`. */
    val state: String,
    val needsUser: Boolean = false,
    val failed: Boolean = false,
    val turnRunning: Boolean = false,
    val jobsRunning: Int = 0,
)

@Serializable
data class Profile(val id: String, val name: String)

/** What a computer lets this phone do: the three switches it keeps with the phone's key (`config::Allows`). */
@Serializable
data class Allows(val steer: Boolean = false, val files: Boolean = false, val projects: Boolean = false)

@Serializable
data class SettingsView(
    val defaultModel: ModelChoice,
    val defaultPermissionMode: PermissionMode,
    /** Whether the usage meter shows each provider's limits. */
    val showClaudeUsage: Boolean = true,
    val showCodexUsage: Boolean = true,
    val showAntigravityUsage: Boolean = true,
    val profiles: List<Profile> = emptyList(),
)

/** A command the agent takes in a project's folder, without its slash. */
@Serializable
data class SlashCommand(val name: String, val description: String = "", val argumentHint: String = "")

/** One of the plan's limits: `percent` of it used, reset at `resetsAt` (unix seconds). */
@Serializable
data class Limit(val kind: String = "", val label: String = "", val percent: Double = 0.0, val resetsAt: Long? = null)

@Serializable
data class UsageView(
    /** Claude's: `session`, `weekly_all`, … */
    val limits: List<Limit> = emptyList(),
    val codex: List<Limit> = emptyList(),
    val antigravity: List<Limit> = emptyList(),
    /** When Claude's were read, unix seconds. */
    val fetchedAt: Long? = null,
    val error: String? = null,
)

/** Another machine of the host's, as far as the app needs it: where a project can be added. */
@Serializable
data class MachineView(val name: String, val id: String? = null, val connected: Boolean = false, val reason: String? = null, val refused: Boolean = false)

/**
 * A file or an image the host read (`FileBody`, `ImageBody`), by `kind`: `text` (its `text`),
 * `image` (its `url`, `data:<type>;base64,…`), `notText`, `notImage`, `tooLarge` (its `bytes`),
 * `missing` or `unreadable` (its `message`).
 */
@Serializable
data class FileBody(val kind: String, val text: String? = null, val url: String? = null, val bytes: Long? = null, val message: String? = null)

/** Something to pick for a model, such as its effort (`effort`, with `low`…`max`). */
@Serializable
data class ModelOption(val id: String, val values: List<String> = emptyList(), val default: String? = null)

@Serializable
data class ModelInfo(val id: String, val name: String, val options: List<ModelOption> = emptyList())

@Serializable
data class ProviderInfo(
    val id: String,
    val name: String,
    val available: Boolean = true,
    /** Why it isn't available. */
    val problem: String = "",
    val models: List<ModelInfo> = emptyList(),
    val permissionModes: List<PermissionMode> = emptyList(),
    /** Its edits can wait for the user, who may change them. */
    val reviewsEdits: Boolean = false,
    /** In a project whose agent works through Kapelle's own tools too: not from an older Kapelle. */
    val reviewsEverywhere: Boolean = false,
)

/** An image that goes with a message: its bytes in standard base64. */
@Serializable
data class PastedImage(val mediaType: String, val data: String)

/** A file that goes with a message, by its name and its bytes in standard base64 (never a path). */
@Serializable
data class AttachedFile(val name: String, val data: String)

@Serializable
data class QuestionOption(val label: String, val description: String = "")

@Serializable
data class Question(val question: String, val header: String = "", val options: List<QuestionOption> = emptyList(), val multiSelect: Boolean = false)

/** An edit that waits, or waited, for the user before it lands ("Review edits"). */
@Serializable
data class EditAsked(
    /** The agent's call it is, an item before it. */
    val call: String? = null,
    /** The file, from the project's folder. */
    val path: String,
    /** What it changes, with some lines around; once the user's own version landed, what that changed. */
    val diff: String = "",
    val added: Int = 0,
    val removed: Int = 0,
    /** The file's text can be shown to be changed. */
    val editable: Boolean = false,
    /** What landed is the user's own version. */
    val changed: Boolean = false,
)

/** An edit under review as a file (`text`: as it is and as the edit would make it), or why it can't be shown (`none`). */
@Serializable
data class ProposalBody(val kind: String, val before: String = "", val after: String = "", val firstLine: Int = 0, val why: String = "")

@Serializable(with = ItemBodySerializer::class)
sealed interface ItemBody {
    @Serializable data class UserMessage(val text: String) : ItemBody
    @Serializable data class AssistantMessage(val text: String, val streaming: Boolean = false) : ItemBody
    @Serializable data class Reasoning(val text: String, val streaming: Boolean = false) : ItemBody
    @Serializable data class ToolCall(
        /** command, fileRead, fileChange, search, web, subagent, other. */
        val tool: String = "other",
        val title: String = "",
        val input: String = "",
        val output: String = "",
        /** running, done, failed. */
        val status: String = "done",
        val added: Int? = null,
        val removed: Int? = null,
        /** The host left out its input, its output or its steps: `readItem` brings them. */
        val more: Boolean = false,
    ) : ItemBody
    @Serializable data class QuestionBody(
        val questions: List<Question> = emptyList(),
        /** pending, answered, cancelled. */
        val state: String = "pending",
        val answers: Map<String, List<String>> = emptyMap(),
    ) : ItemBody
    @Serializable data class Approval(
        val tool: String = "",
        val summary: String = "",
        /** pending, allowed, denied, cancelled. */
        val state: String = "pending",
        /** It is an edit under review, and not only a tool to be let run. */
        val edit: EditAsked? = null,
    ) : ItemBody
    @Serializable data class Error(val message: String) : ItemBody
    @Serializable data class Notice(val text: String, val working: Boolean = false) : ItemBody
    @Serializable data object TurnStart : ItemBody
    /** `inTurn`: it came inside a turn, and began none. */
    @Serializable data class JobNote(val title: String, val text: String = "", val inTurn: Boolean = false) : ItemBody
    /** A kind this app doesn't know, from a newer Kapelle. */
    @Serializable data class Unknown(val kind: String = "") : ItemBody
}

object ItemBodySerializer : JsonContentPolymorphicSerializer<ItemBody>(ItemBody::class) {
    override fun selectDeserializer(element: JsonElement): DeserializationStrategy<ItemBody> =
        when (element.jsonObject["kind"]?.jsonPrimitive?.content) {
            "userMessage" -> ItemBody.UserMessage.serializer()
            "assistantMessage" -> ItemBody.AssistantMessage.serializer()
            "reasoning" -> ItemBody.Reasoning.serializer()
            "toolCall" -> ItemBody.ToolCall.serializer()
            "question" -> ItemBody.QuestionBody.serializer()
            "approval" -> ItemBody.Approval.serializer()
            "error" -> ItemBody.Error.serializer()
            "notice" -> ItemBody.Notice.serializer()
            "turnStart" -> ItemBody.TurnStart.serializer()
            "jobNote" -> ItemBody.JobNote.serializer()
            else -> ItemBody.Unknown.serializer()
        }
}

@Serializable
data class Item(
    val id: String,
    val thread: String,
    /** The tool call of the subagent this belongs to. */
    val parent: String? = null,
    /** Milliseconds since the epoch. */
    val createdAt: Long = 0,
    val body: ItemBody,
)

@Serializable
data class QueuedMessage(val id: String, val text: String, val held: Boolean = false, val note: String? = null)

@Serializable
data class SecretAsk(val id: String, val label: String, val reason: String = "", val placeholder: String? = null)

@Serializable
data class BackgroundTask(
    val id: String,
    /** `subagent`, `command` or `task`. */
    val kind: String = "",
    val agent: String = "",
    val description: String = "",
    val item: String? = null,
    val lastTool: String = "",
    val startedAt: Long = 0,
    val state: String = "",
)

@Serializable(with = EventSerializer::class)
sealed interface Event {
    @Serializable data class Sidebar(val projects: List<Project>, val threads: List<ThreadView>, val scratch: String? = null, val here: String? = null) : Event
    /** `earlier`: rows before these were left out (`openThreadEnd`); `itemsRead` brings them. */
    @Serializable data class ThreadOpened(val thread: String, val items: List<Item>, val queue: List<QueuedMessage> = emptyList(), val earlier: Boolean = false) : Event
    /** What `readItems` asked for, in order; `earlier`: there are rows before these. */
    @Serializable data class ItemsRead(val thread: String, val items: List<Item>, val earlier: Boolean = false) : Event
    /** What `readItem` asked for: the item whole, then those right under it; none when it is gone. */
    @Serializable data class ItemRead(val thread: String, val items: List<Item>) : Event
    @Serializable data class ItemAdded(val item: Item) : Event
    @Serializable data class ItemChanged(val item: Item) : Event
    @Serializable data class TextAppended(val thread: String, val item: String, val delta: String) : Event
    @Serializable data class QueueChanged(val thread: String, val queue: List<QueuedMessage>) : Event
    @Serializable data class Providers(val providers: List<ProviderInfo>) : Event
    @Serializable data class Settings(val settings: SettingsView) : Event
    /** The message wasn't taken: its text, images and files come back. */
    @Serializable data class SendFailed(
        val thread: String,
        val text: String,
        val message: String,
        val images: List<PastedImage> = emptyList(),
        val files: List<AttachedFile> = emptyList(),
    ) : Event
    @Serializable data class Problem(val message: String) : Event
    /** `kind`: waiting, finished or failed. */
    @Serializable data class Notify(val thread: String, val kind: String, val title: String, val body: String) : Event
    @Serializable data class Secrets(val thread: String, val asks: List<SecretAsk>) : Event
    @Serializable data class Background(val thread: String, val tasks: List<BackgroundTask>) : Event
    @Serializable data class Usage(val usage: UsageView) : Event
    /** `provider`: whose agent takes them; `null`: a Kapelle before 0.11.3, which doesn't say. */
    @Serializable data class Commands(val project: String, val provider: String? = null, val commands: List<SlashCommand>) : Event
    @Serializable data class Machines(val machines: List<MachineView>) : Event
    /** `path`: as the machine answered it, `""` when it couldn't be listed (`problem` says why). */
    @Serializable data class Folders(val request: String, val machine: String, val path: String, val folders: List<String> = emptyList(), val problem: String? = null) : Event
    @Serializable data class FileOpened(
        val request: String,
        val path: String,
        val display: String,
        val line: Int? = null,
        val markdown: Boolean = false,
        val body: FileBody,
    ) : Event
    @Serializable data class ImageRead(val project: String, val thread: String? = null, val target: String, val body: FileBody) : Event
    /** What the edit `item`, under review, makes of its file; `stale`: the file changed since the user was shown it. */
    @Serializable data class Proposal(val thread: String, val item: String, val stale: Boolean = false, val body: ProposalBody) : Event
    @Serializable data class JobOutput(val thread: String, val job: String, val text: String) : Event
    /** Kapelle on the host stops, as a window onto it asked; `restart`: it starts again at once. */
    @Serializable data class Stopping(val restart: Boolean = false) : Event
    /** One the app doesn't use: remote access, T3 import, … */
    @Serializable data class Other(val type: String = "") : Event
}

object EventSerializer : JsonContentPolymorphicSerializer<Event>(Event::class) {
    override fun selectDeserializer(element: JsonElement): DeserializationStrategy<Event> =
        when (element.jsonObject["type"]?.jsonPrimitive?.content) {
            "sidebar" -> Event.Sidebar.serializer()
            "threadOpened" -> Event.ThreadOpened.serializer()
            "itemsRead" -> Event.ItemsRead.serializer()
            "itemRead" -> Event.ItemRead.serializer()
            "itemAdded" -> Event.ItemAdded.serializer()
            "itemChanged" -> Event.ItemChanged.serializer()
            "textAppended" -> Event.TextAppended.serializer()
            "queueChanged" -> Event.QueueChanged.serializer()
            "providers" -> Event.Providers.serializer()
            "settings" -> Event.Settings.serializer()
            "sendFailed" -> Event.SendFailed.serializer()
            "problem" -> Event.Problem.serializer()
            "notify" -> Event.Notify.serializer()
            "secrets" -> Event.Secrets.serializer()
            "background" -> Event.Background.serializer()
            "usage" -> Event.Usage.serializer()
            "commands" -> Event.Commands.serializer()
            "machines" -> Event.Machines.serializer()
            "folders" -> Event.Folders.serializer()
            "fileOpened" -> Event.FileOpened.serializer()
            "imageRead" -> Event.ImageRead.serializer()
            "proposal" -> Event.Proposal.serializer()
            "jobOutput" -> Event.JobOutput.serializer()
            "stopping" -> Event.Stopping.serializer()
            else -> Event.Other.serializer()
        }
}

/** The commands the app sends, as Kapelle reads them. */
object Commands {
    private fun command(type: String, body: JsonObjectBuilder.() -> Unit = {}) =
        buildJsonObject {
            put("type", type)
            body()
        }

    /** A command about `thread`. */
    private fun command(type: String, thread: String, body: JsonObjectBuilder.() -> Unit = {}) =
        command(type) {
            put("thread", thread)
            body()
        }

    private fun modelJson(model: ModelChoice) = wireJson.encodeToJsonElement(ModelChoice.serializer(), model)

    fun openThread(thread: String) = command("openThread", thread)
    /** The thread, with only its last `rows` rows (Kapelle 0.8.10 and later). */
    fun openThreadEnd(thread: String, rows: Int) = command("openThreadEnd", thread) { put("rows", rows) }
    /** `rows` rows of `thread` before the row of `before`, or its last; what is open stays (0.8.10 and later). */
    fun readItems(thread: String, before: String?, rows: Int) = command("readItems", thread) {
        before?.let { put("before", it) }
        put("rows", rows)
    }
    /** The item `item` of `thread`, whole, and those right under it: `Event.ItemRead`. */
    fun readItem(thread: String, item: String) = command("readItem", thread) { put("item", item) }
    fun closeThread() = command("closeThread")
    fun send(
        thread: String,
        project: String,
        text: String,
        model: ModelChoice,
        permissionMode: PermissionMode,
        images: List<PastedImage> = emptyList(),
        files: List<AttachedFile> = emptyList(),
        /** A new scratch chat's profile. */
        profile: String? = null,
    ) =
        command("send", thread) {
            put("project", project)
            put("text", text)
            put("images", wireJson.encodeToJsonElement(ListSerializer(PastedImage.serializer()), images))
            put("files", wireJson.encodeToJsonElement(ListSerializer(AttachedFile.serializer()), files))
            put("model", modelJson(model))
            put("permissionMode", permissionMode)
            put("profile", profile.json())
        }

    private fun String?.json() = this?.let { JsonPrimitive(it) } ?: JsonNull

    /** The folder `path` on the machine named `machine` (`null`: the host itself), into `profile`. */
    fun addProject(path: String, profile: String?, machine: String?) =
        command("addProject") {
            put("path", path)
            put("profile", profile.json())
            put("machine", machine.json())
        }
    fun renameProject(project: String, title: String) =
        command("renameProject") {
            put("project", project)
            put("title", title)
        }
    fun setProjectColor(project: String, color: Int) =
        command("setProjectColor") {
            put("project", project)
            put("color", color)
        }
    fun removeProject(project: String) = command("removeProject") { put("project", project) }
    fun moveProject(project: String, profile: String) =
        command("moveProject") {
            put("project", project)
            put("profile", profile)
        }
    /** A scratch chat to another profile (other threads go with their project). */
    fun moveThread(thread: String, profile: String) =
        command("moveThread") {
            put("thread", thread)
            put("profile", profile)
        }
    fun renameThread(thread: String, title: String) =
        command("renameThread") {
            put("thread", thread)
            put("title", title)
        }
    fun regenerateTitle(thread: String) = command("regenerateTitle") { put("thread", thread) }
    fun deleteThread(thread: String) = command("deleteThread") { put("thread", thread) }
    /** `target` as the chat wrote it (`src/ui.rs:42`): `Event.FileOpened` answers `request`. */
    fun readFile(request: String, project: String, thread: String?, target: String) =
        command("readFile") {
            put("request", request)
            put("project", project)
            put("thread", thread.json())
            put("target", target)
        }
    fun readImage(project: String, thread: String?, target: String) =
        command("readImage") {
            put("project", project)
            put("thread", thread.json())
            put("target", target)
        }
    fun listCommands(project: String, provider: String) =
        command("listCommands") {
            put("project", project)
            put("provider", provider)
        }
    /** The folders in `path` (`""`: home) on the machine named `machine` (`""`: the host itself). */
    fun listFolders(request: String, machine: String, path: String) =
        command("listFolders") {
            put("request", request)
            put("machine", machine)
            put("path", path)
        }
    fun stopJob(thread: String, job: String) =
        command("stopJob") {
            put("thread", thread)
            put("job", job)
        }
    fun watchJob(thread: String, job: String, watch: Boolean) =
        command("watchJob") {
            put("thread", thread)
            put("job", job)
            put("watch", watch)
        }

    /** The model, its options and the permission mode `thread` takes from its next message on. */
    fun setThreadOptions(thread: String, model: ModelChoice, permissionMode: PermissionMode) =
        command("setThreadOptions", thread) {
            put("model", modelJson(model))
            put("permissionMode", permissionMode)
        }
    fun stop(thread: String) = command("stop", thread)
    fun answerQuestion(thread: String, item: String, answers: Map<String, List<String>>) =
        command("answerQuestion", thread) {
            put("item", item)
            putJsonObject("answers") {
                for ((question, chosen) in answers) put(question, JsonArray(chosen.map { JsonPrimitive(it) }))
            }
        }
    fun answerApproval(thread: String, item: String, allow: Boolean) =
        command("answerApproval", thread) {
            put("item", item)
            put("allow", allow)
        }
    /** "Review edits" on or off; before a thread's first message, for when that makes it. */
    fun setReviewEdits(thread: String, on: Boolean) = command("setReviewEdits", thread) { put("on", on) }
    /** What the edit `item`, under review, would make of its file as it is now: `Event.Proposal`. */
    fun readProposal(thread: String, item: String) = command("readProposal", thread) { put("item", item) }
    private fun answerEdit(thread: String, item: String, kind: String, body: JsonObjectBuilder.() -> Unit = {}) =
        command("answerEdit", thread) {
            put("item", item)
            putJsonObject("answer") {
                put("kind", kind)
                body()
            }
        }
    fun acceptEdit(thread: String, item: String) = answerEdit(thread, item, "accept")
    /** It lands, and so do those after it, until the agent is done or the next message. */
    fun acceptRest(thread: String, item: String) = answerEdit(thread, item, "acceptRest")
    /** The whole file as the user made it, and as it was when they began. */
    fun landEdit(thread: String, item: String, text: String, before: String) = answerEdit(thread, item, "text") {
        put("text", text)
        put("before", before)
    }
    fun rejectEdit(thread: String, item: String, why: String) = answerEdit(thread, item, "reject") { put("why", why) }
    fun giveSecret(thread: String, ask: String, value: String) =
        command("giveSecret", thread) {
            put("ask", ask)
            put("value", value)
        }
    fun refuseSecret(thread: String, ask: String) = command("refuseSecret", thread) { put("ask", ask) }
    fun settle(thread: String) = command("settle", thread)
    fun unsettle(thread: String) = command("unsettle", thread)
    fun sendQueuedNow(thread: String, queued: String) = command("sendQueuedNow", thread) { put("queued", queued) }
    fun removeQueued(thread: String, queued: String) = command("removeQueued", thread) { put("queued", queued) }
}

/** A kwire2 conversation to go on with: its token, how much of the host's stream came, and which try at it this is. */
data class Resume(val session: String, val have: Long, val turn: Long)

/** The connection's own messages: a JSON object with exactly one key. */
sealed interface Message {
    /**
     * `codec`: what both speak after it (`kwire2`, `kwire1`); null: JSON. `allows`: null from a
     * Kapelle before the switches. `session`: names the kwire2 conversation; `resumed`: it is the
     * one asked for, of which the host has that many bytes.
     */
    data class Welcome(
        val name: String,
        val kapelle: String,
        val key: String,
        val codec: String? = null,
        val allows: Allows? = null,
        val session: String? = null,
        val resumed: Long? = null,
    ) : Message
    data class Refused(val reason: String) : Message
    data class EventMessage(val event: Event) : Message
    data class Ping(val n: Long) : Message
    data class Pong(val n: Long) : Message
    /** A key this app doesn't know, ignored as the spec says. */
    data class Unknown(val key: String) : Message

    companion object {
        fun parse(text: String): Message = from(wireJson.parseToJsonElement(text))

        fun from(element: JsonElement): Message {
            val obj = element as? JsonObject ?: throw IllegalArgumentException("A message that isn't an object.")
            val (key, body) = obj.entries.singleOrNull() ?: throw IllegalArgumentException("A message with ${obj.size} keys.")
            return when (key) {
                "welcome" -> body.jsonObject.let {
                    Welcome(
                        it.string("name"),
                        it.string("kapelle"),
                        it.string("key"),
                        (it["codec"] as? JsonPrimitive)?.takeIf { c -> c.isString }?.content,
                        (it["allows"] as? JsonObject)?.let { a -> wireJson.decodeFromJsonElement(Allows.serializer(), a) },
                        (it["session"] as? JsonPrimitive)?.takeIf { s -> s.isString }?.content,
                        (it["resumed"] as? JsonPrimitive)?.longOrNull,
                    )
                }
                "refused" -> Refused(body.jsonObject.string("reason"))
                "event" -> EventMessage(wireJson.decodeFromJsonElement(Event.serializer(), body))
                "ping" -> Ping(body.jsonPrimitive.longOrNull ?: 0)
                "pong" -> Pong(body.jsonPrimitive.longOrNull ?: 0)
                else -> Unknown(key)
            }
        }

        private fun JsonObject.string(key: String) = (this[key] as? JsonPrimitive)?.content ?: ""

        /**
         * The hello, asking for `codecs` after the welcome: kwire, where the host speaks it, and in
         * kwire2 only what the app shows of a thread (`lean`). `resume`: the conversation to go on
         * with; `asking`: only for the welcome.
         */
        fun hello(
            name: String,
            client: String,
            pair: String?,
            codecs: List<String> = listOf(Kwire.NAME2, Kwire.NAME),
            resume: Resume? = null,
            asking: Boolean = false,
        ): JsonObject =
            buildJsonObject {
                putJsonObject("hello") {
                    put("protocol", 1)
                    put("name", name)
                    put("client", client)
                    put("pair", pair?.let { JsonPrimitive(it) } ?: JsonNull)
                    if (codecs.isNotEmpty()) put("codecs", JsonArray(codecs.map(::JsonPrimitive)))
                    if (Kwire.NAME2 in codecs) put("lean", true)
                    if (asking) put("asking", true)
                    resume?.let {
                        putJsonObject("resume") {
                            put("session", it.session)
                            put("have", it.have)
                            put("turn", it.turn)
                        }
                    }
                }
            }

        fun command(command: JsonObject): JsonObject = buildJsonObject { put("command", command) }
        fun ping(n: Long): JsonObject = buildJsonObject { put("ping", n) }
        fun pong(n: Long): JsonObject = buildJsonObject { put("pong", n) }
    }
}
