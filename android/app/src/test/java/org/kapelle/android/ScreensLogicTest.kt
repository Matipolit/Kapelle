package org.kapelle.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.kapelle.android.model.inProfile
import org.kapelle.android.model.resolveProfile
import org.kapelle.android.model.waitingByProfile
import org.kapelle.android.protocol.Limit
import org.kapelle.android.protocol.ModelChoice
import org.kapelle.android.protocol.Profile
import org.kapelle.android.protocol.Project
import org.kapelle.android.protocol.SettingsView
import org.kapelle.android.protocol.SlashCommand
import org.kapelle.android.protocol.TaskLink
import org.kapelle.android.protocol.ThreadView
import org.kapelle.android.protocol.UsageView
import org.kapelle.android.ui.MdBlock
import org.kapelle.android.ui.isFileTarget
import org.kapelle.android.ui.looksLikeAFile
import org.kapelle.android.ui.matchingCommands
import org.kapelle.android.ui.parentFolder
import org.kapelle.android.ui.parseMarkdown
import org.kapelle.android.ui.shortLimitName
import org.kapelle.android.ui.untilReset
import org.kapelle.android.ui.usageSections

/** What the screens work out: profiles, links to files, the usage meter, commands, folders. */
class ScreensLogicTest {
    private val work = Profile("work", "Work")
    private val home = Profile("home", "Personal")

    private fun thread(id: String, project: String, needsUser: Boolean = false, profile: String? = null, task: Boolean = false) =
        ThreadView(id = id, project = project, title = id, model = ModelChoice("c", "m"), permissionMode = "ask", state = "active",
            needsUser = needsUser, profile = profile, task = if (task) TaskLink("x") else null)

    @Test
    fun a_profile_lists_its_projects_and_scratch_chats() {
        val profiles = listOf(work, home)
        val a = Project(id = "a", title = "a")
        val b = Project(id = "b", title = "b", profile = "home")
        val lost = Project(id = "c", title = "c", profile = "gone")
        val scratch = Project(id = "s", title = "Chats", scratch = true, profile = "home")
        val projects = listOf(a, b, lost, scratch)
        val threads = listOf(thread("ta", "a"), thread("tb", "b", needsUser = true), thread("chatWork", "s"), thread("chatHome", "s", needsUser = true, profile = "home"))
        // A project naming no profile there is in the first; scratch is kept with the profile's chats.
        val (wp, wt) = inProfile(projects, threads, profiles, "work")
        assertEquals(listOf("a", "c", "s"), wp.map { it.id })
        assertEquals(listOf("ta", "chatWork"), wt.map { it.id })
        val (hp, ht) = inProfile(projects, threads, profiles, "home")
        assertEquals(listOf("b", "s"), hp.map { it.id })
        assertEquals(listOf("tb", "chatHome"), ht.map { it.id })
        // No profiles: everything.
        assertEquals(4, inProfile(projects, threads, emptyList(), null).second.size)
        assertEquals(mapOf("home" to 2), waitingByProfile(projects, threads + thread("task", "a", needsUser = true, task = true), profiles))
        assertEquals("work", resolveProfile(profiles, "gone"))
        assertEquals("home", resolveProfile(profiles, "home"))
    }

    @Test
    fun file_links_are_told_as_the_desktop_tells_them() {
        for (yes in listOf("src/ui.rs:42", "Cargo.toml", "a/b/c.weird", "notes.md:3:7", "~/x/y.py")) assertTrue(yes, looksLikeAFile(yes))
        for (no in listOf("cargo build", "foo.bar", "v1.2", ".gitignore", "src/", "a.toolongextension", "x = 1")) assertFalse(no, looksLikeAFile(no))
        for (yes in listOf("src/a.rs", "/abs/path.png", "file:///x.png", "Cargo.toml:5", "shot.png")) assertTrue(yes, isFileTarget(yes))
        for (no in listOf("https://x.org", "mailto:a@b", "data:image/png;base64,AA", "#heading", "")) assertFalse(no, isFileTarget(no))
    }

    @Test
    fun an_image_on_its_own_line_is_a_block() {
        assertEquals(
            listOf(MdBlock.Paragraph("Here:"), MdBlock.Image("the plot", "out/plot.png"), MdBlock.Paragraph("done")),
            parseMarkdown("Here:\n![the plot](out/plot.png)\ndone"),
        )
        // One on the web is left in its paragraph: nothing is fetched.
        assertEquals(listOf(MdBlock.Paragraph("![x](https://e.org/a.png)")), parseMarkdown("![x](https://e.org/a.png)"))
    }

    @Test
    fun the_usage_meter_reads_as_the_desktops() {
        assertEquals("5h", shortLimitName("Codex · 5-hour"))
        assertEquals("Week", shortLimitName("Codex · weekly"))
        assertEquals("Gemini 5h", shortLimitName("Antigravity · Gemini 5-hour"))
        assertEquals("Others week", shortLimitName("Antigravity · Claude/GPT weekly"))
        assertEquals("7d", shortLimitName("Codex · 168 h"))
        val now = 1_700_000_000_000L
        assertEquals("45m", untilReset(now / 1000 + 45 * 60, now))
        assertEquals("2h 10m", untilReset(now / 1000 + 130 * 60, now))
        assertEquals("6d 23h", untilReset(now / 1000 + (6 * 24 + 23) * 3600, now))
        assertEquals("", untilReset(null, now))
        val usage = UsageView(
            limits = listOf(Limit("session", "Session", 40.0), Limit("weekly_scoped", "Weekly · Fable", 9.0), Limit("weekly_all", "Weekly", 70.0)),
            codex = listOf(Limit("codex", "Codex · 5-hour", 3.0)),
        )
        val sections = usageSections(usage, null)
        assertEquals(listOf("Claude", "Codex"), sections.map { it.title })
        assertEquals(listOf("5h", "Week"), sections[0].rows.map { it.first })
        val hidden = SettingsView(defaultModel = ModelChoice("c", "m"), defaultPermissionMode = "ask", showClaudeUsage = false)
        assertEquals(listOf("Codex"), usageSections(usage, hidden).map { it.title })
    }

    @Test
    fun commands_are_suggested_while_the_draft_is_one_slash_word() {
        val commands = listOf(SlashCommand("compact"), SlashCommand("clear"), SlashCommand("review"))
        assertEquals(listOf("clear", "compact"), matchingCommands("/c", commands).map { it.name })
        assertEquals(listOf("clear", "compact", "review"), matchingCommands("/", commands).map { it.name })
        assertEquals(emptyList<SlashCommand>(), matchingCommands("/compact now", commands))
        assertEquals(emptyList<SlashCommand>(), matchingCommands("/compact", commands))
        assertEquals(emptyList<SlashCommand>(), matchingCommands("hello", commands))
    }

    @Test
    fun the_folder_above() {
        assertEquals("/home", parentFolder("/home/u"))
        assertEquals("/home", parentFolder("/home/u/"))
        assertEquals("/", parentFolder("/home"))
        assertEquals("/", parentFolder("/"))
    }
}
