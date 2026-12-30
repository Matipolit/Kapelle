# Kapelle

A desktop app for working with coding agents, in Rust, its window drawn
with [zax](../zax), a small toolkit for Wayland and Vulkan. It runs the
agent tools already installed on the machine itself
(Claude Code, Codex and Google Antigravity); there is no server to start and nothing to sign up
for, and Kapelle sends nothing anywhere of its own but one question: it
asks Anthropic for your Claude plan's usage, with Claude Code's sign-in,
for the usage meter.

It is built in stages; `docs/superpowers/specs/` has the designs and
`docs/superpowers/plans/` the plans. Every stage of the core design is
here now, the last being remote access (below) with its Android app.

## Running

```sh
cargo run --release -p kapelle
cargo run -p kapelle -- --help        # all options
```

- `--data <name>` keeps separate projects, threads and settings side by
  side (for trying things out on data that doesn't matter). A second
  Kapelle on the same data shows the first and exits. It was called
  `--profile` before profiles grouped projects, and still takes that name.
- `--claude <path>` runs that Claude Code for this start; `--codex <path>`
  that Codex.
- `--headless` runs only the part that runs the agents, with no window,
  until Ctrl+C. Starting Kapelle again on the same data opens a window
  onto it (see "Without a window"); it also takes a project to add
  (`--add-project`, under "A folder on another computer").

### The window

It does no work while nothing changes (measured: no CPU time and no
wake-ups at all in 8 s of a window at rest), and it is a client of the
service like any other. (Until 0.9.5 a second one, drawn with Qt, could be
had with `--qt`; the flag is still taken, and does nothing.) It has:

- **The sidebar**: the profile picker with chats waiting elsewhere, the
  filter (Ctrl+K, Escape clears it; "Include message text" looks in what
  was said, too), what is working, projects in their
  bands with their colours and machines, folding, rename, settle, delete,
  Move to another profile, menus on ⋯ or a right press, questions in a
  dialog; dragged wider or narrower (kept), hidden with F9 or Ctrl+B, a
  drawer over the chat in a narrow window (swiped out from the edge).
- **The chat**: every kind of row, pictures read through the service (from another machine too) and opened in the
  reader, tables, code coloured by `kapelle_core::highlight`, one
  selection across the rows (put in the primary selection, Copy and Copy
  message on a right press), a reply's end mark while it streams, the
  button back to the newest message over a fade, a revealed row scrolled
  to.
- **The composer**: thumbnails of the pictures held, files attached by
  Plasma's or GTK's file dialog or dropped on the chat, a picture pasted
  (Ctrl+V; a clipboard with text pastes its text), `/` commands with their
  argument hints (one that takes none sent by Enter), `@` for the project's
  files, what was typed and not sent kept across restarts, undo, a field's
  menu on a right press, the model picker (compact in a narrow window),
  the context meter, Stop and Send (Queue while the agent works), secret
  cards, the jobs on another machine and the strip of running work.
- **The reader**: Markdown rendered or its source, code with its lines
  numbered, a picture fitted, zoomed (Ctrl and the wheel, Ctrl+=, Ctrl+-)
  and dragged, Mention (Ctrl+M) quoting the lines selected.
- Settings in their categories, Computers, importing T3 Code's chats,
  notifications (over D-Bus, a click opening the thread in its profile),
  profiles that follow Plasma's activity (through `gdbus`), the window's
  title, full screen (F11), and the questions before quitting or
  restarting the service. For pictures, `--shot <file>` saves one of the window and quits;
  `--settings`, `--machines`, `--import-t3` and `--add-on <computer>` open
  it on that page.

Not yet: Plasma's own file dialog through the desktop portal (it asks
`kdialog`, Plasma's dialog all the same, or `zenity`), and turning one
kind of notification off, or changing its sound, in System Settings.

`tools/zax-shot.sh OUT.png` takes a picture of it with made-up threads,
in a KWin with no monitor (zax's `tools/headless.sh`); `SHOT_POKE` drives
it with KWin's fake input.

### Without a window

**Keep running without a window** (Settings → Computers, first card)
installs and enables a systemd user unit, `kapelle.service`
(`kapelle-<data>.service` for other data), that runs `kapelle --headless`
from the start of your session. It takes effect from the next start of
Kapelle; **Restart now** switches over at once when nothing is working.

- With lingering off, the unit stops when you log out; **Turn on** under the
  switch runs `loginctl enable-linger`, after which it runs from the
  computer's start.
- Kapelle's icon then opens a window onto the running service. Closing the
  window leaves the service, its turns and its paired computers running.
  Starting Kapelle again while a window is open shows that window.
- **Quit** (Ctrl+Q) asks whether to only close the window or to stop
  Kapelle on this computer, and says what is working and which paired
  computers use it. Stopped, it stays stopped until the icon is clicked or
  the session starts again.
- After an update, a newer window doesn't open onto the older service. It
  offers to restart it now, when nothing is working, or not now. Packages
  restart nothing by themselves.
- The unit's service takes `PATH` and the rest of its environment from your
  login shell, so it finds `claude`, `codex` and `agy` as a terminal does.
  Each window that opens onto it hands over its session's display, D-Bus
  and ssh-agent variables, for what is started from then on.
- `kapelle --headless` started by hand is met the same way.

### Debian package

Build on Debian or Ubuntu with what is listed under "What it needs", plus
`dpkg-dev` and Python 3, on the release it is for or an older one.

```sh
tools/build-deb.py
sudo apt install ./target/debian/kapelle_<version>_$(dpkg --print-architecture).deb   # the path it printed
```

The build script prints the package path. Each build's version is the
program's, then the build's time and commit (`0.1.0+20261126094112.g11ef0c2`),
so installing a newer build always upgrades. Once installed, open **Kapelle**
from the Plasma application launcher or run `kapelle` from a terminal.

On x86-64 the packages are compiled for x86-64-v3 (AVX2: Intel Core since
2013, AMD since 2015). The Debian package refuses to install on an older
processor, the Arch one warns. `cargo build --release -p kapelle` makes a
program that runs on any.

### Arch Linux package

The same, on Arch, with `base-devel` for `makepkg`.

```sh
tools/build-arch.py
sudo pacman -U target/arch/kapelle-<version>-1-$(uname -m).pkg.tar.zst   # the path it printed
```

## What works

- **Notifications** (the desktop's) when a thread starts
  waiting for your answer or approval ("Waiting for you") and when its
  agent ends its turn ("Turn finished"), unless it is the thread open in
  the window while the window is in front. The title is the thread's, the
  text what it waits on or the start of the reply; clicking one opens the
  thread. Only your own threads notify, not their subagents. It goes away
  when you open the thread or the thread stops waiting.
- **Projects** are folders: add one, rename it, remove it (nothing in the
  folder is touched). Each has a letter tile in its own colour (Change
  colour in its menu), which working threads carry too, with the project's
  name under theirs.
- **Threads** with Claude Code: replies stream in, tool calls are one row
  each that opens to what it did (a command, a diff, a search's links, any
  other tool's values by name; Copy as JSON has it as it was), a subagent is one row (see
  Subagents below), a running turn can be stopped, any earlier thread can be
  carried on. A message sent while the agent is busy waits its turn; after
  a stop or a failure it is held until you say what becomes of it.
  When Claude Code no longer has a thread's conversation (it deletes
  those left for a month), the new session is given the thread's history
  with your message, so the agent carries on knowing what was said.
- **Codex** threads too, picked in the model picker under Codex: Kapelle
  runs one `codex app-server` for all of them, closed once none has been
  used for the idle time. Its models and efforts are Codex's own; it gets
  the project's `CLAUDE.md` when there is no `AGENTS.md`; Full access and
  Ask are its permission modes. Sign in with `codex login` first. In a
  project on another machine it runs on an `app-server` of its own, its
  shell left out, with the `kapelle` tools in its place. A thread can
  change agent in the model picker at any time; the next message gives the
  new one the thread's history.
- **Antigravity** (`agy`) threads too, under Antigravity in the picker:
  Kapelle runs one `agy acp` for all of them, as for Codex, with Ask,
  Accept edits and Full access. In a project on another machine, a hook
  Kapelle puts in the stand-in folder (`kapelle --agy-hook`) turns its own
  file and shell tools down, so it uses the `kapelle` ones.
- **Tasks across agents:** an agent can hand a task to another agent, or
  to its own with another model or effort, through the `kapelle` tools
  Kapelle gives every session (`agents`, `delegate_task`, `task_status`,
  `task_wait`, `task_cancel`). The task runs as a thread of its own in the
  same project and folder, in the same permission mode; it runs by itself
  while the agent that gave it works on, and that agent is told when it
  ends, with its result; Kapelle ties that agent's row of the call to the
  task. Any agent can hand a task to any agent, in projects on this
  computer and on another machine alike. Until the window has its part, a
  task shows in the sidebar as a thread of its project.
- **Secrets:** an agent that needs a password or a token (sudo, ssh to a
  box with no key, a router login) calls the `kapelle` tool
  `request_secret` instead of asking you to paste it in the chat. A card
  appears above the message field with what it is and why; you type the
  value into a hidden field and press Give (or Refuse), and the thread
  counts as waiting for you meanwhile. The value goes into a file only you
  can read, in `$XDG_RUNTIME_DIR/kapelle/default/secrets/` (with
  `--data <name>`, `kapelle/<name>/secrets/`; memory, not disk; no runtime
  folder, no secrets), and the agent is told the file's path, never
  the value: it is not in the chat, the database, the logs or the history a
  new session gets. The file is deleted when the thread settles or is
  deleted, and when Kapelle quits. When Kapelle restarts itself (after an
  update, or Restart now) the files stay, as the thread goes on: the
  Kapelle that starts keeps those of threads not settled and deletes the
  rest, what a crash left included. For a project on another machine the
  file is written there, and deleted there likewise; one left when Kapelle
  quit without reaching that machine goes when Kapelle's service there
  ends. When the thread moves to another computer, or its project's folder
  does, the value goes along, into a new file there, and the agent is told
  where; one that can't (that computer is off, or its Kapelle too old) is
  named in the chat. An unanswered request ends after 30 minutes.
- **Usage**: a meter at the foot of the sidebar shows how much of the
  Claude plan's 5-hour and weekly limits is used, every limit on hover
  (Codex's too, once it said them). It turns amber at 90% and red at 97%.
  The reading is the one `/usage` shows, fetched every 3 minutes (every
  minute past 90%) into `$XDG_RUNTIME_DIR/claude-usage/usage.json`, a file
  the Claude Usage Plasma widget shares: whichever of the two finds it due
  fetches it, so together they ask no more often than one. Claude agents
  are told, in the middle of a turn, when a limit passes 90% and again at
  97%, so a long run can finish in a clean state; otherwise they hear
  nothing of it.
- **Profiles** split the projects into groups, such as work and personal
  (Settings). The sidebar shows one profile at a time; the switcher at its
  top shows another, and says when a chat in one not shown waits for an
  answer. A profile tied to a Plasma activity is shown when you switch to
  that activity, so work chats come up at work and personal ones at home.
  A project moves to another profile from its menu, a scratch chat from
  its own; projects in no other profile are in the first. Each profile
  keeps the thread it had open. With one profile or none, nothing changes.
- **Scratch chats** belong to no project: New scratch chat at the top of
  the sidebar starts one, and each runs in a folder of its own under
  Kapelle's data folder (`scratch/<date>-<first words>-<id>`), kept when
  the chat is deleted. They are listed under Scratch.
- **Reading a thread:** a stripe in the accent colour down each of your
  messages (the agent's have none), and a line with the time where each
  turn begins. What the agent did on the way (thinking, tool calls, what
  it said in between) sits on a sunken panel; its answer is outside it.
  Beside Send, how full the model's context is.
- **Subagents:** every subagent is one row in its parent's thread, whether
  it is the agent's own (Claude's Agent tool, Codex's subagents,
  Antigravity's) or a task one agent handed to another through Kapelle.
  The row says how it is (running, waiting for you, done, failed or
  stopped), its agent and the tool it used last; what an agent's own
  subagent asks you is asked under its row too. A click opens its own
  view: its prompt, then its work, laid out as a thread, then its answer,
  with ← back to the parent above it. Tasks handed between agents
  are threads of their own but are not listed in the sidebar; their parent
  shows as working, or waiting for you, while they are. The subagents and
  tasks still running are listed above the composer until they end; a
  click opens one, and a task can be stopped there. An agent's own
  subagent's view is read-only (it takes no messages); a task's is a
  thread you can write in. What the view shows depends on the agent:
  Claude's and Codex's subagents show their steps, Antigravity's only the
  prompt, as agy reports nothing more (their answer is in its reply).
  The views, the strip, back and stop have been checked in the running
  app as well as by Kapelle's tests.
- **Pasting images:** Ctrl+V with an image on the clipboard adds it to
  the message, shown above the text until it is sent (× takes it out).
  Claude sees it as an image, and the thread keeps it; the files are kept
  under Kapelle's data folder (`pasted/`).
- **Attaching files:** the paperclip under the composer picks files, and
  files dropped on the chat or the composer are attached too. An image
  goes as a pasted one; any other file shows above the text as a chip
  (name, size, × takes it out) and, once sent, under the message (a click
  opens it). Files are kept under Kapelle's data folder
  (`attached/<thread>/`, deleted with the thread), and the agent is told
  their paths, names and sizes and reads them with its own tools; their
  contents aren't put in the message. In a project on another machine
  each file is first copied to that machine (into its Kapelle's
  `attached/` folder), and the agent is told where it is there; that copy
  goes with the thread too, once that machine can be reached. A PC
  whose Kapelle predates attachments can't take them (the agent is told
  the file isn't available, and why). At most 10 MiB a file, so one fits
  in a message over the link; a message holds about 14 MiB of images and
  files together.
- **Importing from T3 Code:** Import from T3 Code… in Settings (or on an
  empty sidebar) lists T3's chats by project; the ticked ones come in as
  threads, with their tool calls, subagents' work and attachments, once
  each. T3's database is only read. A Claude chat carries on from where
  T3 left it, in a copy of its Claude Code session; a Codex chat in a
  fork of its Codex thread.
- **Drafts:** what was typed and attached and not sent is kept for each
  thread, on the disk a second after the last change (`drafts/` beside
  `ui.json`, readable by you alone), and is there again after a restart, a
  crash too; for a project's new thread, "+" brings it back. It goes when
  the message is sent or the thread deleted. The phone keeps its own while
  the app runs.
- **Naming a file:** `@` at the start of a word in the composer offers the
  project's files and folders, on another computer too (its Kapelle must be
  0.11.3 or later); the one taken is written `@src/main.rs`, or
  `@"my notes.md"` with a space. What is hidden or ignored by git isn't
  offered. Claude Code puts the file's text in by itself, the others read it.
- **Searching:** the sidebar's filter knows titles; with "Include message
  text" under it, it also finds the threads in which one message of yours or
  of the agent's holds every word, with a line of it, and a click opens the
  thread there. Tool output, reasoning and subagents aren't searched. Each
  paired computer searches its own threads (from 0.11.3 on).
- **Slash commands:** a message starting with `/` offers the commands and
  skills the thread's agent takes in that project, and runs them. `/model`,
  `/effort`, `/clear` (a new thread) and `/rename` are carried out by
  Kapelle itself.
- **Images** that an agent puts in its Markdown are shown in the thread
  (agents are told they can), and a click opens one in the reader; images
  on the web stay links.
- **The sidebar** hides and comes back with the button at the left of the
  chat's title bar, or F9; in a window too narrow for it and a chat it
  hides by itself and opens over the chat. While it is away, the button
  counts the chats waiting for an answer.
- **Text size** for the chat, the composer and the reader (Settings).
- **Colours:** Kapelle's own palette (Swiss Signal: greys and a vermilion
  accent, light or dark as Plasma is), or Plasma's colour scheme with Use
  Plasma colours (Settings), taken when the window opens again.
- **Working, active, settled:** what is working is listed on top; a thread
  settles when you settle it or after 7 days left alone, and a message
  wakes it.
- **Markdown** with its code highlighted; the composer takes Markdown and colours it as you type.
- **The model, its effort and the permission mode** are picked under the
  composer, per thread. A new thread starts with the Default model of
  Settings → Chats (its agent, model and effort), of the computer its agent
  runs on.
- **Questions and permission prompts** from an agent are answered in the
  chat.
- **Review edits**, the eye beside the permission mode, holds each of
  the agent's edits to the project's files until you have seen it, in Full
  access too; commands, reads and edits elsewhere run as before. It works
  with Claude, Codex and Antigravity, in projects here, on another computer
  and with an invisible screen. It is kept with the thread and can be
  switched in the middle of a turn: it counts from the next edit, or, for
  Codex and Antigravity in a project here, from your next message. A card shows the diff: Accept it, Reject it (with why,
  if you like), or press Edit and the file opens in the card with the
  change in it, to be changed as you please; what you accept is what lands
  (Ctrl+Enter), and the agent is told that you changed it and builds on that.
  Accept the rest of this turn lets the others through until the agent is
  done or you write again. If the file changed on the disk while the card
  waited, nothing is written over: what you typed is kept, and the agent's
  change can be put on the file as it is now. A Codex patch of several files
  has a card for each, and nothing of it lands until you have answered them
  all. A file that isn't UTF-8 text
  with one kind of line ending, or a notebook, can only be accepted or
  rejected, and what a shell command writes isn't held. A task the agent
  hands to another is reviewed as well.
- **Titles** are written by a model you choose (Settings), can be typed
  over, and regenerated.
- **The reader:** a file an agent mentions opens over the whole window, a
  Markdown file rendered, an image as a picture, anything else as source
  with numbered lines; on this computer or on a PC alike. A passage
  selected there is quoted into your message with Mention (Ctrl+M). An
  image fits the window until zoomed with Ctrl and the wheel or Ctrl+/−
  (Ctrl+0 fits it again), and Reload shows it as it is now, as zoomed.
  F11 gives the window the whole screen.

- **Remote access:** another Kapelle's window, or the Android app
  (`android/`), shows and drives this Kapelle's threads; the agents keep
  running here. See "Remote access" below.

## Settings without a screen

`~/.config/kapelle/config.json` (for other data, `--data <name>`:
`~/.config/kapelle/profiles/<name>/config.json`). Missing keys take these
defaults:

```json
{
  "claudePath": null,
  "autoSettleDays": 7,
  "idleCloseMinutes": 10,
  "defaultModel": { "provider": "claude", "model": "default", "options": { "effort": "high" } },
  "defaultPermissionMode": "fullAccess",
  "titleModel": { "provider": "claude", "model": "haiku", "options": {} },
  "textSize": null,
  "profiles": []
}
```

`claudePath`: `null` means `claude` on `PATH`. `autoSettleDays`: 0 turns
settling by inactivity off. `idleCloseMinutes`: how long an agent's process
is kept with nothing to do (each is 150–200 MB; a closed one comes back
when you send the next message). `titleModel`: `null` for the first line of
your first message. `textSize`: the chat's text size in points, 7 to 24;
`null` for the system's. `profiles`: `[{ "id", "name", "activity" }]`, the
activity being Plasma's id for it (Settings sets them).

What the window keeps for itself (folds, the sidebar, the profile shown)
is in `ui.json` beside the config, and messages not sent yet in `drafts/`.

The data is in `~/.local/share/kapelle/kapelle.sqlite`.

## Several computers

**Add project** asks two things once another computer is known: where the
folder is, and where the agent runs.

| Folder | Agent | Usage | Threads live | In the sidebar |
|---|---|---|---|---|
| here | here | this computer's | here | under This computer |
| on PC | here | this computer's | here | under This computer, marked "files on PC" |
| on PC | on PC | the PC's | on the PC, which keeps working while this computer is off | in PC's own section |

What a computer doesn't allow, or can't be asked for now, is greyed with
why. With no other computer it is a folder picker, as before.

**Sections:** the sidebar has one for each paired computer that has
projects shown here, under this computer's own. Its header says whether
the computer is reached (Retry when not, and its projects greyed), its
usage on hover, and leads to **Show projects…**, which lists the projects
that computer has with a switch each; Settings → Computers has the same on
its row. What is shown is this window's choice, kept in `ui.json` with the
profile each is listed in. The window holds a connection to each such
computer; its threads are opened, answered and told of here as this
computer's are, with its agents and accounts, and Working lists every
section's. A computer that goes away says so in its open thread, which
opens again by itself once it is back.

**Where it runs…** in a project's menu changes both answers later. Moving
the folder points the project at one that is already there (a clone, a
synced folder: Kapelle copies no files); its threads stay. Moving the
agent takes every thread along, with its tasks, the messages waiting in it
and the files its messages link to, one thread after another, and the
project is listed under its new computer. Either way each thread's next
message starts a new session, given the thread's history. What works has
to be stopped first, or waited for. A move that is cut (the PC went away)
leaves each thread on one side; asking for it again moves the rest. Both
computers need Kapelle 0.11, and a paired one has to let this one add
projects.

**A project on the PC** added from here opens its programs on an invisible
screen there and runs its commands as jobs, as a "files on PC" project
does (below): it runs through the PC's own machine service. At any
computer, a project's menu has "Open its programs on an invisible screen"
to have that for a project of its own, or not.

**Show me** on a job's row runs its command again on the computer it is on,
with its window on the one you sit at: through waypipe, over a paired
connection of its own (`access::stream`), or through waypipe's ssh to a
computer known only that way. A window on another Kapelle (`--remote`)
shows it where you sit as well, not on that computer.

## A folder on another computer

A project's folder can be on another computer than its agent. The agent, Claude Code, Codex or
Antigravity, runs here, but its file and shell tools are Kapelle's
`kapelle` tools, which read, edit, search and run commands on that
machine. Every agent there is given the project's `CLAUDE.md` files (and
`CLAUDE.local.md`), read from that machine, and only those: an `AGENTS.md`
there isn't read, not even by Codex. A command that runs long goes on
there as a job, with its own row in the thread (its output, Show me, a
Stop), and when it ends the agent is told and carries on, even if Kapelle
was closed meanwhile.

A program with a window that the agent runs there opens on an invisible
screen of the project's on that machine (a KWin with no monitor, started
when the first program connects). The agent's Screenshot tool shows it the
screen or its active window, and with ScreenInput it clicks, types, scrolls
and presses keys there, never on anyone's desktop. In Ask and Accept edits,
ScreenInput asks first, as a command does.

