# Notifications Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Desktop notifications (KNotification) when a top-level thread starts waiting for the user or ends its turn, unless the user is looking at it; a click opens the thread.

**Architecture:** The service, which owns the items, notices the transitions when it builds the sidebar's thread views and emits `Event::Notify` with the text ready. The window (`ui.rs`) drops a notification for the thread shown in an active window, tracks which threads have one, and tells QML to show or close them through two signals. A small `Notifier.qml` turns those into `org.kde.notification` `Notification` objects; their default action calls back into `ui.rs`, which raises the window on the thread (activation token, profile switch).

**Tech Stack:** Rust (kapelle-core, kapelle app with qtbridge), QML with `org.kde.notification` (from `qml6-module-org-kde-notifications`), a KNotification `.notifyrc`.

**Spec:** `docs/superpowers/specs/2026-12-14-kapelle-notifications-design.md`

## Global Constraints

- Read `CLAUDE.md`: never run `cargo fmt`, match the surrounding style by hand; each crate's integration tests are one binary (a new test file is a `mod` in that folder's `main.rs`); run one file with `cargo test -p <kapelle-core|kapelle> --test integration <file>::`.
- Work in a git worktree whose `target` is a symlink to the main checkout's `target/` (see the user's CLAUDE.md); never `cargo clean`. Touch the sources you changed (including `crates/app/src/qml`) before trusting a test run: other worktrees share the target.
- Only top-level threads notify: a thread with `thread.task.is_some()` never does.
- Two KNotification events, ids `waiting` and `finished`, component `kapelle`; their names in System Settings: "Waiting for you" and "Turn finished".
- No notification for the thread shown in the window while the window is active.
- One notification per thread at a time; a newer replaces the older.
- No new C++ and no new link dependency: KNotification is used from QML only.

## Review Focus

1. **Kapelle starting with threads already waiting or just finished** must not fire a burst: the first sidebar the service builds is the baseline, never a transition. (Task 1 test.)
2. **A queued message starting the next turn at once** must not notify "finished" between the turns: notify only on a real Working → not Working change as the sidebar sees it. (Task 1 test.)
3. **A project on another machine whose link drops mid-turn** must not say "finished" while the turn is still running on the PC. Find out what `Live` reports while the PC is away (`service/remote_sessions.rs`, `MachineAway`) and cover it. (Task 1 test.)
4. **Settling** (Active → Settled, by the user or by inactivity) and un-settling are not turn ends: no notification. (Task 1 test.)
5. **A click on a notification whose thread was deleted since** raises the window and opens nothing, without a panic or a stale view; a click for a thread in another profile switches to that profile first. (Task 2 tests.)

---

### Task 1: The service notices transitions and emits `Event::Notify`

**Files:**
- Modify: `crates/core/src/protocol.rs` (the event and its kind)
- Modify: `crates/core/src/service/mod.rs` (`emit_sidebar`: compare with the last views, emit)
- Create: `crates/core/src/service/notify.rs` (the transition rule and the texts, pure functions with unit tests)
- Modify: `crates/core/src/store.rs` (`last_reply`)
- Test: `crates/core/tests/service_notify.rs` (new; add `mod service_notify;` to `crates/core/tests/main.rs`)

**Interfaces:**
- Produces:
  - `protocol::NotifyKind` — `enum { Waiting, Finished, Failed }`, serde `camelCase`; `fn event_id(self) -> &'static str`: `"waiting"` for `Waiting`, `"finished"` for `Finished` and `Failed`.
  - `Event::Notify { thread: Id, kind: NotifyKind, title: String, body: String }`.
  - `service::notify::transition(before: Option<&Seen>, now: &Seen) -> Option<NotifyKind>` where `pub(crate) struct Seen { working: bool, needs_user: bool, failed: bool }` (derive `Clone, Copy, PartialEq, Debug`).
  - `Store::last_reply(&self, thread: Id) -> StoreResult<Option<String>>`: the text of the thread's latest `ItemBody::AssistantMessage` (read the last items by `position DESC`, a bounded number, e.g. 200, and take the first assistant message).

