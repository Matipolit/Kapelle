# Usage Meter Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Kapelle shows the Claude plan's usage in the sidebar, Claude agents are told mid-turn when the 5-hour or weekly limit passes 90% and 97%, and Kapelle and the Plasma widget share one cached reading.

**Architecture:** A `usage` module in `kapelle-core` owns the shared cache file (`$XDG_RUNTIME_DIR/claude-usage/usage.json` + `usage.lock`), fetching through `curl` with Claude Code's token, and reading the endpoint's JSON into limits. The service polls it on a task and sends the window an `Event::Usage`. Claude sessions get `--settings` with hooks that run `kapelle --usage-hook`, which reads only the shared file and a per-session record of what it already said.

**Tech Stack:** Rust 2024 (tokio, serde_json, libc), `curl` and `claude` as subprocesses, Qt Quick/Kirigami QML through qtbridge, Python 3 for the widget.

**Spec:** `docs/superpowers/specs/2026-12-02-usage-meter-design.md`

## Global Constraints

- Never write to `~/.claude/.credentials.json`; a token near expiry (< 180 s) or rejected (401/403) is refreshed only by running `claude auth status --json`, then the file is read again.
- Endpoint: `GET https://api.anthropic.com/api/oauth/usage`, headers `Authorization: Bearer <token>`, `anthropic-beta: oauth-2025-04-20`, `Accept: application/json`, `User-Agent: kapelle/<version>`. The token goes to curl on stdin (`-H @-`), never on its command line.
- Shared folder `dirs::runtime_dir()/claude-usage`, mode `0700`; no runtime dir → the feature is off (no meter, no hook, no prompt line).
- `usage.json` format exactly: `{"version":1,"fetched_at":<unix s|null>,"response":<endpoint JSON|null>,"error":<string|null>,"retry_after":<unix s|null>}`; written to a temporary file in the same folder, then renamed.
- Backoff: 429 → `retry_after = now + 600`; any other failure → `now + 60`; `error` is one of `rate_limited`, `unauthorized`, `offline`, `http_<n>`, `bad_credentials`, `parse`.
- Kapelle's interval: 180 s; 60 s while any limit is at or past 90%.
- Thresholds: amber/first note at 90, red/second note at 97. Meter dims when the reading is older than 600 s. The hook ignores readings older than 900 s.
- The hook watches only the `session` and `weekly_all` kinds.
- Never run `cargo fmt`; match the surrounding style by hand (long lines, `///` doc comments in full sentences, no rustfmt wrapping).
- Work in a worktree on branch `usage-meter`; right after `git worktree add`, `ln -s ../kapelle/target target` (adjust to the main checkout) and add `target` to `.git/info/exclude` if `git status` shows it. Never `cargo clean`.
- Commit messages follow the repo: `Usage: <what>` with a body, ending with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`. No version bump in this branch (that is a separate commit after the merge, per CLAUDE.md).

## Review Focus

- **Two programs fetching at once**: both find the file due; the second, after waiting on the lock, must see the first's fresh `fetched_at` and not fetch. → test `a_fetch_done_while_waiting_for_the_lock_is_used` (Task 1).
- **A failure must not erase the last good reading**: after a 429 the file still has the old `response` and `fetched_at`, and the meter shows it dimmed, not empty. → test `a_failure_keeps_the_last_response` (Task 1).
- **A new window after the reset**: a limit told at 97% before its reset that is at 92% in the next window must be told again (90). → test `a_new_window_is_told_again` (Task 4).
- **The hook must never break a tool call**: garbage stdin, missing file, unreadable `usage-said` folder → exit 0 and print nothing. → test `the_hook_says_nothing_on_bad_input` (Task 4).
- **`resets_at` with an offset and microseconds** (`2026-12-03T05:59:00.123456+00:00`) must parse; today's `parse_time` only takes `Z`. → test `offsets_and_long_fractions_parse` (Task 1).

---

## File Structure

- Create `crates/core/src/usage/mod.rs` — `SharedPaths`, `UsageFile` (the file format), `Limit`, `limits_from_response`, `due`, constants.
- Create `crates/core/src/usage/fetch.rs` — credentials, token refresh, curl, `refresh_shared` (the read-check-lock-fetch-write steps).
- Create `crates/core/src/usage/hook.rs` — `respond` (what the hook prints) and the `usage-said` record.
- Modify `crates/core/src/t3/time.rs` — `parse_time` takes `+00:00`/`-hh:mm` offsets and fractions of any length.
- Modify `crates/core/src/lib.rs` — `pub mod usage;`.
- Modify `crates/core/src/protocol.rs` — `Event::Usage`, `UsageView`.
- Modify `crates/core/src/service/mod.rs` (+ new `crates/core/src/service/usage.rs`) — the poller and merging Codex's limits.
- Modify `crates/core/src/agent/mod.rs`, `agent/claude/mod.rs`, `agent/codex/{wire,server,mod}.rs` — the hook and prompt line per session; Codex's rate limits.
- Modify `crates/app/src/main.rs`, `crates/app/src/remote_modes.rs` — `--usage-hook`, `ServiceConfig::usage`.
- Modify `crates/app/src/ui.rs`, create `crates/app/src/qml/UsageMeter.qml`, modify `crates/app/src/qml/Sidebar.qml` (and `build.rs`'s `QML_DIRS`/qrc list if files are listed there).
- Modify `README.md`.
- Widget repo: `~/Personal-projects/claude-usage-plasmoid/contents/code/claude-usage.py`, `README.md`.

---

### Task 1: The shared file and reading the endpoint's JSON

**Files:**
- Create: `crates/core/src/usage/mod.rs`
- Modify: `crates/core/src/t3/time.rs`, `crates/core/src/lib.rs`

**Interfaces:**
- Produces:
  - `pub struct SharedPaths { pub dir: PathBuf }` with `fn default_place() -> Option<SharedPaths>` (from `dirs::runtime_dir()`), `fn file(&self) -> PathBuf` (`usage.json`), `fn lock(&self) -> PathBuf` (`usage.lock`).
  - `#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)] pub struct UsageFile { pub version: u32, pub fetched_at: Option<i64>, pub response: Option<Value>, pub error: Option<String>, pub retry_after: Option<i64> }` with `fn read(path: &Path) -> Option<UsageFile>` (missing/garbage → `None`) and `fn write(&self, path: &Path) -> io::Result<()>` (temp file + rename, folder made private with `config::ensure_private_dir`).
  - `pub fn due(file: Option<&UsageFile>, now: i64, interval: i64) -> bool`: false when `retry_after > now`; else true when there is no file or no `fetched_at` or `now - fetched_at >= interval`.
  - `#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)] #[serde(rename_all = "camelCase")] pub struct Limit { pub kind: String, pub label: String, pub percent: f64, pub resets_at: Option<i64> /* unix s */ }`
  - `pub fn limits_from_response(response: &Value) -> Vec<Limit>` — from `limits[]` (`kind`, `percent`, `resets_at`, label as the widget's `label_for`: `Session`, `Weekly`, `Monthly`, scope's `model.display_name`/`surface.display_name` joined by ` / ` after ` · `); entries without `percent` skipped; falls back to `five_hour.utilization` → kind `session` and `seven_day.utilization` → kind `weekly_all` when `limits` is absent.
  - `pub const INTERVAL: i64 = 180; pub const NEAR_INTERVAL: i64 = 60; pub const FIRST: f64 = 90.0; pub const SECOND: f64 = 97.0;`

