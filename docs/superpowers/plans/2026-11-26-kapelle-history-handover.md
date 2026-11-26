# History handover Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A thread whose agent starts without its old Claude Code session hands the new session the thread's history in its first message.

**Architecture:** A pure function in `crates/core/src/service/handover.rs` turns a thread's items into the history text; the service marks a session started without `--resume` as owing it and prefixes the first message sent on it.

**Tech Stack:** Rust, kapelle-core service; tests with the fake `claude`.

**Spec:** `docs/superpowers/specs/2026-11-26-kapelle-history-handover-design.md`

## Global Constraints

- Never run `cargo fmt` over the tree (`CLAUDE.md`).
- History budget: `HISTORY_BYTES = 400_000`, whole entries dropped oldest first, then the line "(Earlier parts of the thread are left out.)".
- Notice when the session was missing and history was given, exactly: "Claude Code no longer had this conversation; Kapelle gave the agent the thread's history."
- Notice when there was no session and history was given, exactly: "Kapelle gave the agent the thread's history."
- With no history to give, today's `LOST` notice and behaviour stay.
- The chat's stored `UserMessage` is always the text as typed.

## Review Focus

- A thread whose only item is the message being sent: nothing is prefixed and no notice is added (Task 2 test).
- A huge single entry over the budget on its own (one 500 KB assistant message): it is dropped, the note says so, the history is not empty of structure (Task 1 test).
- A subagent's own items (`parent` set) never appear; the subagent call is one line (Task 1 test).
- The message queued after a missing session (`unanswered`) is the one sent with the history, once (Task 2: the existing lost-session test).
- Changing model mid-thread restarts with `--resume` and must not prefix history (Task 2 test: `owes_history` only when `resume` is `None`).

---

### Task 1: The history text

**Files:**
- Create: `crates/core/src/service/handover.rs` (and `mod handover;` in `service/mod.rs`)

**Interfaces:**
- Produces: `pub(super) fn history(items: &[Item]) -> Option<String>` — the block to put before the user's message, ending in `"\n\n"`; `None` when nothing worth giving comes before the thread's last `UserMessage`.

The block, exactly:

```
<thread-history>
Claude Code no longer has this conversation, so Kapelle, the app the user talks to you in, gives you the thread's history: what the user and you said, and a line for each tool you used. Carry on from it.

{entries}
</thread-history>

```

