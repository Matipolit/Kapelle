# Readable tool calls: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** an opened tool call reads as what the agent did, on the desktop and the phone, from one set of rules in Rust.

**Architecture:** a new crate, `kapelle-text`, takes a call (kind, title, input, output) and gives its title and an ordered list of parts. The desktop makes chat rows of the parts; the phone loads the same crate through `kapelle-android`, a thin JNI layer, and draws them in Compose. The diff and colouring code moves into `kapelle-text` too, and the phone's Kotlin copies go.

**Tech stack:** Rust (serde, serde_json; `jni` 0.22 in `kapelle-android` only), zax, Kotlin and Compose, Gradle with NDK 29.0.14206865.

**Spec:** `docs/superpowers/specs/2026-12-30-readable-tool-calls-design.md`, with its mockup beside it. Its table "What the user sees" and its appendix of shapes are part of every task here.

## Global constraints

- Nothing stored or sent changes: `SCHEMA_VERSION`, `protocol.rs` and kwire stay as they are.
- `kapelle-text` depends on `serde` and `serde_json` only. Both crates take the workspace's version; integration tests, if any, are one binary (`autotests = false`).
- Never `cargo fmt`, never `cargo clean`. No Claude credit in commits. Before a test run that decides something: `find crates -name '*.rs' -exec touch {} +` (worktrees share `target/`).
- Private chats stay out of the repository: tests use made-up contents.
- The user's Kapelle on the phone (`org.kapelle.android`) is never uninstalled or replaced. Everything measured or tried there is `org.kapelle.android.bench`.
- Phone limits: colouring and diffs no slower than the Kotlin they replace; an opened call up to 16 KB under 2 ms; over 16 KB off the main thread; start at most 10 ms longer; APK at most 1 MB larger.
- Copy, exactly: "Copy as JSON", "Change, 2 places", "Results", "Steps", "Show all (N more lines)".

## Review focus

1. Emoji or Polish letters before a coloured word: on the phone the colours sit on the right letters. (Task 6)
2. A call still running, its input there and no output yet, then its output: the parts are there at once and the output joins them. (Task 5)
3. A reply with thousands of entries, or nested past what the parser takes (128): cut at 40 lines, or shown as raw text; never a crash. (Task 4)
4. Known keys with odd values (`"description": null`, `"limit": "50"`, `"Edits": {}`): shown somewhere, no panic. (Task 4)
5. A search result whose address isn't `http(s)` (`file:`, `javascript:`): plain text, not a link. (Task 4)

---

### Task 1: What the phone does today, and what a bare call into Rust costs

**Files:** create `crates/android/{Cargo.toml,src/lib.rs}`, `android/app/src/androidTest/java/org/kapelle/android/SpeedTest.kt`, `android/app/src/main/java/org/kapelle/android/model/Native.kt`, `tools/perf/phone.py`; modify `Cargo.toml` (workspace), `android/app/build.gradle.kts`, `PERF_LEDGER.md`.

