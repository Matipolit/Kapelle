# T3 Code 0.1.11 server protocol: research notes for a native (Rust + Qt) client

Source: `/opt/T3 Code (Beta)/resources/app.asar`. Nothing was sent to the running server; every finding comes from reading the code. Files were extracted by parsing the asar header (Pickle: `u32 4 | u32 hdrSize | u32 | u32 jsonLen | JSON`, data base = `8 + hdrSize`).

## 0. Where things live (asar path, absolute byte offset in app.asar, size)

`bin.mjs` is only a 1.9 KB loader: `bin.mjs` → `binMain-*.mjs` → `binCli-*.mjs` → (`import("./server-*.mjs")`). The real code is in these chunks. Line numbers below refer to these files as extracted, with tabs preserved.

| Chunk (apps/server/dist/…) | abs offset | size | Contents |
|---|---|---|---|
| `ManagedEndpointRuntime-DBgt8khC.mjs` (call it **MER**) | 57050469 | 6068056 | all `packages/contracts/src/*.ts` schemas (see the `// ../../packages/contracts/src/<file>.ts` markers) |
| `relayTracing-DLWE9z7N.mjs` (**RT**) | 234655983 | 722711 | auth: `PairingGrantStore`, `SessionStore`, `EnvironmentAuth`, DPoP, `acquireServerOwnership` |
| `server-8K5Ixyrs.mjs` (**SRV**) | 243094653 | 4679945 | HTTP handlers, `/ws` route, WS RPC handlers (`src/ws.ts`), server layer graph |
| `runtimeLayer-CyWe8jGq.mjs` (**RTL**) | 235378694 | 6220993 | bundled `effect@4.1.3` rpc (`RpcMessage`, `RpcSerialization`, `RpcServer`), `withOutputWindow`, live-event coalescer |
| `binCli-D6jCraqb.mjs` (**CLI**) | 64350391 | 533545 | CLI flags, `resolveServerConfig`, bootstrap fd reader, `t3 auth …`, `t3 pair`, launcher watchdog |
| `Schema-BBjlTC3i.mjs` | 63118525 | 1214796 | effect Schema (Exit/Cause wire codecs) |
| `apps/desktop/dist-electron/main.cjs` (**DESK**) | 43290710 | 6652689 | Electron main: bootstrap construction, readiness probe, bearer session |
| web: `client/assets/utils-CfAhq9cy.js`, `runtime-DLJNEawq.js` | – | – | minified web client: WS URL, ping, command construction |

Key contract line ranges in MER: `auth.ts` 7963, `environment.ts` 8828, `providerInstance.ts` 3276, `modelSelection.ts` 15815, `orchestrationProject.ts` 17664, `orchestrationV2.ts` 17789–22531, `environmentHttp.ts` 23285, `desktopBootstrap.ts` 23923, `settings.ts` 31716, `server.ts` 34745, `rpc.ts` 39521, `clientRpcPermissions.ts` 41022.

---

## 1. Startup and auth

### 1a. Spawning our own server

#### Bootstrap JSON (fd 3, one line, newline-terminated)

Schema `DesktopBackendBootstrap` (MER 23924):

```js
const DesktopBackendBootstrap = Struct({
	mode: Literal("desktop"),
	noBrowser: Boolean$2,
	port: PortSchema$1,
	t3Home: optional(String$2),
	host: String$2,
	desktopBootstrapToken: String$2,
	desktopBootstrapSecret: optionalKey(String$2),
	shellEnvironmentPrepared: optionalKey(Boolean$2),
	tailscaleServeEnabled: Boolean$2,
	tailscaleServePort: PortSchema$1,
	otlpTracesUrl: optional(String$2), otlpMetricsUrl: optional(String$2), otlpLogsUrl: optional(String$2),
	desktopTelemetryFd: optionalKey(PositiveInt),
	desktopTelemetryControlFd: optionalKey(PositiveInt),
	desktopAppUpdate: optionalKey(Boolean$2),
	desktopBrowserFd: optionalKey(PositiveInt),
	desktopBrowserControlFd: optionalKey(PositiveInt),
	resourceMonitorPath: optionalKey(TrimmedNonEmptyString)
});
```

* **Required:** `mode` (must be exactly `"desktop"`; the schema has no web variant), `noBrowser`, `port`, `host`, `desktopBootstrapToken`, `tailscaleServeEnabled`, `tailscaleServePort`. Everything else is optional.
* **fds 4–7 can be left out.** Leave out `desktopTelemetryFd`/`ControlFd`/`desktopBrowserFd`/`ControlFd`. The telemetry receiver then reports `status: "unavailable"` (MER 144215) and the browser bridge is not started (SRV 67794). Electron sets them to 4/5/6/7 (DESK 163435).
* Reader: `readBootstrapEnvelope` (CLI 7307). It reads **one line** with `readline`, decodes it with the schema, and has a 1 s default timeout. It returns `none` if the fd is not ready. A decode failure is fatal (`BootstrapEnvelopeDecodeError`).
* **Precedence** (`resolveServerConfig`, CLI 7486): CLI flag > env (`T3CODE_MODE`, `T3CODE_PORT`, `T3CODE_HOST`, `T3CODE_HOME`, `T3CODE_NO_BROWSER`, `T3CODE_BOOTSTRAP_FD`, …) > bootstrap field. The bootstrap fd can also come from `T3CODE_BOOTSTRAP_FD`. In desktop mode with no port the default `DEFAULT_PORT` (3773) is used, with **no automatic port search**. Desktop host defaults to `127.0.0.1`. `t3Home` is overridden by `--base-dir`/`T3CODE_HOME`.
* Minimal example:
  ```json
  {"mode":"desktop","noBrowser":true,"port":3780,"host":"127.0.0.1","t3Home":"/home/me/.t3","desktopBootstrapToken":"<random ≥32 bytes, base64url>","tailscaleServeEnabled":false,"tailscaleServePort":443}
  ```
