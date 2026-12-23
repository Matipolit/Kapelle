# Review edits Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A toggle per thread that holds each of Claude's file edits until the user accepts it, changes it in an editor, or rejects it.

**Architecture:** Claude Code asks before an edit once Kapelle has sent it `set_permission_mode` `default`; the service answers everything but edits by itself (`allow_unasked`). Pure functions in the core make the proposed file and turn the user's text into the changed input. The window draws a card and zax's `code_editor` from what the service sends it.

**Tech Stack:** Rust 2024, tokio, serde_json; zax (`../zax`); `core/tests/fake_claude.py` as the stand-in agent.

**Spec:** `docs/superpowers/specs/2026-12-22-review-edits-design.md`

## Global Constraints

- Work on a branch `review-edits` in a worktree, its `target` a symlink to the main checkout's (`ln -s ../kapelle/target target`). Never `cargo clean`, never `cargo fmt` over the tree.
- A thread with the toggle off behaves as today: same flags, same requests, same card.
- Everything added to the protocol or the database is optional with `#[serde(default)]`; `SCHEMA_VERSION` stays.
- What the user reads says "computer", not "machine" (`zwin/words_test.rs`).
- A new file in `crates/core/tests/` is added to that folder's `main.rs`.
- Exact words: toggle "Review edits"; buttons "Accept" ("Accept my version" once something was typed), "Edit", "Reject", "Accept the rest of this turn", "Back to the diff", "Claude's version"; notification "Asks to change <file>"; answers "The user kept the file as it was." and, for a rejection without a reason, "The user rejected this change."
- The version moves when the branch is merged (a patch bump), not before.

## Review Focus

1. The user types, then a second edit from a subagent lands in the same file: Accept writes over nothing, and the typed text is still there (Task 5, Task 7).
2. The toggle is turned on and Stop is pressed while an edit waits: the card goes to CANCELLED and the next turn still asks (Task 4).
3. The session ends for being idle or the model is changed, and the next one starts: it asks from its first edit (Task 3, Task 4).
4. The file's path reaches the folder through a symlink, or leaves it by `..`: judged by where it really is, a file not made yet by its nearest folder that exists (Task 4).
5. The edit is to a file with no line break at its end, an empty file, or makes an empty one: what lands is exactly what was shown (Task 2).

---

### Task 1: Tints in zax's code editor

**Files:**
- Modify: `../zax/src/components/code.rs`, `../zax/README.md`
- Test: `../zax/src/tests.rs`

**Interfaces:**
- Produces: `CodeEditor::tints(self, impl IntoProp<Vec<LineTint>>) -> CodeEditor`; a `code_block`'s tints go across its whole box (`blocks.rs`: the scrolled column grows).

- [ ] **Step 1: Failing test** `a_code_editors_tints_follow_what_they_are_given`: an editor of `"a\nb\nc"` with a `Signal<Vec<LineTint>>` holding line 1; the quads in `shown(&d)` hold one of the tint's colour, level with number 2; set to line 2 and then to none, `check_damage` passes each time.
- [ ] **Step 2:** `cargo test --lib tints_follow`: fails, no method `tints`.
- [ ] **Step 3:** Implement it with the call `code_block`'s `.tints()` makes on its text node.
- [ ] **Step 4:** `cargo test --lib` passes.
- [ ] **Step 5:** Commit in zax: `code_editor: tinted lines`.

### Task 2: The proposed file, and the answer

**Files:**
- Create: `crates/core/src/edits.rs` (tests in it); Modify: `crates/core/src/lib.rs`

**Interfaces:**
- Produces:
```rust
/// `Edit`, `Write` or `NotebookEdit`: Claude Code's own, not `mcp__…`.
pub fn is_edit(tool: &str) -> bool;
/// The file it names (`file_path`, or `notebook_path`).
pub fn path_of<'a>(input: &'a Value) -> Option<&'a str>;
pub struct Proposal { pub before: String, pub after: String, pub first_line: usize, pub crlf: bool }
/// `file`: its bytes now, `None` when there is no such file. `Err`: why it can't be edited here.
pub fn propose(tool: &str, input: &Value, file: Option<&[u8]>) -> Result<Proposal, String>;
#[derive(Debug, PartialEq)]
pub enum Outcome { AsWritten, Kept, Changed(Value) }
pub fn outcome(tool: &str, input: &Value, proposal: &Proposal, text: &str) -> Outcome;
/// A result's `structuredPatch` as `window::change` writes a diff; `None` if it isn't one.
pub fn landed(patch: &Value) -> Option<String>;
```
- `before` and `after` have `\n` only; `first_line` counts from 0.

