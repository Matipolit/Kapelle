# Working on a PC from the laptop

A project in Kapelle can live on another computer. Claude Code runs on
this one, under the subscription signed in here, and everything it does to
the project happens over there: reading, editing, searching, building,
running, using the GPU. This guide calls the computer you sit at the
laptop and the one with the project the PC.

All four steps are in: the PC side, the tools, the window, and programs
with a window of their own on the PC, which open on an invisible screen
there that the agent can take screenshots of, and click and type in. What's still missing is
listed at the end.

## What you need

On both computers:

- **The same Kapelle version, 0.5.0 or newer.** Build a package on each
  computer: `tools/build-deb.py` on Debian or Ubuntu, `tools/build-arch.py`
  on Arch. Kapelle never installs itself on the PC. A PC with an older
  version says so ("update it") instead of running the new tools, and a
  PC older than the laptop can't show a job's output or a file in the
  reader; the window then says to update Kapelle there.

On the laptop:

- **Claude Code**, on `PATH` and signed in. The PC doesn't need it.
- **ssh key login to the PC through an agent.** Kapelle runs ssh without a
  terminal and never asks for a password, so `ssh rtx true` must work
  without typing anything.

On the PC:

- **Lingering**, so that work goes on while nobody is logged in there:

  ```sh
  loginctl enable-linger
  ```

  Without it, Kapelle's service on the PC, and every command it started,
  ends when you log out of the PC's desktop.

For programs with a window (see "Apps with a window", below), nothing is
needed on a PC with Plasma; Kapelle installs nothing and says what's
missing:

- **On the PC:** `kwin_wayland` and `dbus-run-session` for the invisible
  screen, `Xwayland` for X11 programs on it, and `spectacle` for the
  agent's screenshots. Plasma on Wayland has all four.
- **On both computers, for Show me:** `waypipe`.

## Setting up

1. **Name the PC in Settings → Computers** ("Add a computer over ssh…"). The last
   card adds one:
   - **Name** is what Kapelle calls the PC: `PC`, say. It can't have a
     `:` in it.
   - **ssh destination** is what ssh is given: a host from
     `~/.ssh/config`, or `user@host`.
   - **Data on it** is left empty for the PC's default data. A name uses
     that data on the PC instead, like `kapelle --data <name>` there.

   A card saves a field when you leave it. You can rename a machine at
   any time: its projects follow it.

2. **Test it.** The machine's card has a Test button. It connects to the
   PC if Kapelle isn't connected yet, starting Kapelle's service there if
   it isn't running, and shows what answered: Kapelle's version, the PC's
   system, CPUs and GPUs, its id, whether lingering is on, whether
   waypipe is on both computers (for Show me), and whether the PC can
   have an invisible screen (`Invisible screen on PC: yes`, or what it
   lacks: `no — kwin_wayland not installed there; windows open on its own
   desktop`, `yes, without spectacle (no screenshots)`). A PC that doesn't
   answer within 35 seconds says so (`PC didn't answer in time.`), with
   ssh's last error if there was one.

The first time the PC answers, Kapelle keeps its id. From then on, a
different computer answering under that name is refused, even after you
change the ssh destination, once a project is on it. A machine with no
projects yet is whatever answers at its new destination, so a mistyped
first destination can be corrected.

**Without the window**, the same goes in `~/.config/kapelle/config.json`,
with Kapelle quit:

```json
{
  "machines": [{ "name": "PC", "ssh": "rtx" }]
}
```

Keep the other fields in the file as they are. `"profile": "<name>"` on a
machine is the window's "Data on it". `"sshCommand": "<program>"`, at the
top level of the file, runs another program in place of `ssh`; only the
file sets it. Then `kapelle --check-machine rtx` does what Test does, from
a terminal and with no window on either side: it prints Kapelle's version,
the PC's id, its system and CPU count, `lingering: on` or `off`, whether
waypipe is on each computer, and the invisible screen's line.

