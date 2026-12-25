package org.kapelle.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.kapelle.android.model.besides
import org.kapelle.android.model.stillWaiting
import org.kapelle.android.model.ChatState
import org.kapelle.android.model.EditDraft
import org.kapelle.android.model.EditedFile
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostState
import org.kapelle.android.model.apply
import org.kapelle.android.model.canReview
import org.kapelle.android.model.changeOf
import org.kapelle.android.model.linesPutIn
import org.kapelle.android.model.nearDiff
import org.kapelle.android.model.reviews
import org.kapelle.android.model.reviewsOf
import org.kapelle.android.model.withoutTwice
import org.kapelle.android.protocol.Commands
import org.kapelle.android.protocol.EditAsked
import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.ItemBody
import org.kapelle.android.protocol.Message
import org.kapelle.android.protocol.ModelChoice
import org.kapelle.android.protocol.Project
import org.kapelle.android.protocol.ProviderInfo
import org.kapelle.android.protocol.ThreadView

class ReviewTest {
    private val t = "6f1c0f3e-0000-4000-8000-000000000001"

    private fun event(json: String) = (Message.parse("""{"event":$json}""") as Message.EventMessage).event

    private val call = Item(id = "call", thread = t, body = ItemBody.ToolCall(tool = "fileChange"))

    private fun ask(state: String = "pending", edit: EditAsked = EditAsked(call = "call", path = "a.rs")) =
        Item(id = "ask", thread = t, body = ItemBody.Approval("Edit", "{}", state, edit))

    private fun proposal(stale: Boolean, kind: String = "text", why: String = "") =
        event("""{"type":"proposal","thread":"$t","item":"ask","stale":$stale,"body":${if (kind == "text") """{"kind":"text","before":"a\n","after":"b\n","firstLine":0}""" else """{"kind":"none","why":"$why"}"""}}""") as Event.Proposal

    @Test
    fun an_edit_under_review_reads_and_its_answers_are_written_as_kapelle_reads_them() {
        val added = event(
            """{"type":"itemAdded","item":{"id":"ask","thread":"$t","parent":null,"createdAt":5,"updatedAt":5,"body":{"kind":"approval","request":"r","tool":"Edit","summary":"{}","state":"pending",
            "edit":{"call":"call","path":"src/a.rs","diff":"-a\n+b","added":1,"removed":1,"editable":true,"changed":false}}}}""",
        ) as Event.ItemAdded
        assertEquals(EditAsked("call", "src/a.rs", "-a\n+b", 1, 1, editable = true), (added.item.body as ItemBody.Approval).edit)
        assertEquals("""{"type":"setReviewEdits","thread":"$t","on":true}""", Commands.setReviewEdits(t, true).toString())
        assertEquals("""{"type":"readProposal","thread":"$t","item":"ask"}""", Commands.readProposal(t, "ask").toString())
        assertEquals("""{"type":"answerEdit","thread":"$t","item":"ask","answer":{"kind":"accept"}}""", Commands.acceptEdit(t, "ask").toString())
        assertEquals("""{"type":"answerEdit","thread":"$t","item":"ask","answer":{"kind":"acceptRest"}}""", Commands.acceptRest(t, "ask").toString())
        assertEquals("""{"type":"answerEdit","thread":"$t","item":"ask","answer":{"kind":"text","text":"c\n","before":"a\n"}}""", Commands.landEdit(t, "ask", "c\n", "a\n").toString())
        assertEquals("""{"type":"answerEdit","thread":"$t","item":"ask","answer":{"kind":"reject","why":"no"}}""", Commands.rejectEdit(t, "ask", "no").toString())
    }

    @Test
    fun an_edit_shows_once() {
        // Its card while it waits, its call's row after.
        assertEquals(listOf("ask"), withoutTwice(listOf(call, ask())).map { it.id })
        assertEquals(listOf("call"), withoutTwice(listOf(call, ask("allowed"))).map { it.id })
        assertEquals(setOf("call"), reviewsOf(listOf(call, ask())).keys)
        // A call further back than what was read: the card stays.
        assertEquals(listOf("ask"), withoutTwice(listOf(ask("denied"))).map { it.id })
    }

