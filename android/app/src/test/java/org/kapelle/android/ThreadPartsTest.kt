package org.kapelle.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.kapelle.android.model.ChatState
import org.kapelle.android.model.Host
import org.kapelle.android.model.HostState
import org.kapelle.android.model.apply
import org.kapelle.android.model.rowsOf
import org.kapelle.android.model.versionAtLeast
import org.kapelle.android.protocol.Commands
import org.kapelle.android.protocol.Event
import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.ItemBody
import org.kapelle.android.protocol.Message

/** A long thread comes a part at a time: its last rows, then earlier ones as they are scrolled to. */
class ThreadPartsTest {
    private val t = "6f1c0f3e-0000-4000-8000-000000000001"

    private fun event(json: String) = (Message.parse("""{"event":$json}""") as Message.EventMessage).event

    private fun item(id: String, parent: String? = null) = Item(id = id, thread = t, parent = parent, body = ItemBody.Notice("n"))

    private fun open(chat: ChatState) = HostState(host = Host(name = "h", key = "k", direct = emptyList(), relay = null), chat = chat)

    @Test
    fun the_parts_read_and_are_asked_for() {
        val opened = event("""{"type":"threadOpened","thread":"$t","items":[],"queue":[],"earlier":true}""") as Event.ThreadOpened
        assertTrue(opened.earlier)
        // From a host before 0.8.10, which doesn't say.
        assertFalse((event("""{"type":"threadOpened","thread":"$t","items":[],"queue":[]}""") as Event.ThreadOpened).earlier)
        val read = event("""{"type":"itemsRead","thread":"$t","items":[{"id":"a","thread":"$t","parent":null,"createdAt":1,"updatedAt":1,"body":{"kind":"notice","text":"n"}}],"earlier":false}""") as Event.ItemsRead
        assertEquals("a", read.items.single().id)
        assertEquals("""{"type":"openThreadEnd","thread":"$t","rows":150}""", Commands.openThreadEnd(t, 150).toString())
        assertEquals("""{"type":"readItems","thread":"$t","before":"a","rows":150}""", Commands.readItems(t, "a", 150).toString())
        assertEquals("""{"type":"readItems","thread":"$t","rows":40}""", Commands.readItems(t, null, 40).toString())
    }

    @Test
    fun earlier_rows_go_before_the_shown_ones_once_asked_for() {
        val shown = open(ChatState(t, loaded = true, items = listOf(item("c"), item("d")), earlier = true))
        val read = Event.ItemsRead(t, listOf(item("a"), item("b"), item("c")), earlier = false)
        // Not asked for (a notification's read): the chat stays.
        assertEquals(shown, shown.apply(read))
        val after = shown.copy(chat = shown.chat!!.copy(readingEarlier = true)).apply(read).chat!!
        assertEquals(listOf("a", "b", "c", "d"), after.items.map { it.id })
        assertFalse(after.earlier)
        assertFalse(after.readingEarlier)
        // Opening it again starts from its end.
        val again = shown.copy(chat = after.copy(readingEarlier = true)).apply(Event.ThreadOpened(t, listOf(item("d")), earlier = true)).chat!!
        assertEquals(listOf("d"), again.items.map { it.id })
        assertTrue(again.earlier)
        assertFalse(again.readingEarlier)
    }

    @Test
    fun rows_are_items_with_no_parent_among_them() {
        assertEquals(listOf("a", "c"), rowsOf(listOf(item("a"), item("b", parent = "a"), item("c", parent = "gone"))).map { it.id })
    }

    @Test
    fun newer_hosts_are_told_apart() {
        assertTrue(versionAtLeast("0.8.10", "0.8.10"))
        assertTrue(versionAtLeast("0.8.11+20261216.gabc", "0.8.10"))
        assertTrue(versionAtLeast("0.9.0", "0.8.10"))
        assertTrue(versionAtLeast("0.8.10-demo", "0.8.10"))
        assertFalse(versionAtLeast("0.8.9", "0.8.10"))
        assertFalse(versionAtLeast("0.7.12", "0.8.10"))
    }
}
