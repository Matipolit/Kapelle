# Composer live preview Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The composer draws its Markdown as it will look: styled by the parser sent messages are rendered with, symbols hidden on every line but the cursor's.

**Architecture:** `kapelle-core` turns the text into styled runs (UTF-16 ranges with flag bits) with `pulldown-cmark`. A C++ `QSyntaxHighlighter` in `crates/app` takes the runs through cxx, applies them as character formats on the `TextArea`'s document, and hides symbols with a negative absolute letter spacing equal to each one's width. Everything happens inside the document's `contentsChange`, before the frame is drawn.

**Tech Stack:** Rust, pulldown-cmark 0.13, cxx, Qt 6.10 (Gui, Quick, Qml), QML/Kirigami.

**Spec:** `docs/superpowers/specs/2026-12-01-composer-live-preview-design.md`

## Global Constraints

- Never run `cargo fmt`; match the surrounding code's formatting by hand (`CLAUDE.md`).
- Comments and doc comments in the codebase's plain, short sentences; no AI attribution in code.
- Work in a git worktree; right after `git worktree add`, symlink its `target` to the main checkout's (`ln -s ../kapelle/target target`, adjusting the path), add `target` to `.git/info/exclude` if `git status` shows it. Never `cargo clean`.
- With several worktrees live, `touch` the changed sources (and `crates/app/src/qml`) before trusting a `cargo run` (shared target).
- Same parser options as `markdown::placed`: `ENABLE_TABLES | ENABLE_STRIKETHROUGH | ENABLE_TASKLISTS`.
- Heading sizes: H1 1.5×, H2 1.3×, H3 1.15×, H4–H6 1× the base font, all bold.
- Hidden: inline symbols (emphasis, strong, strike, backticks, heading `#`s and their space, link brackets and target, escape backslashes). Always shown, dimmed: list markers, `>`, task `[ ]`, table pipes and delimiter rows, `---` rules, fence lines.
- "The cursor's line" is the `QTextBlock` holding the cursor.
- Commit subjects as in the log: `Composer: …`, `Markdown: …`, `Tools: …`.
- After merging, the version moves a patch (0.6.1 → 0.6.2) per `CLAUDE.md`. That isn't part of these tasks.

## Review Focus

1. **The text size setting changes while a draft is open.** Hidden widths were measured in the old font, so gaps or overlaps would appear. Symbols must stay hidden at the new size (Task 2, `a_new_size_keeps_symbols_hidden`).
2. **Non-ASCII before and inside styled text** (Polish letters, emoji as surrogate pairs). Offsets would drift and style the wrong characters (Task 1, `offsets_are_utf16_units`).
3. **An edit that changes other lines**, such as typing an opening fence above existing text or deleting it again. Lines below must restyle in the same keystroke (Task 2, `edits_restyle_the_lines_they_change`).
4. **A whole draft replaced at once** (switching threads sets `area.text`). Every line must be styled, with no stale formats (Task 2, every case goes through `setPlainText` after attaching).
5. **A very long draft** (a pasted 200 KB log). Parsing on every key press must stay cheap. Measured, not optimised ahead (Task 4, the 200 KB run).

---

### Task 1: Styled runs from the parser

**Files:**
- Create: `crates/core/src/composer_style.rs`
- Modify: `crates/core/src/lib.rs` (add `pub mod composer_style;`)
- Modify: `crates/core/src/markdown.rs:54` (the options become `pub(crate) fn options() -> Options`, used by `placed` and the new module)

