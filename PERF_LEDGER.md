# Perf ledger

What Kapelle costs, measured. Every entry says what was measured, how, and
on what; later passes add theirs below with a before and an after.

## Baseline: stage 1, 2026-11-25

command: `tools/perf/measure.sh` (on the desktop), and for the three
  "focus elsewhere" rows the same binary started by hand with nothing
  opened, with `--settings`, and with `--open-newest --open-file README.md`,
  sampled for 5 s with `tools/perf/sample.py`.
binary: the release build of the commit this file came in with.
workload: a throwaway profile with a made-up thread of 500 items (1350 rows:
  every fifth item a reply of about 2 KB of Markdown with a code block, tool
  calls with 100-line outputs between), opened; the agent is the fake
  `claude`. "Streaming": a 24 KB reply arriving over 25 s in 1000 pieces.
  Sampled for 20 s after 8 s to settle.
machine: i7-1365U (12 threads), 31 GB, Ubuntu, kernel 7.0.0-44, governor
  powersave, rustc 1.100.0, Qt 6.10.2, Plasma on Wayland, a 1100x720 window.

| what | CPU % of a core | wake-ups/s | PSS MB (anon / file) | GPU MB |
|---|---|---|---|---|
| thread open, composer focused, idle | 8.15 | 988 | 112.9 (62.2 / 50.7) | 42.5 |
| thread open, composer focused, a reply streaming | 9.15 | 1067 | 117.2 (66.2 / 51.0) | 42.8 |
| nothing open | 0.0 | 2.0 | | |
| settings page over the thread | 0.0 | 0.0 | | |
| reader over the thread | 0.0 | 0.0 | | |

