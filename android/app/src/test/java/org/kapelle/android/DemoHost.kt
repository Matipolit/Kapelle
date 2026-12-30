package org.kapelle.android

import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.kapelle.android.noise.HandshakeState
import org.kapelle.android.noise.KeyPair
import org.kapelle.android.noise.toHex
import org.kapelle.android.protocol.wireJson
import org.kapelle.android.transport.SecureStream
import org.kapelle.android.transport.readFrame
import org.kapelle.android.transport.writeFrame
import java.io.File
import java.net.ServerSocket
import java.net.Socket
import java.security.SecureRandom
import java.util.UUID
import kotlin.concurrent.thread

/**
 * A pretend host for trying the app by hand (on a phone or an emulator)
 * without a Kapelle: projects, threads with every kind of item, an agent
 * that streams a reply, questions, approvals, a secret ask, notifications.
 * Speaks the real protocol with this app's own Noise responder.
 *
 * Any two have the same ids for their projects and threads, so that what
 * mixes two computers up shows. `other`: its titles are others, and
 * `allows` says what it lets a phone do (null: it doesn't say).
 */
class DemoComputer(val name: String, private val address: String, private val other: Boolean = false, private val allows: String? = null) {
    private val static = KeyPair.generate()
    private val secret = ByteArray(16).also { SecureRandom().nextBytes(it) }.toHex()
    private val devices = mutableSetOf<String>()

    private val garden = "6f1c0f3e-0000-4000-8000-0000000000a1"
    private val kapelle = "6f1c0f3e-0000-4000-8000-0000000000a2"
    private val scratch = "6f1c0f3e-0000-4000-8000-0000000000a3"
    private val now = System.currentTimeMillis()

    private data class T(val id: String, val project: String, var title: String, var state: String, var needsUser: Boolean = false, var turnRunning: Boolean = false, var at: Long, var settled: Long? = null, var profile: String? = null, val task: String? = null, var review: Boolean = false)

    private data class P(val id: String, var title: String, val path: String, var color: Int?, val at: Long, val scratch: Boolean = false, var profile: String? = null, val machine: String = "m")

    private val projects = mutableListOf(
        P(kapelle, if (other) "simulator" else "kapelle", "/home/u/kapelle", if (other) 1 else 5, now - 1000),
        P(garden, if (other) "gta 6" else "garden", "/home/u/garden", if (other) 6 else 3, now - 5000, profile = "personal"),
        P(scratch, "Chats", "/d/scratch", null, 1, scratch = true),
    )
    /** By thread: its jobs on the machine, `id` to label and command. */
    private val jobs = mutableMapOf<String, MutableList<Triple<String, String, String>>>()

    private val threads = mutableListOf(
        T("6f1c0f3e-0000-4000-8000-0000000000b1", kapelle, "Android client: the thread view", "working", needsUser = true, at = now - 60_000),
        T("6f1c0f3e-0000-4000-8000-0000000000b2", garden, "Plan the raised beds", "working", turnRunning = true, at = now - 30_000),
        T("6f1c0f3e-0000-4000-8000-0000000000b3", kapelle, "Fix the usage meter's rounding", "active", at = now - 3_600_000),
        T("6f1c0f3e-0000-4000-8000-0000000000b4", kapelle, "Why does the sidebar flicker on resize?", "active", at = now - 7_200_000),
        T("6f1c0f3e-0000-4000-8000-0000000000b5", garden, "Watering schedule", "active", at = now - 86_400_000),
        T("6f1c0f3e-0000-4000-8000-0000000000b6", kapelle, "Version 0.7.12", "settled", at = now - 5 * 86_400_000, settled = now - 4 * 86_400_000),
        T("6f1c0f3e-0000-4000-8000-0000000000b7", scratch, "What's a good name for a cat?", "active", at = now - 600_000),
        T("6f1c0f3e-0000-4000-8000-0000000000b8", scratch, "Recipes for the weekend", "active", at = now - 900_000, profile = "personal"),
        // One the first thread's agent handed to Codex, waiting for the user.
        T(TASK, kapelle, "Check the icons on a phone", "working", needsUser = true, at = now - 20_000, task = "6f1c0f3e-0000-4000-8000-0000000000b1"),
        T("6f1c0f3e-0000-4000-8000-0000000000ba", kapelle, "A tool call of each kind", "active", at = now - 7_300_000),
        T("6f1c0f3e-0000-4000-8000-0000000000bb", kapelle, "Large replies", "active", at = now - 7_400_000),
    )

    init {
        if (other) for ((at, title) in listOf(0 to "Track fusion rewrite", 2 to "Drones drift at the map's edge", 3 to "Fix the usage meter's rounding", 6 to "Which GPU is it?")) threads[at].title = title
    }

    /** Held messages: their thread, id and text. */
    private val queue = mutableListOf(Triple("6f1c0f3e-0000-4000-8000-0000000000b3", "q1", "Then round the weekly limit down too."))

    /** Items by thread. */
    private val items = mutableMapOf<String, MutableList<JsonObject>>()
    private val clients = mutableListOf<Client>()
    /** Every command that came. */
    val commands = java.util.concurrent.LinkedBlockingQueue<JsonObject>()
    /** How many times a phone was let in. */
    val welcomed = java.util.concurrent.atomic.AtomicInteger()

    private inner class Client(val stream: SecureStream) {
        var open: String? = null
        fun send(json: String) = synchronized(this) { stream.send(json.toByteArray()) }
        fun event(json: String) = send("""{"event":$json}""")
    }

