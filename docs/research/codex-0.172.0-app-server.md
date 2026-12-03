# Codex 0.172.0: the app-server protocol Kapelle drives

First probed on 2026-11-30 against T3 Code's private Codex 0.166.0, in
throwaway folders under `/tmp`, with no Codex login (`account/read` gave
`account: null`), so nothing could reach a paid model. Re-checked on
2026-12-01 against the installed Codex **0.172.0** (`~/.local/bin/codex`),
signed in with ChatGPT; see the next section for what changed. The rest of
this note is the 0.166.0 write-up, still true on 0.172.0 unless the next
section says otherwise.

## Re-checked on 0.172.0

- **The schema** (`generate-json-schema`, diffed against 0.166.0's) moved
  only at the edges: `agentMessage` items gained `moderation`,
  `mcpToolCall` items `environmentId`, `item/completed` a
  `contentTokenCount`, `account/read`'s reply a `userId`; new methods
  `thread/search/partial`, `thread/section/changed`,
  `account/securitySetup/read`, `modelProvider/*`. Nothing Kapelle relies on
  was removed or renamed.
- **Recordings.** `tools/probe_codex.py` drives the real app-server; turns
  run against a stand-in Responses API on `127.0.0.1` in a throwaway
  `CODEX_HOME` (so the user's session history isn't touched and nothing is
  paid for). Its output, scrubbed by `tools/scrub_fixture.py`, is
  `crates/core/tests/fixtures/codex/*.jsonl`. Seen there on 0.172.0:
  - `thread/start` reply and `thread/started`, now with `thread.environments`
    (`[{environmentId:"local", cwd, …}]`).
  - A turn: `userMessage`; `reasoning` (with `item/reasoning/summaryPartAdded`
    and `summaryTextDelta`); `commandExecution` (`/bin/bash -lc 'cat
    notes.txt'`, output in `aggregatedOutput`); `fileChange` with a unified
    `diff` (`@@ -1,2 +1,2 @@ …`) for an `update`; `turn/diff/updated`;
    `thread/tokenUsage/updated` and `account/rateLimits/updated` after each
    model request; `agentMessage` whose `item/started` **already carries the
    whole text** when the model sent it in one piece, followed by the deltas
    anyway; `turn/completed`.
  - A command approval under `untrusted` (`item/commandExecution/requestApproval`,
    `id: 0`), answered `{"decision":"accept"}`, then `serverRequest/resolved`
    and the item completed.
  - An interrupt: `turn/completed` with `status: "interrupted"`, `error: null`.
  - A failure with one retry left: `error {willRetry: true, error:{message:
    "Reconnecting... 1/1", codexErrorInfo:{responseStreamDisconnected:…},
    additionalDetails: "<the cause>"}}`, then `error {willRetry: false,
    error:{message: "stream disconnected before completion: …"}}`, then
    `turn/completed` `failed` with that error.
  - A missing thread: unchanged, `-32600 no rollout found for thread id <id>`.
- **Signed in** (ChatGPT): `account/read` gives `{account:{type:"chatgpt",
  email, planType:"plus", workspaceName:null}, userId, requiresOpenaiAuth:
  true, workspaceRouting:{…}}`, and an `account/updated` notification comes
  first. `model/list` (`includeHidden: true`) gives one page: `gpt-6.2-sol`
  (`isDefault`, efforts low…ultra, default low), `gpt-6.2-astra`,
  `gpt-6.1-terra`, `gpt-6.1-sol`, `gpt-6-astra`, `gpt-6-sol`, `gpt-6-luna`,
  `gpt-5.6-sol`, `gpt-5.6-terra`, `gpt-5.6-luna`, and hidden `gpt-reserve`
  and `codex-auto-review`. `gpt-5.5`, the one direct-tool model of the
  logged-out catalog, isn't offered to this account: every model Kapelle
  offers runs in code mode (not yet seen live; see the end).
- `skills/list` lists six system skills (`create-statusline` is new).

How each fact is marked:

- **Unmarked**: seen on 0.166.0, with no model involved (initialize, model
  and thread requests, errors).
- **(mock)**: seen on 0.166.0 with a real app-server whose model provider was
  a local stand-in for the Responses API (`127.0.0.1`, scripted replies, set
  with `-c model_providers.mock={…}` and `-c model_provider="mock"`). The
  app-server's own behaviour is real: items, approvals, MCP calls, interrupt,
  failure, and the exact request it would send to OpenAI (tools, instructions).
  What a real model would *do* is not covered.
- **(schema)**: read from the generated bindings (`codex app-server
  generate-ts [--experimental]`, `generate-json-schema`) or from the docs
  (learn.chatgpt.com/docs/app-server, developers.openai.com/codex/mcp and
  /config-reference). Not seen.

The probe scripts were throwaway (in `/tmp`, not kept). A cheap way to see what
the model would be given, without a turn, is `codex debug prompt-input [-c …]
"<prompt>"`. It renders the prompt input as JSON, and for code-mode models that
includes the tool list.

## Starting it

```
codex app-server --disable plugins [-c key=value …]
```

- The transport is stdio (`--listen stdio://` is the default), one JSON object
  per line. Messages carry no `"jsonrpc"` field, and requests sent without one
  are accepted. Notifications have `emittedAtMs` next to `params`. Stderr gets
  tracing logs with ANSI colours.
- Closing stdin ends the process with exit code 0.
- `-c key=value` (TOML value), `--enable X` / `--disable X` (=
  `-c features.X=…`) set config for the whole process. `--strict-config` fails
  on unknown keys. Without it, unknown keys are ignored silently (also in a
  thread's `config`, below).
- It uses `$CODEX_HOME` (`~/.codex`): auth, `config.toml`, sessions, sqlite
  state. `initialize` reports `codexHome`.
- **Memory**: 90 MB idle (PSS), 158 MB with ten loaded empty threads (about
  6.5 MB a thread).
- **Network at startup: the curated-plugins sync.** It starts at process
  start, before and without any `initialize` (seen with `strace -f -e execve`).
  It comes from `core-plugins/src/startup_sync.rs` (`plugins-curated-repo-sync`).
  - On the first run it does `git ls-remote https://github.com/openai/plugins.git HEAD`,
    `git init` in `~/.codex/.tmp/plugins-clone-XXXX`, and
    `git fetch --depth 1 --no-tags <repo> +<sha>`, then keeps the snapshot as
    `~/.codex/.tmp/plugins` + `plugins.sha`.
  - Later starts only run `git ls-remote` and fetch only when the remote HEAD moved.
  - It falls back to the GitHub HTTP API and then to a chatgpt.com export
    archive (strings only).
  - A process killed mid-fetch leaves `plugins-clone-*` folders behind. The
    binary has code to remove stale ones.
- **What turns the sync off**: `--disable plugins` or `-c features.plugins=false`.
  Either one means no `git` runs at all. `--disable remote_plugin` and
  `--disable plugin_discovery_prefetch` don't stop it. With `plugins` off,
  `skills/list` still lists the five system skills, but plugins (and their
  skills, apps and MCP servers) are gone.
- **Network at `thread/start`**: Codex also opens the Responses WebSocket
  ahead of the first turn. Logged out, stderr shows `ERROR
  codex_api::endpoint::responses_websocket: failed to connect`. Harmless.

## Handshake

```jsonc
{"id":1,"method":"initialize","params":{
  "clientInfo":{"name":"kapelle","title":"Kapelle","version":"0.5.4"},
  "capabilities":{"experimentalApi":false,"requestAttestation":false,
                  "optOutNotificationMethods":["remoteControl/status/changed"]}}}
// → {"id":1,"result":{"userAgent":"kapelle/0.166.0 (Ubuntu 26.4.0; x86_64) unknown (kapelle; 0.5.4)",
//                     "codexHome":"/home/…/.codex","platformFamily":"unix","platformOs":"linux"}}
{"method":"initialized"}
```

- `capabilities` may be `null`. Its fields are `experimentalApi`,
  `requestAttestation`, `optOutNotificationMethods`, `extensions`,
  `mcpServerOpenaiFormElicitation`, `explicitGatewayOauth` (schema).
- **`optOutNotificationMethods`** drops notifications by exact method name.
  Verified with `thread/started`, `remoteControl/status/changed`,
  `item/agentMessage/delta` and others. Unknown names are ignored (docs).
- `clientInfo.name` becomes the threads' `originator` and appears in the
  user agent. Threads started over app-server get `source: "vscode"`.
- Right after `initialize` (before `initialized`) the server sends
  `remoteControl/status/changed` `{status:"disabled", serverName:<host
  name>, installationId, …}`. Opt out of it.
- One `initialize` per connection. A second one is `Already initialized`, and
  requests sent before it get `Not initialized` (docs).
- `experimentalApi: true` unlocks experimental methods and fields, among them
  `dynamicTools`, `environments`, `turn/start.collaborationMode`,
  `collaborationMode/list` and `environment/*`. Without it they are rejected
  with `<descriptor> requires experimentalApi capability` (docs).
- Errors are `{"id":…,"error":{"code":-32600,"message":"…","data"?:{…}}}`.
  Nearly everything seen used -32600, so tell errors apart by their text or
  `data.type`. Overload is -32001 "Server overloaded; retry later." (docs).

## Threads

### thread/start

```jsonc
{"id":2,"method":"thread/start","params":{
  "cwd":"/abs/project", "model":"gpt-6.1-sol",
  "approvalPolicy":"never", "sandbox":"danger-full-access",
  "developerInstructions":"…", "ephemeral":false,
  "config":{"model_reasoning_effort":"high", …}}}
```

- **Stable params** (schema): `model`, `modelProvider`, `serviceTier`, `cwd`,
  `approvalPolicy`, `approvalsReviewer`, `sandbox`, `config` (any config keys,
  for this thread), `serviceName`, `baseInstructions`, `developerInstructions`,
  `personality` (deprecated), `ephemeral`, `sessionStartSource`, `threadSource`.
- **Experimental params** (schema): `permissions` (a profile id, not together
  with `sandbox`), `environments`, `dynamicTools`, `historyMode`,
  `runtimeWorkspaceRoots`, `projectId`, …
- **There is no effort param on `thread/start`.** Pass
  `config.model_reasoning_effort` (seen reflected as `reasoningEffort: "high"`
  in the reply), or `effort` on `turn/start`.
- **The reply** (`result`): `thread`, `model`, `modelProvider`, `serviceTier`,
  `cwd`, `instructionSources` (the AGENTS.md-style files loaded),
  `approvalPolicy`, `approvalsReviewer`, `sandbox` (e.g.
  `{"type":"dangerFullAccess"}`, `{"type":"workspaceWrite","writableRoots":[],"networkAccess":false,…}`,
  `{"type":"readOnly","networkAccess":false}`), `reasoningEffort`, …
- **`thread`** has these fields:
  - `id`, a UUIDv7 such as `01a22b54-ca5c-7681-8013-4cd18d9bcb8a`.
  - `sessionId`: equals `id` for a root thread.
  - `forkedFromId`, `parentThreadId` (set for subagents), `preview`,
    `ephemeral`, `model`, `reasoningEffort`.
  - `status`: `{type:"idle"}`, `{type:"active",activeFlags:[…]}`,
    `{type:"notLoaded"}` or `{type:"systemError"}`.
  - `path`, the rollout file. It is `null` when ephemeral.
  - `cwd`, `cliVersion`, `originator`, `source`, `gitInfo`, `name`, `turns`
    (empty here).
- A `thread/started` notification follows with the same `thread`.
- **Defaults without a config.toml**: model `gpt-6.1-sol`,
  `approvalPolicy: "on-request"`, sandbox read-only (in an untrusted folder),
  `reasoningEffort: null`.
- **Config errors fail the request.** For example `tools.update_plan=false`
  gives -32600 `failed to load configuration: invalid type: boolean false,
  expected struct UpdatePlanToolConfig in tools.update_plan`. Unknown keys
  are ignored silently.
- `project_doc_fallback_filenames: ["CLAUDE.md"]` in a thread's `config` made
  Codex load the repo's `CLAUDE.md` (`instructionSources:
  ["…/kapelle/CLAUDE.md"]`; without it, `[]`).

### The thread id and the rollout file

- The rollout file is
  `~/.codex/sessions/YYYY/MM/DD/rollout-<local time>-<thread id>.jsonl`, for
  example `rollout-2026-11-30T08-30-03-01a22b5c-5e21-7593-b699-c3690a679bd7.jsonl`.
  **The id `thread/resume` takes is `thread.id`, the same uuid as in the file
  name.** Files are filed by date, not by project folder. Codex's own docs
  say to keep `thread.id` and resume with it.
- **A thread is written to disk only once a turn ran.** A thread started
  without any turn has `path` set, but no file appears. Resuming it, from a
  new process or even the same one, gives "no rollout found" (below).
  Kapelle starts a session with the user's first message, so this matters
  only if that first turn never starts.
- (mock) After one turn the file exists. In a new process,
  `thread/resume {threadId, excludeTurns:true}` returns the thread with
  `preview` = the first message. Without `excludeTurns`, the full turns come
  back plus a `deprecationNotice` ("Full-history hydration is deprecated for
  paginated threads; use excludeTurns…"). History is read with
  `thread/turns/list {threadId, cursor?, limit?, sortDirection?, itemsView?}`
  and `thread/items/list`.

### thread/resume, and the "session missing" signal

```jsonc
{"id":3,"method":"thread/resume","params":{"threadId":"<id>","excludeTurns":true,
  "model"?:…,"cwd"?:…,"approvalPolicy"?:…,"sandbox"?:…,"config"?:{…},"developerInstructions"?:…}}
```

`thread/resume` takes the same overrides as `thread/start` (schema). Every
"isn't there" case gave the same error:

```jsonc
{"error":{"code":-32600,"message":"no rollout found for thread id 01a2ffff-0000-7000-8000-000000000000"},"id":4}
```

That error came for:

- an id that never existed;
- a thread without a turn (before or after the process restarts);
- a thread removed with `thread/delete` (mock);
- `thread/fork` of any of these.

**Kapelle's `SessionMissing` is this error, matched on the message prefix
`no rollout found for thread id`.** The other errors are different:

- A string that isn't a uuid gives -32600 `invalid session id: invalid
  character: expected an optional prefix of urn:uuid: …`.
- (mock) A thread whose model provider isn't configured any more gives -32600
  with `data: {type: "modelProviderNotConfigured", modelProvider: "mock"}`.
  The docs also name `modelProviderMismatch`, with `thread/fork` as the way
  out. Kapelle won't meet either unless the user switches providers.
- `thread/read` of an unknown id gives `thread not loaded: <id>` (it reads only
  loaded threads).

Not verified: whether Codex ever deletes old rollouts by itself (nothing seen
in config: there is `thread/archive`, which moves the file into
`~/.codex/archived_sessions`).

### Fork, unsubscribe, loaded threads, unloading

- **`thread/fork`** `{threadId, lastTurnId?, ephemeral?, excludeTurns?,
  model?, cwd?, config?, developerInstructions?, …}` gives a new thread
  copied from the stored history. (mock) An ephemeral fork came back with a new `id`,
  `forkedFromId` = the source, `sessionId` = its own new id (the docs say a fork
  keeps the root's session id), and the *config default* model
  (`gpt-6.1-sol`), not the source's `gpt-5.5`. Pass `model` and the rest on
  fork. Ephemeral forks of paginated threads need `excludeTurns: true` (docs).
- **`thread/unsubscribe {threadId}`** returns `{status:"unsubscribed"}`;
  `"notSubscribed"` if it was already done; `"notLoaded"` (schema). The thread
  stays loaded.
- **`thread/loaded/list {cursor?,limit?}`** returns `{data:[ids],nextCursor}`.
- **Idle unloading** (mock): with no subscriber left and no turn running, the
  thread unloads after `thread_unload_delay_secs` (default 60; set to 2 with
  `-c`, seen 2 s later). The client gets `thread/status/changed
  {status:{type:"notLoaded"}}` and then `thread/closed {threadId}`. After that
  `thread/loaded/list` is empty and `thread/resume` loads it again from disk.
- **Kapelle's `SessionCommand::Close`** becomes `thread/unsubscribe`. The
  adapter itself sends the session's `Exited`, since the shared process stays
  up. `thread/closed` (or the app-server dying) is when that thread is really gone.
- Also there (schema): `thread/archive`, `thread/unarchive`, `thread/delete`
  (seen working, emits `thread/deleted`), `thread/name/set`, `thread/read`,
  `thread/list` (it listed none of this machine's older CLI sessions),
  `thread/compact/start {threadId}`, `thread/inject_items`, `thread/shellCommand`,
  `review/start`.

## Turns

```jsonc
{"id":4,"method":"turn/start","params":{"threadId":"<id>","input":[
   {"type":"text","text":"…","text_elements":[]},
   {"type":"localImage","path":"/abs/dot.png"},
   {"type":"image","url":"data:image/png;base64,…"}],
  "effort"?:"high","model"?:…,"cwd"?:…,"approvalPolicy"?:…,"sandboxPolicy"?:…,
  "summary"?:"auto|concise|detailed|none","serviceTier"?:…,"outputSchema"?:{…}}}
// → {"id":4,"result":{"turn":{"id":"<turn id>","status":"inProgress","items":[],…}}}
```

- The overrides (`model`, `effort`, `cwd`, `approvalPolicy`, `sandboxPolicy`,
  `summary`, `serviceTier`) apply to this turn **and the turns after it**
  (schema). `outputSchema` applies to this turn only (docs).
- The reply carries the turn id at once, and `turn/interrupt` needs it.
- **Images** (mock). Both forms reached the model.
  - `localImage` became `input_text "<image name=[Image #1] path=\"…\">"`,
    `input_image` (a data URL, `detail:"high"`), `input_text "</image>"`.
  - `image` with a data URL became a bare `input_image`.
  - A `PastedImage` is best sent as `{type:"image", url:"data:<media_type>;base64,<data>"}`,
    with no temp file.
- **Notifications in a turn** (mock), in order:
  1. `thread/status/changed {active}`
  2. `turn/started {threadId, turn}`
  3. `item/started` / `item/completed` for the `userMessage`
  4. the items
  5. `thread/tokenUsage/updated` and `account/rateLimits/updated` after each
     model request
  6. `turn/diff/updated {diff}` after file changes
  7. `thread/status/changed {idle}`
  8. `turn/completed {threadId, turn}`

  `turn.items` in `turn/completed` holds only the final agent message
  (`itemsView: "summary"`). Take items from `item/*`.
- `turn/completed.turn.status` is `completed`, `interrupted` or `failed`. It
  also carries `error: TurnError | null`, `startedAt`, `completedAt`,
  `durationMs`.
- **Interrupt** (mock): `turn/interrupt {threadId, turnId}` returns `{}`,
  then `thread/status/changed {idle}` and `turn/completed` with `status:
  "interrupted"`, `error: null`. That took 0.0 s here. Text already streamed
  stays as a completed `agentMessage` item. So `interrupted` maps to
  `TurnOutcome::Stopped`.
- **Failure** (mock, the stand-in sent `response.failed`, retries set to 0):
  - `error {error:{message:"stream disconnected before completion: mock boom",
    codexErrorInfo:"other",additionalDetails:null},willRetry:false,threadId,turnId}`
  - then `turn/completed` with `status:"failed"` and the same `error`.
  - With retries left, `error` arrives with `willRetry: true` and the turn
    goes on (schema). Only `turn/completed` ends a turn.
  - `codexErrorInfo` values (schema): `contextWindowExceeded`,
    `usageLimitExceeded`, `rateLimitExceeded`, `serverOverloaded`,
    `unauthorized`, `modelNotFound`, `sandboxError`, `badRequest`,
    `{httpConnectionFailed:{httpStatusCode}}`, …, `other`.
- **Steering**: `turn/steer {threadId, input, expectedTurnId}` adds input to
  the running turn (schema). Kapelle could send a queued message with it
  instead of waiting.
- **Token usage and context** (mock):

  ```jsonc
  {"method":"thread/tokenUsage/updated","params":{"threadId":…,"turnId":…,"tokenUsage":{
    "total":{"totalTokens":2020,"inputTokens":2000,"cachedInputTokens":400,"cacheWriteInputTokens":0,"outputTokens":20,"reasoningOutputTokens":6},
    "last": {"totalTokens":1010,…},"modelContextWindow":258400}}}
  ```

  `last` is the latest model request and `total` the thread so far.
  `modelContextWindow` came out as 258400 for `gpt-5.5`, whose catalog
  `context_window` is 272000, so it is 95% of the catalog figure. For
  `AgentEvent::Context`, take `used = last.inputTokens + last.outputTokens`
  (`inputTokens` already includes the cached part) and `window =
  modelContextWindow`. Not verified against real numbers.
- **Compaction**: the item type `contextCompaction` and `thread/compact/start`
  (schema). The `thread/compacted` notification is deprecated in favour of
  the item.

## Items

Items arrive as `item/started {item, threadId, turnId, startedAtMs}` and
`item/completed {item, threadId, turnId, completedAtMs}`. `item.id` is the
key. The model's call ids (`call_…`), message ids (`msg_…`) and reasoning ids
(`rs_…`) are used as-is (mock). User messages get a UUIDv7.

Deltas, each `{threadId, turnId, itemId, delta}`:

| Method | Notes |
|---|---|
| `item/agentMessage/delta` | Text. Seen (mock) between `item/started` (`text:""`) and `item/completed` (full `text`). |
| `item/reasoning/summaryTextDelta` | `+ summaryIndex`. Schema only. |
| `item/reasoning/summaryPartAdded` | `{summaryIndex}`. Schema only. |
| `item/reasoning/textDelta` | `+ contentIndex`. Schema only. |
| `item/commandExecution/outputDelta` | Plain text, not base64 (mock). |
| `item/commandExecution/terminalInteraction` | `{processId, stdin}`. Schema only. |
| `item/fileChange/patchUpdated` | `{changes}`. Schema only. |
| `item/fileChange/outputDelta` | Deprecated. Docs: "The server no longer emits this notification." |
| `item/plan/delta` | Experimental: Plan mode's proposed plan. |
| `item/mcpToolCall/progress` | `{message}`. Schema only. |

The item types (`ThreadItem`, schema; *seen* marks those seen with the
stand-in model), and a mapping to Kapelle:

| `type` | Fields | Kapelle |
|---|---|---|
| `userMessage` *seen* | `content: UserInput[]`, `clientId` | Kapelle's own; ignore (or match `clientUserMessageId`). |
| `agentMessage` *seen* | `text`, `phase` (`commentary` / `partial_answer` / `final_answer` / null), `delivery`, `questions` | `AssistantMessage`; deltas → `TextDelta`. |
| `reasoning` *seen* | `summary: string[]`, `content: string[]` | `Reasoning`, the summary parts joined (the raw `content` likely empty with OpenAI models; not verified). |
| `commandExecution` *seen* | `command` (`"/bin/bash -lc '…'"`), `cwd`, `processId`, `source` (`agent` / `unifiedExecStartup` / …), `status` (`inProgress` / `completed` / `failed` / `declined`), `commandActions[]` (`read{path}` / `listFiles` / `search{query,path}` / `unknown`, each with the raw `command`), `aggregatedOutput`, `exitCode`, `durationMs` | `ToolCall`: `Command`, or `FileRead` / `Search` when the only action is `read` or `search` / `listFiles`. Input = `commandActions[0].command` (the raw command). Output = `aggregatedOutput`. `declined` or a nonzero `exitCode` → `Failed`. |
| `fileChange` *seen* | `changes[]: {path (absolute), kind: {type:add} / {type:delete} / {type:update, move_path}, diff}`, `status` | `ToolCall FileChange`. For `add`, `diff` is the file's text with no `+`. For `update` it is presumably a unified diff (not verified); count `added` / `removed` from it, or from `turn/diff/updated`, a real `git diff`. |
| `mcpToolCall` *seen* | `server`, `tool`, `arguments` (object), `status` (`inProgress` / `completed` / `failed`), `result {content[], structuredContent, _meta}`, `error {message}`, `durationMs` | `server == "kapelle"`: map `tool` as the Claude remote adapter does (Read → FileRead, Edit/Write → FileChange, Bash → Command, Grep/Glob → Search, Jobs… → Other). Otherwise `Other`. |
| `dynamicToolCall` *seen* | `namespace`, `tool`, `arguments`, `status`, `contentItems[]`, `success` | Like `mcpToolCall`. |
| `webSearch` | `query`, `action` (`search{query,queries}` / `openPage{url}` / `findInPage` / `other`), `results` | `ToolCall Web`. |
| `imageView` | `path` | `ToolCall FileRead`. |
| `collabAgentToolCall` | `tool` (`spawnAgent` / `sendInput` / `wait` / `closeAgent` / `listAgents` / `interruptAgent` / …), `status`, `senderThreadId`, `receiverThreadIds[]`, `prompt`, `model`, `reasoningEffort`, `agentsStates{threadId: {status, message}}` | `ToolCall Subagent`. The subagents are threads of their own (`thread.parentThreadId`); feed `AgentEvent::Tasks` from `agentsStates`. Not verified how their items reach the client. |
| `subAgentActivity` | `kind` (`started` / `interacted` / `interrupted` / `completed`), `agentThreadId`, `agentPath`, `model` | `Tasks` updates. |
| `plan` | `text` | Plan mode's `<proposed_plan>`: `AssistantMessage`. |
| `contextCompaction` | — | `Notice` ("compacted"). |
| `enteredReviewMode` / `exitedReviewMode` | `review` | `Notice`. |
| `hookPrompt` | `fragments[] {text, hookRunId}` | `Notice` or ignore. |
| `sleep`, `imageGeneration`, `functionCallOutput` | — | `Other` / ignore. |

Also: `turn/plan/updated {explanation, plan:[{step, status: pending / inProgress / completed}]}`
is the `update_plan` checklist (schema). Kapelle has no todo item; a
`Notice`, or skip it. And `warning {threadId?, message}`, `configWarning`,
`deprecationNotice`, `model/rerouted {fromModel, toModel, reason}` can become
`Notice`s.

`thread/status/changed` carries `activeFlags: ["waitingOnApproval"]` or
`["waitingOnUserInput"]` while a request is pending (mock).

## Requests from Codex to Kapelle

These are JSON-RPC requests with integer ids from 0 (mock). Answer with
`{"id":<theirs>,"result":{…}}`. After an answer comes `serverRequest/resolved
{threadId, requestId}`, which also comes when Codex clears a request itself.
That case is `ApprovalState::Cancelled` / `RequestState::Cancelled`.

### Command approval (mock)

The order is `item/started (commandExecution, inProgress)`, then this request:

```jsonc
{"method":"item/commandExecution/requestApproval","id":0,"params":{
  "kind":"command","threadId":…,"turnId":…,"itemId":"call_1","startedAtMs":…,
  "environmentId":"local","reason":"Allow writing outside the workspace?",   // the model's justification, when escalating
  "command":"/bin/bash -lc 'touch /tmp/x'","cwd":"/abs","commandActions":[…],
  "proposedExecpolicyAmendment":["touch","/tmp/x"],
  "availableDecisions":["accept",{"acceptWithExecpolicyAmendment":{…}},"cancel"]}}
```

- `{"decision":"accept"}` runs it, and `item/completed` comes with `status:
  "completed"`.
- `{"decision":"decline"}` is accepted even though `availableDecisions`
  doesn't list it. The item completes with `status: "declined"`, the model is
  told `exec_command failed: … Rejected("rejected by user")`, and the turn
  goes on. **There is no field for a message**, so `Answer::Deny { message }`
  loses its text unless Kapelle steers it in afterwards (`turn/steer`).
- Other decisions (schema): `acceptForSession`, `cancel` (probably ends the
  turn; not verified), `{acceptWithExecpolicyAmendment}`,
  `{applyNetworkPolicyAmendment}`.
- `kind: "writeStdin"` asks about input to a running terminal (schema).

### File change approval (mock)

The order is `item/started (fileChange …)`, then
`item/fileChange/requestApproval {threadId, turnId, itemId, startedAtMs,
reason, grantRoot}`. The changes are in the item, not in the request. The
answer is `{"decision":"accept"|"acceptForSession"|"decline"|"cancel"}`.

### Questions: `item/tool/requestUserInput` (mock)

```jsonc
{"method":"item/tool/requestUserInput","id":0,"params":{"threadId":…,"turnId":…,"itemId":"call_q",
  "questions":[{"id":"drink","header":"Drink","question":"Tea or coffee?","isOther":true,"isSecret":false,
                "options":[{"label":"Tea","description":"Prefer tea."},{"label":"Coffee","description":"…"}]}],
  "isBlocking":true,"autoResolutionMs":null}}
// answer: {"answers":{"drink":{"answers":["Tea"]}}}
```

- The answers are keyed by question `id`, not by text. There is no
  `multiSelect`. `isOther: true` means a free-text answer is allowed. The model
  receives the answer object as JSON, verbatim, so any string goes through.
- **It is off in the default mode.** The tool is listed, but calling it
  returns `request_user_input is unavailable in Default mode`, and the
  description says so too. It works in:
  - **Plan mode**: `turn/start {…, collaborationMode: {mode:"plan",
    settings:{model, reasoning_effort:null, developer_instructions:null}}}`.
    This is experimental. `null` instructions bring Codex's long built-in Plan
    Mode prompt, which `thread/settings/updated` echoes. `collaborationMode/list`
    gives `Plan` (effort medium) and `Default`.
  - **Or** with the under-development feature
    `config.features.default_mode_request_user_input = true` on the thread.
    It works, raises a `warning` notification about under-development
    features, and arrives with `isBlocking: false`.
- So by default, Codex threads will rarely put questions to the user;
  `Question` items mostly come from Plan mode.

### Other requests (schema)

- `item/permissions/requestApproval {threadId, turnId, itemId, cwd, reason,
  permissions: {network?, fileSystem?}}`. Answer `{permissions: <the granted
  subset>, scope: "turn"|"session"}`.
- `mcpServer/elicitation/request {threadId, turnId?, serverName, mode: form |
  url | openai/form…, message, requestedSchema | url}`. Answer `{action:
  "accept"|"decline"|"cancel", content, _meta}`. Codex's MCP client
  advertises `elicitation: {form:{}, url:{}}` to servers (seen in the stub's
  `initialize`).
- `item/tool/call`: dynamic tools, below (seen, mock).
- `account/chatgptAuthTokens/refresh`, `attestation/generate`: only in modes
  Kapelle won't use.
- The legacy `applyPatchApproval` / `execCommandApproval` come from v1 and
  weren't seen.

### Kapelle's PermissionMode

| Kapelle | Codex (`approvalPolicy`, `sandbox`) | Seen (mock) |
|---|---|---|
| `FullAccess` | `"never"`, `"danger-full-access"` | No requests; commands and patches ran. |
| `AcceptEdits` | `"on-request"`, `"workspace-write"` | Sandboxed commands in the workspace and patches inside it ran without asking; a command asking to escalate asked. **Unlike Claude's AcceptEdits, ordinary commands don't ask.** |
| `Ask` | `"untrusted"`, `"workspace-write"` | Both a command and a patch inside the folder asked. |

- `approvalPolicy` can also be `{granular:{…}}` (schema).
- `approvalsReviewer: "auto_review"` hands approvals to a reviewing subagent.
  Keep `"user"`.
- `sandbox` takes kebab-case on `thread/start`. `turn/start` takes
  `sandboxPolicy` as an object (schema).
- Sandboxed commands here printed `Failed to create stream fd: Operation not
  permitted` (the bubblewrap sandbox on this machine). `danger-full-access`
  avoids it.

## Models and account

- **`model/list {includeHidden?, cursor?, limit?}`** returns
  `{data:[Model], nextCursor}`.
  - `Model` is `{id, model, displayName, description, hidden, isDefault,
    supportedReasoningEfforts:[{reasoningEffort, description}],
    defaultReasoningEffort, inputModalities, serviceTiers:[{id:"priority",
    name:"Fast",…}], defaultServiceTier, additionalSpeedTiers, upgrade, …}`.
  - It answered without a login. That list may come from the bundled catalog;
    a signed-in account may differ (not verified).
- The models listed (logged out):

| id | displayName | efforts | default effort |
|---|---|---|---|
| gpt-6.1-sol (`isDefault`) | GPT-6.1-Sol | low medium high xhigh max ultra | low |
| gpt-6-astra | GPT-6-Astra | low … ultra | low |
| gpt-6-sol | GPT-6-Sol | low … ultra | medium |
| gpt-6-luna | GPT-6-Luna | low … max | medium |
| gpt-5.6-sol, gpt-6.1-terra | | low … ultra | low |
| gpt-5.6-terra | | low … ultra | medium |
| gpt-5.6-luna | | low … max | medium |
| gpt-5.5 | GPT-5.5 | low medium high xhigh | medium |
| hidden: gpt-daybreak-blue-latest, gpt-daybreak-red-latest, codex-auto-review | | | |

  - `ultra` is "Maximum reasoning with automatic task delegation", meaning
    subagents.
  - Map each model to `ModelInfo {id, name: displayName, description,
    options: [effort: supportedReasoningEfforts, default
    defaultReasoningEffort]}`. A "fast" option could map to `serviceTier:
    "priority"`.
- **Code mode.** `codex debug models` (the raw catalog) shows
  `tool_mode: "code_mode_only"` for every model above except `gpt-5.5`.
  - These models get no ordinary tools. They get a JavaScript `exec` tool
    whose description declares the nested tools (`apply_patch`,
    `exec_command`, `write_stdin`, `view_image`, MCP resource helpers,
    `clock__curr_time`, …), plus a few direct ones (`wait`,
    `request_user_input`, `sleep`, the collaboration tools).
  - It is not verified how a nested `exec_command` run through `exec` shows up
    as items; the mock runs used `gpt-5.5`, which calls tools directly.
- **`account/read {refreshToken?:false}`** gave `{account: null,
  requiresOpenaiAuth: true, workspaceRouting: null}` here (no login).
  - Signed in, `account` is `{type:"chatgpt", email, planType,
    workspaceName}` or `{type:"apiKey"}` / `{type:"amazonBedrock",…}` (schema).
  - For `describe()`: account = the e-mail (or "API key"). `null` with
    `requiresOpenaiAuth` means not available, problem "not signed in (`codex
    login`)".
  - `getAuthStatus` (legacy) gave `{authMethod:null, authToken:null,
    requiresOpenaiAuth:true}`.
  - `account/updated` and `account/login/completed` report changes (schema).
- **Slash commands.** The app-server has no list of commands; the TUI's
  slash commands are client-side. Their equivalents are methods:
  `thread/compact/start` (/compact), `review/start` (/review), and model or
  effort changes on `turn/start`.
- **Skills.** `skills/list {cwds:[…], forceReload?}` →
  `{data:[{cwd, skills:[{name, description, shortDescription?, path, scope,
  enabled, pluginId}], errors}]}`.
  - Here: `imagegen`, `openai-docs`, `review-agent`, `skill-creator`,
    `skill-installer`, all scope `system`, for both folders tried.
  - `skills/changed` means list again.
  - A skill is invoked with a `UserInput {type:"skill", name, path}`, or
    `$name` in the text (schema; not verified). `commands(cwd)` could offer
    the skills.
- `config/read {cwd, includeLayers?}` → `{config:{…all keys…}, origins}`.
  `mcpServerStatus/list {threadId?}`, `permissionProfile/list {cwd}` (gave
  `:read-only`, `:workspace`, `:danger-full-access`).

## One-off text, for thread titles

Nothing here was priced: that needs a login and a real model.

1. **An ephemeral thread on the shared app-server** (mechanics seen, mock):

   ```jsonc
   thread/start {cwd, model:"gpt-6-luna", ephemeral:true, approvalPolicy:"never", sandbox:"read-only",
     baseInstructions:"<title instructions>",
     config:{features:{shell_tool:false, view_image:false, multi_agent:false, goals:false, apps:false, …},
             web_search:"disabled", include_permissions_instructions:false, include_environment_context:false,
             include_apps_instructions:false, include_collaboration_mode_instructions:false,
             skills:{include_instructions:false}, project_doc_max_bytes:0}}
   turn/start {threadId, effort:"low", input:[{type:"text", text:<conversation>}], outputSchema?}
   ```

   - Read the `agentMessage`, then `thread/unsubscribe`. Ephemeral threads
     leave no file.
   - `baseInstructions` replaces Codex's own system prompt: it went first, as
     a developer message.
   - The request was still 22 KB, against 63 KB for a default prompt. The
     multi-agent role text and the `exec` and collaboration tools stayed in.
   - It's cheap to run: no process start, and no plugin sync.
2. **`codex exec`** in its own process: `codex exec --ephemeral
   --ignore-user-config --skip-git-repo-check -s read-only -m <model> -c
   model_reasoning_effort=low --disable plugins -o <file> "<prompt>"`.
   - `--output-schema <file>` is there, and `--json` for events.
   - There is no flag to replace the system prompt; `-c` keys would do it as
     above.
   - Each run starts a process: the plugin sync unless disabled, plus the
     prompt overhead. Not run.

## Projects on another machine (PC projects)

What Kapelle needs per thread: no built-in file or shell tools, the `kapelle`
MCP server in their place, and its own instructions.

### What one thread's `config` can do (mock)

Two threads ran on one process. The first thread kept everything. The second
started with:

```jsonc
"developerInstructions":"KAPELLE-DEV-INSTRUCTIONS: you work on machine pc1.",
"config":{"features":{"shell_tool":false,"view_image":false},"web_search":"disabled",
  "mcp_servers":{"kapelle":{"command":"python3","args":["-I","…/mcp_stub.py","--mcp-bridge","sock","tok2"],
                            "env":{"KAPELLE_TEST":"thread2"},"tool_timeout_sec":3600}}}
```

The tools in the two requests to the model:

```
first:  exec_command write_stdin request_user_input apply_patch view_image get_goal create_goal update_goal tool_search web_search
second: list_mcp_resources list_mcp_resource_templates read_mcp_resource request_user_input apply_patch get_goal create_goal update_goal tool_search
```

So, per thread:

- **(a) Built-in tools.**
  - `features.shell_tool=false` removes `exec_command` and `write_stdin`.
    `unified_exec=false` alone changes nothing ("User opt-outs are ignored").
  - `features.view_image=false` removes `view_image`.
  - `web_search: "disabled"` removes web search.
  - **`apply_patch` can't be removed per thread.** No key was found:
    `include_apply_patch_tool` is unknown and ignored, and `tools` has only
    `web_search`, `experimental_request_user_input` and `update_plan`. It comes
    from the model catalog (`apply_patch_tool_type`). A process-wide
    `-c model_catalog_json=<catalog with apply_patch_tool_type: null>` removed
    it (seen for `gpt-5.5`). The same key in a thread's `config` is ignored
    silently. To get it per thread, run a second app-server for PC threads, or
    leave the tool in and keep it harmless: the stand-in folder is empty, a
    read-only sandbox with `on-request` makes patches ask (not verified), and
    the instructions say not to use it.
- **(b) An MCP server per thread works.** The stub was started for that
  thread only, with its own `args` and `env`, and its cwd was the thread's
  `cwd`. Codex sent `initialize` (protocol 2025-06-18, client
  `codex-mcp-client`), `notifications/initialized`, `tools/list`. The thread
  got `mcpServer/startupStatus/updated {threadId, name:"kapelle",
  status:"starting"→"ready"}`.
  - **By default its tools are deferred**: the model sees only the line
    "You have access to tools from the following sources: … - kapelle" in
    `tool_search`'s description, and must search before it can call one.
  - **`omit_tools_from: ["deferred"]` puts them upfront.** For `gpt-5.5` this
    is a namespace `mcp__kapelle` with the tool `Read`. For code-mode models
    it is a nested `mcp__kapelle__Read` described in `exec`.
  - `required: true` made `thread/start` wait for the server. The docs say
    it fails the start if the server can't start.
  - (mock) The model calls it as a namespaced function (`namespace:
    "mcp__kapelle", name: "Read"`). The item is `mcpToolCall {server:
    "kapelle", tool: "Read", arguments, result}`. The flat name
    `mcp__kapelle__Read` is rejected: "unsupported call".
- **(c) `developerInstructions` per thread works.** It arrived as its own
  developer message, before Codex's permissions and skills text.
  `baseInstructions` replaces the whole system prompt instead.

### Three ways to build PC threads

1. **As with Claude Code** (all per thread, all stable API):
   - `features.shell_tool=false`, `features.view_image=false`;
   - `mcp_servers.kapelle = {command: <kapelle>, args: ["--mcp-bridge",
     <socket>, <token>], omit_tools_from: ["deferred"], required: true,
     tool_timeout_sec: <long>}`;
   - `developerInstructions` = `KAPELLE_PROMPT` + the remote prompt;
   - `cwd` = the stand-in.

   The one gap is `apply_patch`, above. Web search can stay, as Claude's
   does.
2. **Dynamic tools** (experimental: `experimentalApi`). `thread/start
   {dynamicTools:[{type:"function", name, description, inputSchema,
   deferLoading?}, {type:"namespace", name, description, tools:[{type:"function",…}]}]}`
   puts the tools upfront: top level for `gpt-5.5`, described in `exec` for
   code-mode models.
   - A call is `item/started (dynamicToolCall)`, then the request
     `item/tool/call {threadId, turnId, callId, namespace, tool, arguments}`.
     Kapelle answers `{contentItems:[{type:"inputText", text} | {type:"inputImage",
     imageUrl}], success}`, then `item/completed`.
   - No bridge process and no socket: Kapelle runs the call itself.
   - Codex keeps the tools in the rollout and restores them on resume (docs).
   - Inner namespace tools need `type: "function"` too. Without it:
     "dynamic tools must use either canonical or legacy format consistently".
   - Same `apply_patch` gap.
3. **Codex's own remote execution** (experimental): `codex exec-server`
   (also a separate 85 MB `codex-exec-server` binary in the package) runs on
   the far machine and listens on a WebSocket (`--listen ws://IP:PORT`, with
   token or JWT auth options).
   - The app-server registers it: `environment/add {environmentId,
     execServerUrl, authBearerToken?}`. Then `thread/start {environments:
     [{environmentId, cwd}]}`.
   - Seen locally: `environment/info` gave `{shell:{name:"bash"}, cwd}`. An
     `exec_command` ran as a child of the `codex exec-server` process, in the
     environment's cwd. `apply_patch` wrote into the environment's cwd, not the
     thread's.
   - So every built-in tool, `apply_patch` included, goes to the other
     machine, and Codex's items and approvals stay as they are. MCP servers can
     run there too (`mcp_servers.<id>.environment_id`).
   - The cost: a Codex binary on the far machine, and a WebSocket from this
     computer to it. Kapelle would carry that over its link. Experimental API.
   - `environments: []` does not remove the local tools (seen).

`--code-mode-host <URL>` is not about this. It moves where the `exec`
JavaScript runs (a shared gRPC host), not where the tools act.

## MCP servers in general

- **Every Kapelle thread can get the `kapelle` server through its own
  `config.mcp_servers`.** Seen above: a separate process per thread, with that
  thread's env. A server set process-wide (`-c mcp_servers.…`) would be
  shared config, but still started per thread.
- **Keys** (docs; most also in the binary): `command`, `args`, `env`,
  `env_vars`, `cwd`, `url`, `bearer_token_env_var`, `http_headers`,
  `enabled`, `required`, `enabled_tools`, `disabled_tools`, `omit_tools_from`
  (`direct` / `deferred` / `code_mode`), `default_tools_approval_mode` and
  `tools.<tool>.approval_mode` (`auto` / `prompt` / `writes` / `approve`),
  `tools.<tool>.output_token_limit`, `supports_parallel_tool_calls` (default
  false), `startup_readiness` (`connection` / `catalog`), `environment_id`,
  `tool_input_schema_max_bytes` (5000).
- **Timeouts** (docs): `startup_timeout_sec` defaults to 10 s
  (`startup_timeout_ms` is the same in ms); `tool_timeout_sec` defaults to
  **60 s per tool call**. Kapelle's long calls (a remote `Bash`, waiting on a
  job) need it raised.
- `mcp_optional_startup_grace_ms` (default 1000 ms): how long an optional
  server gets to be in the *first* tool catalog. `required: true` waits for
  its full startup timeout instead.
- `features.mcp_lazy_stdio_startup` (default true): starts a stdio server
  only at its first call when its tool list is cached (docs). Here the stub
  started with the thread.
- Approval of MCP calls follows `default_tools_approval_mode`; the default
  wasn't checked. Nothing asked under `never`. *Seen* (2026-12-03, a real
  turn under `approvalPolicy: untrusted`): with `"auto"` Codex asks before
  a call with `mcpServer/elicitation/request`, and a declined one fails as
  "user rejected MCP tool call"; with `"approve"` it asks nothing.
- `config/mcpServer/reload` re-reads config for loaded threads.
  `mcpServerStatus/list` reports a server's capabilities (docs).

## Things that matter for Kapelle's design

- One process serves many threads well: every notification and request
  carries `threadId`. Interrupting needs the turn id from `turn/start`'s
  reply. The adapter itself has to produce each session's `Exited`.
- Start it with `--disable plugins`, or every Kapelle start runs `git
  ls-remote` against GitHub (and a fetch when the repo moved).
- A thread is only on disk after its first turn. "no rollout found for
  thread id" is the session-missing signal. Rollouts are filed by date, so a
  moved project folder doesn't lose them (resume with the new `cwd`).
- In the default mode, questions are off. Approvals carry no deny message.
  `AcceptEdits` maps only loosely.
- Code mode: the current models drive their tools from JavaScript (`exec`).
  How their nested calls surface as items is the biggest open point.
- For PC threads, everything but `apply_patch` can be switched per thread.
  Codex's own exec-server environments would handle even that, at the price
  of a Codex binary on the far machine.

## Seen in a live turn

One real turn, 2026-12-01, through Kapelle (`a_real_codex_turn` in
`crates/core/tests/live.rs`), on `gpt-6-luna` at effort low, full access,
prompt "Run `cat notes.txt`, then change its first line to `done`. Reply with
one word." The traffic, scrubbed, is
`crates/core/tests/fixtures/codex/live-code-mode.jsonl`.

- **A code-mode model's tool calls come as ordinary items.** Each nested
  `exec_command` arrived as its own `commandExecution` (`source:
  "unifiedExecStartup"`), with `commandActions` (`read` for `cat notes.txt`,
  `unknown` for the edit), `aggregatedOutput` and `exitCode`. No item for the
  `exec` JavaScript itself.
- The model changed the file with a `python3 -c` command rather than
  `apply_patch`: no `fileChange` item. Which one a model uses is its choice.
- No `reasoning` item at effort low. The reply was one `agentMessage` with
  `phase: "final_answer"`, one delta.
- `thread/tokenUsage/updated` three times; `modelContextWindow` 258400 for
  `gpt-6-luna`; the last request 15217 input (14976 cached) + 5 output tokens,
  the turn 45485 in all.
- `mcpServer/startupStatus/updated` twice (the user's own MCP servers), and
  `account/updated` at start.

## Only a live turn can confirm

- Real reasoning at higher efforts: whether summary deltas stream, and
  whether `content` stays empty.
- A `fileChange` from a real model's `apply_patch`. The price of a title
  thread.
- Subagents (`collabAgentToolCall`, `subAgentActivity`, child threads'
  events), web search items, image generation.
- Auto-compaction mid-turn and `thread/compact/start`.
- Whether the model uses the upfront `kapelle` tools well. How it behaves
  with `apply_patch` left in a PC thread.
- `cancel` and `acceptForSession` decisions; `item/permissions/requestApproval`;
  MCP elicitation; `isBlocking: false` questions.

- A real exec-server on another machine (here it was this one).