Entries are blocks joined by a blank line; consecutive tool and approval lines share one block, one per line:
- `UserMessage` → `User: {text}`; `AssistantMessage` → `Claude: {text}`
- `ToolCall` → `- {verb}: {title}` with verb by kind: Command "Ran", FileRead "Read", FileChange "Changed", Search "Searched", Web "Web", Subagent "Subagent", Other "Used"; `" (failed)"` appended when `status == Failed`
- `Question` → per question: `Claude asked: {question}` then a line `The user answered: {answers joined ", "}` or `(Not answered.)` when the state isn't `Answered`
- `Approval` → `- Asked to use {tool}: allowed` / `denied` / `not answered`
- `Reasoning`, `Error`, `Notice`, `TurnStart`, and every item with `parent` set → nothing.
Only items before the last `UserMessage` count. Over `HISTORY_BYTES` (entries' bytes), drop blocks from the oldest until it fits and put `(Earlier parts of the thread are left out.)` as the first block.

- [ ] **Step 1: Write the failing tests** in `handover.rs`:
  - `a_history_in_order`: user "a", reasoning, assistant "one", Command "cargo test", FileChange "src/x.rs" failed, a subagent call "look around" plus a child ToolCall with `parent` = it, a Notice, user "b" (the one being sent) → the block's entries are exactly `"User: a\n\nClaude: one\n\n- Ran: cargo test\n- Changed: src/x.rs (failed)\n- Subagent: look around"`.
  - `questions_and_approvals`: an answered question, a cancelled one, an allowed and a denied approval, then a user message → the lines above.
  - `nothing_before_the_message_is_no_history`: `[user "a"]` → `None`; `[]` → `None`.
  - `the_oldest_goes_first_when_too_long`: user "old" + assistant of 500,000 `x` + user "recent" + assistant "kept" + user "now" → contains "(Earlier parts of the thread are left out.)", "User: recent", "Claude: kept"; doesn't contain "User: old"; whole block under `HISTORY_BYTES + 1_000`.
- [ ] **Step 2: Run** `cargo test -p kapelle-core --lib handover` — Expected: FAIL (function missing).
- [ ] **Step 3: Implement** `history` as above.
- [ ] **Step 4: Run** the same — Expected: PASS.
- [ ] **Step 5: Commit** `Service: a thread's history as text for an agent that lost it`

### Task 2: Giving it to a new session

**Files:**
- Modify: `crates/core/src/service/turns.rs` (`Session` gains `owes_history: bool`, set in `start_session` to `spec.resume.is_none()`; new `fn outgoing(&mut self, thread: Id, text: &str) -> (String, bool)`; `deliver` uses it)
- Modify: `crates/core/src/service/lifetime.rs` (`session_missing` uses it; new notice constant)
- Test: `crates/core/tests/service_lifetime.rs`

**Interfaces:**
- Consumes: `handover::history(&[Item]) -> Option<String>`.
- Produces: `Service::outgoing(thread, text) -> (String, bool)`: when the thread's session owes history, clears the flag and returns `(block + text, true)` if `history(store.items(thread))` is `Some`; otherwise `(text, false)`.

- [ ] **Step 1: Update and write the failing tests** in `service_lifetime.rs`:
  - In `a_lost_session_starts_fresh_with_the_notice`: the notice in `bodies` becomes the session-missing handover notice (Global Constraints); the last user text starts with `"<thread-history>"`, contains `"User: a"` and `"Claude: one"`, and ends with `"</thread-history>\n\nb"`.
  - New `a_thread_without_a_session_is_given_its_history`: `Harness::new("turn")`, send "a", wait Active; `h.stop()`; open `Store::open(&h.database())`, set the thread's `session = None`, `put_thread`; `h.restart()`; send "b", wait Active → items are user "a", assistant, user "b", `ItemBody::notice("Kapelle gave the agent the thread's history.")`, assistant; the last user text contains "User: a" and ends with "b"; the second process's argv has `--session-id`.
  - New `a_first_message_is_sent_as_it_is`: in the same style, the first message of a new thread is sent without `"<thread-history>"` and no notice is added (check `user_texts(&h.log())[0] == "a"`).
  - New `changing_the_model_resumes_without_history`: find the existing test that changes the model mid-thread (grep `started_with` / "model" in `service_turns.rs`) and add the assertion that no user text sent contains `"<thread-history>"`.
- [ ] **Step 2: Run** `cargo test -p kapelle-core --test service_lifetime` — Expected: the updated and new tests FAIL.
- [ ] **Step 3: Implement.** In `deliver`, send `outgoing(thread, text).0`; when it gave history, append the no-session notice right after the user message (after its `ItemAdded`). In `session_missing`, after `start_session` succeeds, take `outgoing(thread, &text)`; append the session-missing handover notice when history was given, else `LOST` (move today's `append_note(LOST)` after the start so the right one is chosen; on a failed start keep `LOST`). `unanswered` keeps the text as typed.
- [ ] **Step 4: Run** `cargo test -p kapelle-core` — Expected: PASS (all core tests, the timing-sensitive ones with `-- --test-threads=1` if they flake under load).
- [ ] **Step 5: Commit** `Service: a new session for a thread with history is given it`

### Task 3: Telling the user

**Files:**
- Modify: `README.md` ("What works": one bullet), `docs/research/claude-code-2.1.332-stream-json.md` (one line under the session/resume notes: sessions are removed after `cleanupPeriodDays`, 30 by default, and Kapelle hands the history over)

- [ ] **Step 1: Write both lines.**
- [ ] **Step 2: Commit** `Docs: a thread carries on when Claude Code has lost its session`