    private fun item(thread: String, body: String, id: String = UUID.randomUUID().toString(), parent: String? = null) =
        wireJson.parseToJsonElement("""{"id":"$id","thread":"$thread","parent":${parent?.let { "\"$it\"" } ?: "null"},"createdAt":$now,"updatedAt":$now,"body":$body}""").jsonObject

    private fun str(text: String) = JsonPrimitive(text).toString()

    init {
        val a = threads[0].id
        val sub = UUID.randomUUID().toString()
        items[a] = mutableListOf(
            item(a, """{"kind":"userMessage","text":${str("Show the thread's rows on the phone: messages, tools, questions.\n\n![Pasted image](</d/pasted/sketch.png>)\n[notes.txt](</d/attached/$a/notes.txt> \"1.2 KB\")")}}"""),
            item(a, """{"kind":"reasoning","text":${str("The desktop's ChatView has the kinds; the phone needs a row for each, one line for tools.")},"streaming":false}"""),
            item(a, """{"kind":"toolCall","tool":"fileRead","title":"Read crates/core/src/view.rs","input":"crates/core/src/view.rs","output":${str((1..60).joinToString("\n") { "$it  // line $it of view.rs" })},"status":"done","added":null,"removed":null}"""),
            item(a, """{"kind":"toolCall","tool":"subagent","title":"Explore: find the item kinds","input":"Find every ItemBody kind and where the window draws it.","output":"Ten kinds, drawn in qml/rows.","status":"done","added":null,"removed":null}""", id = sub),
            item(a, """{"kind":"toolCall","tool":"search","title":"Grep ItemBody::","input":"ItemBody::","output":"model.rs:331\nview.rs:779","status":"done","added":null,"removed":null}""", parent = sub),
            item(a, """{"kind":"toolCall","tool":"command","title":"cargo test -p kapelle-core view::","input":"cargo test -p kapelle-core view::","output":"running 41 tests\ntest result: ok. 41 passed","status":"done","added":null,"removed":null}"""),
            item(a, """{"kind":"toolCall","tool":"fileChange","title":"Edit android/app/src/main/java/org/kapelle/android/ui/Rows.kt","input":${str(EDIT)},"output":"","status":"done","added":3,"removed":1}"""),
            item(a, """{"kind":"toolCall","tool":"command","title":"./gradlew assembleDebug","input":"./gradlew assembleDebug","output":"","status":"failed","added":null,"removed":null}"""),
            item(a, """{"kind":"assistantMessage","text":${str(FILES)},"streaming":false}"""),
            item(a, """{"kind":"assistantMessage","text":${str(MARKDOWN)},"streaming":false}"""),
            item(a, """{"kind":"toolCall","tool":"subagent","title":"Check the icons on a phone","input":${str("""{"task":"Check the icons"}""")},"output":"","status":"done","added":null,"removed":null}""", id = TASK_CALL),
            item(a, """{"kind":"toolCall","tool":"fileChange","title":"src/find.rs","input":${str(EDIT)},"output":"","status":"running","added":null,"removed":null}""", id = EDIT_CALL),
            item(a, """{"kind":"approval","request":"r3","tool":"Edit","summary":"{}","state":"pending","edit":{"call":"$EDIT_CALL","path":"src/find.rs","diff":${str(FOUND_DIFF)},"added":1,"removed":1,"editable":true,"changed":false}}""", id = EDIT_ASK),
            item(a, """{"kind":"approval","request":"r1","tool":"Bash","summary":"rm -rf android/app/build","state":"pending"}"""),
            item(a, """{"kind":"question","request":"r2","questions":[{"question":"Which theme should the app follow?","header":"Theme","options":[{"label":"The system's","description":"Light or dark as the phone is"},{"label":"Always dark","description":""}],"multiSelect":false}],"state":"pending","answers":{}}"""),
        )
        items[TASK] = mutableListOf(
            item(TASK, """{"kind":"userMessage","text":"Check the icons on a phone."}"""),
            item(TASK, """{"kind":"approval","request":"r7","tool":"Bash","summary":"adb shell screencap","state":"pending"}"""),
        )
        // A tool call of each kind, as the agents' are stored.
        val each = threads[threads.size - 2].id
        fun call(tool: String, title: String, input: String, output: String) =
            item(each, """{"kind":"toolCall","tool":"$tool","title":${str(title)},"input":${str(input)},"output":${str(output)},"status":"done","added":null,"removed":null}""")
        items[each] = mutableListOf(
            item(each, """{"kind":"userMessage","text":"Show me a tool call of each kind."}"""),
            call("command", "cargo test -p kapelle --no-run 2>&1 | grep -E '^(warning|error)' ; S=/tmp/scratch",
                """{"command":"cargo test -p kapelle --no-run 2>&1 | grep -E '^(warning|error)' ; S=/tmp/scratch\n(cargo test -p kapelle > ${'$'}S/unit.log 2>&1; echo \"unit exit ${'$'}?\" >> ${'$'}S/unit.log) &\nwait\nfor f in unit integ; do echo \"== ${'$'}f\"; done # both","description":"Build the tests, then run both kinds side by side","timeout":600000,"run_in_background":true}""",
                "== unit\ntest result: ok. 109 passed; 0 failed\nunit exit 0"),
            call("fileRead", "/home/me/kapelle/crates/core/src/window/chat.rs", """{"file_path":"/home/me/kapelle/crates/core/src/window/chat.rs","offset":1085,"limit":60}""", (1085..1088).joinToString("\n") { "$it\t    // line $it" }),
            call("search", "pub fn of_input", """{"pattern":"pub fn of_input","path":"crates/text/src","glob":"*.rs","-A":1,"output_mode":"content"}""", "crates/text/src/change.rs:45:pub fn of_input(input: &str) -> Option<Change> {"),
            call("fileChange", "File ../../kapelle/crates/app/src/zwin/chat.rs", """{"Path":"/home/me/kapelle/crates/app/src/zwin/chat.rs","Edits":[{"Target":"rich(vec![span(title.to_uppercase())]).mono()","Replacement":"rich(vec![span(title)])"},{"Target":"let gap = 4.0;\nlet inset = 8.0;","Replacement":"let gap = space::XS;\nlet inset = 8.0;"}]}""", "{}"),
            call("web", "raised bed spacing", """{"query":"raised bed spacing"}""",
                "Web search results for query: \"raised bed spacing\"\n\nLinks: [{\"title\":\"How far apart should raised beds be?\",\"url\":\"https://www.example.com/raised-beds\"},{\"title\":\"Garden paths: a guide to widths, materials and what a wheelbarrow needs\",\"url\":\"https://gardens.example.org/paths\"},{\"title\":\"Not a page\",\"url\":\"file:///etc/hosts\"}]\n\nMost guides say 45 to 60 cm."),
            call("other", "mcp__atlassian__getJiraIssue", """{"issueIdOrKey":"APP-214","fields":["summary","status","assignee"]}""",
                """{"data":{"key":"APP-214","id":"42150","fields":{"summary":"Pause and scrub a replay in the viewer","status":{"name":"To do"},"assignee":null,"description":"The viewer plays a recording from the start only.\n\nIt should pause."},"links":[{"type":"blocks","key":"APP-220"},{"type":"relates to","key":"APP-198"}]}}"""),
            call("other", "update_steps", """{"steps":[{"status":"done","title":"Read the rows' code"},{"status":"in_progress","title":"Draw the parts"},{"status":"pending","title":"Run the tests"}],"toolSummary":"Say how far it is"}""", "OK"),
            call("other", "Run mcp_kapelle_be5802e6_Bash", """{"command":"ls crates","toolSummary":"List the crates"}""", "android\napp\ncore\nrelay\ntext"),
        )
        // As large as the core keeps them: one line, one long value, many values, a diff of one line.
        val large = threads.last().id
        fun largeCall(tool: String, title: String, input: String, output: String) =
            item(large, """{"kind":"toolCall","tool":"$tool","title":${str(title)},"input":${str(input)},"output":${str(output)},"status":"done","added":null,"removed":null}""")
        val line = (1..40_000).joinToString(",") { "x$it" }.take(256_000)
        items[large] = mutableListOf(
            item(large, """{"kind":"userMessage","text":"Show me large replies."}"""),
            largeCall("command", "one line", """{"command":"cat data.min.json"}""", line),
            largeCall("other", "one value", "{}", """{"data":{"key":"A-1","content":"$line"}}"""),
            largeCall("other", "many values", "{}", (1..5000).joinToString(",", "[", "]") { """{"id":$it,"name":"n$it"}""" }),
            largeCall("command", "many lines", "yes", "y\n".repeat(128_000)),
            largeCall("fileChange", "/a/min.js", """{"file_path":"/a/min.js","old_string":"$line","new_string":"y"}""", ""),
        )
        val b = threads[1].id
        items[b] = mutableListOf(
            item(b, """{"kind":"userMessage","text":"Plan three raised beds for a 4×6 m plot."}"""),
            item(b, """{"kind":"toolCall","tool":"web","title":"Search: raised bed spacing","input":"raised bed spacing","output":"","status":"running","added":null,"removed":null}"""),
            item(b, """{"kind":"assistantMessage","text":"Three beds of **1.2 × 3 m**, with paths of","streaming":true}"""),
        )
        jobs[b] = mutableListOf(Triple("6f1c0f3e-0000-4000-8000-0000000000c1", "Train the yield model", "python train.py --epochs 40"))
        // A long thread, to see it come a part at a time.
        val long = threads[5].id
        items[long] = (1..200).flatMap { n ->
            listOf(
                item(long, """{"kind":"userMessage","text":"Step $n of the release."}"""),
                item(long, """{"kind":"toolCall","tool":"command","title":"cargo test (step $n)","input":"cargo test","output":"test result: ok","status":"done","added":null,"removed":null}"""),
                item(long, """{"kind":"assistantMessage","text":"Step **$n** is done.","streaming":false}"""),
            )
        }.toMutableList()
    }

