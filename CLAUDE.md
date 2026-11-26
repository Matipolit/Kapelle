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

Packages (`tools/build-deb.py`, `tools/build-arch.py`) add the build's
time and commit to the version themselves; don't bump for a rebuild.

## Formatting

The code isn't kept in rustfmt's default style: never run `cargo fmt`
over the tree. Match the surrounding code by hand.
