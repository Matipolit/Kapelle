# Development notes

Things learned while building Kapelle that the code doesn't make obvious.
`docs/research/` has the protocol notes with their evidence; this has what
went wrong on the way and what to watch for.

## Claude Code (2.1.332)

- **Slash commands run in headless mode.** A user message `/context` on
  stream-json ran Claude Code's local command: a synthetic `assistant`
  message (`model: "<synthetic>"`, usage all zeros) with its Markdown
  report, and a `result` with `num_turns: 0` and no cost. Skills and prompt
  commands are ordinary turns. The `initialize` reply's `commands` lists
  them all (`name`, `description`, `argumentHint`), depending on the
  folder; Kapelle carries out `/model`, `/effort`, `/clear` and `/rename`
  itself, as they change what Kapelle shows.
- **How full the context is:** the last top-level `assistant` message's
  `usage` (input + cache read + cache creation + output); the window is
  `result.modelUsage[<model>].contextWindow`. Subagents' messages fill
  their own context and are left out.

- **Subagents run in the background.** The `Agent` tool returns at once
  ("Async agent launched"); the turn that started it can end with its
  `result` while the subagent still works, its messages keep arriving with
  `parent_tool_use_id`, and when it is done Claude Code starts the next turn
  itself. So "the turn finished" isn't "the thread is idle":
  `system/background_tasks_changed` says what is still running, and Kapelle
  keeps a thread working for a second after that list empties, until the
  agent's own next turn begins (without that the thread flickered to Active
  for a few milliseconds; a test caught it).
- **A stopped turn is reported as an error.** After our `interrupt` the
  `result` has `is_error: true` and `subtype: "error_during_execution"`.
  The translator is told an interrupt was sent and reads it as "stopped".
- **Questions need `--permission-prompt-tool stdio`.** Without it
  `AskUserQuestion` is disabled and the model asks in prose. With it,
  questions and permission prompts come as `can_use_tool` requests.
- **Reasoning arrives without its text** on this setup: only the fact and a
  token estimate. The "Thinking" row then has nothing to open.
- **One content block per `assistant` event,** and the event for a block
  comes before that block's `content_block_stop`. Streamed blocks are
  matched to their final text by message id and kind, oldest first.
- **A new file has an empty `structuredPatch`;** its line count comes from
  the content written (`tool_use_result.type == "create"`).
- **A conversation that is gone:** `--resume <id>` answers with one error
  `result` with `num_turns: 0` and exits 1. Only read as "missing" when no
  turn has begun on that process.
- An `initialize`-only run lists the models in about a second and bills
  nothing; a title run with `--tools "" --setting-sources ""
  --no-session-persistence` takes under a second and costs about $0.0003.

## qtbridge 0.4.1

- A model's row (`QModelItem`) has **at most 15 fields**. The chat row keeps
  what only some rows need in one JSON field, `extra`.
- QML reads a model's roles by the **Rust field names** (`needs_user`), and
  a role can't be called `id` (not a property name in QML) or `data` (it is
  `Item`'s own): the rows are named `row_id` and carry `extra`.
- `console.log` from QML isn't printed; `console.warn` is.
- `include_bytes_qml!` runs when `main.rs` is compiled. A QML file that is
  renamed keeps its date, cargo doesn't notice, and the old name stays
  embedded: touch the file (or `main.rs`).
- The window's own root item can't be grabbed for a picture ("item has no
  QML engine"); the page stack can.
- Kapelle uses the published crate as it is. A panic in a slot or a model
  callback aborts the process (qtcord carries a patch that catches it).

## QML, Kirigami, Breeze

- A file named `Row.qml` loses to QtQuick's own `Row`; the rows' base type
  is `ChatRow.qml`. `Menu` has a final `title`.
- The layers (settings, reader) get Kirigami's tool bar with a way back
  because the window's `globalToolBar.style` is `ToolBar`; the page under
  them turns it off for itself with `globalToolBarStyle: None`.
- `FormComboBoxDelegate` forgets its `currentIndex` when its model is set;
  the settings page puts it back by hand.
- Warnings that aren't ours: Kirigami's `PageRow.qml` "conflicting anchors"
  when a layer is pushed, and Breeze's `TextArea.qml:92` "Unable to assign …
  to QQuickTextInput". `tools/qml-smoke.sh` fails only on `qrc:/kapelle/`.
- **The Breeze text cursor redraws the window at every frame** while a text
  field has the focus (see `PERF_LEDGER.md`). Left as it is.
- Off-screen (`QT_QPA_PLATFORM=offscreen`) there is no icon theme and Qt's
  fallback colours; pictures for judging the look are taken on the desktop
  (`SHOT_ON_SCREEN=1 tools/shot.sh …`).
- Qt's rich text: tables need `border-collapse: collapse` or every cell is
  drawn with its own border beside its neighbour's; a task-list item keeps
  its bullet before the box.
- **A fast high-resolution wheel stalls a `QQC2.ScrollView`.** Breeze's
  ScrollView scrolls with Kirigami's `WheelHandler` (6.24, unchanged on
  master), which starts its animation over from where the view is at every
  wheel event; events coming faster than frames keep it where it is until
  the wheel slows. Qt's own Flickable wheel is worse (it barely moves). The
  chat and the reader are bare views with `WheelScroller.qml` and an
  attached `QQC2.ScrollBar`; `crates/app/tests/qml/tst_wheel_scroller.qml`
  turns a synthetic wheel at several speeds.