A machine that still has projects can't be removed; its card names them.
Remove those projects first. Removing a machine deletes nothing on it.

## Adding a project on the PC

**From the window:** Add project, at the bottom of the sidebar, asks where
the folder is once there are other computers: pick PC, and "This computer"
for where the agent runs. Browse lists the PC's folders, starting at its
home:

- Click a folder to go into it; Up and Home go back. The folders are
  listed as the PC names them, hidden ones last.
- Or type a path in the field: absolute, or starting with `~/` for the
  PC's home.
- **Add** adds the folder in the field. The project goes in the profile
  shown, and appears in the sidebar marked "files on PC".

Each answer comes from the PC. If it doesn't come within 35 seconds, the
list says `PC didn't answer in time.`, and adding says
`PC didn't answer in time, so /home/me/proj wasn't added.`, each with
ssh's last error when there was one. Adding the same folder again changes
nothing.

**From a terminal** on the laptop, for a script or another machine's
window:

```sh
kapelle --add-project PC:/home/me/proj
kapelle --add-project PC:/home/me/proj --in Work
```

`PC` is the machine's name; a name with a `:` in it can't be given here.
The path is the folder's on the PC: absolute, or starting with `~/`. The
folder must already exist there. Kapelle asks the PC, and keeps the path
the PC answers with, symlinks resolved. `--in <profile>` puts the project
in that profile instead of the one shown; a name `config.json` doesn't
have is refused at once and the profiles are listed. For other data, add
`--data <name>`, as always. A machine that isn't in the settings is
refused at once (`No machine named "Lab" in …`).

- **With Kapelle open on the laptop**, the command hands the folder to it,
  prints that it did, and ends. The window shows the new project, or says
  what went wrong, as when you add it there. A Kapelle started with
  `--headless` writes the outcome to its log instead. A Kapelle older than
  0.5.1 ignores the request, and a 0.5.1 one ignores `--in`; restart it
  and add the project again.
- **With Kapelle not open**, the command does it without a window. It
  prints `Added PC:/home/me/proj` and exits 0, or prints what went wrong
  and exits 1: the folder isn't there, say. Without `--in` the project goes
  in the first profile; its menu moves it to another. The PC gets 35
  seconds to answer, the first connection and starting its service
  included. If it doesn't answer in time, nothing is added, and the
  command says so, with ssh's last error if there was one;
  `kapelle --check-machine rtx` then tells you more. Another
  `--add-project` started meanwhile is handed to this one and done too.

## Moving a project

**Where it runs…** in a project's menu is the Add project page with its
answers as they are: pick another computer for the folder, or for the
agent, and press Move. The folder has to be there already (a clone, a
synced copy); Kapelle copies no files of the project. "files on PC" with
the agent moved to the PC becomes a project of the PC's, with every thread,
and back.

What you see on the page: how many threads move, what still works and has
to be stopped first, and how far the move is. You can leave the page; the
move goes on. If the PC goes away halfway, the threads that moved are
there, the rest are here, the project is listed under both, and the same
page moves the rest.

## Working in a PC thread

A thread in a PC project looks and works like any other. The differences:

- **The agent knows where it is.** Each time Claude Code starts for the
  thread, Kapelle first asks the PC for the project's instructions: the
  `CLAUDE.md` and `.claude/CLAUDE.md` files from the project folder up to
  `/`, and `CLAUDE.local.md`. It then tells the agent the PC's name,
  system, GPUs, CPU count and folder. Your own `~/.claude/CLAUDE.md` comes
  from the laptop, as always. If the PC doesn't answer within 15 seconds,
  the agent starts anyway and is told to read the instructions itself.
  A message you send while it waits keeps the permission mode you chose
  for it.
- **Its tools are Kapelle's.** Read, Edit, Write, Glob, Grep and Bash
  behave like Claude Code's own and take paths on the PC. Three more
  manage long commands: JobOutput, JobStop and Jobs; and Screenshot shows
  the agent the project's invisible screen, where ScreenInput clicks and
  types. Claude Code's own
  file and shell tools are switched off in these threads. Your MCP servers
  and skills stay.
