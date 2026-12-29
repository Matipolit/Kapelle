package org.kapelle.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.kapelle.android.model.Browsing
import org.kapelle.android.model.ChatState
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostState
import org.kapelle.android.model.JOB_OUTPUT_CHARS
import org.kapelle.android.model.Reading
import org.kapelle.android.model.apply
import org.kapelle.android.protocol.Commands
import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.FileBody
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.ItemBody
import org.kapelle.android.protocol.Message
import org.kapelle.android.protocol.PcJob
import org.kapelle.android.protocol.Project
import org.kapelle.android.protocol.Question
import org.kapelle.android.protocol.QuestionOption

/** The events and commands of projects, files, jobs, usage and profiles, as Kapelle's serde writes and reads them. */
class FeaturesProtocolTest {
    private val t = "6f1c0f3e-0000-4000-8000-000000000001"
    private val p = "6f1c0f3e-0000-4000-8000-000000000002"
    private val r = "6f1c0f3e-0000-4000-8000-000000000003"
    private val j = "6f1c0f3e-0000-4000-8000-000000000004"

    private fun event(json: String) = (Message.parse("""{"event":$json}""") as Message.EventMessage).event

    @Test
    fun the_new_events_read() {
        val usage = event("""{"type":"usage","usage":{"limits":[{"kind":"session","label":"Session","percent":42.5,"resetsAt":1700000000}],
            "codex":[{"kind":"codex","label":"Codex · 5-hour","percent":3.0,"resetsAt":null}],"antigravity":[],"fetchedAt":1699990000,"error":null}}""") as Event.Usage
        assertEquals(42.5, usage.usage.limits.single().percent, 0.0)
        assertEquals(1700000000L, usage.usage.limits.single().resetsAt)
        assertNull(usage.usage.codex.single().resetsAt)
        val commands = event("""{"type":"commands","project":"$p","commands":[{"name":"compact","description":"d","argumentHint":"<x>"}]}""") as Event.Commands
        assertEquals("<x>", commands.commands.single().argumentHint)
        // An older Kapelle doesn't say whose they are: they are offered to any agent, until it has its own.
        assertNull(commands.provider)
        val codexs = event("""{"type":"commands","project":"$p","provider":"codex","commands":[{"name":"imagegen","description":"","argumentHint":""}]}""") as Event.Commands
        val state = HostState(Host("h", "k")).apply(commands).apply(codexs)
        assertEquals(listOf("imagegen"), state.commandsOf(p, "codex").map { it.name })
        assertEquals(listOf("compact"), state.commandsOf(p, "claude").map { it.name })
        val folders = event("""{"type":"folders","request":"$r","machine":"","path":"/home/u","folders":["a b",".dot"],"problem":null}""") as Event.Folders
        assertEquals(listOf("a b", ".dot"), folders.folders)
        val failed = event("""{"type":"folders","request":"$r","machine":"PC","path":"","folders":[],"problem":"PC didn't answer in time."}""") as Event.Folders
        assertEquals("PC didn't answer in time.", failed.problem)
        val text = event("""{"type":"fileOpened","request":"$r","path":"/w/p/a.md","display":"a.md","line":3,"markdown":true,"body":{"kind":"text","text":"# A\n"}}""") as Event.FileOpened
        assertEquals(FileBody("text", text = "# A\n"), text.body)
        assertEquals(3, text.line)
        for ((json, body) in listOf(
            """{"kind":"tooLarge","bytes":3}""" to FileBody("tooLarge", bytes = 3),
            """{"kind":"missing"}""" to FileBody("missing"),
            """{"kind":"notText"}""" to FileBody("notText"),
            """{"kind":"unreadable","message":"m"}""" to FileBody("unreadable", message = "m"),
            """{"kind":"image","url":"data:image/png;base64,AA=="}""" to FileBody("image", url = "data:image/png;base64,AA=="),
        )) {
            val e = event("""{"type":"fileOpened","request":"$r","path":"/a","display":"a","line":null,"markdown":false,"body":$json}""") as Event.FileOpened
            assertEquals(body, e.body)
        }
        val image = event("""{"type":"imageRead","project":"$p","thread":"$t","target":"a.png","body":{"kind":"notImage"}}""") as Event.ImageRead
        assertEquals(FileBody("notImage"), image.body)
        val output = event("""{"type":"jobOutput","thread":"$t","job":"$j","text":"epoch 3\n"}""") as Event.JobOutput
        assertEquals("epoch 3\n", output.text)
        val machines = event("""{"type":"machines","machines":[{"name":"PC","id":"m2","connected":true,"since":5,"reason":null,"jobsRunning":2,"ssh":"pc","data":null,
            "linked":true,"refused":false,"lingering":null,"callsRunning":0,"otherIdAnswered":false,"showMe":""}]}""") as Event.Machines
        assertEquals("m2", machines.machines.single().id)
    }