* Electron's launch for reference (DESK 163428 `resolvePrimaryStartConfig`): it runs `process.execPath [--require compileCache.cjs] <backendEntryPath> --bootstrap-fd 3` with env `ELECTRON_RUN_AS_NODE=1`, `T3CODE_DESKTOP_SHELL_DISCOVERY_PENDING=1`, `T3CODE_CLI_PATH`, `T3CODE_DESKTOP_HOST_SCOPE`. **Do not set `T3CODE_DESKTOP_SHELL_DISCOVERY_PENDING=1`** unless you provide the telemetry fd: the server would then wait for a shell-environment message over fd 4 (RTL 45068, MER 144133). Without it the server runs its own `fixPath` (SRV 114329). `T3CODE_DESKTOP_HOST_SCOPE` only matters for Windows/WSL path mapping (SRV 75217).

#### Token vs secret (two bootstrap modes)

`PairingGrantStore.make` (RT 4441–4600):

* **Static token (no `desktopBootstrapSecret`).** The token is seeded as a grant: `method:"desktop-bootstrap"`, `scopes: AuthAdministrativeClientScopes` (all scopes including `relay:configure`), `subject:"desktop-bootstrap"`, `expiresAt: now + 24h` (`DESKTOP_BOOTSTRAP_TTL_HOURS`, RT 4437), `remainingUses:"unbounded"`. After 24 h it cannot be exchanged any more. The issued access token still lives on (see below).
* **Rotating (`desktopBootstrapSecret` given).** Any credential equal to `base64?(HMAC-SHA256(key=utf8(secret), msg="t3-desktop-bootstrap:" + floor(nowMs/43_200_000)))` for window−1, window or window+1 is accepted (RT 3824 `desktopBootstrapToken.ts`; 12 h windows). Electron generates a fresh random 32-byte secret **in memory per app run** (DESK 163603 `getOrCreateBootstrapSecret`, `random.randomBytes(32)` → `encode$6`). It is not persisted. The exact `encode`/`encode$6` (hex vs base64url) was not confirmed; `init_Hex()` appears next to it in DESK. If you pass a secret, derive tokens the same way or just use the static token.

#### Exchanging the bootstrap token for an access token

`POST /oauth/token`. The body is form-urlencoded (`AuthTokenExchangeRequest … .pipe(asFormUrlEncoded())`, MER 8111). Optional header `dpop: <proof JWT>`.

```
grant_type=urn:ietf:params:oauth:grant-type:token-exchange
subject_token=<bootstrap token | pairing code>
subject_token_type=urn:t3:params:oauth:token-type:environment-bootstrap
requested_token_type=urn:ietf:params:oauth:token-type:access_token
[scope=<space-separated subset>]            # must intersect the grant, otherwise invalid_scope / scope_not_granted
[client_label=T3 Native] [client_device_type=desktop|mobile|tablet|bot|unknown] [client_os=linux]
```

Success (`AuthAccessTokenResult`, MER 8122):

```json
{"access_token":"<b64url(claims)>.<sig>","issued_token_type":"urn:ietf:params:oauth:token-type:access_token","token_type":"Bearer","expires_in":2591999,"scope":"orchestration:read orchestration:operate …"}
```

Errors are JSON tagged errors with HTTP status: 400 `EnvironmentRequestInvalidError{code:"invalid_request",reason,traceId}`, 401 `EnvironmentAuthInvalidError{code:"auth_invalid",reason:"missing_credential"|"invalid_credential",dpopFailureReason?,traceId}`, 403 `EnvironmentConnectApprovalPendingError`, 500 `EnvironmentInternalError` (MER 23321ff).

Handler: SRV 8096 (`handle("token", …)`) → `EnvironmentAuth.exchangeBootstrapCredentialForAccessToken` (RT 8577). This is the same call Electron makes (`bootstrapRemoteBearerSession`, DESK 165393; web `_O=…bootstrapRemoteBearerSession`).

**Lifetime:**

* Without DPoP the session is `bearer-access-token` with no explicit ttl, so `DEFAULT_SESSION_TTL = days(30)` applies (RT 5312).
* With a DPoP proof it is `dpop-access-token`, ttl 1 h. It is renewable only when the grant is a `one-time-token` pairing code (subject `"one-time-token"`), with a sliding 30-day renewal window (RT 8588–8596, `SessionStore.renew` RT 5631).
* **Bearer tokens cannot be refreshed.** Renewal (`subject_token_type=…:access_token`) requires a DPoP proof (SRV 8107: `if (!proof) … invalid_credential`). After 30 days you need a new bootstrap or pairing credential.
* DPoP: `typ:"dpop+jwt"`, `alg:"ES256"`, JWK in the header, claims `htm`, `htu` (no query), `jti`, `iat` (±300 s), `ath` = hash of the access token when presenting one. Replay markers are kept (RT 7791–7950). For a native client, Bearer is simpler. DPoP is only worth it for indefinite renewal of paired sessions.

