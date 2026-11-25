# Kapelle: a usability pass on stage 1

Date: 2026-11-25 · Status: built (the user asked to build it straight from this document)

## Intent

Stage 1 works, but a thread and the sidebar are hard to read at a glance.
This pass fixes that for Kapelle's one user, before the next stage (remote
projects) starts. It is nine changes, to the window and to the Claude adapter:

1. A context meter for the open thread.
2. Clear separation between the user's messages and Claude's, and between
   one turn and the next.
3. Clear separation between Claude's work (thinking, tool calls, what it
   says on the way) and its answer.
4. Working threads show which project they belong to.
5. A slash-command menu in the composer, like Claude Code's or T3 Code's,
   whose commands really run.
6. Procedural icons for projects, which also serve 4.
7. Images on the user's disk that an agent puts in its Markdown are
   shown in the thread.
8. A font size setting.
9. Running subagents pinned in one fixed place until they finish, as in
   T3 Code.

The look of 1, 2, 3 and 4/6 was chosen by the user from mockups (in
`.superpowers/brainstorm/`, not committed); the sketches below stand in
for them.

## Goals

As listed above, each described in its own section below.

## Non-goals

- **HTML previews in the chat** (T3 Code has them). Parked by the user:
  anything shown inside the window needs QtWebEngine, a whole Chromium,
  which cuts against why Kapelle exists. When it comes back, the
  favoured shape is a preview window in its own process (Kapelle never
  loads Chromium; memory is spent only while a preview is open), or
  handing the file to the browser.
- **Saving images.** Kapelle stores no image data, copies no files, and
  doesn't show images that exist only inside a tool result (a screenshot
  from an MCP tool, the picture returned by `Read` on a PNG). Only
  images already on disk that the agent links in Markdown are shown.
  *(The user ruled this out.)*
- Keyboard shortcuts for the font size; a slash menu anywhere but the
  start of a message; slash commands of Kapelle's own beyond those named
  below.

## Anti-goals

Stage 1's stand, and these in particular:

- **Never fetch anything from the network to show it.** A Markdown image
  with a web address stays a link, as today.
- **Never let Claude Code's state drift from what Kapelle shows.** A
  command that changes the model, effort, session or title goes through
  Kapelle, not around it.
- **No jumping thread.** The work panel and the meter must not make
  streaming rows reflow more than the content itself does.

## Approaches

The only how-choices with real alternatives:

- **Where Claude's in-progress text goes** (3). (a) *Chosen by the user:*
  the newest text of a turn is drawn as the answer, outside the work
  panel; when a tool call or reasoning follows it, it moves into the
  panel. Texts that move are usually one line ("Let me check…"), so the
  jump is small. (b) Everything in the panel until the turn ends, then
  the answer comes out: never wrong, but the whole reply jumps at the
  end and is dimmed while it streams.
- **Images** (7). (a) *Chosen by the user:* only Markdown images whose
  file is on disk, read when shown. (b) Rejected: keeping a copy of every
  image an agent views, in a folder beside the database.
- **Slash commands** (5). (a) *Chosen:* send the command as the user's
  message text, which Claude Code runs in headless mode (verified below),
  and handle the few that change state Kapelle owns itself. (b) Rejected:
  a menu of Kapelle's own commands only.
- **Self-started turns** (3). (a) *Chosen:* stored as their own turns,
  so Claude's reply before a subagent finished stays its answer. (b)
  Rejected: one turn per user message; simpler, but that reply would
  drop into the panel when the next turn works.
- **Project icons** (6). Letter tiles were chosen over identicons and
  shape-and-colour icons.
- **Context meter** (1). A bar with the numbers beside Send was chosen
  over a ring beside Send and a line under the title.

## 1. The context meter

```
│ [ message, in Markdown…                                         ] │
│ Opus · high ▾   Full access ▾        ▓▓▓░░░░░ 62k / 200k   Send ⏎ │
```

- A short bar and "used / window" in the composer's row, left of Stop and
  Send. Normal: the palette's disabled text colour. Past 70%: the
  neutral (warning) colour; past 90%: the negative colour. Hovering shows
  the exact numbers ("Context: 61,812 of 200,000 tokens (31%)").