- [ ] **Step 1: Unit tests for the rule** in `notify.rs`:

```rust
#[test]
fn starting_to_wait_notifies() {
    assert_eq!(transition(Some(&seen(true, false, false)), &seen(true, true, false)), Some(NotifyKind::Waiting));
}
#[test]
fn a_turn_ending_notifies_and_says_if_it_failed() {
    assert_eq!(transition(Some(&seen(true, false, false)), &seen(false, false, false)), Some(NotifyKind::Finished));
    assert_eq!(transition(Some(&seen(true, false, false)), &seen(false, false, true)), Some(NotifyKind::Failed));
}
#[test]
fn nothing_new_or_nothing_before_is_no_notification() {
    assert_eq!(transition(None, &seen(true, true, false)), None);           // the baseline
    assert_eq!(transition(Some(&seen(true, true, false)), &seen(true, true, false)), None);
    assert_eq!(transition(Some(&seen(false, false, false)), &seen(false, false, false)), None);
    assert_eq!(transition(Some(&seen(true, true, false)), &seen(true, false, false)), None); // answered
}
```
(`seen(working, needs_user, failed)` is a test helper.) Waiting wins over Finished if both change at once (`needs_user` true implies working).

- [ ] **Step 2: Run** `cargo test -p kapelle-core --lib service::notify` — fails (no `transition`).

- [ ] **Step 3: Implement `transition`, `NotifyKind`, `Event::Notify`.** Then the texts in `notify.rs`:
  - `fn title(thread: &Thread, project: Option<&Project>) -> String`: the thread's title, or the project's name when the title is empty.
  - `fn waiting_body(pending: Option<&ItemBody>, task_title: Option<&str>) -> String`: a pending `Question` → its first question's text; a pending `Approval` → `format!("Asks to run {tool}")`; else, when a task of the thread waits → `format!("{task_title} waits for you")`; else `"Waits for you"`.
  - `fn finished_body(kind: NotifyKind, last_reply: Option<&str>, error: Option<&str>) -> String`: Finished → the reply's first non-empty lines, Markdown markers left as they are, cut to 200 characters after a whole word with `…`; Failed → `format!("Stopped with an error: {error}")`, or `"Stopped with an error"`.
  Unit tests for each with those exact strings.

- [ ] **Step 4: Emit from `emit_sidebar`.** Keep `last_seen: RefCell<HashMap<Id, Seen>>` on `Service` (it has `&self`, as `sidebar_sent_at` is a `Cell`). For each view with `thread.task.is_none()`: `Seen { working: view.state == ThreadState::Working, needs_user, failed }`, `transition(previous, &now)`; on `Some(kind)` emit `Event::Notify` **after** the `Event::Sidebar`. Threads gone from `self.threads` are dropped from `last_seen`. The pending item comes from `self.live[&id].session.active` (the `Pending` `Question`/`Approval`, as `Live::needs_user` finds it); a task's title from the child thread that needs the user (`parents_by_tasks` knows which parents; find the child by `task.parent`). The error comes from the thread's last `ItemBody::Error` (via `store.items` only when `failed`, or a bounded query next to `last_reply`).

- [ ] **Step 5: Integration tests** in `service_notify.rs`, with the `Harness` from `tests/common` and the fake Claude scenarios (read `service_requests.rs` and `service_queue.rs` for how a question, an approval and a queued message are driven):
  - `a_turn_that_ends_is_notified_with_its_reply`: send, wait for the turn to end → exactly one `Event::Notify { kind: Finished, body: <start of the fake's reply>, .. }` for that thread.
  - `a_question_is_notified_once_with_its_text`: a scenario that asks → one `Notify { kind: Waiting, body: <question text> }`; answering it gives no second Waiting.
  - `the_first_sidebar_notifies_nothing` (Review Focus 1): a harness whose store already holds a thread; starting the service emits no `Notify`.
  - `a_queued_message_gives_one_finished_not_two` (Review Focus 2).
  - `settling_is_not_a_turn_ending` (Review Focus 4): settle and unsettle an idle thread → no `Notify`.
  - `a_task_never_notifies_but_its_parent_does` : a parent hands a task (as `service_tasks.rs` does); the task's own turn ending emits no `Notify` for the task's id.
  - `a_pc_project_whose_link_drops_mid_turn_is_not_finished` (Review Focus 3): with the remote harness (`remote_common`, see `service_remote_turns.rs`), drop the link while a turn runs → no `Finished` until the turn really ends.

