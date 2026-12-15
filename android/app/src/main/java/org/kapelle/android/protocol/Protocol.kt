package org.kapelle.android.protocol

import kotlinx.serialization.DeserializationStrategy
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonContentPolymorphicSerializer
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.longOrNull
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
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
    val machine: String = "",
    val title: String,
    val path: String = "",
    val createdAt: Long = 0,
    val lastUsedAt: Long = 0,
    val color: Int? = null,
    val scratch: Boolean = false,
    val profile: String? = null,
)

@Serializable
data class TaskLink(val parent: String, val title: String = "")

/** A thread as the sidebar has it: `Thread`'s fields beside the view's. */
@Serializable
data class ThreadView(
    val id: String,
    val project: String,
    val title: String,
    val provider: String = "",
    val model: ModelChoice,
    val permissionMode: PermissionMode,
    val createdAt: Long = 0,
    val lastActivityAt: Long = 0,
    val settledAt: Long? = null,
    val unsettledAt: Long? = null,
    val task: TaskLink? = null,
    /** `working`, `active` or `settled`. */
    val state: String,
    val needsUser: Boolean = false,
    val failed: Boolean = false,
    val turnRunning: Boolean = false,
    val jobsRunning: Int = 0,
)

@Serializable
data class Profile(val id: String, val name: String)

@Serializable
data class SettingsView(
    val titleModel: ModelChoice? = null,
    val defaultModel: ModelChoice,
    val defaultPermissionMode: PermissionMode,
    val profiles: List<Profile> = emptyList(),
)

/** Something to pick for a model, such as its effort (`effort`, with `low`…`max`). */
@Serializable
data class ModelOption(val id: String, val name: String = "", val values: List<String> = emptyList(), val default: String? = null)

@Serializable
data class ModelInfo(val id: String, val name: String, val description: String = "", val options: List<ModelOption> = emptyList())

@Serializable
data class ProviderInfo(
    val id: String,
    val name: String,
    val available: Boolean = true,
    /** Why it isn't available. */
    val problem: String = "",
    val models: List<ModelInfo> = emptyList(),
    val permissionModes: List<PermissionMode> = emptyList(),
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
    ) : ItemBody
    @Serializable data class QuestionBody(
        val request: String = "",
        val questions: List<Question> = emptyList(),
        /** pending, answered, cancelled. */
        val state: String = "pending",
        val answers: Map<String, List<String>> = emptyMap(),
    ) : ItemBody
    @Serializable data class Approval(
        val request: String = "",
        val tool: String = "",
        val summary: String = "",
        /** pending, allowed, denied, cancelled. */
        val state: String = "pending",
    ) : ItemBody
    @Serializable data class Error(val message: String) : ItemBody
    @Serializable data class Notice(val text: String, val working: Boolean = false) : ItemBody
    @Serializable data object TurnStart : ItemBody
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
    val createdAt: Long = 0,
    val updatedAt: Long = 0,
    val body: ItemBody,
)

@Serializable
data class QueuedMessage(val id: String, val thread: String, val text: String, val held: Boolean = false, val createdAt: Long = 0, val note: String? = null)

@Serializable
data class SecretAsk(val id: String, val label: String, val reason: String = "", val placeholder: String? = null)

@Serializable
data class BackgroundTask(val id: String, val kind: String = "", val agent: String = "", val description: String = "", val item: String? = null, val state: String = "")

@Serializable(with = EventSerializer::class)
sealed interface Event {
    @Serializable data class Sidebar(val projects: List<Project>, val threads: List<ThreadView>, val scratch: String? = null, val here: String? = null) : Event
    @Serializable data class ThreadOpened(val thread: String, val items: List<Item>, val queue: List<QueuedMessage> = emptyList()) : Event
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
    @Serializable data class Background(val thread: String, val tasks: List<BackgroundTask>) : Event
    /** `kind`: waiting, finished or failed. */
    @Serializable data class Notify(val thread: String, val kind: String, val title: String, val body: String) : Event
    @Serializable data class Secrets(val thread: String, val asks: List<SecretAsk>) : Event
    /** One the app doesn't use: machines, usage, files, T3 import, … */
    @Serializable data class Other(val type: String = "") : Event
}

object EventSerializer : JsonContentPolymorphicSerializer<Event>(Event::class) {
    override fun selectDeserializer(element: JsonElement): DeserializationStrategy<Event> =
        when (element.jsonObject["type"]?.jsonPrimitive?.content) {
            "sidebar" -> Event.Sidebar.serializer()
            "threadOpened" -> Event.ThreadOpened.serializer()
            "itemAdded" -> Event.ItemAdded.serializer()
            "itemChanged" -> Event.ItemChanged.serializer()
            "textAppended" -> Event.TextAppended.serializer()
            "queueChanged" -> Event.QueueChanged.serializer()
            "providers" -> Event.Providers.serializer()
            "settings" -> Event.Settings.serializer()
            "sendFailed" -> Event.SendFailed.serializer()
            "problem" -> Event.Problem.serializer()
            "background" -> Event.Background.serializer()
            "notify" -> Event.Notify.serializer()
            "secrets" -> Event.Secrets.serializer()
            else -> Event.Other.serializer()
        }
}

