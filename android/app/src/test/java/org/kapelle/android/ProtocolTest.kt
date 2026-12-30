package org.kapelle.android

import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.kapelle.android.model.ChatState
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostState
import org.kapelle.android.model.PairingLink
import org.kapelle.android.model.apply
import org.kapelle.android.protocol.Commands
import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.ItemBody
import org.kapelle.android.protocol.Welcome
import org.kapelle.android.transport.Sealed
import org.kapelle.android.protocol.eventOf
import org.kapelle.android.protocol.wireJson
import org.kapelle.android.protocol.ModelChoice

/**
 * Events as Kapelle's serde writes them (crates/core/src/protocol.rs and
 * model.rs): "type" and "kind" tags, camelCase names, a thread's fields
 * flattened beside its view's.
 */
class ProtocolTest {
    private val t = "6f1c0f3e-0000-4000-8000-000000000001"
    private val p = "6f1c0f3e-0000-4000-8000-000000000002"
    private val i = "6f1c0f3e-0000-4000-8000-000000000003"

    private val sidebar = """
        {"event":{"type":"sidebar","projects":[
          {"id":"$p","machine":"m1","title":"garden","path":"/w/garden","createdAt":1,"lastUsedAt":2,"color":3,"scratch":false},
          {"id":"s1","machine":"m1","title":"Chats","path":"/d/scratch","createdAt":1,"lastUsedAt":1,"color":null,"scratch":true}],
         "threads":[{"id":"$t","project":"$p","title":"Plan the beds","titleSource":"firstLine","provider":"claude","session":null,
           "model":{"provider":"claude","model":"opus","options":{"effort":"high"}},"permissionMode":"acceptEdits",
           "createdAt":5,"lastActivityAt":6,"settledAt":null,"unsettledAt":null,"context":{"used":10,"window":200000},
           "folder":null,"imported":null,"state":"working","needsUser":true,"failed":false,"turnRunning":false,"jobsRunning":0}],
         "scratch":"s1","here":"m1"}}
    """.trimIndent()

    private fun item(body: String) = """{"id":"$i","thread":"$t","parent":null,"createdAt":1,"updatedAt":2,"body":$body}"""

    private fun event(text: String) = eventIn(wireJson.parseToJsonElement(text).jsonObject["event"]!!.toString())

    @Test
    fun the_sidebar_reads() {
        val e = event(sidebar) as Event.Sidebar
        assertEquals(2, e.projects.size)
        assertEquals(3, e.projects[0].color)
        assertNull(e.projects[1].color)
        assertTrue(e.projects[1].scratch)
        val thread = e.threads.single()
        assertEquals("Plan the beds", thread.title)
        assertEquals(ModelChoice("claude", "opus", mapOf("effort" to "high")), thread.model)
        assertEquals("acceptEdits", thread.permissionMode)
        assertEquals("working", thread.state)
        assertTrue(thread.needsUser)
        assertEquals("s1", e.scratch)
    }

    @Test
    fun every_item_kind_reads() {
        val bodies = listOf(
            """{"kind":"userMessage","text":"hi"}""",
            """{"kind":"assistantMessage","text":"**hi**","streaming":true}""",
            """{"kind":"reasoning","text":"hm","streaming":false}""",
            """{"kind":"toolCall","tool":"fileChange","title":"Edit a.rs","input":"{}","output":"","status":"running","added":3,"removed":null}""",
            """{"kind":"question","request":"r1","questions":[{"question":"Tea or coffee?","header":"Drink","options":[{"label":"Tea","description":"hot"}],"multiSelect":false}],"state":"pending","answers":{}}""",
            """{"kind":"approval","request":"r2","tool":"Bash","summary":"rm -rf target","state":"pending"}""",
            """{"kind":"error","message":"boom"}""",
            """{"kind":"notice","text":"Stopped."}""",
            """{"kind":"notice","text":"Compacting…","working":true}""",
            """{"kind":"turnStart"}""",
            """{"kind":"jobNote","title":"2 jobs ended","text":"Job …","inTurn":true}""",
            """{"kind":"somethingNew","x":1}""",
        )
        val read = bodies.map { (event("""{"event":{"type":"itemAdded","item":${item(it)}}}""") as Event.ItemAdded).item.body }
        assertEquals(ItemBody.UserMessage("hi"), read[0])
        assertEquals(ItemBody.AssistantMessage("**hi**", true), read[1])
        assertEquals(ItemBody.Reasoning("hm", false), read[2])
        assertEquals(ItemBody.ToolCall("fileChange", "Edit a.rs", "{}", "", "running", 3, null), read[3])
        val q = read[4] as ItemBody.QuestionBody
        assertEquals("Tea or coffee?", q.questions.single().question)
        assertEquals("Tea", q.questions.single().options.single().label)
        assertEquals(ItemBody.Approval("Bash", "rm -rf target", "pending"), read[5])
        assertEquals(ItemBody.Error("boom"), read[6])
        assertEquals(ItemBody.Notice("Stopped.", false), read[7])
        assertEquals(ItemBody.Notice("Compacting…", true), read[8])
        assertEquals(ItemBody.TurnStart, read[9])
        assertEquals(ItemBody.JobNote("2 jobs ended", "Job …", inTurn = true), read[10])
        assertTrue(read[11] is ItemBody.Unknown)
    }