    /** As Kapelle's `page`: the `rows` rows before the row of `before` (null: the end), each with what is under it. */
    private fun page(list: List<JsonObject>, before: String?, rows: Int): Pair<List<JsonObject>, Boolean> {
        val byId = list.associateBy { it["id"]!!.jsonPrimitive.content }
        fun parent(item: JsonObject) = (item["parent"] as? JsonPrimitive)?.takeIf { it.isString }?.content?.takeIf { it in byId }
        fun row(item: JsonObject): String {
            var top = item
            repeat(list.size) { top = parent(top)?.let { byId[it] } ?: return top["id"]!!.jsonPrimitive.content }
            return top["id"]!!.jsonPrimitive.content
        }
        val tops = list.filter { parent(it) == null }.map { it["id"]!!.jsonPrimitive.content }
        val end = if (before == null) tops.size else tops.indexOf(byId[before]?.let(::row)).takeIf { it >= 0 } ?: return emptyList<JsonObject>() to false
        val start = maxOf(0, end - maxOf(1, rows))
        val chosen = tops.subList(start, end).toSet()
        return list.filter { row(it) in chosen } to (start > 0)
    }

    private fun sidebar(): String {
        val projects = projects.joinToString(",", "[", "]") { p ->
            """{"id":"${p.id}","machine":"${p.machine}","title":${str(p.title)},"path":${str(p.path)},"createdAt":1,"lastUsedAt":${p.at},"color":${p.color ?: "null"},"scratch":${p.scratch},"profile":${p.profile?.let { "\"$it\"" } ?: "null"}}"""
        }
        val views = threads.joinToString(",") { t ->
            val pcJobs = jobs[t.id].orEmpty().joinToString(",", "[", "]") { (id, label, command) -> """{"id":"$id","label":${str(label)},"command":${str(command)},"startedAt":$now,"ended":false}""" }
            """{"id":"${t.id}","project":"${t.project}","title":${str(t.title)},"titleSource":"firstLine","provider":"claude","session":null,
              "model":{"provider":"claude","model":"opus","options":{"effort":"high"}},"permissionMode":"acceptEdits","createdAt":${t.at},
              "lastActivityAt":${t.at},"settledAt":${t.settled ?: "null"},"unsettledAt":null,"state":"${t.state}","needsUser":${t.needsUser},
              "failed":false,"turnRunning":${t.turnRunning},"jobsRunning":${jobs[t.id].orEmpty().size},"profile":${t.profile?.let { "\"$it\"" } ?: "null"},"pcJobs":$pcJobs,
              "context":{"used":${if (t.needsUser) 152_000 else 62_000},"window":200000},"reviewEdits":${t.review},"task":${t.task?.let { """{"parent":"$it","title":"task","item":"$TASK_CALL","ended":null,"told":false}""" } ?: "null"}}"""
        }
        return """{"type":"sidebar","projects":$projects,"threads":[$views],"scratch":"$scratch","here":"m"}"""
    }

