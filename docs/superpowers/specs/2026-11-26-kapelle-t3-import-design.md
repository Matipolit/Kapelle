# Kapelle, stage 5: importing T3 Code's chats

Date: 2026-11-26 · Status: approved ("implement the t3 importing"); built after
scratch chats and pasted images

## Intent

Kapelle replaces T3 Code here, but months of conversations live in T3's
database. This stage brings the ones the user picks into Kapelle as
ordinary threads, so earlier work can be read, searched by eye and, for
Claude chats, carried on where T3 left off.

The user may go on using T3 for a while, so importing is something done
more than once: each time, a window lists T3's chats and the user ticks
the ones to bring in. A chat already imported is never imported twice.
**Once imported, Kapelle's copy is final**: whatever happens to the chat
in T3 afterwards never reaches Kapelle (the user's choice, over bringing in
new messages or replacing the copy).

## Goals

- A window, "Import from T3 Code", that lists T3's chats grouped by T3
  project, with tick boxes per chat and per project, a filter, and Select
  all / Select none. Nothing is ticked when it opens.
- Importing the ticked chats: each becomes a Kapelle thread with T3's
  title, times and settled state, and its history mapped to Kapelle's
  items (table below), subagents' work under their row.
- Chats already imported are shown greyed with "imported" and can't be
  ticked, on every later import.
- A Claude chat whose Claude Code session is known carries on with
  `--resume`, as any Kapelle thread does. One without a session left
  (the 80-odd migrated v1 chats, and any whose transcript Claude Code has
  cleaned up) carries on too: the history handover (0.3.0) gives the new
  session the thread's history with its first message.
- Codex chats are imported for reading; they are marked "read only for
  now" in the window and can't be sent to until Codex comes (stage 2 of
  the core plan).

## Non-goals

- Bringing later T3 changes into a chat already imported (see Intent).
- Importing T3's other data: settings, keybindings, favourites, scheduled
  tasks, pull requests, checkpoints, usage figures.
- Talking to a running T3 or its server.
- Importing from another machine's T3 (stage 2's remote projects).
  Imported projects belong to this machine.

## Anti-goals

- **Never write to T3's files.** The database is opened read-only; T3
  may be running and must not notice.
- **Never half-import a chat.** A chat is written in one transaction or
  not at all; a failure leaves nothing of it behind and says which chat
  and why.
- **Never guess at a layout it doesn't know.** If T3's tables aren't the
  ones this was built against, the window says so and imports nothing.
- **Never lose or alter what's already in Kapelle.** An import only adds.

## What was found (2026-11-26, T3 Code 0.1.11)

- Everything is in `~/.t3/userdata/statev2.sqlite` (1.6 GB here), in the
  `orchestration_v2_projection_*` tables plus `projection_projects`. T3's
  older (v1) chats were already migrated into the v2 tables by T3 itself
  (`orchestration_v2_legacy_imports`, 86 rows; every `projection_threads`
  row has a v2 thread), so only v2 is read. The last applied migration is
  102 (`ThreadItemCounts`, `effect_sql_migrations`).