- [ ] **Step 6: Run** `cargo test -p kapelle-core --test integration service_notify::` and `cargo test -p kapelle-core` — all pass.

- [ ] **Step 7: Commit** `Notifications: the service says when a thread waits or ends its turn`.

---

### Task 2: The window decides what to show, and opens the thread on a click

**Files:**
- Modify: `crates/app/src/ui.rs`
- Test: the `#[cfg(test)]` module of `ui.rs` (as its other window tests, which drive `ui.service_event(...)`)

**Interfaces:**
- Consumes: `Event::Notify { thread, kind, title, body }`, `NotifyKind::event_id()` (Task 1).
- Produces (for Task 3's QML):
  - qsignal `notify(thread: String, event: String, title: String, text: String)` — show or replace the thread's notification; `event` is `"waiting"` or `"finished"`.
  - qsignal `unnotify(thread: String)` — close it.
  - qslot `set_window_active(active: bool)` (QML: `Backend.setWindowActive`).
  - qslot `open_notified(thread: String, token: String)` (QML: `Backend.openNotified`), `token` may be empty.

- [ ] **Step 1: Failing tests** in `ui.rs`'s tests (record the signals the way existing tests record others; if signals can't be observed in tests, put the decision in a plain method `fn notification_for(&self, ...) -> Option<...>` and test that):
  - `a_notification_for_the_thread_shown_in_an_active_window_is_dropped`: open thread A, `set_window_active(true)`, `Notify` for A → no `notify`; the same with the window inactive → `notify`; for thread B with the window active → `notify`.
  - `a_waiting_notification_closes_when_the_thread_stops_waiting`: `Notify { Waiting }` for A, then a `Sidebar` where A's `needs_user` is false → `unnotify(A)`. A `Finished` one is not closed by that.
  - `opening_the_thread_closes_its_notification`: `Notify` for A, then pick A → `unnotify(A)`; also when the window becomes active while A is shown.
  - `a_click_opens_the_thread_in_its_profile` (Review Focus 5): two profiles, A in the one not shown; `open_notified(A, "tok")` → the shown profile is A's, A is open, `show_requested` fired, `XDG_ACTIVATION_TOKEN` was set to `"tok"`.
  - `a_click_for_a_deleted_thread_only_shows_the_window` (Review Focus 5): `open_notified` for an unknown id → `show_requested` fired, the open thread unchanged, no panic.

- [ ] **Step 2: Run** `cargo test -p kapelle --lib notif` — fails.

- [ ] **Step 3: Implement.** `Ui` keeps `window_active: Cell<bool>` and `notified: RefCell<HashMap<Id, NotifyKind>>`. `open_notified` sets `XDG_ACTIVATION_TOKEN` exactly as the `UiEvent::Instance` arm does (same `SAFETY` comment), then `show_profile(profile_of_thread(thread))` when it differs, `pick_thread(thread)` if `exists(thread)`, then `show_requested()`. Thread deletion (gone from a `Sidebar`) also `unnotify`s it.

- [ ] **Step 4: Run** `cargo test -p kapelle` — all pass.

- [ ] **Step 5: Commit** `Notifications: shown unless you're looking, and a click opens the thread`.

---

### Task 3: QML, the notifyrc, packaging and a live check