**Interfaces:**
- Produces (in `kapelle_core::composer_style`):
  ```rust
  pub const STRONG: u16 = 1 << 0;
  pub const EMPHASIS: u16 = 1 << 1;
  pub const STRIKE: u16 = 1 << 2;
  pub const CODE: u16 = 1 << 3;        // inline code
  pub const LINK: u16 = 1 << 4;        // link text, autolink, image alt
  pub const CODE_BLOCK: u16 = 1 << 5;  // fenced or indented code body
  pub const SYMBOL: u16 = 1 << 6;      // hidden off the cursor's line
  pub const BLOCK_SYMBOL: u16 = 1 << 7; // always shown, dimmed
  pub const HEADING_SHIFT: u16 = 8;    // heading level 1–6 in bits 8..=10, 0 for none
  pub const HEADING_MASK: u16 = 0b111 << HEADING_SHIFT;
  #[derive(Clone, Copy, Debug, PartialEq, Eq)]
  pub struct Run { pub start: u32, pub end: u32, pub flags: u16 } // UTF-16 units, end exclusive
  pub fn runs(source: &str) -> Vec<Run>
  ```
  Runs are sorted, don't overlap, never include a `\n`, have `flags != 0`, and neighbours with equal flags are merged.

**How symbols are found** (the algorithm the tests don't determine):

1. Paint flags per byte while walking `into_offset_iter()`, with a stack of open tags.
2. **Leaf events** (`Text`, `Code`, `Html`, `InlineHtml`, `SoftBreak`, `HardBreak`, `TaskListMarker`, `Rule`, `FootnoteReference`) mark their bytes *covered*:
   - `Text` gets the stack's flags: strong/emphasis/strike/link/image→LINK, heading level, `CODE_BLOCK` inside a code block.
   - `Code` gets `CODE` on its content and `SYMBOL` on the backtick runs at each end. When the content starts and ends with a space and isn't all spaces, one space each side is a `SYMBOL` too.
   - `TaskListMarker` and `Rule` get `BLOCK_SYMBOL` on their non-whitespace bytes.
3. **On `End(tag)`**, each uncovered byte in that element's range (except `\n`) is claimed and marked covered. Inner elements end first, so they claim first. A claimed byte gets the flags of the elements *around* the ending one (not the ending one's own), plus its symbol flag, so a `**` in a heading carries the heading level but not `STRONG`. Which symbol it becomes depends on the element:
   - emphasis, strong, strike, link, image, heading: `SYMBOL` (whitespace included)
   - paragraph: `SYMBOL` on non-whitespace only (escape backslashes), nothing on whitespace
   - any other block (list item, quote, table parts, code block): `BLOCK_SYMBOL` on non-whitespace only
4. Walk the chars once, mapping byte flags to UTF-16 offsets. Emit merged runs, splitting at `\n`.