    @Test
    fun the_other_events_read() {
        val settings = event("""{"event":{"type":"settings","settings":{"titleModel":null,"defaultModel":{"provider":"claude","model":"default","options":{}},
            "defaultPermissionMode":"fullAccess","textSize":13,"showClaudeUsage":true,"showCodexUsage":false,"showAntigravityUsage":true,"profiles":[{"id":"x","name":"Work","activity":null}]}}}""") as Event.Settings
        assertEquals("fullAccess", settings.settings.defaultPermissionMode)
        assertEquals("default", settings.settings.defaultModel.model)
        val appended = event("""{"event":{"type":"textAppended","thread":"$t","item":"$i","delta":"more"}}""") as Event.TextAppended
        assertEquals("more", appended.delta)
        val notify = event("""{"event":{"type":"notify","thread":"$t","kind":"waiting","title":"Plan the beds","body":"Asks a question"}}""") as Event.Notify
        assertEquals("waiting", notify.kind)
        val secrets = event("""{"event":{"type":"secrets","thread":"$t","asks":[{"id":"a1","label":"sudo password","reason":"To install.","placeholder":"password"},{"id":"a2","label":"Router","reason":"Logs."}]}}""") as Event.Secrets
        assertEquals(listOf("password", null), secrets.asks.map { it.placeholder })
        val opened = event("""{"event":{"type":"threadOpened","thread":"$t","items":[${item("""{"kind":"userMessage","text":"hi"}""")}],"queue":[{"id":"q","thread":"$t","text":"next","held":true,"createdAt":3}]}}""") as Event.ThreadOpened
        assertEquals(1, opened.items.size)
        assertTrue(opened.queue.single().held)
        val failed = event("""{"event":{"type":"sendFailed","thread":"$t","text":"hi","message":"no","images":[]}}""") as Event.SendFailed
        assertEquals("hi", failed.text)
        assertTrue(event("""{"event":{"type":"usage","usage":{"limits":[],"fetchedAt":null,"error":null}}}""") is Event.Usage)
        assertTrue(event("""{"event":{"type":"t3ImportProgress","done":1,"total":2}}""") is Event.Other)
    }

    @Test
    fun a_thread_as_it_was_stays_the_very_same() {
        val sealed = Sealed()
        fun thread(id: String, title: String) = """{"id":"$id","project":"p","title":"$title","model":{"provider":"claude","model":"opus"},"permissionMode":"ask","state":"active"}"""
        fun list(vararg threads: String) = sealed.open(sealed.seal("""{"type":"sidebar","projects":[{"id":"p","title":"garden"}],"threads":[${threads.joinToString(",")}],"here":"m"}""")) as Event.Sidebar
        val first = list(thread("a", "One"), thread("b", "Two"))
        assertEquals(listOf("One", "Two"), first.threads.map { it.title })
        val next = list(thread("b", "Two"), thread("a", "Won"), thread("c", "Three"))
        assertEquals(listOf("Two", "Won", "Three"), next.threads.map { it.title })
        assertSame(first.threads[1], next.threads[0])
        assertSame(first.projects.single(), next.projects.single())
        assertEquals("m", next.here)
    }

    @Test
    fun a_welcome_reads() {
        assertEquals(Welcome("laptop", "0.8.14"), wireJson.decodeFromString(Welcome.serializer(), """{"protocol":1,"name":"laptop","kapelle":"0.8.14","key":"ab","codec":"kwire1"}"""))
    }

    @Test
    fun commands_are_written_as_kapelle_reads_them() {
        val model = ModelChoice("claude", "haiku", mapOf("effort" to "low"))
        assertEquals(
            """{"type":"send","thread":"$t","project":"$p","text":"hi","images":[],"files":[],"model":{"provider":"claude","model":"haiku","options":{"effort":"low"}},"permissionMode":"ask","profile":null}""",
            Commands.send(t, p, "hi", model, "ask").toString(),
        )
        assertEquals("""{"type":"openThread","thread":"$t"}""", Commands.openThread(t).toString())
        assertEquals("""{"type":"closeThread"}""", Commands.closeThread().toString())
        assertEquals("""{"type":"answerQuestion","thread":"$t","item":"$i","answers":{"Tea or coffee?":["Tea","Water"]}}""",
            Commands.answerQuestion(t, i, mapOf("Tea or coffee?" to listOf("Tea", "Water"))).toString())
        assertEquals("""{"type":"answerApproval","thread":"$t","item":"$i","allow":true}""", Commands.answerApproval(t, i, true).toString())
        assertEquals("""{"type":"giveSecret","thread":"$t","ask":"a1","value":"hunter2"}""", Commands.giveSecret(t, "a1", "hunter2").toString())
        assertEquals("""{"type":"refuseSecret","thread":"$t","ask":"a1"}""", Commands.refuseSecret(t, "a1").toString())
        assertEquals("""{"type":"stop","thread":"$t"}""", Commands.stop(t).toString())
        assertEquals("""{"type":"settle","thread":"$t"}""", Commands.settle(t).toString())
        assertEquals("""{"type":"unsettle","thread":"$t"}""", Commands.unsettle(t).toString())
    }

