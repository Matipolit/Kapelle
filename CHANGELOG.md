# Changelog

One line or a few per version: what came in. When a version moves and why
is in `CLAUDE.md`.

## 0.11.8 — 2026-12-30

- On the watch, a tap on a message or a tool call opens it whole: a command
  with all its output, an edit as a diff, more of a long one as it is scrolled.
  So does a tap on what is to be allowed, or asked.
- The watch draws Markdown: headings, lists, quotes, code, links and tables,
  where it had only the plain words.
- Only the phone and the watch app changed, and both need this version for it.

## 0.11.7 — 2026-12-30

- kwire2 (`docs/kwire.md`): a phone, or another Kapelle's window, whose
  connection breaks goes on where it was for 10 minutes, without the list and
  the thread coming again. What is done as it breaks arrives once, or a
  message comes back to its composer, saying so.
- The phone is sent what a tool was given and answered, and a subagent's
  steps, only as their row is unfolded: a thread opens in 7 s where it took 25
  on a very poor network, for a third of the data.
- A message that takes long to arrive is no longer taken for silence.
- Both sides need this version for it; with an older one they speak as before.

## 0.11.6 — 2026-12-30

- A large message that compresses poorly (a screenshot, a picture, long
  output) could go to another computer or the phone without its last bytes:
  they came late, or the connection broke ("deflate decompression error"), or
  what was read was wrong. Each computer garbled what it sent, so each needs
  this version.

## 0.11.5 — 2026-12-30

- The phone app connects with the desktop's own Rust and reads Markdown with
  its parser, where it had Kotlin of its own: 1,500 lines less, and the two
  can't differ. Task boxes, code inside a list, a list inside a quote and an
  image after words now show on the phone as they do on the desktop.
- The watch gets a thread's lines without their Markdown from the phone.
- The list of threads, which comes after each step of a turn, takes a phone
  less time to read, and another Kapelle copies less of it.
- An endless line of a tool's output is cut on the desktop too, until "Show
  all". Why a computer couldn't be reached is said in plainer words.

## 0.11.4 — 2026-12-30

- An opened tool call reads as what was done, on the desktop and the phone,
  in old chats too: a command with its line breaks and what it is for, which
  lines were read, where was searched, a web search's links, an agent's plan
  as a checklist, any other tool's values by their names. "Copy as JSON" has
  it as it was.
- Tools have names in words ("Atlassian · Get Jira issue"), and several edits
  in one call are one diff, with their count of lines.
- The phone app makes diffs, code's colours and tool calls with the desktop's
  own Rust, in half the time its Kotlin took. It needs a 64-bit phone now.
- A very large output no longer ends the phone app, and what an opened call
  shows can be selected there.
- `tools/build-apk.py --test` runs again; the APK needs the Android NDK and a
  Rust target (`android/README.md`).

## 0.11.3 — 2026-12-29

- Settings → Chats has the default model: the agent, model and effort a new
  thread starts with. The `/` list is the thread's own agent's, on the phone
  too; it was the default agent's for every thread.
- What was typed and attached and not sent outlasts the window, a crash too,
  also in a project's new thread. A message refused while another thread is
  shown is its thread's draft again; it was lost.
- `@` in the composer names a file or folder of the project, on another
  computer too.
- "Include message text" under the sidebar's filter finds threads by what you
  and the agents wrote, on every computer shown. Each has a line of what was
  found, and a click opens it there.
- An agent's typing on the invisible screen no longer fails when another
  program of Kapelle's ends meanwhile.
- `@` and searching on a paired computer need this version there; an older
  one lists no files and is searched by title alone.

## 0.11.2 — 2026-12-29

- Kapelle no longer crashes when the chat, or another scrolling area, has
  almost no height left. The fix is in zax.
- A tool's title stays on one line, whatever its command's length: in the
  chat, in the running work and jobs above the composer, and as a
  subagent's title.

## 0.11.1 — 2026-12-25

- Review edits works with Codex and Antigravity too, and in projects on
  another computer or with an invisible screen. A Codex patch has a card
  for each file.