Opening the 500-item thread, from asking to its rows being in the list:
86 ms, 61 ms and 108 ms in three starts (the Markdown is parsed on the
service's thread; see `ui/bridge.rs`).

### Against the targets

- **Kapelle's own process under 100 MB PSS with a 500-item thread open:**
  missed, 113 MB. 62 MB of it is Kapelle's own memory; 51 MB is its share
  of the libraries it maps (Qt, Kirigami, KSyntaxHighlighting). T3 Code's
  window, which this replaces, took about 700 MB.
- **No wake-ups when nothing is streaming:** met with the settings or the
  reader in front (0.0); nearly met with nothing open (2 a second, not yet
  looked into); missed while the text cursor blinks. With the composer focused the window
  is drawn again at every frame: the Breeze style fades its text cursor
  with an animation that never ends (`org/kde/breeze/impl/CursorDelegate.qml`,
  an `OpacityAnimator` in an infinite loop), which costs 8% of a core and
  about 990 wake-ups a second for as long as the composer has the focus. A
  cursor of our own that blinks by a timer brought that to 0.0% and 0.3
  wake-ups a second (debug build, same thread), and was taken out again:
  the style's own cursor is kept, by the user's choice, since it stops when
  the focus leaves the composer or the window.
- **Opening the thread under 150 ms:** met. So all of a thread's Markdown is
  parsed when it opens, and the lazy parsing the design describes isn't
  needed yet.

Streaming itself costs about one more percent of a core over the cursor's
eight: a reply's text is handed to the window at most 20 times a second and
changes one row.

### Not looked into

- The 2 wake-ups a second of the main thread with nothing open.
- Each live Claude Code process is 150–200 MB of its own (PSS, measured
  on this machine before the build); Kapelle only decides how long one is
  kept (10 minutes idle).

## The link to a PC, 2026-11-25

command: `cargo build --release -p kapelle-core --examples`, then
  `target/release/examples/link_probe rtx ping 100` (three runs; the
  first, untimed ping waits for the connection), and for comparison 100
  times `ssh -o ControlMaster=auto -o ControlPath=/tmp/kp-%C
  -o ControlPersist=60 rtx true` after a first one (three runs, timed with
  `date +%s%N` around each). The service: `ps -o rss`,
  `/proc/<pid>/smaps_rollup` and `voluntary_ctxt_switches` of
  `kapelle --remote-service --profile default` on rtx, 60 s, started by a
  `--check-machine rtx` a minute before, no client connected, no job.
machine: laptop i7-1365U, Ubuntu, kernel 7.0.0-44, Wi-Fi to the same LAN;
  rtx (Arch, 16 CPUs, RTX 5070 Ti), Kapelle 0.1.0 at commit ea66472 from
  the Arch package. smem, perf and strace aren't on rtx and weren't installed.

| what | result |
|---|---|
| Ping through the link, median of 100 | 2.03, 2.01, 2.03 ms |
| Ping through the link, 95th percentile | 2.56, 2.65, 2.79 ms |
| Plain ssh round trip (shared connection), median | 12.3, 11.9, 11.9 ms |
| Plain ssh round trip, 95th percentile | 17.6, 14.2, 13.3 ms |
| Idle service on rtx: RSS | 33.1 MB (29.9 file, 3.1 anon) |
| Idle service on rtx: PSS | 9.0 MB (5.8 file, 3.1 anon) |
| Idle service on rtx: threads, wake-ups in 60 s | 1 thread, 0 (15 voluntary switches before and after) |
| Job and the laptop's lid closed (Step 4) | `sleep 300` job, lid closed, laptop slept about 19 s: no disconnect, result arrived (`survived`, exit 0) at 281.3 s on the probe's clock; 22:58-23:03 |
| Link after its ssh child was killed (`sleep 40` job) | disconnected at 9.8 s, connected again 1.1 s later, result at 40.2 s, job ran once |

### Against the targets

- **Under 5 ms added per call:** met. 2.0 ms for the whole round trip,
  about a sixth of what a plain ssh call costs.
- **Idle service under 20 MB:** met by PSS (9.0 MB), missed by RSS (33 MB):
  30 MB of RSS is the mapped executable's file pages, most of them shared.
  Its own memory is 3.1 MB.
- **No wake-ups while idle:** met. The service has one thread and had no
  context switches in 60 s (the ssh connection of a client isn't there when
  idle).

## A tool call on a PC project, 2026-11-26

command: `KAPELLE_LIVE=1 cargo test -p kapelle --test integration machine_live::
  what_a_tool_call_adds_to_the_link -- --ignored --nocapture`, once
  locally and once with `KAPELLE_LIVE_SSH=rtx` and the wrapper in NOTES.md
  ("The tools against the real PC"). It starts the laptop's service with a
  project on the PC and a session (the fake `claude`, waiting), then makes
  200 `Read` calls of a 3-line file after 10 untimed ones: through
  `kapelle --mcp-bridge`, as Claude Code does, and straight on the
  service's MCP socket. Then 200 `Ping`s over a second link to the same PC
  service, after 10 untimed. The added time is the bridge's median minus
  the ping's.
binary: debug builds of commit 0b4065a on both sides (on rtx, built in
  `~/kapelle-dev`, data `dev`).
machine: laptop i7-1365U, Ubuntu, kernel 7.0.0-44, Wi-Fi to the same LAN;
  rtx (Arch, 16 CPUs). "Local": the PC is the laptop, through `fake_ssh.sh`.

| what, median / 95th percentile in ms | local | rtx |
|---|---|---|
| `Read` through the bridge (the whole path) | 0.352 / 0.845 | 2.586 / 3.231 |
| `Read` on the MCP socket, no bridge | 0.328 / 0.662 | 2.340 / 3.104 |
| `Ping` over the link | 0.125 / 0.230 | 1.880 / 2.342 |
| added by a tool call (bridge minus ping) | 0.23 | 0.71 |

### Against the targets

- **A tool call adds under 5 ms:** met, 0.7 ms against rtx (debug builds).
  Of it, about 0.25 ms is the bridge's extra process and socket; the rest is
  the service routing the call and the PC running `Read`. The whole call,
  link included, is 2.6 ms, under the target by itself.

## The spinner, 2026-12-04

command: the release build, with the 500-item demo thread of the baseline
  and the fake `claude` on `hang.json` (a turn that stays under way), run in
  a headless KWin (`kwin_wayland --virtual`, 2200x1400 at scale 2, 60 Hz) so
  that the window is always in front; frames counted from
  `QSG_RENDER_TIMING=1` and the GPU's render engine time read from Kapelle's
  DRM `fdinfo` (`drm-engine-render`), over 8 s after 8 s. The composer's
  focus was taken away after 4 s by a timer added for the measure only, so
  that its blinking cursor (see the baseline) didn't draw frames too.
machine: as the baseline (Iris Xe).

| what | frames/s | GPU render % |
|---|---|---|
| no turn under way, before and after | 0 | 0.00 |
| a turn under way, the style's `BusyIndicator` | 60 | 3.47 |
| a turn under way, `Spinner.qml` | 12 | 0.71 |

The style's indicator turns with a `RotationAnimator` that never ends, so
the window is drawn whole at every frame of the screen while anything is
under way. On the laptop's 100 Hz screen, a large window of the installed
Kapelle took 17% of the render engine for it. `Spinner.qml` turns the same
gear in steps of 15° (it has 8 teeth: a third of a tooth), 12 a second, set
by the clock so that all spinners step in the same frame.

## The invisible screen, 2026-12-15

command: `KAPELLE_LIVE=1 cargo test -p kapelle-core --test integration
  machine_screen::live -- --ignored --nocapture` (debug build): a service in
  a temporary folder on this computer, its project's first Bash call
  starting `glxgears` in the background, then Screenshot every 2 s until a
  picture comes; memory from `VmRSS` in `/proc/<pid>/status` of every
  process in the screen's session while glxgears runs (KWin's `smaps` can't
  be read: it has capabilities).