- 19 projects. 545 rows in `orchestration_v2_projection_threads` (4
  deleted), but 298 of them are subagents' own threads, not chats
  (`payload_json.lineage.relationshipToParent = "subagent"`; 20 of those
  are Codex tasks started from Claude chats through T3's `delegate_task`).
  **242 chats**: 237 Claude (`default_provider = claudeAgent`), 5 Codex
  (`codex…`), 1 of them empty. None archived. All
  `runtime_mode = full-access`.
- 92k turn items in `orchestration_v2_projection_turn_items`, ordered by
  `ordinal`, the item itself in `payload_json` with a `type`: 
  command_execution 36k, reasoning 27k, assistant_message 14k,
  dynamic_tool 5k, file_change 3.5k, user_message 2.8k, checkpoint 2k,
  web_search 900, notification 400, subagent 300, user_input_request 87,
  compaction 60, error 43, run_interrupt_request/result 41/33,
  system_notice 33, secret_request 22, handoff 6, approval_request 4,
  todo_list 3, link_request 3.
- **Subagents**: a `subagent` item's own work is stored as items of a
  separate pseudo-thread (`thread_id` like `thread:subagent:…` or
  `orchestration_v2_projection_subagents.child_thread_id`), linked
  through `orchestration_v2_projection_subagents` (`subagent_id` = the
  subagent item's `nodeId`). 100 such pseudo-threads have items.
- **The agent's session id**: `orchestration_v2_projection_provider_threads`
  for the thread, `payload_json.nativeThreadRef.nativeId`; the thread's
  `activeProviderThreadId` names the current one. 160 Claude provider
  threads have one (149 transcripts still in `~/.claude/projects/`), 28
  Codex ones too. The migrated v1 chats have none. 4 chats changed
  provider midway and have both.
- **Where a chat ran**: the thread payload's `worktreePath` if set, else
  its project's `workspace_root`. Of the 242 chats, 48 ran in a per-chat
  folder under `~/.t3/scratch/` (T3's "No project"; 30 of those folders
  still exist), the rest in their project's root.
- **Runs** (`orchestration_v2_projection_runs`): 13 are `rolled_back`
  (95 items, in 5 chats); their items are still stored.
- A thread's settled state is in its payload: `settledOverride`,
  `settledAt`, `unsettledAt`; `titleRenamed` says the user typed the
  title; `modelSelection` has the model and its options (`effort`, …).
- `orchestration_v2_projection_thread_item_counts` has per-thread counts,
  enough for the window's message count without reading items.
- 37 user messages have attachments (files in `userdata/attachments/`).

## Approaches

1. **Read T3's database file directly, read-only** — *chosen by the
   user.* Kapelle already uses SQLite; it needs nothing of T3 but the
   file. T3's internal layout can change with an update; the import
   checks the tables and columns it reads and refuses plainly if they
   differ.
2. **Ask a running T3 over its own protocol** (research notes in
   `docs/research/t3-code-0.1.11-server-protocol.md`). Survives storage
   changes, but needs T3 running, pairing, and a client for T3's
   messages, and has Kapelle talk to another program. Rejected.
3. **Rebuild chats from Claude Code's transcripts**, T3 only for titles
   and projects. Exactly what Claude saw, but covers about a quarter of
   the history and none of Codex. Rejected.

## How it works

### Remembering what was imported

A thread gains an optional `imported` field in its JSON body:
`{ "from": "t3", "id": "<T3 thread id>" }` (serde default `None`, so no
schema change and older rows read as before). A T3 chat counts as
imported when a Kapelle thread with that origin exists. *(My call: a
thread the user deleted in Kapelle can therefore be imported again; there
is no copy left for it to duplicate.)*

### Projects

Each chat goes to the Kapelle project whose folder is the folder the chat
ran in (above), on this machine. If none exists, the import makes one,
titled with T3's project title (for a scratch folder, the folder's name),
with the next tile colour, as Add project does. Paths are compared after
resolving symlinks, as Add project does.

**T3's scratch chats** (those that ran under `~/.t3/scratch/`) go to
Kapelle's Scratch project, with the thread's own folder set to their T3
folder, so the 30 whose folder still exists resume their sessions. *(The
user's choice: scratch chats were added to Kapelle first for this.)*

A chat whose folder is gone goes to the project of its T3 project's root
instead, with no folder of its own (for a scratch chat: Scratch, folder
unset, so it gets a fresh one on its next message), so nothing is made
for a folder that doesn't exist. *(My call. Its Claude session, if any,
was keyed to the old folder and won't resume; the history handover takes
over.)* If its project's root is gone too (a project moved on disk), it
goes to Scratch, folder unset, rather than failing.

### The thread

| Kapelle | From T3 |
|---|---|
| title | `title` |
| title source | `Manual` if `titleRenamed`, else `Generated` |
| provider | of the active provider thread: `claude` for `claudeAgent`, `codex` for `codex…` |
| session | the active provider thread's `nativeThreadRef.nativeId`, if any, Codex's too *(my call: kept so Codex chats can carry on once Codex comes)* |
| model | `modelSelection.model` and its options as `ModelChoice`; `[1m]` appended when `contextWindow` is `1m`, as Kapelle names 1M models |
| permission mode | `FullAccess` (`full-access` is all T3 used) |
| created, last activity | `createdAt`, `updatedAt` |
| settled / unsettled | `settledAt` when `settledOverride = settled`; `unsettledAt` |
| context | not imported |

**Carrying on forks the session.** The first Kapelle turn of an
imported Claude chat runs `--resume <id> --fork-session`, and Kapelle
stores the new session id it gets. T3's session is never written to, so
going on with the same chat in T3 and in Kapelle can't mix their turns,
and two processes never write one session. *(My call; it follows from
"Kapelle's copy is final".)*

A Codex thread can't be sent to: the composer shows "Imported from T3
Code; Kapelle can't carry on Codex chats yet" in place of Send. *(My call
on the wording and place.)*