- [ ] **Step 1: Write the failing tests** (in `usage/mod.rs`'s `#[cfg(test)]` and `t3/time.rs`'s tests)

```rust
#[test]
fn offsets_and_long_fractions_parse() {
    assert_eq!(parse_time("2026-12-03T05:59:00.123456+00:00"), parse_time("2026-12-03T05:59:00.123Z"));
    assert_eq!(parse_time("2026-12-03T06:59:00+01:00"), parse_time("2026-12-03T05:59:00Z"));
}

#[test]
fn limits_read_from_the_endpoint() {
    let response = json!({"limits": [
        {"kind": "session", "percent": 31.0, "resets_at": "2026-12-02T12:09:00+00:00"},
        {"kind": "weekly_all", "percent": 91, "resets_at": "2026-12-03T05:59:00+00:00"},
        {"kind": "weekly_scoped", "percent": 22, "scope": {"model": {"display_name": "Fable"}}, "resets_at": "2026-12-03T05:59:00+00:00"},
        {"kind": "monthly_all"}]});
    let limits = limits_from_response(&response);
    assert_eq!(limits.iter().map(|limit| (limit.kind.as_str(), limit.label.as_str(), limit.percent)).collect::<Vec<_>>(),
        [("session", "Session", 31.0), ("weekly_all", "Weekly", 91.0), ("weekly_scoped", "Weekly · Fable", 22.0)]);
    assert_eq!(limits[1].resets_at, Some(1_796_277_540));
}

#[test]
fn the_legacy_blocks_are_read_without_limits() {
    let limits = limits_from_response(&json!({"five_hour": {"utilization": 12.5, "resets_at": null}, "seven_day": {"utilization": 40}}));
    assert_eq!(limits.iter().map(|limit| (limit.kind.as_str(), limit.percent)).collect::<Vec<_>>(), [("session", 12.5), ("weekly_all", 40.0)]);
}

#[test]
fn due_follows_the_interval_and_the_backoff() {
    let fresh = UsageFile { version: 1, fetched_at: Some(1000), ..Default::default() };
    assert!(due(None, 1000, 180));
    assert!(!due(Some(&fresh), 1179, 180));
    assert!(due(Some(&fresh), 1180, 180));
    let backing_off = UsageFile { retry_after: Some(2000), ..fresh.clone() };
    assert!(!due(Some(&backing_off), 1999, 180));
}

#[test]
fn the_file_is_written_whole_and_read_back() {
    let dir = tempfile::tempdir().unwrap();
    let shared = SharedPaths { dir: dir.path().join("claude-usage") };
    let file = UsageFile { version: 1, fetched_at: Some(5), response: Some(json!({"limits": []})), error: None, retry_after: None };
    file.write(&shared.file()).unwrap();
    assert_eq!(UsageFile::read(&shared.file()), Some(file));
    assert_eq!(std::fs::metadata(&shared.dir).unwrap().permissions().mode() & 0o777, 0o700);
    std::fs::write(shared.file(), "not json").unwrap();
    assert_eq!(UsageFile::read(&shared.file()), None);
}
```