- The chat follows its end only when it isn't there already
  (`follow && !atYEnd`): a list of rows of many heights keeps re-estimating
  its length.
- **`positionViewAtEnd` stops short by the list's bottom margin.** Short of
  the end, the list's own next adjustment of `contentY` reads as the user
  scrolling away and following stops; a row that grows afterwards (an
  image that has loaded) is then left below the view. `toEnd` sets
  `contentY` to the end itself when that happens. And when a row grows,
  `atYEnd` can still say true in `onContentHeightChanged`, before the list
  has moved its origin: the end is looked at again with `Qt.callLater`.
- **Kirigami Addons' `FormSwitchDelegate` writes its own `checked`** as it
  starts, which breaks a binding to it; `FormSpinBoxDelegate` clamps its
  value to `from` as it is made, which a `onValueChanged` that saves would
  take for the user's choice. The settings page sets both by hand and
  ignores the box until it is made.
- `grabToImage` on the page stack doesn't show popups (they are on the
  window's overlay): the slash menu can't be seen in `--shot` pictures.
  `--shot-up <px>` scrolls the chat up before the picture.

## KSyntaxHighlighting (6.24)

- `Repository.definitionForName` takes fence names in any case (`rust`,
  `python`, `js`, `cpp`, `json`, `toml`, `qml`, `diff`…); what it doesn't
  know comes back as the definition called `None`, not an empty one. Then
  the name is tried as a file ending (`sh`, `md`, `ini`). Only `shell`,
  `console`, `shellsession` and `terminal` needed an alias (to Bash); the
  table is in `rows/Highlighter.qml`.
- The QML module is all that is used; no KDE headers are needed to build.

## Tests

- QML units are tested with Qt's `qmltestrunner`: `tools/qml-tests.sh`
  (on the desktop, or with `QT_QPA_PLATFORM=offscreen`).

- The fake `claude` (`crates/core/tests/fake_claude.py`) follows a scenario
  and replays the recordings in `tests/fixtures/claude/`. Its log has the
  process's pid on every line, because the service also starts runs that
  aren't conversations (the models, a title) and their lines interleave.
- Tests wait for things (`eventually`, `wait`, `seen_or_wait`) and don't
  sleep for a fixed time: under a full `cargo test` the fake takes a
  hundred milliseconds to start.
- Recordings are made with `tools/probe_claude.py --raw DIR` and made safe
  to commit with `tools/scrub_fixture.py` (the account's e-mail is in the
  `initialize` reply).

## Projects on another machine (spikes, 2026-11-25)

### Claude Code with its tools replaced by MCP ones

Run on this laptop with Claude Code 2.1.332 on Haiku, the core design's
streaming flags plus `--tools`, `--mcp-config`, `--append-system-prompt`,
in an empty "stand-in" folder; a stdio MCP server in Python served `Read`,
`Bash`, `Sleep` and `Shot` for another folder. About three cents in all.
Everything below worked the first time.

- **The built-in tools** (`system/init` `tools`, no `--tools` flag):
  `Task`, `AskUserQuestion`, `Bash`, `CronCreate`, `CronDelete`,
  `CronList`, `DesignSync`, `Edit`, `EnterPlanMode`, `EnterWorktree`,
  `ExitPlanMode`, `ExitWorktree`, `ListAgents`, `Monitor`, `NotebookEdit`,
  `Read`, `RemoteTrigger`, `ReportFindings`, `ScheduleWakeup`,
  `SendMessage`, `Skill`, `TaskStop`, `ToolSearch`, `WebFetch`,
  `WebSearch`, `Workflow`, `Write`. There is no `Glob`, `Grep`, `BashOutput`
  or `KillShell` in this version, and no language-server tool.