- An agent can click, type, scroll and press keys on its project's
  invisible screen (ScreenInput). It asks first, except in Full access, and
  nothing goes to a desktop.
- Passwords given to an agent go along when its thread moves to another
  computer, or its project's folder does. Moving threads needs this version
  on both computers.
- Copies of attached files on another computer are deleted with their
  thread; those made before this version stay.
- Settings → Computers counts a job another computer starts here at once.
- In a window on another Kapelle (`--remote`), Show me and attached files
  open where you sit.

## 0.11.0 — 2026-12-25

Every stage of the computers design is here.

- "Where it runs…" in a project's menu moves its folder to another one that
  is already there, or its agent to the computer the folder is on and back,
  with every thread, its tasks, waiting messages and attached files. Each
  thread goes on with its history handed to its agent. A move that is cut
  is finished by asking for it again. Both computers need this version.
- The phone and the watch show every paired computer at once, each in a
  section of its own on the phone; a computer's row there says what it lets
  the phone do.
- Settings → Computers says which Kapelle each computer runs, and how many
  jobs it started are running here, with Stop them, also after its switch
  was turned off or it was removed.
- A project's files and commands on a paired computer travel compressed:
  about a third of the bytes.

## 0.10.6 — 2026-12-25

- The Android app reviews edits (the diff, an editor of the whole file,
  Reject with why, the rest of the turn at once), opens the tasks an agent
  handed to another and stops them, colours code, and shows how full the
  context is and when each message was sent.
- On the phone, what you read stays still while a reply grows or an image
  comes; what you typed is kept with its thread while the app runs; Edit
  takes a held message back into the composer.
- What was sent with a message shows under it on the phone. For that, a
  device that may steer threads reads those files and images, also without
  "Use files and run commands"; both sides need this version.

## 0.10.5 — 2026-12-25

- Kapelle builds faster from nothing: the packages' program in 234 s
  instead of 279, a debug build in 126 s instead of 191 (`PERF_LEDGER.md`,
  "Build time again"). The program is 1.4 MB smaller and as fast.
- `RUST_LOG=level/text` finds the text as it is, no longer as a regular
  expression.

## 0.10.4 — 2026-12-23

- The packages are compiled for x86-64-v3 processors (AVX2: Intel Core
  since 2013, AMD since 2015), and the window's work takes 4 to 6% less
  time. On an older one the Debian package refuses to install and the Arch
  one warns; `cargo build` still makes a program for any.
- Debug builds carry less debug info: the program is a quarter of the size
  and the tests build faster after an edit.

## 0.10.3 — 2026-12-23

- The code left in the core that only the Qt window used is gone. Nothing
  changes in the window.

## 0.10.2 — 2026-12-23

- "Review edits", the eye beside the permission mode: each of Claude's
  edits to the project's files waits until you accept it, reject it or
  change it in an editor in its card, in Full access too. Claude is told
  what you changed and goes on from that.

## 0.10.1 — 2026-12-22

- The window's lines, margins and edges agree: the top bar is one height
  on the sidebar, the chat and every page, what is in the chat has one
  margin, and spacing is on a 4 px grid.
- With zax beside it up to date, lines are equally thick at a scale of
  1.25, and a table's frame goes around its head too.

## 0.10.0 — 2026-12-22

- Several computers in one window: the sidebar has a section for each
  paired computer whose projects are shown here ("Show projects…" picks
  them), with its threads, agents and notifications. One that goes away is
  greyed, with Retry, and its open thread comes back by itself.
- Add project asks where the folder is and where the agent runs: here, or
  on the paired computer the folder is on.
- A project on its agent's own computer can open its programs on an
  invisible screen ("Open its programs on an invisible screen" in its
  menu), with jobs that outlive Kapelle and Screenshot; one added from
  another computer does from the start.
- Show me needs no ssh: it goes over the paired connection. Both computers
  need this version for it; an older one is still shown over ssh, where it
  can be reached so.
- Threads open at their last 150 rows and read earlier ones as you scroll
  up.
- What the window says is "computer" everywhere.

## 0.9.6 — 2026-12-22