- [ ] **Step 2: Run them to see them fail**

Run: `cargo test -p kapelle-core usage:: t3::time`
Expected: compile errors (`usage` module missing), then failures.

- [ ] **Step 3: Implement** `parse_time`'s offsets (subtract the offset; fraction digits beyond 3 dropped), and `usage/mod.rs` as in the Interfaces. Register `pub mod usage;` in `lib.rs`.

- [ ] **Step 4: Run the tests**

Run: `cargo test -p kapelle-core usage:: t3::`
Expected: all pass, the existing T3 time tests included.

- [ ] **Step 5: Commit** — `Usage: the shared reading's file, and limits read from the endpoint`.

---

### Task 2: Fetching, with the lock

**Files:**
- Create: `crates/core/src/usage/fetch.rs`
- Test: in the same file, with stand-in `curl`/`claude` shell scripts in a tempdir

**Interfaces:**
- Consumes: Task 1's `SharedPaths`, `UsageFile`, `due`.
- Produces:
  - `#[derive(Clone, Debug)] pub struct Fetcher { pub shared: SharedPaths, pub credentials: PathBuf /* ~/.claude/.credentials.json */, pub curl: PathBuf, pub claude: PathBuf }`
  - `pub async fn refresh_shared(fetcher: &Fetcher, now: impl Fn() -> i64, interval: i64) -> Option<UsageFile>` — the spec's steps: read; not `due` → return it; else `flock(LOCK_EX)` on `usage.lock` (blocking, on `spawn_blocking`), read again, still due → fetch and write; returns what the file now holds. `None` only when there is no credentials file (the feature stays hidden).
  - `async fn fetch(fetcher: &Fetcher) -> Result<Value, &'static str /* error code */>`; `curl` run as `curl --silent --show-error --max-time 15 -H @- -w "\n%{http_code}" <URL>` with the four headers on stdin; the status line split off the end. 401/403 → `claude auth status --json` (60 s timeout), re-read the token, one retry. Exit code of curl ≠ 0 → `offline`.

