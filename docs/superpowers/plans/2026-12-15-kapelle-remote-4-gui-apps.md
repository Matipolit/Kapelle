# Kapelle Stage 2, Plan 4: GUI apps in projects on another machine

**Goal:** What the agent runs with a window on a PC project opens on an invisible screen on the PC, the agent can take screenshots of it (`Screenshot`), the user can start a job's command again with its window on the laptop ("Show me", through waypipe), and Test says whether the PC can have an invisible screen.

**Architecture:** The PC service gains `remote::server::screen`: one invisible screen per project folder, whose sockets (a Wayland socket and an X display) the service binds itself the first time a Bash call of the project runs. Every Bash job of the project gets `WAYLAND_DISPLAY`, `DISPLAY` and `XAUTHORITY` for it from then on. KWin is started only when an app first connects to one of those sockets (the service watches them, then hands them to `kwin_wayland --virtual --wayland-fd … --xwayland-fd …` in its own `dbus-run-session`, in a session of its own), so a project that never opens a window never starts a compositor. `Screenshot` is a tool like the others (`Request::Tool`, image blocks), run with `spectacle` in the screen's private D-Bus session. Show me runs on the laptop: the service starts `waypipe --ssh-bin <sshCommand> ssh … <destination> sh -c 'cd <dir> && exec bash -lc <command>'`. Additive only: `MachineStatus` gains two fields; no new request, no new reply.

**Tech Stack:** as plan 3 (Rust 2024, tokio, `minicbor`, qtbridge, Kirigami), plus `kwin_wayland`, `dbus-run-session`, `spectacle`, `Xwayland` and `waypipe` on the machines, never installed by Kapelle.

**Spec:** `docs/superpowers/specs/2026-11-25-kapelle-remote-projects-design.md` ("GUI apps", Goals, "The tools" (Screenshot), "Machines" (Test), Testing). Also `NOTES.md` "An invisible screen on the PC", "waypipe from Kapelle" and the Plan 4 items of "plans 1 and 2 left for later".

## Global Constraints

- Every constraint of plans 1 to 3 holds: no Qt in `kapelle-core`, CBOR additive with `PROTOCOL_VERSION` 1, the window's JSON protocol additive, no `SCHEMA_VERSION` bump, the service's task never blocks on I/O (spectacle and the screen's stop run off it), no network port, nothing installed, no `cargo fmt`, the worktree's `target` symlink.
- **Never touch the desktop's session.** The invisible screen runs with the desktop's variables removed (`WAYLAND_DISPLAY`, `DISPLAY`, `DBUS_SESSION_BUS_ADDRESS`, `XAUTHORITY`, `KDE_FULL_SESSION`, `XDG_CURRENT_DESKTOP`, `XDG_SESSION_TYPE`) in its own D-Bus session; tests never start anything on the real desktop.
- **Stopping a screen kills its whole private session**: every process whose session id is the screen's (KWin, Xwayland, the private dbus-daemon and what it activated, such as `knighttimed`), SIGTERM then SIGKILL 2 s later.
- No version bump.

## Rulings

1. **Sockets first, KWin on demand.** The spike's way (start KWin, then look for the new Xwayland's `DISPLAY`) is replaced: the service picks the X display (the first free `:n` from 10 up, by its lock file `/tmp/.X<n>-lock`), binds `/tmp/.X11-unix/X<n>` and its abstract twin, writes an Xauthority file with a fresh cookie, binds `$XDG_RUNTIME_DIR/kapelle-screen-<n>`, and passes them all to KWin (`--wayland-fd`, `--xwayland-fd`, `--xwayland-display`, `--xwayland-xauthority`, which KWin's own wrapper uses). Tried on the laptop: an X client's connection woke the service, KWin took the queued connection, started Xwayland by itself and glxgears ran.
2. **One screen per project folder of the PC service**, 1920x1080, made at the project's first Bash call; it lives until the service quits. The service still quits after 30 idle minutes (no connection, no running job): an app the agent runs is a job, so it keeps the service; one that escaped its job goes with the screen.
3. **Jobs get `WAYLAND_DISPLAY`, `DISPLAY` and `XAUTHORITY`, not the private bus.** Their D-Bus stays the PC's session bus, so git's credential helpers, notifications and the like work as before. The private bus is the screen's own (KWin, spectacle).
4. **`Screenshot`** takes `{"window": "screen" | "active"}` (default `screen`), answers with a text line and the PNG as an image block (made smaller as Read does when too large). With no app ever started on the screen it says so and names the variables. `readOnlyHint`: Ask and Accept edits let it through unasked.
5. **Without an invisible screen** (kwin_wayland or dbus-run-session missing), jobs keep the service's environment, so a window opens on the PC's desktop when one is logged in, and Screenshot takes the PC's desktop with spectacle. Test and `--check-machine` say why. Without `Xwayland` the screen has no `DISPLAY` (and jobs get none, so X11 apps don't reach the desktop's).
6. **Show me** is on a running job's row. It runs on the laptop with the machine's ssh destination and `sshCommand`, output to `<runtime>/show-me/<job>.log`, stopped when Kapelle quits. The button is off, with a tooltip naming what's missing, when waypipe is missing here or (by its last status) on the PC. Only Wayland apps can show this way: waypipe carries no X11.
7. **Test** gains a line: `Invisible screen on {name}: yes` / `yes, without Xwayland (no X11 apps)` / `no: {programs} not installed there; windows open on its own desktop` / `unknown (its Kapelle is older)`; screenshots needing spectacle say so.

## Tasks

1. `remote::server::screen`: socket binding, Xauthority, the KWin command, the on-demand start, the stop; unit tests for the command, the Xauthority bytes and the stop; an opt-in live test (`KAPELLE_LIVE=1`) that starts a real one here, runs an app, screenshots it and checks with `pgrep` that nothing is left.
2. The service: screens by folder, Bash jobs' environment, the stop at quit, `MachineStatus.screen`/`screen_missing`.
3. `Screenshot`: schema, the service's handling, the agent's prompt and rows, permission; tests through the in-process PC.
4. Test: `MachineCheck`, the Machines page line, `--check-machine`.
5. Show me: `Command::ShowJob`, the waypipe command, `MachineView.show_me`, the button; tests with a stand-in waypipe.
6. Docs: `docs/remote-projects.md`, `README.md`, `NOTES.md`.