machine: the laptop of the baseline (Iris Xe), KWin 6.6.7. Not the PC.

| what | value |
|---|---|
| Bash call to the first picture (KWin, Xwayland and the app starting) | 2.3–2.6 s |
| a screenshot (spectacle, 1920x1080 PNG, about 31 KB) | 0.25 s |
| the screen's session, resident | 305 MB in 7 processes |
| of which `kwin_wayland --virtual` | 197 MB |
| of which `Xwayland` | 87 MB (PSS 27 MB) |
| a project whose commands never open a window | nothing: two sockets |

RSS counts the shared libraries in every process; Xwayland's PSS was a
third of its RSS. A running screen still costs a desktop's compositor,
which is why KWin starts only when an app connects and not with the
project's first command.

## The window drawn with zax, 2026-12-20

target: the `--zax` window (`crates/app/src/zwin`) and the zax it is drawn
  with (branch `kapelle-window`).
command: `cargo test --release -p kapelle --bin kapelle zwin::bench --
  --ignored --nocapture`, release with `CARGO_PROFILE_RELEASE_STRIP=none
  CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`, pinned to an E-core
  (`taskset -c 9`). It builds the window's views around a `Win` with no
  service and says what the service would; each stage is timed from the
  change to what would be drawn (`Driver::update`, `Driver::paint`).
  `ZWIN_BENCH_ONLY=start|sidebar|switch|first-word` runs one stage alone,
  for `perf record --call-graph lbr`.
workload: a sidebar of 18 projects and 180 threads; a thread of 5,000 items
  (4,295 rows: the longest 1% of the real threads here) and one of 1,260
  (the longest 10%), made up in the proportions of the real ones (54% tool
  calls, 36% reasoning, 8% replies; a quarter a subagent's); a reply
  streamed into the long one.
startup: `KAPELLE_ZAX_TIMING=1 ZAX_STATS=1 kapelle --zax --open-newest` in
  headless KWin, a seeded thread of 5,000 items newest, all cores, median of
  5 to 8 starts.
machine: the laptop of the baseline (i7-1365U), powersave.
noise: ±5% between runs at p50.

| stage (E-core, p50 ms) | before | after |
|---|---|---|
| open a thread of 5,000 items | 110.2 | 17.7 |
| switch between the two threads | 81.9 | 11.1 |
| the sidebar after one thread's activity | 3.21 | 0.37 |
| the sidebar's first arrival (one sample) | 9.4 | 6.7 |
| a tool call starts and ends | 0.528 | 0.502 |
| stream a word, following the end | 0.222 | 0.187 |
| stream a word, end out of view | 0.020 | 0.007 |
| a reply's first word, at worst (once a run) | 94 | 2.6 |
| nodes with the long thread open | 59,607 | 5,255 |
| resident memory with the long thread open | 230 MB | 102 MB |
| startup: first frame | 76.7 | 61.1 |
| startup: the thread's rows taken in | 134 | 131 |

What it was, and what changed:

1. Disposing a list's rows one by one scanned their parent scope's
   children each time, and each effect scanned the subscribers of every
   signal it read (a text size read by every row): O(n²) in rows. Both are
   counted now and dropped lazily, once half are stale (zax `reactive.rs`).
   Switching 100.5 → 80.0 ms.
2. Every row's views were built when a thread opened, though a screen shows
   about 30 of 4,295. `for_rows` now makes a row when it first comes within
   a viewport of what shows, stacked at the list's estimate until then, as
   rows not laid out already were. Ctrl+A in a selection group makes the
   rest first, so a copy still takes the whole thread. A few rows inserted
   where rows are near the view (a reply, a tool call) are made at once, or
   a tool call cost a second layout pass (0.616 ms).
3. Loading the system's fonts took ~20 ms of the main thread before the
   first frame; it now runs on a thread while the window connects and the
   GPU starts. The first text needing a fallback font (the streaming end
   mark `▍`, a symbol, an emoji) waited ~95 ms on fontconfig's `FcFontSort`;
   once the window shows, a thread finds those fonts through the
   collection's shared system fonts.
4. The sidebar was synced by keeping its ends: a thread going to the top
   set every row it passed, each title shaped and elided again. It is synced
   by row id now, a moved row moved with its view (`Rows::move_row`).

Kept as it is:

- Opening is ~12 ms on an E-core, about half of it shaping and laying out
  the rows near the view; the rest is a placeholder, a scope and a signal
  per row. Within 2.5× of what it must cost.
- Startup's first frame is mostly the GPU starting (30–40 ms, the Vulkan
  driver). Building the views while it starts would save up to ~15 ms;
  not done.