- [ ] **Step 1: Write the failing tests** — each writes a stand-in `curl` script that logs its argv and stdin to a file and prints a canned body + status, and a stand-in `claude` that logs it was run (and for the refresh case rewrites the credentials file with a new token).

```rust
#[tokio::test]
async fn a_fresh_file_is_used_without_fetching()            // fetched_at = now-10 → curl never ran
#[tokio::test]
async fn a_due_file_is_fetched_and_written()                // body {"limits":[...]} 200 → file.response == body, fetched_at == now, error None
#[tokio::test]
async fn the_token_goes_on_stdin_not_the_command_line()    // logged argv lacks the token; logged stdin has "Authorization: Bearer tok"
#[tokio::test]
async fn a_token_near_expiry_is_refreshed_by_claude()      // expiresAt = (now+60)*1000 → claude ran first; curl got the new token
#[tokio::test]
async fn a_rejected_token_is_refreshed_once()               // first 401, claude rewrites, then 200 → ok; curl ran twice
#[tokio::test]
async fn a_failure_keeps_the_last_response()                // old file with response R; 429 → response == R, fetched_at unchanged, error "rate_limited", retry_after == now+600
#[tokio::test]
async fn a_fetch_done_while_waiting_for_the_lock_is_used() // hold usage.lock with flock in the test, start refresh_shared, write a fresh file, release → curl never ran
#[tokio::test]
async fn no_credentials_is_none()                           // credentials path missing → None, nothing written
```

Assertions are as in the comments; the credentials file is `{"claudeAiOauth": {"accessToken": "tok", "expiresAt": <ms>}}`.

- [ ] **Step 2: Run them to see them fail** — `cargo test -p kapelle-core usage::fetch` → compile errors.

- [ ] **Step 3: Implement** `fetch.rs` per the Interfaces and Global Constraints (`libc::flock` on an `OpenOptions` file created `0600`). The credentials file is only ever opened for reading.

- [ ] **Step 4: Run** `cargo test -p kapelle-core usage::` → all pass.

- [ ] **Step 5: Commit** — `Usage: fetched with curl and Claude Code's token, one fetch for both programs`.

---

### Task 3: The service's poller, the event, and the README

**Files:**
- Create: `crates/core/src/service/usage.rs`
- Modify: `crates/core/src/service/mod.rs` (`ServiceConfig`, `Internal`, startup), `crates/core/src/protocol.rs`, `crates/app/src/main.rs`, `README.md`
- Test: `crates/core/src/service/usage.rs` unit tests

**Interfaces:**
- Consumes: Task 2's `Fetcher`, `refresh_shared`; Task 1's `limits_from_response`, `INTERVAL`, `NEAR_INTERVAL`, `FIRST`.
- Produces:
  - `ServiceConfig { …, pub usage: Option<Fetcher> }` — `main.rs` fills it when `SharedPaths::default_place()` is `Some`: credentials `dirs::home_dir()/.claude/.credentials.json`, `curl` from `PATH` (`"curl"`), `claude` the same program the Claude adapter runs. Every test config and `--add-project`'s gets `None`.
  - `protocol::UsageView { pub limits: Vec<Limit>, pub codex: Vec<Limit>, pub fetched_at: Option<i64>, pub error: Option<String> }` (camelCase serde) and `Event::Usage { usage: UsageView }`.
  - `fn next_interval(limits: &[Limit]) -> i64` — `NEAR_INTERVAL` if any `percent >= FIRST`, else `INTERVAL`.
  - `Internal::Usage(Option<UsageFile>)` — the poller task loops `refresh_shared` → send → sleep `next_interval`; the service keeps the last `UsageView` and sends `Event::Usage` when it changes. A `None` sends nothing.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn near_a_limit_the_poll_is_faster() {
    let limit = |percent| Limit { kind: "session".into(), label: "Session".into(), percent, resets_at: None };
    assert_eq!(next_interval(&[limit(89.9)]), 180);
    assert_eq!(next_interval(&[limit(90.0)]), 60);
    assert_eq!(next_interval(&[]), 180);
}