Settings → Computers → Add a computer over ssh adds the machine: a name, its ssh destination (a host
from `~/.ssh/config`, or `user@host`), and which data to use there. Test
connects and says what answered: Kapelle's version, the machine's system
and id, whether lingering is on, whether waypipe is on both computers,
and whether the invisible screen can be had there. Then Add project, in the sidebar,
has it among the folder's computers, and lists its folders to pick from;
`kapelle --add-project PC:/home/me/proj [--in <profile>]` does the same from
a terminal. The window says when a machine is disconnected, in the sidebar
and the thread, and the reader opens files from there.

**Without ssh:** a paired computer (Settings → Computers) that turns on
"Use files and run commands" for this one holds projects' folders the same
way, with no ssh: it appears as a computer to add projects on, reached
over the paired connection, directly or through the relay. That connection
says hello `for: work`, and the other Kapelle pipes it to its own service
(`kapelle --serve` without ssh), starting it if need be. A computer that
is also reached over ssh tries the paired way first and ssh after.

What the other machine needs:

- **Kapelle installed**, from the same version: `tools/build-arch.py` or
  `tools/build-deb.py` on that machine builds a package. Kapelle never
  installs itself there.
- **ssh key login with an agent**: Kapelle runs ssh without a terminal and
  never asks for a password.
