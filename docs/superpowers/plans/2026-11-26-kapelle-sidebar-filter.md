# Sidebar filter Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A "Filter threads…" field that narrows the sidebar to the threads whose title or project title holds every typed word.

**Architecture:** `view::sidebar` (core, no Qt) takes the filter text as one more input; the app keeps the text and re-derives the rows; QML adds the field.

**Tech Stack:** Rust (kapelle-core view, kapelle app via qtbridge), QML/Kirigami.

**Spec:** `docs/superpowers/specs/2026-11-26-kapelle-sidebar-filter-design.md`

## Global Constraints

- Never run `cargo fmt` over the tree; match the surrounding style by hand (`CLAUDE.md`).
- Every QML label whose text isn't a literal says `textFormat:` (`tools/check-qml-text.py`).
- Placeholder text exactly "Filter threads…"; empty list text exactly "No threads match".
- Shortcut Ctrl+K focuses the field; Esc in it clears it.

## Review Focus

- A filter of only spaces: behaves as no filter (test in Task 1).
- Upper-case letters and non-ASCII titles ("Żółw"): matched case-insensitively (test in Task 1).
- A word matching the project title but not the thread title still keeps the thread (test in Task 1).
- Clicking a project/Settled row while filtering must not change the saved folds (test in Task 2).
- A thread that starts working while filtering appears in Working only if it matches (test in Task 1).

---

### Task 1: The filter in `view::sidebar`

**Files:**
- Modify: `crates/core/src/view.rs` (`sidebar`, its doc comment, its tests)
- Modify: `crates/app/src/ui.rs` (the one call in `refresh_sidebar`: pass `""` for now)

**Interfaces:**
- Produces: `pub fn sidebar(projects: &[Project], threads: &[ThreadView], folds: &Folds, filter: &str) -> Vec<SideRow>`

- [ ] **Step 1: Write the failing tests** (in `view.rs` tests, using the existing `project`, `thread`, `shape` helpers; update existing calls to pass `""`)

```rust
#[test]
fn a_filter_keeps_the_threads_that_match_and_opens_their_groups() {
    let (a, b) = (project("Kapelle", 10), project("Canopy", 20));
    let threads = vec![
        thread(&a, "Chat memory layout", 5, ThreadState::Active, false),
        thread(&a, "Port the composer", 4, ThreadState::Settled, false),
        thread(&b, "Memory of the mixer", 3, ThreadState::Working, false),
        thread(&b, "Żółw w ogrodzie", 2, ThreadState::Settled, false),
    ];
    let projects = vec![a.clone(), b.clone()];
    // Folds that would hide everything: a filter ignores them.
    let folds = Folds { closed_projects: [a.id, b.id].into(), open_settled: Default::default() };
    use SideKind::*;
    assert_eq!(
        shape(&sidebar(&projects, &threads, &folds, "MEMORY")),
        [(WorkingHeader, "Working"), (Working, "Memory of the mixer"), (Project, "Canopy"), (Project, "Kapelle"), (Thread, "Chat memory layout")]
    );
    // Every word must be found, in the thread's or its project's title.
    assert_eq!(
        shape(&sidebar(&projects, &threads, &folds, "kapelle composer")),
        [(Project, "Kapelle"), (SettledHeader, "Settled"), (Settled, "Port the composer")]
    );
    assert_eq!(shape(&sidebar(&projects, &threads, &folds, "ŻÓŁW")).last(), Some(&(Settled, "Żółw w ogrodzie")));
    assert!(sidebar(&projects, &threads, &folds, "nothing like it").is_empty());
    // Spaces alone are no filter.
    assert_eq!(sidebar(&projects, &threads, &folds, "  "), sidebar(&projects, &threads, &folds, ""));
}
```

Also assert in it that the filtered SettledHeader row's `count` is the number of matching settled threads (1 in the second case) and its `open` is true.

- [ ] **Step 2: Run** `cargo test -p kapelle-core --lib a_filter_keeps` — Expected: FAIL (wrong number of arguments, then wrong rows).

- [ ] **Step 3: Implement** the `filter` parameter. Words: `filter.split_whitespace().map(str::to_lowercase)`; with none, today's behaviour exactly. A thread matches when each word is in `title.to_lowercase()` or its project's `title.to_lowercase()`. While filtering: Working shows only matches; a project with no matching thread is skipped (Scratch included); a project with matches is open whatever the folds say; its Settled group lists only matches, unfolded, counted by matches. Mention the filter in the doc comment. Pass `""` from `ui.rs::refresh_sidebar` for now.

- [ ] **Step 4: Run** `cargo test -p kapelle-core --lib view::` and `cargo build -p kapelle` — Expected: PASS, builds.

- [ ] **Step 5: Commit** `View: the sidebar can be narrowed to threads that match a filter`

### Task 2: The field in the window

**Files:**
- Modify: `crates/app/src/ui.rs` (`Ui` gains `filter: RefCell<String>`; `Session` gains `filtering: bool` with qproperty `"filtering"` on a new `filter_changed` signal; slot `set_filter`; `toggle_fold` returns early while filtering; `refresh_sidebar` passes the text)
- Modify: `crates/app/src/qml/Sidebar.qml`
- Test: `crates/app/src/ui.rs` tests

**Interfaces:**
- Consumes: `view::sidebar(…, filter: &str)` from Task 1.
- Produces: QML slot `Backend.setFilter(text: string)`; property `session.filtering: bool`.

- [ ] **Step 1: Write the failing test** in `ui.rs` tests, following how existing tests there drive `Ui` with a Sidebar event (find one that feeds `Event::Sidebar` and reads `sidebar` rows; reuse its helpers): after a sidebar with two threads, `set_filter("one")` leaves only the matching thread row; `toggle_fold("project:<id>")` while filtering leaves `folds` unchanged; `set_filter("")` brings both back and `session.filtering` is false again.

- [ ] **Step 2: Run** `cargo test -p kapelle --lib filter` — Expected: FAIL.

- [ ] **Step 3: Implement** the slot, the property and the early return as listed under Files.

- [ ] **Step 4: QML.** In `Sidebar.qml`, under the "New scratch chat" button, a `Kirigami.SearchField` (`Layout.fillWidth`, margins as the button's, `placeholderText: "Filter threads…"`, `onTextChanged: Backend.setFilter(text)`, `Keys.onEscapePressed: text = ""`). A `Shortcut { sequences: ["Ctrl+K"]; context: Qt.ApplicationShortcut; onActivated: field.forceActiveFocus() }`. Over the list, a `Kirigami.PlaceholderMessage` with `text: "No threads match"`, visible when `root.session.filtering && list.count === 0`. Check `Main.qml` passes `session` to `Sidebar` already (it does: `required property var session`).

- [ ] **Step 5: Verify** `cargo test -p kapelle` and `tools/qml-smoke.sh` (exit 0, no QML warnings), then `tools/shot.sh /tmp/filter.png` and look at it. Expected: the field sits under "New scratch chat", the threads listed as before. (The filtered rows themselves are covered by Steps 1–4.)

- [ ] **Step 6: Commit** `Sidebar: a field that filters the threads by title (Ctrl+K)`