/** The commands the app sends, as Kapelle reads them. */
object Commands {
    private fun command(type: String, body: kotlinx.serialization.json.JsonObjectBuilder.() -> Unit = {}) =
        buildJsonObject {
            put("type", type)
            body()
        }

    private fun modelJson(model: ModelChoice) = wireJson.encodeToJsonElement(ModelChoice.serializer(), model)

    fun openThread(thread: String) = command("openThread") { put("thread", thread) }
    fun closeThread() = command("closeThread")
    fun send(
        thread: String,
        project: String,
        text: String,
        model: ModelChoice,
        permissionMode: PermissionMode,
        images: List<PastedImage> = emptyList(),
        files: List<AttachedFile> = emptyList(),
    ) =
        command("send") {
            put("thread", thread)
            put("project", project)
            put("text", text)
            put("images", wireJson.encodeToJsonElement(kotlinx.serialization.builtins.ListSerializer(PastedImage.serializer()), images))
            put("files", wireJson.encodeToJsonElement(kotlinx.serialization.builtins.ListSerializer(AttachedFile.serializer()), files))
            put("model", modelJson(model))
            put("permissionMode", permissionMode)
            put("profile", JsonNull)
        }

    /** The model, its options and the permission mode `thread` takes from its next message on. */
    fun setThreadOptions(thread: String, model: ModelChoice, permissionMode: PermissionMode) =
        command("setThreadOptions") {
            put("thread", thread)
            put("model", modelJson(model))
            put("permissionMode", permissionMode)
        }
    fun stop(thread: String) = command("stop") { put("thread", thread) }
    fun answerQuestion(thread: String, item: String, answers: Map<String, List<String>>) =
        command("answerQuestion") {
            put("thread", thread)
            put("item", item)
            putJsonObject("answers") {
                for ((question, chosen) in answers) put(question, JsonArray(chosen.map { JsonPrimitive(it) }))
            }
        }
    fun answerApproval(thread: String, item: String, allow: Boolean) =
        command("answerApproval") {
            put("thread", thread)
            put("item", item)
            put("allow", allow)
        }
    fun giveSecret(thread: String, ask: String, value: String) =
        command("giveSecret") {
            put("thread", thread)
            put("ask", ask)
            put("value", value)
        }
    fun refuseSecret(thread: String, ask: String) =
        command("refuseSecret") {
            put("thread", thread)
            put("ask", ask)
        }
    fun settle(thread: String) = command("settle") { put("thread", thread) }
    fun unsettle(thread: String) = command("unsettle") { put("thread", thread) }
    fun sendQueuedNow(thread: String, queued: String) =
        command("sendQueuedNow") {
            put("thread", thread)
            put("queued", queued)
        }
    fun removeQueued(thread: String, queued: String) =
        command("removeQueued") {
            put("thread", thread)
            put("queued", queued)
        }
}

/** The connection's own messages: a JSON object with exactly one key. */
sealed interface Message {
    data class Welcome(val name: String, val kapelle: String, val key: String) : Message
    data class Refused(val reason: String) : Message
    data class EventMessage(val event: Event) : Message
    data class Ping(val n: Long) : Message
    data class Pong(val n: Long) : Message
    /** A key this app doesn't know, ignored as the spec says. */
    data class Unknown(val key: String) : Message

    companion object {
        fun parse(text: String): Message {
            val obj = wireJson.parseToJsonElement(text) as? JsonObject ?: throw IllegalArgumentException("A message that isn't an object.")
            val (key, body) = obj.entries.singleOrNull() ?: throw IllegalArgumentException("A message with ${obj.size} keys.")
            return when (key) {
                "welcome" -> body.jsonObject.let {
                    Welcome(it.string("name"), it.string("kapelle"), it.string("key"))
                }
                "refused" -> Refused(body.jsonObject.string("reason"))
                "event" -> EventMessage(wireJson.decodeFromJsonElement(Event.serializer(), body))
                "ping" -> Ping(body.jsonPrimitive.longOrNull ?: 0)
                "pong" -> Pong(body.jsonPrimitive.longOrNull ?: 0)
                else -> Unknown(key)
            }
        }

        private fun JsonObject.string(key: String) = (this[key] as? JsonPrimitive)?.content ?: ""

        fun hello(name: String, client: String, pair: String?): String =
            buildJsonObject {
                putJsonObject("hello") {
                    put("protocol", 1)
                    put("name", name)
                    put("client", client)
                    put("pair", pair?.let { JsonPrimitive(it) } ?: JsonNull)
                }
            }.toString()

        fun command(command: JsonObject): String = buildJsonObject { put("command", command) }.toString()
        fun ping(n: Long): String = buildJsonObject { put("ping", n) }.toString()
        fun pong(n: Long): String = buildJsonObject { put("pong", n) }.toString()
    }
}