    private fun everyone(json: String) = synchronized(clients) { clients.toList() }.forEach { runCatching { it.event(json) } }
    private fun viewers(thread: String, json: String) = synchronized(clients) { clients.filter { it.open == thread } }.forEach { runCatching { it.event(json) } }

    private fun serve(socket: Socket) {
        val input = socket.getInputStream()
        val output = socket.getOutputStream()
        val hs = HandshakeState(false, static, "kapelle-remote-1".toByteArray())
        hs.readMessage(input.readFrame())
        output.writeFrame(hs.writeMessage(ByteArray(0)))
        hs.readMessage(input.readFrame())
        val stream = SecureStream(input, output, hs.finish())
        val device = hs.remoteStatic!!.toHex()
        val hello = wireJson.parseToJsonElement(String(stream.receive())).jsonObject["hello"]!!.jsonObject
        val pair = (hello["pair"] as? JsonPrimitive)?.takeIf { it.isString }?.content
        println("$name: hello from ${hello["name"]} (${device.take(8)}), pair=${pair != null}")
        if (device !in devices) {
            if (pair != secret) {
                stream.send("""{"refused":{"reason":"This device isn't paired with $name."}}""".toByteArray())
                socket.close()
                return
            }
            devices += device
        }
        welcomed.incrementAndGet()
        val client = Client(stream)
        client.send("""{"welcome":{"protocol":1,"name":${str(name)},"kapelle":"0.10.4-demo","key":"$key"${allows?.let { ",\"allows\":$it" } ?: ""}}}""")
        client.event("""{"type":"providers","providers":[{"id":"claude","name":"Claude","account":"","available":true,"problem":"","models":[{"id":"opus","name":"Opus","description":"","options":[]}],"permissionModes":["fullAccess","acceptEdits","ask"],"reviewsEdits":true}]}""")
        client.event("""{"type":"settings","settings":{"titleModel":null,"defaultModel":{"provider":"claude","model":"opus","options":{"effort":"high"}},"defaultPermissionMode":"acceptEdits",
            "profiles":[{"id":"work","name":"Work","activity":null},{"id":"personal","name":"Personal","activity":null}]}}""")
        client.event("""{"type":"machines","machines":[{"name":"Lab","id":"m2","connected":true,"since":1,"reason":null,"jobsRunning":1}]}""")
        val inSeconds = System.currentTimeMillis() / 1000
        client.event("""{"type":"usage","usage":{"limits":[{"kind":"session","label":"Session","percent":42,"resetsAt":${inSeconds + 2 * 3600 + 600}},
            {"kind":"weekly_all","label":"Weekly","percent":91,"resetsAt":${inSeconds + 3 * 86400}}],
            "codex":[{"kind":"codex","label":"Codex · 5-hour","percent":12,"resetsAt":${inSeconds + 4000}}],"antigravity":[],"fetchedAt":$inSeconds,"error":null}}""")
        client.event(sidebar())
        synchronized(clients) { clients += client }
        try {
            while (true) {
                val message = wireJson.parseToJsonElement(String(stream.receive())).jsonObject
                message["ping"]?.let { client.send("""{"pong":${it.jsonPrimitive.content}}""") }
                message["command"]?.jsonObject?.let { command(client, it) }
            }
        } catch (e: Exception) {
            println("Client left: ${e.message}")
        } finally {
            synchronized(clients) { clients -= client }
        }
    }

