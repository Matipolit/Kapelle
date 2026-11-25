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
service's thread; see `ui.rs`).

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