    @Test
    fun a_threads_jobs_and_profile_read() {
        val sidebar = event("""{"type":"sidebar","projects":[],"threads":[{"id":"$t","project":"$p","title":"x","model":{"provider":"c","model":"m","options":{}},
            "permissionMode":"ask","profile":"pr1","pcJobs":[{"id":"$j","label":"Train","command":"python train.py","startedAt":5,"ended":false}],
            "state":"working","needsUser":false,"failed":false}],"scratch":null,"here":"m1"}""") as Event.Sidebar
        val thread = sidebar.threads.single()
        assertEquals("pr1", thread.profile)
        assertEquals(PcJob(j, "Train", "python train.py", 5, false), thread.pcJobs.single())
        assertEquals("m1", HostState(Host("h", "k")).apply(sidebar).here)
    }

    @Test
    fun the_new_commands_are_written_as_kapelle_reads_them() {
        assertEquals("""{"type":"addProject","path":"/w/p","profile":null,"machine":null}""", Commands.addProject("/w/p", null, null).toString())
        assertEquals("""{"type":"addProject","path":"~/p","profile":"pr","machine":"PC"}""", Commands.addProject("~/p", "pr", "PC").toString())
        assertEquals("""{"type":"listFolders","request":"$r","machine":"","path":""}""", Commands.listFolders(r, "", "").toString())
        assertEquals("""{"type":"readFile","request":"$r","project":"$p","thread":"$t","target":"src/ui.rs:42"}""", Commands.readFile(r, p, t, "src/ui.rs:42").toString())
        assertEquals("""{"type":"readImage","project":"$p","thread":null,"target":"a.png"}""", Commands.readImage(p, null, "a.png").toString())
        assertEquals("""{"type":"renameThread","thread":"$t","title":"New"}""", Commands.renameThread(t, "New").toString())
        assertEquals("""{"type":"regenerateTitle","thread":"$t"}""", Commands.regenerateTitle(t).toString())
        assertEquals("""{"type":"deleteThread","thread":"$t"}""", Commands.deleteThread(t).toString())
        assertEquals("""{"type":"moveThread","thread":"$t","profile":"pr"}""", Commands.moveThread(t, "pr").toString())
        assertEquals("""{"type":"renameProject","project":"$p","title":"Garden"}""", Commands.renameProject(p, "Garden").toString())
        assertEquals("""{"type":"setProjectColor","project":"$p","color":3}""", Commands.setProjectColor(p, 3).toString())
        assertEquals("""{"type":"removeProject","project":"$p"}""", Commands.removeProject(p).toString())
        assertEquals("""{"type":"moveProject","project":"$p","profile":"pr"}""", Commands.moveProject(p, "pr").toString())
        assertEquals("""{"type":"listCommands","project":"$p","provider":"codex"}""", Commands.listCommands(p, "codex").toString())
        assertEquals("""{"type":"stopJob","thread":"$t","job":"$j"}""", Commands.stopJob(t, j).toString())
        assertEquals("""{"type":"watchJob","thread":"$t","job":"$j","watch":true}""", Commands.watchJob(t, j, true).toString())
        assertTrue(Commands.send(t, p, "hi", org.kapelle.android.protocol.ModelChoice("c", "m"), "ask", profile = "pr").toString().endsWith(""""profile":"pr"}"""))
    }