- [ ] **Step 1: Failing tests:**
  - `an_edit_is_made_as_claude_code_makes_it`: one occurrence replaced; `replace_all` all of them; `old_string` missing or there twice without `replace_all` is `Err`; `first_line` is the first line that differs.
  - `a_write_is_the_whole_file`: over a file, and with `file: None` (`before` is `""`).
  - `what_has_no_editor`: `NotebookEdit`, bytes not UTF-8, a file with both `\r\n` and `\n`: `Err` with words for the user.
  - `the_text_says_the_outcome`: `text == after` → `AsWritten`; `text == before` → `Kept`, but for a `Write` of a file that isn't there, where an empty text is `Changed`; else `Changed`.
  - `a_changed_edit_replaces_the_whole_file`: `Changed` has `old_string == before`, `new_string == text`, the same `file_path`, no `replace_all`; a `Write` has `content == text`.
  - `line_endings`: with `crlf`, an `Edit`'s strings have no `\r`; a `Write`'s `content` has `\r\n` at every break.
  - `ends_are_kept`: no last line break stays so; emptying a file gives `new_string: ""`.
  - `a_patch_is_a_diff`: `[{"oldStart":1,…,"lines":[" a","-b","+c"]}]` → `" a\n-b\n+c"`; two hunks are parted by a line `@@`; `[]` → `None`.
- [ ] **Step 2:** `cargo test -p kapelle-core --lib edits::` fails to compile.
- [ ] **Step 3:** Implement. **Step 4:** the same command passes. **Step 5:** Commit `The file an edit would make, and what the user's text answers`.

### Task 3: Claude's side

**Files:**
- Modify: `crates/core/src/agent/mod.rs`, `agent/claude/mod.rs`, `agent/claude/wire.rs`, `agent/prompt.rs`, `crates/core/src/model.rs`, `crates/core/tests/fake_claude.py`
- Test: `crates/core/tests/adapter.rs`, `wire.rs`'s own

**Interfaces:**
- Consumes: `edits::landed`
- Produces: `SessionSpec::review: bool` (false in `new`); `SessionCommand::Review(bool)`; `Answer::Change(Value)` (allowed with this input); `AgentEvent::ReviewRefused { message: String }`; `Adapter::reviews_edits(&self) -> bool` (default `false`, Claude `true`); `ProviderInfo::reviews_edits: bool`; `ItemBody::ToolCall { landed: Option<String>, .. }`, skipped when `None`.

- [ ] **Step 1: Failing tests:**
  - `review_is_a_mode_sent_to_the_process`: started with `review: true`, the first lines in are `initialize`, then `{"type":"control_request","request_id":"kapelle-review-1","request":{"subtype":"set_permission_mode","mode":"default"}}`, before any user line; `--permission-mode` is still `bypassPermissions`. `Review(false)` sends mode `bypassPermissions`; for a session in Accept edits, `acceptEdits`; in Ask, nothing is sent either way.
  - `a_refused_mode_is_told`: a `control_response` with subtype `error` for that id gives `ReviewRefused` with its `error`; a success gives nothing.
  - `a_changed_input_goes_back`: `Answer::Change(v)` replies `behavior: allow`, `updatedInput: v`.
  - `what_landed_is_kept_when_the_user_changed_it`: a result with `userModified: true` and a `structuredPatch` sets `landed`; with `false`, `None`.
  - `without_review_nothing_differs`: argv and the first line in are as they were.
- [ ] **Step 2:** `cargo test -p kapelle-core` for these: fail.
- [ ] **Step 3:** Implement; the ids count up. `fake_claude.py` answers `set_permission_mode` with success, or with an error when the scenario says `"refuse_mode": true`. Add to `KAPELLE_PROMPT`, for every session: "The user may change an edit of yours before it lands. When a tool's result says that they did, what they left is what they want: read the file again and build on that, and don't put yours back."
- [ ] **Step 4:** `cargo test -p kapelle-core` passes. **Step 5:** Commit `Claude's sessions can be asked to ask before each edit`.

### Task 4: What waits

**Files:**
- Modify: `crates/core/src/model.rs`, `protocol.rs`, `service/dispatch.rs`, `service/machine_sessions.rs`, `service/tasks.rs`, `service/notify.rs`, `service/turns/{mod,send,answers}.rs`
- Create: `crates/core/tests/service_review.rs`, `crates/core/tests/scenarios/review_*.json`; Modify: `crates/core/tests/main.rs`

