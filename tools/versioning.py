"""The version a package of Kapelle is given.

Each build is newer than the one before, so installing it always upgrades:
the program's version, then the time of the build (UTC) and the commit it
was built from, `.dirty` when the tree had changes not committed.

>>> from datetime import datetime, timezone
>>> at = datetime(2026, 11, 26, 9, 41, 12, tzinfo=timezone.utc)
>>> snapshot("0.1.0", at, "11ef0c2", dirty=False)
'0.1.0+20261126094112.g11ef0c2'
>>> snapshot("0.1.0", at, "11ef0c2", dirty=True)
'0.1.0+20261126094112.g11ef0c2.dirty'
"""

from datetime import datetime, timezone
from pathlib import Path
import subprocess


def snapshot(version, at, commit, dirty):
    stamp = f"{version}+{at.astimezone(timezone.utc):%Y%m%d%H%M%S}.g{commit}"
    return f"{stamp}.dirty" if dirty else stamp


def package_version(version, root):
    """`version` as a snapshot of the tree at `root`, built now."""
    def git(*args):
        return subprocess.run(["git", *args], cwd=root, capture_output=True, text=True)

    commit = git("rev-parse", "--short=7", "HEAD").stdout.strip() or "unknown"
    # Changes to tracked files only: an untracked file isn't part of the build.
    dirty = git("diff", "--quiet", "HEAD").returncode != 0
    return snapshot(version, datetime.now(timezone.utc), commit, dirty)


if __name__ == "__main__":
    import doctest

    raise SystemExit(doctest.testmod().failed)