**Files:**
- Create: `crates/app/src/qml/Notifier.qml`
- Modify: `crates/app/src/qml/Main.qml` (instantiate `Notifier`; `onActiveChanged: Backend.setWindowActive(active)` and once at start)
- Create: `crates/app/tests/qml/imports/org/kde/notification/` (a stand-in `Notification` and `NotificationAction` with a `qmldir`, recording `sendEvent()`/`close()` calls, as `imports/kapelle` stands in for Kapelle's C++ types)
- Create: `crates/app/tests/qml/tst_notifier.qml`
- Create: `data/kapelle.notifyrc`
- Modify: `tools/build-deb.py` (install to `usr/share/knotifications6/kapelle.notifyrc`; add `qml6-module-org-kde-notifications` to `RUNTIME_DEPENDS`), `tools/build-arch.py` (install the same; add `knotifications` to `DEPENDS`)
- Modify: `README.md` (what notifications do, where to turn them off), `docs/superpowers/specs/2026-11-25-kapelle-core-design.md` only if a line there says notifications are not built

**Interfaces:**
- Consumes: `session.notify(thread, event, title, text)`, `session.unnotify(thread)`, `Backend.openNotified(thread, token)`, `Backend.setWindowActive(active)` (Task 2).

- [ ] **Step 1: `tst_notifier.qml`** (failing): a `notify` for "a" creates one notification with `componentName: "kapelle"`, `eventId: "waiting"`, the title and text, and calls `sendEvent()`; a second `notify` for "a" closes the first and sends a new one; `unnotify("a")` closes it; activating the default action calls `Backend.openNotified("a", <token>)` (the stand-in Backend records it); a notification closed by the user (`closed()`) is forgotten, so a later `unnotify` doesn't touch a deleted object.

- [ ] **Step 2: Run** `tools/qml-tests.sh` (and with `QT_QPA_PLATFORM=offscreen`) — the new test fails; the known desktop-only failure of `tst_usage_meter.qml`'s `test_folded_it_is_one_line_with_its_fullest_limit` is not yours.

- [ ] **Step 3: Implement `Notifier.qml`**: keeps `{thread: Notification}`; creates each with a `Component` (`autoDelete: false`, destroyed by Notifier after `closed`), `iconName: "kapelle"`, `defaultAction: NotificationAction { label: "Open" }` whose `onActivated` calls `Backend.openNotified(thread, notification.xdgActivationToken)`.

- [ ] **Step 4: `data/kapelle.notifyrc`**:

```ini
[Global]
IconName=kapelle
Comment=Kapelle
DesktopEntry=kapelle

[Event/waiting]
Name=Waiting for you
Comment=A chat waits for your answer or approval
Action=Popup|Sound
Sound=Oxygen-Im-Message-In.ogg

[Event/finished]
Name=Turn finished
Comment=A chat's agent finished its turn
Action=Popup
```
Check the sound file exists under `/usr/share/sounds/` (else leave `Sound` out and `Action=Popup`).

- [ ] **Step 5: Development builds.** Run Kapelle uninstalled (`cargo run`) with the notifyrc absent and see whether a notification appears (`dbus-monitor --session "interface='org.freedesktop.Notifications'"` shows the `Notify` call). If nothing is shown without it, copy it to `~/.local/share/knotifications6/kapelle.notifyrc` and say so in `README.md`'s development section; if it works without, note only that the per-event switches need it.

- [ ] **Step 6: Live check** with the fake agent (as `NOTES.md` describes for running against the fakes, or the `demo` scenarios): a turn ending while another window has focus shows "Turn finished" with the reply's start (seen in `dbus-monitor`); a question shows "Waiting for you"; with the thread shown and the window focused, nothing; a click raises Kapelle on the thread. Write what was seen in `NOTES.md` under a dated heading, with anything learned about KNotification that the code doesn't make obvious.

- [ ] **Step 7: Run** `cargo test -p kapelle-core`, `cargo test -p kapelle`, `tools/qml-tests.sh`, `tools/qml-smoke.sh` — all pass (bar the known usage-meter test on the desktop). `tools/build-deb.py --help` / a dry run if it has one, to check the paths.

- [ ] **Step 8: Commit** `Notifications: shown through KNotification, with Plasma's settings per event`.