**Side effect:** when the grant method is `desktop-bootstrap`, the new session is issued with `replaceActiveForSubjectAndMethod: true` (RT 8595). Every other active session with subject `desktop-bootstrap` and the same method (Electron's own bearer session, for example) is **revoked**, and its sockets close via `sessions.awaitInvalidation` (SRV 83373).

#### Persistence

The server does not store the token for you. Store the `access_token` yourself (keyring). Sessions live in the server DB (`statev2.sqlite`) and are signed with `server-signing-key` from `<t3Home>/userdata/secrets/` (RT 5311, 5370). `GET /api/auth/session` with `Authorization: Bearer …` returns `AuthSessionState {authenticated, auth: ServerAuthDescriptor, scopes, permissions, sessionMethod, expiresAt}` (MER 8392). It never errors on a bad token; it answers `authenticated:false`.

#### Readiness

* Electron polls `GET /.well-known/t3/environment` (`BACKEND_READINESS_PATH`, DESK 162238), every ~100 ms, with a 30 s default timeout (`waitForHttpReady$2`, DESK 157207). Success means any 2xx.
* The server adds a **global HTTP middleware** `layerCommandReadiness` (SRV 114326) that holds every request until `ServerRuntimeStartup.awaitCommandReady`. A 2xx from `/.well-known/t3/environment` therefore means "ready for commands". Response: `ExecutionEnvironmentDescriptor {environmentId,label,platform,serverVersion,orchestrationProtocolVersion?,databaseMigration?,capabilities}` (MER 9022). **Check `orchestrationProtocolVersion === 2`**; the web client does this in `Uj()` (utils chunk @262295).
* Two other signals: `<t3Home>/userdata/server-runtime.json` is written after activation (`layerRuntimeState`, SRV 114342), and an `announceServerReady` message goes over the telemetry fd if you provide one (SRV 114334).
* **Lifecycle tie:** when `mode==="desktop"` **and** a `desktopBootstrapToken` is present, the server races `awaitLauncherLoss` (CLI 10762). It polls `process.ppid` every 2 s and shuts down when the parent PID changes (Linux/mac; not Windows, not when the parent is PID 1). Our client must stay the direct parent process. No double-fork daemonizing.
* `layerServerRestart` (SRV 114303): in desktop mode a server "restart" is just `SIGTERM` to itself. The launcher is expected to respawn it.

#### Alternative: web/headless mode

`t3 serve` or `bin.mjs --mode web --no-browser`: auth policy `loopback-browser`. On startup it issues an "administrative-bootstrap" one-time pairing URL (`issueStartupPairingUrl`, RT 8752: `<base>/pair#token=<code>`, admin scopes, 5 min TTL, single use) and prints it (SRV 15631). Parsing stdout works but is fragile. Web mode with no `--port` auto-selects a port. The bootstrap fd cannot be used to pick web mode, because the schema literal is `"desktop"`. In theory `--mode web --bootstrap-fd 3` would still seed the token, since the flag wins over `bootstrap.mode`. That combination was not tested.

### 1b. Joining an already-running server

`server-runtime.json` (`PersistedServerRuntimeState`, RT 2679): `{version:1,pid,ownerId?,host?,privateNetworkOnly?,port,origin,devUrl?,startedAt,serviceManaged?,serverVersion?,managedPolicy?}`. `ownerId` is just a random UUID per server process, used to clear the file only if the process still owns it. It is **not** a credential.

The Electron-started server runs with policy `desktop-managed-local` (RT `resolveServerAuthPolicy`, RT 3794). Its descriptor advertises `bootstrapMethods:["desktop-bootstrap"]`, but `PairingGrantStore.consume` does not look at the policy: **one-time pairing codes are accepted on any server.**

Ways a third-party client can get a credential:

1. **Pairing code / link created by the user (sanctioned, needs user action).**
   * In the UI: Settings → Connections (Sharing & access) → "Create pairing link". This calls `POST /api/auth/pairing-token` with a body of `AuthCreatePairingCredentialInput` (`{label?, scopes?}`) and needs `access:write` (SRV 8137). Response: `AuthPairingCredentialResult {id, credential, label?, expiresAt, access?, purpose?}` (MER 8180).
   * Credential: 12 characters from `23456789ABCDEFGHJKLMNPQRSTUVWXYZ`. Whitespace and `-` are stripped and it is upper-cased on consume (RT 4567). It is single use and expires in **5 minutes** (`DEFAULT_ONE_TIME_TOKEN_TTL_MINUTES`, RT 4424). Default scopes are `AuthStandardClientScopes` (everything except `relay:configure`).
   * Shown as a URL `http://host:port/pair#token=XXXXXXXXXXXX` (plus a QR code).
   * Our client takes the code (or the pasted URL, then parses `#token=`) and calls `POST /oauth/token` exactly as above. It gets a Bearer session: subject `one-time-token`, 30 days, not renewable without DPoP. The session appears in the UI's client list (`AuthClientSession`) and can be revoked there.
   * MCP-style codes (`READ-…`, `SUPERVISED-…`, `FULL-…`) are for `/mcp` only. MCP sessions are **rejected on `/ws`** (`rejectMcpClientAudience`, RT 8402).
2. **`t3` CLI on the same machine (no UI action; ⚠ flag).** `t3 auth …` is described as the "local auth control plane for headless deployments" (CLI 9066). It opens the T3 home's **database and secret store directly** (`runWithEnvironmentAuth`, CLI 8907), not over HTTP:
   * `t3 auth session issue [--scope …] [--ttl 30d] [--label …] --token-only` (CLI 9027) mints a signed `bearer-access-token` session (default subject `cli-issued-session`, default `AuthStandardClientScopes`). It prints the bearer token, which the running server accepts at once because verification is "signature + DB row".
   * `t3 auth pairing create --json` / `t3 pair` mint a one-time pairing code the same way.
   * Any process running as this user that can read `~/.t3/userdata/secrets/` (mode 0700, holds `server-signing-key`) and write `statev2.sqlite` can therefore authenticate with no user interaction. This is by design, but it means "local same-uid = full access". We did not read the secrets directory.
3. **Browser session cookie** (`POST /api/auth/browser-session {credential}`): it consumes a pairing or bootstrap credential and sets an httpOnly cookie. Cookies are only accepted when `Origin` is absent, same-origin, or a trusted origin (`isBrowserOriginAllowed`, RT 8436). A native client gains nothing from it; use Bearer.
4. **The desktop bootstrap token of the running Electron server.** It is not reachable: the secret is in Electron's memory, and using it would revoke Electron's own session (see `replaceActiveForSubjectAndMethod`).

Nothing else in `~/.t3/userdata` is a ready-made credential. `server-runtime.json`, `environment-id`, `desktop-host-scope` and `anonymous-id` are not secrets.

---

## 2. WebSocket connection

### URL and query

`ws://<host>:<port>/ws?orchestrationProtocol=2[&clientCapabilities=settingsSecretReferences][&frameParts=1][&wsTicket=…][&clientSurface=…&clientAppVersion=…&clientDeviceType=…&clientOs=…&connectionMethod=…]`

* `orchestrationProtocol=2` is **mandatory**. Without it the server answers HTTP **426** `{"code":"orchestration_protocol_incompatible","message":"Update this client …","orchestrationProtocolVersion":2}` (SRV 83343, `hasCompatibleOrchestrationProtocol` SRV 81874). The web client builds the URL in `Gj()`: `searchParams.set("orchestrationProtocol","2")` and `set("clientCapabilities","settingsSecretReferences")`.
* **Auth on upgrade** (`authenticateWebSocketUpgrade`, RT 8774): if `wsTicket` is present it must be valid. Otherwise the server falls back to the normal HTTP credential: cookie, `Authorization: Bearer <token>`, or `Authorization: DPoP` + `dpop` header. A native client can just send **`Authorization: Bearer …` on the upgrade request**; no ticket is needed.
  * Tickets come from `POST /api/auth/websocket-ticket/rpc` (or `/media`) with Bearer → `{ticket, expiresAt}`, 5 min TTL (RT 5313). A ticket minted for `media` is rejected on `/ws`.
* Client metadata params (`readClientAnalyticsProps`, SRV 81883) are optional and only used for analytics. `clientOwner`/`clientDevice` take hashed ids only.
* `frameParts=1` turns on server-side splitting of large text frames (`splitLargeSocketFrames`, SRV 81557). Frames larger than 49152 bytes are sent as parts. Every part except the last is prefixed with `\x1e` (`PART_PREFIX`); the last part has no prefix. The client concatenates. The web client turns each prefixed part into a fake `{"_tag":"Pong"}` to keep its ping timer alive (`vne`, utils @267246). **Leave the param out and you get whole frames.**
* Compression: the server deletes `sec-websocket-extensions` only for `subject==="desktop-bootstrap"` sessions (SRV 83350). For other sessions permessage-deflate is negotiated if the client offers it.
* A revoked or expired session closes the socket (`raceFirst(…, sessions.awaitInvalidation)`, SRV 83373).

### Wire format (effect 4.1.3 RpcServer over socket, `RpcSerialization.json`)

* `layerJson` (SRV 83363) uses `RpcSerialization.json` (RTL 14040): `includesFraming:false`, `encode = JSON.stringify(msg)`, `decode = JSON.parse` and accept either one object or an array of objects. That gives **one JSON message per text WebSocket frame**. The client may batch several messages as a JSON array in one frame. Not NDJSON, not msgpack.
* Socket protocol: `makeSocketProtocol` (RTL 15555), `supportsAck: true`. The upgrade request's headers are prepended to each Request's `headers` (`headers.concat(message.headers)`).

Client → server (`RpcServer.make$52` dispatch switch, RTL 15338–15395):

```jsonc
{"_tag":"Request","id":0,"tag":"server.getConfig","payload":{},"headers":[]}
//   id: number or string (anything else is a Defect); the web client counts 0,1,2…
//   headers: array of [name,value] pairs; always send [] (a missing value breaks the header merge → "Invalid request headers")
//   optional: "traceId","spanId","sampled" (span propagation), "discard":true (reply with Exit only, no value)
{"_tag":"Ack","requestId":3}          // after EVERY Chunk received for stream request 3
{"_tag":"Interrupt","requestId":3}    // cancel a running request or subscription
{"_tag":"Ping"}                       // server replies {"_tag":"Pong"}
{"_tag":"Eof"}                        // optional "client done"; not needed on a socket
```

Server → client (`responseEnvelope`, RTL 15275; `sendDefect`):

```jsonc
{"_tag":"Chunk","requestId":3,"values":[<item>,<item>]}       // stream items, possibly batched
{"_tag":"Exit","requestId":0,"exit":{"_tag":"Success","value":<result>}}
{"_tag":"Exit","requestId":3,"exit":{"_tag":"Success"}}        // stream end (Void → value omitted by JSON.stringify; not observed live)
{"_tag":"Exit","requestId":0,"exit":{"_tag":"Failure","cause":[
    {"_tag":"Fail","error":{"_tag":"OrchestrationV2DispatchCommandError","commandId":"…","commandType":"…","message":"…"}},
    {"_tag":"Die","defect":<unknown>},
    {"_tag":"Interrupt","fiberId":<number|undefined>}]}}
{"_tag":"Defect","defect":<unknown>}                            // connection-level failure (bad JSON, unknown tag, …)
{"_tag":"Pong"}
```

The `Exit`/`Cause` codecs come from `Schema.Exit` / `Schema.Cause` (Schema chunk 38462–38870). A cause is an **array of reasons**. Domain errors are tagged structs with `_tag`. Unknown method tag → `Exit` Failure with Die "Unknown request tag: …". A payload decode failure → Die with the formatted issue.

### Streaming flow control (important)

* For every stream RPC the server sends one `Chunk`, closes a latch and waits for the client's `Ack` for that `requestId` before it sends the next chunk (`streamEffect`, RTL 15082–15112; Ack handler RTL 14939).
* `withOutputWindow` (RTL 34163) relaxes this for `subscribeServerConfig`, `orchestration.subscribeShell` and `orchestration.subscribeThread` (count window), and for `terminal.attach`/`observe` (byte window, 64 KB). The server auto-acks itself until **8 chunks** (or 64 KB) are outstanding, and real client Acks shrink the window.
* **Rule: send `{"_tag":"Ack","requestId":id}` for every `Chunk`.** If you don't, the stream stalls after 1 chunk (most streams) or 8 chunks (the windowed ones). A stalled thread stream can then fail server-side with `LiveStreamBufferError` (live budget in `makeThreadLiveEventCoalescer`, RTL 94200).

### Keepalive

The web client uses `RpcClient.makeProtocolSocket` with `pingTimeout:"15 seconds"` (utils `WT({pingTimeout:tM…})`, `tM="15 seconds"`). The pinger (`KT`) sends `{"_tag":"Ping"}` every `pingInterval` (default 5 s) and declares the connection dead after 15 s with no incoming frame. Any frame resets the timer. The server simply answers `Pong` (RTL 15378). The server has no ping of its own. Plan: ping every 5 s, reconnect on 15 s of silence, then resubscribe with `afterSequence`.

### HTTP side routes (same Bearer)

Need header `x-t3-orchestration-protocol: 2` (`OrchestrationProtocolHeaders`, MER 23290):

* `GET /api/orchestration/shell?omitIdleSubagents=…&omitOlderSettled=…&resumeFrom=…` → `OrchestrationV2ShellHttpSnapshot | {resumable:true}`
* `GET /api/orchestration/threads/:threadId` → `OrchestrationV2ThreadDetailSnapshot`
* `GET /api/orchestration/threads/:threadId/bounded?…`, `/history?cursor=…`, `/transcript`

These are gzip-able bulk alternatives to the socket snapshots. Errors use the `EnvironmentHttpCommonError` union (MER 23419).

---

## 3. Minimal chat client: methods and shapes

The method name **is** the `tag`. `WS_METHODS` (rpc.ts, MER 39521) / `ORCHESTRATION_V2_WS_METHODS` (MER 21082). Definitions in rpc.ts ≈ MER 40790–40950 (`WsOrchestrationV2…Rpc = make$87(…)`). Payload/output schemas are in `OrchestrationV2RpcSchemas` (MER ~21567).

### IDs

`ThreadId`, `ProjectId`, `CommandId`, `MessageId`, `RunId`, `RuntimeRequestId`, `TurnItemId`, … are all `TrimmedNonEmptyString` with a brand (`makeEntityId`, MER 2704). The web client uses `crypto.randomUUID()` for `commandId` (`EnvironmentCommands.allocateCommandId`) and often reuses it as the `messageId`. `ProviderInstanceId` is a slug `/^[a-zA-Z][a-zA-Z0-9_-]*$/`, max 64 characters (MER 3284). Timestamps (`DateTimeUtc`) are ISO strings on the wire.

### Projects and threads: `orchestration.subscribeShell` (stream)

Input `OrchestrationV2SubscribeShellInput` (MER 21165): `{afterSequence?, httpSnapshotFallback?:true, knownProjectIdentities?, requestCompletionMarker?, omitIdleSubagents?, omitOlderSettled?}`. Send `{}` (or `{"requestCompletionMarker":true}`) the first time.

Stream items `OrchestrationV2ShellStreamItem` (MER 19760):

```js
{kind:"synchronized"} | {kind:"snapshot-required"}
| {kind:"snapshot", snapshot: OrchestrationV2ShellSnapshot, resolvedRepositoryIdentityRoots?}
| {kind:"project.updated", sequence, project: OrchestrationProjectShell}
| {kind:"project.removed", sequence, projectId}
| {kind:"thread.updated", sequence, location:"active"|"archive", thread: OrchestrationV2ThreadShell}
| {kind:"thread.removed", sequence, location, threadId}
```

* `OrchestrationV2ShellSnapshot` = `{schemaVersion, snapshotSequence, projects:[OrchestrationProjectShell], threads:[ThreadShell], archivedThreads:[ThreadShell], olderSettled?}`.
* `OrchestrationProjectShell` (MER 17665): `{id,title,hasCustomTitle?,workspaceRoot,repositoryIdentity?,defaultModelSelection:ModelSelection|null,defaultThreadEnvMode?,autoPull?,faviconPath?,projectIcon?,scripts:[],pinnedAt?,archivedAt?,createdAt,updatedAt}`.
* `OrchestrationV2ThreadShell` (orchestrationV2.ts ≈ MER 19623): `{createdBy,creationSource,id,projectId,title,providerInstanceId,modelSelection,runtimeMode,interactionMode,branch,worktreePath,lineage,forkedFrom,activeProviderThreadId,latestRunId,activeRunId,activityRunStatus?,status:"idle"|RunStatus,lastError?,pendingRuntimeRequest:{id,kind,createdAt,blocking?,userOnly?}|null,latestVisibleMessage:{id,role,text,updatedAt}|null,latestUserMessageAt,hasActionableProposedPlan,itemCount,visibleItemCount,createdAt,updatedAt,archivedAt,settledOverride,settledAt,pinnedAt?,tags?,deletedAt,…}`.
* On reconnect, resubscribe with `afterSequence = last sequence`. You get a replay or a fresh snapshot (`snapshot-required` only if you set `httpSnapshotFallback`).
* Older settled threads: `orchestration.getOlderSettledThreads {before:{settledAt,threadId?},projectIds?,limit:0..50}`.

### Opening a thread: `orchestration.subscribeThread` (stream) or `orchestration.getThreadProjection` (one-shot)

Input `OrchestrationV2SubscribeThreadInput`: `{threadId, afterSequence?, requestCompletionMarker?, acceptBoundedSnapshot?, acceptDeferredWork?, acceptCompactTurnItems?, acceptDedupedBodies?, acceptCompactIds?}`. **Don't set the `accept*` flags until they are implemented.** `acceptCompactIds` switches on `withRecordIdTable` id-table encoding, and `acceptDedupedBodies` makes `*Omitted` markers replace bodies.

Stream items (`OrchestrationV2ThreadStreamItem`, MER 21331):

```js
{kind:"synchronized"}
| {kind:"snapshot", snapshotSequence, projection: OrchestrationV2ThreadProjection, historyCursor?, hasMoreHistory?, latestLocalTurnOrdinal?}
| {kind:"event", sequence, event: OrchestrationV2DomainEvent}
```

Server logic (`subscribeOrchestrationV2Thread`, SRV 81946): snapshot (or replay of ≤128 events if `afterSequence` is recent), then the optional `synchronized` marker, then live events.

`OrchestrationV2ThreadProjection` (MER ~19578):

```js
{ thread: OrchestrationV2AppThread, runs:[Run], attempts:[…], nodes:[…], subagents:[…],
  providerSessions, providerThreads, providerTurns:[ProviderTurn{…,status,tokenUsage?,model?}],
  runtimeRequests:[RuntimeRequest], messages:[ConversationMessage], plans, turnItems:[TurnItem],
  checkpointScopes, checkpoints, contextHandoffs, contextTransfers,
  visibleTurnItems:[{position, visibility:"local"|"inherited"|"synthetic", sourceThreadId, sourceItemId, item: TurnItem}],
  updatedAt }
```

* Render `visibleTurnItems` in `position` order; this is what the UI timeline uses. Unknown item `type`s are filtered out by `ForwardCompatibleUnion`, so be tolerant of them too.
* `Run` (MER ~18295): `{id,threadId,ordinal,providerInstanceId,modelSelection,providerThreadId,userMessageId,rootNodeId,activeAttemptId,status,queuePosition?,requestedAt,startedAt,completedAt,…}`. RunStatus: `preparing|queued|starting|running|waiting|completed|interrupted|failed|cancelled|rolled_back`.
* `ConversationMessage`: `{id,threadId,runId,nodeId,role:"user"|"assistant"|"system",text,attachments,streaming,createdAt,updatedAt,createdBy,creationSource,…}`.
* Every TurnItem carries the base fields `{id,threadId,runId,nodeId,providerThreadId,providerTurnId,nativeItemRef,parentItemId,ordinal,status:"idle"|"pending"|"running"|"waiting"|"completed"|"failed"|"cancelled"|"interrupted",title,startedAt,completedAt,updatedAt,toolSurface?,toolIcon?,toolSource?}`. Types (MER ~19163) and their extra fields:

| type | extra fields |
|---|---|
| `user_message` | `messageId, text, attachments, inputIntent, modelSwitch?` |
| `assistant_message` | `messageId, text, streaming, phase?: commentary\|partial_answer\|final_answer` |
| `reasoning` | `text, streaming` |
| `command_execution` | `input, output?, outputOmitted?, exitCode?` (fetch withheld output via `orchestration.getTurnItem`, live tail via `orchestration.subscribeCommandOutput`) |
| `file_change` | `fileName, additions?, deletions?, diffStr?, oldStr?, newStr?, changes?` |
| `file_search`, `web_search` | search patterns and results |
| `dynamic_tool` | `toolName, input, output?` (MCP / other tools) |
| `approval_request` | `requestId, requestKind, prompt?, reason?, options?:[{decision,label,warning?}]` |
| `user_input_request` | `requestId, questions:[{id,header,question,options:[{label,description,value?}],multiSelect?,allowCustomAnswer?}]` |

  Also: `proposed_plan`, `todo_list`, `checkpoint`, `run_interrupt_request`, `run_interrupt_result`, `system_notice`, `error{failure:{class,message,code,retryable}}`, `compaction`, `handoff`, `fork`, `thread_created`, `subagent`, `notification`, `secret_request`, `link_request`.

**Streaming text:** there are **no delta events**. While an assistant message streams, the server emits `event.type:"turn-item.updated"` with the **full** item (`text` so far, `streaming:true`, `status:"running"`), and `message.updated` for the `ConversationMessage`. Updates are coalesced in 50 ms windows (`ThreadLiveEventCoalescer`, RTL 94160; `COALESCE_WINDOW = millis(50)`). Upsert by item `id`; the final update has `streaming:false`. Tool calls follow the same pattern via `turn-item.updated`.

Domain events (`OrchestrationV2DomainEvent`, MER 19427) share the base `{id,threadId,runId?,nodeId?,driver?,providerInstanceId?,rawEventId?,occurredAt}` plus `type`/`payload`:

* `thread.created` and ~23 `thread.*-updated`/`thread.archived` variants → payload `AppThread`
* `run.created`/`run.updated` → `Run`
* `turn-item.updated` → `TurnItem`
* `message.updated` → `ConversationMessage`
* `runtime-request.updated` → `RuntimeRequest`
* `provider-turn.updated`, `plan.updated`, `checkpoint.*`, `node.updated`, `subagent.updated`, `provider-session.*`, `context-*`

An unknown event type decodes client-side to `{kind:"unknown-event",sequence,eventType}`. Ignore those.

### Creating a thread and sending the first message: `orchestration.launchThread`

Input `OrchestrationV2ThreadLaunchInput` (MER ~21137):

```json
{"commandId":"<uuid>","creationSource":"web","threadId":"<uuid, optional>","projectId":"<projectId>",
 "title":"New thread","generateTitle":true,
 "modelSelection":{"instanceId":"claudeAgent","model":"claude-opus-5-5","options":[{"id":"effort","value":"high"},{"id":"contextWindow","value":"1m"}]},
 "runtimeMode":"approval-required","interactionMode":"default",
 "workspaceStrategy":{"type":"root"},
 "initialMessage":{"messageId":"<uuid>","text":"hello","attachments":[]}}
```

* Result: `{threadId, projection: ThreadProjection, resumed, sequence?}`.
* `workspaceStrategy`: `{type:"root",branch?} | {type:"existing_worktree",worktreePath,branch?} | {type:"worktree",baseRef,branch?,startFromOrigin?}`.
* `creationSource` ∈ `web|mobile|mcp|provider|server`. The web UI uses `"web"`; it is unclear whether another value is better for a native client. `"web"` is safe.
* The web client builds this in `runtime-DLJNEawq.js` (`launchThread` call with `reuseExistingThread`). Alternatively dispatch `thread.create` (all fields required; `createdBy`/`creationSource` are needed via `OrchestrationV2CreationFields`) and then `message.dispatch`.

### Sending a message / starting a turn: `orchestration.dispatchCommand`

The payload is the bare command object (`OrchestrationV2Command` union, MER ~20357). The result is `{sequence}` (`OrchestrationV2DispatchCommandResult`). This is exactly what the web client sends (`EnvironmentCommands.dispatchMessage`, runtime chunk):

```json
{"type":"message.dispatch","commandId":"<uuid>","createdBy":"user","creationSource":"web",
 "threadId":"<threadId>","messageId":"<uuid>","text":"next prompt","attachments":[],
 "modelSelection":{"instanceId":"codex","model":"gpt-6-astra","options":[{"id":"effort","value":"medium"}]},
 "deliveryIntent":"auto",
 "dispatchMode":{"type":"start_immediately"}}
```

* `modelSelection` is optional. When present it switches model/effort for this run.
* `dispatchMode` is one of `{type:"start_immediately"}`, `{type:"queue_after_active"}`, `{type:"steer_active",targetRunId}`, `{type:"restart_active",targetRunId}`, `{type:"defer_start",workspaceStrategy?}`.
* `deliveryIntent` ∈ `auto|steer|restart`. The web UI sends `auto` + `start_immediately` for a normal send and `queue_after_active` for "queue".
* Other fields: `context?`, `titleSeed?`, `freshContext?`, `sourcePlanRef?`, …
* `ModelSelection` wire shape (MER 15815): `{instanceId, model, options?:[{id, value: string|boolean}]}`. The decoder also accepts the legacy `{provider, model, options:{k:v}}`.
* Other useful commands:
  * `thread.model-selection.set {commandId,threadId,modelSelection}`
  * `thread.runtime-mode.set {…,runtimeMode}`
  * `thread.interaction-mode.set {…,interactionMode:"default"|"plan"}`
  * `thread.archive`, `thread.delete {onlyIfUnused?}`
  * `queued-run.cancel {runId}`

### Interrupting / stopping

* `{"type":"run.interrupt","commandId","threadId","runId":"<active run>","reason?":"…","holdQueue?":true}`. Find the active run via `ThreadShell.activeRunId`, or the last run whose status is `preparing|starting|running|waiting`. The UI sends `holdQueue:true`.
* `{"type":"thread.stop","commandId","threadId","reason?","stopDelegatedTasks?"}` is used when `descriptor.capabilities.threadStop === true` (web `interruptThreadTurn`).
* If the provider doesn't respond in time, a `run_interrupt_request` item gets `unresponsiveAt`; then `orchestration.forceStopThread`.

### Approvals / permission requests

* **Runtime modes** (`RuntimeMode$1`, MER 7918): `"approval-required" | "auto-accept-edits" | "auto" | "full-access"`. The default is `full-access` (`DEFAULT_RUNTIME_MODE$1`; settings `defaultRuntimeMode`). Per-provider support is in `ServerProvider.supportedRuntimeModes`.
* A request shows up in three places:
  1. `ThreadShell.pendingRuntimeRequest` (summary for the list).
  2. `projection.runtimeRequests[]` with `{id,nodeId,kind,status:"pending"|"resolved"|"expired"|"cancelled",responseCapability:{type:"live",providerSessionId,supportsFeedback?}|{type:"message"}|{type:"not_resumable",reason},createdAt,resolvedAt,decision?,feedback?,answers?}`. `kind` ∈ `command|file-read|file-change|mcp-elicitation|permission|dynamic_tool_call|user_input|auth_refresh`.
  3. A TurnItem of type `approval_request` (or `user_input_request`) carrying the prompt and the allowed `options`.
* Updates arrive as `runtime-request.updated` / `turn-item.updated` events.
* **Answer an approval:**
  ```json
  {"type":"runtime-request.respond","commandId":"<uuid>","threadId":"…","requestId":"<RuntimeRequestId>","decision":"accept","feedback":"optional"}
  ```
  `ProviderApprovalDecision` = `accept | acceptForSession | acceptAlways | decline | cancel` (MER 7942). Offer only what the item's `options` lists.
* **Answer a question:** the same command with `answers: {<questionId>: <value>}` and optional `attachmentsByQuestionId`. `thread.user-input.dismiss {requestId}` dismisses it.

---

## 4. Model selection data

* `server.getConfig` (payload `{}`) → `ServerConfig`. Or `subscribeServerConfig` (stream, payload `{environmentThemes?,usageLimitSources?,usageLimitsCommand?,workspaceSnapshotsOnDemand?,providerCatalogsOnDemand?,providerCatalogDigests?,providerStatusDeltas?}`; send `{}`).
* `ServerConfig` (MER 35225): `{environment, auth, cwd, hostname?, keybindingsConfigPath, keybindings, issues, providers: ServerProvider[], availableEditors, observability, settings: ServerSettings, managedPolicy?, shellThreadFamilies?, shellOlderSettled?, threadSnapshotPagination?, serverTime?, …}`.
* Stream events (`ServerConfigStreamEvent`):
  * `{version:1,type:"snapshot",config}`
  * `{version:1,type:"providerStatuses",payload:{providers}}`
  * `{version:1,type:"providerStatusDeltas",…}` (only if opted in)
  * `{version:1,type:"settingsUpdated",payload:{settings}}`
  * `{version:1,type:"keybindingsUpdated",payload:{keybindings,issues}}`
  * themes / usage-limit events (opt-in)
* `ServerProvider` (MER 34890):
  ```js
  { instanceId, driver /* codex|claudeAgent|cursor|grok|fx|kiro|muse|pi|acpRegistry|opencode */,
    displayName?, accentColor?, iconUrl?, enabled, installed, version, status:"ready"|"warning"|"error"|"disabled",
    auth:{status:"authenticated"|"unauthenticated"|"unknown",label?,email?,…}, availability?, unavailableReason?,
    supportedRuntimeModes?, showInteractionModeToggle?, reportsContextWindow?,
    models:[ServerProviderModel], slashCommands, skills, workspaceSnapshots?, usageLimits?, … }
  ```
* `ServerProviderModel`: `{slug, name, shortName?, subProvider?, aliases?, badge?, isCustom, isDefault?, isLegacy?, supportsTextGeneration?, capabilities: {optionDescriptors?: ProviderOptionDescriptor[]} | null}`. `slug` goes in `modelSelection.model`.
* `ProviderOptionDescriptor` (MER ~3452):
  * `{type:"select", id, label, description?, options:[{id,label,description?,isDefault?}], currentValue?, promptInjectedValues?, role?:"reasoning"}`
  * `{type:"boolean", id, label, description?, currentValue?}`
  * The selected value goes into `modelSelection.options: [{id, value}]`. Observed ids in settings: `effort`, `contextWindow`.
* Per-cwd catalogs: `server.refreshProviders {instanceId?, cwd?, refreshModels?, modelCatalogOnly?, …}` → `{providers}`.
* **Defaults and favorites:** `ServerSettings` (settings.ts MER ~32545) arrives as `config.settings`, with secrets redacted (`redactServerSettingsForClient`):
  * `defaultModelSelection: ModelSelection|null`
  * `fallbackModelSelection`
  * `defaultRuntimeMode` (default `full-access`)
  * `favorites: [{provider: ProviderInstanceId, model}] | null`
  * `providerModelPreferences: {[instanceId]: {hiddenModels, modelOrder}} | null`
  * `providerInstances: {[instanceId]: {driver, displayName?, accentColor?, environment?, enabled?, config?}}`
  * `projectSettingsOverrides[projectId].defaultModelSelection/defaultRuntimeMode/providerInstances`
* Each project also has `OrchestrationProjectShell.defaultModelSelection`. `ClientSettingsSchema` (`client-settings.json`) has its own `favorites` too; server `favorites:null` means not yet migrated from the client copy.
* Patch settings via `server.updateSettings` with payload `{patch: ClientServerSettingsPatch}` (rpc.ts `WsServerUpdateSettingsRpc`, MER ≈39952). The patch shape is based on `ServerSettingsPatch`: `setModelFavorites:[{provider,model,favorite}]`, `defaultModelSelection`, …. `server.getSettings` also exists.
* This instance's `settings.json` keys are `favorites`, `defaultModelSelection` (`{instanceId:"claudeAgent",model:"claude-opus-5-5",options:[{id:"effort",value:"high"},{id:"contextWindow",value:"1m"}]}`), `textGenerationModelSelection`, `providerInstances` (`codex`, `codex_<uuid>`), `idleCompaction`, `linkedEnvironmentsEnabled`, `projectSettingsFolded`.

---

## 5. Things that will bite a second client

1. **One server per T3 home.** `acquireServerOwnership` (RT 2907) takes an exclusive SQLite transaction on `<state>/server-owner.sqlite`; a second server gets `ServerAlreadyRunningError`. Our own spawned server can't share `~/.t3` with a running Electron app or a `t3` service. Either join the running one (1b) or use another `--base-dir`/`t3Home`, which means separate projects, threads and settings.
2. **Port 3773** is the desktop-mode default with no auto-selection. Pass an explicit free port.
3. **Parent-PID watchdog** in desktop mode with a bootstrap token (CLI 10762): the server exits if its parent changes.
4. **Desktop-bootstrap exchange revokes earlier desktop-bootstrap sessions** (`replaceActiveForSubjectAndMethod`). Two clients sharing one bootstrap token keep kicking each other off. Exchange once and share the access token, or give the second client a pairing code.
5. **Protocol gate:** `/ws` requires `?orchestrationProtocol=2` (426 otherwise) and HTTP orchestration routes require `x-t3-orchestration-protocol: 2`. Check `/.well-known/t3/environment` → `orchestrationProtocolVersion` (2) and `serverVersion` (0.1.11). There is no other version handshake. Everything else is capability flags: `ServerConfig.shell*`/`thread*` booleans, `descriptor.capabilities.*` (e.g. `threadStop`, `accessTokenRenewal`), and request opt-ins. Unknown union members are tolerated via `ForwardCompatible*` schemas, so decode leniently.
6. **No single-client lock on the socket.** Each WS gets its own RPC clientId. Multiple sessions can subscribe at once and see each other's commands through the event stream (`creationSource` tells who created what). `sessions.markConnected` tracks connection counts per session for the "authorized clients" UI.
7. **Acks are mandatory** for streams (§2). Effect's default per-chunk backpressure applies to every stream RPC except the three windowed ones.
8. **Scopes:** the server authorizes every RPC by scope (`RpcScopeAuthorization`, `layer$105(session.scopes, …)` in SRV 83357). A pairing code with default scopes has everything except `relay:configure`. Failures come back as `EnvironmentAuthorizationError{message,requiredScope,requiredPermission?}` inside the Exit cause.
9. **Token expiry:** Bearer tokens are 30 days and **not renewable** without DPoP; plan for re-pairing. Sockets close when the session is revoked from the UI.
10. **Browser cookie path is Origin-checked**; a native client should use Bearer.
11. **Big payloads:** full thread snapshots can be large. `frameParts` exists for that; leave it off unless the `\x1e` reassembly is implemented. `acceptBoundedSnapshot` plus the `/history` HTTP route give paging.

### Not confirmed / open

* The exact encoding produced by `encode$6` for the rotating bootstrap token (hex vs base64url). Static tokens avoid the question.
* Whether stream-end `Exit` carries `"value":null` or omits it. Accept both.
* How `ClientServerSettingsPatch` differs from `ServerSettingsPatch` (not inspected).
* None of this was exercised against a live server. Everything above is from reading the code.
