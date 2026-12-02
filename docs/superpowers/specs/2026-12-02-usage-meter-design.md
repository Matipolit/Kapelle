# Usage meter, and agents told when a limit is near

## Why

The user runs agent loops overnight. When the 5-hour or the weekly limit of
their Claude plan runs out mid-turn, the agent stops wherever it is: half an
edit, nothing committed, no note of where it was. They want the agent to
know the limit is near so it can bring the work to a clean, usable state
first. Most of the time agents shouldn't think about usage at all.

They also want to see the usage in Kapelle, as their Plasma widget
(`~/Personal-projects/claude-usage-plasmoid`) shows it in the panel.

## Goals

- A meter in the window: the 5-hour session and the weekly limit, with
  every other limit (per-model weekly ones) on hover.
- Claude agents told, in the middle of a turn, when a limit passes **90%**
  and again when it passes **97%**, once each per limit per window, with
  the reset time. Silent otherwise.
- Any agent can read the current usage from a file whose path its prompt
  names.
- Kapelle and the widget share one reading: with both running, about one
  request to the endpoint every 3 minutes, not two.

## Non-goals

- Pausing, stopping or resuming loops on its own.
- Codex agents told mid-turn (Codex has no hook for it). Codex threads get
  the file's path in their prompt like Claude's.
- Settings for the thresholds or the interval; they are constants.

## Anti-goals

- Writing to `~/.claude/.credentials.json`. Rotating the refresh token
  under Claude Code would sign the user out. Only Claude Code refreshes it.
- Showing a number that isn't the truth: a reading that can't be had or
  can't be read shows as stale or missing, never as made up.
- Notes that nag: an agent hears each threshold once, not on every tool
  call.

## Constraints

- The README says Kapelle sends nothing anywhere of its own. That changes
  to: Kapelle asks Anthropic for your plan's usage, with Claude Code's
  sign-in, and nothing else.
- Kapelle has no HTTP client and builds TLS nowhere; `curl` is run instead,
  the token given on stdin (`-H @-`) so it isn't on a command line.
- The endpoint (`GET https://api.anthropic.com/api/oauth/usage`, header
  `anthropic-beta: oauth-2025-04-20`) isn't documented and is the one
  Claude Code's own `/usage` uses; it rate-limits hard.
- Sessions of projects on another machine run Claude Code on this
  computer, so the hook runs here for them too.
- Code style: never `cargo fmt`; match the code around.

## Approaches

Where the reading comes from:

- **The endpoint, as the widget does** (chosen): machine-readable JSON
  with every limit, its severity and exact reset time, and no Claude
  process per check.
- `claude -p "/usage"`: costs no tokens and keeps the README's promise,
  but its output is text for people (times like "Dec 3, 6:59am") that a
  Claude Code update can reword, and each check starts a whole `claude`.
- The `rate_limit_event`s Claude Code streams: only ever
  `{"status":"allowed"}`, no percentages.

How agents learn of it:

- **A hook after each tool call and each prompt** (chosen): reaches the
  agent mid-turn, where an overnight limit is actually hit, and costs
  nothing when quiet.
- A file the agent reads when told to: depends on the agent remembering,
  which it is worst at late in a long turn. Kept as well, for asking.
- A note on Kapelle's next message: comes too late in a long turn, and
  `/loop`'s wake-ups never pass through Kapelle.

Sharing with the widget:

- **One shared cache file, filled by whichever needs it** (chosen): each
  works alone, and together they make one program's worth of requests.
- The widget reading Kapelle's: blank whenever Kapelle is closed.
- Kapelle reading the widget's: Kapelle would need Plasma.

## The design

### The shared reading

Folder `$XDG_RUNTIME_DIR/claude-usage/` (made `0700`), named for neither
program:

- `usage.json`, written atomically (temporary file, then rename):

  ```json
  {"version": 1, "fetched_at": 1764670000, "response": { ...the endpoint's JSON... },
   "error": null, "retry_after": null}
  ```

  `response` is the endpoint's body untouched, so each program reads it
  its own way. After a failed fetch the last good `response` and
  `fetched_at` stay; `error` says what failed (`rate_limited`,
  `unauthorized`, `offline`, `http_<n>`) and `retry_after` (unix seconds)
  says when the next try may be. A 429 sets it to 10 minutes on; other
  failures to 1 minute.
- `usage.lock`, taken with `flock` (exclusive) around the fetch.

The steps each program follows to get a reading, given its interval:

1. Read `usage.json`. If `fetched_at` is younger than the interval, or
   `retry_after` is still ahead, use what is there: no request.
