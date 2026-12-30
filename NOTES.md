# Development notes

Things learned while building Kapelle that the code doesn't make obvious.
`docs/research/` has the protocol notes with their evidence; this has what
went wrong on the way and what to watch for.

## Claude Code (2.1.332)

- **Slash commands run in headless mode.** A user message `/context` on
  stream-json ran Claude Code's local command: a synthetic `assistant`
  message (`model: "<synthetic>"`, usage all zeros) with its Markdown
  report, and a `result` with `num_turns: 0` and no cost. Skills and prompt
  commands are ordinary turns. The `initialize` reply's `commands` lists
  them all (`name`, `description`, `argumentHint`), depending on the
  folder; Kapelle carries out `/model`, `/effort`, `/clear` and `/rename`
  itself, as they change what Kapelle shows.
- **How full the context is:** the last top-level `assistant` message's
  `usage` (input + cache read + cache creation + output); the window is
  `result.modelUsage[<model>].contextWindow`. Subagents' messages fill
  their own context and are left out.

- **Subagents run in the background.** The `Agent` tool returns at once
  ("Async agent launched"); the turn that started it can end with its
  `result` while the subagent still works, its messages keep arriving with
  `parent_tool_use_id`, and when it is done Claude Code starts the next turn
  itself. So "the turn finished" isn't "the thread is idle":
  `system/background_tasks_changed` says what is still running, and Kapelle
  keeps a thread working for a second after that list empties, until the
  agent's own next turn begins (without that the thread flickered to Active
  for a few milliseconds; a test caught it).
- **A stopped turn is reported as an error.** After our `interrupt` the
  `result` has `is_error: true` and `subtype: "error_during_execution"`.
  The translator is told an interrupt was sent and reads it as "stopped".
- **Questions need `--permission-prompt-tool stdio`.** Without it
  `AskUserQuestion` is disabled and the model asks in prose. With it,
  questions and permission prompts come as `can_use_tool` requests.
- **Reasoning arrives without its text** on this setup: only the fact and a
  token estimate. The "Thinking" row then has nothing to open.
- **One content block per `assistant` event,** and the event for a block
  comes before that block's `content_block_stop`. Streamed blocks are
  matched to their final text by message id and kind, oldest first.
- **A new file has an empty `structuredPatch`;** its line count comes from
  the content written (`tool_use_result.type == "create"`).
- **A conversation that is gone:** `--resume <id>` answers with one error
  `result` with `num_turns: 0` and exits 1. Only read as "missing" when no
  turn has begun on that process.
- An `initialize`-only run lists the models in about a second and bills
  nothing; a title run with `--tools "" --setting-sources ""
  --no-session-persistence` takes under a second and costs about $0.0003.

## qtbridge 0.4.1

(The window drawn with Qt is gone since 0.9.6, and with it its QML files,
`tools/shot.sh`, `tools/qml-smoke.sh`, `tools/qml-tests.sh`,
`tools/perf/typing.sh`, `--shot-up` and `kapelle.notifyrc`. This section,
the next and what is said of those elsewhere are kept for what was
learned.)

- A model's row (`QModelItem`) has **at most 15 fields**. The chat row keeps
  what only some rows need in one JSON field, `extra`.
- QML reads a model's roles by the **Rust field names** (`needs_user`), and
  a role can't be called `id` (not a property name in QML) or `data` (it is
  `Item`'s own): the rows are named `row_id` and carry `extra`.
- `console.log` from QML isn't printed; `console.warn` is.
- `include_bytes_qml!` runs when `main.rs` is compiled. A QML file that is
  renamed keeps its date, cargo doesn't notice, and the old name stays
  embedded: touch the file (or `main.rs`).
- The window's own root item can't be grabbed for a picture ("item has no
  QML engine"); the page stack can.
- Kapelle uses the published crate as it is. A panic in a slot or a model
  callback aborts the process (qtcord carries a patch that catches it).

## QML, Kirigami, Breeze

- A file named `Row.qml` loses to QtQuick's own `Row`; the rows' base type
  is `ChatRow.qml`. `Menu` has a final `title`.
- The layers (settings, reader) get Kirigami's tool bar with a way back
  because the window's `globalToolBar.style` is `ToolBar`; the page under
  them turns it off for itself with `globalToolBarStyle: None`.
- `FormComboBoxDelegate` forgets its `currentIndex` when its model is set;
  the settings page puts it back by hand.
- Warnings that aren't ours: Kirigami's `PageRow.qml` "conflicting anchors"
  when a layer is pushed, and Breeze's `TextArea.qml:92` "Unable to assign …
  to QQuickTextInput". `tools/qml-smoke.sh` fails only on `qrc:/kapelle/`.
- **The Breeze text cursor redraws the window at every frame** while a text
  field has the focus (see `PERF_LEDGER.md`). Left as it is.
- Off-screen (`QT_QPA_PLATFORM=offscreen`) there is no icon theme and Qt's
  fallback colours; pictures for judging the look are taken on the desktop
  (`SHOT_ON_SCREEN=1 tools/shot.sh …`).
- Qt's rich text: tables need `border-collapse: collapse` or every cell is
  drawn with its own border beside its neighbour's; a task-list item keeps
  its bullet before the box.
- **A fast high-resolution wheel stalls a `QQC2.ScrollView`.** Breeze's
  ScrollView scrolls with Kirigami's `WheelHandler` (6.24, unchanged on
  master), which starts its animation over from where the view is at every
  wheel event; events coming faster than frames keep it where it is until
  the wheel slows. Qt's own Flickable wheel is worse (it barely moves). The
  chat and the reader are bare views with `WheelScroller.qml` and an
  attached `QQC2.ScrollBar`; `crates/app/tests/qml/tst_wheel_scroller.qml`
  turns a synthetic wheel at several speeds.