- **Lingering** (`loginctl enable-linger`) to keep working while nobody is
  logged in. Without it the service and its jobs end when the last session
  does; Test says `Lingering: off` in that case.
- For programs with a window: `kwin_wayland`, `dbus-run-session`,
  `Xwayland` and `spectacle` there (Plasma has them), and `waypipe` on both
  computers for Show me. Without the invisible screen, windows open on
  that machine's desktop.

Machines are kept in `config.json` too, which can be written by hand:

```json
{
  "machines": [{ "name": "PC", "ssh": "rtx", "profile": "<data there>" }],
  "sshCommand": "ssh"
}
```

`profile` is optional; `sshCommand` (only in the file) runs another program
in place of `ssh`. Kapelle fills in the machine's `id` once it has answered.
`kapelle --check-machine <ssh destination>` tests a machine from a terminal,
with no window or display on either side.

`docs/remote-projects.md` is the guide to setting up a PC and working on
it.

## Remote access

Settings → Computers holds it, with the computers over ssh, on one page.
Off until "Let paired devices and computers in" turns it on. Then this Kapelle (the
**host**) takes connections from paired devices: directly, on the address
given (`0.0.0.0:47100` by default; on a LAN or Tailscale), and through a
**relay** if one is given. Everything between a device and the host is
end-to-end encrypted (Noise XX, X25519 and ChaCha20-Poly1305) with keys
pinned at pairing; the relay only joins the two connections and copies
bytes it can't read.