2. Otherwise take the lock (waiting for it), read the file again — the
   other may just have fetched — and if it is still due, fetch and write.
3. Fetching: read `claudeAiOauth` from the credentials file. If the token
   expires within 3 minutes, run `claude auth status --json` (Claude Code
   refreshes and saves it) and read the file again. Call the endpoint.
   On 401/403, refresh that way once and try again.

Kapelle's interval is 3 minutes, also near a limit: a minute's interval
past 90% drew a 429 within minutes, and then ten minutes of nothing. The
widget keeps its own (3 minutes by default).

### Kapelle: the reading

A module in `kapelle-core` (`usage.rs`) does the steps above with `curl`,
on a task the service starts. It reads the endpoint's `limits` (with the
legacy `five_hour`/`seven_day` blocks as fallback, as the widget does) into
a list of limits: kind, label (scope folded in: "Weekly · Fable"), percent,
reset time. The service sends the window an event with the list, the time
it was fetched, and the error if the last try failed. With no credentials
file it sends nothing and the meter stays hidden, even when Codex has
reported its limits: the meter is Claude's, Codex's limits only join it on
hover (my call; a Codex-only meter can come later).

Codex already sends `account/rateLimits/updated` after its turns; those
limits go into the same event, labelled as Codex's, and are kept only in
memory.

### Kapelle: the meter

At the bottom of the sidebar, above the separator over Add and Settings:

```
│ 5h   ███░░░░░░░  31%  2h 10m │
│ Week █████████░  91%  Thu 07 │
├──────────────────────────────┤
│ [+ Add]           [Settings] │
```

- One row each for the 5-hour session and the all-models weekly limit:
  bar, percent, time to reset (hours and minutes under a day, else the
  day and hour).
- Amber at 90% and over, red at 97% and over.
- Hovering shows every limit, Codex's included, and when it was read.
- A reading older than 10 minutes dims, with "last updated X ago" on
  hover. No reading at all: no meter.

### Agents: the prompt

`KAPELLE_PROMPT` gains a sentence: the plan's usage is in
`$XDG_RUNTIME_DIR/claude-usage/usage.json` (the real path written in),
should the user ask about it; there is no need to check it otherwise.

Sessions of a project on another machine don't get that sentence: their
file tools run on that machine, where the path means nothing. They still
get the hook, which runs here. (Builder's-check call: a `kapelle` tool for
it would touch the protocol between two Kapelles for little gain.)

### Agents: the hook

Every Claude session Kapelle starts, local or of another machine, gets
`--settings` with hooks on `PostToolUse` and `UserPromptSubmit` running
`<kapelle> --usage-hook`. It must not take away the user's own hooks:
`--settings` adds to their settings rather than replacing them.

`kapelle --usage-hook`:

- reads the hook's JSON on stdin for `session_id`, and `usage.json`;
  never the network; never fails the tool call (any error: exit 0, say
  nothing);
- ignores a reading older than 15 minutes;
- for the session and the all-models weekly limit, finds the highest
  threshold passed (90 or 97) and whether this session has already been
  told it for this window. What it has told is kept in
  `$XDG_RUNTIME_DIR/kapelle/<data>/usage-said/<session_id>`, one line per
  limit: kind, the window's reset time, threshold. A new reset time is a
  new window.
- when there is something new to tell, prints the hook's JSON with
  `additionalContext`:

  - 90%: "Kapelle: your weekly Claude limit is at 91% and resets Thu 06:59
    (in 14 h). Plan to reach a clean, working state soon: finish or set
    aside what you're in the middle of, and don't start anything large."
  - 97%: "Kapelle: your 5-hour Claude limit is at 97% and resets at 02:00
    (in 40 min). Stop starting new work. Bring what you're doing to a
    state that builds and works, commit it, and write down where you got
    to and what's next."

  Telling 97% also counts as having told 90%.

Per-model weekly limits ("Weekly · Fable") are shown in the meter but not
watched by the hook: the user named the 5-hour and the weekly limit, and
approved the design with the hook kept to those two.

### The widget

`contents/code/claude-usage.py` takes the same steps around its fetch and
normalises the shared `response`. What it prints and its QML don't change.
Its README says where the shared file is and that Kapelle shares it.

## Left to the builder

- How the service's task is shaped and how the event reaches the QML.
- How `--usage-hook` finds its data folder (an argument written into the
  hook's command is the obvious way).
- Pruning `usage-said` files of sessions long gone.
- Tests: the reading of the endpoint's JSON, the shared-file steps
  (fresh, due, backing off, the other fetched meanwhile), and the hook's
  once-per-window rule, without the network.