- The thread's rows come ~45 ms after the sidebar: the service reads 5,000
  items (16–21 ms) and builds their rows (20–30 ms), both off the window's
  thread. Opening only a thread's end (`OpenThreadEnd`, as remote clients
  do) and reading earlier rows as the view nears them would cut that for
  long threads; the window would need to ask for them.

## Build time, 2026-12-20 (measured, not acted on)

command: a one-line edit inside a function body (the chat's "Go to the newest
  message" tooltip in `zwin/chat.rs`, or `ItemBody::notice` in core's
  `model.rs`), then the build, timed; the shared `target/` warm.
machine: the laptop of the baseline, on AC, nothing else building.

| build | after an edit in the window (`zwin`) | after an edit in `kapelle-core` |
|---|---|---|
| `cargo build -p kapelle` (debug) | 1.6 s | 3.2 s |
| `cargo test --workspace --no-run` | 2.5 s | 15–17 s |
| `cargo build --release -p kapelle` | 109 s | 158 s |

A clean release build into a target folder of its own: 312 s; the binary
22.5 MB.

The release builds are the cost: `lto = "fat"` with `codegen-units = 1`
optimises the whole program, every dependency with it, again after any edit,
on one thread. Its comment says it was chosen for a smaller binary, not for
speed; "Compiler flags" below compares it with ThinLTO. The 15 s test build
after a core edit shrank as zax's did ("Debug info" below). Also seen:
`cxx_build` watches `src/main.rs` as a bridge file, so an edit to it reruns
the build script (moc, the C++, qmlcachegen over all the QML).

## Compiler flags, 2026-12-23

target: the packages' program: `-C target-cpu=x86-64-v3` (AVX2, BMI, FMA)
  and ThinLTO with 16 codegen units, against `lto = "fat"` with one.
command: `cargo test --release -p kapelle --bin kapelle --no-run` with
  `CARGO_PROFILE_RELEASE_LTO`, `CARGO_PROFILE_RELEASE_CODEGEN_UNITS` and
  `RUSTFLAGS` set, each into a target folder of its own; then
  `zwin::bench::bench` of the four, 20 rounds, the order rotated each round,
  pinned to an E-core (`taskset -c 9`), then to a P-core (`-c 0`).
machine: the laptop of the baseline (i7-1365U), on AC, powersave.
reading: the median, over the rounds, of a stage's p50 against fat's in the
  same round; minus is faster. The overall figures' 95% intervals are about
  ±1–2 points.

| | fat, v3 | thin | thin, v3 |
|---|---|---|---|
| all stages, geometric mean, E-core | −5.6% | +2.4% | −2.7% |
| all stages, geometric mean, P-core | −3.5% | +3.8% | +0.5% |
| stream a word, following the end (E / P) | −7.8 / −7.8% | +8.8 / +7.8% | +1.9 / +1.8% |
| a tool call starts and ends (E / P) | −7.9 / −12.1% | +0.6 / +6.4% | −1.4 / −6.7% |
| scroll 3 px (E; too short to read on P) | −19.5% | −3.9% | −25.0% |
| open a thread of 5,000 items (E / P) | −1.9 / −3.0% | +2.0 / −3.1% | −2.1 / +0.2% |
| clean build (fat: 257 s) | 263 s | 149 s | 143 s |