- Hidden until the thread has a number, i.e. before its first turn ends.
- **Where the numbers come from** (Claude Code 2.1.332, checked in the
  recordings under `crates/core/tests/fixtures/claude/`):
  - *Used* is the last top-level `assistant` message's `usage`:
    `input_tokens + cache_read_input_tokens + cache_creation_input_tokens
    + output_tokens`. Messages with a `parent_tool_use_id` (subagents)
    and synthetic ones (`model: "<synthetic>"`, all zeros: what a local
    command like `/context` answers with) are skipped.
  - *Window* is `result.modelUsage[<model>].contextWindow` (1,000,000 for
    Haiku 5.5 in the recordings), taken from the model the turn used.
- The adapter reports it as a provider-neutral event (used, window); the
  thread stores the latest pair so the meter shows when an old thread is
  opened. After `/compact` the meter is stale until the next turn reports;
  that's accepted.

## 2. Telling messages apart

```
──────────────────────── 14:02 ────────────────────────
┃ You                                   (grey stripe)
┃ the member list jumps when I scroll fast. can you look?
┃ Claude                                (accent stripe)
┃ ┌───────────────────────────────────────────────┐
┃ │ ▸ Thinking                                    │
┃ │ ▸ src/ui.rs                                 ✓ │
┃ │ ▸ src/discord/service.rs           +12 −3   ✓ │
┃ └───────────────────────────────────────────────┘
┃ Fixed. The cause was paging: …
──────────────────────── 14:05 ────────────────────────
┃ You
┃ nice, run the tests
```