    private fun command(client: Client, c: JsonObject) {
        val type = c["type"]!!.jsonPrimitive.content
        val thread = c["thread"]?.jsonPrimitive?.content
        println("$name: $c")
        commands += c
        when (type) {
            "openThread", "openThreadEnd" -> {
                client.open = thread
                val all = items[thread!!] ?: emptyList()
                val (list, earlier) = c["rows"]?.jsonPrimitive?.content?.toInt()?.let { page(all, null, it) } ?: (all to false)
                client.event("""{"type":"threadOpened","thread":"$thread","items":[${list.joinToString(",")}],"queue":[${queue.filter { it.first == thread }.joinToString(",") { (_, id, text) -> """{"id":"$id","thread":"$thread","text":${str(text)},"held":true,"createdAt":3}""" }}],"earlier":$earlier}""")
                if (thread == threads[0].id && threads.any { it.id == TASK && it.needsUser }) {
                    client.event("""{"type":"background","thread":"$thread","tasks":[{"id":"$TASK","kind":"task","agent":"Codex","description":"Check the icons on a phone","item":"$TASK_CALL","lastTool":"","startedAt":$now,"state":"needs the user"}]}""")
                }
                if (thread == threads[0].id) {
                    client.event("""{"type":"secrets","thread":"$thread","asks":[{"id":"ask1","label":"the sudo password","reason":"To install adb's udev rules.","placeholder":"password"}]}""")
                }
                if (thread == threads[1].id) {
                    client.event("""{"type":"background","thread":"$thread","tasks":[{"id":"t1","kind":"subagent","agent":"Explore","description":"Find the frost dates","item":null,"lastTool":"WebSearch","startedAt":$now,"state":"running"}]}""")
                }
            }
            "closeThread" -> client.open = null
            "readItems" -> {
                val before = (c["before"] as? JsonPrimitive)?.takeIf { it.isString }?.content
                val (list, earlier) = page(items[thread!!] ?: emptyList(), before, c["rows"]!!.jsonPrimitive.content.toInt())
                // As over a slow link, to see the earlier rows coming.
                Thread.sleep(400)
                client.event("""{"type":"itemsRead","thread":"$thread","items":[${list.joinToString(",")}],"earlier":$earlier}""")
            }
            "send" -> thread(isDaemon = true) { reply(thread!!, c["project"]!!.jsonPrimitive.content, c["text"]!!.jsonPrimitive.content) }
            "answerApproval" -> change(thread!!, c["item"]!!.jsonPrimitive.content) { body ->
                buildJsonObject { body.forEach { (k, v) -> put(k, v) }; put("state", if (c["allow"]!!.jsonPrimitive.content == "true") "allowed" else "denied") }
            }
            "answerQuestion" -> change(thread!!, c["item"]!!.jsonPrimitive.content) { body ->
                buildJsonObject { body.forEach { (k, v) -> put(k, v) }; put("state", "answered"); put("answers", c["answers"]!!) }
            }
            "giveSecret", "refuseSecret" -> viewers(thread!!, """{"type":"secrets","thread":"$thread","asks":[]}""")
            "setReviewEdits" -> threads.firstOrNull { it.id == thread }?.let { it.review = c.s("on") == "true"; everyone(sidebar()) }
            "readProposal" -> client.event("""{"type":"proposal","thread":"$thread","item":"${c.s("item")}","stale":false,"body":{"kind":"text","before":${str(FOUND)},"after":${str(FOUND.replace("line_40 = 40", "line_40 = 41"))},"firstLine":39}}""")
            "answerEdit" -> {
                val answer = c["answer"]!!.jsonObject
                change(thread!!, c.s("item")) { body ->
                    buildJsonObject {
                        body.forEach { (k, v) -> put(k, v) }
                        put("state", if (answer.s("kind") == "reject") "denied" else "allowed")
                        if (answer.s("kind") == "text") put("edit", buildJsonObject { body["edit"]!!.jsonObject.forEach { (k, v) -> put(k, v) }; put("changed", true) })
                    }
                }
                change(thread, EDIT_CALL) { body -> buildJsonObject { body.forEach { (k, v) -> put(k, v) }; put("status", if (answer.s("kind") == "reject") "failed" else "done") } }
            }
            "removeQueued" -> {
                queue.removeAll { it.second == c.s("queued") }
                viewers(thread!!, """{"type":"queueChanged","thread":"$thread","queue":[]}""")
            }
            "stop" -> {
                threads.firstOrNull { it.id == thread }?.let { it.state = "active"; it.turnRunning = false; it.needsUser = false }
                add(thread!!, """{"kind":"notice","text":"Stopped."}""")
                everyone(sidebar())
            }
            "listCommands" -> client.event("""{"type":"commands","project":${str(c.s("project"))},"commands":[{"name":"compact","description":"Sum up the conversation so far to make room","argumentHint":"[instructions]"},
                {"name":"clear","description":"Start afresh","argumentHint":""},{"name":"review","description":"Review the changes on this branch","argumentHint":"<branch>"}]}""")
            "listFolders" -> client.event(folders(c.s("request"), c.s("machine"), c.s("path")))
            "addProject" -> {
                val path = c.s("path")
                projects += P(UUID.randomUUID().toString(), path.trimEnd('/').substringAfterLast('/'), path, projects.size % 8, System.currentTimeMillis(), profile = c.opt("profile"), machine = if (c.opt("machine") == null) "m" else "m2")
                everyone(sidebar())
            }
            "renameProject" -> projects.firstOrNull { it.id == c.s("project") }?.let { it.title = c.s("title"); everyone(sidebar()) }
            "setProjectColor" -> projects.firstOrNull { it.id == c.s("project") }?.let { it.color = c.s("color").toInt(); everyone(sidebar()) }
            "moveProject" -> projects.firstOrNull { it.id == c.s("project") }?.let { it.profile = c.s("profile"); everyone(sidebar()) }
            "removeProject" -> {
                projects.removeAll { it.id == c.s("project") }
                threads.removeAll { it.project == c.s("project") }
                everyone(sidebar())
            }
            "renameThread" -> threads.firstOrNull { it.id == thread }?.let { it.title = c.s("title"); everyone(sidebar()) }
            "regenerateTitle" -> threads.firstOrNull { it.id == thread }?.let { it.title = "A title the agent wrote"; everyone(sidebar()) }
            "moveThread" -> threads.firstOrNull { it.id == thread }?.let { it.profile = c.s("profile"); everyone(sidebar()) }
            "deleteThread" -> {
                threads.removeAll { it.id == thread }
                everyone(sidebar())
            }
            "readFile" -> client.event(file(c.s("request"), c.s("target")))
            "readImage" -> thread(isDaemon = true) {
                // As over a slow link, to see what is read stay still as it comes.
                Thread.sleep(1500)
                client.event("""{"type":"imageRead","project":${str(c.s("project"))},"thread":${str(thread!!)},"target":${str(c.s("target"))},"body":${imageBody(c.s("target"))}}""")
            }
            "watchJob" -> if (c.s("watch") == "true") thread(isDaemon = true) {
                val job = c.s("job")
                for (epoch in 1..40) {
                    if (client.open != thread || jobs[thread!!].orEmpty().none { it.first == job }) break
                    client.event("""{"type":"jobOutput","thread":"$thread","job":"$job","text":"epoch $epoch/40  loss ${"%.3f".format(1.0 / epoch)}\n"}""")
                    Thread.sleep(700)
                }
            }
            "stopJob" -> {
                jobs[thread!!]?.removeAll { it.first == c.s("job") }
                add(thread, """{"kind":"jobNote","title":"A job was stopped","text":"Train the yield model was stopped from the phone.","inTurn":false}""")
                everyone(sidebar())
            }
            "settle", "unsettle" -> {
                threads.firstOrNull { it.id == thread }?.let { it.state = if (type == "settle") "settled" else "active"; it.settled = if (type == "settle") now else null }
                everyone(sidebar())
            }
        }
        // A thread waits for the user while a pending request is in it.
        threads.firstOrNull { it.id == thread }?.let { t ->
            val pending = items[t.id].orEmpty().any { (it["body"]!!.jsonObject["state"] as? JsonPrimitive)?.content == "pending" }
            if (t.needsUser && !pending) {
                t.needsUser = false
                t.state = "active"
                everyone(sidebar())
            }
        }
    }

