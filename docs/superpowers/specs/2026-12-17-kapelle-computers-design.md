# Kapelle: computers

Date: 2026-12-17 · Status: built, 0.8.15 to 0.11.0 (stage 7 as measured:
no kwire2, the work connection deflated); approved by the user, with changing a
project's arrangement added to the first version. What the user decided is
said as decided; the calls marked *(my call)* were made while writing and
are theirs to change.

## Intent

Kapelle has two ways of involving another computer, built at different
times, set up in two places in Settings, and confusing side by side:

- **Machines**: a project's files and commands are on another computer,
  reached over ssh; its agent runs here.
- **Other Kapelles** (under Remote access): a window on another Kapelle,
  everything of which runs there; reached by pairing, directly or through
  the relay.

Under both there is one idea: *for each project, which computer does which
part of the work*. This design makes that idea the feature. Computers are
paired once, the same way a phone is; a project says where its folder is
and where its agent runs; a paired key is allowed exactly what its owner
switched on; and a Kapelle can keep running with no window, so that a
computer nobody sits at can do the work. ssh is no longer needed, and
everything works through the relay too. ssh stays as one more way to reach
a computer, for now.

It is for one person working across a laptop, a PC and a phone, who wants
the least setup and never to think about which mechanism is in use.

## Words

- **Computer**: a machine running Kapelle that this one is paired with.
  The UI says "computer" for all of them and "this computer" for the one
  you sit at. (A phone or a watch is a **device**: it only steers.)
- **Paired key**: what pairing leaves on each side: the other's public key,
  with what it may do here.
- **Folder's computer** and **agent's computer**: the two things a project
  says.
- **Service**: the part of Kapelle that runs threads and agents; with a
  window in the same process today, or alone (`--headless`).

## Goals