- The Qt window is gone, and `--qt` with it: Kapelle has one window, drawn
  with zax. The flag and `KAPELLE_QT=1` are still taken and do nothing, so
  that an older Kapelle restarts into this one. Building and running need
  no Qt, and the packages no longer fit one version of it only.
- Pictures attached, pasted and shown are read without Qt, by the same
  rules; SVGs are drawn by resvg.
- `--shot-up` and the typing probe (`tools/perf/typing.sh`) went with it.

## 0.9.5 — 2026-12-21

- Fixes in the window drawn with zax:
  - A click on a notification opens its thread, as in the Qt window:
    notifications now go over D-Bus directly (zbus), not through
    `notify-send`, which showed them without their action.
  - A row's ⋯ in the sidebar stays while the pointer is on it, instead
    of vanishing and coming back.
  - The strips of running subagents and of jobs on another machine are
    as wide as the composer, in line with its text; their spinners and
    times no longer shrink beside a long command.

## 0.9.4 — 2026-12-21

- Secrets given to an agent outlast Kapelle restarting itself (an
  update, Restart now): its thread goes on, and the agent finds them
  where it was told. Quitting still deletes them all. A Kapelle starting
  keeps those of threads not settled and deletes the rest, what a crash
  left included.

## 0.9.3 — 2026-12-21

- Fix: in the zax window, a paired computer's switch turned on from
  Settings → Computers (Use files and run commands) is heard at once; it
  went unnoticed until Kapelle started again, and the projects went on
  over ssh.

## 0.9.2 — 2026-12-21

- Swiss Signal: Kapelle's own palette (greys and a vermilion accent) in
  the windows, the phone and the watch, with a new icon. Use Plasma
  colours (Settings) keeps Plasma's scheme; Material You's on Android.
- The zax window's Settings and Computers page in hairline sections.
- Android: a filter on a computer's threads, Copy for a reply or a code
  block, tables, file changes as diffs, and a restart of Kapelle said as
  such.
- Antigravity in a project on another machine may search the web (asking
  first).
- Fix: the zax composer's Markdown colouring no longer drifts after a
  character outside ASCII.

## 0.9.1 — 2026-12-20

- Fix: a window onto another Kapelle (Open on a paired computer's row,
  `--remote`) no longer closes at once.

## 0.9.0 — 2026-12-20

- The window is drawn with zax (0.2) by default: the same window without
  Qt, doing no work at rest. `--qt` draws the Qt window, as before.
- It does what the Qt window does: pictures in the chat and the reader,
  right-click menus, files dropped to attach, a sidebar that drags wider
  and becomes a drawer in a narrow window, Settings in categories, the
  Computers and Import pages, notifications that open their thread.
- Pages and questions are screens over the window: nothing under them
  takes the pointer or the keyboard, and the keyboard returns where it was.
- Long threads open about 6× faster and take half the memory (only the
  rows near the view are built); fonts load while the window starts.
- Fixes: no glyphs drawn blank after hours of use; the composer's bar
  fits at every width; Settings' categories scroll.

## 0.8.17 — 2026-12-18

- Work that bought nothing is gone: a thread opens with one render, off
  the window's thread; a subagent's tool no longer re-sends the sidebar;
  remote access keeps its buffers and logs the codec a client speaks
  when it connects; Antigravity's usage is fetched only while someone can
  see it; the phone and watch wake less.
- Fixes: stop once idle no longer stops at once while a subagent runs on;
  a long login environment no longer leaves the service without it; a
  command a window sends as it closes is carried out; the reader lands on
  the line it was opened at; Esc doesn't close Settings over a question.
- Tests that guarded no behavior are pruned, and the ones that failed
  under load wait for what they check.

## 0.8.16 — 2026-12-17

- A paired computer that lets this one use its files holds projects'
  folders without ssh: the machine link runs over a connection to its
  Kapelle, direct or through the relay, and over ssh when that fails.
- Keep running without a window (Settings → Computers): a systemd user
  unit runs `kapelle --headless` from the session's start (with lingering,
  the computer's), taking its environment from the login shell.