- **A stripe down each message,** its whole height: the user's in a quiet
  colour (the palette's disabled text colour), Claude's in the highlight
  colour. The stripe runs through every row of the message: its
  speaker row, text, code, tool rows, work panel, questions, approvals.
  The "You" / "Claude" labels stay.
- **A hairline between turns,** with the turn's start time in the
  middle (`14:02`; `Mon 14:02` within the week; `24 Nov 14:02` before
  that): the user's message's time, or for a turn Claude Code started by
  itself, when it started (see 3). There is no line before the first
  turn.
- Subagent rows (depth > 0) sit inside their parent's stripe; they get no
  stripe of their own.
- Queued messages, errors and notices sit outside the stripes, as now.

## 3. Claude's work and its answer

- **Turns.** A turn begins at each user message, and also when Claude
  Code starts one by itself (after background subagents finish, it
  starts the next turn with no user message). The adapter reports both
  kinds of start, and each is stored, so that old threads lay out the
  same way: a self-started turn becomes a small item of its own (a
  "turn" marker holding its start time); a user message marks its turn
  as it does now. Threads stored before this change have no markers and
  are read as one turn per user message. *(My call: the reviewer found
  that without this, a long reply Claude gave before its subagents
  finished would drop into the next turn's panel.)*
- **Work** is everything Claude produces in a turn before its answer:
  reasoning rows, tool rows (with what is opened under them), and
  assistant texts that were followed by more work. **The answer** is the
  last assistant text of the turn.
- The work's rows are drawn on a sunken panel: the palette's alternate
  background (in the user's Gruvbox, `#1d2021` on `#282828`), rounded
  corners at its first and last row, the text one step smaller and in
  the disabled text colour. Assistant texts inside the panel are italic.
  The answer is outside, at full size and colour.
- Consecutive work rows form one panel. A turn where Claude talks, works,
  talks and works again has one panel: the talk in between was followed
  by work, so it is work.
- **While a turn runs** (chosen by the user): the newest assistant text
  is drawn as the answer until reasoning or a tool call follows it; then
  it joins the panel.
- **When the turn ends** (chosen by the user): if work followed the last
  text (a to-do update, a last `git status`), that text comes back out
  of the panel as the answer, where it is; the work after it is a small
  panel of its own below it. *(Built this way rather than moving the
  answer below that work, as first written: rows stay in the order things
  happened, and nothing but the answer's own look changes.)* This is the
  one change at the end of a turn, and only in turns where it happens.
  The view learns that a turn ended from `ThreadView.turn_running`
  (background work alone doesn't count), which the window hands it.
- **Questions and approvals** break the panel: they are drawn at full
  size, since they need the user, and the work after them starts a new
  panel. A question begins the agent's message like anything it says
  (the "Claude" label above it when it follows the user's message). The assistant text right before a question or approval (what
  introduces it) is also drawn at full size, like an answer.
- A turn with no assistant text (stopped, failed, only tool calls) is a
  panel and whatever note ended it.
- Reasoning still opens only when it has text (on this setup it never
  does).

## 4 and 6. Project icons and the working shelf

```
WORKING
 [Q] Fix member list paging        ◐
     qtcord
 [S] Perf pass on the fuel model   ?
     simulator
───────────────
▾ [Q] qtcord                       +
      Voice echo
▸ [K] kapelle                      +
```

- **A letter tile** for every project: the first letter of its title,
  upper-cased, dark text on a coloured rounded square, at small icon
  size. It replaces the `folder` icon on project rows.
- **Its colour** is chosen when the project is added: the one used by
  the fewest projects so far, ties broken by the order of the list, and
  stored with the project. Existing projects get theirs on first start,
  in the order they were added. "Change colour" in the project's menu
  picks another from the same set.
- **The colour set:** eight hues (red, orange, yellow, green, teal, blue,
  purple, pink), each with its lightness set from the window background
  so that it reads on light and dark themes alike. *(My call. This is
  the first colour Kapelle picks itself outside the highlighting themes,
  which the core design avoided. The palette's own named colours are too
  few (positive, negative, neutral, link, visited, highlight) and repeat
  meanings that are already taken.)*
- **Working threads** carry their project's tile, and their project's
  title in small, dim text under their own title, so each working row is
  two lines.

## 5. The slash-command menu

```
│ ┌──────────────────────────────────────────────────────┐ │
│ │ /compact   <custom instructions>  Free up context by…│ │
│ │ /context                          Show current conte…│ │
│ │ /code-review  [low|…] [<pr#>…]    Review the current…│ │
│ └──────────────────────────────────────────────────────┘ │
│ [ /co▍                                                 ] │
```

- **The list** comes from Claude Code's `initialize` reply: `commands`,
  each with `name`, `description` and `argumentHint` (verified on
  2.1.332: 78 commands here, with built-ins, the user's skills and
  plugins' commands together). It depends on the folder (a project's
  `.claude/commands` and skills), so it is fetched per project with an
  `initialize`-only run in the project's folder (about a second, no
  tokens), when a thread of that project is first opened in a run of
  Kapelle, and kept in memory. The `system/init` of a live session also
  carries `slash_commands` and refreshes the names.
- **The menu** opens above the composer when the message starts with `/`
  and the cursor is in that first word. Typing filters it (by name,
  prefix matches first, then anywhere in the name). Up/Down move, Tab or
  Enter puts `/name ` into the composer, Esc closes it. Enter on a
  command that takes no argument hint sends it at once. Each line shows
  the name, the argument hint, and the description cut to one line.
- **Running them.** The message goes to Claude Code as ordinary text.
  Verified: `/context` sent as a user message in stream-json mode ran,
  answered with a synthetic `assistant` message holding its Markdown
  report and a `result` with `num_turns: 0` and $0 cost. Skills and
  prompt commands become normal turns. The answer of a local command is
  shown like any reply.
- **Kapelle runs these itself** instead of sending them, so its own state
  stays true:
  - `/model <name>` and `/effort <level>`: set the composer's pickers
    (the change applies to the next message, as a picker change does);
    without an argument, open the model picker.
  - `/clear`: start a new thread in the same project (Kapelle's
    equivalent: a fresh session, the old thread kept).
  - `/rename <title>`: rename the thread, as a hand edit.
  Any other command that turns out to change state behind Kapelle's back
  joins this list when found; the builder checks `/fast`, `/compact`
  (should just work; the meter catches up on the next turn) and
  `/output-style`.

## 7. Images in the thread

- A Markdown image whose address is a path on disk (absolute, `file://`,
  or relative to the project's folder) is shown as an image in its own
  row, scaled down to the column's width and to at most about 24 lines'
  height, never up. Its description (alt text) is the tooltip. Clicking
  it opens it in the system's image viewer.
- Web addresses (`http:`, `https:`, `data:` and anything else) stay links,
  as today.
- **Read by the service,** like the reader's files, so it works for
  remote projects later: the interface asks, the service reads the file
  (up to 20 MiB; formats Qt can decode) and hands the bytes back. A
  missing or unreadable file shows a one-line note with the path instead
  of the image. Nothing is cached on disk.
- **Telling the agent.** Claude Code doesn't know it can do this. Every
  session gets one line through `--append-system-prompt`: "Kapelle shows
  images from this computer's disk when you put them in your reply as
  Markdown images with their file path, e.g. `![what it shows](/path/to/file.png)`."
  *(My call. It adds to the user's setup and replaces nothing; the remote
  projects design appends its own text the same way.)*

## 8. Font size

- Settings gains "Text": a switch "Use the system's text size" (on by
  default) and a point size from 7 to 24, applied at once.
- It sets the size of the chat (text, code, tool rows, details), the
  composer and the reader. The sidebar, tool bars, buttons and menus keep
  the system's size. Code and the smaller texts (work panel, details,
  the meter) keep their size relative to it.
- Stored in `config.json` as `textSize` (null: follow the system).

## 9. Running subagents, pinned

```
│ … the chat …                                                      │
│───────────────────────────────────────────────────────────────────│
│ ◐ Explore · Find where pages are fetched      Grep   1:12         │
│ ◐ general-purpose · Run the perf pass         Bash   0:40         │
│───────────────────────────────────────────────────────────────────│
│ [ message, in Markdown…                                         ] │
```

- **A strip between the chat and the composer** lists every subagent of
  the open thread that is still running, one line each: a spinner, its
  kind (`subagent_type`) and description, the tool it used last, and how
  long it has run. It shows from the moment one starts and is gone when
  the last one finishes; it never scrolls with the chat. *(The user
  asked for this after T3 Code; the exact place is my call: by the
  composer, where the eye already goes while waiting.)*
- Clicking a line scrolls the chat to that subagent's row and opens it.
- **The data** (Claude Code 2.1.332, `docs/research/` and the `subagent`
  recording): `system/background_tasks_changed` lists the running tasks
  (`task_id`, `task_type`, `subagent_type`, `description`);
  `system/task_started` ties a task to its `Agent` call (`tool_use_id`);
  `system/task_progress` reports its last tool; an empty list means all
  are done. The adapter turns these into provider-neutral events
  (background work started, progressed, finished); the service keeps the
  list per thread and hands it to the window with the thread.
- Background commands (`task_type` other than `local_agent`, a `Bash`
  run in the background) are listed the same way, with the command as
  their description. *(My call: they come in the same list and are the
  other reason a thread stays working after its turn ends.)*
- The list lives only while the process does; if Kapelle restarts or the
  process dies, it is empty (Claude Code doesn't carry background work
  over either).
- Elapsed time ticks once a second while the strip shows; no timer runs
  otherwise.

## Constraints

- qtbridge's 15-field limit on a model row: the chat row's new facts
  (stripe owner, turn time, panel position) go in `extra` or replace
  fields; the sidebar row's (project colour, project title) likewise.
- The view's rule that a change re-renders only its group: the answer
  moving into the panel changes the rows of one turn, which may span
  several groups; it must stay a small set of row changes, not a reset.
- Commands and events stay plain serde data (stage 6 rule); images
  travel as bytes in an event like file contents do.
- The turn marker (3) is a new item kind; the store keeps items as JSON,
  so no schema change, but the protocol, view and stage 5's import
  mapping learn it.
- Tests as in stage 1: the adapter against recordings (a usage event, a
  synthetic reply, the command list from `initialize`, the background
  task events), the view's rows as unit tests (stripes, turn lines,
  panel membership while streaming and after the turn ends, a
  self-started turn),
  the colour choice as a unit test.

## Left to the builder

The exact QML for stripes and the panel, the colour set's values and
lightness rule, the menu's sizes, the image row's exact limits, the time
line's spacing, and the wording of notes and tooltips.