- **Claude Code runs in a stand-in folder on the laptop**, under Kapelle's
  data, which is never the project's files. The agent is told not to use
  it.
- **Slash commands** are the ones Claude Code has there: its own and
  yours, from `~/.claude` on the laptop. Commands and skills in the
  project's own `.claude` folder on the PC aren't listed, because Claude
  Code doesn't load them from the PC and couldn't run them.
- **Permission modes** work as they do for Claude Code's own tools:
  - *Ask*: reads and searches inside the project folder go through, and
    so do JobOutput, Jobs and Screenshot; the rest asks.
  - *Accept edits*: edits inside the project folder go through too.
  - *Full access*: nothing asks.

  A read or edit outside the project folder asks in both of the first two
  modes, as Claude Code does. A symlink inside the project that points out
  of it counts as inside.
- **Plan mode isn't offered** in PC threads, because it writes its plan
  file on the laptop.
- **The reader opens the PC's files.** A file named in the chat opens in
  the reader as it does on the laptop, read from the PC. A PC that doesn't
  answer within 35 seconds says so; while it is disconnected the reader
  says `PC is disconnected; its files can be read once it is back.`, and
  Reload tries again. "Open in another app" isn't offered, since the file
  isn't on this computer. An image file (a render the agent read) is
  shown as a picture, up to 15 MiB; so are images in the chat, and
  clicking one opens it in the reader.

## Long commands and jobs

Every command the agent runs is a job on the PC.

- **A command in the foreground** gets an answer when it ends. Its time
  limit is 2 minutes, or up to 10 if the agent asks for more. A command
  still running at its limit isn't killed: it carries on in the background
  and the agent is told its job id. A command moved like that is stopped
  30 minutes later, as Claude Code does.
- **A command the agent starts in the background** runs until it ends or
  is stopped, for hours if it must. A training run is the usual case.
- **Each running job has a row** above the message field: its name, its
  command, and how long it has run.
  - **Show output** shows its last lines, and follows them as they come.
    The window keeps the last 64 KiB of it; Hide output lets it go.
  - **Show me** starts the job's command again with its window on the
    laptop (see "Apps with a window").
  - **Stop job** asks first (``Stop job `train` on PC?``), then stops it
    on the PC. The agent is told, as for any job that ends.
- **When a background job ends**, a row appears in the thread
  (``Kapelle · job `train` ended, exit 0, 2 h 14 min``); open it to see
  what the agent was told. The agent gets the last 20 lines of output,
  marked as Kapelle's, and carries on by itself. If it's mid-reply, the
  note waits for the reply to finish. Jobs that end within 2 seconds of
  each other make one note.
- **A thread with a job running counts as working.** In the sidebar's
  Working list, a thread with only jobs running reads
  `render · running on PC`.
- **Stop**, in the thread's bar, kills the thread's foreground commands on
  the PC. Background jobs keep running, and their notes wait until you
  send the thread something.
- **The agent can look at any job**, from this thread or earlier ones:
  JobOutput reads what's new, Jobs lists the project's jobs, and JobStop
  stops one.

The PC keeps each job's output in its data folder (`jobs/`) for 7 days,
at most 1 GB in all, oldest first.

## Apps with a window

A program with a window that the agent runs on the PC (a game, a viewer,
the app it is building) opens on an **invisible screen**: a KWin of its
own on the PC, 1920x1080, with no monitor, which nobody sees and which
doesn't touch the PC's desktop. GPU programs render on the PC's GPU as
usual.

- **Each project has its own screen.** The agent's commands have
  `WAYLAND_DISPLAY` and `DISPLAY` set for it (and `XAUTHORITY`), so it
  just runs the program, usually in the background. The screen starts
  when the first program connects to it, which takes a few seconds once;
  a project that never opens a window never starts one.