    @Test
    fun answers_go_to_what_asked_for_them() {
        var s = HostState(Host("h", "k"), browsing = Browsing(r, ""), reading = Reading(r, "a.md"))
        // Another request's answer (one asked before) is left alone.
        s = s.apply(event("""{"type":"folders","request":"other","machine":"","path":"/x","folders":[]}"""))
        assertNull(s.browsing!!.answer)
        s = s.apply(event("""{"type":"folders","request":"$r","machine":"","path":"/home","folders":["a"]}"""))
        assertEquals("/home", s.browsing!!.answer!!.path)
        s = s.apply(event("""{"type":"fileOpened","request":"other","path":"/b","display":"b","body":{"kind":"missing"}}"""))
        assertNull(s.reading!!.opened)
        s = s.apply(event("""{"type":"fileOpened","request":"$r","path":"/a.md","display":"a.md","body":{"kind":"missing"}}"""))
        assertEquals("/a.md", s.reading!!.opened!!.path)
    }

    @Test
    fun a_watched_jobs_output_is_kept_to_its_last_64_kib() {
        var s = HostState(Host("h", "k"), chat = ChatState(t, jobOutputs = mapOf(j to "")))
        s = s.apply(event("""{"type":"jobOutput","thread":"$t","job":"$j","text":"one\n"}"""))
        s = s.apply(event("""{"type":"jobOutput","thread":"$t","job":"$j","text":"two\n"}"""))
        assertEquals("one\ntwo\n", s.chat!!.jobOutputs[j])
        // One not watched, and another thread's, are dropped.
        s = s.apply(event("""{"type":"jobOutput","thread":"$t","job":"other","text":"x"}"""))
        s = s.apply(event("""{"type":"jobOutput","thread":"t2","job":"$j","text":"x"}"""))
        assertEquals(setOf(j), s.chat!!.jobOutputs.keys)
        assertEquals("one\ntwo\n", s.chat!!.jobOutputs[j])
        val long = "x".repeat(JOB_OUTPUT_CHARS)
        s = s.apply(event("""{"type":"jobOutput","thread":"$t","job":"$j","text":"$long"}"""))
        assertEquals(JOB_OUTPUT_CHARS, s.chat!!.jobOutputs[j]!!.length)
        // Opened again, it starts anew from the job's own tail.
        s = s.apply(event("""{"type":"threadOpened","thread":"$t","items":[],"queue":[]}"""))
        assertEquals(mapOf(j to ""), s.chat!!.jobOutputs)
    }

    @Test
    fun images_are_kept_for_the_open_thread() {
        var s = HostState(Host("h", "k"), chat = ChatState(t))
        s = s.apply(event("""{"type":"imageRead","project":"$p","thread":"$t","target":"a.png","body":{"kind":"image","url":"data:image/png;base64,AA=="}}"""))
        s = s.apply(event("""{"type":"imageRead","project":"$p","thread":"t2","target":"b.png","body":{"kind":"missing"}}"""))
        assertEquals(setOf("a.png"), s.chat!!.images.keys)
    }

    @Test
    fun a_project_on_the_host_has_no_machine_name() {
        val machines = listOf(org.kapelle.android.protocol.MachineView("PC", id = "m2"))
        val s = HostState(Host("h", "k"), here = "m1", machines = machines)
        assertNull(s.machineOf(Project(id = p, title = "a", machine = "m1")))
        assertEquals("PC", s.machineOf(Project(id = p, title = "a", machine = "m2")))
    }

    @Test
    fun a_notification_answers_the_last_pending_request() {
        fun item(id: String, body: ItemBody) = Item(id = id, thread = t, body = body)
        val approval = item("i1", ItemBody.Approval(tool = "Bash", summary = "rm -rf target"))
        val answered = item("i2", ItemBody.Approval(tool = "Bash", state = "allowed"))
        assertEquals(Ask.Approval("i1", "Bash", "rm -rf target"), pendingAsk(listOf(approval, answered)))
        val question = item("i3", ItemBody.QuestionBody(questions = listOf(Question("Tea or coffee?", options = listOf(QuestionOption("Tea"), QuestionOption("Coffee"))))))
        assertEquals(Ask.Question("i3", "Tea or coffee?", listOf("Tea", "Coffee")), pendingAsk(listOf(approval, question)))
        // Two questions at once: the app answers them, not a notification.
        val two = item("i4", ItemBody.QuestionBody(questions = listOf(Question("a"), Question("b"))))
        assertNull(pendingAsk(listOf(two)))
        assertNull(pendingAsk(listOf(answered)))
    }
}