#[test]
fn the_view_is_made_from_the_file() // UsageFile with response + error "rate_limited" → UsageView { limits from response, fetched_at, error: Some("rate_limited"), codex: [] }
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core service::usage` → fails to compile.

- [ ] **Step 3: Implement** the view function `fn view(file: &UsageFile, codex: &[Limit]) -> UsageView`, `next_interval`, the task (started where the service starts its other long-lived tasks, only if `usage` is `Some`), and the `Internal::Usage` handling. The task's sleep is a deadline, as the module's doc asks (no tick).

- [ ] **Step 4: Edit the README** — replace "and Kapelle sends nothing anywhere of its own." with "and Kapelle sends nothing anywhere of its own but one question: it asks Anthropic for your plan's usage, with Claude Code's sign-in, for the meter (see below)." and add a **Usage** bullet under "What works": the meter, the shared file at `$XDG_RUNTIME_DIR/claude-usage/usage.json` (shared with the Claude Usage Plasma widget), and the 90%/97% notes to agents.

- [ ] **Step 5: Run** `cargo test -p kapelle-core && cargo build -p kapelle` → pass, builds.

- [ ] **Step 6: Commit** — `Usage: the service polls the shared reading and tells the window`.

---

### Task 4: `kapelle --usage-hook`

**Files:**
- Create: `crates/core/src/usage/hook.rs`
- Modify: `crates/core/src/config.rs` (`Paths::usage_said()` → `runtime_dir/usage-said`), `crates/app/src/main.rs` (flag, `USAGE` text), `crates/app/src/remote_modes.rs` (`usage_hook_mode`)

**Interfaces:**
- Consumes: Task 1's `UsageFile`, `limits_from_response`, `FIRST`, `SECOND`.
- Produces:
  - `pub fn respond(input: &str, file: Option<&UsageFile>, said_dir: &Path, now: i64) -> Option<String>` — the whole JSON line to print, or `None`. Reads `session_id` and `hook_event_name` from `input`. Output: `{"hookSpecificOutput":{"hookEventName":<same>,"additionalContext":<note>}}`.
  - The record: `said_dir/<session_id>`, lines `<kind> <resets_at> <threshold>`; a `session_id` that isn't `[A-Za-z0-9-]{1,64}` is ignored (no file).
  - `pub fn note(limit: &Limit, threshold: f64, now: i64) -> String` — exact copy:
    - first: `Kapelle: your {name} Claude limit is at {p}% and resets {when}. Plan to reach a clean, working state soon: finish or set aside what you're in the middle of, and don't start anything large.`
    - second: `Kapelle: your {name} Claude limit is at {p}% and resets {when}. Stop starting new work. Bring what you're doing to a state that builds and works, commit it, and write down where you got to and what's next.`
    - `{name}`: `5-hour` for `session`, `weekly` for `weekly_all`; `{p}`: rounded down; `{when}`: `at HH:MM (in 40 min)` when under 24 h away (minutes under an hour, else `in N h`), else `Thu 06:59 (in 14 h)`-style `Ddd HH:MM (in N h)`, local time via `libc::localtime_r`; with no reset time known, `and resets {when}` reads `and has no reset time given`.
  - Main: `kapelle [--data <name>] --usage-hook` reads stdin (up to 64 KiB), calls `respond` with `UsageFile::read`, prints, always exits 0, loads no Qt and claims nothing.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn nothing_below_ninety()                        // 89% → None
#[test] fn ninety_is_told_once()                          // 91% → Some(first note); again → None
#[test] fn ninety_seven_after_ninety_is_told()            // 91% told, then 97.5% → Some(second note); again → None
#[test] fn ninety_seven_counts_as_ninety()                // 98% first seen → second note; then 92% same window → None
#[test] fn a_new_window_is_told_again()                   // 97 told with resets_at T; reading at 92 with resets_at T+18000 → first note
#[test] fn each_session_is_told_for_itself()              // session "a" told; session "b" same reading → told
#[test] fn an_old_reading_says_nothing()                  // fetched_at = now - 901 → None
#[test] fn per_model_limits_are_not_watched()             // weekly_scoped at 99 only → None
#[test] fn the_hook_says_nothing_on_bad_input()           // input "garbage", file None, said_dir a file not a folder, session_id "../x" → all None, no panic
#[test] fn the_output_names_the_event()                   // hook_event_name "UserPromptSubmit" → hookSpecificOutput.hookEventName == "UserPromptSubmit"
#[test] fn the_note_says_when()                           // note(session 97.9, resets in 40 min) contains "97%" and "(in 40 min)"; weekly in 14 h contains "(in 14 h)"
```