- **Pairing:** Pair a phone or computer shows a link, `kapelle://pair?…`,
  and its QR code, good for one device for 10 minutes. On the phone, open
  the link or paste it into the app; on another Kapelle, paste it under
  Add a computer by link (or `kapelle --pair '<link>'`). A host with no
  window prints one with `kapelle --pair-device`. Every paired phone and
  computer is one row, with Remove, which also cuts a connected one off.
  Pairing works both ways at once: the computer that took the link lists
  the other too, which may do nothing there until switched on, and a
  Kapelle that takes connections itself tells the host how to reach it.
  Each row says which Kapelle that computer runs and what it lets this one
  do there, asked again at start and whenever the page opens; and how many
  jobs it started are running here, with Stop them: a switch turned off, or
  the computer removed, ends its connections, not its jobs.
- **What a paired device may do** is three switches on its row: **See and
  steer threads** (a phone's; without it a device isn't let in), **Use
  files and run commands** (projects whose folder is here and whose agent
  is there; the reader opens files anywhere, not only in a project's
  folders and what was sent with messages; Show me of any command) and **Add projects (this computer's usage)**
  (add, rename, colour and remove projects and profiles). A new device
  gets steer and add projects unless the pairing card said otherwise; a
  device paired before 0.8.15 keeps those two. Settings, pairing, the
  switches, computers and quitting are never a paired device's, whatever
  its switches. Steering is not a wall: a device that may steer a thread
  in Full access mode can have its agent run any command.
- **A window on another Kapelle:** Open on its row, or
  `kapelle --remote <name>`: the host's projects and threads in a window
  of their own, everything done there done on the host. It says when it
  isn't connected and reconnects by itself; a message sent meanwhile comes
  back to the composer.
- **The relay:** `kapelle-relay`, a program of its own with no window (it
  needs only the C library), for a server both can reach. Build it with
  `cargo build --release -p kapelle-relay` and copy
  `target/release/kapelle-relay` there; it listens on `0.0.0.0:47101` unless
  given `--listen`, and keeps its key in `--key <file>`.
  `data/kapelle-relay.service` runs it as a system service (the file says
  how to install it). Give the host its address
  (`relay.example.org:47101`); devices learn it from the pairing link.
  With `--password-file <file>` the relay registers only the hosts that
  know the password in that file, so nobody else uses it: give the same
  one under Relay password. Phones and other clients need none; they
  reach only hosts that are registered. The password itself never
  travels: the host sends a keyed hash of its handshake with the relay.
- **Headless:** `kapelle --headless` serves devices too (see "Without a
  window").
- Several devices at once, beside the host's own window, each with its own
  thread open.

In `config.json`:

```json
{
  "remoteAccess": { "enabled": true, "listen": "0.0.0.0:47100", "relay": null, "relayPassword": null,
    "devices": [{ "name": "Pixel", "key": "<64 hex digits>", "may": { "steer": true, "files": false, "projects": true } }] },
  "remoteHosts": []
}
```

The design, with the protocol, is
`docs/superpowers/specs/2026-12-15-kapelle-remote-access-design.md`;
`android/README.md` builds and installs the app. Clients that speak it
(the app, another Kapelle) switch to kwire after the welcome
(`docs/kwire.md`): patches against what the other side has, a binary
encoding and one deflate stream, about 0.6% of the JSON during a turn. A
connection that breaks goes on where it was, for 10 minutes: only what was on
its way goes again, and a message sent as it broke arrives once. The app is
sent what a tool was given and answered, and a subagent's steps, only as
their row is unfolded. A connection for a project's files and commands is one
deflate stream each way, about a third of what it carries.

## What it needs

To build: Rust, zax checked out beside this folder (`../zax`), and the
development files of fontconfig and xkbcommon (Debian/Ubuntu:
`pkg-config libfontconfig-dev libxkbcommon-dev`).

To run: Wayland, a Vulkan driver, and `claude` on `PATH`, logged in.
`gdbus` tells it Plasma's activity, `kdialog` or `zenity` picks files, and
`waypipe` shows a program that runs on another computer.

Linux only for now.

## Developing

### Where things are

Kapelle is one actor, the **service**, that owns every thread and runs the
agents; windows and phones are clients of it. They speak `Command`s and
`Event`s (`crates/core/src/protocol.rs`, JSON), the same in-process, over
remote access, and from the Android app.

```
crates/core/src/            everything but the window (kapelle-core)
  protocol.rs, model.rs     what the service and its clients say, and the stored data
  service/                  the actor: mod.rs has its loop, deadlines and command table;
                            each file adds one concern (turns, queue, tasks, machines, …)
  agent/                    the agents: the `Adapter` trait (mod.rs), what every agent is
                            told (prompt.rs), one shared JSON-RPC process (rpc.rs) that
                            codex/ and antigravity/ each speak as a `Dialect`, claude/
  window/                   what a window shows, without a window: chat rows, sidebar
                            rows, reader rows, what is kept in ui.json, the other
                            computers it shows (computers.rs), Add project's choices and
                            a project moved between computers (moving.rs), the files
                            `@` may mean (mention.rs)
  search.rs, listing.rs     what was said, searched; a project's files, listed
  machine/                  the machine service, which runs a project's commands and
                            files on the computer its folder is on (server/, tools/),
                            and the link to it, over ssh or a paired connection
  access/                   reaching this Kapelle from a phone or another Kapelle:
                            pairing, the relay, host and client, Show me's stream
  mcp/                      the `kapelle` MCP server the agents call
  store.rs, config.rs       the database and the settings file
crates/app/src/             the window and the command line (kapelle)
  main.rs, windowless.rs    the flags; the modes that run without a window
  shared/                   the window's logic that needs no drawing: how it starts,
                            what it holds for a message, drafts, what it hears of threads
  images.rs                 images attached or pasted, read, shrunk and encoded
  zwin/                     the window: state.rs (what it knows, in signals: `Shown`),
                            then a file a part (sidebar, chat, composer, top, reader,
                            settings, …)
crates/text/                what the window and the Android app both make of text, written once
                            (kapelle-text): Markdown (markdown.rs, rich.rs for the app), diffs
                            (change.rs), code's colours (highlight.rs), a tool call in parts
                            (call.rs) and its title (title.rs), what a message brought with
                            it (brought.rs), how much is shown (cut.rs), short names (short.rs)
crates/wire/                the connection to another Kapelle, for the window and the Android app
                            (kapelle-wire): keys, pairing links (link.rs), dialling and the
                            greeting (client.rs), Noise (noise.rs), and kwire, the compact
                            codec after the welcome, whose conversation outlives its
                            connection (steady.rs)
crates/relay/               kapelle-relay, the relay for remote access
crates/android/             kapelle-android: kapelle-text and kapelle-wire for the Android app,
                            over JNI
android/                    the Android client
```

In the code, a "machine" is where a project's commands and files are,
through its machine service (this computer's own too, for a project with
an invisible screen); a "computer" is a paired one whose projects the
window shows; "remote access" is reaching this Kapelle from elsewhere.
What the user reads says "computer" for all of them (a test checks).

```sh
cargo test --workspace          # no test runs the real claude
tools/zax-shot.sh out.png       # a picture of the window with made-up threads
SHOT_PC=away tools/zax-shot.sh out.png   # a thread on a PC that is away, with jobs running there
SHOT_PC=paired tools/zax-shot.sh out.png # a second Kapelle, paired, with its section here
tools/perf/measure.sh           # what it costs; see PERF_LEDGER.md
```

After Claude Code updates:

```sh
tools/check-claude.sh                                                # its flags and model list; free
KAPELLE_LIVE=1 cargo test -p kapelle-core --test integration live:: -- --ignored   # a real turn on Haiku; about a cent
KAPELLE_LIVE=1 cargo test -p kapelle --test integration machine_live:: -- --ignored # a project on a "PC" (this computer); a few cents
tools/probe_claude.py                                                # the behaviours behind the recorded fixtures; a few cents
```

Against a real PC, `machine_live` takes `KAPELLE_LIVE_SSH=<ssh destination>`;
NOTES.md ("The tools against the real PC") has the development build and
the ssh wrapper it uses there.

`NOTES.md` has what was learned on the way, `PERF_LEDGER.md` what it costs.
