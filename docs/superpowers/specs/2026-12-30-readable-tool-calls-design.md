# Tool calls that read as what the agent did

## Why

An opened tool call shows what the agent sent as raw JSON, on the desktop and
on the phone. In the user's saved chats (about 60,000 calls) 98% of inputs are
JSON, in 236 shapes. The worst are commands: 8,448 of 33,727 span several
lines and show as one string full of `\n`. The user wants calls parsed and
shown sensibly, for Claude, Codex and Antigravity alike, in both apps.

The user approved a mockup of both apps on 2026-12-30:
`2026-12-30-readable-tool-calls-mockup.html` beside this file (open it with
`#compare`, `#rest` or `#phone` at the end of its address).

## Goals

- An opened call reads as what was done, in every chat, old ones included.
- The rules are written once, in Rust, and both apps use them. The phone's
  Kotlin copies of what the desktop already has in Rust (diffs, code
  colouring) go away.
- The phone app is as fast as before, shown by measurements.

## Non-goals

- Changing what is stored, or what computers and phones send each other.
- Sharing Markdown, the wire codec or the encryption with the phone. They are
  separate code today and work; each could follow later.
- The cards that ask for approval, a subagent's own view, and the look of
  closed rows (but for their titles, and counts on multi-edit calls).
- How Antigravity's calls of Kapelle's own tools are recognised as they
  arrive. Under a name with a hash (`mcp_kapelle_be5802e6_Read`, 563 saved
  calls, the last on 2026-12-21) they aren't, which also touches what is
  allowed without asking: a change of its own, for the user to decide.
- Codex's plan updates, which don't reach the chat as calls today.

## Anti-goals

- Hiding something the agent sent. An option the rules don't know is still
  shown.
- A phone that stutters while a reply streams in or a long thread scrolls.

## Approaches

- **One Rust library in both apps** (the user's pick). The rules exist once,
  and work with paired computers on an older Kapelle. Costs: the Android build
  needs the NDK and a Rust target for each kind of processor, the APK grows,
  and each call between Kotlin and Rust has an overhead.
- **Each app its own code, one shared list of examples** (not picked). No new
  build tools, but the rules are written twice.
- **The computer works it out and sends it** (not picked). Written once, but
  calls are sent twice over, and an older computer still shows JSON.

## What the user sees

As in the approved mockup. Every part keeps the text selectable, cuts at 40
lines with "Show all", and offers "Copy as JSON", which copies the original:
on the desktop at the right of the input's first line and, for a JSON reply,
of the Output line; on the phone once, at the bottom, with input and output.

| call | shown as |
|---|---|
| command | description and options on one quiet line ("timeout 10 min · in background"), then the command with its line breaks, coloured as shell |
| job output, job stop | one quiet line (the job, whether it waits, how long) |
| file read | one quiet line: "Lines 385–534", "From line 40", "First 150 lines"; none for a whole file |
| search | one quiet line: "In crates/core/src · files \*.rs · 1 line after" |
| file change | the diff, as today; several edits in one call are one diff, `@@ 1 of 2` before each, titled "Change, 2 places", with `+N −N` on the closed row |
| web page | the question asked, as text |
| web search | results as links with their site; any text after them follows as text |
| to-do list (`update_steps`, `TodoWrite`) | a checklist |
| anything else | labelled fields: `issueIdOrKey` → "Issue id or key"; long or multi-line text as a block; lists of plain values on one line; nested data indented; a nested object with one plain value on one line ("Status › name") |

- **Output:** shown as text as today. Only where the tool is a web tool or
  "anything else", and the whole output is a JSON object or list, is it shown
  as fields. What a command printed, a file holds or a search found stays text,
  JSON or not. A file change's empty `{}` isn't shown. *(My call.)*
- **Codex's commands, reads and searches** come as the bare shell command, not
  JSON: shown as a command, coloured as shell. What the command reads isn't
  worked out from it. "Copy as JSON" is offered only where there is JSON.
  *(My call.)*
- **Options the rules don't know** join the quiet line as "name: value" when
  short, else follow as fields. Antigravity's `toolSummary` is the description
  when there is no other.
- **What doesn't parse** otherwise (cut off at 256 KB, or text from a tool that
  sends none) shows as it does now.
- **Titles**, worked out when shown, so old chats have them too:
  - `mcp__atlassian__getJiraIssue` → "Atlassian · Get Jira issue"; Codex's
    `server.tool` the same way.
  - `Run mcp_kapelle_be5802e6_Read`: Kapelle's own tool under Antigravity's
    name for it. Shown as that tool is elsewhere: the file, pattern or
    command, with its icon.
  - `File ../../../x/y.rs` → the file's full path from the input, as other
    rows show it, so that clicking it opens the file.
  - Wherever else the user sees a call's title (a subagent's last tool, the
    running work, the watch) it goes through the same rules. Where only the
    title is known, Kapelle's own tool shows by its bare name ("Read"). Notes
    handed to another agent keep the stored title. *(My call.)*

## How it is made

Two new crates in the workspace, with Kapelle's version:

- **`crates/text` (`kapelle-text`)**: depends on `serde` and `serde_json` only.
  Holds `change.rs` and `highlight.rs`, moved from `kapelle-core` (which
  re-exports them where they were), and the new `call.rs`: from a call's kind,
  title, input and output to its title, kind, counts, and an ordered list of
  parts (line, code, diff, fields, links, steps, text).
- **`crates/android` (`kapelle-android`)**: the library the phone app loads,
  a thin JNI layer over `kapelle-text`, and nothing else.

The desktop makes rows of the parts in `window/chat.rs` as it does of diffs
today. The phone draws the parts in Compose; `Change.kt` and `Highlight.kt`
become thin wrappers over the library.

**Between Kotlin and Rust:**

- Few, large calls: one for a whole opened call, one for a whole diff with its
  lines' kinds and colours (today each line is coloured on its own), one for a
  code block. Colours come back as one array of numbers, in UTF-16 positions,
  as Kotlin counts.
- Results are remembered by the row, not asked for on every redraw.
- Input over 16 KB is worked out off the screen's thread; the row shows its
  title meanwhile.
- A panic in Rust is caught at the boundary, and the call shows as raw text.
  It never closes the app.

**The build:** Gradle runs cargo for `arm64-v8a` (phones) and `x86_64` (the
emulator, debug builds only), with the NDK's linker, into the shared
`target/`. The JVM tests load the same library built for this computer.
`tools/build-apk.py` needs no new step from the user, and says what to install
when the NDK or a Rust target is missing. 32-bit phones aren't supported any
more; Android 13 and up, which the app needs, is nearly always 64-bit.

## Performance

Measured on the user's phone, release build, before the change and after, and
written in `PERF_LEDGER.md`. If no phone can be reached, the emulator's
numbers are given as a comparison only, and said to be that.

| what | limit |
|---|---|
| colouring a streamed code block again (4 KB), a 40-line diff, a 200 KB file | no slower than the Kotlin code it replaces |
| working out an opened call, up to 16 KB | under 2 ms, on the screen's thread |
| a 256 KB reply | off the screen's thread; no dropped frames |
| scrolling a long thread; a reply streaming in | no more slow frames than before |
| app start | no more than 10 ms longer |
| APK size (3.4 MB today) | at most 1 MB larger |

The first step of the work is the Kotlin baseline and a bare Rust call from
the phone, so that the overhead is known before anything moves. A piece that
can't meet its limit keeps its Kotlin code, and the user is told which and why.

The desktop is held to its own: opening a long thread takes no longer.

## Tests

- `kapelle-text`: every row of the table above, from real shapes of all three
  agents (their contents made up), unknown options, cut-off JSON, titles.
- All saved calls of this computer run through it once, by hand: no panic, no
  value lost. Not a stored test: the chats are private.
- Phone: the wrappers over the library (positions with emoji and Polish text,
  a caught panic), and the existing diff and colouring tests, unchanged.
- Pictures of both apps beside the mockup, before it is called done.

## Needed from the user

- A yes to installing the Android NDK (720–780 MB to download, more once
  unpacked) and two Rust targets.
- The phone, over USB or wireless debugging, for the two measurements.

## Left to the builder

- The exact form in which parts cross to Kotlin, within the limits above.
- Which JNI binding is used, and how Gradle finds the NDK.
- Wording of options not named here.

## Appendix: the shapes in the saved chats

Input keys by how often (Claude's threads hold some of the others' calls, from
when a thread changed agent). `mcp_kapelle_…` calls add `toolSummary`.

| kind | keys |
|---|---|
| command, Claude and Kapelle's tools | `command`, `description`, `timeout` (ms), `run_in_background`; job tools: `job_id`, `block`, `timeout_ms` |
| command, Antigravity's own | `CommandLine`, `WaitMsBeforeAsync`, `NotificationTimeoutSeconds`, `toolSummary` |
| command, read, search, Codex's own | bare text: `/bin/bash -lc '…'` |
| file read | `file_path`, `offset`, `limit`, `allow_large`; Antigravity's: `Path`, `StartLine`, `EndLine`, `ImageOptions` |
| file change | `file_path` with `old_string`, `new_string`, `replace_all`, or `content`; Antigravity's: `Path` with `Target` and `Replacement`, `Content` and `Overwrite`, or `Edits: [{Target, Replacement}]` |
| search | `pattern`, `path`, `glob`, `output_mode`, `head_limit`, `-A`, `-B`, `-C`, `-n` |
| web | `query`; `url` and `prompt` |
| to-do list, Antigravity's | `update_steps`: `steps: [{status, title}]`, `status` such as `done` |
| others | `ToolSearch` (`query`, `max_results`), `Skill` (`skill`, `args`), `SendMessage`, `task_wait` (`tasks`, `timeout_seconds`), `Monitor`, Jira's (`cloudId`, `issueIdOrKey`, `fields`, `jql`, …) |

Outputs that hold JSON: Antigravity's edits (`{}`), MCP tools' replies (Jira's
`{"data": {…}}`), and Claude's web search: a line, then `Links: [{"title",
"url"}, …]` on one line, then text. Outputs that begin with `[` are mostly not
JSON (`[Image: source: …]`, log lines).

Where a shape isn't here, its keys and types may be read from the saved chats;
what they say doesn't go into the repository.