### Items

Kept in T3's `ordinal` order, with T3's `startedAt` (or `updatedAt`) as
the time. Every item gets a new Kapelle id. A tool call's input and output
are cut to `MAX_OUTPUT_BYTES` (256 KB) the way live ones are, ending
"… (truncated)", so a T3 chat with huge command outputs doesn't make
Kapelle's database or its chat view heavier than a Kapelle-made one.

| T3 type | Kapelle item |
|---|---|
| user_message | UserMessage; its attachments as below |
| assistant_message | AssistantMessage, done |
| reasoning | Reasoning, done |
| command_execution | ToolCall Command (`input`, `output`), titled by the command's first line |
| file_change | ToolCall FileChange (`fileName` as title, `diffStr` as output; added/removed counted from the diff when it is one) |
| web_search | ToolCall Web (`patterns` as input) |
| dynamic_tool | ToolCall by `toolName`, as the Claude adapter names Claude's tools (Read → FileRead, Grep/Glob → Search, WebFetch/WebSearch → Web, else Other); input and output as the adapter shows them: an output's text (a file read's content, an MCP result's text parts), an image as its `viewedImagePath` or "(image)", anything else as JSON with its `data` left out |
| subagent | ToolCall Subagent; the subagent's own items (its own T3 thread, Codex tasks included) follow it with `parent` set to it |
| user_input_request | Question, answered with its answers, or cancelled |
| approval_request | Approval, allowed / denied / cancelled |
| error | Error |
| system_notice, notification, compaction, handoff, run_interrupt_result | Notice with their text ("Turn stopped" for an interrupt; "Context compacted" for compaction) |
| secret_request | Notice "Asked for a secret: <name>"; never a value |
| todo_list | Notice with the list as Markdown |
| checkpoint, run_interrupt_request, link_request | left out |

**Attachments** (61 files, 45 MB here: 40 PNG, the rest HTML, PDF and
text) are in `<T3 home>/userdata/attachments/`, a file per attachment
named by its `id` and an extension (`<id>.png`; `<id>.py` for an id ending
`-py`): the file whose name before its last dot is the `id`. They are
copied, never moved:

- An image Kapelle takes as a pasted image (`image/png`, `image/jpeg`,
  `image/gif`, `image/webp`, at most `pasted::MAX_BYTES`) is copied into
  the pasted folder under a new name and linked from the message as a
  pasted image is (`pasted::attach`), so it shows in the thread as one.
- Any other file is copied to `<data dir>/imported/<new id>/<its name>`
  and named on a last line, `Attached: [sim_to_sql.py](<path>)`, so it
  opens in the reader.
- A file that is gone is named without a link, `Attached: a.pdf
  (missing)`.