**Interfaces:**
- Consumes: Task 2's `is_edit`, `path_of`, `propose`; Task 3's `Review`, `ReviewRefused`, `reviews_edits`
- Produces:
```rust
Thread { #[serde(default, …)] pub review_edits: bool }
Command::SetReviewEdits { thread: Id, on: bool }
Command::Send { #[serde(default)] review_edits: bool, .. }     // for a thread it makes
Command::AnswerApproval { thread, item, allow, #[serde(default)] message: Option<String>, #[serde(default)] rest: bool }
ItemBody::Approval { #[serde(default, …)] edit: Option<EditAsked>, .. }
pub struct EditAsked { pub path: String /* as shown */, pub diff: String, pub added: u32, pub removed: u32, pub editable: bool, pub changed: bool }
```
- `EditAsked::diff` is `change::of_input` of the input, cut as a tool's input is. It is there only for an edit in the folder with the toggle on.

- [ ] **Step 1: Failing tests in `service_review.rs`:**
  - `only_edits_in_the_folder_wait_in_full_access`: of `Bash`, `Read`, `Edit` in the folder, `Edit` of `~/.claude/x.md` and `Write` in the folder, the first, second and fourth are answered `allow` unasked; the others are items with `edit: Some`.
  - `where_a_file_really_is_decides`: through a symlink into the folder it waits; `folder/../other` doesn't; a new file in a new subfolder waits.
  - `off_nothing_is_sent_and_nothing_waits`; `in_ask_the_toggle_gives_the_card`; `in_accept_edits_edits_wait`.
  - `it_is_turned_on_and_off_in_a_turn`: the process is told each time and not restarted; an edit already waiting still waits.
  - `a_new_session_reviews_from_its_first_edit`: after a change of model.
  - `the_rest_of_the_turn_lands`: `allow: true, rest: true`; the turn's next edit is answered unasked, one from a subagent still at work after the turn's end too; after the thread is at rest, and after the user's next message, edits wait again.
  - `stopped_while_it_waits`: the item is `Cancelled`; the next turn's edit waits.
  - `a_rejection_says_why`: the message is what is given, or "The user rejected this change."
  - `a_refused_mode_turns_it_off`: `review_edits` is false again, and an `Error` item holds the message.
  - `a_task_takes_the_toggle_or_is_refused`: to `claude`, the new thread's `review_edits` is true; to `codex`, the call fails with "The user is reviewing the edits made in this thread, and Codex's can't be reviewed. Do it yourself, or hand it to claude.", and no thread is left; with the toggle off it runs.
  - in `notify.rs`: `an_edit_asks_to_change_its_file`.
- [ ] **Step 2:** `cargo test -p kapelle-core --test integration service_review::` fails.
- [ ] **Step 3:** Implement. The rest-of-turn flag is on `Live`, cleared where `in_turn` turns false, in `stop` and in `send`. Turned on for a thread whose agent can't be reviewed, or whose project goes through the machine service, `SetReviewEdits` does nothing.
- [ ] **Step 4:** `cargo test -p kapelle-core` passes. **Step 5:** Commit `Review edits: an edit waits for the user, the rest doesn't`.

### Task 5: The user's version

**Files:**
- Modify: `crates/core/src/protocol.rs`, `service/dispatch.rs`, `service/turns/answers.rs`; Test: `crates/core/tests/service_review.rs`

**Interfaces:**
- Consumes: `propose`, `outcome`, `Answer::Change`
- Produces:
```rust
Command::ReadProposal { thread: Id, item: Id }
Command::AnswerEdit { thread: Id, item: Id, text: String }
Event::Proposal { thread: Id, item: Id, stale: bool, body: ProposalBody }
pub enum ProposalBody { Text { before: String, after: String, first_line: usize }, None { why: String } }
```
- The service keeps, for each waiting edit, its input and the `Proposal` it last sent; both go with the item.

- [ ] **Step 1: Failing tests:**
  - `a_proposal_is_the_file_with_the_change_made`, read anew at each asking.
  - `what_the_user_typed_lands`: the reply's `updatedInput` is `outcome`'s; the item is `Allowed`, `edit.changed` true.
  - `the_agents_own_text_goes_back_untouched`: the reply has the input as it came, `changed` false.
  - `keeping_the_file_is_a_rejection`: `deny`, "The user kept the file as it was.", the item `Denied`.
  - `a_file_changed_meanwhile_isnt_written_over`: nothing is sent to the process, the item stays pending, and `Event::Proposal { stale: true, .. }` comes with the change made on the file as it is; the next `AnswerEdit` lands.
  - `an_answer_to_what_no_longer_waits_does_nothing`.
