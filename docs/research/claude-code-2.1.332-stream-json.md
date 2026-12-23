# Claude Code 2.1.332: the streaming JSON mode Kapelle drives

Probed on 2026-11-25 against the installed `claude` 2.1.332 with tiny
prompts on Haiku, in temporary folders. Everything below was seen in that
output unless it says "not verified". `tools/probe_claude.py` repeats the
probes (a few cents); its raw output isn't kept, because the
`initialize` reply carries the account's e-mail.

## Starting it

```
claude -p --input-format stream-json --output-format stream-json --verbose \
       --include-partial-messages --permission-prompt-tool stdio \
       --permission-mode <mode> --model <value> [--effort <level>] \
       [--session-id <uuid> | --resume <session id>]
```

- `--effort` takes low, medium, high, xhigh, max. `--session-id <uuid>`
  is honoured (`system/init` reports that id). `--resume <id>` continues
  the conversation and keeps the same session id.
- `--permission-mode` choices: acceptEdits, auto, bypassPermissions,
  manual, dontAsk, plan.
- Stdin and stdout carry one JSON object per line. `--verbose` is required
  with `stream-json` output.
- The working directory is the process's cwd.
- Without `--permission-prompt-tool stdio`, `AskUserQuestion` is disabled
  ("AskUserQuestion is disabled for this session") and the model falls
  back to asking in prose. With it, questions and permission prompts come
  to the host as control requests (below). Verified both ways.
- The user's own Claude Code setup applies (settings, CLAUDE.md, plugins,
  hooks, MCP servers) unless `--setting-sources` / `--strict-mcp-config`
  say otherwise. The probe saw the user's SessionStart hook run.

## Host to Claude Code (stdin)

```jsonc
// first line; the reply lists models, commands, the account
{"type":"control_request","request_id":"init1","request":{"subtype":"initialize"}}
// a user turn
{"type":"user","message":{"role":"user","content":[{"type":"text","text":"…"}]}}
// answering a control request from Claude Code
{"type":"control_response","response":{"subtype":"success","request_id":"<theirs>","response":{…}}}
```

- **Several turns on one process work.** After a `result`, another `user`
  line starts the next turn in the same session. Each turn begins with
  its own `system/init`.
- **Closing stdin** ends the process with exit code 0, also right after
  `initialize` with no prompt sent (models arrive in about 1 s, nothing
  is billed).
- **Interrupt.** `{"type":"control_request","request_id":"…","request":{"subtype":"interrupt"}}`
  is answered with a `control_response` (`response: {"still_queued": []}`),
  a `user` message with the text `[Request interrupted by user]`, and
  within about 0.1 s a `result` with `subtype: "error_during_execution"`,
  `is_error: true` and an empty `result`. The process stays usable: the
  next `user` line runs normally. So a `result` with `is_error` that
  follows our own interrupt is a stop, not an error.
- **A session that doesn't exist.** `--resume <unknown id>`: one `result`
  with `subtype: "error_during_execution"`, `is_error: true`,
  `num_turns: 0`; exit code 1; stderr
  `No conversation found with session ID: <id>`. Sessions go missing:
  Claude Code deletes those untouched for `cleanupPeriodDays` (30 by
  default), and files them by folder, so a moved folder loses them.
  Kapelle then starts a new session and hands it the thread's history in
  the first message (`crates/core/src/service/handover.rs`).

`{"subtype":"set_permission_mode","mode":"default"}` as a `control_request`
(verified 2026-12-22 on 2.1.355) changes what the session asks from its next
tool call, in the middle of a turn too, and back again with
`"bypassPermissions"`, for a session started so.

`{"subtype":"apply_flag_settings","settings":{"permissions":{"ask":["Edit"]}}}`
(verified 2026-12-23 on 2.1.355) adds a rule to a running session, which wins
over one that allows; the request then has `matched_ask_rule` (`source:
"flagSettings"`). A project's `ask` rule asks in `bypassPermissions` too,
with `decision_reason_type: "rule"` and `decision_reason_rule_source`.

Not verified: `set_model` control requests; image content blocks in a user
message.

## Claude Code to host (stdout), in the order seen