A T3 run that starts without a user message (the agent's own turn)
starts with a TurnStart. A run T3 rolled back is left out, with a
Notice "A turn was rolled back in T3 Code" in its place *(my call: the
resumed session no longer has it)*. Anything T3 left `running` or `pending` (a crash
or a stop in T3) is imported as failed / cancelled. A type not in this
table is imported as a Notice "Not imported: <type>", so nothing vanishes
silently.

### The window

```
┌ Import from T3 Code ─────────────────────────────────────────┐
│ [Filter chats…              ]     Select all · Select none   │
│                                                              │
│ ▾ [■] kapelle    ~/Personal-projects/kapelle          12/14  │
│     [✓] Linux System Audit and Cleanup   Claude  25 Nov  48  │
│     [✓] Chat memory layout               Claude  24 Nov  31  │
│     [ ] Port the composer   imported     Claude  20 Nov  ──  │
│ ▸ [ ] canopy     ~/Personal-projects/canopy            0/37  │
│ ▸ [ ] No project → Scratch                                   │
│     …                                                        │
│                          126 chats      [Cancel] [Import]    │
└──────────────────────────────────────────────────────────────┘
```

- Opened from Settings ("Import from T3 Code…") and from the sidebar's
  "No projects yet". *(My call.)*
- Groups are T3 projects, newest activity first; a group's box ticks all
  its importable chats and shows mixed when some are. The filter matches
  chat and project titles. Rows: title, Claude/Codex ("read only for
  now" on Codex), last activity, message count. Imported chats are
  greyed, marked "imported", unticked and can't be ticked.
- Deleted T3 chats, empty ones and subagents' threads aren't listed;
  a subagent's work comes in under its chat.
- Import shows progress ("Importing 37 of 126…") and can't be cancelled
  midway *(my call: each chat is atomic, so stopping between chats is
  possible, but the window stays simple)*. At the end: "Imported 126
  chats", or the chats that failed and why, and the window closes on OK.
  Imported threads appear in the sidebar; most are older than the
  auto-settle time and land under Settled.
- No T3 database at `~/.t3/userdata/statev2.sqlite`, or a layout it
  doesn't know: the window says which, and there is nothing to tick.

### Where it runs

The import is the service's (core crate, no Qt), with plain serde
commands and events like every other (stage 6 rule):

- `Command::ListT3Chats` → `Event::T3Chats { projects, chats }` or
  `Event::T3Unavailable { message }`.
- `Command::ImportT3Chats { chats: Vec<String> }` →
  `Event::T3ImportProgress { done, total }` … `Event::T3ImportDone {
  imported, failed: Vec<(title, message)> }`, then the usual `Sidebar`.

T3's database is opened with `mode=ro` (not `immutable`: T3 may be
writing) and read on a blocking worker, never on the service's thread,
so running agents and the window aren't held up. T3's database is in WAL
mode, so a read-only open may leave SQLite's `-shm`/`-wal` side files
beside it when T3 isn't running; the database itself is never written. Writing to Kapelle's
store stays on the service thread, one transaction per chat.

The path of T3's home is `~/.t3`, or `$T3CODE_HOME` if set (as T3 itself
resolves it); `config.json` may name another (`t3Home`).

## Constraints

- The schema check: before listing, check that every table and column the
  import reads exists (`PRAGMA table_info`); payload fields are read
  leniently (a missing field is empty, not an error), as T3 itself
  decodes forward-compatibly.
- Payloads can be large (tool outputs); the list reads only thread rows
  and the counts table, never items.
- qtbridge's 15-field limit on model rows applies to the window's list.
- Tests against a small SQLite file built in the test with T3's table
  layout and payloads taken from the real database's shapes (no real
  data committed): mapping of each item type, subagent nesting, project
  matching and creation, a chat whose folder is gone, imported chats
  marked and refused on a second import, a failed chat leaving nothing,
  an unknown layout refused.

## Sequencing

Built before remote projects *(the user's choice)*, on main as it is,
in its own worktree. It touches the thread's JSON body, the service's
commands and the protocol, which the remote work also touches, so the
remote branch (`../kapelle-remote`) rebases onto it afterwards. Imported
projects belong to this machine; the remote work gives them this machine
when it adds machines to projects.

### The history preamble

The handover's preamble today says "Claude Code no longer has this
conversation…", which is wrong for an imported chat that never had a
Claude session (a migrated v1 chat, or a Codex chat's history given to
Claude later). It becomes one wording true in both cases: "Kapelle, the
app the user talks to you in, gives you this thread's history, which this
session doesn't have: what the user and you said, and a line for each
tool you used. Carry on from it." *(My call: one wording instead of two
keeps `handover::history` free of where the thread came from.)*

## Left to the builder

- The exact payload fields of `user_input_request`, `approval_request`,
  `secret_request`, `todo_list`, `handoff` and `notification` (read them
  from the real database, read-only).
- How a subagent's pseudo-thread is found from its `subagent` item in
  every case seen (both `thread:subagent:…` ids and `child_thread_id`).
- Where TurnStart goes, from T3's `runId` changes.
- The window's QML layout within the sketch; whether it is a dialog or a
  page.

## For the user

- **Scratch chats** — settled: Kapelle gets scratch chats first, and
  T3's go there with their own folders.
