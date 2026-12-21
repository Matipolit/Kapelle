# Antigravity in projects on another machine (agy 1.5.23)

Date: 2026-12-04. Four short real turns on the user's account, model
`gemini-4-neon` at low effort, driven by a throwaway ACP client (not Kapelle).
Each turn asked the agent to read `notes.txt`, run `hostname` and write
`done.txt`, in an empty folder standing in for the project.

What Kapelle needs, as for Claude Code there: the agent's own file and shell
tools put aside, the `kapelle` tools in their place.

## The client's file and terminal capabilities: not used

The client declared `clientCapabilities: {fs: {readTextFile: true,
writeTextFile: true}, terminal: true}` and answered every `fs/*` and
`terminal/*` request with marked content. agy sent none: it used its own
`read_file`, `run_command` and `write_file` on this computer (`hostname`
gave this laptop's name, `done.txt` was written in the stand-in). ACP's way
of moving the work to the client is not a way here.

## A `PreToolUse` hook in the stand-in: works

agy reads lifecycle hooks from `.agents/hooks.json` in the workspace (its
built-in skill `agy-customizations`, `docs/hooks.md`). A `PreToolUse` hook
gets the call on stdin (`toolCall: {id, name, args}`, plus `cwd`,
`conversationId` and others) and answers on stdout with `{"decision":
"allow" | "deny" | "ask" | "force_ask", "reason"?}`.

With a hook (`matcher: "*"`) that denied every tool not named `mcp_…`, with a
reason naming the `kapelle` tools, and a stub `kapelle` MCP server offering
`Read`, `Write` and `Bash`:

- agy first tried its own `read_file`, `run_command`, `write_file`; each was
  denied, and the agent was given the reason.
- It then called `mcp_kapelle_Read`, `mcp_kapelle_Bash`, `mcp_kapelle_Write`
  (relative paths, `toolSummary` added to the arguments, as for the task
  tools) and quoted what the stub answered. Nothing was written in the
  stand-in.
- The hook sees MCP tools under the names agy reports them by
  (`mcp_kapelle_Read`).
- **An answer of `{}` counts as a denial**: the first try, which answered
  `{}` for the `kapelle` tools, had them blocked too. `{"decision": "ask"}`
  lets them go on to agy's usual permission request
  (`session/request_permission`), which reaches the client.
- **The hook runs in a folder agy doesn't trust too** (a stand-in under
  `/tmp`, outside `trustedWorkspaces`): same calls, same denials.

Not seen: a hook command other than `python3 …` (Kapelle's would be its own
binary); whether `allow` from the hook skips the permission request; agy's
built-in tools beyond the three called (the hook denies every non-`mcp_` tool,
so web search and the like are lost there).

**Web search, agy 1.6.1** (2026-12-21, two `agy -p` turns at low effort, a
hook logging every call): agy's one web tool is `search_web`, args
`{"query", "domain"?}`. `read_url_content` is in the program but wasn't
given to the model, which said it had no page-fetch tool. The hook now lets
`search_web` through by name, with `ask`, as other MCP tools are; the
second turn, through `kapelle --agy-hook` itself, searched and had
`run_command` denied. Any other web tool a later agy adds stays denied
until it is checked.

## The model catalog of Codex 0.173.0 (for Codex there)

`codex debug models` prints `{"models": [{"slug", …, "apply_patch_tool_type":
"freeform", …}]}`; every model listed carries `apply_patch_tool_type`, which
the Codex research note found removes `apply_patch` when cleared in a catalog
given process-wide (`-c model_catalog_json=…`).
