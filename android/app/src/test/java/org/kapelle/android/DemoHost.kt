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
 * `./gradlew testDebugUnitTest --tests '*DemoHost*' -PkapelleDemo=<minutes> [-PkapelleDemoAddress=10.0.2.2]`
 * prints the pairing link (also in app/build/demo-link.txt); an emulator
 * reaches this computer at 10.0.2.2.
 */
class DemoHost {
    private val minutes = System.getProperty("kapelle.demo")?.toIntOrNull()
    private val address = System.getProperty("kapelle.demoAddress")?.takeIf { it.isNotBlank() } ?: "10.0.2.2"
    private val static = KeyPair.generate()
    private val secret = ByteArray(16).also { SecureRandom().nextBytes(it) }.toHex()
    private val devices = mutableSetOf<String>()

    private val garden = "6f1c0f3e-0000-4000-8000-0000000000a1"
    private val kapelle = "6f1c0f3e-0000-4000-8000-0000000000a2"
    private val scratch = "6f1c0f3e-0000-4000-8000-0000000000a3"
    private val now = System.currentTimeMillis()

    private data class T(val id: String, val project: String, var title: String, var state: String, var needsUser: Boolean = false, var turnRunning: Boolean = false, var at: Long, var settled: Long? = null)

    private val threads = mutableListOf(
        T("6f1c0f3e-0000-4000-8000-0000000000b1", kapelle, "Android client: the thread view", "working", needsUser = true, at = now - 60_000),
        T("6f1c0f3e-0000-4000-8000-0000000000b2", garden, "Plan the raised beds", "working", turnRunning = true, at = now - 30_000),
        T("6f1c0f3e-0000-4000-8000-0000000000b3", kapelle, "Fix the usage meter's rounding", "active", at = now - 3_600_000),
        T("6f1c0f3e-0000-4000-8000-0000000000b4", kapelle, "Why does the sidebar flicker on resize?", "active", at = now - 7_200_000),
        T("6f1c0f3e-0000-4000-8000-0000000000b5", garden, "Watering schedule", "active", at = now - 86_400_000),
        T("6f1c0f3e-0000-4000-8000-0000000000b6", kapelle, "Version 0.7.12", "settled", at = now - 5 * 86_400_000, settled = now - 4 * 86_400_000),
        T("6f1c0f3e-0000-4000-8000-0000000000b7", scratch, "What's a good name for a cat?", "active", at = now - 600_000),
    )
    /** Items by thread. */
    private val items = mutableMapOf<String, MutableList<JsonObject>>()
    private val clients = mutableListOf<Client>()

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
            item(a, """{"kind":"userMessage","text":${str("Show the thread's rows on the phone: messages, tools, questions.")}}"""),
            item(a, """{"kind":"reasoning","text":${str("The desktop's ChatView has the kinds; the phone needs a row for each, one line for tools.")},"streaming":false}"""),
            item(a, """{"kind":"toolCall","tool":"fileRead","title":"Read crates/core/src/view.rs","input":"crates/core/src/view.rs","output":${str((1..60).joinToString("\n") { "$it  // line $it of view.rs" })},"status":"done","added":null,"removed":null}"""),
            item(a, """{"kind":"toolCall","tool":"subagent","title":"Explore: find the item kinds","input":"Find every ItemBody kind and where the window draws it.","output":"Ten kinds, drawn in qml/rows.","status":"done","added":null,"removed":null}""", id = sub),
            item(a, """{"kind":"toolCall","tool":"search","title":"Grep ItemBody::","input":"ItemBody::","output":"model.rs:331\nview.rs:779","status":"done","added":null,"removed":null}""", parent = sub),
            item(a, """{"kind":"toolCall","tool":"command","title":"cargo test -p kapelle-core view::","input":"cargo test -p kapelle-core view::","output":"running 41 tests\ntest result: ok. 41 passed","status":"done","added":null,"removed":null}"""),
            item(a, """{"kind":"toolCall","tool":"fileChange","title":"Edit android/app/src/main/java/org/kapelle/android/ui/Rows.kt","input":"","output":"","status":"done","added":42,"removed":7}"""),
            item(a, """{"kind":"toolCall","tool":"command","title":"./gradlew assembleDebug","input":"./gradlew assembleDebug","output":"","status":"failed","added":null,"removed":null}"""),
            item(a, """{"kind":"assistantMessage","text":${str(MARKDOWN)},"streaming":false}"""),
            item(a, """{"kind":"approval","request":"r1","tool":"Bash","summary":"rm -rf android/app/build","state":"pending"}"""),
            item(a, """{"kind":"question","request":"r2","questions":[{"question":"Which theme should the app follow?","header":"Theme","options":[{"label":"The system's","description":"Light or dark as the phone is"},{"label":"Always dark","description":""}],"multiSelect":false}],"state":"pending","answers":{}}"""),
        )
        val b = threads[1].id
        items[b] = mutableListOf(
            item(b, """{"kind":"userMessage","text":"Plan three raised beds for a 4×6 m plot."}"""),
            item(b, """{"kind":"toolCall","tool":"web","title":"Search: raised bed spacing","input":"raised bed spacing","output":"","status":"running","added":null,"removed":null}"""),
            item(b, """{"kind":"assistantMessage","text":"Three beds of **1.2 × 3 m**, with paths of","streaming":true}"""),
        )
    }

    private fun sidebar(): String {
        val projects = """[
            {"id":"$kapelle","machine":"m","title":"kapelle","path":"/home/u/kapelle","createdAt":1,"lastUsedAt":${now - 1000},"color":5,"scratch":false},
            {"id":"$garden","machine":"m","title":"garden","path":"/home/u/garden","createdAt":1,"lastUsedAt":${now - 5000},"color":3,"scratch":false},
            {"id":"$scratch","machine":"m","title":"Chats","path":"/d/scratch","createdAt":1,"lastUsedAt":1,"color":null,"scratch":true}]"""
        val views = threads.joinToString(",") { t ->
            """{"id":"${t.id}","project":"${t.project}","title":${str(t.title)},"titleSource":"firstLine","provider":"claude","session":null,
              "model":{"provider":"claude","model":"opus","options":{"effort":"high"}},"permissionMode":"acceptEdits","createdAt":${t.at},
              "lastActivityAt":${t.at},"settledAt":${t.settled ?: "null"},"unsettledAt":null,"state":"${t.state}","needsUser":${t.needsUser},
              "failed":false,"turnRunning":${t.turnRunning},"jobsRunning":0}"""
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
        val key = hs.remoteStatic!!.toHex()
        val hello = wireJson.parseToJsonElement(String(stream.receive())).jsonObject["hello"]!!.jsonObject
        val pair = (hello["pair"] as? JsonPrimitive)?.takeIf { it.isString }?.content
        println("Hello from ${hello["name"]} (${key.take(8)}), pair=${pair != null}")
        if (key !in devices) {
            if (pair != secret) {
                stream.send("""{"refused":{"reason":"This device isn't paired with the demo host."}}""".toByteArray())
                socket.close()
                return
            }
            devices += key
        }
        val client = Client(stream)
        client.send("""{"welcome":{"protocol":1,"name":"Demo host","kapelle":"0.8.0-demo","key":"${static.public.toHex()}"}}""")
        client.event("""{"type":"providers","providers":[{"id":"claude","name":"Claude","account":"","available":true,"problem":"","models":[{"id":"opus","name":"Opus","description":"","options":[]}],"permissionModes":["fullAccess","acceptEdits","ask"]}]}""")
        client.event("""{"type":"settings","settings":{"titleModel":null,"defaultModel":{"provider":"claude","model":"opus","options":{"effort":"high"}},"defaultPermissionMode":"acceptEdits"}}""")
        client.event("""{"type":"machines","machines":[]}""")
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
        println("Command: $c")
        when (type) {
            "openThread" -> {
                client.open = thread
                val list = items[thread!!] ?: emptyList()
                client.event("""{"type":"threadOpened","thread":"$thread","items":[${list.joinToString(",")}],"queue":[]}""")
                if (thread == threads[0].id) {
                    client.event("""{"type":"secrets","thread":"$thread","asks":[{"id":"ask1","label":"the sudo password","reason":"To install adb's udev rules.","placeholder":"password"}]}""")
                }
            }
            "closeThread" -> client.open = null
            "send" -> thread(isDaemon = true) { reply(thread!!, c["project"]!!.jsonPrimitive.content, c["text"]!!.jsonPrimitive.content) }
            "answerApproval" -> change(thread!!, c["item"]!!.jsonPrimitive.content) { body ->
                buildJsonObject { body.forEach { (k, v) -> put(k, v) }; put("state", if (c["allow"]!!.jsonPrimitive.content == "true") "allowed" else "denied") }
            }
            "answerQuestion" -> change(thread!!, c["item"]!!.jsonPrimitive.content) { body ->
                buildJsonObject { body.forEach { (k, v) -> put(k, v) }; put("state", "answered"); put("answers", c["answers"]!!) }
            }
            "giveSecret", "refuseSecret" -> viewers(thread!!, """{"type":"secrets","thread":"$thread","asks":[]}""")
            "stop" -> {
                threads.firstOrNull { it.id == thread }?.let { it.state = "active"; it.turnRunning = false; it.needsUser = false }
                add(thread!!, """{"kind":"notice","text":"Stopped."}""")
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
        val answer = "You said: *${text.take(80)}*.\n\nHere is a reply that **streams** in pieces, with `inline code` and a list:\n\n- one\n- two\n\n```kotlin\nfun main() = println(\"hi\")\n```\n"
        val item = add(thread, """{"kind":"assistantMessage","text":"","streaming":true}""")
        val id = item["id"]!!.jsonPrimitive.content
        answer.chunked(12).forEach { piece ->
            Thread.sleep(80)
            viewers(thread, """{"type":"textAppended","thread":"$thread","item":"$id","delta":${str(piece)}}""")
        }
        change(thread, id) { buildJsonObject { put("kind", "assistantMessage"); put("text", answer); put("streaming", false) } }
        t.state = "active"
        t.turnRunning = false
        everyone(sidebar())
        everyone("""{"type":"notify","thread":"$thread","kind":"finished","title":${str(t.title)},"body":"Its turn ended."}""")
    }

    @Test
    fun serve_for_a_while() {
        assumeTrue("No -PkapelleDemo given", minutes != null)
        val server = ServerSocket(0)
        val link = "kapelle://pair?v=1&k=${static.public.toHex()}&s=$secret&n=Demo%20host&d=$address:${server.localPort}"
        println("Pairing link: $link")
        File("build/demo-link.txt").writeText(link)
        thread(isDaemon = true) {
            while (true) {
                val socket = server.accept()
                thread(isDaemon = true) { runCatching { serve(socket) }.onFailure { println("A connection failed: $it") } }
            }
        }
        // A thread waiting for the user, now and then, to see notifications.
        val end = System.currentTimeMillis() + minutes!! * 60_000L
        while (System.currentTimeMillis() < end) Thread.sleep(1000)
        server.close()
    }

    companion object {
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

            See [the spec](https://example.org/spec) and `view.rs`.
        """.trimIndent()
    }
}