| `type` / `subtype` | What it carries |
|---|---|
| `system` / `hook_started`, `hook_response` | the user's hooks running; ignored |
| `control_response` / `success` | reply to `initialize`: `response.response` has `models`, `commands`, `agents`, `account`, `claude_code_version`, `current_permission_mode`, `capabilities`, … |
| `system` / `init` | `session_id`, `model` (resolved id), `permissionMode`, `cwd`, `tools`, `slash_commands`, `agents`, `mcp_servers`, `capabilities`, `claude_code_version` |
| `system` / `status` | a status line |
| `rate_limit_event` | `rate_limit_info` |
| `stream_event` | `event` is an Anthropic streaming event: `message_start`, `content_block_start`, `content_block_delta` (`{"type":"text_delta","text":"h"}`), `content_block_stop`, `message_delta`, `message_stop`. Also `parent_tool_use_id`, `api_message_id` |
| `assistant` | a complete message: `message.content` blocks `text`, `tool_use {id,name,input}` (and `thinking`); `parent_tool_use_id` |
| `user` | tool results: `message.content` blocks `tool_result {tool_use_id, content, is_error?}` |
| `control_request` / `can_use_tool` | a prompt for the host (below) |
| `result` / `success` | end of the turn: `is_error`, `result` (final text), `num_turns`, `session_id`, `total_cost_usd`, `stop_reason`, `modelUsage`, `permission_denials` |

The `assistant` message arrived *before* that block's
`content_block_stop`; treat `stream_event`s as the live preview and the
`assistant` message as the truth for a block.

### Models (from `initialize`)

Five entries here, each
`{value, resolvedModel, displayName, description, supportsEffort,
supportedEffortLevels, supportsAdaptiveThinking, supportsFastMode?,
supportsAutoMode, …}`: `default` (→ claude-opus-5-5), `opus`,
`claude-fable-5-2[1m]`, `sonnet`, `haiku`. `value` is what `--model`
takes. All five list effort levels low, medium, high, xhigh, max.

### Questions and permission prompts

```jsonc
{"type":"control_request","request_id":"1e3b…","request":{
  "subtype":"can_use_tool","tool_name":"AskUserQuestion","display_name":"AskUserQuestion",
  "input":{"questions":[{"question":"Do you prefer tea or coffee?","header":"Drink",
           "options":[{"label":"Tea","description":"Prefer tea."},{"label":"Coffee","description":"…"}],
           "multiSelect":false}]},
  "tool_use_id":"toolu_…","requires_user_interaction":true}}
```

Answered (verified) with the input plus an `answers` map from question
text to the chosen label:

```jsonc
{"type":"control_response","response":{"subtype":"success","request_id":"1e3b…",
  "response":{"behavior":"allow","updatedInput":{"questions":[…],"answers":{"Do you prefer tea or coffee?":"Tea"}}}}}
```

Claude Code then emits the tool result ("Your questions have been
answered: …") and carries on.

- **Several choices** (`multiSelect: true`): the labels joined with
  `", "` as one string: `"answers": {"<question>": "Tea, Water"}`.
- **A free-text answer**: any string that isn't one of the labels:
  `"answers": {"<question>": "Neither, I drink mate"}`. The tool result
  then reads `The user answered: …`.

A permission prompt for an ordinary tool (seen with
`--permission-mode manual` and a Bash command) is the same request:

```jsonc
{"subtype":"can_use_tool","tool_name":"Bash","display_name":"Bash",
 "input":{"command":"echo kapelle-probe > probe.txt","description":"Write …"},
 "description":"Write …","permission_suggestions":[…],"blocked_path":"…","tool_use_id":"toolu_…"}
```

- Allow: `"response": {"behavior":"allow","updatedInput":<the input, unchanged>}`;
  the tool runs.
- Deny: `"response": {"behavior":"deny","message":"The user said no."}`;
  the tool result is that message with `is_error`, and the turn carries
  on (the model said it was denied and stopped).

- Allow with a changed `updatedInput` (verified 2026-12-22 on 2.1.355): an
  `Edit` or `Write` lands as changed, its result says "The user modified your
  proposed changes before accepting them." and has `userModified: true` with
  the `structuredPatch` of what landed. `old_string` may be the whole file.
  An `Edit`'s strings need `\n`, whatever the file has; a `Write` is saved as
  sent. Two `Edit`s in one message are asked one after the other; a
  subagent's asks with its `agent_id`.

## The one-off run for titles

```
claude -p --model haiku --output-format json --tools "" --no-session-persistence \
       --strict-mcp-config --setting-sources "" --system-prompt "<instructions>"   < text
```

prints one JSON object with `result` (the text), `is_error` and
`total_cost_usd`. Seen: 0.9 s, 930 input tokens, $0.0003.

## Tool calls, as recorded in `crates/core/tests/fixtures/claude/tools.ndjson`

- Every `assistant` event carries exactly one content block; a message
  with several blocks arrives as several events with the same
  `message.id`, which equals the `api_message_id` of its `stream_event`s.
- Inputs: `Write {file_path, content}`, `Read {file_path}`,
  `Edit {file_path, old_string, new_string, replace_all}`,
  `Bash {command, description}`, `Agent {description, subagent_type, prompt}`.
- A `user` event with a tool result also has a top-level
  `tool_use_result`: for `Write` and `Edit` an object with
  `structuredPatch` (hunks whose `lines` start with `+`, `-` or a space),
  for `Bash` `{stdout, stderr, interrupted, …}`, for a failure a string.
  The `tool_result` block's `is_error` marks a failed call.

## Reasoning (`thinking.ndjson`)

`content_block_start` with a `thinking` block, `thinking_delta`s and a
`signature_delta`, then an `assistant` event with a `thinking` block. On
this setup the thinking text is empty throughout (only
`system/thinking_tokens` estimates arrive), so there is nothing to show
but that reasoning happened.

## Subagents and background work (`subagent.ndjson`)

The subagent tool is `Agent`, and it runs in the background:

1. `assistant` with `tool_use` `Agent`; `system/background_tasks_changed`
   with `tasks: [{task_id, task_type: "local_agent", subagent_type, description}]`;
   `system/task_started {task_id, tool_use_id, is_backgrounded: true, …}`;
   the tool's result ("Async agent launched successfully…").
2. The parent turn goes on and ends with its own `result` while the
   subagent still runs.
3. The subagent's `assistant` and `user` events arrive with
   `parent_tool_use_id` set to the `Agent` call's id (and `agent_id` on
   the `user` ones), before and after that `result`.
   `system/task_progress` reports its last tool.