When both limits are newly over a threshold in one call, both notes go in `additionalContext`, joined by a blank line.

- [ ] **Step 2: Run** `cargo test -p kapelle-core usage::hook` → fails.

- [ ] **Step 3: Implement** `hook.rs`, `Paths::usage_said`, the flag and `usage_hook_mode(paths)` in the same family as `mcp_bridge_mode` (before Qt, before the instance claim).

- [ ] **Step 4: Run** `cargo test -p kapelle-core usage:: && cargo test -p kapelle` → pass. Then by hand: write a `usage.json` with a session at 95% into a temp `XDG_RUNTIME_DIR` and run `echo '{"session_id":"abc","hook_event_name":"PostToolUse"}' | XDG_RUNTIME_DIR=<tmp> cargo run -q -p kapelle -- --usage-hook` → prints the first note once, nothing the second time.

- [ ] **Step 5: Commit** — `Usage: the hook that tells an agent its limit is near`.

---

### Task 5: Sessions get the hook and the prompt line

**Files:**
- Modify: `crates/core/src/agent/mod.rs` (`SessionSpec`), `crates/core/src/agent/claude/mod.rs` (`session_args`), `crates/core/src/agent/codex/wire.rs` (`developerInstructions`), `crates/core/src/service/turns.rs` (`start_session`), every `SessionSpec { … }` literal in tests

**Interfaces:**
- Consumes: `ServiceConfig::usage` (Task 3), `bridge_program`, the data name (`Paths` knows its runtime dir; add the data name to `ServiceConfig` only if `Paths` can't give it — `--usage-hook` only needs `--data <name>`).
- Produces:
  - `SessionSpec { …, pub usage: Option<UsageForAgents> }`, `#[derive(Clone, Debug, PartialEq)] pub struct UsageForAgents { pub hook: String /* the shell command */, pub file: PathBuf }`.
  - Claude: with `usage` set, `--settings` `{"hooks":{"PostToolUse":[{"matcher":"*","hooks":[{"type":"command","command":<hook>,"timeout":10}]}],"UserPromptSubmit":[{"hooks":[{"type":"command","command":<hook>,"timeout":10}]}]}}` for every session; and for local sessions only, `KAPELLE_PROMPT` + `\n\n` + `usage_line(file, true)`.
  - `pub fn usage_line(file: &Path, told: bool) -> String` = `Your Claude plan's usage (the 5-hour and weekly limits) is kept in \`{file}\`, as Anthropic's usage endpoint answered it; read it if the user asks about usage or limits. There is no need to check it otherwise: Kapelle tells you when a limit is near.`
  - Codex: `developerInstructions` = `KAPELLE_PROMPT` + `\n\n` + `usage_line(file, false)` when set (no hook, so the last sentence, from "There is no need", is left out).
  - The hook command: `'<bridge_program>' --data '<name>' --usage-hook`, each part single-quoted with `'` escaped as `'\''`.

- [ ] **Step 1: Write the failing tests** in `agent/claude/mod.rs` and `codex/wire.rs`:

```rust
#[test] fn a_local_session_gets_the_hook_and_the_line()   // --settings parses; hooks.PostToolUse[0].hooks[0].command == hook; --append-system-prompt == KAPELLE_PROMPT + "\n\n" + usage_line(file, true)
#[test] fn a_session_elsewhere_gets_the_hook_not_the_line()// remote spec + usage → --settings present; prompt == KAPELLE_PROMPT + "\n\n" + remote prompt (unchanged)
#[test] fn without_usage_nothing_changes()                 // existing expected args unchanged (the current tests keep passing with usage: None)
#[test] fn codex_is_told_where_the_file_is()               // developerInstructions == KAPELLE_PROMPT + "\n\n" + usage_line(file, false)
#[test] fn the_hook_command_is_quoted()                     // bridge "/opt/it's/kapelle" → "'/opt/it'\\''s/kapelle' --data 'default' --usage-hook"
```

- [ ] **Step 2: Run** `cargo test -p kapelle-core agent::` → fails.

- [ ] **Step 3: Implement**; the service sets `usage` when `ServiceConfig::usage` is `Some`.

- [ ] **Step 4: Run** `cargo test --workspace` → pass (including `crates/core/tests/service_remote_turns.rs`, which strips `KAPELLE_PROMPT`).

- [ ] **Step 5: Live check** that `--settings` adds to the user's own hooks rather than replacing them: in a scratch folder, run `claude -p "run: true" --output-format stream-json --verbose --settings '<the JSON with a hook command that appends to /tmp-scratch/hit>'` with a model of `haiku`; confirm the scratch file was written AND that a hook from `~/.claude/settings.json` (e.g. the SessionStart one) still ran (its output appears in the stream's init/system messages). Write what was seen in the commit message. If it replaces them, stop and report.