- [ ] **Step 2:** the module's tests fail. **Step 3:** Implement. **Step 4:** `cargo test -p kapelle-core` passes. **Step 5:** Commit `Review edits: the user's version of an edit lands`.

### Task 6: The rows

**Files:**
- Modify: `crates/core/src/window/chat.rs`, `window/change.rs`; Test: `window/chat/tests.rs`

**Interfaces:**
- Produces: for an `Approval` with `edit`, a row of kind `RowKind::Edit`: `title` the path, `text` the diff, `added`, `removed`, `status` one of `pending`, `allowed`, `edited`, `denied`, `cancelled`, `data` `{"runs": …, "editable": bool}`. Answered, it is a line that opens (`openable`, `open`), its diff a `RowKind::Diff` row under it; the call's own tool row is then left out, so that the edit shows once.

- [ ] **Step 1: Failing tests:** `an_edit_that_waits_is_a_row_of_its_own` (each status; an approval without `edit` is `RowKind::Approval` as before); `a_tools_row_shows_what_landed` (`landed` drawn instead of the input's diff, its `@@` lines not counted as changes).
- [ ] **Step 2:** fail. **Step 3:** Implement. **Step 4:** `cargo test -p kapelle-core` passes. **Step 5:** Commit `The chat's row for an edit under review`.

### Task 7: The window

**Files:**
- Create: `crates/app/src/zwin/review.rs` (the card and its editor), `crates/app/src/shared/syntax.rs` (zeditor's `src/syntax.rs`, with its tests)
- Modify: `crates/app/src/zwin/{state,chat,composer,mod}.rs`; Test: beside the window's own

**Interfaces:**
- Consumes: `RowKind::Edit`; Task 5's commands and event; `code_editor(..).tints(..)`
- Produces: in `Win`: `set_review(on)`, `read_proposal(item)`, `accept_edit(item)`, `reject_edit(item, why)`, `accept_rest(item)`; in `Shown`: `review: Signal<Option<bool>>` (`None`: not offered), `proposals: Signal<HashMap<Id, Draft>>`;
```rust
pub struct Draft { pub before: String, pub after: String, pub text: Signal<String>, pub first_line: usize, pub editing: bool, pub stale: bool, pub why_not: Option<String> }
```
- `Draft` lives in `Win`, by item, until the item no longer waits: rows and threads come and go without it.

- [ ] **Step 1: Failing tests:**
  - `the_toggle_is_offered_where_it_works`: Claude in a project here, yes; Codex, a project on another computer, one on an invisible screen, a provider from an older service, no.
  - `a_new_chats_toggle_goes_with_its_first_message`.
  - `typed_text_outlives_scrolling_and_another_thread`.
  - `once_typed_accept_lands_the_typed_text`: from the editor and, after Back, from the diff, which then shows the typed version; without typing, `AnswerApproval { allow: true }`.
  - `a_stale_proposal_keeps_what_was_typed`: Accept waits until the user picks "Use the file as it is now", which puts the agent's change on it in the editor.
  - `keys_typed_in_the_card_stay_in_it`: letters, Enter and Escape reach neither the composer nor Stop.
  - `rejecting_asks_why_and_takes_no_answer_too`.
- [ ] **Step 2:** `cargo test -p kapelle zwin::` fails.
- [ ] **Step 3:** Implement. The toggle is a small ghost button beside the mode, lit while on, its icon alone when `compact`. The editor is 20 lines tall at most, `first_line` a third of the way down; tints are `change::lines(before, text)`'s added runs, worked out 150 ms after the last key. Colours: `shared::syntax`.
- [ ] **Step 4:** `cargo test -p kapelle` passes; `cargo clippy --all-targets` has nothing new.
- [ ] **Step 5:** Look at it: `tools/zax-shot.sh` with a made-up waiting edit added to `demo.rs`, as the diff, as the editor and narrow. Fix what is off.
- [ ] **Step 6:** Commit `Review edits: the toggle, the card and its editor`.

### Task 8: The real thing, and the docs

**Files:**
- Create: `crates/core/tests/live_review.rs` (ignored, as the other live tests); Modify: `crates/core/tests/main.rs`, `README.md`, `NOTES.md`, `docs/research/claude-code-2.1.332-stream-json.md`

- [ ] **Step 1:** Live tests with the real Claude Code on Haiku, in a folder of their own: each row of the spec's table through the service; `write_with_crlf`: a changed `Write` over a `\r\n` file comes out with `\r\n`. If it doesn't, `propose` answers `Err` for a `Write` over such a file, and the spec says so.
- [ ] **Step 2:** `KAPELLE_LIVE=1 cargo test -p kapelle-core --test integration live_review:: -- --ignored` passes.
- [ ] **Step 3:** With the window: a small task in a scratch project, toggle on; one edit accepted, one changed, one rejected with a reason, the rest accepted; Claude's last message agrees with what is on the disk.
- [ ] **Step 4:** README ("The composer" and "The chat"), NOTES (what was found), the research note (`set_permission_mode`, `updatedInput` for edits). Commit `Docs: reviewing edits`.
- [ ] **Step 5:** `cargo test` in both crates, once more, whole.