- **v3 is kept, for the packages** (`tools/release.py`). What gains is work
  that already takes a fraction of a millisecond, so it is less processor
  time and nothing one sees. The computers Kapelle is used on have v3; this
  laptop, for one, lacks v4 (AVX-512).
- **Fat LTO stays:** ThinLTO builds in 58% of the time, and its program is
  slower.
- Not measured: the service, and drawing on the GPU.

## Debug info, 2026-12-23

target: debug and test builds, with line tables only for the dependencies and
  `split-debuginfo = "unpacked"`, as zax has them.
command: the one-line edits of "Build time", in a worktree with a target
  folder of its own; the median of three, and the range. No other compiler
  ran during a sample.
machine: the laptop of the baseline (i7-1365U), on AC, powersave, the desktop
  in use. All of "before" was taken first, and its builds after an edit took
  two to four times as long as on 2026-12-20: read the times roughly.

| | before | after |
|---|---|---|
| the debug `kapelle` | 552 MB | 139 MB |
| target after `build` and `test --no-run` | 7.9 GB | 4.8 GB |
| clean `cargo build -p kapelle` | 190 s | 181 s |
| build, edit in the window | 6.3 s (4.7–8.8) | 4.8 s (1.7–6.8) |
| build, edit in `kapelle-core` | 7.4 s (6.4–11.6) | 3.2 s (3.2–3.9) |
| `test --workspace --no-run`, edits in both | 15.9 s (14.6–21.7) | 6.8 s (6.2–7.9) |
| `test --workspace --no-run`, edit in `kapelle-core` | 21.2 s (16.0–21.8) | 8.2 s (7.6–11.4) |

Kept. A panic's backtrace still names files and lines, in the dependencies
too, and gdb shows the variables of Kapelle's own code.

## Build time again, 2026-12-25

target: clean builds, and the release build, without a slower or a larger
  program.
command: `cargo build [--release] --locked -p kapelle --timings` into an
  empty target folder, once each, nothing else compiling; release with
  `RUSTFLAGS="-C target-cpu=x86-64-v3"`, as the packages. Edits: the one-line
  edits of "Build time", median of five. The program's speed:
  `zwin::bench::bench`, 25 to 33 rounds, the order rotated, `taskset -c 9`,
  each stage's p50 against the old settings' in the same round.
machine: the laptop of the baseline (i7-1365U), on AC, powersave. Under a
  full build it slows down: SQLite's file takes 31 s with little else
  running and 63 s in a clean build. Read the clean times to about ±5%.

| | before | after |
|---|---|---|
| clean release build | 279 s | 234 s |
| of it, `kapelle-core` alone | 52 s | 17 s |
| the release program | 24.59 MB | 23.19 MB |
| clean debug build | 191 s | 126 s |
| debug build, edit in the window | 1.2 s | 1.1 s |
| debug build, edit in `kapelle-core` | 2.9 s | 3.1 s |

The debug "before" already had the smaller SQLite. The window's bench, over all
stages: +0.2% (95%: −0.1 to +0.4) for 3 below, −0.5% (−0.6 to +0.1) for 5.
What changed:

1. **What only the build runs isn't optimised in debug builds.**
   `[profile.dev.package."*"]` holds for syn and the derive macros too, over
   cargo's own default for them: three builds of syn, 57 to 65 s each, and
   everything with a derive waited. 191 → 145 s; syn as a library (of
   `zvariant_utils`) and SQLite at `-O1` in debug, → 131 s. At `opt-level = 1`
   syn and core's macros made no edit faster and the clean build 12 s slower.
2. **SQLite at `-O2`, without FTS3, FTS5 and R-trees** (`.cargo/config.toml`).
   `kapelle-core` waits for this one C file: 47 s at `-O3`, 30 s at `-O2`, a
   quarter less again without those. 0.89 MB less program. The store's
   statements replayed in memory, `-O2` against `-O3`: −1.3 to 0.0%, and
   `json_extract` +1.4%.
3. **`kapelle-core` in 16 codegen units in release.** Fat LTO still optimises
   the program as one. 3% more program, which 2 more than pays for.
4. **A task's type is erased before tokio sees it** (`kapelle_core::task`), as
   zax does with its generics (its ledger, §20). Counted before optimising
   (`--emit=llvm-ir -C no-prepopulate-passes`), 9% of `kapelle-core`'s code was
   tokio's machinery for a task, compiled for each of some 85 spawns. Core's
   IR 3.14 → 2.95 million lines; the program 24.43 → 23.69 MB; the last step
   2.6% sooner (both at once, a P-core each). A task costs one more allocation.