- [ ] **Step 6: Commit** — `Usage: Claude sessions get the hook, sessions here the file's path`.

---

### Task 6: Codex's limits

**Files:**
- Modify: `crates/core/src/agent/mod.rs` (`Adapter`), `crates/core/src/agent/codex/{mod,server}.rs`, `crates/core/src/service/usage.rs`, `crates/core/src/service/mod.rs`

**Interfaces:**
- Produces:
  - `Adapter::limits(&self) -> Option<tokio::sync::watch::Receiver<Vec<Limit>>> { None }` (default); Codex's adapter returns one fed by its server.
  - In `server.rs`, a notification with method `account/rateLimits/updated` is not routed by thread: it goes to the watch sender, through `pub fn codex_limits(params: &Value) -> Vec<Limit>` in `codex/wire.rs`: for `rateLimits.primary` and `.secondary` when not null, `Limit { kind: "codex", label: "Codex · 5-hour"` when `windowDurationMins == 300`, `"Codex · weekly"` when `10080`, else `"Codex · <n> h"`, `percent: usedPercent`, `resets_at: resetsAt` (unix s) }`. All-null → empty list (keep the last non-empty one).
  - The service watches each adapter's receiver and re-sends `Event::Usage` with `codex` filled.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn codex_limits_are_read()            // primary {usedPercent: 42, windowDurationMins: 300, resetsAt: 1796277540}, secondary {usedPercent: 7, windowDurationMins: 10080, resetsAt: …} → two Limits, labels as above
#[test] fn null_codex_limits_are_none()       // the recorded fixture's params (all null) → []
```

and a server test beside the existing ones: an `account/rateLimits/updated` line from the stand-in server reaches the watch receiver and is not logged as "for no thread".

- [ ] **Step 2: Run** `cargo test -p kapelle-core codex` → fails.

- [ ] **Step 3: Implement.**

- [ ] **Step 4: Run** `cargo test --workspace` → pass.

- [ ] **Step 5: Commit** — `Usage: Codex's limits, from its app-server`.

---

### Task 7: The meter in the sidebar

**Files:**
- Create: `crates/app/src/qml/UsageMeter.qml`
- Modify: `crates/app/src/ui.rs` (a `usage` property on `Session`, `Event::Usage` handling), `crates/app/src/qml/Sidebar.qml` (above the `Kirigami.Separator` at ~line 503), `crates/app/build.rs` / qrc list if QML files are enumerated there

**Interfaces:**
- Consumes: `Event::Usage { usage: UsageView }`.
- Produces: `qproperty!("usage", Member = usage, Notify = usage_changed)` — `Value`: the `UsageView` as JSON, `null` until the first one.