- [ ] **Step 1: Write the failing tests** in `composer_style.rs`'s `mod tests`

  The helper `marks(source) -> String` gives one char per UTF-16 unit, chosen by the first rule that matches:
  - `SYMBOL` → `h`
  - `BLOCK_SYMBOL` → `d`
  - `CODE_BLOCK` → `K`
  - `CODE` → `C`
  - `LINK` → `L`
  - a heading level → that digit
  - `STRONG` and `EMPHASIS` together → `X`
  - `STRONG` → `B`
  - `EMPHASIS` → `I`
  - `STRIKE` → `S`
  - none → `.`

  A `\n` stays `\n`. The helper `flags_at(source, unit) -> u16` reads one unit's flags.

  ```rust
  #[test]
  fn emphasis_strong_and_strike() {
      assert_eq!(marks("a **b** c"), "..hhBhh..");
      assert_eq!(marks("*i*"), "hIh");
      assert_eq!(marks("~~s~~"), "hhShh");
      assert_eq!(marks("***x***"), "hhhXhhh");
  }

  #[test]
  fn inline_code_hides_its_backticks() {
      assert_eq!(marks("`x`"), "hCh");
      assert_eq!(marks("`` a`b ``"), "hhhCCChhh");
  }

  #[test]
  fn headings_hide_their_hashes_and_carry_their_level() {
      assert_eq!(marks("# T"), "hh1");
      assert_eq!(marks("### abc"), "hhhh333");
      // In a heading, emphasis and its symbols keep the level, for their size.
      assert_eq!(flags_at("# a *b*", 5), EMPHASIS | 1 << HEADING_SHIFT);
      assert_eq!(flags_at("# a *b*", 4), SYMBOL | 1 << HEADING_SHIFT);
  }

  #[test]
  fn links_show_their_text() {
      assert_eq!(marks("[t](u)"), "hLhhhh");
      assert_eq!(marks("<http://x>"), "hLLLLLLLLh");
      assert_eq!(marks("![a](p)"), "hhLhhhh");
  }

  #[test]
  fn escapes_hide_the_backslash() {
      assert_eq!(marks(r"\*x\*"), "h..h.");
  }

  #[test]
  fn block_symbols_are_dimmed() {
      assert_eq!(marks("- a"), "d..");
      assert_eq!(marks("1. a"), "dd..");
      assert_eq!(marks("> q"), "d..");
      assert_eq!(marks("- [ ] t"), "d.d.d..");
      assert_eq!(marks("---"), "ddd");
      assert_eq!(marks("|a|\n|-|"), "d.d\nddd");
      // A list item's continuation keeps its indentation unstyled.
      assert_eq!(marks("- a\n  b"), "d..\n...");
  }

  #[test]
  fn code_blocks() {
      assert_eq!(marks("```rs\nlet x\n```"), "ddddd\nKKKKK\nddd");
      // Open while it is being typed: already code, as the chat shows it.
      assert_eq!(marks("```\nx"), "ddd\nK");
      assert_eq!(marks("    x"), "....K");
  }

  #[test]
  fn offsets_are_utf16_units() {
      assert_eq!(marks("ż **ł** 😀 *e*"), "..hhBhh....hIh");
  }

  #[test]
  fn runs_are_merged_and_never_cross_lines() {
      assert_eq!(runs("**ab**"), vec![
          Run { start: 0, end: 2, flags: SYMBOL },
          Run { start: 2, end: 4, flags: STRONG },
          Run { start: 4, end: 6, flags: SYMBOL },
      ]);
      let text = "**a\nb**";
      let newline = 3;
      assert!(runs(text).iter().all(|run| run.end <= newline || run.start > newline));
  }

  #[test]
  fn what_the_old_highlighting_misread_is_plain() {
      assert_eq!(marks("Question: a::b <T> x_y_z"), ".".repeat(24));
  }
  ```

- [ ] **Step 2: Run the tests to make sure they fail**

  Run: `cargo test -p kapelle-core composer_style`
  Expected: compile error, `runs` not found.

- [ ] **Step 3: Implement `runs(source: &str) -> Vec<Run>`** with the algorithm above, and move the parser options into `markdown::options()`.

- [ ] **Step 4: Run the tests to make sure they pass**

  Run: `cargo test -p kapelle-core composer_style && cargo test -p kapelle-core markdown`
  Expected: all pass, the existing markdown tests included.

- [ ] **Step 5: Commit**

  ```bash
  git add crates/core/src/composer_style.rs crates/core/src/lib.rs crates/core/src/markdown.rs
  git commit -m "Markdown: styled runs of a draft, for the composer"
  ```

---

### Task 2: The C++ highlighter

**Files:**
- Create: `crates/app/src/composer_style.h`, `crates/app/src/composer_style.cpp`, `crates/app/src/composer_style.rs`
- Modify: `crates/app/build.rs` (rerun-if-changed for the three files; moc `composer_style.h` like `activities_watcher.h`; add `src/composer_style.rs` to the bridges and the `.cpp` and moc output to the build; add `"Quick"` to `modules`)
- Modify: `crates/app/src/main.rs` (`mod composer_style;`, and call `composer_style::register()` before `load_qml_from_file`)
- Modify: `NOTES.md` (a short "Composer styling" note: absolute letter spacing of minus the advance hides a character; `QFont::PercentageSpacing` at 0 doesn't, as the spike on 2026-12-01 found; the order of the `contentsChange` connections below)

**Interfaces:**
- Consumes: `kapelle_core::composer_style::{runs, Run}` and the flag constants (Task 1).
- Produces:
  - Rust (`composer_style.rs`): `pub fn register()`. The cxx bridge (`namespace = "kapelle"`) contains:
    - a shared struct `StyleRun { start: u32, end: u32, flags: u16 }`
    - `extern "Rust" fn composer_runs(text: &[u16]) -> Vec<StyleRun>`, which decodes with `String::from_utf16_lossy` (a lone surrogate becomes one U+FFFD, so the offsets hold)
    - `extern "C++" fn register_composer_style()`, plus the test-only `probe_widths` below
  - C++ (`composer_style.h`): `class kapelle::ComposerStyle : public QSyntaxHighlighter` (`Q_OBJECT`), registered by `register_composer_style()` as `qmlRegisterType<ComposerStyle>("kapelle.compose", 1, 0, "ComposerStyle")`. Its QML properties:
    - `QQuickTextDocument *document`: attaches to its `textDocument()`
    - `int cursorPosition`
    - `QFont font`: a change restyles everything
    - `QColor symbolColor`, `QColor linkColor`, `QColor codeBackground`: a change restyles everything
    - `QString codeFamily`: a change restyles everything

    Its public C++ API, for the probe:
    - `void attach(QTextDocument *)`
    - `void setCursorPosition(int)` (−1 reveals no line)
    - `void setFont(const QFont &)`
  - Flag bits in the header copy Task 1's, with a comment naming `kapelle_core::composer_style`.

**What the tests don't determine:**

- **Connections.** `attach` connects the document's `contentsChange` to `parse()` *before* calling `QSyntaxHighlighter::setDocument`, and to `restyleChanged()` after it. Then on each edit:
  1. `parse()` runs first: it re-parses the whole `toPlainText()` into the cached runs.
  2. The base class restyles the edited block with those runs.
  3. `restyleChanged()` runs last: it calls `rehighlightBlock` on every other block whose runs changed.
  - Both slots ignore `contentsChange` with nothing removed and nothing added (format-only changes) and calls while `restyleChanged` is itself running.
- **What changed.** `highlightBlock` stores a hash of the block's runs (relative to the block's start) in a `QTextBlockUserData`. `restyleChanged` compares each block's stored hash with its new runs.
- **Formats.** `flags → QTextCharFormat`, cached by flags:
  - `STRONG`: bold
  - `EMPHASIS`: italic
  - `STRIKE`: struck out
  - `CODE`: `codeFamily` on `codeBackground`
  - `CODE_BLOCK`: `codeFamily`
  - `LINK`: `linkColor`, underlined
  - heading: bold at the scale above
  - `BLOCK_SYMBOL` and revealed `SYMBOL`: `symbolColor`
- **Hidden `SYMBOL`.** Transparent foreground, `QFont::AbsoluteSpacing`, letter spacing of minus the character's advance. Measure the advance in the font that run's other flags give (heading size, bold, code family), from the document's default font. A surrogate pair is measured as one and covered by one format range. Cache by (flags, character).
- **Cursor moves.** `setCursorPosition` restyles only the block left and the block entered, and only when the block number changes.

- [ ] **Step 1: Write the failing test** in `composer_style.rs`'s `mod tests`, through the test-only bridge function

  `fn probe_widths(text: &str, cursor_block: i32, point_size: f64, at: i32, remove: i32, insert: &str, resize: f64) -> Vec<f64>`

  In C++, it does the following:
  1. Creates a `QGuiApplication` once if none exists, with `QT_QPA_PLATFORM=offscreen` unless that's already set.
  2. Builds a `QTextDocument` with a default font of `point_size` and attaches a `ComposerStyle`.
  3. Calls `setPlainText(text)`, then sets the cursor to the start of block `cursor_block` (−1 for none).
  4. With a `QTextCursor` at `at`, deletes `remove` characters, then inserts `insert`. Each is one edit, skipped when empty.
  5. If `resize > 0`, sets the document's default font and the style's `font` to that size.
  6. Returns each block's first line's `naturalTextWidth()`.

  Keep all cases in **one** `#[test]` so the `QGuiApplication` lives on one thread:

  ```rust
  #[test]
  fn composer_styling_in_qt() {
      let widths = |text: &str, cursor: i32| ffi::probe_widths(text, cursor, 11.0, 0, 0, "", 0.0);
      let close = |a: f64, b: f64| (a - b).abs() < 0.5;

      // hidden_symbols_take_no_room
      assert!(close(widths("[ab](http://x) ~~cd~~", -1)[0], widths("ab cd", -1)[0]));
      // the_cursor_line_shows_its_symbols
      assert!(widths("[ab](http://x) ~~cd~~", 0)[0] > widths("ab cd", -1)[0] + 20.0);
      // symbols_in_a_heading_are_measured_in_its_font
      assert!(close(widths("# ab ~~cd~~", -1)[0], widths("# ab cd", -1)[0]));
      // a_new_size_keeps_symbols_hidden
      let resized = ffi::probe_widths("~~ab~~", -1, 11.0, 0, 0, "", 18.0)[0];
      let plain = ffi::probe_widths("ab", -1, 18.0, 0, 0, "", 0.0)[0];
      assert!(close(resized, plain));
      // edits_restyle_the_lines_they_change: a fence typed above makes the lines below code…
      let before = widths("a\n~~b~~", -1)[1];
      let fenced = ffi::probe_widths("a\n~~b~~", -1, 11.0, 0, 0, "```\n", 0.0);
      assert!(fenced[2] > before * 3.0);
      // …and deleting it hides their symbols again.
      let unfenced = ffi::probe_widths("```\na\n~~b~~", -1, 11.0, 0, 4, "", 0.0);
      assert!(close(unfenced[1], before));
  }
  ```

- [ ] **Step 2: Run it to make sure it fails**

  Run: `cargo test -p kapelle composer_styling_in_qt`
  Expected: build error (`probe_widths` / `ComposerStyle` not defined).

- [ ] **Step 3: Implement** `composer_style.{h,cpp,rs}`, the `build.rs` changes, the registration in `main.rs`, and the `NOTES.md` note.

- [ ] **Step 4: Run the tests to make sure they pass**

  Run: `cargo test -p kapelle composer_styling_in_qt && cargo build -p kapelle`
  Expected: PASS, and the build succeeds. If Qt refuses a `QGuiApplication` on the test's thread, stop and report it. Don't work around it.

- [ ] **Step 5: Commit**

  ```bash
  git add crates/app/src/composer_style.* crates/app/build.rs crates/app/src/main.rs NOTES.md
  git commit -m "Composer: a highlighter that draws Markdown as it will look"
  ```

---

### Task 3: The composer uses it

**Files:**
- Modify: `crates/app/src/qml/Composer.qml:436-444` (the `Loader` of `rows/Highlighter.qml` and its comment) and the imports

**Interfaces:**
- Consumes: the `ComposerStyle` QML type, `import kapelle.compose` (Task 2).

- [ ] **Step 1: Replace the `Loader`** inside the `TextArea` with a `ComposerStyle`:

  ```qml
  // Markdown as it will look; its symbols show on the line being edited.
  ComposerStyle {
      document: area.textDocument
      cursorPosition: area.cursorPosition
      font: area.font
      symbolColor: Kirigami.Theme.disabledTextColor
      linkColor: Kirigami.Theme.linkColor
      codeBackground: Qt.alpha(Kirigami.Theme.textColor, 0.08)
      codeFamily: Kirigami.Theme.fixedWidthFont.family
  }
  ```

  Add `import kapelle.compose`. Leave `rows/Highlighter.qml` alone, because code rows use it.

- [ ] **Step 2: Check that the QML loads without complaints**

  Run: `touch crates/app/src/qml && tools/qml-smoke.sh && tools/qml-tests.sh`, the latter with `QT_QPA_PLATFORM=offscreen`.
  Expected: the smoke check prints no QML warnings and exits 0; the QML tests pass.

- [ ] **Step 3: Look at it on the desktop**

  Run: `SHOT_ON_SCREEN=1 tools/shot.sh /tmp/composer.png` to confirm the window comes up. Then ask the user to type into the composer in their own Kapelle build (`cargo run -p kapelle`). They should try:
  - bold, italic, inline code, a heading, a link, a list, a fence
  - moving between lines
  - changing the text size in Settings
  - switching between threads with drafts

  Expected: the user confirms it looks and behaves like the spike.

- [ ] **Step 4: Commit**

  ```bash
  git add crates/app/src/qml/Composer.qml
  git commit -m "Composer: Markdown shown as it will look, not Kate's colours"
  ```

---

### Task 4: Typing latency, measured in Kapelle

**Files:**
- Modify: `crates/app/src/composer_style.cpp`, `.h` (the typing probe)
- Create: `tools/perf/typing.sh`
- Modify: `NOTES.md` (how to run it, and the numbers from Step 3)

**Interfaces:**
- Consumes: `ComposerStyle` (Task 2).
- Produces:
  - **`KAPELLE_TYPING_PROBE=<kilobytes>`**. When it's set, the first `ComposerStyle` given a document does the following, 3 s after that:
    1. Focuses the document's `TextArea` (the `QQuickTextDocument`'s parent item).
    2. If kilobytes > 0, fills the draft with that much Markdown: repeated paragraphs with bold, code and a link per line.
    3. Moves the cursor to the end and types 60 letters, one every 40 ms, as `QKeyEvent` press/release pairs sent to the item's window.
    4. Times each press to the next `QQuickWindow::frameSwapped`, and adds up the time spent in `parse()` and `highlightBlock` per press.
    5. Prints one line to stderr and quits:

       `typing probe: draft <n> KB, styled|plain: key→frame ms median <a> p90 <b> max <c>, styling µs median <d>`
  - **`KAPELLE_TYPING_PROBE_PLAIN=1`** makes `highlightBlock` and `parse()` return at once, for the baseline.
  - **`tools/perf/typing.sh`** follows `tools/perf/measure.sh`: release build, throwaway data, `--seed-demo 40 --open-newest`, the fake `claude`, and `PERF_OFFSCREEN=1` to run off-screen. It runs six probes and prints their six lines:
    - styled and plain, for each of these cases:
      - a 0 KB draft, idle
      - a 200 KB draft, idle
      - a 0 KB draft while a reply streams (`FAKE_CLAUDE_SCENARIO=…/perf_stream.json`, `--send "go"`)

- [ ] **Step 1: Implement the probe and the script.**

- [ ] **Step 2: Run it**

  Run: `tools/perf/typing.sh` on the desktop, and `PERF_OFFSCREEN=1 tools/perf/typing.sh`
  Expected: six lines each.

  The acceptance from the spec: in the 0 KB cases, styled median key→frame is within 0.5 ms of plain. If the 200 KB styled median exceeds plain by more than 2 ms, record it in `NOTES.md` as the trigger for the spec's "re-parse only from the edited block's top-level element". Don't build that here.

- [ ] **Step 3: Write the numbers into `NOTES.md`** under the composer styling note, with the date and the machine (a laptop, Qt 6.10, Wayland).

- [ ] **Step 4: Commit**

  ```bash
  git add crates/app/src/composer_style.cpp crates/app/src/composer_style.h tools/perf/typing.sh NOTES.md
  git commit -m "Tools: a typing probe for the composer's latency"
  ```
