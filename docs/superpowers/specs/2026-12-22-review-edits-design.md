# Kapelle: reviewing an agent's edits before they land

Date: 2026-12-22 · Status: approved by the user. On 2026-12-25 the user asked for the first two
non-goals too: `../plans/2026-12-25-gaps.md` says how they are done, and NOTES.md ("The gaps closed")
what was seen.

## Intent

The user works in small steps: a small change by the agent, their own edits to it, and again. All
their threads run in Full access, so every edit is on the disk before they see it, and they fix it
afterwards. They want a toggle, usable in Full access too, that holds each edit until they have
seen it and changed it as they like, so that what lands is already theirs and the agent goes on
from that.

## Goals

- **A toggle, "Review edits"**, in the composer beside the permission mode, for each thread. It
  can be turned on and off at any time, in the middle of a turn too: it counts from the agent's
  next edit. It is kept with the thread. Off unless turned on.
- **Full access otherwise.** With it on in Full access, only edits to files in the thread's folder
  wait. Commands, reads, web, tools and edits elsewhere (the agent's memory, temporary files) run
  unasked, as before.
- **A card for each edit**, in the chat where approvals show: the file, lines added and removed,
  the diff, and four buttons:
  - **Accept**: it lands as the agent wrote it.
  - **Edit**: the diff turns into an editor of the whole file with the agent's change in it, at
    the first changed line, changed lines tinted. Anything in the file can be changed. Accept then
    lands that text; Back returns to the diff, which then shows the typed version, and Accept there
    lands that too.
  - Once something was typed, Accept is **Accept my version**, and **Claude's version** drops what
    was typed.
  - **Reject**: with a field for why, which may be left empty. Nothing lands; the agent is told.
  - **Accept the rest of this turn**: this edit and those after it land unasked until the agent is
    done, its subagents too, or the user sends a message. The toggle stays on.
- **Answered, the card is one line**, as a tool's row: the file, EDITED, ACCEPTED or REJECTED, and
  the counts; opened, what landed. (From the mockup of 2026-12-23, which the user approved: the
  whole diff took half the window.)
- **The agent builds on what the user left**, not on what it wrote.
- **Waiting looks like waiting**: the sidebar's waiting state and the notification, saying
  "Asks to change src/find.rs".

## Non-goals

- Codex and Antigravity. Codex's own approvals take only yes or no. Later, if this proves itself.
- Projects whose agent works through Kapelle's own tools: those on another computer over ssh, and
  those here that open their programs on an invisible screen. Later.
- Catching files changed by shell commands. Kapelle already tells agents to edit with their edit
  tools, not `sed`; one that doesn't isn't held or flagged.
- Reviewing a whole turn at its end, language servers, and editing files that no agent is changing.

## Must not happen

- An edit landing that the user rejected, or typed text lost: by scrolling, by opening another
  thread, by an answer that couldn't be used.
- Writing over a change someone else made to the file while the card waited.
- Any difference for a thread with the toggle off: an edit that asks there, in Ask, shows today's
  card with Allow and Deny.

## Approaches

1. **Claude Code's own permission request, one edit at a time.** Kapelle answers it with the
   changed input; Claude Code writes the file and tells the model that the user changed it.
   **Picked by the user**, over 2: the agent builds on each correction at once. The cost is that it
   waits at each edit, hence "Accept the rest of this turn".
2. The agent works in a separate copy and the whole turn is reviewed at its end. Fewer
   interruptions, but the agent builds on what the user would have changed, and it is more to
   build.
3. A `PreToolUse` hook that holds the call. It needs no change of mode, but it is a process per
   edit with a timeout of its own, and nothing shows that the model would be told of the change.
   Not tried.

## What was tried (Claude Code 2.1.355, Haiku, 2026-12-22)

| Tried | Seen |
|---|---|
| `set_permission_mode` `default` to a session started with `bypassPermissions`, mid-turn | The next `Edit` asks (`can_use_tool`) |
| … and back to `bypassPermissions` | The next `Edit` doesn't ask |
| Answering `allow` with `new_string` changed | The changed text lands; the result says "The user modified your proposed changes before accepting them."; `userModified: true` |
| `old_string` the whole file, `new_string` the whole new file | Lands, changes far from the agent's lines too |
| `Write` with `content` changed | The same, "modified your proposed content" |
| The whole file replaced, in a file with `\r\n` | With `\n` in both strings it lands, the file's `\r\n` kept; with `\r\n` in them, "String not found in file" |
| `Write` over a file with `\r\n`, the agent's content having `\n` | It lands as sent: the file's `\r\n` are lost, whether the input was changed or not |
| Answering unchanged | `userModified: false`, no such words |
| Denying with a message | The message is the tool's result; the model did as it said |
| Two `Edit`s in one message | The second is asked only once the first is answered |
| A subagent's `Edit` | Asks, with `agent_id` |

Told that its edit was modified, the model read the file again by itself in both runs where it was
free to. In one it reported the user's change as something gone wrong, though it left it alone.

## How it is built (decided)

- **The mode.** A session is started as now. With the toggle on, Kapelle sends it
  `set_permission_mode` `default`, at its start or when the toggle is turned on; off, the mode the
  thread is in. The toggle isn't part of what a session was `started_with`: it never restarts one.
  If Claude Code refuses the change, the toggle goes back and the chat says why. With it goes a rule
  to ask before edits (`apply_flag_settings`), or the user's own rules that allow them would let
  them by (tried live 2026-12-23).
- **What waits.** `allow_unasked` (`service/machine_sessions.rs`) is where a request is answered
  without the user. In Full access with the toggle on it allows everything but `Edit`, `Write` and
  `NotebookEdit` of a file in the thread's folder (symlinks resolved). In Accept edits those three
  wait too, and the rest asks as `default` does. In Ask the same edits ask as before, with the new
  card. `NotebookEdit` has no Edit button. An edit outside the folder that asks anyway (Accept
  edits, Ask) shows today's card.
- **The rest of the turn** is a flag of the thread, in memory. It goes when the thread is at rest
  (`Live::in_turn` says no: a subagent still working in the background counts as the turn), when it
  is stopped, and with the user's next message.
- **The proposal** isn't stored. The service keeps the request's input while it waits. The window
  asks for it by item and gets the file's text now, the text with the change made, and the first
  changed line; or why there is none (`old_string` isn't there or is there more than once, not
  UTF-8, over the reader's limit): then the card offers Accept and Reject only. Making the change
  is a pure function in the core, with Claude Code's rules (`replace_all`, a `Write` of a new file).
- **Answering.** The window sends the whole text it wants. The service:
  1. reads the file again. If it isn't the text the proposal was made from, nothing is answered:
     the card says that the file changed, keeps what was typed, and offers to show the agent's
     change on the file as it is now.
  2. finds the text to be the agent's: answers with the input untouched.
  3. finds it to be the file as it is: answers as a rejection, "The user kept the file as it was."
     (an `Edit` that changes nothing is an error).
  4. else answers with `old_string` the whole file and `new_string` the text, without
     `replace_all`; for a `Write`, `content`.
- **Line endings.** The window's text has `\n`. For an `Edit`, Claude Code matches with `\n` and puts
  a file's `\r\n` back itself: both texts are sent with `\n`. A `Write` is saved as sent: changed by
  the user, over a file with `\r\n`, its content is sent with `\r\n` (tried live 2026-12-23: they are
  kept); accepted as it is, it lands as the agent wrote it. A file with both kinds of line
  ending has no Edit button.
- **Telling the agent.** A line in Kapelle's prompt for every Claude session, as the toggle can be
  turned on long after it started: the user may change an edit before it lands; when a result says
  so, that is what they want: read the file again and build on it, and don't put yours back.
- **The record.** The approval item keeps its states and gains, optionally, that the user changed
  it: the row then says EDITED. The tool's own row must show what landed. Today it draws its diff
  from the agent's input, which would be the wrong one: when the result says `userModified`, the
  row keeps the result's `structuredPatch` and draws that. No schema change; what is added is
  optional, so an older window shows the plain card with Allow and Deny.
- **Who is offered it.** Agents say in their provider's details whether their edits can be
  reviewed; absent, no. The composer shows the toggle only then, and not for a project whose agent
  works through Kapelle's own tools. The phone keeps Allow and Deny.
- **Tasks the agent hands on** (`delegate_task`) work in the same folder. One to Claude takes the
  toggle from its parent. One to an agent whose edits can't be reviewed (Codex, Antigravity) is
  **refused while the toggle is on** (the user's decision): the call fails, saying that the user is
  reviewing edits in this thread, that this agent's can't be, and to do it itself or hand it to
  Claude. A task already running when the toggle is turned on goes on; the toggle is about what
  comes next.
- **What was typed** is kept by the window for each waiting item, until it is answered or
  cancelled. It isn't kept when Kapelle quits (the request doesn't outlive that either).
- **The editor** is zax's `code_editor`, with line tints added to it; colours from zeditor's
  `syntax.rs`, copied. No shared crate until a third user of it appears.
- **Toggle turned off while an edit waits:** that one still waits.

## Tests

- Pure: the change made as Claude Code makes it; the four ways of answering.
- The service with the stand-in agent: what waits and what doesn't, by mode, tool and folder; the
  toggle mid-turn; the rest of the turn, with a background subagent; a file changed while it waits; Stop while it
  waits; a delegated task.
- The window: typed text kept through scrolling and another thread; keys go to the editor.
- Live, run by hand as the others: each row of the table above.

## Left to the builder

- The look of the card within the chat's cards, and how tall the editor is.
- Names, and the words of messages but for those quoted here.
- Keys for the buttons, if any are free in the chat.
- How changed lines are found as the user types, if it stays quick in a long file.