    @Test
    fun a_proposal_is_taken_only_where_it_was_asked_for() {
        val asked = EditDraft(editing = true)
        val shown = asked.take(proposal(stale = false))
        assertEquals(EditedFile("a\n", "b\n", 0), shown.file)
        // Again, or for someone else: what is shown stays.
        assertEquals(shown, shown.take(proposal(stale = false)))
        assertEquals(shown, shown.take(proposal(stale = true)))
        // The file changed under what was typed: that is kept, and can't land until the file is taken as it is.
        val stale = shown.copy(typed = "mine\n").take(proposal(stale = true))
        assertTrue(stale.stuck)
        assertEquals("mine\n", stale.typed)
        val taken = stale.takeNow()
        assertFalse(taken.stuck)
        assertNull(taken.typed)
        // One that can't be shown closes the editor and says why.
        val not = asked.take(proposal(stale = false, kind = "none", why = "Not text."))
        assertEquals("Not text." to false, not.whyNot to not.editing)
    }

    @Test
    fun an_answered_edits_draft_goes_and_anothers_proposal_makes_none() {
        val state = HostState(Host("h", "k"), chat = ChatState(t, loaded = true, items = listOf(call, ask())), edits = mapOf("ask" to EditDraft(typed = "x"), "other" to EditDraft()))
        assertEquals(setOf("other"), state.apply(Event.ItemChanged(ask("allowed"))).edits.keys)
        assertEquals(setOf("other"), state.apply(Event.ThreadOpened(t, listOf(call, ask("cancelled")))).edits.keys)
        assertEquals(state.edits, state.apply(Event.ItemChanged(ask())).edits)
        assertEquals(emptyMap<String, EditDraft>(), state.copy(edits = emptyMap()).apply(proposal(stale = false)).edits)
    }

    @Test
    fun edits_are_reviewed_where_the_agent_and_the_project_allow_it() {
        fun state(provider: String, project: Project) = HostState(
            Host("h", "k"),
            here = "m",
            projects = listOf(project),
            threads = listOf(ThreadView(id = t, project = "p", title = "x", model = ModelChoice(provider, "x"), permissionMode = "ask", state = "active", reviewEdits = true)),
            providers = listOf(ProviderInfo("claude", "Claude", reviewsEdits = true), ProviderInfo("codex", "Codex")),
        )
        val here = Project(id = "p", machine = "m", title = "p")
        assertTrue(state("claude", here).canReview(t))
        assertTrue(state("claude", here).reviews(t))
        assertFalse(state("codex", here).canReview(t))
        assertFalse(state("claude", here.copy(machine = "pc")).canReview(t))
        assertFalse(state("claude", here.copy(screen = true)).canReview(t))
        // A Kapelle that reviews what goes through its own tools says so.
        val everywhere = { project: Project -> state("claude", project).copy(providers = listOf(ProviderInfo("claude", "Claude", reviewsEdits = true, reviewsEverywhere = true))) }
        assertTrue(everywhere(here.copy(machine = "pc")).canReview(t))
        assertTrue(everywhere(here.copy(screen = true)).canReview(t))
        // A thread not made yet: as it was turned on here.
        assertTrue(state("claude", here).copy(reviewNew = setOf("new")).reviews("new"))
    }

    @Test
    fun a_file_read_before_isnt_shown_for_a_card_that_says_something_else_now() {
        val read = EditDraft(file = EditedFile("a\n", "b\n", 0), editing = true)
        assertEquals(EditDraft(), mapOf("ask" to read).stillWaiting(listOf(ask()))["ask"])
        val typed = read.copy(typed = "mine")
        assertEquals(typed, mapOf("ask" to typed).stillWaiting(listOf(ask()))["ask"])
    }

    @Test
    fun the_rest_leaves_what_the_user_is_changing() {
        val items = listOf("a", "b", "c", "d").map { ask().copy(id = it) }
        val drafts = mapOf("b" to EditDraft(typed = "mine"), "c" to EditDraft(why = ""))
        assertEquals(listOf("c", "d"), items.besides("a", drafts))
        assertEquals(emptyList<String>(), listOf(ask(state = "allowed")).besides("a", emptyMap()))
    }

    @Test
    fun a_diff_is_cut_to_what_is_near_its_changes_as_the_hosts() {
        val diff = " 1\n 2\n 3\n-4\n+four\n 5\n 6\n 7\n 8\n 9\n+ten\n 11"
        assertEquals(" 2\n 3\n-4\n+four\n 5\n 6\n@@\n 8\n 9\n+ten\n 11", nearDiff(diff, 2))
        assertEquals("", nearDiff(" same", 2))
        assertEquals("", nearDiff("", 2))
        assertEquals(setOf(3, 9), linesPutIn(diff))
        assertEquals(" a\n-b\n+c", changeOf("""{"Path":"a","Target":"a\nb","Replacement":"a\nc"}""")!!.diff)
        // What the user made of an edit is its diff.
        assertEquals("-a\n+mine", changeOf("""{"file_path":"a","old_string":"a","new_string":"b","landed":"-a\n+mine"}""")!!.diff)
    }
}