- **The agent sees it with Screenshot**: the whole screen, or only the
  active window (the newest, usually). Before any program has opened a
  window, Screenshot says there's nothing to see yet. The PC keeps each
  picture (the newest 100, in Kapelle's data there, `screenshots/`), and
  the call's row in the chat is named after it: click it to see what the
  agent saw, in the reader.
- **The agent uses it with ScreenInput**: clicks, drags, the wheel, text
  and keys, several in one call, by the pixels of a screenshot of the whole
  screen; the answer is a new picture. It goes to that project's screen
  alone. In *Ask* and *Accept edits* each call asks, listing what it does:
  what is typed may be a command in a terminal. X11 programs, and some
  others, take only what a US keyboard has; the agent is told so and can
  paste the rest. The PC's Kapelle must be 0.11.1 or newer.
- **Show me**, on a running job's row, starts the same command again in
  the folder it started in through waypipe, with its window on the laptop, for
  you to watch and use. It is a second run, not the agent's: it isn't one
  of the agent's jobs, and what you do in it the agent doesn't see. It
  lasts as long as waypipe's connection and Kapelle: closing the window,
  losing the network for long, or quitting Kapelle ends it (the program
  on the PC follows within about a minute). Only Wayland programs show
  this way; waypipe carries no X11. Without waypipe on either computer
  the button is off and its tooltip says where it's missing; if waypipe
  fails at once, the window shows its last lines. Its output is kept in
  `$XDG_RUNTIME_DIR/kapelle/default/show-me/` on the laptop. The PC
  user's login shell must be a POSIX one (bash, zsh, dash), as ssh hands
  it the command line.
- **The screen lasts as long as Kapelle's service on the PC**, which
  quits after 30 minutes with no connection and no running job. A program
  the agent runs is a job, so it keeps the screen; one that escaped its
  job (started with `nohup … &` in a foreground command) ends with the
  screen. Everything the screen started, down to its own D-Bus services,
  is stopped with it.
- **The programs' D-Bus is the PC's own session bus**, as for any
  command, so git's credential helpers and notifications behave as
  before. A KDE program that allows one copy per session and already runs
  on the PC's desktop hands over to that copy instead of opening on the
  invisible screen.
- **Without an invisible screen** (Test says what the PC lacks), programs
  open where the service's environment says: on the PC's desktop if you
  are logged in there, and Screenshot takes the desktop. Without
  `Xwayland` there's no `DISPLAY`, so X11 programs can't open at all.
  ScreenInput does nothing there: Kapelle never clicks or types on a
  desktop.

## Secrets for a PC project

When the agent in a PC thread asks for a password or a token
(`request_secret`), the card appears on the laptop as always, but the
value is sent through the link and written on the PC, in its service's
runtime folder (`$XDG_RUNTIME_DIR/kapelle/default/secrets/`, or
`kapelle/<name>/secrets/` for the machine's **Data on it**), because that
is where the agent's commands run. The agent is given the PC's path. The
file is deleted there when the thread settles or is deleted, and when
Kapelle quits; if the PC can't be reached then, the PC's service deletes
it when it ends. The PC's Kapelle must be this version or newer: an
older one doesn't know the request, and the call fails with "The Kapelle
on PC is too old to take a secret; update it." When the project's folder
is put on another computer, or the thread moves to one, its secrets go
along and the agent is told their new paths.

## When the laptop goes away

Close the lid, lose the network or quit Kapelle: the PC carries on.

- Commands keep running, and results that come in meanwhile are kept.
- Kapelle reconnects by itself when it can, then catches up. Answers that
  came in arrive, and jobs that ended produce their notes.
- A call Claude Code gave up on while the PC was away gets the answer
  `PC disconnected.`. If its command ended meanwhile, the end comes as a
  note.

**While the PC is disconnected**, the window says so:

- In the sidebar, the PC's name beside its projects turns red, with a
  disconnected mark; a working thread of the PC has the mark too.
- An open thread of the PC has a bar at the top:
  `PC disconnected 14 min ago · 2 jobs running there`, with Reconnect,
  which tries at once instead of waiting for the next try. A refused PC
  shows why it was refused instead.
- Job rows stop counting (`2 h 3 min when PC disconnected`), and Show
  output and Stop job are off until the PC is back.
- Settings → Computers shows the machine's state: connected since when,
  connecting, or disconnected since when and why.

Kapelle says this only while it keeps a connection to the PC. Before it
first needs the PC, and after it let the connection go, it doesn't know,
and says nothing.

**A project whose machine is no longer in the settings** (taken out of
`config.json` by hand, or there without its `id`) is shown as on an
`unknown machine`, marked red in the sidebar, with a bar saying so on its
threads and nothing to reconnect. Its files aren't read on this computer:
the reader says the machine isn't in the settings. Putting the machine back
with its `id` brings the project back.

**Quitting Kapelle** while commands run on a PC asks first, and says how
many: `2 commands keep running on PC. Their threads are told when they
end, once Kapelle runs again.` Quitting doesn't stop them.

**What a restart keeps.** Each thread's running jobs, and the notes being
put together, are saved with the thread; so is a foreground command still
running at quit, which then counts as a job. When Kapelle starts again, it
connects to the PCs that have jobs and asks what happened: each job that
ended while it was closed gives its note once, now or whenever the PC is
back. A thread that quitting stopped mid-turn stays stopped: its notes
wait until you send it something. A thread that was only waiting for its
jobs wakes for them, as before.

**Connections close when unused.** Kapelle keeps its connection to a PC
while something there needs it: a session, a job, a note, a question, a
tool call or output shown. Five minutes after the last of these, it lets
the connection go; the next thing that needs the PC connects again.

## When something is wrong

- **Test, or `kapelle --check-machine rtx`, fails.** Try `ssh rtx true`.
  It must work with no prompt. Then check that Kapelle is installed on the
  PC.
- **The PC says to update it.** Its Kapelle is older than the laptop's.
  Build and install the same version there.
- **The PC is refused.** Another computer answered under that name, or
  the PC's Kapelle data was made anew. If it is the same PC set up again,
  choose **Use this computer** on its card in Settings → Computers: Kapelle
  takes the computer that answers now to be the PC, and its projects are
  run there. The jobs Kapelle followed on the computer before are no longer
  followed. If another computer answers by mistake, correct the ssh
  destination instead. While a PC is refused, the agent's tool calls fail
  at once with the reason, and new sessions start without the PC's
  instructions.
- **Work stops when you log out of the PC.** Lingering is off; Test says
  `Lingering: off`, and the machine's card says so too. Run
  `loginctl enable-linger` on the PC.
- **A program doesn't appear in screenshots.** Ask the agent to read its
  job's output (JobOutput): a program that can't reach the screen says
  so there. The screen's own log is on the PC in
  `$XDG_RUNTIME_DIR/kapelle/default/screens/kapelle-screen-<n>.log`, and
  the service logs when a screen starts, ends or can't start. A screen
  whose KWin ends within 10 seconds of starting turns the waiting programs
  away (they fail to connect) and isn't started again for a pause that
  doubles each time, up to a minute.
- **Show me does nothing.** Check that `waypipe ssh rtx true` works from a
  terminal on the laptop; Kapelle runs the same with `-o BatchMode=yes`
  and its own `sshCommand`.
- **Logs.** `RUST_LOG=debug kapelle` on the laptop. On the PC the service
  runs as a systemd user unit; `journalctl --user -u 'kapelle-remote-*'` shows it.

## Not there yet

- **Watching the agent's own run live.** Show me is a second run; the
  invisible screen isn't streamed to the laptop.
- **Thumbnails in the chat.** A Screenshot's row opens its picture in the
  reader, but shows none itself.

`NOTES.md`, "Projects on another machine", has the details behind all of
this, including what plans 3 and 4 left for later.