    private fun add(thread: String, body: String): JsonObject {
        val item = item(thread, body)
        items.getOrPut(thread) { mutableListOf() } += item
        viewers(thread, """{"type":"itemAdded","item":$item}""")
        return item
    }

    private fun change(thread: String, id: String, change: (JsonObject) -> JsonObject) {
        val list = items[thread] ?: return
        val at = list.indexOfFirst { it["id"]!!.jsonPrimitive.content == id }
        if (at < 0) return
        val old = list[at]
        val new = buildJsonObject { old.forEach { (k, v) -> put(k, v) }; put("body", change(old["body"]!!.jsonObject)) }
        list[at] = new
        viewers(thread, """{"type":"itemChanged","item":$new}""")
    }

    private fun reply(thread: String, project: String, text: String) {
        val t = threads.firstOrNull { it.id == thread } ?: T(thread, project, text.lineSequence().first().take(60), "working", at = System.currentTimeMillis()).also { threads += it }
        t.state = "working"
        t.turnRunning = true
        t.at = System.currentTimeMillis()
        add(thread, """{"kind":"userMessage","text":${str(text)}}""")
        everyone(sidebar())
        Thread.sleep(600)
        val tool = add(thread, """{"kind":"toolCall","tool":"command","title":"ls","input":"ls","output":"","status":"running","added":null,"removed":null}""")
        Thread.sleep(900)
        change(thread, tool["id"]!!.jsonPrimitive.content) { buildJsonObject { it.forEach { (k, v) -> put(k, v) }; put("status", "done"); put("output", "Cargo.toml\nandroid\ncrates\ndocs") } }
        val answer = if ("code" in text) "```rust\n" + (1..90).joinToString("\n") { "    let line_$it = render($it, \"text $it\"); // of 90" } + "\n```\n" else if ("long" in text) (1..60).joinToString("\n\n") { "Paragraph $it: ${"the agent goes on with what it has to say, ".repeat(1 + it % 4)}" } else "You said: *${text.take(80)}*.\n\nHere is a reply that **streams** in pieces, with `inline code` and a list:\n\n- one\n- two\n\n```kotlin\nfun main() = println(\"hi\")\n```\n"
        val item = add(thread, """{"kind":"assistantMessage","text":"","streaming":true}""")
        val id = item["id"]!!.jsonPrimitive.content
        answer.chunked(12).forEach { piece ->
            Thread.sleep(80)
            viewers(thread, """{"type":"textAppended","thread":"$thread","item":"$id","delta":${str(piece)}}""")
        }
        change(thread, id) { buildJsonObject { put("kind", "assistantMessage"); put("text", answer); put("streaming", false) } }
        if ("approve" in text || "question" in text) {
            if ("approve" in text) add(thread, """{"kind":"approval","request":"r9","tool":"Bash","summary":"git push --force","state":"pending"}""")
            else add(thread, """{"kind":"question","request":"r8","questions":[{"question":"Tea or coffee?","header":"Drink","options":[{"label":"Tea","description":""},{"label":"Coffee","description":""}],"multiSelect":false}],"state":"pending","answers":{}}""")
            t.needsUser = true
            t.turnRunning = false
            everyone(sidebar())
            everyone("""{"type":"notify","thread":"$thread","kind":"waiting","title":${str(t.title)},"body":${str(if ("approve" in text) "Asks to run Bash" else "Tea or coffee?")}}""")
            return
        }
        t.state = "active"
        t.turnRunning = false
        everyone(sidebar())
        everyone("""{"type":"notify","thread":"$thread","kind":"finished","title":${str(t.title)},"body":"Its turn ended."}""")
    }

