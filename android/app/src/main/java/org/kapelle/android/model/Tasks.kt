package org.kapelle.android.model

import org.kapelle.android.protocol.Item
import org.kapelle.android.protocol.ItemBody

/** How a task handed to another agent is, in the words of its row. */
enum class TaskState(val words: String) {
    Waiting("waiting for you"),
    Running("running"),
    Done("done"),
    Failed("failed"),
    Stopped("stopped"),
}

/** A task an agent of `thread`'s parent handed to another agent: a thread of its own. */
data class Task(val thread: String, val state: TaskState)

/** The background strip's word for one that asks the user something. */
const val NEEDS_USER = "needs the user"

/** The tasks the agent of `parent` handed out, by the tool call that started each. */
fun HostState.tasksOf(parent: String): Map<String, Task> = buildMap {
    for (view in threads) {
        val link = view.task?.takeIf { it.parent == parent } ?: continue
        val state = when {
            view.needsUser -> TaskState.Waiting
            view.state == "working" -> TaskState.Running
            link.ended == "done" -> TaskState.Done
            link.ended == "failed" -> TaskState.Failed
            else -> TaskState.Stopped
        }
        put(link.item ?: continue, Task(view.id, state))
    }
}

/** What waits for the user under the call `call`, its subagents' included: asked under its row even while that is closed. */
fun asksUnder(call: String, childrenOf: (String) -> List<Item>): List<Item> = childrenOf(call).flatMap { item ->
    when (val body = item.body) {
        is ItemBody.Approval -> if (body.state == "pending") listOf(item) else emptyList()
        is ItemBody.QuestionBody -> if (body.state == "pending") listOf(item) else emptyList()
        is ItemBody.ToolCall -> asksUnder(item.id, childrenOf)
        else -> emptyList()
    }
}