    @Test
    fun a_pairing_link_reads() {
        val key = "bb50ff9e82a574cfbf820e97f60fb9c143ec7415cf514f8cfd98eff59e059614"
        val link = PairingLink.parse("kapelle://pair?v=1&k=$key&s=00112233445566778899aabbccddeeff&n=My%20laptop&d=192.168.1.20:47100,[fd00::1]:47100&r=relay.example.org:47101").getOrThrow()
        assertEquals(Host("My laptop", key, listOf("192.168.1.20:47100", "[fd00::1]:47100"), "relay.example.org:47101"), link.host)
        assertEquals("00112233445566778899aabbccddeeff", link.secret)
        // Only a relay.
        assertEquals(emptyList<String>(), PairingLink.parse("kapelle://pair?v=1&k=$key&s=00112233445566778899aabbccddeeff&r=r:1").getOrThrow().host.direct)
        // Broken ones say why.
        assertTrue(PairingLink.parse("https://example.org").isFailure)
        assertTrue(PairingLink.parse("kapelle://pair?v=2&k=$key&s=00112233445566778899aabbccddeeff&r=r:1").isFailure)
        assertTrue(PairingLink.parse("kapelle://pair?v=1&k=abc&s=00112233445566778899aabbccddeeff&r=r:1").isFailure)
        assertTrue(PairingLink.parse("kapelle://pair?v=1&k=$key&s=00112233445566778899aabbccddeeff").isFailure)
    }

    @Test
    fun a_project_this_app_cant_read_keeps_no_other_from_it() {
        val sealed = Sealed()
        fun titles(vararg projects: String) = (sealed.open(sealed.seal("""{"type":"sidebar","projects":[${projects.joinToString(",")}],"threads":[]}""")) as Event.Sidebar).projects.map { it.title }
        val (a, odd, b) = listOf("""{"id":"a","title":"A"}""", """{"id":"odd","title":{"en":"Odd"}}""", """{"id":"b","title":"B"}""")
        assertEquals(listOf("A", "B"), titles(a, odd, b))
        // They come as their ids alone now.
        assertEquals(listOf("A", "B"), titles(a, odd, b))
        assertEquals(listOf("A", "Even", "B"), titles(a, """{"id":"odd","title":"Even"}""", b))
    }

    @Test
    fun events_change_the_state() {
        var s = HostState(Host("h", "k")).apply(event(sidebar))
        assertTrue(s.synced)
        assertTrue(s.anyWorking)
        s = s.copy(chat = ChatState(t))
        // Items of another thread don't count.
        s = s.apply(event("""{"event":{"type":"itemAdded","item":${item("""{"kind":"userMessage","text":"hi"}""").replace(t, "other")}}}"""))
        assertEquals(0, s.chat!!.items.size)
        s = s.apply(event("""{"event":{"type":"threadOpened","thread":"$t","items":[],"queue":[]}}"""))
        assertTrue(s.chat!!.loaded)
        s = s.apply(event("""{"event":{"type":"itemAdded","item":${item("""{"kind":"assistantMessage","text":"Hel","streaming":true}""")}}}"""))
        s = s.apply(event("""{"event":{"type":"textAppended","thread":"$t","item":"$i","delta":"lo"}}"""))
        assertEquals(ItemBody.AssistantMessage("Hello", true), s.chat!!.items.single().body)
        s = s.apply(event("""{"event":{"type":"itemChanged","item":${item("""{"kind":"assistantMessage","text":"Hello!","streaming":false}""")}}}"""))
        assertEquals(ItemBody.AssistantMessage("Hello!", false), s.chat!!.items.single().body)
        s = s.apply(event("""{"event":{"type":"secrets","thread":"$t","asks":[{"id":"a1","label":"pw","reason":"r"}]}}"""))
        assertEquals(1, s.secrets[t]!!.size)
        s = s.apply(event("""{"event":{"type":"secrets","thread":"$t","asks":[]}}"""))
        assertNull(s.secrets[t])
    }
}

/** The event `json` is, as a connection hands it on. */
fun eventIn(json: String) = eventOf(wireJson.parseToJsonElement(json).jsonObject["type"]!!.jsonPrimitive.content, json)