    private fun JsonObject.s(key: String) = this[key]!!.jsonPrimitive.content
    private fun JsonObject.opt(key: String) = (this[key] as? JsonPrimitive)?.takeIf { it.isString }?.content

    /** This computer's folders for the host itself, made-up ones for Lab. */
    private fun folders(request: String, machine: String, path: String): String {
        if (machine == "Lab") {
            val at = path.ifEmpty { "/home/lab" }
            return """{"type":"folders","request":"$request","machine":"Lab","path":${str(at)},"folders":["experiments","datasets",".cache"],"problem":null}"""
        }
        val home = System.getProperty("user.home")
        val folder = File(if (path.isEmpty() || path == "~") home else path.replaceFirst(Regex("^~/"), "$home/")).canonicalFile
        if (!folder.isDirectory) return """{"type":"folders","request":"$request","machine":"","path":"","folders":[],"problem":${str("$path isn't a folder on the demo host.")}}"""
        val names = folder.listFiles().orEmpty().filter { it.isDirectory }.map { it.name }
            .sortedWith(compareBy<String> { it.startsWith(".") }.thenBy { it.lowercase() })
        return """{"type":"folders","request":"$request","machine":"","path":${str(folder.path)},"folders":${names.joinToString(",", "[", "]") { str(it) }},"problem":null}"""
    }

    private fun file(request: String, target: String): String {
        val path = target.substringBefore(':')
        val line = target.substringAfter(':', "").substringBefore(':').toIntOrNull()
        val body = when {
            path.endsWith(".png") -> imageBody(path)
            path.contains("missing") -> """{"kind":"missing"}"""
            path.endsWith(".md") -> """{"kind":"text","text":${str("# The plan\n\nThree **raised beds**, then a path.\n\n- Bed one: tomatoes\n- Bed two: beans\n")}}"""
            else -> """{"kind":"text","text":${str((1..120).joinToString("\n") { "    let line_$it = $it; // ${path.substringAfterLast('/')}" })}}"""
        }
        return """{"type":"fileOpened","request":"$request","path":${str("/home/u/kapelle/$path")},"display":${str(path)},"line":${line ?: "null"},"markdown":${path.endsWith(".md")},"body":$body}"""
    }

    /** A small picture, made here: a gradient with a circle. */
    private fun imageBody(target: String): String {
        val image = java.awt.image.BufferedImage(320, 200, java.awt.image.BufferedImage.TYPE_INT_RGB)
        val g = image.createGraphics()
        g.paint = java.awt.GradientPaint(0f, 0f, java.awt.Color(40, 90, 160), 320f, 200f, java.awt.Color(230, 140, 60))
        g.fillRect(0, 0, 320, 200)
        g.color = java.awt.Color.WHITE
        g.fillOval(120, 60, 80, 80)
        g.dispose()
        val bytes = java.io.ByteArrayOutputStream().also { javax.imageio.ImageIO.write(image, "png", it) }.toByteArray()
        return """{"kind":"image","url":"data:image/png;base64,${java.util.Base64.getEncoder().encodeToString(bytes)}"}"""
    }

    val key get() = static.public.toHex()
    private var server: ServerSocket? = null
    private var port = 0
    private val sockets = mutableListOf<Socket>()

    /** What pairs a phone with it. */
    val link get() = "kapelle://pair?v=1&k=$key&s=$secret&n=${name.replace(" ", "%20")}&d=$address:$port"

    /** Is there: at the same port each time. */
    fun start(): DemoComputer {
        val server = ServerSocket(port).also { port = it.localPort }
        this.server = server
        thread(isDaemon = true) {
            while (true) {
                val socket = try { server.accept() } catch (_: Exception) { break }
                synchronized(sockets) { sockets += socket }
                thread(isDaemon = true) { runCatching { serve(socket) }.onFailure { println("$name: a connection failed: $it") } }
            }
        }
        return this
    }

    /** Goes away, as one asleep does, but at once. */
    fun stop() {
        server?.close()
        server = null
        synchronized(sockets) { sockets.toList().also { sockets.clear() } }.forEach { it.close() }
    }

    /** Says that `thread` waits for the user. */
    fun waits(thread: String, title: String) = everyone("""{"type":"notify","thread":"$thread","kind":"waiting","title":${str(title)},"body":"Asks to run Bash"}""")