5. **zax's views are erased at their first modifier** (zax's ledger, §26): the
   window's IR 1.91 → 1.72 million lines, the last step 4.6% sooner, 0.5 MB
   less program.
6. **The log's times are made here** (`kapelle_core::logging`): without
   `env_logger`'s jiff and regex, six crates and about 12 s of processor time
   less, off the longest chain. Its lines are the same to the byte.

Tried and not kept:

- JSON from bytes read as text, so that no type is compiled for both: 0.4%
  less of core's IR.
- 16 units for every crate: the program 6% larger, SQLite's saving aside, and
  the last step slower (151 s against 136 s): there is more to optimise.
- The window's crate split too: its own 23 s become 4 s with 16 units, but with
  4 the window is already 0.5% slower (95%: +0.4 to +0.8).
- `linker-plugin-lto` with rust-lld: the last step in 71 s instead of 135,
  but it is ThinLTO (see "Compiler flags"), and the program 10% larger. Full
  LTO there would write its code on every thread, but no rustc option was
  found that asks for it.

What is left of a release build is its last step, about 135 s on one thread:
2.5 s rustc, 23 s the window's crate, 107 s fat LTO. No generic
function is over 5% of the program's code, and no crate but Rust's `core`,
`kapelle-core`, the window and zax.
Before optimising, serde is a quarter of core's IR, for the most part
`Command` and `Event`.

## The work connection, 2026-12-25