- **Kept for PC projects (Plan 2's `--tools`):**
  `Task,AskUserQuestion,CronCreate,CronDelete,CronList,EnterPlanMode,ExitPlanMode,ListAgents,ReportFindings,ScheduleWakeup,SendMessage,Skill,TaskStop,ToolSearch,WebFetch,WebSearch,RemoteTrigger`.
  Turned off: `Bash`, `Read`, `Edit`, `Write`, `NotebookEdit`, and also
  `Monitor` (runs a shell command here), `EnterWorktree`, `ExitWorktree`
  (git on this machine), `DesignSync` and `Workflow` (not tried; they look
  like they touch this machine's files, so they are off until someone
  checks). `ToolSearch` must stay: the MCP tools' schemas are deferred, and
  the model fetched them with `ToolSearch select:mcp__kapelle__Read,...`
  before its first call (every run did).
- **Names in the stream:** `mcp__kapelle__Read`, `mcp__kapelle__Bash`,
  `mcp__kapelle__Sleep`, `mcp__kapelle__Shot`. `--tools` didn't have to
  list them; `init` showed them next to the kept built-ins, with
  `mcp_servers: [{"name":"kapelle","status":"connected"}]`. The turn
  "Read notes.txt and tell me its second line, then run `uname -a`" made
  one `ToolSearch`, then `mcp__kapelle__Read` and `mcp__kapelle__Bash`; no
  built-in was tried (none exist in the list). The model passed absolute
  paths in the target folder in one run and the bare `notes.txt` in
  others; the server has to take both.
- **Subagents get the MCP tools.** "Use the Explore agent to find which file
  mentions `kapelle-spike`": the Explore agent's messages (with
  `parent_tool_use_id`) show its own `ToolSearch`, then two
  `mcp__kapelle__Bash` calls (`grep -rn`, `find`), and the right answer
  (`other.md`). Note the tool is called `Agent` in the stream, `Task` in
  the `--tools` list. So the design's fallback wording isn't needed.
- **Permission prompts arrive for MCP tools** in `manual` (default) and
  `acceptEdits`: a `can_use_tool` control request for `mcp__kapelle__Read`
  and another for `mcp__kapelle__Bash` (`acceptEdits` doesn't wave MCP
  tools through, since they aren't Claude Code's own edits). In
  `bypassPermissions` there is none. `plan` was not tried.
- **The MCP timeout isn't a problem.** A 700 s `Sleep` returned its answer
  after 700 s, with no `MCP_TOOL_TIMEOUT` set and with
  `MCP_TOOL_TIMEOUT=3600000`; Claude Code did not give up in either run (so
  the default is above 700 s). The variable is read: with
  `MCP_TOOL_TIMEOUT=5000` a 20 s `Sleep` came back as an error result
  (`MCP server "kapelle" tool "Sleep" timed out after 5s`), and the model
  tried once more. Plan 2 sets `MCP_TOOL_TIMEOUT=3600000` anyway. The
  default's real value and what happens past 3 600 s were not measured.
- **Images work.** `Shot` returned `{"type":"image","data":<base64>,
  "mimeType":"image/png"}`; it reached the stream as a `tool_result` block
  `{"type":"image","source":{"type":"base64","media_type":"image/png",...}}`
  and Haiku described the plain red 64x64 PNG as "a plain, solid red
  square".
- **Resume keeps the first prompt.** Resumed with another
  `--append-system-prompt` (machine `OTHER`, folder `/srv/other-project`),
  the model said it was in the first folder, the one from the original
  prompt. This is documented in `claude --help`: the system prompt is
  recorded on the conversation's first request and later launches' text is
  ignored. So a PC project's machine and folder can't change under a
  session; a changed folder needs a new session. `--tools` and
  `--mcp-config` are not recorded: they were passed again on resume and
  worked.
- **The server got more than the four calls.** Claude Code first sends
  `server/discover` (a newer-protocol probe), then `initialize`
  (protocolVersion `2025-11-25`), `notifications/initialized` and
  `tools/list`. The server answered the probe with a JSON-RPC error
  (-32601) and nothing went wrong.
- The runs used `--strict-mcp-config --setting-sources ""` as
  `tools/probe_claude.py` does, so the account's own MCP servers, hooks and
  settings were out of the way; runs with them on were not tried.

**Decisions for Plan 2:**

- `--tools` as above.
- Subagents: only the Explore agent was tried, and it got and used the
  `mcp__kapelle__*` tools. General-purpose and custom agents were not
  tried. Plan 2 assumes the tools reach subagents; if some type turns out
  not to get them, the design's fallback wording ("give file work on the PC
  only to subagents that can") is the answer.
- Permission modes: offer `manual`, `acceptEdits` and `bypassPermissions`
  for PC projects. `manual` and `acceptEdits` depend on prompts, and both
  prompt for the MCP tools (a `can_use_tool` request for
  `mcp__kapelle__Read` and one for `mcp__kapelle__Bash` in each run).
  `bypassPermissions` stays offered although no `can_use_tool` arrives: it
  allows everything without asking, built-in tools too, so that is the mode
  working as designed, not a gap. The run showed the MCP calls going
  through unprompted, with the right answer. `plan` was not tried.
- Set `MCP_TOOL_TIMEOUT=3600000`.
- Results with images are supported (Plan 4).
- A session's "where you are" text is fixed at its first turn.
