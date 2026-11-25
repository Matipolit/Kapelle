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
- **The chat is laid out from the bottom up, newest row first**
  (`verticalLayoutDirection: BottomToTop`; `newest_first` in `ui.rs` turns
  the view's row changes round). In reading order it had to jump to its
  end when a thread opened, and with rows of unknown heights the list made
  a delegate for every row on the way; `reuseItems` then kept them all.
  Memory grew with every thread opened, by its whole length (a 300-row
  thread opened 60 times: 299 delegates kept, 98 MB at the peak; from the
  bottom up, 38 and 56 MB; `positionViewAtIndex` was no better, and
  draining the pool left 190 MB behind). From the bottom up it opens at
  its newest row with nothing to jump over, a row that arrives or grows
  (streamed text, an image that has loaded) stays in view, and a view
  scrolled up stays where it is, with no code to follow the end.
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
