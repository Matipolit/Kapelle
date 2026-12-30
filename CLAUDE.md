# Kapelle

## Versions

Kapelle has one version, in the workspace `Cargo.toml`
(`[workspace.package] version`); every crate takes it.

When a branch is merged to `main`, decide whether the version moves:

- **Minor** (0.4 → 0.5): a milestone (a stage of the plan is finished), or
  a change an older Kapelle can't read: the database format
  (`SCHEMA_VERSION` in `crates/core/src/store.rs`) moves up, or the
  protocol between two Kapelles changes so that an older one can't follow.
- **Patch** (0.4.0 → 0.4.1): everything else, new features included, as
  long as an older Kapelle can still read what this one writes. Minor
  numbers moved too easily when every feature bumped one.
- **1.0** is the user's call.

Several merges can share one bump if they land together. A bump is its own
commit right after the merge:

1. Set the version in `Cargo.toml` and run `cargo build` so `Cargo.lock`
   follows.
2. Add the version's section at the top of `CHANGELOG.md`: what came in,
   a line or a few.
3. Commit as `Version: <x.y.z>` (with `Cargo.lock`), then tag it:
   `git tag -a v<x.y.z> -m "Kapelle <x.y.z>"`.
4. Run `tools/sweep-target.py`. The new version gives kapelle-core and
   kapelle new build folders in the shared `target/`, and cargo never
   deletes the old ones (about 5 GB a bump, and `target/` once reached
   100 GB). It deletes nothing while cargo or rustc runs; then run it
   again later.

Packages (`tools/build-deb.py`, `tools/build-arch.py`) add the build's
time and commit to the version themselves; don't bump for a rebuild.

## Disk

Every worktree builds into the main checkout's `target/`, which only
grows. Besides after a version bump, run `tools/sweep-target.py` when
`du -sh target` passes about 20 GB or the disk runs low: it deletes the
builds that a newer one of the same crate replaced and that weren't used
for two days (`--dry-run` says how much would go). Never `cargo clean`.

## Tests

Each crate's integration tests are one binary (`autotests = false`):
each file of `crates/core/tests/` and of `crates/app/tests/` is a module
of that folder's `main.rs`, and a new file must be added there (a test
fails until it is). Run one file's tests with
`cargo test -p <kapelle-core|kapelle> --test integration <file>::`.

What the Android app shares with the window is in `crates/text` (what is
made of text) and `crates/wire` (the connection): write a rule both need
there, not once more in Kotlin. The rules for tool calls can be tried on
this computer's own chats with `crates/text/examples/calls.rs`. The app's
tests (`cd android && ./gradlew :app:testDebugUnitTest`) build and load it
too. The list of threads is laid out on each side, over what it holds: both
are held to `crates/core/tests/fixtures/sidebar.json`.

## Formatting

The code isn't kept in rustfmt's default style: never run `cargo fmt`
over the tree. Match the surrounding code by hand.

## Layout

README.md's "Where things are" maps the crates. Two conventions keep it
that way:

- The window (`crates/app/src/zwin/`) keeps what its views read in
  `state.rs`'s `Shown`: a new property is a signal there, set only when it
  changed. What only its logic reads goes in `Win`. Logic that needs no
  drawing goes in `crates/app/src/shared/` or `kapelle_core::window`.
- "machine" names where a project's commands and files are, reached
  through its machine service: another computer, over ssh or a paired
  connection, or this one's own (`core::machine`, `service/machine_*`);
  "computer" names a paired Kapelle whose projects the window shows
  (`window::computers`); "remote" names remote access only
  (`core::access`). Keep new names to that. What the user reads says
  "computer" for all of them (`zwin/words_test.rs` checks).