    companion object {
        const val TASK = "6f1c0f3e-0000-4000-8000-0000000000d1"
        const val TASK_CALL = "6f1c0f3e-0000-4000-8000-0000000000d2"
        const val EDIT_CALL = "6f1c0f3e-0000-4000-8000-0000000000d3"
        const val EDIT_ASK = "6f1c0f3e-0000-4000-8000-0000000000d4"

        /** A file under review, and what the edit changes in it. */
        val FOUND = (1..120).joinToString("\n", postfix = "\n") { "    let line_$it = $it; // of find.rs" }
        val FOUND_DIFF = " ${"    let line_39 = 39; // of find.rs"}\n-    let line_40 = 40; // of find.rs\n+    let line_40 = 41; // of find.rs\n     let line_41 = 41; // of find.rs"

        val FILES = """
            The rows are drawn in `android/app/src/main/java/org/kapelle/android/ui/Rows.kt:75`, and the
            plan is in [the plan](docs/plan.md). A file that's gone: `docs/missing.md`.

            ![the plot of the beds](out/plot.png)
        """.trimIndent()

        /** A Claude Code `Edit`'s input, as a file change's row opens it. */
        val EDIT = """{"file_path": "android/app/src/main/java/org/kapelle/android/ui/Rows.kt", "old_string": "    when (val body = item.body) {\n        is ItemBody.ToolCall -> ToolRow(item, body)\n        else -> {}\n    }", "new_string": "    when (val body = item.body) {\n        is ItemBody.ToolCall -> ToolRow(item, body)\n        is ItemBody.Question -> QuestionCard(item, body)\n        is ItemBody.Approval -> ApprovalCard(item, body)\n        else -> UnknownRow(item)\n    }", "replace_all": false}"""

        val MARKDOWN = """
            ## The rows
            Each item gets a row, as the desktop has them:

            1. **Messages**: the user's in a bubble, the agent's as *Markdown*.
            2. **Tools**: one line each; tap to see what went in and came out.
            3. Questions and approvals, answerable in place.

            > Reasoning stays folded until opened.

            ```kotlin
            when (val body = item.body) {
                is ItemBody.ToolCall -> ToolRow(item, body)
                else -> {}
            }
            ```

            | Kind | Row |
            |---|---|
            | toolCall | one line |
            | question | a card |

            | Missing | State |
            |---|---|
            | A second position sample, to interpolate between | ❌ the tick carries one position a drone |
            | **Sending `birds`** | ✅ sent with every tick since the last change |

            | Remark | State | Where |
            |---|---|---|
            | **Tracks stay in `TrackStore` forever** | ❌ not fixed: nothing removes a track whose drone went silent | `src/store/tracks.ts` |
            | **A malformed frame isn't handled** | ✅ fixed: the parser's error is caught and the frame dropped | `src/ws/frame.ts:41` |
            | **An empty `SIMULATOR_URL=` connects to the page's own host** | ⚠️ partly: the error is logged, the connection still tried | `.env.example` |

            | Field | Type | Default | Since | Meaning |
            |---|---|---|---|---|
            | `swarms` | list | `[]` | 0.3 | The swarms in the tick, each with its members |
            | `effectors` | map | `{}` | 0.4 | Effector states by id, as the fusion service last reported them |
            | `reported` | bool | `false` | 0.4 | Whether the tick was reported upstream |

            See [the spec](https://example.org/spec) and `view.rs`.
        """.trimIndent()
    }
}

/**
 * `./gradlew :app:testDebugUnitTest --tests '*DemoHost*' -PkapelleDemo=<minutes>
 * [-PkapelleDemoNames=laptop,PC] [-PkapelleDemoAddress=10.0.2.2]` serves a [DemoComputer] for each
 * name and prints the pairing links (also in app/build/demo-link.txt, one a line); an emulator
 * reaches this computer at 10.0.2.2. While app/build/demo-away.txt has a name in it, that one is away.
 */
class DemoHost {
    @Test
    fun serve_for_a_while() {
        val minutes = System.getProperty("kapelle.demo")?.toIntOrNull()
        assumeTrue("No -PkapelleDemo given", minutes != null)
        val address = System.getProperty("kapelle.demoAddress")?.takeIf { it.isNotBlank() } ?: "10.0.2.2"
        val names = System.getProperty("kapelle.demoNames")?.split(',')?.map { it.trim() }?.filter { it.isNotEmpty() }?.ifEmpty { null } ?: listOf("Demo host")
        val allows = listOf("""{"steer":true,"files":false,"projects":true}""", """{"steer":true,"files":false,"projects":false}""", null)
        val computers = names.mapIndexed { i, name -> DemoComputer(name, address, other = i % 2 == 1, allows = allows[i % allows.size]).start() }
        val links = computers.joinToString("\n") { it.link }
        println("Pairing links:\n$links")
        File("build/demo-link.txt").writeText(links)
        val away = File("build/demo-away.txt").also { it.delete() }
        val stopped = mutableSetOf<DemoComputer>()
        val end = System.currentTimeMillis() + minutes!! * 60_000L
        while (System.currentTimeMillis() < end) {
            val gone = if (away.exists()) away.readLines().map { it.trim() } else emptyList()
            for (computer in computers) {
                if (computer.name in gone && stopped.add(computer)) computer.stop()
                if (computer.name !in gone && stopped.remove(computer)) computer.start()
            }
            Thread.sleep(500)
        }
        computers.forEach { it.stop() }
    }
}
