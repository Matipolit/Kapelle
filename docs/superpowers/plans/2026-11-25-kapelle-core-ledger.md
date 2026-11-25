# Kapelle stage 1: the build ledger

What was decided on the way while the plan in `2026-11-25-kapelle-core.md` was carried out, task by task, and what the review at the end found. A "Ruling" is a decision the plan or the design left open or got wrong; a "minor (deferred)" is a finding that wasn't acted on.

Executor: inline (superpowers:executing-plans), branch `stage-1` in the main checkout, started from 36aecd5.
Setup: Ruling: a branch in place instead of a worktree — the repo is new, nothing else is in flight, and a second checkout would want its own target dir — if wrong, the main checkout sits on `stage-1` while the work runs.

## Pre-flight (interfaces between tasks)
- T2 → T3: model types into Store — consistent.
- T2 → T7..T10, T15: Command/Event (21/11 variants, ReadFile carries `project`) — consistent with T16's `openFile` (open thread's project).
- T4 → T11, T15: `blocks` / `placed_blocks` — consistent.
- T5 → T6: `Translator::new(resumed: bool)`; the adapter passes `spec.resume.is_some()` — consistent.
- T6 → T7: `Adapter::start` returns `Result<SessionHandle, AgentError>`; service maps Err to SendFailed — consistent.
- T7 → T8..T10, T15: `Harness` — consistent; T7's harness lists wait_thread.
- T11 → T12: `ChatView`, `RowOp`, `sidebar` — consistent.
- T12 → T13, T14, T16: `Backend` table — T16 adds members; consistent.
- T12 → T16, T17: `demo::seed(store, now, items)` says the project sits "at the temp dir's path", while T16's shot opens repo-relative files. Ruling: `seed` takes the project's folder as a fourth argument and `--seed-demo` passes the current directory — the reader shots need real files — if wrong, only screenshots are affected.
- User instruction (2026-11-25, during Task 1): no vendored qtbridge-interfaces; the published 0.4.1 is used as it is. Plan and spec edited to match.
Task 1: Ruling: the plan lists `libloading` among the app's dependencies, but nothing uses it now that no Controls style is set — left out — if wrong, it is one line to add back.
Task 1: Ruling: the screenshot hook is the argument `--shot <file.png>` (with `--shot-delay <ms>`), handled in Main.qml from Task 1 on, where the plan has an environment variable KAPELLE_SHOT arriving in Task 12 — every window task can then be looked at, starting with the Kirigami check — if wrong, tools/shot.sh hides the difference.
Task 1: note: off-screen (QT_QPA_PLATFORM=offscreen) the window has Qt's fallback colours; on the real session it takes the system's scheme. Kirigami loads under qtbridge's QApp (pictures looked at, both ways). QML's console.log is not printed here; console.warn is.
Task 1: complete (commits 36aecd5..82caddb, tests: cargo test --workspace → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)
Task 2: complete (commits 82caddb..68426d6, tests: cargo test -p kapelle-core → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)
Task 3: Ruling: the store also has `delete_item`, which the plan's list lacks — Task 7 removes the user item again when the agent can't be started — if wrong, an unused method.
Task 3: complete (commits 68426d6..6dbf9d0, tests: cargo test -p kapelle-core → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)
Task 4: complete (commits 6dbf9d0..13cb9a0, tests: cargo test -p kapelle-core → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)
Task 5: Ruling: a new file's "+lines" come from the content written when Claude Code's patch is empty (the fixture's Write has `structuredPatch: []`, `type: "create"`), where the plan counts only the patch — the plan's own test expects 3 added lines for the new file — if wrong, a new file shows no line count.
Task 5: Ruling: `SessionMissing` only when no turn has begun on the process (resumed, error, `num_turns == 0`, no `system/init` yet) — a later failed turn on a resumed session must stay a failure — if wrong, a lost session would show as an error row instead of the notice.
Task 5: Ruling: the tool result of an `AskUserQuestion` call is dropped, like the call — the question item is the request — if wrong, nothing visible is lost (the answer is on the question item).
Task 5: complete (commits 13cb9a0..4faeba2, tests: cargo test -p kapelle-core → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)
Task 6: Ruling: the fake has two steps the plan doesn't list, `skip_to` on a replay and `big_result` — needed to replay the tail of a recording and for the 5 MiB line — if wrong, nothing ships: test tooling only.
Task 6: Ruling: the one-off runs use the system's temporary folder itself as their working directory, not a fresh folder in it — nothing is written there (`--no-session-persistence`; the describe run sends no prompt) — if wrong, add a tempdir.
Task 6: note: `tests/common/mod.rs` exists from this task (fake helpers); Task 7 adds the Harness to it.
Task 6: complete (commits 4faeba2..49dc961, tests: cargo test -p kapelle-core → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)
Task 7: Ruling: "batches" is asserted as more than 1 and fewer than 50 `TextAppended` for 200 one-character deltas, not the plan's "<= 15" — the fake's 1 ms gaps are really 1.1–1.5 ms, so 15 would flake — if wrong, the 50 ms flush limit is still tested by the count being far under 200.
Task 7: Ruling: the missing-program sentence is "Kapelle looked for `claude` on PATH and didn't find it." only for a bare name; for a path given in the config it reads "Kapelle looked for `<path>` and didn't find it." — "on PATH" would be false there — if wrong, one string.
Task 7: Ruling: a thread whose very first message can't be delivered (the agent won't start) is not kept — the spec wants nothing lost silently, and the text goes back to the composer — if wrong, an empty thread would stay in the sidebar instead.
Task 7: Ruling: text still waiting to be flushed for an item is sent as `TextAppended` just before that item's final `ItemChanged` — the plan's test wants the appended text to be the whole of what streamed — costs one small extra event per message.
Task 7: note: the fake gained a `deltas` step (a character per line) for the batching test.
Task 7: complete (commits 49dc961..c9ffc73, tests: cargo test -p kapelle-core → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)
Task 8: Ruling: an agent that ignores a stop and is ended for it leaves the notice "Stopped." and no failed mark, where the plan's test expects an error "Claude Code stopped unexpectedly…" — the user asked for the stop; the spec says only that the process is closed and the thread can be continued — if wrong, a hung agent is reported as stopped rather than as failed.
Task 8: Ruling: when an agent's background work ends with no turn running, the thread still counts as working for up to 1 s, until the agent begins its own next turn — Claude Code starts that turn a few ms later, and without this the thread flickers to Active (and was caught doing so by a test) — if wrong, a thread shows Working a second longer than true.
Task 8: Ruling: Stop on a thread with only background work running (no turn to interrupt) ends the process right away with the notice "Stopped." — whether Claude Code's interrupt stops a background subagent is unverified, closing the process certainly does — if wrong, a stop is more abrupt than needed.
Task 8: Ruling: a message sent while the thread's process is closing for idleness starts a new process at once, without waiting for the old one to be gone — the old one is idle and only exiting — if wrong, two processes of one conversation overlap for a moment.
Task 8: note: the fake's log entries carry the process's pid; tests count conversation processes apart from the describe run. Tests wait for a closed stdin with `eventually`, not a fixed sleep.
Task 8: complete (commits c9ffc73..667cd96, tests: cargo test -p kapelle-core → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)
Task 9: Ruling: a thread whose settling day passed while nothing ran (a clock that jumped: a suspended laptop) is shown settled at the next thing that happens, by comparing against when the sidebar was last sent — the plan has only the timer, which sleeps through a suspend — if wrong, one extra Sidebar event.
Task 9: Ruling: a queued message that can't be delivered when its turn comes (the agent won't start) stays in the queue, held, and the reason is sent as `SendFailed` with an empty text — "never lose a message silently" — if wrong, the composer shows an error with nothing to put back.
Task 9: note: `send` is now validation + `deliver`; `deliver` is what the queue uses too, and it is where a settled thread is woken.
Task 9: complete (commits 667cd96..33fa0e9, tests: cargo test -p kapelle-core → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)
Task 10: Ruling: with title generation off, "Regenerate title" puts back the first line of the first message (source FirstLine) — the plan doesn't say; doing nothing would make the menu item look broken — if wrong, a hand-typed title is replaced by the first line on request.
Task 10: Ruling: the title is the first line with anything on it, cleaned; if cleaning leaves nothing, there is no title, even when later lines have words (`""` then "Sorry!") — Review Focus 5 — if wrong, an odd answer keeps the old title where a usable later line existed.
Task 10: note: new options take effect when the next message is delivered: the old process is told to close then and the new one resumes. Background work of the old process ends with it.
Task 10: note: two tests of this task passed before any code for them: stopping cancels a pending question, and unchanged options don't restart (both already true from Tasks 7–8).
Task 10: complete (commits 33fa0e9..d75e8f2, tests: cargo test -p kapelle-core → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)
Task 11: Ruling: the agent's header row ("Claude") is put before the first agent item of a run whether or not that item has rows of its own, and never inside an opened subagent — a header that depended on a message's text being empty would make one item's change ripple into the next group — if wrong, an agent turn that says nothing leaves a lone header.
Task 11: Ruling: a streaming message with no text yet has one empty Text row (marked streaming), so the cursor has somewhere to stand — the plan doesn't say — if wrong, one row flickers in and out.
Task 11: complete (commits d75e8f2..9c60883, tests: cargo test -p kapelle-core → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)
Task 12: Ruling: QML reads the models' roles by the Rust field names (`row_id`, `needs_user`), not camelCase, and a row's name is `row_id` because `id` can't be a QML property — that is how qtbridge's QModelItem works — if wrong, nothing: Tasks 13–16 use these names.
Task 12: Ruling: a chat row's `added`, `removed`, `hidden_lines` and question data travel in one role, `extra` (`{added, removed}`, `{hiddenLines}`, `{questions, answers}`) — QModelItem takes at most 15 fields, and `data` would clash with Item's own property — if wrong, nothing visible.
Task 12: Ruling: the signals (`sendFailed`, `showRequested`) are on `Backend.session`, not on `Backend` — the pump has the session, not the backend — if wrong, QML connects to another object.
Task 12: Ruling: `copyMessage(itemId)` is `messageMarkdown(itemId) -> string`, and QML does the copying — no clipboard code in Rust needed — if wrong, one more slot later.
Task 12: Ruling: the checks that need a person at the desktop (the folder dialog, renaming in place, and Tasks 13–16's) are gathered and handed over once, at the end, and each task is committed on what could be checked without one: the build, the QML smoke run, pictures looked at, and scripted checks (here: a second Kapelle exits in 32 ms after asking the first to show; a project folded in ui.json comes up folded) — executing inline means not stopping between tasks; the plan's "waits for his answer" would stop four times — if wrong, a defect only a hand finds is found at the end, not after its task.
Task 12: note: one provider, so assistant rows are headed "Claude" by a constant; per-thread names come with Codex. `tools/shot.sh` seeds a throwaway profile (the project is the repo's folder) and uses `--shot`.
Task 12: complete (commits 9c60883..8c0ab27, tests: cargo test --workspace → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)
Task 13: Ruling: `tools/qml-smoke.sh` fails on any line QML prints about one of our files (the plan's pattern let "Type … unavailable" and "Invalid property assignment" through, and with them a window that didn't load), and its plain run also opens the made-up thread so that every row type is instantiated — if wrong, a harmless QML warning fails the check and gets looked at.
Task 13: note: fence names resolve by KSyntaxHighlighting's own name or, failing that ("None"), by file ending; only `shell`, `console`, `shellsession` and `terminal` needed an alias (to Bash). Checked with a QML script against 6.24: rust, python, py, sh, bash, js, ts, cpp, json, toml, qml, diff all resolve.
Task 13: note: the rows' base type is `ChatRow.qml`; a file named `Row.qml` loses to QtQuick's own `Row`. A QML file that is renamed isn't noticed by cargo (same mtime): touch it.
Task 13: note: pictures looked at (on screen and off): Markdown blocks, a highlighted Rust block, a table, tool rows with +/−, an error, an answered question, an allowed approval, the header. Task-list items show a bullet before their box (Qt's list rendering); left as it is.
Task 13: desktop checks left for the end: streaming follows and stops following when scrolled up; Copy; opening tool rows; answering a question; links; selection; title editing; light and dark.
Task 13: complete (commits 8c0ab27..4444029, tests: cargo test --workspace → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)
Task 14: Ruling: a model's options (effort) are each their own button with a menu beside the model's button, not submenus of the model menu — fewer clicks, and Qt Quick menus with generated submenus are fragile — if wrong, a different arrangement of the same choices.
Task 14: Ruling: the layers (settings, later the reader) get Kirigami's tool bar with their title and a way back; the page under them sets `globalToolBarStyle: None` — Task 1's window-wide `None` left a layer with no way out but Escape — if wrong, a different header.
Task 14: Ruling: Step 6 (the real Claude Code, by hand, through the window) is not done here; it goes to the desktop checks at the end, and Task 17's live test is run through the service, not only the adapter, to make up for it — it needs a person to click — if wrong, a defect that only the real agent shows is found at the end.
Task 14: note: `--settings` opens the settings page at start (for pictures and the smoke run). Warnings seen that aren't Kapelle's: Kirigami's PageRow "conflicting anchors" when a layer is pushed, and the Breeze style's TextArea.qml:92 "Unable to assign … to QQuickTextInput" on screen; the smoke run only fails on Kapelle's own files.
Task 14: desktop checks left for the end: composer grows to 10 lines, Markdown coloured as typed, Enter/Shift+Enter, queueing during a turn and the held row's three buttons, the model/effort/mode menus, settings surviving a restart, the quit prompt during a turn.
Task 14: complete (commits 4444029..c447184, tests: cargo test --workspace → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)
Task 15: Ruling: a fragment that isn't `#L<number>` (`docs/a.md#intro`) is dropped from the name — it is a place in a page — if wrong, a file whose name has a `#` in it can't be opened from a link.
Task 15: Ruling: `%XX` is decoded only for `file://` targets; a plain path is taken as written — the plan says so; a test pins it — if wrong, nothing.
Task 15: note: `mention` also takes Qt's paragraph separators (U+2029) as line ends: that is what a TextEdit's `selectedText` has between lines.
Task 15: complete (commits c447184..7c2a647, tests: cargo test -p kapelle-core → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)
Task 16: Ruling: the reader is opened for pictures with `--open-file <target>` (and `tools/shot.sh OUT ITEMS FILE`), not an environment variable `KAPELLE_SHOT_FILE` — as with `--shot` in Task 1 — if wrong, the script hides the difference.
Task 16: Ruling: "N in the draft" is part of the Mention button's text, counted from the quote headers in what is written, so it is right after sending or deleting too — the plan has a counter that goes up — if wrong, a label in another place.
Task 16: Ruling: the reader's rows carry the chat rows' fields too (13 of them empty), so that the same TextRow and CodeRow draw both; that is exactly qtbridge's 15 fields — if a row needs one more field, the reader gets row types of its own.
Task 16: note: pictures looked at: a rendered Markdown file in a centred column with the tool bar (back, Source, Reload, Open in another app, Mention); a Rust file as source with a number gutter, highlighted, opened a third down at line 30 with that line marked. The smoke run opens a Markdown file, a source file and a missing one.
Task 16: desktop checks left for the end: clicking file links and tool rows' file names; Esc; Source/Rendered; selecting and Ctrl+M in both views, twice, and the count; the draft holding both quotes and sending them; the missing file's message; F11; Reload after an edit.
Task 16: complete (commits 7c2a647..4e4096a, tests: cargo test --workspace → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)
Task 17: User instruction (2026-11-25): the composer keeps the Breeze style's own text cursor, whose fade keeps the window redrawing while the composer has the focus (8% of a core, ~990 wake-ups/s measured); a timer-blinked cursor of our own (0.0%, 0.3/s) was tried and taken out again. With the focus elsewhere Kapelle is at 0.
Task 17: Ruling: the measurements were taken on the desktop (two windows, half a minute each), where the plan didn't say — off-screen there is no render loop to measure — nothing to lose if wrong.
Task 17: Ruling: the live test goes through the whole service (models listed, a first message, the streamed reply, the session kept, a generated title), not only the adapter — see Task 14's ruling — it passed once against the real Claude Code on Haiku (6.8 s).
Task 17: Ruling: the PSS target (100 MB) is missed at 113 MB and recorded as missed; nothing was changed to chase it — 62 MB is Kapelle's own, 51 MB its share of Qt and KDE libraries — the user decides whether it matters.
Task 17: note: opening the 500-item thread takes 61–108 ms, under the 150 ms that would have called for lazy Markdown parsing; the plan's deviation stands. Hidden arguments for pictures and measuring: `--shot`, `--shot-delay`, `--settings`, `--open-file`, `--open-newest`, `--send`, `--seed-demo`.
Task 17: complete (commits 4e4096a..70f689e, tests: cargo test --workspace → test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s)

## Final review (a fresh reviewer on the whole branch, 36aecd5..70f689e): no Critical; verdict "with fixes"

Final: fixed "labels showing outside text could render it as HTML and fetch from the network" (reviewer: Important 1) — tools/check-qml-text.py RED (13 labels) → GREEN, now part of tools/qml-smoke.sh; the question options' descriptions are plain labels instead of tooltips; suite 135/135.
Final: fixed "an approval shows only the first line of a command, or only a path" (Important 2) — wire::an_approval_shows_all_of_what_it_approves RED→GREEN, suite 135/135.
Final: fixed "the reader hangs on a pipe and never ends on a device; a file growing past the limit is read whole" (Important 3) — files::what_is_not_a_plain_file_is_not_read RED→GREEN, suite 135/135.
Final: fixed "after an unclean end a thread shows a reply still arriving, a tool still running, a question still asked, for ever" (Important 4) — service_lifetime::what_an_unclean_end_left_running_is_brought_to_rest RED→GREEN (settled when the thread is next opened, with the notice "Kapelle ended while this was running."), suite 135/135.
Final: fixed "a session replaced after an option change leaves its unfinished rows looking busy" (Important 4, second half) — service_lifetime::a_session_that_is_replaced_leaves_nothing_looking_busy RED→GREEN, suite 135/135.
Final: fixed "a draft typed in a new thread is lost when another thread is looked at" (Important 5) — ui::a_new_thread_keeps_its_id_until_it_is_sent_to RED→GREEN, suite 135/135.
Final: fixed "a tool's input is kept at any size" (reviewer: Minor; re-graded Important: it is Review Focus 2, and a Write of a huge file would be stored and shown whole) — wire::huge_input_is_cut RED→GREEN, suite 135/135.
Final: fixed "the runs that aren't conversations start in the shared temporary folder, where anyone can leave settings or instructions for Claude Code" (reviewer: a ruling that looks wrong, Task 6; re-graded Important: on a shared machine that is another user's code run as ours) — adapter::one_off_text and describe_lists_models_without_a_prompt RED→GREEN (now `~/.cache/kapelle/empty`), suite 135/135. This replaces the Task 6 ruling.
Final: note: PERF_LEDGER.md said the idle target was "met" while its table shows 2 wake-ups a second with nothing open; reworded.

Final: Ruling: PSS at 113 MB against a 100 MB target stays recorded as missed and unchanged — the user decides whether it matters — nothing lost if wrong.
Final: Ruling: the outstanding desktop checks (Tasks 12–16) are handed to the user as one list — they need a person — a defect only a hand finds is still unfound.
Final: Ruling: real Claude Code behaviour beyond the recordings (an interrupt with a subagent running, stdin closed mid-turn, an old and a new process of one conversation overlapping for a moment) stays unverified and is listed as such — each needs a live run built for it — if one misbehaves it shows as a thread that stops oddly, not as lost data.
Final: Ruling: whether dropping the Qt application also shuts the service down on a plain close is not verified, and doesn't need to be: with threads working the window asks first and `quit()` stops the service itself; with none working there is nothing to stop, and what an unclean end leaves is now settled on the next opening — stands.
Final: Ruling: an agent's own child processes may outlive a SIGKILL of the agent (no process group) — outside the spec; stands — a stray process after a forced stop.
Final: Ruling: the hidden arguments for pictures and measuring (`--shot`, `--send`, `--seed-demo`, …) ship in the binary — test tooling, not in `--help` — stands.
Final: Ruling: the reader opens any path the user can read, symlinks included — the spec says so — stands.
Final: Ruling: one enormous line of agent output is held in memory whole before it is cut — the plan's design ("lines of any length") — stands.
Final: Ruling: "Regenerate title" with generation off still puts back the first line, replacing a hand-typed title (Task 10's ruling; the reviewer would disable the menu item instead) — stands; it only happens on request — if wrong, a typed title is lost to a mis-click.
Final: Ruling: a new process is started at once while the old one of the same thread is still closing, also when the old one had background work (Task 8's ruling; the reviewer notes that work goes on unseen until the process is gone) — stands; its rows are now settled when it is replaced — a subagent's last seconds of work are not shown.

Final: minor (deferred): "Send now" on a held message after the project's folder was moved reports "didn't find `claude`" instead of the missing folder; the text is kept.
Final: minor (deferred): a `SendFailed` for a thread that is no longer the open one shows its reason as a problem but drops the text.
Final: minor (deferred): `session.problem` is never cleared and has no close button.
Final: minor (deferred): a message that can't be written to the queue is lost behind a generic "couldn't save".
Final: minor (deferred): if the service thread dies, later sends vanish without a word.
Final: minor (deferred): a missing `claude` is only said when a message is sent; `ProviderInfo.problem` is shown nowhere.
Final: minor (deferred): Stop pressed just as a turn completes arms the 5 s stop timer anyway; a message sent in that window has its turn ended as "stopped unexpectedly".
Final: minor (deferred): in Ask mode with subagents, a subagent's pending prompt is cancelled when the agent's own turn ends, and the subagent waits unseen.
Final: minor (deferred): a lost session followed by a failed start doesn't hold the queue.
Final: minor (deferred): Stop within the second after background work ends writes "Stopped." but doesn't close the process.
Final: minor (deferred): a delivery that fails on a settled thread leaves it un-settled.
Final: minor (deferred): control requests of a kind Kapelle doesn't know are never answered.
Final: minor (deferred): a write to the agent is awaited while its output isn't read; one line of invalid UTF-8 from it ends the session.
Final: minor (deferred): quitting blocks the window for up to the close graces, and sends no interrupt first.
Final: minor (deferred): a tool's output is cut by lines only: one 256 KiB line is shown whole.
Final: minor (deferred): the reader's line numbers for a mention drift in files with CRLF line ends.
Final: minor (deferred): the rendered reader opened at a line lands on a guess when that row isn't made yet.
Final: minor (deferred): relative links inside a Markdown file resolve against the project, not the file.
Final: minor (deferred): the reader's remembered selection can outlive its row; Ctrl+M then does nothing.
Final: minor (deferred): "Open in another app" leaves `#` and `?` in a path unencoded.
Final: minor (deferred): a half-made answer to a question lives in the row and is lost, or carried to another row, when rows are reused on scrolling; typed text silently overrides a clicked option.
Final: minor (deferred): removing the open thread's project leaves its rows under a "New thread" header.
Final: minor (deferred): a queued message that isn't held has no Remove; "Send now" during a turn is ignored without a word.
Final: minor (deferred): turning title generation back on picks the first model in the list (Default, i.e. Opus), not Haiku.
Final: minor (deferred): a subagent's row shows a check mark as soon as it is launched.
Final: minor (deferred): a new thread's whole first message goes to the title model, uncut.
Final: minor (deferred): a cleaned title can keep Markdown inside it, or end in a space when cut at 60.
Final: minor (deferred): one unreadable row in the database fails the whole load, and for threads that stops Kapelle starting.
Final: minor (deferred): saving a setting overwrites a config.json that couldn't be read with the defaults; the write isn't atomic.
Final: minor (deferred): a Markdown link with `%20` in a plain path (`docs/my%20file.md`) reports no such file (Task 15's ruling decodes only `file://`).
Final: minor (deferred): `&` in a question's option label is read as a keyboard mnemonic by the Breeze style.
Final: minor (deferred): the reader's title and the model menus' tooltips still guess their text's format (a path or Claude Code's own model descriptions, not an agent's text).