- Starting Kapelle with its service running opens a window onto it;
  closing the window leaves the service working. Quit asks whether to stop
  Kapelle on this computer. A newer window finding an older service offers
  to restart it, now or once nothing works; an older window reopens as the
  new one.

## 0.8.15 — 2026-12-17

- Settings → Computers replaces Machines and Remote access: this computer
  and how it is reached, every paired phone and computer once, pairing,
  and the computers over ssh (one that is also paired shows under it).
- Every paired key has three switches, enforced by the service: see and
  steer threads, use files and run commands (for now: the reader opens
  files anywhere, not only in a project's folders), add projects. Settings,
  pairing, the switches, computers and quitting are never a paired
  key's. Devices paired before keep steer and add projects; they can no
  longer change settings. A Kapelle older than 0.8.15 that saves the
  config drops the switches, and the devices come back with those two.
- Pairing works both ways: the computer that takes a link lists the other,
  which may do nothing until switched on; each row says what the other
  computer lets this one do, asked at start and when the page opens.
- Files, images and folder lists read go only to whoever asked.

## 0.8.14 — 2026-12-17

- kwire: remote clients and their host speak a compact codec after the
  welcome (`docs/kwire.md`): patches against what the other side has, a
  binary encoding with numbered keys, strings and ids, and one deflate
  stream. On a turn replayed from a real thread, 0.5% of the JSON. Older
  clients and hosts stay JSON. The host logs what each client was sent.
- A slow request from the watch is logged with where its time went.

## 0.8.13 — 2026-12-17

- The Android release builds are shrunk and optimized by R8: the phone
  app is 3.3 MB instead of 50, the watch app 2.6 MB instead of 27.

## 0.8.12 — 2026-12-17

- The watch follows a working thread while it is on screen: what the
  agent writes shows without opening the thread again.

## 0.8.11 — 2026-12-17

- A Wear OS app: the threads of the computer open in the phone app, the
  waiting ones first; a thread's request answered (Allow, Deny, an option,
  words said), a reply, Stop, and its last lines. It works through the
  phone app over the Wearable Data Layer and has no connection of its own.
  `tools/build-apk.py` builds and signs it beside the phone's.

## 0.8.10 — 2026-12-16

- The Android app gets a long thread a part at a time: its last 150
  rows, then earlier ones as it is scrolled up. A thread of 13,760 items
  (28.6 MiB) took about 3 s to open over Wi-Fi, all of it on the way. A
  notification's look at another thread no longer sends the open one
  again. Remote clients ask with `OpenThreadEnd` and `ReadItems`; older
  apps and hosts open threads whole as before.

## 0.8.9 — 2026-12-16

- The Android app stays connected in the background as long as a
  computer is open in it, so a thread that wants you after a quiet
  stretch still reaches the phone and the watch: Android had cut its
  network within seconds of it leaving the screen. A switch on the list
  of computers keeps the old way (only while a thread works). It asks
  once to be let off battery optimization, connects again to the last
  computer when started anew, and tries an unreachable one every five
  minutes after ten.

## 0.8.8 — 2026-12-16

- A question's notification in the Android app has a button for each of
  its options (two on the phone beside Answer, all of them on a watch),
  so a Galaxy Watch, which leaves out a reply's suggested answers, can
  answer it with a tap.

## 0.8.7 — 2026-12-16

- The Android app does what was missing of the desktop: it adds projects
  (browsing the host's folders, or a machine's), renames, colours, moves
  and removes them, shows one profile at a time, renames, retitles, moves
  and deletes threads, shows the usage meter, opens files and images a
  reply links to in a reader, follows or stops a thread's jobs, suggests
  the agent's commands, and answers from its notifications (Allow, Deny,
  Stop, a question's answer, a reply), which a paired watch shows too.
- `ListFolders` lists the host's own folders for machine `""`, for a
  client that has no folder dialog.
- The code is split by concern and each thing is written once: the
  service's handlers, the window binding, the machine's service and the
  MCP server are folders of files; Codex and Antigravity share one
  JSON-RPC server; the tests share their helpers.

## 0.8.6 — 2026-12-15