- **One page, Settings → Computers,** replaces Machines and Remote access.
- **A project answers two questions when it is added:** where is the
  folder, and where does the agent run. Three arrangements come of it:

  | Folder | Agent | Usage | Threads live | Today |
  |---|---|---|---|---|
  | here | here | this computer's | here | a local project |
  | on PC | here | this computer's | here | Machines |
  | on PC | on PC | the PC's | on the PC | new |

  A thread lives where its agent runs *(the user's decision)*. A folder
  here with its agent elsewhere isn't offered.
- **A project's arrangement can be changed after it is added** *(the
  user's decision)*: its folder moved to another computer's copy, or its
  agent moved to the folder's computer and back. When the agent moves, the
  project's threads move with it.
- **A project "on PC" is equal from the start** *(the user's decision)*:
  it has what a "files on PC" project has today: long jobs with their own
  row that outlive Kapelle, the invisible screen for programs with a
  window, the Screenshot tool, and Show me on the computer you sit at. A
  PC with nobody logged in is the main reason to put a project there.
- **The sidebar has a section per computer** *(the user's choice)*: a
  section holds the projects whose threads live on that computer.
- **Every paired key has three switches** *(the user's choice)* for what
  it may do on the computer that holds them; off by default beyond what a
  phone needs.
- **Kapelle can keep running without a window**, as a service that starts
  with the system. Opening Kapelle where it already runs **opens a window
  onto it** *(the user's choice)*: nothing is stopped, no question asked.
- **No ssh needed.** Files, commands, jobs and Show me travel over the
  paired connection, directly when the computers can reach each other and
  through the relay when not.
- **Each screen talks to each computer itself** *(the user's choice)*:
  the window and the phone hold one connection per computer. A project on
  the PC stays reachable from the phone while the laptop is off.
- What works today keeps working through the change: ssh machines, paired
  phones, `--remote`, `--headless`.

## Non-goals

- Copying a project's files between computers. Changing where a folder
  is points the project at a copy that is already there (a clone, a
  synced folder); Kapelle copies no files.
- Carrying an agent's own session between computers. A thread that moves
  goes on with its history handed to the agent, as when a session is lost.
- A computer passing another's projects along to a phone paired only with
  it. Each screen pairs with each computer it wants to see. Later, a
  computer may show another's pairing link to make that one step.
- Installing or updating Kapelle on another computer. As today, it must be
  installed there, and both must speak the same version of what they use.
- Accounts, a cloud, or a relay that sees anything.
- Removing ssh. It stays until the paired way has proved itself.

## Anti-goals

- **A paired key that can widen what it may do.** Settings, pairing and
  the switches change only at the computer itself.
- **Two Kapelles writing the same data.** One service per data, always.
- **A turn lost because a window opened or closed.**
- **An upgrade that silently lets a key do more** than it could before.
- **A user who has to know which mechanism is in use.** The words "machine"
  and "remote" don't appear in the UI; a row says how a computer is
  reached only as a detail.

## What is there today, that this builds on

- The PC side of Machines is already a process of its own
  (`kapelle --remote-service`, started on demand by `kapelle --serve`,
  which ssh runs and which only copies bytes to
  `$XDG_RUNTIME_DIR/kapelle/<data>/remote.sock`). It keeps its own state
  (`remote.sqlite`, job logs), runs beside a normal Kapelle on the same
  data, and outlives connections. Anything that can copy bytes to that
  socket can stand in for ssh.
- The window already runs as a client: `--remote <name>` feeds the same
  window code from a connection (`Backing::Remote` in `ui/bridge.rs`)
  instead of a service in its own process.
- A paired key may send every command but Shutdown
  (`Service::command_from`), settings included.
- One instance per data: a second Kapelle hands the first a request and
  exits. If the first is `--headless`, nothing shows: a dead end.
- kwire (`docs/kwire.md`) is the codec after the welcome; a remote client
  can open a thread a part at a time (`OpenThreadEnd`, `ReadItems`).

## Approaches

Where the PC's section of the sidebar comes from:

1. **Each screen connects to each computer.** A section is a connection.
   Every Kapelle serves only its own projects. The phone reaches the PC's
   projects with the laptop off; it must be paired with the PC too, and
   the Android app must hold several computers at once.
2. **This computer passes the PC's projects along.** Screens pair once;
   but the PC's projects vanish from the phone when the laptop sleeps,
   which is when a project on the PC matters most, and every Kapelle
   becomes a forwarder of others' threads.
3. **Both.** Most convenient, most to build; possible later on top of 1.

**Chosen: 1**, by the user: it matches the sidebar's sections, keeps each
Kapelle responsible for its own threads, and keeps the PC reachable.

How a window meets a service already running without one:

- **The window opens onto it** (chosen): a view of the running service.
- Ask whether to open its window or stop it and start anew.
- Take over: close the service so the window's own can start (what the
  user first described; cuts whatever is running).

## The UX

### Pairing

One link, as today. The computer that will be **used** shows it; the one
that will **use** it takes it.

- On the PC: Settings → Computers → **Pair a phone or computer…** shows the
  link and its QR code, good once, for 10 minutes, with the three switches
  for what the new key may do, preset for a phone (steer on, the rest off)
  *(my call)*.
- On the laptop: **Add a computer by link…** takes it. The PC then appears
  in the laptop's list, and the laptop in the PC's.
- For the PC to use the laptop as well, no second link: on the laptop the
  PC's row has its own three switches, all off until turned on.
- `kapelle --pair-device` and `kapelle --pair <link>` stay, for computers
  with no screen.

### Settings → Computers

```
┌ This computer · laptop ─────────────────────────── window open ┐
│ Let paired devices and computers in                      [on]  │
│ Keep running without a window                            [off] │
│   Starts with the system; closing the window leaves it going.  │
│ Reached at 192.168.1.20:47100 · relay relay.example.org:47101  │
└────────────────────────────────────────────────────────────────┘
PAIRED
┌ ● PC ─────────────────────── computer · directly · Kapelle 0.9 ┐
│ It lets this computer: use its files and commands · add        │
│ projects there                                                 │
│ PC may, on this computer                                       │
│   See and steer threads                                  [off] │
│   Use files and run commands                             [off] │
│   Add projects (this computer's usage)                   [off] │
│                                         Show projects…  Remove │
└────────────────────────────────────────────────────────────────┘
┌ ● Phone ──────────────────────────── phone · through the relay ┐
│ Phone may, on this computer                                    │
│   See and steer threads                                  [on]  │
│   Use files and run commands                             [off] │
│   Add projects (this computer's usage)                   [on]  │
└────────────────────────────────────────────────────────────────┘
┌ ○ Server ─────────────────────────── computer · over ssh (rtx) ┐
│ Files and commands there, through ssh.                    Test │
└────────────────────────────────────────────────────────────────┘
[ Pair a phone or computer… ]  [ Add a computer by link… ]
[ Add a computer over ssh… ]
```

- A row's dot and detail say how it is reached now: directly, through the
  relay, over ssh, or not reachable (with Retry).
- "It lets this computer: …" is read-only: what the *other* side switched
  on for this one. Nothing switched on there: "It lets this computer do
  nothing yet; turn it on there."
- The relay's address and password, this computer's key, and the listen
  address fold under the first card ("Reaching this computer") *(my
  call)*: set once, rarely looked at.
- A version that can't work with this one says so on the row: "PC runs
  Kapelle 0.8.14; update it to work there."
- **One computer, one row** *(my call)*: a computer reached over ssh and a
  paired Kapelle are the same row when they are the same data on the same
  computer: the machine link's hello and the paired welcome carry the
  same id. The row then lists both ways. Its "files on PC" projects go on
  over ssh until that computer switches files on for this one; from then
  the paired way is tried first. Different data on one computer (a
  machine's "Data on it" that isn't the paired Kapelle's) are two rows.

### The three switches

| Switch | Lets the paired key | Needed for |
|---|---|---|
| **See and steer threads** | see this computer's projects and threads; send, answer, stop, settle, rename and delete threads; read a project's files in the reader; see usage | a phone; a project "on PC" |
| **Use files and run commands** | read, write and search files, run commands and jobs, take screenshots, anywhere this user can, for agents that run on *its* side | a project with its folder here and its agent there |
| **Add projects (this computer's usage)** | add and remove projects here, browsing this computer's folders to pick one; rename and colour them | adding a project "on PC" from elsewhere; the phone's Add project |

- **Never from a paired key**, whatever is on: settings (the text size,
  the title model, the default model and mode, which usage is shown),
  pairing, the switches themselves, the relay, adding, editing or removing
  computers, importing chats, quitting Kapelle. Events about pairing (a
  pairing link, the list of devices) go to this computer's own windows
  only.
- **Where today's commands fall** *(my call)*:

  | Needs | Commands |
  |---|---|
  | See and steer | opening and reading threads, `Send`, `Stop`, the answers, `GiveSecret` and `RefuseSecret`, thread options, rename, new title, settle, the queue, `DeleteThread`, `MoveThread`, `ListCommands`, `StopJob`, `WatchJob`, `ShowJob`, `ReconnectMachine`, `ReadFile` and `ReadImage` inside a project's folder |
  | Add projects | `AddProject`, `RenameProject`, `SetProjectColor`, `RemoveProject`, `MoveProject`, `ListFolders`, the profiles' commands |
  | Use files and run commands | the `work` and `stream` connections; `ReadFile` and `ReadImage` anywhere |
  | Only at the computer | everything in "never", above |

- **The reader's line** *(my call)*: a key that may only steer reads files
  inside the folders of the projects it sees (and of scratch chats).
  A link in a reply to a file elsewhere (`~/.config/…`) says "This needs
  'Use files and run commands' on PC." Today such a key reads any file the
  user can; this is the one thing a paired phone loses, on purpose.
- A switch turned off takes effect at once: what the key has open that
  needs it is closed, with words for the user there ("PC no longer lets
  this computer use its files").
- **Jobs outlive the switch** *(my call)*: turning off "Use files and run
  commands", or removing a computer, ends its connections, not the jobs
  it started, as a lost connection doesn't today (a switch must not end a
  training run). So that they aren't invisible, the row of that computer
  says "3 jobs it started are running here" with **Stop them**, and keeps
  saying so after the computer is removed, until they end.
- **Said plainly in the page's help line:** steering is not a wall. A key
  that may steer a thread in Full access mode can have its agent run any
  command. The switches say what a key may do *itself*.
- What an arrangement needs is asked for when it is missing: adding a
  project with its folder on the PC, when the PC hasn't switched files on
  for this computer, says "PC doesn't let this computer use its files and
  commands. Turn that on in Settings → Computers on PC." and offers Retry.

### Adding a project

```
┌ Add project ─────────────────────────────────────────────┐
│ WHERE IS THE FOLDER?                                      │
│  ( ) This computer                                        │
│  (•) PC · connected directly                              │
│  [ ~/code/simulator                              Browse ] │
│ WHERE DOES THE AGENT RUN?                                 │
│  (•) This computer                                        │
│      Your accounts and usage. Stops when this computer    │
│      sleeps.                                              │
│  ( ) PC                                                   │
│      Its accounts and usage. Keeps working while this     │
│      computer is off; its threads live there.             │
│                                        [Cancel]  [ Add ]  │
└───────────────────────────────────────────────────────────┘
```

- With the folder here, the second question is answered ("This computer")
  and greyed, with why: "A folder here is worked on from here."
- With no computer paired, the dialog is today's folder picker; the two
  questions appear once there is someone to ask about.
- A computer that is out of reach, or hasn't switched on what a choice
  needs, is listed greyed with the reason.
- "Agent on PC" for a folder that is already a project on the PC shows
  that project here instead of adding it twice.
- A project added "on PC" from elsewhere **opens its programs on the
  invisible screen** there, and runs its commands as jobs, as a "files on
  PC" project does. At the PC itself, the project's menu has "Open its
  programs on an invisible screen", on for these and off for projects
  added at the PC, to change either way *(my call)*.
- **Show projects…** (on a computer's row, and on its section's header)
  lists the projects that computer already has, to show some of them
  here. A section holds only what was added or shown from here, not all
  the other computer has *(my call; the user didn't object)*. The list is
  kept on the viewing side, with the profile each is shown in.

### Changing where a project runs

The project's menu has **Where it runs…**: the Add project dialog with
both questions answered as they are now, and the folder's path.

```
┌ Where simulator runs ────────────────────────────────────┐
│ WHERE IS THE FOLDER?                                      │
│  ( ) This computer                                        │
│  (•) PC · connected directly                              │
│  [ ~/code/simulator                              Browse ] │
│ WHERE DOES THE AGENT RUN?                                 │
│  ( ) This computer                                        │
│  (•) PC                                                   │
│      Its accounts and usage. Keeps working while this     │
│      computer is off; its threads live there.             │
│ 14 threads move to PC. They go on with their history      │
│ handed to PC's agent.                                     │
│                                       [Cancel]  [ Move ]  │
└───────────────────────────────────────────────────────────┘
```

- **Moving the folder** (this computer ↔ PC, or another folder on the same
  computer) points the project at a folder that is already there; Browse
  picks it on that computer. Nothing moves but the project's path; its
  threads stay where its agent runs, and their agents start their next
  turn in the new folder with the history handed over *(my call)*.
- **Moving the agent** moves the threads: every thread of the project, its
  items and options, goes to the computer that will run its agent, and the
  project moves to that computer's section. The line under the questions
  says how many and what happens to their agents.
- What can't move yet says so and **Move** waits *(my call)*: "2 threads
  are working: Stop them, or wait until they finish." and "3 jobs of this
  project are running on PC: Stop them, or wait." With **Stop them** beside
  each.
- The move is shown while it runs ("Moving 14 threads to PC… 6 done") and
  can't be cancelled halfway: each thread is on one computer or the other,
  never both, never neither. If the other computer goes away halfway, the
  threads moved so far stay moved, the rest stay, and the project shows in
  both sections, each with its own threads, until **Where it runs…** is
  used again to finish *(my call)*.
- A folder here with its agent elsewhere isn't offered, as in Add project.
- A move needs "Add projects" on the computer the agent moves to, and on
  the one it leaves when that isn't this computer; missing, it is asked
  for as when adding.
- A thread that moved has a line where it moved: "Moved to PC: its agent
  goes on with the history Kapelle gave it."

### The sidebar

```
THIS COMPUTER
 K kapelle
     Wear OS App Functionality Ideas
 S simulator                                  files on PC
     Track fusion rewrite
PC                                            ● connected
 G gta 6
   ● Implement GTA 6 in Vulkan
```

- The "This computer" header appears only once another section exists.
- A project with its folder elsewhere keeps a small "files on PC" mark;
  it is under This computer, since its threads are here.
- **Working**, at the top, lists working threads of every section, each
  with its computer's name when it isn't this one.
- A section follows the profile shown: a project of the PC appears in the
  profile it was added or shown in *(my call)*.
- **Out of reach:**

  ```
  PC                              ○ not reachable · Retry
   G gta 6                                        (greyed)
  ```

  Its threads can't be opened until it is back. A "files on PC" project's
  threads stay readable, being here; sending says "PC isn't reachable" as
  a machine that is away does today.
- The usage meter stays this computer's. A section's header shows its
  computer's usage on hover, and Settings → Computers on its row *(my
  call)*.
- Notifications come from every section: a thread on the PC that wants you
  notifies here as one of this computer's does, named with its computer.

### A thread

The header's second line says where it runs when that isn't all here:
"simulator · files on PC" or "gta 6 · on PC". Everything else in the
thread is as today. In a thread on the PC, the model and mode pickers list
the PC's agents and accounts.

A job's row has **Show me** in both kinds of project: the job's command
runs again on the PC with its window on the computer you sit at. On the
phone a job's row has its output and Stop, no Show me.

### Kapelle without a window

- **Keep running without a window** (Settings → Computers, first card)
  installs and enables a user unit, `kapelle.service`, that runs
  `kapelle --headless`, and starts it. Under it: "Lingering is off: it
  stops when you log out of this computer. [Turn on]" when that is so
  (`loginctl enable-linger`) *(my call: a button, not a silent change)*.
- With it on, the icon opens a **window onto the service**: no dialog. A
  line at the top says so the first time: "Kapelle keeps running here
  without its window." Closing the window leaves the service, its turns
  and its paired computers undisturbed.
- **Quit** in the window's menu, with the service running, asks: "Stop
  Kapelle on this computer? 1 thread is working and PC uses this
  computer." with **Close the window** and **Stop Kapelle**. Stopped that
  way it stays stopped until the icon is clicked or the session starts
  again.
- With the switch off, Kapelle is as today: one process, ending with its
  window. Turning it on while threads work says "From the next start of
  Kapelle" and offers "Restart now" only when nothing is working
  *(my call)*.
- A `--headless` started by hand is met the same way: the icon opens a
  window onto it.

### On the phone

The list of computers becomes the sidebar's sections: every paired
computer that is reachable shows its projects in a section of its own,
connected at once, as on the desktop. Stay connected holds each. The
watch's list is the same threads across all of them. A computer's row in
the phone's settings says what it lets the phone do.

### What a user of today's Kapelle sees after the update

- **Machines** are rows in Computers, "over ssh", with their projects
  unchanged.
- **Other Kapelles** are rows in Computers. Their projects aren't in the
  sidebar until shown ("Show projects…"); `kapelle --remote <name>` still
  opens the whole of one in a window.
- **Paired devices** keep what they could do: steer and add projects are
  on, files and commands off. (Today they can also change settings; that
  alone goes away.)
- A one-time line in Settings → Computers says that Machines and Remote
  access are here now.

## How it works

### Connections

One listener and one pairing per computer, as remote access has today.
What a connection is *for* is said in its hello *(my call)*:

| `for` | Carries | Needs, on the host |
|---|---|---|
| `steer` (the default, and what older clients mean) | Commands and Events, in kwire | See and steer threads (Add projects for its commands) |
| `work` | the machine link's messages, to this computer's machine service | Use files and run commands |
| `stream` | raw bytes of one program (Show me's waypipe) | Use files and run commands; or See and steer threads, for Show me of a job in a thread it may see |

- Separate connections, not channels in one: a big file never holds up a
  thread, and there is no multiplexer to build.
- A `work` connection is `kapelle --serve` without ssh: after the welcome
  the host connects it to the machine service's socket, starting the
  service if need be, and copies bytes. The machine link, its service, its
  jobs and screens stay as they are.
- A hello for something its key isn't allowed is refused with words for
  the user; a switch turned off closes the connections that needed it.
- **Direct first, the relay as the fallback**, dialled as the phone
  dials. On one network that is one hop with no ssh in between.
- A computer reachable both ways is tried paired and direct, then over
  ssh, then through the relay *(my call)*.
- Each side's steer commands are checked against the key's switches in
  `Service::command_from`: what a key may not do is answered with a
  `problem` event, never done.

### A project on its own computer, equal

A project whose folder and agent are both on the PC, marked to open its
programs on an invisible screen, is run by the PC's Kapelle as it runs a
"files on PC" project today, with **this computer as its own machine**:
the agent gets Kapelle's tools in place of its own, served by the machine
service over its local socket. Jobs, their rows and their surviving a
restart, the invisible screen and Screenshot come with that, unchanged.

Show me is asked for by the window that wants to see: it opens a `stream`
connection to the project's computer, which starts the job's command
again with waypipe's server end on that connection; the window's side
runs waypipe's client. For a "files on PC" project the same replaces
today's `waypipe ssh`; over ssh it stays as it is.

### Moving a project

The window that asks does the move, holding a connection to each computer:

1. It checks that nothing of the project is working or running a job, on
   both sides (`ProjectBusy`), and asks to stop what is.
2. For a moved folder only: `SetProjectPlace { project, machine, path }` on
   the computer the agent runs on. The project keeps its id; its stand-in
   folder (for a folder elsewhere) is made or removed as when adding and
   removing one. Threads stay; each thread's next turn starts a new session
   with the history handed over (`handover.rs`), as for a lost session.
3. For a moved agent: `ExportThread { thread }` to the computer it leaves
   gives the thread whole: its row, its items, its attachments and its
   queue, in the store's own shapes. `ImportThread { project, thread }` on
   the computer it goes to keeps it under the same ids, with its session
   forgotten, and says so in a line in the thread. Only when the import is
   answered is `DeleteThread` sent to the one it left. One thread at a
   time: at most a thread is on both computers for a moment, never on
   neither.
4. The project is made on the new computer (`AddProject` with the folder
   as that computer sees it: "files on PC" on the laptop becomes a local
   folder on the PC, and the reverse), and removed on the old one once its
   last thread has gone.

`ExportThread` and `ImportThread` need "Add projects" on the computer that
answers them. Both are steer commands; the moving is the window's, so
nothing new is needed between the two Kapelles.

### kwire for the work connection

The machine link speaks CBOR, with raw bytes in it (file contents,
screenshots, job output). kwire has no bytes. The user wants one codec:

- **kwire2** adds a value for raw bytes (tag 19: a varint length, then the
  bytes) and is named in the hello's `codecs` beside `kwire1`.
- The machine link's messages become kwire values on a `work` connection.
- *(my call)* **Measured first**, as kwire was, on a corpus of a real
  session's machine traffic. Patches help the sidebar far more than they
  will help tool calls; if kwire2 saves little over CBOR in a deflate
  stream, that is said with the numbers, and the user decides. Until then
  `work` carries the CBOR as it is, compressed: correct from the first
  day.

### The service and its windows

- With "Keep running without a window" on, the service is the unit and
  every window is a client of it. The service listens on
  `$XDG_RUNTIME_DIR/kapelle/<data>/window.sock` (mode 0600) for windows of
  the same user: the steer protocol with no Noise and no switches: a
  window at the computer itself may do everything, settings included.
- The second Kapelle that finds a `--headless` first one (the instance
  socket's `show`) becomes its window instead of exiting.
- A window onto a service opens threads a part at a time, as the phone
  does; the desktop window learns to load earlier rows on scrolling up.
  What a window picks or opens (a folder, a file in another app) needs no
  translation: it is the same computer.
- The window process that owns its service (the switch off) is unchanged.
- **After an update** *(my call)*: a window and the service it opens onto
  must be the same version (they change together, freely, as one program
  does today). A newer window that finds an older service says "Kapelle
  was updated. Restart it to use the new version?" with **Restart now**
  (saying how many threads are working and will be stopped), **When
  nothing is working** (the service restarts itself once idle; until then
  the icon shows this again) and **Not now**. It doesn't open onto the
  old one. Packages restart nothing by themselves.
- **What agents inherit** *(my call)*: the unit starts with the session,
  or at boot where lingering is on, when there may be no desktop yet. At
  its start the service takes `PATH` and the rest from the user's login
  shell (so `claude`, `codex` and `agy` are found as in a terminal). Each
  time a window opens onto it, the window hands over its session's
  `WAYLAND_DISPLAY`, `DISPLAY`, `XDG_*`, `DBUS_SESSION_BUS_ADDRESS` and
  `SSH_AUTH_SOCK`, for what is started from then on. With no window ever
  opened, programs with a window go to the invisible screen or fail as
  they would over ssh, and ssh machines need an agent the unit can reach.

### The window and several computers

The window holds its own service (or its window socket) and one `steer`
connection per computer that has projects shown. Each section's commands
go to its connection; the open thread belongs to one. Today's window code
assumes one; that is the main change on the desktop.

### Versions

The welcome says the other's Kapelle version and the machine link says
its protocol. Two computers must agree on what they use; where they don't,
the row says which to update, and the rest (steering, say) still works
where it can.

This is one change of the protocol an older Kapelle can't follow only in
its new parts: hellos without `for` and keys without switches mean what
they mean today. It is a milestone: 0.9.0 when the sidebar's sections
and changing where a project runs land.

## Build order

Each stage is useful alone and leaves everything working.

1. **Switches and the Computers page.** The three switches, kept with each
   paired key and enforced on steer commands; the one settings page;
   today's devices, hosts and ssh machines shown in it as said above.
2. **Work without ssh.** `for` in the hello; the `work` connection to the
   machine service; a paired computer as the place of a project's folder;
   Show me over a `stream` connection.
3. **Without a window.** The switch and its unit; the window socket; the
   window onto a running service; Quit's question.
4. **Sections, and projects "on PC" as equals.** The window with several
   computers; the two questions in Add project; projects "on PC" run
   through their own computer's machine service; Show me over `stream`
   from the window that asks; Show projects…; out of reach. The largest
   stage.
5. **Changing where a project runs.** Where it runs…; moving a folder;
   moving the agent and its threads; a move that stopped halfway. With
   stage 4, this is 0.9.0.
6. **The phone and the watch**: several computers at once.
7. **kwire2**, measured first.

## Testing

- The switches: for each, a key without it is refused each command it
  guards, and a key with it isn't (`crates/core/tests/service_access.rs`).
  No command reaches settings or pairing from a paired key.
- `work`: the machine link's tests run over a paired connection as they
  do over the fake ssh, direct and through the relay.
- The window socket: a window onto a service opens, steers and closes
  without the service's turn ending; a second Kapelle on the data becomes
  a window; Quit stops only when asked.
- Sections: a window with two services, one going away and coming back.
- A project "on PC": a job outlives its Kapelle's restart, a screenshot
  comes from the invisible screen, and Show me's stream reaches the
  window that asked, as the machine link's tests check them today.
- The reader: a steer-only key is refused a file outside its projects'
  folders and given one inside.
- An update: a newer window meets an older service and restarts it only
  as chosen.
- The QML's words: no "machine" or "remote" in what the user reads.
- Moving: a project's agent moved to another service and back keeps
  every thread and item with their ids; a move cut halfway leaves each
  thread on exactly one side; a busy project isn't moved; a moved folder
  starts its next turn with the history handed over.
- The phone: the demo host twice, as two computers.
- Upgrading: a config of today's shape loads to the rows and switches
  said above, and no key gains anything.

## Left to the builder

- How the three switches are kept in `config.json` beside each device and
  host, and how today's `machines`, `remoteHosts` and
  `remoteAccess.devices` become one list (their fields are in
  `config.rs`).
- How waypipe is carried over a `stream` connection (it can run over a
  socket it is given, without its ssh mode).
- Whether the window that owns its service should become a window onto a
  service too, for one way instead of two.
- The names in the code. `CLAUDE.md` keeps "machine" for projects over ssh
  and "remote" for remote access; once both are one thing, say there what
  the words mean.
- The Android app's storage for several computers and what each shows.