target: what a `work` connection (another computer's files and commands)
  sends: the CBOR it is, that through one deflate stream each way, and the
  same messages as kwire values with raw bytes (kwire2) through one.
command: `tools/work-corpus.py > corpus.jsonl`, then
  `WORK_CORPUS=corpus.jsonl cargo test -p kapelle-core --lib work_measures --
  --ignored --nocapture`. The corpus: the last 1,500 tool calls of each of
  the four threads here with the most of them, 29.5 MB of messages.
machine: the laptop of the baseline (i7-1365U), the desktop in use.

| | to the PC | back | both, of the CBOR |
|---|---|---|---|
| CBOR | 5.77 MB | 23.70 MB | |
| CBOR, deflate 6 | 1.71 MB | 6.79 MB | 28.8% |
| kwire2, no deflate | 5.56 MB | 23.45 MB | 98.4% |
| kwire2, deflate 6 | 1.70 MB | 6.76 MB | 28.7% |

| deflate level | of the CBOR | speed |
|---|---|---|
| 1 | 38.5% | 117 MB/s |
| 2 | 31.9% | 99 MB/s |
| 3 | 29.8% | 72 MB/s |
| 4 | 29.4% | 69 MB/s |
| 6 | 28.8% | 41 MB/s |

- **There is no kwire2:** it would send 0.5% less than CBOR in deflate.
- **The connection is deflated, at level 2** (it wasn't compressed at all,
  though its design said so): a third of the bytes, about as fast as a
  gigabit network takes them.
- Not measured: pictures, which are compressed already and gain nothing
  either way; the relay.

## Searching the messages, 2026-12-29

target: one search of the sidebar's filter with "Include message text", by
  reading every message (`kapelle_core::search`), under 0.5 s.
command: `KAPELLE_SEARCH_DB=~/.local/share/kapelle/kapelle.sqlite cargo test
  -p kapelle-core --lib how_long_a_search -- --ignored --nocapture` (it only
  reads).
input: 226 threads, 108,745 items, 386 MB; 13,925 of them messages, 12 MB.
machine: the laptop of the baseline, the desktop in use, the file cached.

| words | threads found | time |
|---|---|---|
| `the` | 203 | 329–349 ms |
| `worktree` | 88 | 360 ms |
| nothing says it | 0 | 359 ms |

- **There is no full-text index**: it would change the database's format and
  have to be kept in step, for a third of a second off the service's thread.
- Most of it is SQLite reading each item's JSON for its kind; a column for the
  kind is what to add first, if it gets slow.

## Tool calls in parts, and the desktop's Rust in the Android app, 2026-12-30

target: an opened tool call read as what it did costs the window nothing
  that shows; on the phone, diffs and colours no slower than the Kotlin they
  replace, an opened call of up to 16 KB under 2 ms, no more slow frames,
  a start at most 10 ms longer, an APK at most 1 MB larger.

### The window

command: `zwin::bench::bench`, release, 3 rounds of each in turn (before:
  08c4de4; after: 13e642a), the laptop of the baseline, the desktop in use.

| what, p50 ms, three rounds | before | after |
|---|---|---|
| rows of 5,000 items (off the window) | 5.9, 6.8, 6.4 | 6.5, 7.0, 8.7 |
| open a thread of 5,000 items | 18.4, 17.5, 16.2 | 16.6, 17.7, 16.4 |
| switch threads | 10.7, 11.3, 10.5 | 11.5, 11.1, 10.9 |
| stream a word, following the end | 0.21, 0.22, 0.20 | 0.20, 0.22, 0.19 |

All 60,828 tool calls of this computer's chats, by
`crates/text/examples/calls.rs`: the slowest takes 6.7 ms (97 KB in and out),
the slowest of up to 16 KB 0.4 ms.

### The app, on a phone

command: `tools/perf/phone.py --apk …`, the bench builds of the commit that
  brought it (Kotlin's own diffs and colours) and of the branch's end, in
  turn: two rounds, three of the streamed reply.
machine: Galaxy S25 (SM-S931B), Android 17, over USB; the app compiled whole.

| what, median of each round | before | after |
|---|---|---|
| colour 4 KB, a streamed block | 128, 126 µs | 75, 78 µs |
| colour a 40-line diff | 30, 35 µs | 14, 16 µs |
| colour a 200 KB file | 6.2, 6.2 ms | 3.6, 3.9 ms |
| an edit as a diff | 16, 19 µs | 8, 9 µs |
| open a command of 100 lines | | 38, 46 µs |
| open a JSON reply of 7 KB | | 539, 521 µs |
| a row's title in words | | 2, 3 µs |
| a bare call into Rust, 4 KB | 8, 7 µs | 8, 8 µs |
| a cold start | 92, 95 ms | 91, 92 ms |

| slow frames | before | after |
|---|---|---|
| 20 flings through a long thread | 0.5 % of 1664 | 0.5 % of 1665 |
| three calls opened, 20 flings | 1.7 % | 1.9, 1.6 % |
| a reply of code streaming in | 15.8, 4.0, 8.7 % | 14.0, 3.2, 9.5 % |
| 256 KB on a line and 15,000 values opened | 3.4 %, 99th percentile 300 ms | 1.8, 1.4 %, 11 ms |

- Every limit is met. The Rust takes about half the Kotlin's time, its
  calls' copying counted.
- The streamed reply differs from round to round more than before from
  after: compare it only within a round. The first round of "before" drew a
  fifth of the frames of all others.

### The app, on an emulator

command: `tools/perf/phone.py --apk …` with the bench build of the commit
  that brought it (Kotlin's own diffs and colours) and of the branch's end.
machine: Android 13 on the same laptop, an emulator without a GPU: to
  compare the two by, not what a phone takes.

| what, median (95th percentile) | before | after |
|---|---|---|
| colour 4 KB, a streamed block | 580 (1008) µs | 271 (593) µs |
| colour a 40-line diff | 182 (231) µs | 80 (258) µs |
| colour a 200 KB file | 10.7 (17.6) ms | 10.9 (21.0) ms |
| an edit as a diff | 33 (41) µs | 18 (22) µs |
| open a command of 100 lines | | 77 (284) µs |
| open a JSON reply of 7 KB | | 885 (1493) µs |
| a row's title in words | | 3 (5) µs |
| a cold start | 706 ms | 690 ms |
| 20 flings through a long thread: slow frames | 82.2 % of 276 | 83.7 % of 270 |
| a reply of code streaming in: slow frames | 80.2 % of 484 | 82.2 % of 483 |

The release APK: 3.40 MB before (0.9.1), 4.16 MB after; 0.67 MB of it is the
library.

- A call into Rust and back copies its text and costs little beside the
  work: 1 µs for 100 bytes, about 11 µs for 4 KB. So a diff is asked for
  whole, where each of its lines was coloured by itself.
- One endless line of 250 KB as one wrapped text took 2 GB, and Android ended
  the app; in pieces of 4,000 characters the app stays at 171 MB. And 12,000
  rows of values ran it out of memory: a part shows 5,000 lines at most.
- Without a GPU nearly every frame is slow, before as after: the frames say
  only that they are no different.

## The phone's connection and Markdown in the desktop's Rust, 2026-12-30

target: no piece slower than the Kotlin it replaces, or by less than 0.1 ms;
  no more slow frames; a start at most 10 ms longer; an APK at most 1.5 MB
  larger.
command: `tools/perf/phone.py --apk …`, the bench builds of the branch's
  start (Kotlin's own connection, codec and Markdown) and of its end, in turn:
  two rounds of the pieces and the start, three of the streamed reply, one of
  the other frames (three and two commits before the end).
machine: Galaxy S25 (SM-S931B), Android 17, over USB, its lock screen on; the
  app compiled whole.

| what, median of each round | before | after |
|---|---|---|
| a thread's step in a list of 200, from sealed bytes to the app's state | 447, 332 µs | 112, 202 µs |
| read and style a 5 KB reply | 350, 524 µs | 271, 491 µs |
| open a thread of 150 rows | 2.6, 3.0 ms | 2.8, 2.8 ms |
| a streamed word | 5, 6 µs | 5, 9 µs |
| a cold start | 104, 102 ms | 108, 101 ms |

| slow frames | before | after |
|---|---|---|
| a reply of code streaming in | 3.2, 2.9, 9.2 % | 2.4, 3.8, 4.4 % |
| 20 flings through a long thread | 0.5 % of 1667 | 0.7 % of 1656 |
| three calls opened, 20 flings | 1.6 % | 1.6 % |
| 256 KB on a line and 15,000 values opened | 1.8 % | 1.1 % |

The bench APK: 4.17 MB before, 5.20 MB after.

- Every limit is met.
- The list of threads comes whole after each step of a turn, and at first took
  five times as long as in Kotlin (2.2 ms): all of it went over JNI as JSON.
  With only what changed handed on it was still 1.5 ms: the codec copied the
  list three times to patch it, where Kotlin's values were shared. Now what is
  kept is patched in place and lent. The window reads another computer's list
  with one copy less as well.

## A bad mobile network, 2026-12-29

target: a phone on very poor mobile data opens a thread and follows a turn
  while its connection keeps breaking.
command: `tools/kwire-corpus.py > corpus.jsonl`, then `KWIRE_CORPUS=corpus.jsonl
  cargo test -p kapelle-core --lib over_bad_networks -- --ignored --nocapture`
  (40 s). The host's and the client's real code over a simulated pipe with a
  bandwidth, a delay and cuts (`access/bad_network.rs`), under a clock of its
  own: the seconds are the network's, not the processor's.
input: the last 150 rows of the longest thread here, then 300 items of the
  second longest replayed as a turn, an event each 50 ms (173 s); the phone is
  back 1 s after each cut. Bytes are with 52 of TCP and IP a packet; TCP's own
  acknowledgements and lost packets aren't in it.
networks: EDGE 6 kB/s and 400 ms each way, 3G 60 kB/s and 150 ms, LTE 1 MB/s
  and 40 ms.

| network | cut every | thread open, kwire1 | kwire2 | to the phone, kwire1 | kwire2 |
|---|---|---|---|---|---|
| EDGE | never | 33.5 s | 6.5 s | 627 kB | 182 kB |
| EDGE | 60 s | 33.5 s | 6.5 s | 825 kB | 181 kB |
| EDGE | 20 s | never | 6.5 s | – | 177 kB |
| 3G | never | 4.0 s | 1.3 s | 631 kB | 213 kB |
| 3G | 20 s | 4.0 s | 1.3 s | 1,360 kB | 207 kB |
| LTE | never | 0.5 s | 0.3 s | 631 kB | 363 kB |
| LTE | 20 s | 0.5 s | 0.3 s | 1,363 kB | 353 kB |

- **An opening is what the phone shows.** Of the last 150 rows of 12 long
  threads, 87% was tools' input and output. Over the 57 threads of more than
  300 items, an opening was 84 kB at the median and 1.6 MB at most; without
  those and without subagents' steps it is 16 kB and 33 kB.
- **A cut costs what was on its way.** With kwire1 the sidebar and the thread
  went again each time, and an opening longer than the time between two cuts
  never ended.
- **The slower the link, the less goes:** text waits up to 250 ms for more of
  it, and what waits is merged. On LTE each 50 ms piece still goes by itself.
- **The price** is 12 to 16 kB from the phone in those three minutes, where it
  was 1 to 5: what came is confirmed.
- What was wrong whatever the codec: only a whole message counted as a sign of
  life, so one that took over 75 s was cut off and asked for again. Any byte
  counts now, for kwire1 and JSON too.
- Not measured: a real phone on a real bad network.