- The relay can have a password (`kapelle-relay --password-file`): only
  hosts that know it are registered, so nobody else uses the relay. It
  goes under Relay password in Settings → Remote access; phones and other
  clients need none. The relay's unit now runs it with one.

## 0.8.5 — 2026-12-15

- A photo attached in the Android app goes the right way up; it went
  sideways when the camera had marked it as turned.

## 0.8.4 — 2026-12-15

- The Android app picks the agent, model, effort and permission mode
  above its composer, attaches files and images with a paperclip, and
  notifies when a thread's turn ends only for threads whose bell is on
  ("Waiting for you" always notifies).
- Its review's last findings are fixed: a pairing link survives a
  rotation, rows stay open as their titles change, the keeping service no
  longer crashes the app when work ends at once, and a host gone for long
  is no longer retried in the background.

## 0.8.3 — 2026-12-15

- The Android app follows the phone's network: turning Wi-Fi off (or on)
  dials the host again at once instead of reconnecting until the chat is
  opened again. A host's direct addresses are tried together and the relay
  half a second later, the first to answer kept, in the app and in a
  window on another Kapelle alike, so a host's LAN addresses no longer
  keep the relay waiting on mobile data. The thread view's "Can't reach"
  banner is no longer hidden under the messages.

## 0.8.2 — 2026-12-15

- Remote access: changing a setting no longer fails with "Address already
  in use" and leaves the relay untried; only the part that changed starts
  again.

## 0.8.1 — 2026-12-15

- The relay is a program of its own, `kapelle-relay`, which needs no Qt:
  only the C library, for a server with no desktop.
  `data/kapelle-relay.service` runs it as a system service.
  `kapelle --relay` is gone.
- `tools/build-apk.py` builds a signed release APK of the Android app.

## 0.8.0 — 2026-12-15

Every stage of the plan is here.

- Remote access: another Kapelle's window (`kapelle --remote <name>`) or
  the Android app (`android/`) shows and drives this Kapelle's threads,
  several at once, each with its own thread open. Devices pair once with
  a link and its QR code (Settings → Remote access, or `--pair-device`);
  connections are end-to-end encrypted, directly or through a relay
  (`kapelle --relay`) that can't read them.
- Attachments: files picked with the paperclip or dropped on the chat go
  with a message; they are saved under Kapelle's data and the agent is
  told where, and in a project on another machine copied there first.
- Apps with a window on another machine open on a hidden screen there;
  the agent sees it with the new Screenshot tool, and Show me on a job's
  row opens the app on this computer through waypipe. Test says whether
  the machine can have the hidden screen. The other machine needs this
  version for the screen, Screenshot and attachments.

## 0.7.12 — 2026-12-15

- A second Kapelle using the same runtime folder (a test run, a picture)
  no longer takes the running one's socket, which left its agents
  without their `kapelle` tools.
- A history handed to Antigravity leaves room for the user's message:
  agy cuts a long message's end off, the message itself with it.

## 0.7.11 — 2026-12-14

- Secret requests: an agent that needs a password or a token calls
  `request_secret`; a card above the composer asks for it (with the
  focus), and the value goes into a private file in this Kapelle's
  runtime folder, whose path is all the agent gets. Nothing of it reaches
  the chat, the database or the logs; the file goes when the thread
  settles or is deleted, or Kapelle quits. In a project on another
  machine the file is written there, and that machine's Kapelle needs
  this version too.

## 0.7.10 — 2026-12-14

- Notifications: a chat that starts waiting for you, or whose agent ends
  its turn, says so on the desktop, unless you're looking at it. A click
  opens it (in its profile); answering or opening it takes the
  notification away. Plasma's settings turn "Waiting for you" and "Turn
  finished" on or off apiece. A development build needs
  `data/kapelle.notifyrc` in `~/.local/share/knotifications6/`.

## 0.7.9 — 2026-12-14

- In projects on another machine, Antigravity is kept off this computer
  even when Kapelle's hook fails to run: agy let such a call through.
- A job's output streaming in keeps your selection and where you
  scrolled; other jobs starting or ending no longer rebuild its row.
- A project whose machine is gone from the settings shows as on an
  unknown machine, instead of looking like one on this computer.