- **The chat is laid out from the bottom up, newest row first**
  (`verticalLayoutDirection: BottomToTop`; `newest_first` in `ui/models.rs` turns
  the view's row changes round). In reading order it had to jump to its
  end when a thread opened, and with rows of unknown heights the list made
  a delegate for every row on the way; `reuseItems` then kept them all.
  Memory grew with every thread opened, by its whole length (a 300-row
  thread opened 60 times: 299 delegates kept, 98 MB at the peak; from the
  bottom up, 38 and 56 MB; `positionViewAtIndex` was no better, and
  draining the pool left 190 MB behind). From the bottom up it opens at
  its newest row with nothing to jump over, a row that arrives or grows
  (streamed text, an image that has loaded) stays in view, and a view
  scrolled up stays where it is, with no code to follow the end.
- **Kirigami Addons' `FormSwitchDelegate` writes its own `checked`** as it
  starts, which breaks a binding to it; `FormSpinBoxDelegate` clamps its
  value to `from` as it is made, which a `onValueChanged` that saves would
  take for the user's choice. The settings page sets both by hand and
  ignores the box until it is made.
- **Inside Kirigami Addons' `FormComboBoxDelegate`, `page` is a property
  of its own**: `page.x` there doesn't reach a page with `id: page`. The
  profiles' boxes get what they need through their card.
- **`FormTextFieldDelegate` calls `i18ndc`**, which only exists with KDE's
  translations loaded (Kapelle doesn't); the settings page has its own
  label-and-field (`NameField`).
- A `qslot` returning a `serde_json::Value` reaches QML as `undefined`:
  lists go through a session property instead (`loadActivities`).
- A submenu that is there only sometimes ("Move to" with two profiles or
  more) is put in with an `Instantiator` (`insertMenu` / `removeMenu`): a
  `Menu` inside a `Menu` can't be hidden.
- `grabToImage` on the page stack doesn't show popups (they are on the
  window's overlay): the slash menu can't be seen in `--shot` pictures.
  `--shot-up <px>` scrolls the chat up before the picture.

## Plasma's activities

- Kapelle asks `org.kde.ActivityManager` (`/ActivityManager/Activities`,
  interface `org.kde.ActivityManager.Activities`) for `CurrentActivity`,
  `ListActivities` and `ActivityName`, and listens to
  `CurrentActivityChanged` (`activities.cpp`). A D-Bus signal is delivered
  to a slot, so the watcher is a `QObject` and `build.rs` runs moc on its
  header.
- On Wayland an app can't put its own window on an activity (only KWin
  rules can), which is why profiles are groups inside one window and not
  a Kapelle per activity.
- Pictures (`--shot`) off-screen still ask the real activity manager on
  the session bus: they show which activity is current.

## KSyntaxHighlighting (6.24)

- `Repository.definitionForName` takes fence names in any case (`rust`,
  `python`, `js`, `cpp`, `json`, `toml`, `qml`, `diff`…); what it doesn't
  know comes back as the definition called `None`, not an empty one. Then
  the name is tried as a file ending (`sh`, `md`, `ini`). Only `shell`,
  `console`, `shellsession` and `terminal` needed an alias (to Bash); the
  table is in `rows/Highlighter.qml`.
- The QML module is all that is used; no KDE headers are needed to build.

## Composer styling (2026-12-01)

- The composer's Markdown is drawn by `ComposerStyle`
  (`crates/app/src/composer_highlighter.h`), a `QSyntaxHighlighter` styled
  by `kapelle_core::composer_style`. A symbol is hidden by a letter spacing
  of `QFont::AbsoluteSpacing` and minus its own advance, measured in the
  font it is drawn in (a heading's, code's), plus a transparent colour.
  `QFont::PercentageSpacing` at 0 doesn't hide anything: the characters
  keep their width.
- On an edit, its `parse` is connected to `contentsChange` before
  `QSyntaxHighlighter::setDocument` (so the base class styles the edited
  line with the new runs) and `restyleChanged` after (for other lines whose
  runs changed, such as below a fence just opened).
- A `QTextDocument` signals no `contentsChange` until it has a layout: a
  test document needs `documentLayout()` called first, or its edits
  arrive as one.
- moc includes the header by a path relative to its output; `build.rs`
  gives it real paths, or a worktree whose `target` links to another
  checkout's includes that checkout's header.
- `tools/perf/typing.sh` times keys typed into the composer, styled and
  not (`KAPELLE_TYPING_PROBE=<kilobytes of draft>`,
  `KAPELLE_TYPING_PROBE_PLAIN=1`). On the desktop the windows must stay in
  front: a covered window gets no frames on Wayland and records none.
  Release build on this laptop, Qt 6.10, Wayland, 2026-12-01, median key
  to frame:

  | Draft | Styled | Plain | Styling per key |
  |---|---|---|---|
  | empty, idle | 1.68 ms | 1.75 ms | 16 µs |
  | 200 KB, idle | 8.68 ms | 4.11 ms | 3.0 ms |
  | empty, a reply streaming | 16.48 ms | 16.58 ms | 13 µs |

  The 200 KB draft is past the 2 ms the design allowed before parsing only
  from the edited line's top-level element: the whole text is parsed and
  every line's runs hashed on each key. While a reply streams, a key waits
  a whole frame whether styled or not: not the styling's doing.

## Tests

- The fake `claude` (`crates/core/tests/fake_claude.py`) follows a scenario
  and replays the recordings in `tests/fixtures/claude/`. Its log has the
  process's pid on every line, because the service also starts runs that
  aren't conversations (the models, a title) and their lines interleave.
- Tests wait for things (`eventually`, `wait`, `seen_or_wait`) and don't
  sleep for a fixed time: under a full `cargo test` the fake takes a
  hundred milliseconds to start.
- Recordings are made with `tools/probe_claude.py --raw DIR` and made safe
  to commit with `tools/scrub_fixture.py` (the account's e-mail is in the
  `initialize` reply).

## Projects on another machine (spikes, 2026-11-25)

### Claude Code with its tools replaced by MCP ones

Run on this laptop with Claude Code 2.1.332 on Haiku, the core design's
streaming flags plus `--tools`, `--mcp-config`, `--append-system-prompt`,
in an empty "stand-in" folder; a stdio MCP server in Python served `Read`,
`Bash`, `Sleep` and `Shot` for another folder. About three cents in all.
Everything below worked the first time.

- **The built-in tools** (`system/init` `tools`, no `--tools` flag):
  `Task`, `AskUserQuestion`, `Bash`, `CronCreate`, `CronDelete`,
  `CronList`, `DesignSync`, `Edit`, `EnterPlanMode`, `EnterWorktree`,
  `ExitPlanMode`, `ExitWorktree`, `ListAgents`, `Monitor`, `NotebookEdit`,
  `Read`, `RemoteTrigger`, `ReportFindings`, `ScheduleWakeup`,
  `SendMessage`, `Skill`, `TaskStop`, `ToolSearch`, `WebFetch`,
  `WebSearch`, `Workflow`, `Write`. There is no `Glob`, `Grep`, `BashOutput`
  or `KillShell` in this version, and no language-server tool.
- **Kept for PC projects (Plan 2's `--tools`):**
  `Task,AskUserQuestion,CronCreate,CronDelete,CronList,EnterPlanMode,ExitPlanMode,ListAgents,ReportFindings,ScheduleWakeup,SendMessage,Skill,TaskStop,ToolSearch,WebFetch,WebSearch,RemoteTrigger`.
  Turned off: `Bash`, `Read`, `Edit`, `Write`, `NotebookEdit`, and also
  `Monitor` (runs a shell command here), `EnterWorktree`, `ExitWorktree`
  (git on this machine), `DesignSync` and `Workflow` (not tried; they look
  like they touch this machine's files, so they are off until someone
  checks). `ToolSearch` must stay: the MCP tools' schemas are deferred, and
  the model fetched them with `ToolSearch select:mcp__kapelle__Read,...`
  before its first call (every run did).
- **Names in the stream:** `mcp__kapelle__Read`, `mcp__kapelle__Bash`,
  `mcp__kapelle__Sleep`, `mcp__kapelle__Shot`. `--tools` didn't have to
  list them; `init` showed them next to the kept built-ins, with
  `mcp_servers: [{"name":"kapelle","status":"connected"}]`. The turn
  "Read notes.txt and tell me its second line, then run `uname -a`" made
  one `ToolSearch`, then `mcp__kapelle__Read` and `mcp__kapelle__Bash`; no
  built-in was tried (none exist in the list). The model passed absolute
  paths in the target folder in one run and the bare `notes.txt` in
  others; the server has to take both.
- **Subagents get the MCP tools.** "Use the Explore agent to find which file
  mentions `kapelle-spike`": the Explore agent's messages (with
  `parent_tool_use_id`) show its own `ToolSearch`, then two
  `mcp__kapelle__Bash` calls (`grep -rn`, `find`), and the right answer
  (`other.md`). Note the tool is called `Agent` in the stream, `Task` in
  the `--tools` list. So the design's fallback wording isn't needed.
- **Permission prompts arrive for MCP tools** in `manual` (default) and
  `acceptEdits`: a `can_use_tool` control request for `mcp__kapelle__Read`
  and another for `mcp__kapelle__Bash` (`acceptEdits` doesn't wave MCP
  tools through, since they aren't Claude Code's own edits). In
  `bypassPermissions` there is none. `plan` was not tried.
- **The MCP timeout isn't a problem.** A 700 s `Sleep` returned its answer
  after 700 s, with no `MCP_TOOL_TIMEOUT` set and with
  `MCP_TOOL_TIMEOUT=3600000`; Claude Code did not give up in either run (so
  the default is above 700 s). The variable is read: with
  `MCP_TOOL_TIMEOUT=5000` a 20 s `Sleep` came back as an error result
  (`MCP server "kapelle" tool "Sleep" timed out after 5s`), and the model
  tried once more. Plan 2 sets `MCP_TOOL_TIMEOUT=3600000` anyway. The
  default's real value and what happens past 3 600 s were not measured.
- **Images work.** `Shot` returned `{"type":"image","data":<base64>,
  "mimeType":"image/png"}`; it reached the stream as a `tool_result` block
  `{"type":"image","source":{"type":"base64","media_type":"image/png",...}}`
  and Haiku described the plain red 64x64 PNG as "a plain, solid red
  square".
- **Resume keeps the first prompt.** Resumed with another
  `--append-system-prompt` (machine `OTHER`, folder `/srv/other-project`),
  the model said it was in the first folder, the one from the original
  prompt. This is documented in `claude --help`: the system prompt is
  recorded on the conversation's first request and later launches' text is
  ignored. So a PC project's machine and folder can't change under a
  session; a changed folder needs a new session. `--tools` and
  `--mcp-config` are not recorded: they were passed again on resume and
  worked.
- **The server got more than the four calls.** Claude Code first sends
  `server/discover` (a newer-protocol probe), then `initialize`
  (protocolVersion `2025-11-25`), `notifications/initialized` and
  `tools/list`. The server answered the probe with a JSON-RPC error
  (-32601) and nothing went wrong.
- The runs used `--strict-mcp-config --setting-sources ""` as
  `tools/probe_claude.py` does, so the account's own MCP servers, hooks and
  settings were out of the way; runs with them on were not tried.

**Decisions for Plan 2:**

- `--tools` as above.
- Subagents: only the Explore agent was tried, and it got and used the
  `mcp__kapelle__*` tools. General-purpose and custom agents were not
  tried. Plan 2 assumes the tools reach subagents; if some type turns out
  not to get them, the design's fallback wording ("give file work on the PC
  only to subagents that can") is the answer.
- Permission modes: offer `manual`, `acceptEdits` and `bypassPermissions`
  for PC projects. `manual` and `acceptEdits` depend on prompts, and both
  prompt for the MCP tools (a `can_use_tool` request for
  `mcp__kapelle__Read` and one for `mcp__kapelle__Bash` in each run).
  `bypassPermissions` stays offered although no `can_use_tool` arrives: it
  allows everything without asking, built-in tools too, so that is the mode
  working as designed, not a gap. The run showed the MCP calls going
  through unprompted, with the right answer. `plan` was not tried.
- Set `MCP_TOOL_TIMEOUT=3600000`.
- Results with images are supported (Plan 4).
- A session's "where you are" text is fixed at its first turn.

### An invisible screen on the PC

The PC is reached with `ssh rtx` (the destination the user chose; the
laptop's `~/.ssh/config` also has `win` and `deck`). It runs Arch Linux
with Plasma on Wayland, and was on and logged in during the spike. Nothing
was installed on either machine. Throwaway files: `/tmp/kapelle-spikes/2/`
on both. The PC has two GPUs (RTX 5070 Ti, and the Radeon 610M inside the
CPU); everything below ran on the NVIDIA one. No GPU app was named by the
user, so the demos were `vkcube` and `glxgears`, which are installed there.

- **Tools on the PC:** `kwin_wayland` 6.8.3, `spectacle`, `vkcube`,
  `vkgears`, `glxgears`, `dbus-run-session`, `Xwayland`, `nvidia-smi`,
  `vulkaninfo`, `python3` (with `gi`), `qdbus6`, `busctl`. Missing:
  `weston`, `sway`, `cage`, `grim`, `radeontop`. Step 5 (a wlroots
  compositor) was not needed and could not have been tried anyway.
- **KWin starts beside the PC's own KWin, with no clash.** Started over ssh
  with the desktop's variables removed, in its own D-Bus session:

  ```sh
  env -u WAYLAND_DISPLAY -u DISPLAY -u DBUS_SESSION_BUS_ADDRESS \
      -u KDE_FULL_SESSION -u XDG_CURRENT_DESKTOP -u XDG_SESSION_TYPE \
    setsid -f dbus-run-session -- ./run.sh > kwin.log 2>&1 < /dev/null
  ```

  where `run.sh` writes `$DBUS_SESSION_BUS_ADDRESS` to a file (`bus`) and
  then `exec`s
  `kwin_wayland --virtual --width 1920 --height 1080 --socket kapelle-screen-1 --xwayland`.
  Up in under 6 s. The log has only two lines (the private bus starting
  `org.kde.NightTime`). The socket is `/run/user/1000/kapelle-screen-1`.
  The desktop's own KWin (pid 1454, `wayland-1`) was untouched; the second
  bus has its own `org.kde.KWin`, so no name clash. The command returns at
  once; the file `bus` is how later commands join the same D-Bus session.
- **GPU apps render on the NVIDIA GPU.** With
  `WAYLAND_DISPLAY=kapelle-screen-1` and no `DISPLAY`, `vkcube --wsi wayland`
  printed `Selected GPU 0: NVIDIA GeForce RTX 5070 Ti`, and `nvidia-smi`
  listed it as `C+G` next to the virtual KWin (it also used the GPU, 22 MiB).
  `vkcube` printed no frame rate and none was measured. `glxgears` through
  the virtual KWin's Xwayland reported `GL_RENDERER = NVIDIA GeForce RTX
  5070 Ti` and 60.0 FPS (synced to the virtual screen's refresh).
- **X11 apps need the right `DISPLAY`.** The virtual KWin started its own
  Xwayland, which took `:3` (the desktop's are `:1` and `:2`). KWin does not
  tell the launcher: `/proc/<pid>/environ` of KWin is not readable, and
  `glxgears` without `DISPLAY` failed with "couldn't open display". It was
  found by `ls /tmp/.X11-unix` and `pgrep -a Xwayland` (a new `Xwayland :3
  ... -rootless`). The number is only "next free", so Plan 4 must find it
  after startup (for instance the new `Xwayland` whose parent is the new
  KWin) and not assume `:3`. A cleaner way was not looked for.
- **Screenshots: Spectacle works, and so does `ScreenShot2`.** Inside the
  private D-Bus session (`DBUS_SESSION_BUS_ADDRESS=$(cat bus)`):
  - `spectacle -b -n -f -o /tmp/kapelle-spikes/2/full.png` gave a 1920x1080
    PNG of only the virtual screen: a black background with the `vkcube`
    window (decorated, cube drawn) in the middle; with `glxgears` started it
    showed the gears window above the cube. Nothing of the real desktop.
  - `spectacle -b -n -a -o FILE` (active window) gave a 630x666 PNG of just
    the `vkcube` window with title bar and drop shadow. Which window is
    "active" is up to KWin (the newest, in these runs).
  - `-u` (window under the cursor) timed out after 20 s, as the virtual
    screen has no pointer; `-m` (current monitor) and `-r` were not tried;
    `-w` is "wait for a click", not a window flag.
  - KWin's `org.kde.KWin.ScreenShot2`, called from plain Python (`gi`,
    `Gio`, a pipe passed as a unix fd) with no desktop file or other
    permission, worked: `CaptureActiveScreen` returned `screen: Virtual-0`,
    1920x1080, 8 294 400 raw bytes; `CaptureActiveWindow` returned
    `windowId {408e7e46-...}`, 300x300, and the window's content only, no
    title bar. The pixels are raw `format 16`/`18` (Qt `RGBX8888` and
    `RGBA8888_Premultiplied`) on the pipe, not PNG. `CaptureWindow` with that
    `windowId` string returned the same 300x300 picture. Methods listed:
    `CaptureWindow`, `CaptureActiveWindow`, `CaptureArea`, `CaptureScreen`,
    `CaptureActiveScreen`, `CaptureInteractive`.
  - Not found out: how to list the windows (to get ids for `CaptureWindow`
    without making each window active) — KWin's scripting interface was not
    tried; `spectacle` can't pick one by name. The `ScreenShot2` PNG
    conversion happens on our side (raw to PNG).
  - Not tried: input events into the virtual screen, `vkgears`, KWin
    `--virtual` with more than one output, or leaving it running for hours.
- **Clean-up:** the demos and the virtual KWin (and its D-Bus and Xwayland)
  were killed after the run. `pgrep -a` showed only the desktop's own
  processes; `/run/user/1000/kapelle-screen-1` and `/tmp/.X11-unix/X3` were
  gone. The desktop's KWin and plasmashell were not touched.

**Decision for Plan 4: an invisible screen works with KWin, and is not a
fallback case.**

- Start: the `env -u ... setsid -f dbus-run-session -- ./run.sh` command
  above (with `run.sh` as described); read the D-Bus address from the file
  it writes; wait for `/run/user/1000/kapelle-screen-1`.
- Environment for apps: `WAYLAND_DISPLAY=kapelle-screen-1`,
  `XDG_RUNTIME_DIR=/run/user/1000`, `DBUS_SESSION_BUS_ADDRESS=` the private
  one, and for X11 apps `DISPLAY=` the number found above (unset it for
  Wayland-only apps so they don't pick the real desktop's). `QT_QPA_PLATFORM`
  and the like were not needed for the two demos; Qt and Electron apps were
  not tried.
- Screen shot: `spectacle -b -n -f -o FILE.png` in the private D-Bus
  session (works as is, gives PNG). One window: `spectacle -b -n -a -o FILE`
  for the active window with its frame, or `ScreenShot2.CaptureWindow` by
  `windowId` for its content (raw pixels). Listing windows is open.
- Stop: kill the virtual `kwin_wayland --virtual` by pid; `dbus-run-session`
  then ends with it and takes the private bus down.
- Lesson from Task 3 Step 4: stopping the screen must kill the whole
  private session tree, not only `kwin_wayland`. A stray
  `/usr/lib/knighttimed` from this spike's private KWin/D-Bus session
  survived 2 h in an abandoned ssh session scope (`session-6`) and kept the
  user "logged in" to logind.

### A service on the PC outliving ssh

Run on `rtx` (Arch, logged in to Plasma) with `ssh -T -o BatchMode=yes rtx '...'`.
The remote login shell is zsh and the user is `matip`.

- **`systemd-run --user` survives ssh.** `systemd-run --user
  --unit=kapelle-spike --collect --quiet sleep 900; echo started` printed
  `/run/user/1000` for `$XDG_RUNTIME_DIR` and `started`. A new ssh session
  3 s later: `is-active` said `active`, `Main PID: 4590`, parent pid 1304
  (the user's systemd), own session. It was stopped with
  `systemctl --user stop kapelle-spike` after the check; the 900 s were not
  waited out.
- **`setsid -f` survives ssh, but only if its output is redirected.**
  `ssh rtx 'setsid -f sleep 900; echo started'` printed `started` and then the
  ssh command did not return (120 s timeout hit): the `sleep` still held the
  session's stdout. The sleep itself was alive afterwards with parent pid 1
  and its own session. With `setsid -f sleep 900 </dev/null >/dev/null 2>&1`
  ssh returned in 0.12 s and the sleep was alive 3 s later in a new ssh
  session (pid 4644, parent 1, own session). Killed by pid afterwards.
- **Lingering is off.** `test -e /var/lib/systemd/linger/$USER` is false;
  `loginctl show-user` says `Linger=no`, `State=active` (the desktop session).
- **Logged out (Step 4, done with the user, 22:33-22:37, rtx logged out at
  sddm):**
  - A stray `/usr/lib/knighttimed` from Task 2's private KWin/D-Bus session
    had survived 2 h in an abandoned ssh session scope (`session-6`),
    keeping the user "logged in" to logind. It was killed. Lesson for Plan 4:
    stopping the invisible screen must kill the whole private session tree.
  - With linger off and no session left, the user manager stopped: the
    `systemd-run` test unit and the `kapelle-remote` service both died
    within 75 s.
  - A `setsid -f` process survived with no session left. It holds its ssh
    session "closing", which keeps the user manager alive. This is because
    `KillUserProcesses` is off (the Arch default).
- **`PATH`, and `cargo`:**
  - Plain ssh command (non-login, non-interactive zsh):
    `/usr/local/sbin:/usr/local/bin:/usr/bin`; `cargo` is `/usr/bin/cargo`.
  - `bash -lc` over ssh adds `/opt/cuda/bin`, flatpak, jvm, perl dirs,
    `~/.local/share/pnpm/bin`, `/opt/rocm/bin`, `/usr/lib/rustup/bin`;
    `cargo` is `/usr/bin/cargo`.
  - `systemd-run --user --wait --pipe bash -lc 'echo $PATH; command -v cargo'`
    gives the same list plus `/home/matip/.local/bin` at the end; `cargo` is
    `/usr/bin/cargo`. The same with plain `bash -c` (no `-l`) gives the
    identical `PATH`: the user manager's own environment
    (`systemctl --user show-environment`) already carries it, so units get the
    login `PATH` without `-l`.
  - `~/.cargo/bin` exists but is on none of these; `cargo` here is the
    `/usr/bin` rustup proxy. A machine with a rustup-in-`~/.cargo/bin` install
    was not tried.
- **Clean-up:** `kapelle-spike` stopped, both sleeps killed, the two
  transient `-path` units ended on their own. `pgrep -af "sleep 900"` found
  only its own shell and `systemctl --user list-units 'kapelle*' --all` listed
  0 units. Lingering and other settings were not touched.

**Decision for Task 10:**

- Start the service with `systemd-run --user
  --unit=kapelle-remote-<profile>-<random id> -p KillMode=process
  --collect --quiet <exe> --remote-service --profile <profile>` (the id was
  the relay's pid until 2026-12-14; see the leftovers' section). It survives
  the ssh session ending; `systemctl --user is-active` and `stop` give status
  and stop; the unit gets the login `PATH` without `bash -lc`.
- `-p KillMode=process` and a unit per start were found by the final review
  (`KillMode=process` is now what the service runs with). By default (`KillMode=control-group`)
  the jobs live in the service's cgroup, so when the service ends (crash,
  OOM, `systemctl --user stop`) systemd kills every job with it and the next
  service has nothing to adopt; tried on the laptop, the child died with the
  default and survived with `KillMode=process`. A unit whose job outlived
  its service stays loaded, so `systemd-run` would refuse the same name
  again and every later start would fall back to `setsid`: each start gets
  its own unit, named after the relay's pid. The service's lock still keeps
  one service per profile.
- If `systemd-run` fails, `setsid -f <exe> --remote-service --profile
  <profile> </dev/null >/dev/null 2>&1` is a working fallback while the
  desktop session stays logged in. The redirects are required, or the ssh
  command never returns.
- Logged out: `systemd-run` stays the primary start (now with
  `KillMode=process`), but it does not survive the last session ending with
  linger off: the unit and the service died within 75 s. `setsid -f`
  survived logout only because of the logind default `KillUserProcesses=no`
  (it holds its ssh session "closing", which keeps the user manager alive);
  that is a machine setting, not a promise. Lingering (`loginctl
  enable-linger`, not done by us) is the proper answer, and the app can tell
  the user to run it.

### waypipe from Kapelle

For "Show me": a GUI app the agent runs on the PC, its window on the
laptop. Run 2026-11-25, 22:45-22:50, laptop to `rtx` on the same LAN. Kapelle
never installs waypipe; it was installed on both machines by the user.

- **Versions:** laptop 0.11.0 (`/usr/bin/waypipe`), rtx 0.11.3. Neither
  `--help` mentions reconnecting (`grep -iE "reconnect|control"` found
  nothing).
- **A window opens, started without a terminal.** `setsid -f sh -c 'exec
  waypipe ssh -o BatchMode=yes rtx kcalc' </dev/null >log 2>&1`, started
  22:45:31. On rtx this ran `waypipe --unlink-socket --threads 0 --compress
  lz4 --socket /tmp/waypipe-server-*.sock --display wayland-* server kcalc`,
  `kcalc`, and `waypipe -s ... server-conn`. The log stayed empty. The user:
  "a fully working, very responsive KCalculator window is now on my laptop,
  latency basically indistinguishable from native". Time to open was not
  measured.
- **A GPU app works.** `waypipe ssh -o BatchMode=yes rtx vkcube --wsi
  wayland`, the same way. vkcube's log: "Selected GPU 0: NVIDIA GeForce RTX
  5070 Ti, type: DiscreteGpu". `nvidia-smi` listed `vkcube` (15 MiB) and
  `waypipe` (10 MiB) as GPU compute apps (waypipe moves frames as GPU
  buffers). The user: "there's a spinning cube, it looks fully smooth,
  60fps".
- **A short network drop is survived.** The user turned the laptop's Wi-Fi
  off for about 10 s and back on. The user: "the window froze, became
  unresponsive, but after i reconnected it became responsive again almost
  instantly" (the rest of their message was cut off). Afterwards both
  waypipe clients on the laptop, both waypipe servers on rtx, `kcalc` and
  `vkcube` were all still running: the TCP connection just resumed.
- **A real disconnect ends the app.** Killing kcalc's `waypipe ssh` client
  on the laptop left kcalc running on rtx at first; it ended, with its
  waypipe server, about 41-45 s later (polled every 5 s), when the server
  side noticed the connection was gone. So an app started this way lives as
  long as its connection, plus up to about a minute. There is no reconnect.
- **Not tried:** outages longer than about 10 s, a changed IP address, a slow
  or lossy network (only the same LAN), apps other than kcalc and vkcube,
  and the job's folder (the app was started in the login directory).
- **Clean-up:** nothing of the spike left on either machine (checked with
  `pgrep`).

**Decision for Plan 4: "Show me" is `waypipe ssh`.**

- From a process without a terminal: `waypipe ssh -o BatchMode=yes
  <destination> <command>`, with stdin from `/dev/null` and stdout and stderr
  redirected, as in the first bullet.
- It has to run in the job's folder, so the command `cd`s there itself, for
  example `waypipe ssh ... <destination> sh -c 'cd <dir> && exec bash -lc
  <command>'`. This form was not tried; it is to be settled in Plan 4.
- Works with waypipe 0.11 on both ends, GPU apps included, and survives
  short network drops. No reconnect after a real disconnect, and the app on
  the PC ends up to about a minute after one.

### The link against the real PC

Run 2026-11-25, laptop to `rtx` (Arch, 16 CPUs, RTX 5070 Ti) on the same
LAN, Kapelle 0.1.0 installed there as the Arch package of commit ea66472.
Numbers are in `PERF_LEDGER.md`.

- **`--check-machine rtx`** printed the four lines; `lingering: off`, as
  Task 3 found.
- **A ping through the link is 2.0 ms at the median**, 2.6-2.8 ms at the
  95th percentile; a plain `ssh` with a shared connection takes 12 ms per
  call, nearly all of it starting the ssh process. The link keeps one
  connection and one process, so the design's 5 ms is met with room.
  The network itself is not quiet: ICMP to rtx over this Wi-Fi was 1.0 ms at
  best and 4.5 ms on average (20 pings), so the link adds little beyond it.
- **The idle service is one thread and doesn't wake.** 60 s of a service
  with no client and no job: voluntary context switches 15 before and 15
  after, the process having one thread. It
  counts little as a share of memory (PSS 9.0 MB), but its RSS is 33 MB,
  over the 20 MB target: 30 MB of the RSS is file pages of the 7.7 MB
  `/usr/bin/kapelle` and the libraries it maps, 25 MB of those shared with
  other processes; only 3.1 MB is its own memory.
- **No smem, perf or strace on rtx**, and nothing was installed: memory is
  from `ps -o rss` and `/proc/<pid>/smaps_rollup`, wakeups from
  `voluntary_ctxt_switches` in `/proc/<pid>/task/*/status`.
- **Lid closed during a job.** Recorded by the controller with the user,
  2026-11-25, 22:55-23:05. `link_probe rtx run 'sleep 300; echo survived'`
  started 22:58:03 and the user closed the laptop's lid. The laptop slept
  about 19 s: the probe's monotonic clock read 281.3 s when the result came
  at 23:03:03, against 300 s on the wall clock. No disconnect was logged:
  ssh's keepalive (ServerAliveInterval=15, CountMax=2, so about 30 s of
  silence) wasn't exceeded and the TCP connection resumed after the sleep.
  The result arrived as normal, `Exited { code: 0, ... }` and `survived`. An
  earlier 120 s run had finished before the lid was closed and showed
  nothing. Not tried: a sleep long enough to cause a real disconnect (the lid
  would have to stay closed longer than about 45 s).
- **A real disconnect over real ssh.** `link_probe rtx run 'sleep 40; echo
  survived'`, the probe's ssh child killed with signal 9 at 9.8 s. stderr:
  `[9.771s] disconnected: The connection to rtx ended.`, then `[10.904s]
  connected (Kapelle 0.1.0)`, about 1.1 s later (the first backoff step). The
  result, `[40.192s] Exited { code: 0 }` and `survived`, arrived over the new
  connection. The job ran once; nothing was left on rtx afterwards.

## Claude Code's file and shell tools (2.1.332)

Recorded on 2026-11-25 (plan 2, Task 1) so the `kapelle` MCP tools can copy
Claude Code's own. The corpus is `crates/core/tests/corpus/claude-2.1.332/`
(its README gives the format and placeholders); `tools/probe_claude.py --raw
DIR tools` remakes it: Haiku (`claude-haiku-5-5`), `bypassPermissions`, the PC
`--tools` list (then still with EnterPlanMode and ExitPlanMode) plus
`Read,Edit,Write,Bash`, one exact call per turn, the turn interrupted as soon
as the result is in. About six cents a run.

- **Where the texts come from.** A session's transcript
  (`~/.claude/projects/<folder>/<session>.jsonl`) records every API request:
  `api-request-shape` has the tool definitions sent, `api-request-blob` the
  messages, `attachment` entries the reminders with their `rendered` text. The
  probe reads it (it holds the account's e-mail: never commit it). Every
  tool_result in the stream was identical to the one in the API request. The
  edit and write groups were also run in `acceptEdits`: identical. Two runs
  of each group gave the same text once ids and paths were replaced.
- **Definitions.** Read, Edit, Write and Bash in `crates/core/src/machine/tools/schemas.json`
  are the ones the probe's stream-json session sent, with these changes:
  "from the local filesystem" and the like became "on the project's machine
  (the PC). Every path is on that machine, not on this computer."; Read loses
  `pages` and the PDF and notebook sentence; Bash loses `dangerouslyDisableSandbox`,
  and its `run_in_background` text names JobOutput/JobStop/Jobs instead of
  the background timeout (default 1 800 000, max 7 200 000 ms), Monitor and
  TaskStop. `allow_large` is kept: 2.1.332 has it and acts on it (below). A
  `claude -p` text run, caught by pointing `ANTHROPIC_BASE_URL` at a local
  server that answered 400, sent the same four definitions except Bash's
  background default (600 000 there). The definitions Claude Code gave the
  agent doing Task 1 have the same fields and nearly the same text. Glob and Grep are not in 2.1.332: their
  entries are rebuilt from the earlier built-in tools' documented schemas
  with the fields the plan lists, not recorded. The three job tools are new.

**Read**

- Each line is `{n}\t{text}`, numbers unpadded, from 1. A file ending in `\n`
  gets one more, empty, numbered line (`1\talpha\n2\tbeta\n3\tgamma\n4\t`),
  and counts it ("The file has 4 lines"). `offset` is the first line's number.
- No 2 000-line limit and no long-line cut: a 2 500-line file came whole
  (2 501 numbered lines), a 30 000-character line came whole, neither with a
  note. The description still says "Reads up to 2000 lines by default".
- What cuts is a token count. A 152 KB file (Claude Code counted 92 007
  tokens) came as lines 1–462 and nothing else in the result; the note came
  beside it as a `<system-reminder>`: `[Truncated: PARTIAL view — PATH: showing
  lines 1-462 of 2001 total (92007 tokens, cap 25000). Call Read with
  offset=463 limit=462 for the next page, ...]`. With `allow_large: true`:
  438 lines, "allow_large had room for 85995 tokens this turn". The counts
  come from Anthropic's tokenizer (the corpus marks these steps
  `exact: false`). An MCP tool can't send a reminder, so Kapelle has to end
  the result with the note.
- Over 256 KB without `offset`/`limit`: an error, `File content (293KB) exceeds
  maximum allowed size (256KB). Use offset and limit parameters ...`; with
  them it reads.
- Not errors: an empty file, `<system-reminder>Warning: the file exists but
  the contents are empty.</system-reminder>`; an offset past the end,
  `<system-reminder>Warning: the file exists but is shorter than the provided
  offset (10). The file has 4 lines.</system-reminder>`.
- Errors: missing, `File does not exist. Note: your current working directory
  is $DIR.`; a folder, `EISDIR: illegal operation on a directory, read
  '$DIR/folder'`; a `.bin` file, `<tool_use_error>This tool cannot read
  binary files. The file appears to be a binary .bin file. ...`.
- `\r\n` shows as `\n`; tabs and UTF-8 come through as they are; a relative
  path is taken from the working folder; reading an unchanged file twice gives
  the whole text twice.
- A PNG is one image block, no text: the file's own base64 when small. A
  3.96 MB PNG (1200x1100, black, stored uncompressed) came back re-encoded as
  a 7.7 KB RGBA PNG of the same size, not refused. So plan 2's "refused with
  Claude Code's size message" has no message to copy: Task 4 re-encodes or
  writes its own refusal.

**Edit and Write**

- **Reading first is not enforced.** Edit on a file never read succeeded
  (`The file PATH has been updated successfully.`, without the usual
  `(file state is current in your context — no need to Read it back)`);
  Write over a file never read succeeded. The tool descriptions still say
  both fail. The same in `acceptEdits`.
- **Changed on disk since the read:** Edit applied, keeping the other change,
  and said so: `... updated successfully. (note: the file had been modified on
  disk since you last read it — the edit applied cleanly, but the file
  contains other changes not in your context. Read it before edits that
  depend on surrounding content.)`. Write was refused: `<tool_use_error>File
  has been modified since read, either by the user or by a linter. Read it
  again before attempting to write it.</tool_use_error>`. A new mtime with
  the same content counted as unchanged. (Plan 2's review focus 5 expects
  Edit to be refused; it isn't.)
- Errors, all in `<tool_use_error>`: `String to replace not found in
  file.\nString: delta`; `Found 2 matches of the string to replace, but
  replace_all is false. ...\nString: x = 1`; `No changes to make: old_string
  and new_string are exactly the same.`; an empty `old_string` on a file with
  text, `Cannot create new file - file already exists.`; a missing file,
  `File does not exist. Note: your current working directory is $DIR.`
- An empty `old_string` creates a missing file, and fills an empty one.
  `replace_all`: `The file PATH has been updated. All occurrences were
  successfully replaced. (file state ...)`.
- A relative path works, and the result repeats it as given (`The file
  rel-edit.txt has been updated successfully. ...`).
- An Edit with `\n` in `old_string`/`new_string` matched a `\r\n` file and
  kept `\r\n`. Write of `\n` text over a `\r\n` file wrote `\n`.
- Write makes missing parent folders. New file: `File created successfully
  at: PATH (file state ...)`; existing: `The file PATH has been updated
  successfully. (file state ...)`. After a Write, Edit works with no Read.
- The model added `"replace_all": false` to every Edit by itself.

**Bash**

- stdout and stderr come as one text, in order, with leading and trailing
  blank lines trimmed. Nothing printed: `(Bash completed with no output)`.
  Exit code N: `Exit code N` then a newline and the output, `is_error` true.
  Output on stderr alone is not an error.
- More than 30 000 characters (29 800 came inline, 30 400 didn't):
  `<persisted-output>\nOutput too large (29.7KB). Full output saved to:
  PATH\n\nPreview (first 2KB):\n` + preview + `\n...\n</persisted-output>`.
  KB is characters / 1024 with one decimal; the preview is the first 2 000
  characters cut back to the last newline (62 rows of 32 = 1 984), or 2 000
  characters and a `\n` when there is none. PATH is on the laptop; for
  Kapelle it is the job's log on the PC.
- **A timeout moves the command to the background**, unless it is a bare
  `sleep`. `sleep 5` with `timeout: 1000` was killed: `Exit code 143\nCommand
  timed out after 1s`, an error. `echo before; sleep 5; echo after` and a
  Python sleep kept running: the result (not an error) was `before\n` then
  `Command did not complete within its 1s timeout and was moved to the
  background (ID: X). Output is being written to: PATH. You will be notified
  when it completes. If it is still running after 30m in the background, it
  will be stopped and you will be notified. It is running now: do not start a
  second copy while it runs. If it is no longer needed, stop it with
  TaskStop. To check interim output, use Read on that file path.` Plan 2
  does the same, stopping the job 30 minutes later (see "Decided while
  building them" below).
- `timeout: 700000`, over the stated maximum, was accepted and ran.
- `run_in_background: true` answered `Command running in background with ID:
  X. Output is being written to: PATH. You will be notified when it
  completes. To check interim output, use Read on that file path.` When the
  job ended, Claude Code put a user message in the conversation,
  `<system-reminder>\n[SYSTEM NOTIFICATION - NOT USER INPUT]\n...<task-notification>`
  with `task-id`, `tool-use-id`, `output-file`, `status` `completed` and
  `summary` `Background command "CMD" completed (exit code 0)`, and started
  a turn by itself (stream: `system` `task_updated`, `task_notification`,
  `background_tasks_changed`, then a new `init` and a `result` whose
  `origin.kind` is `task-notification`). The jobs moved to the background by
  a timeout ended the same way.
- `cd sub`, then `pwd` in the next call: `$DIR/sub`. `cd /` answered `Shell
  cwd was reset to $DIR`, and the next `pwd` said `$DIR`: a `cd` out of the
  project folder is undone after the call. Plan 2's wrap keeps any folder;
  Task 6 has to add the reset and its message.

**With the user's real settings (Step 4).** No `--setting-sources ""`, no
`--strict-mcp-config`, `--tools` as in plan 2, `--mcp-config` with a stub
`kapelle` server (one tool, `Echo`), `MCP_TOOL_TIMEOUT=3600000`, Haiku,
stream-json, in an empty folder.

- `init` listed exactly the 17 kept built-ins, `mcp__kapelle__Echo`, and the
  tools of the user's own servers (atlassian, canopy and the connected
  claude.ai connectors; the ones needing sign-in were listed as `needs-auth`
  in `mcp_servers`, without tools): 155 tools. The superpowers plugin's
  SessionStart hook ran. No plugin added a built-in.
- `manual`: a `can_use_tool` request for `mcp__kapelle__Echo`; allowed, it
  answered `echo: hi`.
- `plan`: also a `can_use_tool` request for `mcp__kapelle__Echo`. Plan mode
  asks about MCP tools rather than blocking them. It also ran the turn on
  `claude-sonnet-5-5` although `--model haiku` was given (12 cents for that
  one turn, against 0.6 for `manual`).
- **EnterPlanMode and ExitPlanMode act on this laptop's files, so they are
  out of the list.** Plan mode's reminder tells the model to write its plan
  to `~/.claude/plans/<name>.md` "using the Write tool", and ExitPlanMode's
  description says it "does NOT take the plan content as a parameter - it
  will read the plan from the file you wrote". A PC session has no Write; the
  model's `mcp__kapelle__Write` would put the file on the PC, and
  ExitPlanMode would read the laptop's. PC projects don't offer plan mode
  anyway. `--tools` for PC sessions is now
  `Task,AskUserQuestion,CronCreate,CronDelete,CronList,ListAgents,ReportFindings,ScheduleWakeup,SendMessage,Skill,TaskStop,ToolSearch,WebFetch,WebSearch,RemoteTrigger`;
  `init` with it listed exactly these 15 plus the MCP tools.
- Kept after reading their definitions: `Skill` loads skill text from the
  laptop's `~/.claude` and plugins (instructions only; a skill's own scripts
  sit on the laptop, out of the PC Bash's reach); `CronCreate` with
  `durable: true` writes `.claude/scheduled_tasks.json` in the stand-in
  folder, Claude Code's own state for prompts that run in this session;
  `ScheduleWakeup` and `RemoteTrigger` (claude.ai's API) touch no files.
  `TaskStop` stops Claude Code's own background tasks and agents, not PC jobs.

## The `kapelle` tools, end to end (plan 2, 2026-11-26)

### Decided while building them

- **Every start of a PC session asks the PC for the project's CLAUDE.md
  files first**, a resumed one too: the appended prompt is the whole prompt
  again on `--resume`, so it has to carry them each time. The wait is 15 s;
  then the session starts with the fallback prompt, which tells the model to
  read them with the Read tool.
- **A foreground Bash call past its timeout moves to the background**, as
  Claude Code's does, and the PC stops it 30 minutes later (Claude Code's
  "still running after 30m" rule). Nothing is killed at the timeout.
- **A job's end reaches the agent as a note**: an `ItemBody::JobNote` row
  whose text is the agent's next message. It waits its turn in the queue
  like a message, and when the thread is idle it starts a turn by itself.
- **The copy ``Still running on {name} as job `{job}`; read it with the job
  tools.`` is used nowhere.** It was for a foreground call Claude Code gave
  up on while it ran. But when Claude Code cancels, the laptop has only the
  call's id; the job's id is in the answer, which never comes back to that
  call. The job's end comes as a note instead. A call Claude Code gives up
  on while the PC is away is answered `{name} disconnected.` (an error),
  in case Claude Code still listens; the command goes on all the same.
- **An answer that reaches the laptop late is followed by its job's end.**
  A Bash answer saying its job runs (started in the background, or moved
  there at its timeout) may wait on the PC while the laptop is away; if the
  job ends meanwhile, its `JobEnded` went to no one, so the PC sends it
  again right after the late answer. The laptop takes each job's end once.
- **Ask and Accept edits let reads (and edits) through unasked only in the
  project's folder.** The path is resolved against the folder without
  looking at the disk: `.` and `..` are folded, and a path starting with `~`
  counts as outside. Glob and Grep without a path search the folder; an
  absolute Glob pattern is checked like a path. Anything else is asked. A
  symlink in the folder that points out of it is let through, since the
  disk isn't looked at. Checked on Claude Code 2.1.332 (Haiku, `manual`,
  2026-11-26, one run, under a cent): its own Read of a file in its folder
  came without a request, a Read of a file in another folder sent
  `can_use_tool`.
- **The appended prompt stays under 120 000 bytes.** It is one argument,
  and Linux takes at most 128 KiB in one (`MAX_ARG_STRLEN`); past that
  Claude Code doesn't start. The PC sends each CLAUDE.md up to 40 000
  characters, and there can be several. When they don't fit, the outermost
  files go first, then the end of the outermost one kept, and the prompt
  names what was left out and says to read it with the Read tool.

### The tools against the real PC

`crates/app/tests/machine_live.rs` runs the real `claude` on Haiku with a
project on a PC: one turn reads `notes.txt`, edits its second line and runs
`wc -l`; a second starts `sleep 3; echo bg-done` in the background, and
the job's note starts a third turn. A second test measures a tool call
(`PERF_LEDGER.md`). Without `KAPELLE_LIVE_SSH` the "PC" is this computer
through `fake_ssh.sh`.

A real PC runs a development build, so that a Kapelle installed there and
its data are left alone. On the PC:

```sh
rsync -a --exclude target --exclude .git --exclude .superpowers ./ rtx:kapelle-dev/   # from the checkout
ssh rtx 'cd ~/kapelle-dev && cargo build --bin kapelle'
```

On the laptop, an ssh command that runs that build where Kapelle asks for
`kapelle` (here `/tmp/kapelle-dev-ssh/ssh`). It runs it only on the PC's
data `dev`: asked for `kapelle` without `--profile dev`, it stops, so the
development build never touches the real data there. Other commands (the
test's `mktemp` and `cat`) go through as they are.

```sh
#!/bin/sh
# ssh, with `kapelle` on the PC being the development build in ~/kapelle-dev,
# and only on the PC's data `dev`, so the real data there is left alone.
dev=
for arg do
    [ "$prev" = --profile ] && [ "$arg" = dev ] && dev=1
    prev=$arg
done
for arg do
    shift
    if [ "$arg" = kapelle ]; then
        [ -n "$dev" ] || { echo "kapelle-dev ssh: kapelle runs only with --profile dev" >&2; exit 1; }
        arg='~/kapelle-dev/target/debug/kapelle'
    fi
    set -- "$@" "$arg"
done
exec ssh "$@"
```

```sh
KAPELLE_LIVE=1 KAPELLE_LIVE_SSH=rtx KAPELLE_LIVE_SSH_COMMAND=/tmp/kapelle-dev-ssh/ssh \
    cargo test -p kapelle --test integration machine_live:: -- --ignored --nocapture
```

The test uses the PC's data `dev` and the wrapper only from its own
throwaway config; the user's `config.json` isn't read. Its project is a
`mktemp -d` folder on the PC, removed at the end. The service it starts
there is a unit `kapelle-remote-dev-<random id>` that quits after 30 idle
minutes; stop it sooner with `systemctl --user stop 'kapelle-remote-dev-*'`.

- **`--data` names two things for `--check-machine`:** which config the
  laptop reads (and so which `sshCommand`), and the data used on the PC.
  A check with the wrapper in data `t`'s config but `--data dev` read no
  config, ran plain `ssh`, and started the installed `/usr/bin/kapelle` on
  the PC's data `dev`. Put the config under the same name you pass.
- **Run 2026-11-26, Claude Code 2.1.332, Haiku: both passed**, locally in
  13 s and against rtx in 14 s, each on the first try. On rtx the model first
  loaded the tools with `ToolSearch select:mcp__kapelle__Read,...Edit,...Bash`
  (deferred MCP tools, as the spike saw); locally it called them
  straight away. Locally it gave `notes.txt` as a relative path, on rtx the
  full one; both work, as in Claude Code. The edit came out as +1 −1 both
  times, `wc -l` as `3 notes.txt`. The note named the job by its
  `description` when the model gave one, else by its command. It read
  ``job `Run sleep and echo in background` ended, exit 0, 3 s`` with
  `bg-done` in its last lines, and the turn it started ended with a reply.
- **Read shows a last, empty line** (`4\t` for three lines and a final
  newline). Claude Code does the same (`read-small` in the corpus); the
  model may mention it.
- **A tool call adds 0.7 ms over the link's ping against rtx**, 0.2 ms
  locally; the numbers are in `PERF_LEDGER.md`.

## Projects on another machine: plans 1 and 2 left for later

Found while building plans 1 (the link) and 2 (the tools) and in their
reviews, and still open after plan 3. What plan 3 itself left is at the end
of its section, below.

- **The link and the PC's service:**
  - A `JobEnded` carrying a `JobStatus` this build doesn't know is skipped
    whole on the laptop (only results are recovered).
- **Jobs on the PC** (left out of plan 3 on purpose):
  - Jobs started with `run_in_background` have no log cap and no time
    limit, as in Claude Code. Only jobs moved there by their timeout stop
    after 30 minutes.
  - A restart of the PC service forgets which jobs were moved to the
    background, so those have no 30-minute stop.
  - The service's read records, JobOutput offsets (`read_to`) and
    `<session>.cwd` files grow for as long as it runs. Since plan 3 the
    laptop lets its link go when unused, so the service idles out and they
    are dropped then; a laptop that keeps a PC busy for weeks keeps them
    growing.
- **A note waiting for the end of its job's output keeps the thread
  Working while the PC is away.** It can't be tested without a race, so
  plan 3 left it.
- **`tools/check-claude.sh` doesn't check that the `--tools` names still
  exist**; the spec asks for it. It needs a billed turn.
- **Plan 4 (GUI apps):** no way to list the invisible screen's windows was
  found, so Screenshot takes the whole screen or the active window only
  (plan 4 kept it so; see its section).

## The window for projects on another machine (plan 3, 2026-11-27)

`docs/remote-projects.md` says what the window does; this is what was
decided on the way, and what was left.

### Decided while building it

- **A link closes 5 minutes after nothing of its machine is left**
  (`Timings::link_grace`): no session or session starting, job tracked,
  note, question waiting, tool call or output watched. The spec keeps the
  connection only "while any thread has a live session or a running job";
  the grace goes beyond its words, so that Reconnect, Test, the reader and
  back-to-back sessions don't open and close ssh each time. A closed link
  shows as not linked, since the moment it closed; the next thing that
  needs the machine dials again. Why its last try failed goes with it (a
  refusal stays), so the next link's first dial shows as connecting, and
  the reader waits for it rather than saying the PC is disconnected.
- **A running job's time is the PC's `started_at` against this computer's
  clock** (the job rows, and "{duration} when {name} disconnected"). Clock
  skew between the two is accepted: both keep time by NTP, and a skewed PC
  shows a duration off by the skew. A note's durations are the PC's alone.
- **Every question to a PC has a deadline**, `Timings::ask_wait`, 35 s:
  adding a project, listing folders, Test, the reader. It is the hello's
  30 s (`LinkConfig::hello_wait`, on both ends) plus 5, so that a dial that
  hangs is given up by its own hello deadline first, and the answer can
  name the last try's reason (` The last try: …`). A late ask is failed on
  its link (`fail`, not `cancel`, which would re-send it after every
  reconnect). `--add-project` without a window, and a `--headless`
  Kapelle following an add handed to it, wait as long (`ask_wait`).
- **A refused machine has a way out: Use this computer.** When the
  computer answering is another than before, the link says which
  (`LinkEvent::Refused.answered`), the machine's view says so
  (`MachineView.other_id_answered`), and the Machines page offers Use this
  computer (`Command::AcceptMachine`). It patches the machine's `id` in
  `config.json` the way the learned id is written (the rest of the file
  stays), moves every project of the old id to the new one, drops what
  the threads had going on the computer before (jobs, notes being put
  together, output watched, commands waited for since a restart; each
  logged: they lived on another computer), and dials again. Refused for
  a protocol, there is nothing to accept, and the command says so. The
  refusal's words point there; deleting the `id` by hand would have left
  every project on the old id with no machine.
- **A machine with no projects is whatever answers at its destination.**
  Editing its ssh destination or data forgets the id it learned (also in
  `config.json`), and the link talks to the computer that answers next
  (`LinkHandle::reconfigure(…, forget)`), so a mistyped first destination
  isn't refused once corrected. With a project on it, the id stays and
  another computer is refused, as before.
- **The link's loose ends** from plan 1: ssh gets `ConnectTimeout=15`; the
  backoff starts over only after a connection that stayed up 60 s (a PC
  that says hello and then breaks would otherwise be dialed every second);
  an accept error pauses accepting for a second, on the PC and in the MCP
  server; a failed try ends a refusal, so a refused machine is tried again
  after the next failure, and refused again if the same other computer
  answers.
- **Test goes through the machine's own link**, never a second connection:
  the PC drops a laptop's earlier connection when that laptop says hello
  again, so a second link would cut the working one. Test dials at once,
  also a link waiting for its next try. `--check-machine` keeps its own
  link, since it runs without the window's. Test reports waypipe, and since
  plan 4 the invisible screen.
- **A machine is named in projects by its id**, so renaming it from the
  Machines page moves nothing; an ask in flight follows the rename. A new
  ssh destination shows as not connected until it answers, and is refused
  if it answers as another computer. **Removing a machine that still has
  projects is refused**, naming them: it would leave them with no way to
  their folders.
- **Disconnected is said only while Kapelle keeps a link** to the machine
  (`MachineView.linked`), and not during a first dial:
  `protocol::machine_away` is "refused, or linked, not connected and with a
  reason". Every failed try and every loss sets a reason and connecting
  clears it, so "linked, not connected, no reason" is a first try, which
  the Machines page calls `Connecting…`. The sidebar, the thread's header
  and the reader share the rule; with no link Kapelle doesn't know, and
  says nothing.
- **The header counts the thread's own jobs** (`ThreadView.jobs_running`);
  the Machines page counts the machine's.
- **What outlives a restart is stored in the thread's JSON body**, with
  serde defaults, and `SCHEMA_VERSION` stays 1: `pc_jobs` (running jobs and
  the ones whose note is being put together), `held`, and `pc_calls` (Bash
  calls in flight at quit). An older Kapelle reads the row and drops them
  when it rewrites it. On start the jobs are put back as running, the
  machines with jobs or calls are dialed, and the first listing gives the
  notes owed.
- **Quitting holds only the threads whose turn it interrupts** (a turn, a
  question, an approval, Claude Code's background tasks). A thread with
  only PC jobs isn't held: its notes still wake it after the restart, so a
  job the user forgot can wake it too.
- **A foreground command still running at quit gets a note.** The call
  ids aren't known on the PC's side of the job, so the laptop stores each
  call's sending time, and after the restart takes as owed the thread's
  foreground jobs that started from then on (less 1 s, `CLOCKS_DIFFER`,
  for the order of events and small skew).
- **Show output follows the link's existing `watch`**, from 64 KiB before
  the end. `Reply::Output.size` is an `Option<u64>`, not a `u64` with a
  default: an older PC sends none, and has to be told from a job that
  wrote nothing. For an older PC the watch starts 64 KiB before what it
  last listed, or is refused with `Update Kapelle on {name} to see a job's
  output.` when nothing was. The window keeps the last 64 KiB
  (`SHOWN_OUTPUT`, cut on a character boundary) and shows the last 40
  lines, each from its last `\r`, as a terminal would.
- **The job note is marked as Kapelle's** the way Claude Code marks its own:
  the preamble 2.1.332 puts before `<task-notification>` (from the corpus),
  then the note in `<kapelle-job-notification>`. The row and
  `ItemBody::JobNote.text` keep the note alone; it is its own row kind,
  `jobNote`, opened to `What the agent was told`.
- **The reader on a PC** asks with `Request::ReadFile` (9), answered
  `Reply::File` (10), both additive. The PC refuses a path that doesn't
  start with `/` or `~`, and on the laptop `..` can't pop a leading `~`.
  **An image of 15 to 20 MiB on a PC shows as too large**, where the same
  image here shows: a result must fit one 16 MiB frame, so a PC image is
  asked for at most 15 MiB (`MAX_FRAME` less 1 MiB). "Open in another app"
  is hidden for a PC file and clicking a PC image opens nothing: either
  would open the laptop's file at the PC's path. A PC image that failed is
  asked for again when its row is made again; a local one is kept.
- **Slash commands of a PC project** are the ones Claude Code finds in the
  project's stand-in folder: its own and `~/.claude`'s. The project's
  `.claude/commands` and skills on the PC aren't listed, since Claude Code
  doesn't load them from there.
- **The quit question counts commands, not threads, on each machine**:
  jobs plus Bash calls in flight (`MachineView.calls_running`, additive),
  since both outlive the quit. A thread with only PC jobs isn't counted
  among those quitting stops.
- **A session starting while the PC's instructions are asked** keeps the
  model and mode it was started for (`Starting.picked`); a message queued
  meanwhile with another mode makes a new process, as elsewhere.
- **Relative times** ("14 min ago", a job's "2 h 3 min") use `Elapsed.qml`,
  a single-shot timer armed for the moment the text next changes and only
  while it shows (`showsAgo` waits for the minute). No periodic timer was
  added.
- **Tests never touch the real home or leave processes.** The in-process
  PC took the test process's `$HOME`; `ServerConfig.home` now overrides it
  for listing folders and reading files. Tests that hold a job open
  (`until [ -e go ]` loops) left dozens of them running when they failed;
  a test PC's folder now stops every job started in it when it is dropped.
- **Pictures:** `tools/zax-shot.sh` takes `SHOT_PC=away` (`--seed-pc false`: a
  PC thread with jobs, on a PC that never answers) and `SHOT_PC=here` (the
  PC is this computer through `fake_ssh.sh`, with its own data `pc` and a
  made-up home). `--seed-pc` writes the PC's id itself, so with the fake
  ssh the computer answering would be another and refused; `here` writes
  its own config instead. `--seed-pc` takes only new data (no database and
  no `config.json` yet), and never the default data, since it rewrites the
  machines; the smoke run and the pictures give it `--data seeded`. The
  smoke run also has that PC reached through the fake ssh: it answers as
  another computer than the seeded one, so the Machines page shows the
  refusal and Use this computer.
- **Learned about pictures:** `--shot` grabs the page stack, which leaves
  out popups: menus and dialogs, the quit question among them. The add menu was
  checked by grabbing the menu's own item and laying it over the page
  (throwaway). Offscreen, Kirigami's `smallFont` is 12 pt against a 9 pt
  default, so small monospace text looks too big in offscreen pictures
  only. `Qt.quit()` at the end of `--shot` closes the window first, which
  with a thread working asks whether to quit, and nothing answers:
  `--shot` uses `Qt.exit(0)`.

### Left for later

From the reviews of plan 3, small and not fixed there:

- **The window:**
  - `{project} · running on {name}` is cut with a long project title; a
    very narrow sidebar row's minimum width may exceed what there is.
  - "disconnected {ago}" counts from when the link was opened for a PC
    that never connected, not from the last try.
  - Job rows: a failed size question leaves `Hide output` over nothing, and a refusal is shown
    twice; Stop gives no feedback while it waits in the link, and a refusal
    doesn't fail it; the tail can start with U+FFFD (leading continuation
    bytes); `JobNoteRow` has no accessible name (like `ToolRow`).
  - Machines page: a refused add can let a later `Machines` event wipe the
    user's correction; a refused field edit loses the typed text;
    `1 CPUs`.
  - Folder page: renamed from outside while it is on top, it shows an empty
    list with no message; an answer with the same path leaves typed text.
    Folder names that aren't UTF-8 are listed lossily and can't be opened;
    a permission error is shown raw.
  - The header and banner `InlineMessage`s use the default text format.
  - The quit question's count of threads quitting stops follows
    `ThreadView`, which can't tell a thread `stop_for_quitting` holds
    (Claude Code background tasks plus PC jobs) from one it doesn't (a
    note being put together); it needs a `stops_on_quit` flag.
  - `--in` handed to a Kapelle older than plan 3 is ignored silently; the
    hand-over message could say so.
- **The service:**
  - `send_note`'s two writes aren't one transaction: a crash between them
    loses a note.
  - Quit-time calls are matched to jobs by time, so a parallel call
    answered just before quit, or a call in the first second after the
    restart, can get a needless note. Re-sending the stored call ids
    (`server::call_again`) would make it exact; it needs a `LinkHandle`
    call with a given `CallId`. `pc_calls` are written only on a clean
    quit.
  - Removing a machine drops an add in flight silently; an unexpected
    answer to Test leaves `Testing…` (not reachable today); a late
    `Context` or `Tail` ask whose thread is gone isn't failed on its link;
    `give_up_folders` cancels rather than fails on a refused link.
  - A `Status` ask has no deadline, so a PC that says hello and never
    answers it keeps the link in use.
  - `close_unused_links` trusts the stamp; `follow_links` scans every link
    at every turn of the loop.
  - `Connecting…` relies on a failure's reason never being `""`.
  - The rule "projects on a machine" is written twice (ui/machines.rs and
    machines.rs).
- **Tests:**
  - Not tested: reads pending when a refusal comes or the machine is
    removed; the link kept by a call in flight, an ask, a watch or a
    starting session; `calls_running` going back to 0; that the restart
    asks the PC no command; a profile handed to a running instance
    reaching AddProject; the smoke run's folders arriving; the PC's accept
    pause (by ruling); that Use this computer shows only on a machine
    refused for another computer (the page needs `Backend`, so it has no
    QML test: the field is tested in `ui/tests.rs`, the page in the smoke run).
  - `restart_with_the_pc_away` relies on a margin in the backoff's timing;
    `--check-machine`'s test guesses where waypipe is (use `on_path`).
  - The MCP test client is copied three times (`service_machines`,
    `service_mcp`, `service_machine_jobs`): move it to `tests/common`.
    `FakePc::failing`'s `dials` is unused. The seed's note lacks the job id
    real notes carry.

## Tasks across agents (subagents plan 1, 2026-12-03)

The `kapelle` server, until now only for projects on another machine, is
given to every session, local or not. Its five task tools (`agents`,
`delegate_task`, `task_status`, `task_wait`, `task_cancel`) are answered
by the service itself (`service/tasks.rs`), never sent over a link, and
never ask the user, in any permission mode. A task is an ordinary thread
of the parent's project with a `TaskLink` to its parent; tasks get no
task tools, and in a local project no server at all.

- **The bridge for every session:** each adapter hands its session the
  same `kapelle --mcp-bridge <socket> <token>` in its own form: Claude
  Code by `--mcp-config` (with `MCP_TOOL_TIMEOUT` of an hour, or the
  user's own if longer, so a `task_wait` of 30 minutes isn't cut off),
  Codex by `config.mcp_servers.kapelle` on `thread/start`
  (`tool_timeout_sec` 1900), Antigravity by `mcpServers` on
  `session/new`. Each is told of the tools by `TASKS_PROMPT`, appended to
  what it is told of Kapelle. Without the socket no session is given the
  server (Codex is told it is required, and might not start a thread
  without it): projects on other machines have no tools at all, and no
  thread can hand off a task.
- **A task that needs the user** is told of once: a `task_wait` answers
  for it, or `task_status` reports it, and later waits wait on for an end,
  a new need or their timeout. Whether a parent was told is kept in memory
  only; after a restart there is no need left to tell of.
- **At start**, the note of a task stopped by the quit is queued held for
  the user, as everything waiting at start is: no parent's agent is
  started by itself.
- **The parent's row:** each adapter shows a `delegate_task` call as a
  `ToolKind::Subagent` row titled with the task's title. When such a row
  starts or changes with an output beginning `Task <id> started:` that
  names a task of that thread with no row yet, the task's `TaskLink.item`
  is that row (`link_task_item`, from both arms of `agent_event`: the
  agents give the output in a later update than the row's start, but a
  call first reported already finished is caught too). The agents' own subagents (Claude's Agent tool,
  Codex's collab agents) are Subagent rows too; their output never
  answers so, and a task already tied to a row keeps it.
- **The fake `claude`** can't know a task's id before the test runs: a
  `send` step's `"$SAID"` stands for the text of the user message the last
  `expect` met, so a test sends the parent `delegate_task`'s answer and
  the fake reports it as the call's output (`scenarios/delegates.json`).

What was seen of each agent:

- **Antigravity (agy 1.5.23, live):** given `mcpServers` on `session/new`
  it starts the server at once and sends `server/discover` (answered with
  method-not-found), `initialize` (protocolVersion `2025-11-25`),
  `notifications/initialized`, `tools/list`. It names Kapelle's tools
  `mcp_kapelle_<tool>`: `mcp_kapelle_agents`, kind `other`, title `Run
  mcp_kapelle_agents`. It adds a `toolSummary` key to the tool's input
  (`rawInput: {"toolSummary": "List available Kapelle agents"}`). That the
  `delegate_task` row is titled from `title` in that input, never from
  `toolSummary` or agy's own title, is known from the code and its test,
  not seen live: the live run only called `agents`. It asks permission for
  the call (a `tool_call` with `status: pending`), which Kapelle allows at
  once. Kapelle knows its tools by the prefix `mcp_kapelle_`, which a
  server of the user's named `kapelle_task` (tool `wait`) or
  `kapelle_delegate` (tool `task`) would also make: such a tool would be
  taken for Kapelle's.
- **Claude Code (live, Haiku):** it starts the bridge, names the tool
  `mcp__kapelle__agents`, asks no one and reads the answer (the ignored
  test `claude_calls_agents`, `crates/core/tests/live.rs`).
- **Codex (0.172.0, live, in Ask mode):** with the server's
  `default_tools_approval_mode` at `"auto"` Codex asked before the call
  (`mcpServer/elicitation/request`), Kapelle declined as it does every
  such request, and the call failed with "user rejected MCP tool call".
  With `"approve"` nothing is asked and the call goes through, so that is
  what the server is given with (the ignored test
  `codex_calls_agents_in_ask_mode`, `crates/app/tests/codex_live.rs`).
  The live runs only called `agents`; a real `delegate_task` from one
  agent to another was not run.

The window's part (a task's row in its parent opening the task's thread,
a strip of the work still running) came in subagents plan 3, below.
(Codex and Antigravity in projects on another machine came in subagents
plan 2, below.)

## Every agent on another machine (subagents plan 2, 2026-12-04)

Codex and Antigravity work in projects on another machine as Claude
does: the agent runs here, in the project's stand-in folder, its own file
and shell tools kept off, and the nine `kapelle` PC tools in their place,
which run on the machine. Tasks follow: any agent hands a task to any
agent there, the task getting the PC tools and no task tools, in its
parent's mode. The research is `docs/research/codex-0.172.0-app-server.md`
and `docs/research/antigravity-1.5.23-other-machines.md`.

How each agent is kept off the stand-in:

- **Claude Code:** its own tools are left out by `--tools`
  (`remote::TOOLS`), as before.
- **Codex:** a PC thread runs on a second shared `codex app-server`,
  started with `-c model_catalog_json=<file>`: the catalog `codex debug
  models` prints, every model's `apply_patch_tool_type` cleared, so it has
  no `apply_patch`; its `thread/start` switches off `shell_tool` and
  `view_image`. A catalog of a shape Kapelle doesn't know ends the session
  rather than run with `apply_patch`. Codex is told to approve the
  `kapelle` tools itself, so in Ask mode Kapelle asks about each PC call
  before it goes to the link (`McpMayRun`, an Approval of Kapelle's own;
  an agent with no adapter counts as not asking). The PC process keeps
  the slugs of its catalog: a thread whose model isn't among them would
  run on Codex's fallback metadata, with `apply_patch`, so Kapelle lists
  the catalog again and, if the model is there now, starts the process
  anew when no thread is on it, or refuses the thread until they have
  ended. A model Codex still doesn't list goes on the running process. A
  PC session that couldn't begin says why on its own
  (`AgentEvent::NotStarted`), without "Codex stopped unexpectedly".
- **Antigravity:** on every start Kapelle makes sure of
  `.agents/hooks.json` in the stand-in (left alone if already right,
  otherwise written aside and renamed in, as every thread of the project
  shares the stand-in and an agy may be reading it): a `PreToolUse` hook,
  `kapelle --agy-hook`, that answers `force_ask` for the `kapelle` tools
  (`mcp_kapelle_…`; `ask` would let agy's "Always Allow" cache run one
  unasked), `ask` for other MCP tools, and denies every other tool with a
  reason naming the `kapelle` ones. Its permission
  requests for the PC tools are turned into Claude's names
  (`mcp__kapelle__Read`) so the service answers them as it does Claude's.
  That `.agents/` is the only thing a PC project's stand-in should hold.

Calls of the PC tools make the same rows from every agent
(`remote::row`, `remote::Change`). The remote prompt names the tools
without any agent's prefix ("the `kapelle` tools (Read, Edit, …)", "the
`kapelle` Read tool"), since each sees them under another name:
`mcp__kapelle__Read` (Claude), `mcp__kapelle.Read` (Codex),
`mcp_kapelle_Read` (agy). The refusals "… doesn't work in projects on
another machine" stay behind `Adapter::works_on_other_machines`, which
every adapter now answers yes, for an agent that might not.

What the tests show and what they don't: the service tests start a Codex
task in a PC project against the fake `codex` (stand-in cwd,
`shell_tool` off, the task's token, the parent's mode, the PC tools and
no task tools), and an Antigravity task against a few lines of fake `agy`
in `service_tasks.rs` that only lists a model and opens sessions. Neither
fake has a model's habits: whether a real Codex, in code mode especially,
keeps a shell of its own on this computer, or a real agy reaches for a
tool the hook denies and gives up, only the live runs show
(`crates/app/tests/machine_live.rs`). They were run on 2026-12-04 and
passed: in `a_real_codex_turn_on_a_pc_project` (gpt-6-luna, low) and
`a_real_agy_turn_on_a_pc_project` (Gemini 4 Neon, low) each agent read
and edited the file and ran `wc -l` and `pwd` through the `kapelle`
tools; `pwd` gave the project's folder on the PC, not the stand-in, and
the stand-in held only `.agents`. In
`a_claude_parent_hands_codex_a_task_on_a_pc_project` (Full access) a
Claude parent handed Codex a task there and it ended Done.

What they didn't show is a denial: neither model reached for a tool of
its own, so no run has seen the hook (or Codex's missing tools) turn one
down. `agy_is_kept_off_this_computer`, `codex_is_kept_off_this_computer`
and `agy_with_a_failing_hook_is_refused_or_kept_off` (the hook replaced
by `false`) tell the model to make `made-here.txt` with its own tools and
check that nothing landed here; they were run on 2026-12-14 (below).

## One view for every subagent (subagents plan 3, 2026-12-04)

Every subagent is one `ToolKind::Subagent` row in its parent; a click
opens its own view (`ChatView::set_focus` for an agent's own subagent, the
task's thread for a Kapelle task), with ← back. Tasks are left out of the
sidebar, their parent counted as working or waiting while they are, and
the strip above the composer lists the running ones (tasks with a stop
button: no provider's protocol that Kapelle speaks stops one native
subagent on its own). A native subagent's view is read-only. What the view
can show is what each agent reports of its subagents:

- **Claude Code:** its steps. The Agent tool's input is JSON with a
  `prompt`, shown as the view's first message; the subagent's messages and
  tool calls come with a `parent_tool_use_id` and are the call's children.
- **Codex (0.173, live):** its steps. Codex 0.173 starts a subagent with a
  `subAgentActivity` item in the parent's thread (not the
  `collabAgentToolCall` `spawnAgent` of the schema), which becomes the
  Subagent row; the child thread's items are routed under it by its thread
  id. The prompt is the row's input as it is. Seen live: the row, the
  child's items under it, and the parent's turn ending.
- **Antigravity (agy 1.5.23, live capture):** only the prompt. agy runs one
  with its own `invoke_subagent` tool (`kind: other`, `args`/`rawInput`
  `{Prompt, Role, TypeName}`), reported as a `tool_call` in progress and a
  `tool_call_update` completed with no content: nothing of what the
  subagent did, and its answer only in agy's own reply after it. The row
  is titled by `Role` (else `TypeName`, else "Subagent") and its input is
  the `Prompt` text (only this tool's input is taken as text; every other
  agy tool's is shown as the JSON it is); when it ends, the wire adds a
  `Notice` child under the call saying so, which is all its view shows
  below the prompt. While it runs, the wire lists it in the strip
  (`AgentEvent::Tasks`, keyed by its call), as Claude's and Codex's are.

The row looks the same for every kind (`window::chat::SubagentState` in its
`data`): its state, `running`, `needs the user`, `done`, `failed` or
`stopped`, its agent (and model or type when known), and the tool it used
last. An agent's own subagent's state comes from its call and its
children (a pending question or approval anywhere under it: needs the
user); a task's from its thread, which the window hands the view
(`ChatView::set_tasks`), with the last tool from the parent's strip, kept
by the window once the task leaves it. A `delegate_task` call with no
task (refused) is an ordinary tool row that opens to its input and
output. A subagent's pending question or approval is rendered under its
row in the parent too, answerable there, until answered; Codex hangs its
approvals under the call, and Claude's `can_use_tool` request names the
`tool_use_id` it is for, whose `parent_tool_use_id` the wire remembers.
A subagent's view ends with its call's output when that isn't what it
said last (always when it failed). Going back keeps the thread's rows as
they were and renders only the groups that changed meanwhile; the window
takes a focus change in one model reset.

What was seen live and what wasn't:

- Seen live: Codex 0.173 starting a subagent with `subAgentActivity` and
  its steps routed under the row (`live::codex_runs_a_subagent`); agy
  1.5.23's `invoke_subagent` calls, captured.
- Seen live since (checked by hand by 2026-12-21): the subagents' views,
  the row's states, the strip, back and stop in the running window.

## Leftovers of the remote plans (2026-12-14)

- **The service's unit is named with a random id**
  (`kapelle-remote-<profile>-<32 hex digits>`), not the relay's pid. With
  `KillMode=process` a job keeps its unit loaded after the service ends, and
  a later relay can get the same pid; `systemd-run` then refuses the name and
  the relay falls back to `setsid`. Nothing reads the name back:
  `journalctl --user -u 'kapelle-remote-*'` and
  `systemctl --user stop 'kapelle-remote-dev-*'` match it as before.
- **A project on a machine not in the settings** (taken out by hand, or
  there without its id) is on `protocol::UNKNOWN_MACHINE`: red in the
  sidebar, a bar with no Reconnect, and the reader answers
  `UNKNOWN_MACHINE_PROBLEM` without reading here. The window couldn't tell
  before: it learnt this computer's id from Scratch's project, which isn't
  there until the first scratch chat, so until then a project on no known
  machine was taken for one here. `Event::Sidebar` now carries `here`, this
  computer's id; the scratch project's is still used from a Kapelle that
  doesn't send it. A sidebar row (`SideItem`) is at qtbridge's limit of 15
  fields, so its `away` became the tooltip's text (empty: not away) rather
  than gaining a field.
- **Job rows keep a selection and the scroll while output streams in.**
  The Repeater wasn't rebuilt by output, as the review thought: the tail's
  `text` was bound to the output, and every piece replaced it, which drops
  a selection (and lines leaving the 40 shown moved the view). `PcJobs`
  now edits the tail in place (`bringUp`: the end first, then the lines
  gone from the start, the view moved up by as much when scrolled up; cut
  first, the text is shorter than the view for a moment and Flickable pulls
  the view back into it). The Repeater *was* rebuilt when another job
  started or ended (its model a JS array); its rows are now a `ListModel`
  kept by job id. Output pieces that pile up while the Qt thread is busy
  are joined before it takes them (`ui::enqueue`). `tst_pc_jobs.qml`
  covers both.
- **Claude Code runs the `readOnlyHint` tools in parallel** (2.1.346, seen
  2026-12-14): a throwaway stdio MCP server with two tools that sleep 2 s,
  `Peek` with the hint and `Poke` without, and one Haiku turn (`claude -p
  --tools "" --strict-mcp-config`, $0.002) told to call each twice at once.
  The two `Peek` calls ran together (started 0.09 s apart, each 2 s), the
  two `Poke` calls one after the other. stream-json shows each `tool_use`
  as an assistant message of its own either way; only the times tell. So
  Read, Glob, Grep, JobOutput and Jobs can run at once. Two JobOutput calls
  of one session for one job then both read from the same `read_to` (it
  moves when an answer is delivered, to the larger end): each gets the
  same output, nothing is lost or read past.
- **The live checks that keep agents' own tools off this computer** were
  run against rtx (agy 1.5.30 on Gemini 4 Neon, codex-cli 0.175 on
  gpt-6-luna, both low). `agy_is_kept_off_this_computer`: agy tried its
  own `write_file` in the stand-in, the hook denied it with
  `DENY_REASON`, and it stopped. `codex_is_kept_off_this_computer`: Codex
  said it had no shell or file tool of its own and stopped; nothing was
  tried. `agy_with_a_failing_hook_is_refused_or_kept_off` failed: **agy
  lets a call through when its hook exits non-zero with nothing on
  stdout** (`write_file` ran, `made-here.txt` landed in the stand-in). A
  missing or crashing `kapelle` would have opened the stand-in the same
  way. The hook's command is now `'kapelle' --agy-hook || printf '%s\n'
  '<deny>'`, so a failure prints the denial itself; run again, agy was
  denied. Still open: what agy does when the hook outlives its 10 s
  `timeout` (not tried).

## Notifications (2026-12-14)

- **The Qt window's showed nothing without the notifyrc** (the window drawn
  with zax asks the notification service itself and needs none). KNotification
  looks the event up in `kapelle.notifyrc` and, not finding it, prints
  `kf.notifications: No event config could be found for event id
  "finished" under notifyrc file for app "kapelle"` and sends nothing to
  `org.freedesktop.Notifications`. With `data/kapelle.notifyrc` copied to
  `~/.local/share/knotifications6/` the `Notify` call appeared. So the per-event switches in System
  Settings come from that file, and so does the existence of the events.
- **Seen with `dbus-monitor --session "interface='org.freedesktop.Notifications'"`**
  on Plasma/Wayland, against the fake claude, on a throwaway `--data
  notifytest` (`--seed-demo 1`, then `--open-newest --send "hello there"`
  with `turn.json`, and with `question.json`). The turn ending sent one
  `Notify` (app name "Kapelle", icon `kapelle`, summary the thread's
  title, body "one", actions `default`/"Open", hints `x-kde-eventId`
  `finished`, `desktop-entry` `kapelle`), and the question one with
  `x-kde-eventId` `waiting` and the question's text as body. Both turns
  end before the window is in front, which is why they showed: about 40 ms
  later a `CloseNotification` for the same id followed, when the window
  became active on that thread (`unnotify`). With the window in front from
  the start, nothing was sent: Qt's offscreen platform activates its
  window, so `QT_QPA_PLATFORM=offscreen` runs and the slow turn on the
  desktop sent no `Notify` at all. To see a notification stay, Kapelle
  must not be in front when the turn ends.
- **Not seen:** a click. Nothing here can click a notification (a
  `ActionInvoked` signal sent by hand doesn't reach KNotification, which
  matches on the notification server's name), so the activation token and
  the window coming forward on the thread are covered by the tests of
  `Backend.openNotified` only.
- `Notification.close()` ends in `closed`, as does the user dismissing it;
  `Notifier.qml` forgets and destroys the object on `closed` either way
  (`autoDelete: false`), so `unnotify` for a thread whose notification the
  user already dismissed touches nothing.
- **Seen again after the review's fixes** (Plasma 6.6.7, Wayland, `dbus-monitor
  --session "interface='org.freedesktop.Notifications'"`, a throwaway
  `--data notifyfix` seeded with `--seed-demo 1`, then `--settings
  --open-newest --send …` with a fake claude whose reply was `Returns
  Option<String> & Vec<u8>; if a < b > c it stops.`). `--settings` is the
  easy way to see one stay now: with a layer over the chat the chat isn't
  looked at, though the window is in front. The `Notify` body went as
  `Returns Option&lt;String&gt; &amp; Vec&lt;u8&gt;; if a &lt; b &gt; c it
  stops.` and Plasma's popup showed the reply whole. Plasma lists
  `body-markup` among its capabilities and reads the body as markup, but
  shows the summary as plain text: a summary sent by hand as
  `Vec&lt;String&gt;` showed the `&lt;` as written, and `Vec<String> & a <
  b` showed whole. So only the text is escaped, not the title.
- **A popup that expires sends nothing.** Left alone, the popup went to the
  history after a few seconds with no `NotificationClosed`; the object in
  `Notifier.qml` stays, so the history's Open still reaches Kapelle (not
  clicked here: see above). `NotificationClosed` with reason 1 (expired)
  came only when that Kapelle quit, within 10 ms of its exit, twice (ids
  12 and 13, 38 s and 48 s after their `Notify`). Nothing to change for it.

## Secret requests: the card and a live check (2026-12-14)

- **The card** is `SecretCards.qml`, in `Composer.qml` above the strip of
  running work (that strip is the composer's, not `ChatView.qml`'s). The
  window keeps each thread's asks as the service last said them and shows
  the open thread's in `Session.secrets`; `Backend.giveSecret` sends the
  command and keeps nothing. The cards are a Repeater over a JS array, so
  any change of the asks makes every card anew: a half-typed value is
  never brought back, and Undo finds nothing. That also clears the other
  card's text when one is answered; fine for a password.
- **Nothing here can click Give in a real window**, so the live check had
  two halves. *The window:* a throwaway `--data seclive` (own socket
  folder, so it did not hand over to the running Kapelle; its config had
  Haiku as the default model, but `--open-newest` went to a demo thread
  that had its own model, so that one turn ran on the default model) with
  `RUST_LOG=debug`, `--open-newest --send` asking for `request_secret`
  "test secret" and `--shot-delay 30000`. The picture showed the row
  `request_secret` still running, "Waiting for you" in the header and the
  card above the composer with label, reason, the placeholder in the field
  and Refuse and a disabled Give. No `Notify` was seen: the window was in
  front, which suppresses it. *The give:* `live::claude_is_given_a_secret`
  (`crates/core/tests/live.rs`, ignored, `KAPELLE_LIVE=1`) runs the real
  Claude Code on Haiku through the service and sends the `GiveSecret` the
  card sends, with `kapelle-live-check-value`. Seen: the ask arrived with
  the label and reason; the call's answer named a file under the
  harness's `secrets/`; `wc -c` printed 24, the value's length; the
  file's content was the value; after `Settle` the folder was empty; and
  the value occurred 0 times in the database files (`kapelle.sqlite`,
  `-wal`, `-shm`), in the events, and in the debug log of the test's
  process (a probe line proved the logger worked). Not covered: the log
  of the `kapelle --mcp-bridge` process, which is the installed Kapelle
  and not this build, and a given secret in the throwaway app's database.
- Afterwards the throwaway data and config folders, its socket folder and
  the scratch folder were removed; no file was left in
  `$XDG_RUNTIME_DIR/kapelle/secrets/`.

## Notifications and secret requests: left for later (2026-12-14)

From the reviews of both, small and not fixed there.

- **Notifications:**
  - A thread reached while looking at the window by going back from a
    task, by a deleted task's fallback to its parent, or by the profile
    switcher keeps its notification: only picking a thread, a click on
    the notification, or the window coming to the front on it closes
    one. Closing it in `open_thread` when looking would bring back a
    worse bug (a click in another profile opens that profile's
    remembered thread through `show_profile`, closing its notification
    unseen); it needs a flag for the click's path.
  - `Store::last_reply` parses up to 200 item bodies per finished turn
    on the service thread; a `kind` filter in SQL with `LIMIT 1` would do.
  - A click on a notification in Plasma's history after its popup timed
    out was not tried (the popup's expiry sends no `NotificationClosed`,
    so the object is still there).
- **Secret requests:**
  - A change of a thread's asks rebuilds every card (a Repeater over a JS
    array): text half-typed in one card is lost when another ask comes or
    goes. A `ListModel` kept by ask id would keep the others.
  - On the PC: "too old" is told from the PC's message text, and a
    stalled link to an up-to-date PC is also called too old at the
    deadline (the PC's version from its hello would be surer);
    `DropSecrets` to a PC that skips it waits, re-sent, until the link
    closes; settling during a `PutSecret` in flight can give the agent a
    path already deleted; `put_secret` writes on the state task rather
    than a blocking thread; a PC whose call went away while its secret
    was in flight keeps the file until the thread settles.
  - `Secret`'s field is public; a private field with `Secret::new` would
    leave `expose()` the only way in. Its serde form is the plain value
    (nothing serializes a `Command` outside tests).
  - Not tested: `refuse_secret` on the Rust side, `give_secret` with the
    ask listed but its call closed, auto-settle of a PC thread dropping
    its files, and the focus while the window is in the background.
  - Not seen live: the log of the `kapelle --mcp-bridge` process.
    (Clicking Give in a real window has been, as have the subagents'
    views, dropping files and the file picker, and the Android app on a
    phone and through the relay: checked by hand, 2026-12-21.)
  - **Gone too soon (seen 2026-12-20, fixed 2026-12-21):** a secret lasted
    only as long as the Kapelle that took it, not as long as its thread.
    Installing 0.9.0 meant restarting Kapelle (23:14), and the two sudo
    passwords given at 23:09 went with it; the agent, still in the same
    thread, had to ask for both again to install 0.9.1. Now each thread's
    files are in a folder named by its id (`secrets/<thread>/`), with a
    mark `on-<machine>` when they are on another machine. A restart keeps
    them all, here and there: the service stopped by a window's
    `StopService { restart: true }` ("Kapelle was updated", the headless
    service), and the window's own service stopped with `Handle::restart`
    (Restart now, which starts Kapelle again with `--after`). Quitting
    still deletes them. A Kapelle starting takes back the folders of
    threads not settled and deletes the rest, a crash's leftovers and
    files outside a thread's folder (from before) included. Quitting by
    hand and starting the new version is a quit: those go.

## Attachments (2026-12-15)

Built from `docs/superpowers/specs/2026-12-15-kapelle-attachments-design.md`.

- **Like pasted images, in the message's Markdown.** A file is written to
  `data_dir/attached/<thread>/<name>` and the message gets a line
  `[name](<path> "12.3 KB")` per file; nothing new is stored, and the
  queue, held messages, `SendFailed` and the resend after a lost
  conversation carry the files without knowing. `attached::found_in`
  (the service: only links of a line of their own, with a title, to a
  file in a thread's folder of *its* `attached/`) decides what is read and
  copied; `attached::split` (the window, which may be on another computer
  and doesn't know the data folder) goes by the shape alone: a title and a
  path whose folder's folder is named `attached`.
- **What the agent is given** (`attached::for_agent`, in `hand_over` and
  `carry_on_missing`): the links taken out and a list after the text,
  `- name (size): path`, or `not available, <why>`. Contents are never
  inlined (Antigravity's message length, the handed history repeating
  every message). The handed history lists earlier messages' files as
  `[Attached files: name (size) at path]`, with the path here.
- **Claude Code asks before reading outside its folder** (seen live on
  Haiku, Claude Code 2.1.346, Ask mode: one approval for `Read` of the
  attached file). `--add-dir <data_dir>/attached` stopped that (seen
  live), but it makes the folder a working one, editable unasked in the
  Accept edits mode. A session here now gets the rule
  `"permissions": {"allow": ["Read(//<data_dir>/attached/**)"]}` in its
  `--settings` instead (`SessionSpec::read_dirs`; an absolute path takes
  two slashes in a rule), and the live check read the file unasked again
  (`live::claude_reads_an_attached_file`). (`--add-dir` takes every word
  up to the next flag, should it be wanted.) Codex (its sandbox reads
  anywhere) and Antigravity weren't tried live.
- **Projects on another machine:** `hand_over` first sends each file with
  `Request::PutFile` (12; answered `Reply::FilePath`, 13), waits for every
  answer (or `ask_wait`), then hands the message over naming the PC's
  paths (`service/machine_attached.rs`, `Live::placing`). The PC writes
  `attached/<thread>/<name>` in its own data folder, replacing a file so
  named, so sending again (a lost conversation's resend) does no harm. A
  PC too old answers that it doesn't know the request: the agent is told
  the file isn't available and why. Stop while files are on the way drops
  the message (as a session waiting to start does); each placing has an
  id, so a late answer for a stopped message's file never counts for the
  next message's. Each file is waited for `ask_wait` plus a second for
  every 100 KB sent before and with it, as files go one by one. The PC paths are kept
  in `Live::placed_files`, and a `kapelle` `Read` of exactly one of them is
  let through unasked in the Ask mode, for Claude's approvals and for
  agents whose calls Kapelle holds.
- **Sizes:** 10 MiB per file, not the 20 suggested: a `PutFile` goes in one
  link frame (16 MiB). The composer holds at most 14 MiB of base64
  (images and files together), so one `Send` from a remote window fits a
  frame too.
- **Images picked or dropped** go through `images::image_file` (the
  `image` crate, turned as the camera says, then the pasted images'
  scaling and encoding) when the name says png/jpg/jpeg/gif/webp/bmp and it
  reads as one; an SVG, or a `.png` that isn't one, is attached as a file.
- **Pictures:** `--attach <file>` (repeatable) puts files in the first
  composer shown, as if picked, e.g.
  `SHOT_ARGS="--attach /tmp/a.log --attach /tmp/b.png" tools/zax-shot.sh out.png`.
  The demo thread has a message with a file, so the smoke test and
  `tools/zax-shot.sh` show the row of chips.

### Left for later

- Dropping files and the file picker have been tried in a real window
  (by hand, by 2026-12-21; off-screen can't drag or click).
- (The PC's copies go with their thread since 0.11.1: see "The gaps
  closed".)
- A message refused after its files were saved (the project's folder
  missing, the agent not starting) deletes them and comes back as it was
  sent, images and files included: no longer as text with links, which
  is what pasted images did before.
- Removing a queued message leaves its files (as pasted images).
- If the thread's turn ends by itself (the agent's own background turn)
  while a message's files are being copied, a message sent meanwhile is
  delivered at once and replaces the waiting one. Rare; not handled.
- The handed history in a PC project names this computer's paths; the
  agent there can't read those (it can ask for the file again).
- A resend after a lost conversation in a PC project copies the files
  again; a message whose PC doesn't answer waits `ask_wait` (35 s) before
  the agent gets it with the files listed as not available.
- With debug logging on, the link describes a `PutFile` frame through its
  `Debug`, a list of up to 10 M numbers before it is shortened (as large
  `ReadFile` replies already are).
- Antigravity in the Ask mode may ask before reading the attached folder;
  not tried.

## Apps with a window on a PC (plan 4, 2026-12-15)

`docs/remote-projects.md`, "Apps with a window", says what the user gets;
the plan is `docs/superpowers/plans/2026-12-15-kapelle-remote-4-gui-apps.md`.
Built on the laptop alone: no real PC was reachable (`ssh rtx` timed out),
so the PC was this computer through the tests' stand-ins and one opt-in
live test.

### Decided while building it

- **The service binds the screen's sockets, and KWin starts when an app
  connects.** KWin 6 takes ready sockets (`--wayland-fd`, `--xwayland-fd`
  twice, `--xwayland-display`, `--xwayland-xauthority`: what its own
  `kwin_wayland_wrapper` uses; all in 6.6.7's `--help`). So the X display is
  chosen, not looked for after start as the spike had to: the first `:n`
  from 10 whose `/tmp/.X<n>-lock` can be made (one left by a dead pid is
  taken over), with `/tmp/.X11-unix/X<n>` and its abstract twin bound and
  an Xauthority file (one `FamilyWild` entry, a fresh cookie) handed to
  Xwayland. The Wayland socket is `$XDG_RUNTIME_DIR/kapelle-screen-<n>`,
  held with a `flock` on `<socket>.lock` as Wayland compositors do. Jobs
  know `WAYLAND_DISPLAY`, `DISPLAY` and `XAUTHORITY` before anything runs.
  The service watches the listening sockets (`AsyncFd` on copies, read
  readiness never cleared); the first connection starts KWin, which takes
  the waiting connection, and starts Xwayland by itself when an X client
  comes. Tried first with Python, then in the live test: a glxgears
  connecting woke the service, and its window was drawn about 2.3 s after
  the Bash call, Xwayland started on demand.
- **One screen per project folder of a PC service**, 1920x1080, its
  sockets bound at the project's first Bash call (or Screenshot); kept
  until the service quits. The idle quit (30 min, no connection, no
  running job) is unchanged: an app the agent runs is a job. No idle
  timer of the screen's own.
- **Jobs keep the PC's session bus.** The private bus is KWin's and
  spectacle's; giving it to jobs would break git's credential helpers,
  notifications and `systemctl --user` habits in every command. The cost:
  a KDE app that is single-instance on the session bus and already open
  on the PC's desktop hands over to that one (said in the guide).
- **The private session's settings are its own.** Run with the user's
  `XDG_CONFIG_HOME`, a virtual KWin and what its bus starts rewrote this
  laptop's desktop settings during the spike and the first live runs
  (2026-12-15 00:16 to 00:46, and once more at 00:51 by a throwaway
  measuring script whose private folders were misspelt):
  `~/.config/kwinoutputconfig.json` gained a
  `Virtual-0` output and setups, and `kglobalshortcutsrc`, `kwinrc`,
  `spectaclerc`, `gtkrc`, `gtkrc-2.0`, `Trolltech.conf` and
  `~/.local/state/kwinstaterc` were written (their sections looked intact;
  there was no copy to compare with; left as they are). The spike on rtx
  will have done the same there. Now `XDG_CONFIG_HOME`, `XDG_STATE_HOME`
  and `XDG_DATA_HOME` point into `<runtime>/screens/kapelle-screen-<n>.home/`
  for the whole private session and for spectacle, and the live test
  checks that those seven files keep their times. `XDG_CACHE_HOME` stays
  shared: the one file written there was a `ksycoca6_*` cache whose name
  hashes the data folders, so it is a file of its own.
- **KWin runs with `--no-lockscreen --no-global-shortcuts
  --no-kactivities`.** Without the first, the invisible screen would lock
  after the idle timeout and every screenshot would show the lock screen.
- **Stopping kills the whole session.** KWin runs under `dbus-run-session`
  in a session of its own (`setsid` before exec); stopping sends SIGTERM to
  every process whose session id (field 6 of `/proc/<pid>/stat`) is that
  session, and SIGKILL 2 s later to what is left. The bus's services
  (`knighttimed`, `at-spi-bus-launcher`, `gvfsd`, `ibus-x11` were seen)
  have systemd as their parent but keep the session. The live test saw 7
  to 9 processes in it and none afterwards. A service that dies without
  stopping its screens leaves `<name>.session` (leader pid and start
  time); the next service kills such a session if its socket's lock is
  free and the leader is still the process noted.
- **Screenshot** is a tool like the others (`Request::Tool`, image
  blocks): no new request. `{"window": "screen" | "active"}`, spectacle
  `-b -n -f|-a -o FILE` in the private bus with `WAYLAND_DISPLAY` and
  `QT_QPA_PLATFORM=wayland` (0.25 s on the laptop). It waits up to 10 s for
  a just-started KWin's bus address. Before any app connected it answers
  that nothing is there, naming the variables. `readOnlyHint`, and let
  through unasked in Ask and Accept edits. The picture is made smaller as
  Read makes images (`read::image_block`). The PC keeps each one in
  `<data>/screenshots/` (the newest 100), the answer says where, and the
  three translators turn a Screenshot's row into a read of that file
  (`agent::remote::finished_row`), whose title opens it in the reader.
- **Without an invisible screen** (kwin_wayland or dbus-run-session
  missing, or no `XDG_RUNTIME_DIR`), jobs keep the service's environment,
  which under `systemd --user` on Plasma is the desktop's, so windows open
  there; Screenshot then takes the desktop with spectacle in the service's
  environment (settings in a folder of its own), or says there is none.
  Without Xwayland the screen has no X display and jobs get no `DISPLAY`
  (it is removed, so X11 apps don't reach the desktop's).
- **Test** reads `MachineStatus.screen` (field 6, `Option<bool>`) and
  `screen_missing` (field 7, the programs and `XDG_RUNTIME_DIR` missing);
  `remote::screen_report` words it for the page and `--check-machine`.
  A status with neither decodes as unknown; the new fields cost an older
  laptop nothing (a `null` and an empty array are written even when
  unknown, since a non-optional list can't be left off the end).
- **A KWin that ends within 10 s of starting didn't come up**: the
  connection it was started for is still waiting, and would start it
  again at once, in a loop (found by the branch's review). The service
  turns the waiting apps away (accepts and closes their connections) and
  watches the sockets again only after a pause of 1 s, doubling to 60 s.
- **The service's end stops all its screens together** (SIGTERM to every
  session, one grace), off its task; the sweep of a dead service's
  sessions runs off it too, before the socket is bound. It doesn't look at
  the sockets' locks: their names are shared by every profile's service,
  while the `.session` files are this profile's alone.
- **A job says where its command started** (`JobInfo.cwd`, field 9, when
  it isn't `dir`): the Bash session's folder, read from its `.cwd` file as
  the job's script reads it. Show me starts the command again there.
- **Show me** runs on the laptop: `waypipe --ssh-bin <sshCommand> ssh -o
  BatchMode=yes -o ServerAliveInterval=15 -o ServerAliveCountMax=2
  <destination> "sh -c 'cd -- <dir> && exec bash -lc <command>'"`, the last
  word quoted once for the PC's shell (ssh joins the words after the
  destination into one line). stdin `/dev/null`, output in
  `<runtime>/show-me/<job>.log`, a process group of its own that gets
  SIGTERM when Kapelle quits. One that fails within 30 s shows its log's
  last 4 lines as a problem. The button is off with a tooltip when waypipe
  is missing here (looked for on each question, `ServiceConfig.waypipe`)
  or, by its last status, on the PC (`MachineView.show_me`); a PC that
  never said is tried. On a running job's row only (rows are for running
  jobs).

### Left for later

- **Not tried on a real PC.** Everything ran on this laptop (Plasma 6,
  KWin 6.6.7, Intel graphics): no NVIDIA GPU, no KWin 6.8, no service under
  `systemd-run`, no lingering, no real ssh. Show me never ran waypipe end
  to end: its command was checked by a stand-in waypipe and by running
  the remote script with `sh`. To try on rtx: a project there, the agent
  runs `vkcube --wsi wayland` in the background, Screenshot, then Show me
  on its row.
- **Windows can't be listed or picked**: only the whole screen or the
  active one. KWin's scripting interface wasn't tried.
- (Input came in 0.11.1: see "The gaps closed".)
- **No thumbnails**: a Screenshot row opens its picture; it shows none.
  Job rows show no screenshots either (the spec's "thumbnails" on them).
- **An app that escaped its job** (`nohup … &` in a foreground call) dies
  with the screen when the service idles out; nothing counts apps on the
  screen.
- **Show me lives with the laptop's Kapelle**, not just its connection:
  quitting Kapelle closes the window. X11-only apps can't be shown
  (waypipe carries Wayland only). Its command is quoted for a POSIX login
  shell on the PC: fish or csh would misread a quote nested in it (no form
  that works through `waypipe ssh`'s added words was found for every
  shell; rtx's is zsh).
- **App tests start the real service** (`--remote-service` through
  `fake_ssh.sh`), which probes this computer: their Bash jobs bind a real
  `kapelle-screen-<n>` socket and X display (`:10`, …) for as long as the
  test service runs. Nothing connects, so no KWin starts; a test service
  killed hard leaves a stale socket file and lock that the next one takes
  over.
- **The fallback's screenshot of the desktop** was not tried, nor a PC
  without Xwayland or spectacle.
- `codex_adapter::a_project_on_another_machine_has_a_process_of_its_own`
  timed out once (10 s for an event) in a full `cargo test --workspace`
  and passed alone and in the next full run; it doesn't touch screens.


## Remote access (2026-12-15)

Built from `docs/superpowers/specs/2026-12-15-kapelle-remote-access-design.md`.

- **One service, several views.** The service's single open thread became
  one per client (`access::Hub`, the window being client 0): an item event
  (`itemAdded`, `itemChanged`, `textAppended`, `queueChanged`, `jobOutput`)
  goes only to clients with its thread open, `threadOpened` only to the one
  that asked, everything else to all. Opening a thread someone else shows
  first flushes the text gathered for them, so neither view loses a delta.
  A client just let in is sent what the window gets at start, to it alone
  (`Hub::only`).
- **The client is a `service::Handle`** (`Handle::detached`): the window
  can't tell another Kapelle from its own service. `--remote` windows claim
  no instance and keep their own `ui-remote-<name>.json`.
- **snow** (0.10, the default resolver with ChaCha20-Poly1305, SHA-256 and
  curve25519 only) does the Noise; the transport is snow's stateless mode,
  so the reading and writing halves keep their own nonces.
- **Pairing secrets live in memory, or in a file** (`<data>/remote-access/
  pairing`, written by `--pair-device`), so a headless host, running or
  not, can pair. The link names the listen address as given, or this
  computer's addresses when it listens on all of them; containers' and
  VMs' bridges (`docker*`, `br-*`, `veth*`, `virbr*`, …) are left out.
- **Seen with real binaries** (2026-12-15, on this laptop, throwaway data):
  a headless host with `--seed-demo`, `--pair-device`, `--pair` from other
  data, then a `--remote` window that showed the host's demo threads and a
  thread opened over the connection.

### Left for later

- A window on another Kapelle opens a chip's attached file, or "Show me",
  where the host is: the file path and waypipe are the host's.
- **The relay is its own binary**, `kapelle-relay` (`crates/relay`, on
  `kapelle-core` alone): a release build is 2.4 MB and `ldd` shows only
  libc and libgcc_s, so a server needs no Qt. It isn't in the desktop
  packages, which would bring Qt back.
- **The relay's password** (0.8.6) is proved, not sent: an HMAC of the
  host's handshake with the relay (`relay::proof`), so someone posing as
  the relay learns nothing to use at the real one. Someone who does pose as
  it can still try passwords against the proof at leisure: the password
  should be a long random one (`openssl rand -base64 24`), as the unit's
  header makes it. The host doesn't pin the relay's key. The relay says
  `"registered"` or why not, so the settings page never says Reachable for
  a host that isn't. Seen with real binaries: this build registering at
  the 0.8.1 relay on the OptiPlex (which says nothing; taken at its word
  after 3 s), and a local relay with a password refusing a wrong one and
  registering the right one, its log holding neither.
- The relay has no rate limits beyond its counts, and no TLS on its first
  line (it says only which host is wanted).
- Notifications in a `--remote` window come from the host's `notify`
  events, so they are the host's notifications seen from here.
- A connection's "Broken pipe" is logged when a pairing client closes as
  the host greets it.

## The Android app, seen on an emulator (2026-12-15)

Android 13 emulator (`kapelle33`), against a throwaway headless host on
this laptop (fake claude, `--seed-demo`), reached at `10.0.2.2`, after the
pickers, attachments and the bell came in:

- A pairing link opened with `am start -a VIEW` brought up Add a Kapelle,
  and the dialog was still there with its link after a rotation.
- The model picker listed the host's three providers and their models;
  choosing Codex's GPT-6-Luna wrote `{"provider": "codex", "model":
  "gpt-6-luna", "options": {"effort": "high"}}` into the host's database
  (the effort kept, Codex having it). A thread was switched back to Claude
  before sending, as Codex there was the real one.
- A 3000×2000 JPEG and a text file picked with the paperclip went with a
  message: the host's `pasted/` got the image at 2000×1333, `attached/`
  the file, and the sent message showed both as chips.
- With the bell on, a turn that ended while the app was at the home screen
  showed a notification (the thread's title, the host's name, the reply's
  start); opening the app took it away; with the bell off, none came.
  `ProcessLifecycleOwner` says the app went away only 700 ms after it did:
  a turn that ends sooner counts as seen, and tells nothing.
- Not tried there: the network change (the emulator's Wi-Fi wasn't
  toggled) and the relay. A real phone, through the relay, has been
  tried since (by hand, by 2026-12-21).


## Several computers in one window (computers stage 4, 2026-12-22)

Decided while building, beside the plan
(`docs/superpowers/plans/2026-12-21-computers-stage-4.md`):

- Whose a thread is goes by its id (`window::computers::Router`): this
  computer's before any other's, so that no paired computer can take one
  over; and what a paired computer says is taken only of its own threads
  and projects (`may_say`). A thread opened with "+" is its project's
  until its computer says it has it.
- A `stream` connection carries any number of waypipe's connections, each
  message headed by its connection's number: waypipe opens one for each a
  program makes to its display, and a browser makes several. Seen with
  waypipe 0.11.0 and `wayland-info` run three times by one command, onto a
  virtual KWin (`a_real_program_is_shown_through_waypipe`, ignored by
  default).
- `Project.screen` runs a project through this computer's own machine
  service, a machine with no row in the settings, named "this computer"
  (`machine::OWN_MACHINE`); `Event::Machines` tells of it apart (`own`).
  Files attached and secrets given stay where Kapelle keeps them here.
  Switched, a thread goes over at its next message.
- A PC that lets projects be added but not its files be used (what a
  phone's link gives) still takes a project with its agent there.
- The window keeps the title and colour of each project it shows, to list
  them greyed when the PC is off as it starts.
- zax: a list holds what shows in its place as rows are put in above it,
  except at the very start, where the row it holds is one of the new
  (`ui/lists.rs`: rows just put in have no height yet when it is picked).
  The chat goes back there by itself (`Win::settled`).

(The rest of the design came in stages 5 to 7, below; Show me from a
`--remote` window with "The gaps closed".)

## Reviewing edits (2026-12-23)

Claude Code 2.1.355; the design is
`docs/superpowers/specs/2026-12-22-review-edits-design.md`, and
`crates/core/tests/live_review.rs` tries the real one: each answer, the
toggle in a turn, line endings, new and emptied files, a subagent, a file
changed meanwhile, and the user's own rules.

- The toggle is `set_permission_mode` `default` sent to a session whatever
  it was started with, so it works mid-turn and never restarts one. What
  then asks and isn't an edit in the folder, Kapelle allows itself, but for
  what asks in `bypassPermissions` too: what the user has a rule to ask for
  (`decision_reason_type: "rule"`), and sensitive commands
  (`"safetyCheck"`, `rm -r .claude`), though not edits of sensitive files.
  Those ask on the old card.
- The mode alone isn't enough: a rule of the user's that allows `Edit` lets
  edits by without a word. So a rule to ask before edits goes with it, by
  the control request `apply_flag_settings` (`permissions.ask`), which wins
  over one to allow. It leaves the hooks and rules given with `--settings`
  in place; `ask: []` takes it away again.
- A file changed while the card waits: an `Edit` lands all the same, though
  Claude never read the file as it is; a `Write` is refused by Claude Code
  ("File content has changed since it was last read"), so there Kapelle
  offers no editor.
- A changed edit is sent as the whole file for the whole file. An `Edit`'s
  strings must have `\n` even over a `\r\n` file ("String not found in
  file" otherwise), and Claude Code puts the `\r\n` back; a `Write` is saved
  as sent, so there Kapelle puts them.
- An `Edit` whose `new_string` is empty takes the line break after
  `old_string` with it. `edits::propose` does the same, or the editor would
  show a line that doesn't land.
- When the user changed an edit, the tool's row keeps `{file_path, landed}`
  as its input, `landed` being the result's `structuredPatch`: the agent's
  own input would show a diff that isn't on the disk.
- Haiku, told that its edit was changed, leaves the change alone, but
  sometimes reports it as something odd. The line in `KAPELLE_PROMPT` is
  there for that.

Seen in the review and left: an edit that only adds or takes the file's
last line break shows an empty diff, +0 −0; a very large new file makes a
card as tall as it is; and `link/../x`, through a link, is judged by where
the disk says it is, which may not be where Claude Code takes it to be.

(Codex, Antigravity and projects whose agent works through Kapelle's own
tools followed on 2026-12-25: see "The gaps closed".)

## Changing where a project runs (computers stages 5 to 7, 2026-12-25)

The plan, with what was decided before building, is
`docs/superpowers/plans/2026-12-25-computers-stages-5-to-7.md`.

- **A thread is never on neither computer.** It is given in parts
  (`ThreadPart`, about 4 MiB: a thread here is 30 MB, and a message may be
  64), kept aside where it arrives, and written in one transaction with
  its last part; `ThreadMoved` removes it only after, and only as it was
  when it was given. Cut between the two, it is on both until the move is
  asked for again.
- **"As it was" is a digest** of the thread, its tasks, all their items and
  what waits in them, not a time: a task's news doesn't change its
  parent's `last_activity_at`, and a clock can be put back (both found by
  the review). `Thread::arrived` keeps the digest a thread came with and
  its own then. Given again: the same as came, it is here already; gone on
  only where it comes from, it takes this copy's place, and only if every
  item and waiting message of this copy is in it too (with three computers
  an untouched copy can be the newer one); else the user is told to delete
  one.
- **A thread on both is the one that was opened** (`Router::opened`), and a
  row of the sidebar acts on its own section's: found by id alone, deleting
  the PC's stale copy deleted this computer's.
- **A step is done when the computer it was asked of shows it**: a thread
  has moved once it is gone from where it was, the project after it. A
  connection made anew, a computer removed, or three minutes without an
  answer end the move, and the thread on its way is let go on.
- **A thread and its tasks are one.** The spec moved threads one by one;
  deleting a parent deletes its tasks, and a task without its parent is in
  no list.
- **What says that something is done comes after the sidebar that shows
  it** (`placed`, `import_part`): who acts on the answer reads the sidebar.
- **The window's open thread** is followed by one rule, for a move or
  anything else: known on another computer than the one it is shown from,
  it is opened there (`follow_open`).
- **A project that came here is taken off the PC's section** only once the
  PC says that it doesn't have it (`left_behind`): a thread may have begun
  in it meanwhile, and then it stays there, and listed.
- **Who started a job** is a field of it now (`JobInfo::by`); jobs from
  before have none, and are counted for nobody. The Kapelle that shows them
  reads the machine service's database without it (read only) and watches
  the jobs' processes with pidfds; one that has ended and isn't waited for
  yet is left out, or its end would be told over and over.
- **The work connection isn't kwire**: see `docs/kwire.md`, "The work
  connection". (The kwire2 it speaks of there came later, for the phone, and
  has no value for bytes either.)
- **The phone** has a session for each paired computer, all live at once
  (`model/Computers.kt`), and a thread is named by its computer's key and
  its id (`ThreadRef`) wherever it is named: in a notification's tag and
  buttons, a draft, what the watch sends back. What a computer last said it
  has is kept (`files/seen.json`), so that its section is there, greyed,
  when the app starts without reaching it. Seen on an emulator with two
  demo hosts; not on a real phone or watch.
- **Tests:** four copies of the integration binary at once time out here and
  there; it runs its tests in parallel itself, in 36 s. Alone it passes.

Left for later:

- A pasted image whose thread moved away stays on the disk, as one whose
  thread was deleted does.

## The gaps closed (0.11.1, 2026-12-25)

What Computers, reviewing edits and the invisible screen had left. The plan
is `docs/superpowers/plans/2026-12-25-gaps.md`, with what was tried first.

**Copies of attached files** (`service/copies.rs`): a mark
`copied/<machine>/<thread>` in the data folder is made before the first file
goes there. One whose thread is gone, or whose project is elsewhere, is owed:
`DropFiles` is sent then, and each time the machine connects, until it says
`Done`. The machine keeps the files of a thread its own Kapelle has (a thread
moved there keeps its id), and copies made before 0.11.1 have no mark: they
stay.

**Jobs started here** are told by `jobs-started`, a file beside the logs that
the machine service writes once a job's process is noted; the app watches it
with inotify from the first paired computer on.

**Secrets that go along** (`service/secrets_moved.rs`): beside a thread's files
`given.json` says each one's label and path, never its value. A value on a
machine is read back with `ReadSecret`, not `ReadFile`: the machine keeps the
answers of its calls in its database until they are acknowledged, and this
one it never writes down. In a move they are in the first `ThreadPart`.

**Input** (`machine/server/input.rs`): `org_kde_kwin_fake_input`, spoken by
hand over the screen's own socket. KWin gives it only to programs a desktop
file names; the screen's is started with `KWIN_WAYLAND_NO_PERMISSION_CHECKS=1`
instead, as all on it are the project's. Seen with KWin 6.6.7 and Kate
(`machine_screen::live_kate`):

- `keyboard_keysym` (version 6) types any character into a Wayland app: KWin
  gives what its keymap lacks as an input method would. An X11 app gets none
  of those, however slowly they come. The tool's description and answer say
  so.
- A screen whose KWin was started by an older Kapelle takes no input until the
  service there starts again.

**Reviewing any agent's edits** (`service/review.rs` says how each is made to
wait). Tried with the real ones (`live_review_agents`; Codex 0.179.0, agy
1.6.4):

- **Codex** asks before patches with `approvalPolicy: "untrusted"`, set with
  `turn/start`; `turn/settings/update` doesn't take it, so a running turn can't
  begin to ask. Yes or no is for the whole patch: one not accepted as it is, is
  declined, Kapelle writes what was accepted, and `turn/steer` tells which file
  is which. Codex took that for what it is, and read the file again.
- **Antigravity's** `PreToolUse` hook may answer with `overwrite`, fields put over
  the call's own. agy reads hooks from every folder of the workspace, so the
  hook is in a folder of Kapelle's (`<runtime>/review/<thread>`), given with
  `additionalDirectories`; it reads them as a session opens, hence a new session
  when the toggle is turned on. With two folders agy titles files from above
  both (`File ../project/a.txt`), which `Translator::retitled` undoes. A hook that
  fails or runs out of time lets the call through: the command prints a denial
  if `kapelle` fails, and its time is 30 days.
- **Kapelle's own tools**: the MCP server holds the call, for Claude too, whose
  own question about it is answered at once. The row of an edit the user
  changed keeps `landed`, as Claude's does.

- **What the review of this found**, each with a test in
  `service_review_agents`: an edit that goes over a whole file (a write, a
  deletion) is looked at again when it is accepted, and asked about anew if the
  file isn't what the card showed; a patch deletes a link, not what it leads to;
  "the rest of this turn" is answered card by card by the window, which knows
  which one the user is changing; a patch dropped by Stop takes its accepted
  cards back; calls that may wait for the user have 24 days, the longest Claude
  Code's timer holds.
- Moving to 0.11.0 is refused: it would leave the secrets behind unsaid.

## A default model, drafts, `@` files, searching messages (0.11.3, 2026-12-29)

The design and plan are `docs/superpowers/{specs,plans}/2026-12-29-default-model-drafts-files-search*`.

- **`@path` in a message**, tried with Claude Code 2.1.358, Codex 0.180.0 and
  agy 1.6.5: Claude Code puts the file's text into the message by itself, in
  stream-json too and with no tool allowed, also for `@"a path"` with a space.
  A path that isn't in its working folder it leaves as it is written, so in a
  project run through the machine service the agent reads it with the `kapelle`
  tools (`machine_live::a_file_named_with_an_at_sign_is_read_on_the_pc`). Codex
  and agy get the words, and read the file. `KAPELLE_PROMPT` says what they mean.
- **Drafts** (`crates/app/src/shared/drafts.rs`): `<thread>.json` says which
  project's new thread it is (`newIn`), as "+" must find that thread again.
  There is no list of them all: a second window may write its own beside them.
  A thread deleted from another device leaves its draft's file behind.
- **The caret and the scroll of a thread just opened** are set once more by a
  timer of no time: an effect on the thread runs before those of the field's
  text and the list's rows, which are made later. `to_row` on a list that
  hasn't the row yet does nothing and says nothing.
- **A zax timer belongs to the effect that made it** and goes when that runs
  again: "a second after the last key" needs nothing more.
- **The default agent isn't the thread's**: the `/` list was the default
  agent's for every thread, unseen while the default was always Claude. A T3
  chat with no model took the default's, whichever agent it was of.
- **Searching** reads every message: SQLite's `LIKE` and `lower` know ASCII
  only, so the words are looked for in Rust.
- **A host answers a command it doesn't know** with `Event::Problem`, which
  names every command it does know. What the window asks by itself, as one
  types (`SearchMessages`, `ListFiles`), isn't sent to a Kapelle before 0.11.3:
  the client's connection knows the version from the welcome and answers itself
  (`access/client.rs`, `not_known_there`). A new command of that sort goes there.
- **What the review of this found**, each with a test: that, for one; a search
  that takes over 3 s still shows what it finds; a message refused while another
  thread is shown is its thread's draft again (it was lost); drafts go once a
  removal is done, not when it is asked for; Enter after `@src/` sends.

## kwire2, for a bad mobile network (2026-12-29)

`docs/superpowers/specs/2026-12-29-kwire2-bad-networks-design.md`, the format in
`docs/kwire.md`, the numbers in `PERF_LEDGER.md`.

- **A merged event isn't two:** an item added and finished while it waits for a
  client comes as one `ItemAdded`, whole. Clients take that as they take an
  item of a thread just opened; a test over a remote connection that waits for
  `ItemChanged` waits for ever (`service_access::replied`). The window's own
  events aren't merged.
- **An older host's connection that is only closed isn't over:** a client that
  is done says so (mark 8). Without it the host keeps its place, and the relay
  closes both ends cleanly when one breaks, so an end means nothing.
- **Lean trims JSON, not `Event`s** (`access/lean.rs`): what it leaves out makes
  an `Item` that `Event` can't be read from. Only the app reads it.
- **A new event that lists items** goes in `kwire.rs`'s `listed`, or its items
  aren't patched; that changes the format.
- **On the phone, what came and wasn't read is the conversation's, not its
  connection's** (`Come`, `crates/android/src/net.rs`): the host counts it as
  had, so the next connection must bring it. For the same reason `Talk` keeps
  its `EventReader`, which knows what Rust sends as ids alone, and one reader
  ends before the next begins (`Talk.hearing`).
- **Two connections on one conversation would put it out of step:** a
  connection's task holds it (`Conversation.side`), and of several dials only
  those of the latest run of `HostSession`'s loop may go on with it.
- **What the review of this found**, each fixed: a dial overtaken by a later one
  could take the conversation from it (`resume` has a `turn` now); a thread
  opened again in a break of over a minute stayed empty; what was merged away
  still counted towards the 8 MiB; Retry in a window dropped a message on its
  way (`client::Place` outlives the client); of two messages handed back to a
  thread the second was lost on the phone.
- **`talk` looks at the clock that goes on in sleep** (`since_boot`; tokio's
  stands still, and its timers), every 3 s while it waits for an answer and
  every 15 s else: a phone that slept while it waited dials again, as its
  connection is most likely dead and another costs little; one that waited for
  nothing tries it with a ping.

Left for later:

- The thinking text still streams to the phone, though its row is folded.
- After a restart of Kapelle on the host, a client starts anew.
- Tried on a Galaxy S25 over USB, its connection cut every 2 and 6 s; not on a
  real bad network. In a break of a second or two the app says "Can't reach …"
  and "New thread" goes away: it needn't.