**Produces:** `object Native` (loads `kapelle_android`; `external fun echo(text: String): IntArray?` for now); a Gradle build type `bench` (release's settings, debug key, id suffix `.bench`, `testBuildType` when `-PkapelleBench`); Gradle tasks `cargoArm64`, `cargoX86` (debug only) and `cargoHost`, their output going to the variant's `jniLibs` as a generated source; `tools/perf/phone.py [--serial S]`, which prints a Markdown table.

- [ ] **Step 1:** Workspace member `crates/android`, `crate-type = ["cdylib"]`, `echo` returning the text's UTF-16 length. Every exported function goes through one wrapper that catches a panic and returns null.
- [ ] **Step 2:** Gradle runs `cargo build --release -p kapelle-android --target aarch64-linux-android` with `CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER` the NDK's `aarch64-linux-android33-clang` (`x86_64-linux-android` alike). `testDebugUnitTest` depends on `cargoHost` (`cargo build -p kapelle-android`) and sets `java.library.path` to its folder. A missing NDK or target fails with the `sdkmanager` or `rustup` line to run.
- [ ] **Step 3:** `SpeedTest`, printing medians and 95th percentiles over 300 rounds after 300 to warm up: Kotlin `highlight` of 4 KB of Rust, of a 40-line diff line by line, of a 200 KB file; `changeOf` of a 40-line edit; `echo` of 100 bytes, 4 KB and 200 KB.
- [ ] **Step 4:** `phone.py` builds and installs the bench app and its test, runs `SpeedTest`, then: ten cold starts (`am start -W`, median); against `DemoHost` on this computer, `dumpsys gfxinfo` framestats for 20 flings of the long thread and for a reply streaming in; the APK's size.
- [ ] **Step 5:** Run it on the user's phone. Expected: a full table. Write it in `PERF_LEDGER.md` as "Tool calls in Rust on the phone: before", with the phone's model and Android version.
- [ ] **Step 6:** If `echo` of 4 KB takes over a tenth of what Kotlin takes to colour 4 KB, say so to the user before going on. Commit `Android: a Rust library in the app, and what the phone does today`.

### Task 2: `kapelle-text`, with the diffs and colours moved in

**Files:** create `crates/text/{Cargo.toml,src/lib.rs}`; move `crates/core/src/window/change.rs`, `crates/core/src/highlight.rs` to `crates/text/src/`; modify `crates/core/{Cargo.toml,src/lib.rs,src/model.rs,src/window/mod.rs}`.

**Produces:** `kapelle_text::{change, highlight}`; `kapelle_text::ToolKind` (moved from `model.rs`, same serde names), re-exported at `kapelle_core::{highlight, model::ToolKind, window::change}` so no user of them changes; and in `change.rs`:

```rust
pub enum LineKind { Kept, Added, Removed, Hunk, File }
pub fn kinds(diff: &str) -> Vec<LineKind>;
// Change gains: how many edits it is made of (1 but for several in one call).
pub struct Change { pub diff: String, pub every: bool, pub places: usize }
```

- [ ] **Step 1: Failing tests** in `change.rs`: the two of `ChangeTest.kt` about headers and removed comments, for `kinds`; and `several_edits_are_one_change`:

```rust
let c = of_input(r#"{"Path":"a","Edits":[{"Target":"a","Replacement":"b"},{"Target":"c\nd","Replacement":"c"}]}"#).unwrap();
assert_eq!((c.diff.as_str(), c.places), ("@@ 1 of 2\n-a\n+b\n@@ 2 of 2\n c\n-d", 2));
assert_eq!(of_input(r#"{"Path":"a","Edits":[{"Target":"a","Replacement":"b"}]}"#).unwrap().diff, "-a\n+b");
assert_eq!(of_input(r#"{"Path":"a","Edits":{}}"#), None);
```

- [ ] **Step 2:** they fail. **Step 3:** move and implement; `runs` is made from `kinds`.
- [ ] **Step 4:** `cargo test -p kapelle-text -p kapelle-core -p kapelle` passes. Commit `kapelle-text: the diffs and colours both apps can use`.

### Task 3: Titles

**Files:** create `crates/text/src/title.rs`; modify `crates/core/src/agent/machine.rs` (its `row` rules move here, `row` calling them), `crates/core/src/window/chat.rs`, `crates/app/src/zwin/composer.rs`.

**Produces:** `pub fn head(kind: ToolKind, title: &str, input: &str) -> (ToolKind, String)`; `pub fn alone(title: &str) -> String`. The input is parsed only for a title beginning `File ` or `Run mcp_kapelle_`: `head` runs for every row of a thread.

- [ ] **Step 1: Failing tests:**

| title, input | shown |
|---|---|
| `mcp__atlassian__getJiraIssue` | `Atlassian · Get Jira issue` |
| `mcp__claude_ai_Google_Sheets__get_values` | `Google Sheets · Get values` |
| `other.task_wait` (Codex, kind other) | `Other · Task wait` |
| `update_steps`, `ToolSearch`, `task_wait` | `Update steps`, `Tool search`, `Task wait` |
| `Run mcp_kapelle_be5802e6_Read`, `{"file_path":"/a/b.rs"}` | file read, `/a/b.rs` |
| `Run mcp_kapelle_Bash`, `{"command":"ls\npwd"}` | command, `ls` |
| `File ../../x/y.rs`, `{"Path":"/home/x/y.rs"}` | kind kept, `/home/x/y.rs` |
| `File ../../x/y.rs`, no JSON | as it is |
| a command `git log a.b`, a search `mcp__x`, a `Subagent` | as they are |
| `alone("Run mcp_kapelle_be5802e6_Read")` | `Read` |

- [ ] **Step 2:** they fail. **Step 3:** implement; only `Other` kinds are put into words.
- [ ] **Step 4:** `render` uses `head` for the row's title and kind, `subagent_at` for the last tool, `composer.rs` uses `alone`. `handover.rs` keeps the stored title. A row test: a hashed `Read` has `tool == "fileRead"`.
- [ ] **Step 5:** tests pass. Commit `Tool calls: titles in words`.

### Task 4: A call's parts

**Files:** create `crates/text/src/call.rs`, `crates/text/examples/calls.rs`.

**Consumes:** `change::of_input`, `title::head`. **Produces:**

```rust
pub struct Call<'a> { pub kind: ToolKind, pub title: &'a str, pub input: &'a str, pub output: &'a str }
#[derive(Serialize)] pub struct Shown {
    pub input: Vec<Part>, pub output: Vec<Part>,
    /// Whether "Copy as JSON" is offered for each.
    pub input_json: bool, pub output_json: bool,
}
#[derive(Serialize)] #[serde(tag = "part", rename_all = "camelCase")]
pub enum Part {
    Line { said: String, options: Vec<String> },          // the quiet line; `said` is the description
    Code { text: String, lang: String },
    Diff { title: String, text: String },
    Fields { title: String, fields: Vec<Field> },
    Links { title: String, links: Vec<Link> },
    Steps { title: String, steps: Vec<Step> },
    Text { title: String, text: String },
}
#[derive(Serialize)] pub struct Field { pub depth: u8, pub label: String, pub value: Value }
#[derive(Serialize)] pub enum Value { Group, None, Plain(String), Block(String) }
#[derive(Serialize)] pub struct Link { pub title: String, pub url: String, pub site: String }  // url empty: not a link
#[derive(Serialize)] pub struct Step { pub title: String, pub state: StepState }                // Done, Now, Next
pub fn shown(call: &Call) -> Shown;
/// `+N −N` for a done edit that has none stored; `None` unless it is several edits in one.
pub fn counts(call: &Call) -> Option<(u32, u32)>;
```

- [ ] **Step 1: Failing tests**, one a row of the spec's table and appendix. The ones whose words this plan decides:

| input | parts |
|---|---|
| `{"command":"a\nb","description":"Do it","timeout":600000,"run_in_background":true}` | Line "Do it", [`timeout 10 min`, `in background`]; Code `a\nb`, `sh` |
| `{"command":"ls"}` | Code only |
| `{"CommandLine":"ls","WaitMsBeforeAsync":5000,"toolSummary":"List"}` | Line "List", [`waits 5 s`]; Code |
| Codex's bare `/bin/bash -lc 'ls'` (command, read or search) | Code, `input_json` false |
| `{"file_path":"/a","offset":385,"limit":150}`; offset only 40; limit only 150 | `Lines 385–534`; `From line 40`; `First 150 lines` |
| `{"Path":"/a","StartLine":1,"EndLine":250}` | `Lines 1–250` |
| `{"pattern":"x","path":"crates","glob":"*.rs","-A":1,"output_mode":"content"}` | `In crates`, `files *.rs`, `1 line after` (`content` isn't said; `files_with_matches` is `file names only`, `count` is `counts only`) |
| `{"file_path":"/a","allow_large":true,"new_thing":"x"}` | Line [`allow large`, `new thing: x`] |
| `{"url":"https://x","prompt":"What is it?"}` | Text "Question" |
| `{"steps":[{"status":"done","title":"A"},{"status":"in_progress","title":"B"},{"status":"pending","title":"C"}]}` | Steps Done, Now, Next; `TodoWrite`'s `todos`/`content` alike |
| `{"issueIdOrKey":"A-1","fields":["a","b"],"q":"x\ny","n":{"status":{"name":"To do"},"who":null}}` (other) | `Issue id or key` A-1; `Fields` "a, b"; `Q` Block; `N` Group; depth 1: `Status › name` "To do", `Who` None |

Outputs: `{}` of an edit → none; `{"data":{"key":"A-1"}}` of an other or web tool → Fields; the same of a command, read or search → Text; web search's `Links: […]` → Links "Results" with `site` without `www.`, the text after it as Text, the line repeating the query dropped.

- [ ] **Step 2: Failing tests for the review focus:** a list of 5,000 objects and nesting of 200 give parts without a panic (the latter Text); `null`, wrong types and `Edits: {}` keep every other value; a `file:` or `javascript:` link has an empty `url`.
- [ ] **Step 3: Failing test `nothing_is_lost`:** for every input in these tests, each string, number and `true` in it is in the parts, the title, or the few named as left out (`output_mode: content`, `-n`, `replace_all: false`, `Overwrite`). The helper is `pub fn missing(call: &Call, shown: &Shown) -> Vec<String>`, for the example too.
- [ ] **Step 4:** they fail. **Step 5:** implement, a private function a kind; a key a function took is removed from the object, and `rest` turns what is left into options (plain, under 40 characters) or Fields.
- [ ] **Step 6:** `examples/calls.rs` reads calls as JSON lines on stdin and prints how many panicked, how many lost a value (with the key's name, not the value), and the slowest. A script in the scratchpad feeds it every saved call of this computer, read-only. Expected: 0 panicked, 0 lost; fix what isn't. The keys alone may become tests.
- [ ] **Step 7:** Commit `kapelle-text: what a tool call did, in parts`.

### Task 5: The desktop

**Files:** modify `crates/core/src/window/chat.rs` (and `chat/tests.rs`), `crates/app/src/zwin/{chat,state}.rs`, `crates/core/src/demo.rs`.

**Consumes:** `shown`, `counts`, `Part`. **Produces:** `RowKind::{Line, Fields, Links, Steps}`; `ChatRow.data` holds the part's serde JSON for these; `Code` rows under a call have `title` empty and sit in the panel; `ChatView::json_of(item: Id, output: bool) -> Option<String>`; a row that offers the copy has `data["copy"]` `"input"` or `"output"`.

- [ ] **Step 1: Failing tests** in `chat/tests.rs`: an opened command is Tool, Line, Code, Detail ("Output"); an edit of several is one Diff, "Change, 2 places", counts on the closed row; a call with input and no output yet has its parts, and `item_changed` with the output adds one row and touches no other; 100 fields show 40 and `hidden_lines` 60, `show_all` the rest; `json_of` gives the stored text; cut-off JSON is "Input" as before.
- [ ] **Step 2:** they fail. **Step 3:** implement in `render`, in place of the Input and Output branches; the "Your version, which didn't land" diff stays first.
- [ ] **Step 4: The views** in `zwin/chat.rs`, as in the mockup: Line (description in the text colour, options dim, "Copy as JSON" faint at the right), Fields (labels dim in one column a group, nesting by a hairline at the left), Links (title in the link colour opening by `open_link`, site faint, elided), Steps (check, accent dot, empty ring). Texts are in the chat's one selection.
- [ ] **Step 5:** `demo.rs` gets one call of each kind. `tools/zax-shot.sh` with them opened, in dark and light, wide and at 700 px, looked at beside the mockup.
- [ ] **Step 6:** `KAPELLE` bench of opening the long thread (`zwin/bench.rs`), before and after: no slower. All of `cargo test` passes. Commit `Chat: an opened tool call reads as what was done`.

### Task 6: The phone's diffs and colours from Rust

**Files:** modify `crates/android/src/lib.rs`, `Native.kt`, `model/{Change,Highlight}.kt`, `ui/{Markdown,Rows}.kt`; test `HighlightTest.kt`, `ChangeTest.kt` (assertions unchanged).

**Produces**, all null after a panic:

```kotlin
external fun highlight(code: String, lang: String): IntArray?          // start, end, kind; UTF-16
external fun diff(diff: String, lang: String): IntArray?               // line count, each line's kind, then start, end, kind in the whole diff
external fun change(input: String): Array<String>?                     // diff, "true"/"false" for every, places
external fun lines(old: String, new: String): String?
external fun near(diff: String, around: Int): String?
external fun putIn(diff: String): IntArray?                            // first, count
```

- [ ] **Step 1: Failing tests:** `colours_sit_on_the_right_letters`: `highlight("let s = \"żółw 🐢\"; // ok", "rust")` cut by its positions gives `let`, `"żółw 🐢"`, `// ok`; the same through `diff`. In Rust, a test that a panicking body gives null.
- [ ] **Step 2:** they fail. **Step 3:** implement. `Change.kt` and `Highlight.kt` keep their public names as wrappers, null meaning plain; `MOST_COLOURED` stays; the word lists, `middle` and `diffKinds`' rules are deleted. `DiffBlock` asks once for the whole diff.
- [ ] **Step 4:** `./gradlew :app:testDebugUnitTest` passes. Run `SpeedTest` on the phone, both ways: each piece no slower than Task 1's numbers. One that is slower after one honest try keeps its Kotlin, and the user is told.
- [ ] **Step 5:** Commit `Android: diffs and colours from the desktop's code`.

### Task 7: The phone's tool calls

**Files:** modify `crates/android/src/lib.rs`, `Native.kt`, `ui/{Rows,Work}.kt`, `wear/Watch.kt`, `DemoHost.kt`; create `model/Call.kt`, `ui/CallParts.kt`; test `CallTest.kt`, `WatchTest.kt`.

**Produces:** `external fun shown(kind: String, title: String, input: String, output: String): ByteArray?` (UTF-8 JSON of `Shown`), `external fun head(kind: String, title: String, input: String): Array<String>?` (kind, title), `external fun alone(title: String): String?`; in `Call.kt` the parts as `@Serializable` classes and `fun shownOf(body: ItemBody.ToolCall): Shown?`.

- [ ] **Step 1: Failing tests** in `CallTest.kt`: a command, a Jira reply and a web search decode to their parts; a kind this app doesn't know gives null; `WatchTest`: a hashed `Read` is the file on the watch.
- [ ] **Step 2:** they fail. **Step 3:** implement. `ToolRow` draws the parts, remembered by input and output; over 16 KB they come from `Dispatchers.Default`. Null: "INPUT" and "OUTPUT" as before. A subagent's own children and a task's row stay as they are.
- [ ] **Step 4:** `CallParts.kt` as in the mockup: one "Copy as JSON" at the bottom right, 48 dp to tap, copying `{"input": …, "output": …}` (a text output as a string). Links open only `http(s)`. 40 lines or fields, then "Show all".
- [ ] **Step 5:** `DemoHost` gets one call of each kind; pictures from the emulator, dark and light, looked at beside the mockup.
- [ ] **Step 6:** the JVM tests pass. Commit `Android: an opened tool call reads as what was done`.

### Task 8: After, and what is written down

**Files:** modify `PERF_LEDGER.md`, `README.md` ("Where things are"), `CLAUDE.md` (the versions line's "both crates", the crates and tests lines), `android/README.md` (NDK and targets under Building; the Code line), `tools/build-apk.py` (its docstring and its check for the NDK and targets).

- [ ] **Step 1:** `tools/build-apk.py --test` builds the release APK, arm64 only: at most 1 MB over 3,396,208 bytes, and the watch's unchanged.
- [ ] **Step 2:** `tools/perf/phone.py` on the phone again, with the calls of Task 7 opened while it flings: the same table beside "before", each limit said met or missed.
- [ ] **Step 3:** the documents. Commit `Tool calls in Rust on the phone: after`.
- [ ] **Step 4:** a fresh review of the whole branch; then ask the user about merging. After the merge the version is a patch (0.11.4), as an older Kapelle reads all this writes.