- The PC's service unit has a random name, so a leftover job's unit
  can't take it.

## 0.7.8 — 2026-12-11

- The text cursor blinks on and off instead of fading, and stays lit after
  ten seconds without typing: a focused field drew the whole window 100
  times a second, now twice a second, and not at all at rest.

## 0.7.7 — 2026-12-11

- The settings by category (General, Chats, Profiles, Machines), listed
  beside the one shown; a machine is a card with its state, Test and a
  menu to edit or remove it; and fewer words where a control says it all.

## 0.7.6 — 2026-12-11

- In projects on another machine Antigravity can use the tools of the MCP
  servers in its own settings again: agy 1.5.26 and later call them
  through a tool of their own, which the stand-in's hook now asks about,
  and read their schemas on this computer, which it now allows.

## 0.7.5 — 2026-12-11

- Antigravity works again in projects on another machine with agy 1.5.26
  and later, which otherwise calls MCP tools through a tool of its own that
  the stand-in's hook refuses: the `kapelle` tools are given to it eager.

## 0.7.4 — 2026-12-11

- A job or a task that ends while the agent works is told of after its
  next tool call, inside the turn, not after it (Claude's sessions). The
  note shows where it came and begins no turn.
- The agent isn't told of a job's end it already read with JobOutput, or
  of a job it stopped, nor of a task whose end task_status or task_wait
  gave it: a note waiting in the queue leaves it out, or goes. For jobs,
  the PC's Kapelle needs this version too.

## 0.7.3 — 2026-12-11

- In the sidebar a project's row has a band of its own and its threads
  are closer together. A provider's line in the usage meter folds its
  limits to that one line, with the fullest of them, and opens them
  again; the limits are named the same way everywhere (`Gemini week`).
- A narrow window no longer cuts the chat off at the right: the pickers
  under the composer give way, and each has an arrow that says it opens.
- The import from T3 Code shows what is ticked: its checkboxes were never
  drawn.
- In a message: tables have quiet lines, a quote has a bar, a task's box
  takes the bullet's place, lines are evenly spaced with `code` in them,
  and the agent's work is as wide as the text. A question's choices say
  what they mean on the button; Stop is beside Queue only.
- An empty sidebar offers "Add project"; waiting for you is one colour in
  the sidebar and the chat; the import's and the folders' lists are
  closer together; a settings row that does something has no arrow.

## 0.7.2 — 2026-12-07

- Generated titles name the conversation instead of answering the
  question in it, keep to 60 characters (cut after a whole word if not),
  and come in the user's language.

## 0.7.1 — 2026-12-04

- Things under way (threads working, tools running, subagents) turn in
  steps, 12 a second, instead of redrawing the whole window at every
  frame of the screen: a fraction of the GPU it took.
- The usage meter gives the time to a reset as `6d 23h` rather than a
  weekday.

## 0.7.0 — 2026-12-04

Subagents across providers are done (stage 4 of the core design).

- Every subagent — a task one agent hands another, or Claude's, Codex's
  or Antigravity's own — is one row in its parent's thread: its agent,
  its state (running, waiting for you, done, failed, stopped) and its
  last tool. Clicking it opens the subagent's own view, with ← back.
- Tasks are no longer listed in the sidebar; their parent shows as
  working or waiting while they are, and the running-work strip lists
  them, with a stop button for tasks.
- A question or approval of a subagent shows in its parent, answerable
  there. Codex's own subagents are seen (their steps and approvals), as
  Codex 0.173 reports them.

## 0.6.7 — 2026-12-04

- Codex and Antigravity work in projects on another machine, as a
  thread's agent and as a task handed to them by any agent. Codex runs
  those threads on an app-server of its own without its shell and patch
  tools, and Kapelle asks about its calls there; Antigravity is kept to
  the `kapelle` tools by a hook Kapelle puts in the stand-in folder.

## 0.6.6 — 2026-12-03

- Subagents across providers: any agent (Claude, Codex, Antigravity) can
  hand a task to any agent and model with the `kapelle` tools `agents`,
  `delegate_task`, `task_status`, `task_wait` and `task_cancel`, keep
  working, wait for it, and is told when it ends. A task is a thread of
  the same project, shown in the sidebar for now; in projects on another
  machine only Claude works yet. The window's part is to come.
- Each run of responses is headed by the agent that wrote it, not always
  "Claude".

## 0.6.5 — 2026-12-02

- Google Antigravity now runs over one shared `agy acp` process (like
  Codex), supporting multiple sessions, Ask/Accept edits/Full access
  modes, slash commands, context usage, images, and `--antigravity` /
  `antigravityPath` config.
- Antigravity models are grouped by base model with a separate Effort
  picker, and the composer picker now selects provider first (with
  Claude, Codex, and Antigravity logos) and model second.
- Antigravity's 5-hour and weekly quota limits appear in the usage meter
  (with a toggle in Settings), and Codex's and Antigravity's limits are
  cached on disk so they show immediately on startup.

## 0.6.4 — 2026-12-02

- Google Antigravity (`agy`) as a third agent: its models in the picker,
  one `agy` process per turn, full access only.
- Codex's limits in the usage meter, a section and a setting for each
  provider; one reading every 3 minutes.

## 0.6.3 — 2026-12-02

- A usage meter at the foot of the sidebar: the Claude plan's 5-hour and
  weekly limits, amber from 90% and red from 97%, every limit (Codex's
  too) on hover. The reading is shared with the Claude Usage Plasma widget
  in `$XDG_RUNTIME_DIR/claude-usage/usage.json`, so the two ask Anthropic
  no more often than one.
- Claude agents are told mid-turn, by a hook, when the 5-hour or weekly
  limit passes 90% and again at 97%, so a long run can end in a clean
  state; agents here are told where the reading is.

## 0.6.2 — 2026-12-01

- The composer shows Markdown as it will look, read by the same parser as
  the sent message: bold, italics, code, headings and links styled, their
  symbols hidden on every line but the one being edited. Kate's Markdown
  colours are gone from it.
- `tools/perf/typing.sh` measures how long a key takes to reach the screen.

## 0.6.1 — 2026-12-01

- Agents are asked to read, search and edit files with their own tools,
  which Kapelle shows (an edit as its diff), not with shell one-liners.

## 0.6.0 — 2026-12-01

- Codex: threads on Codex's models beside Claude's, run on one shared
  `codex app-server` (`--codex <path>` or `codexPath` for another one).
  Imported T3 Codex chats carry on. Not in projects on another machine yet.
- A thread's agent can be changed in the model picker at any time; the new
  one is given the thread's history, each line named by who said it.

## 0.5.9 — 2026-12-01

- An opened file change shows what it changed, the lines taken out red
  and the lines put in green, instead of the tool's JSON. Old chats too.

## 0.5.8 — 2026-12-01

- Opening a file in the reader no longer fills the terminal with
  Kirigami's "Could not create delegate for ToolBarLayout".
- Shorter, plainer descriptions in the settings, on the machines page and
  in the message field.

## 0.5.7 — 2026-12-01

- Text in the chat is selected over its blocks: one drag takes a heading
  and the text under it, code, and whole messages. Double and triple
  clicks, drags by words and paragraphs, Shift and a click, Ctrl+C and the
  middle button's paste work as in a text field.

## 0.5.6 — 2026-11-30

- A project on another PC with a short title keeps its sidebar row
  together: the spare width no longer opens gaps between the tile, the
  title and the PC's name.

## 0.5.5 — 2026-11-30

- Kapelle tells Claude Code it runs in Kapelle (`CLAUDE_CODE_ENTRYPOINT`):
  named `sdk-cli`, its runs counted about twice as much against the
  5-hour limit as the same work in Claude Code's own terminal.

## 0.5.4 — 2026-11-29

- The packages are built anew against a new Qt: after a Qt update,
  `tools/build-arch.py` and `tools/build-deb.py` compile the QML and the
  C++ again instead of packing what the old Qt made.

## 0.5.3 — 2026-11-28

- The reader shows image files as pictures, on this computer and on a PC
  (renders up to 15 MB from there): fitted to the window, zoomed with Ctrl
  and the wheel or Ctrl+/−, Ctrl+0 to fit again; Reload keeps the zoom.
  A click on an image in the chat opens it there.

## 0.5.2 — 2026-11-28

- Projects on another machine, plan 3: the window for them. Settings →
  Machines adds, tests and reconnects a PC; Add project → On PC… picks a
  folder from a list the PC serves; a PC that is away is marked in the
  sidebar and the thread, with Reconnect; a thread's jobs on the PC have
  rows with their output and Stop; the reader opens files on the PC.
- A thread's PC jobs and notes outlive a restart of Kapelle, links close
  when nothing uses them, and quitting says what keeps running on a PC.
- A PC refused because another computer answered can be taken as that
  one ("Use this computer"); `--add-project … --in <profile>`.

## 0.5.1 — 2026-11-27

- `kapelle --add-project PC:/home/me/proj` adds a project on another
  machine from a terminal, until the window can: through the Kapelle
  running on that data, or without a window if none runs.

## 0.5.0 — 2026-11-26

- Projects on another machine, plan 2: a project can live on a PC while
  Claude Code runs here. Its file and shell tools are Kapelle's, run on
  the PC over ssh: reading, editing, searching, commands and background
  jobs, which wake their thread when they end. Stop kills the thread's
  commands there. There is no window for it yet; README says how to add
  such a project by hand.
- A thread with a job's note in it can't be opened by an older Kapelle.

## 0.4.2 — 2026-11-26

- Profiles split the projects into groups, such as work and personal
  (Settings). The sidebar shows one at a time, with a switcher that says
  when a chat in another waits for an answer; a profile tied to a Plasma
  activity is shown when you switch to it. Projects and scratch chats
  move between profiles from their menus.
- The sidebar hides and comes back with the button in the chat's title
  bar or F9, and by itself in a narrow window, where it opens over the
  chat.
- `--profile` is now `--data` (the old name still works).

## 0.4.1 — 2026-11-26

- Import from T3 Code (Settings, or an empty sidebar): T3's chats listed
  by project, the ticked ones brought in as threads with their tool calls,
  subagents' work and attachments, once each; T3's database is only read.
  Claude chats carry on in a copy of their Claude Code session; Codex
  chats are for reading for now.
- A thread's history handed to a new session says so in words that fit
  threads that never had one.

## 0.4.0 — 2026-11-26

- Ctrl+V with an image on the clipboard adds it to the message, shown
  above the text until it is sent. Claude sees it as an image, and the
  thread keeps it; the files are kept under Kapelle's data folder
  (`pasted/`).

## 0.3.2 — 2026-11-26

- A thread where work was done since Kapelle started opens at its newest
  message again, not about a screen up.

## 0.3.1 — 2026-11-26

- Scrolled up in a thread, a round button at the bottom right goes back
  to the newest message.
- The chat's and the reader's scroll bars are always shown and stand out
  from the page.

## 0.3.0 — 2026-11-26

- A "Filter threads…" field at the top of the sidebar (Ctrl+K) narrows it
  to the threads whose title, or project's title, holds every word typed.
- When Claude Code no longer has a thread's conversation (it deletes those
  left for a month), the new session is given the thread's history with
  the message, so the agent carries on knowing what was said.

## 0.2.1 — 2026-11-26

- `/compact` is told in the chat while it runs and when it is done (how many
  tokens were left), and the context meter drops at once.

## 0.2.0 — 2026-11-26

- Scratch chats: chats in no project, each in a folder of its own, under
  Scratch in the sidebar ("New scratch chat" at the top).
- Every package build is newer than the last (`0.2.0+<time>.g<commit>`), so
  installing a rebuild upgrades.

## 0.1.0 — 2026-11-25

- Stage 1, the core: projects, threads with Claude Code, Markdown and
  highlighted code, the composer, the model picker, questions and
  approvals in the chat, the reader.
- A usability pass: who said what, the context meter, slash commands,
  images in the thread, text size, running subagents.
- The chat laid out from the bottom up.
- Remote projects, plan 1: the link between two Kapelles over ssh.
