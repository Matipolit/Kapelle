#!/usr/bin/env python3
"""Deletes the old builds cargo leaves in Kapelle's target/debug.

Cargo never deletes a build: each build of a crate that differs (another
version of Kapelle, other features, another worktree's dependencies) goes
in a folder of its own, `build/<crate>/<hash>/`, and so does its
incremental cache, `incremental/<crate>-<hash>/`. A version bump makes new
ones for kapelle-core and kapelle, and the shared target grew to 100 GB.

A folder goes when a newer one of the same unit (the same crate, built as
the same kind of thing) is there and it wasn't used for DAYS days
(default 2). A crate with one build keeps it, however old: a dependency
built once stays built. target/release and target/debian are left alone.

Nothing is deleted while cargo or rustc runs anywhere, since another
session may be building in the shared target.

    tools/sweep-target.py [--dry-run] [--days DAYS]
"""
import argparse
import os
import pathlib
import shutil
import subprocess
import sys
import time

root = pathlib.Path(__file__).resolve().parent.parent
# The worktrees' target is a link to the main checkout's.
debug = (root / "target").resolve() / "debug"


def newest_write(path):
    newest = path.lstat().st_mtime
    for folder, _, files in os.walk(path):
        for name in files:
            try:
                newest = max(newest, os.lstat(os.path.join(folder, name)).st_mtime)
            except FileNotFoundError:
                pass
    return newest


def last_use(path):
    """When the build in `path` was last written or used: cargo reads a
    fingerprint's hash (the file beside its .json) to see that a build is
    still good, which sets its access time (at most once a day, with
    relatime) even when nothing is built."""
    times = [newest_write(path)]
    prints = path / "fingerprint"
    if prints.is_dir():
        times += [p.lstat().st_atime for p in prints.iterdir() if p.suffix != ".json"]
    return max(times)


def size(path):
    total = 0
    for folder, _, files in os.walk(path):
        for name in files:
            try:
                total += os.lstat(os.path.join(folder, name)).st_size
            except FileNotFoundError:
                pass
    return total


def units():
    """Each build folder with the unit it is of: `(unit, folder)`."""
    build = debug / "build"
    if build.is_dir():
        for crate in build.iterdir():
            for folder in crate.iterdir():
                # What its fingerprints are of: `lib-kapelle_core`, a test, a build script.
                prints = folder / "fingerprint"
                kinds = sorted(p.name for p in prints.glob("*.json")) if prints.is_dir() else []
                yield (crate.name, tuple(kinds)), folder
    incremental = debug / "incremental"
    if incremental.is_dir():
        for folder in incremental.iterdir():
            yield ("incremental", folder.name.rsplit("-", 1)[0]), folder


def main():
    parser = argparse.ArgumentParser(description="Delete cargo's old builds in Kapelle's target/debug.")
    parser.add_argument("--dry-run", action="store_true", help="say what would go, delete nothing")
    parser.add_argument("--days", type=float, default=2, help="keep what was used in this many days (2)")
    args = parser.parse_args()

    running = [name for name in ("cargo", "rustc") if subprocess.run(["pgrep", "-x", name], capture_output=True).returncode == 0]
    if running and not args.dry_run:
        print(f"{' and '.join(running)} running: nothing deleted, try again when no build runs", file=sys.stderr)
        return 1

    by_unit = {}
    for unit, folder in units():
        by_unit.setdefault(unit, []).append((last_use(folder), folder))

    cutoff = time.time() - args.days * 86400
    doomed = []
    for builds in by_unit.values():
        builds.sort(reverse=True)
        doomed += [folder for used, folder in builds[1:] if used < cutoff]

    freed = 0
    for folder in doomed:
        freed += size(folder)
        if not args.dry_run:
            shutil.rmtree(folder, ignore_errors=True)
    verb = "would free" if args.dry_run else "freed"
    print(f"{len(doomed)} old builds, {verb} {freed / 1e9:.1f} GB")
    return 0


if __name__ == "__main__":
    sys.exit(main())
