# Claude Code 2.1.332: the streaming JSON mode Kapelle drives

Probed on 2026-11-25 against the installed `claude` 2.1.332 with a trivial
prompt on Haiku, in a scratch directory. "Verified" means seen in that
output; "not verified" means known from the Agent SDK's behaviour or the
`--help` text but not yet tried. The raw output isn't kept: the
`initialize` reply carries the account's e-mail.

## Starting it

```
claude -p --input-format stream-json --output-format stream-json --verbose \
       --include-partial-messages --permission-prompt-tool stdio \
       --permission-mode <mode> --model <value> [--effort <level>] \
       [--session-id <uuid> | --resume <session id>]
```

- Verified: all of the above except `--effort`, `--session-id` and
  `--resume` (they are in `--help`; `--effort` takes low, medium, high,
  xhigh, max).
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

Not verified: further user messages on the same process for later turns
(the SDK's streaming-input mode does this); `{"subtype":"interrupt"}`,
`set_model` and `set_permission_mode` control requests; image content
blocks in a user message.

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
answered: …") and carries on. Not verified: the answer's shape for
`multiSelect` and for a free-text answer; a permission prompt for another
tool (same `can_use_tool` request; the SDK's replies are
`{"behavior":"allow","updatedInput":<input>}` and
`{"behavior":"deny","message":"…"}`).

## Cost of a process

Claude Code is itself a JavaScript program: the four `claude` processes
running here took 147 to 200 MB each (PSS). Kapelle can't change that; it
can only decide how long a thread's process stays alive.
