# Kapelle

## Versions

Kapelle has one version, in the workspace `Cargo.toml`
(`[workspace.package] version`); both crates take it.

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

## Formatting

The code isn't kept in rustfmt's default style: never run `cargo fmt`
over the tree. Match the surrounding code by hand.

## Layout

README.md's "Where things are" maps the crates. Two conventions keep it
that way:

- A new window property is one line in `crates/app/src/ui/session.rs`
  (under the signal that says it changed), and a slot that only sends a
  command is one line in `ui/backend.rs`'s `commands`. The test
  `what_qml_uses_exists` fails if the QML uses a slot or property the Rust
  side doesn't have.
- The window drawn with zax (`crates/app/src/zwin/`, the default; the Qt
  window is `--qt`) keeps what
  its views read in `state.rs`'s `Shown` (a signal each, set only when it
  changed) and what only its logic reads in `Win`. Its rules are the Qt
  window's (`ui::state`): a change to one belongs in the other too, until
  the Qt window goes.
- "machine" names projects on another computer over ssh
  (`core::machine`, `service/machine_*`); "remote" names remote access
  only (`core::access`). Keep new names to that.