Layout (from the spec):

```
│ 5h   ███░░░░░░░  31%  2h 10m │
│ Week █████████░  91%  Thu 07 │
├──────────────────────────────┤
│ [+ Add]           [Settings] │
```

- Rows: `session` → `5h`, `weekly_all` → `Week`; a row is missing if its limit is.
- Bar colour: `Kirigami.Theme.highlightColor` below 90, `Kirigami.Theme.neutralTextColor` at ≥ 90, `Kirigami.Theme.negativeTextColor` at ≥ 97.
- Reset text: under 24 h `Hh MMm` (minutes only under an hour), else `Ddd HH` from `Qt.formatDateTime(new Date(s*1000), "ddd HH")`.
- Opacity 0.5 when `Date.now()/1000 - fetchedAt > 600` (re-evaluated by a 60 s `Timer` that only runs while the meter is visible — the existing `Elapsed.qml` shows the pattern).
- Hover `QQC2.ToolTip`: one line per limit and per Codex limit (`label  NN%  resets …`), then `Read HH:MM` or `Last updated N min ago — <error>` when stale/failed.
- `visible: Session.usage !== null && Session.usage.limits.length > 0`.

- [ ] **Step 1: Write the failing test** in `ui.rs`'s tests: `ui.service_event(Event::Usage { usage })` → `ui.session.borrow().usage == serde_json::to_value(&usage)`.

- [ ] **Step 2: Run** `cargo test -p kapelle usage` → fails.

- [ ] **Step 3: Implement** the property and the QML.

- [ ] **Step 4: Run** `cargo test -p kapelle` → pass. Then look at it with the run skill / `--shot` (see `main.rs`'s `--shot` options) in light and dark, with a real reading and with `usage.json` hand-edited to 92% and 98% and an old `fetched_at`; confirm the colours, the dimming and the tooltip. Touch `crates/app/src/qml` before trusting a `cargo run` if other worktrees are building.

- [ ] **Step 5: Commit** — `Usage: the meter at the foot of the sidebar`.

---

### Task 8: The widget shares the file

**Files (in `~/Personal-projects/claude-usage-plasmoid`):**
- Modify: `contents/code/claude-usage.py`, `README.md`

**Interfaces:**
- Consumes: the file format and steps in Global Constraints (same names, same backoff values, interval taken from a new optional argv[1], default 180).
- Produces: unchanged stdout JSON; `normalise(raw)` now runs on the shared `response`. When the file holds an `error` and a `response`, it prints the normalised response (so the widget keeps the reading) — the existing stale UI handles age from `ts`, which becomes `fetched_at`. With an `error` and no `response`, it prints `{"ok": false, "code": <error>, …}` as today.

- [ ] **Step 1: Write the check** — a small `tests/test_shared.py` (stdlib `unittest`, run with `python3 -I -m unittest`) covering: fresh file → no fetch (patch `fetch_usage`), due file → fetch and write, 429 → keeps response and sets `retry_after`, lock held by another process → waits then uses its result.

- [ ] **Step 2: Run** `python3 -I -m unittest discover -s tests` → fails.

- [ ] **Step 3: Implement** with `fcntl.flock`, `os.replace` for the atomic write, `os.makedirs(mode=0o700)`.

- [ ] **Step 4: Run** the tests → pass; then `./contents/code/claude-usage.py` → prints `"ok": true`, and `usage.json` exists; run it again at once → `fetched_at` unchanged (no second request). With Kapelle running, confirm the widget's `ts` and Kapelle's `fetchedAt` match.

- [ ] **Step 5: README** — a "Sharing with Kapelle" section: the file, the lock, that either program fetches when the reading is due.

- [ ] **Step 6: Commit** in the widget repo — `Share one usage reading with Kapelle`.

---

## After the branch

Merge `usage-meter` into `main`, then the version commit per CLAUDE.md: a **patch** bump (0.6.2 → 0.6.3; no schema or protocol change), a CHANGELOG line, `Version: 0.6.3`, tag `v0.6.3`.