4. `system/task_updated {patch: {status: "completed"}}`,
   `system/task_notification {status, summary, tool_use_id}`,
   `system/background_tasks_changed {tasks: []}`.
5. Claude Code then starts a new turn by itself: `system/init`, an
   `assistant` message, a `result`.

`task_started` carries the `tool_use_id` of the `Agent` call that started
the task; `task_progress` has `last_tool_name` (and `usage`). Kapelle shows
running tasks with these, in a strip above the composer.

Not verified: whether `interrupt` stops a background subagent; the shape of
a background `Bash` task (taken as any `task_type` but `local_agent`, its
`description` or `command` shown).

## Slash commands (verified 2026-11-25)

Sent as an ordinary user message, a slash command runs in headless mode.
`/context`: one `assistant` message with `model: "<synthetic>"`, usage all
zeros, its text the Markdown report; then `result` with `num_turns: 0` and
`total_cost_usd: 0`. The commands on offer are in the `initialize` reply
(`commands: [{name, description, argumentHint}]`, 78 on this machine:
built-ins, the user's skills, plugins' commands), and depend on the folder.

## Context use

Every `assistant` message has `message.usage` and `message.model`; the
`result`'s `modelUsage` has each model's `contextWindow` (1,000,000 for
`claude-haiku-5-5`). The context in use after a message is its
`input_tokens + cache_read_input_tokens + cache_creation_input_tokens +
output_tokens`.

## Compaction (`compact.ndjson`, `compact-failed.ndjson`; verified 2026-11-26)

`/compact` sent as a user message, after one turn:

1. `system/status` with `status: "compacting"`. Nothing streams while it
   works (the `SessionStart:compact` hooks run).
2. `system/status` with `status: null, compact_result: "success"`.
3. A second `system/init`, mid-turn.
4. `system/compact_boundary` with `compact_metadata: {trigger: "manual",
   pre_tokens: 27403, post_tokens: 10097, cumulative_dropped_tokens,
   duration_ms}`. `pre_tokens` is the context as the section above counts
   it; `post_tokens` is what is left, on the same count.
5. Two replayed `user` messages (`isReplay: true`): the summary the
   conversation continues from, and `<local-command-stdout>Compacted
   </local-command-stdout>`.
6. `result` with `num_turns: 0` and usage all zeros.

The next turn's first message reports the real figure (here 33k: the
summary plus what the hooks add again), so `post_tokens` stands until then.

Failing (`/compact` before any message): `status: "compacting"`, then
`status: null, compact_result: "failed", compact_error: "Not enough
messages to compact."`, then a `<synthetic>` assistant message with that
text, and the `result`.

Claude Code compacting by itself when the context fills sends
`compact_boundary` with `trigger: "auto"` mid-turn (not recorded here).

Claude Code is itself a JavaScript program: the four `claude` processes
running here took 147 to 200 MB each (PSS). Kapelle can't change that; it
can only decide how long a thread's process stays alive.
