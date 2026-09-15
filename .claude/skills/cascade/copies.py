"""Isolated mutation copies: where a review lens breaks the code, watches the test go red, and restores.

Both lenses mutate, in any family (developer ruling 2026-09-15, superseding DL-291's read-only clause
for mutation): a lens never edits the live tree, and two lenses never share one — each gets its own
clone, discarded when it finishes.

A COPY IS A FILESYSTEM CLONE, NEVER A GIT WORKTREE. `git worktree add` writes metadata into the real
repository that outlives a crashed job, and this worktree's `.git` is a FILE pointing at the bare
repository's per-worktree state, so a copied `.git` would share the real index — a `git status` in the
copy can rewrite it. So `.git` is excluded, along with the build and graph caches a lens has no reason
to clone: nothing about a copy touches git, and deleting the directory removes every trace.

`cp -c` clones on APFS, so a copy costs metadata, not bytes.

    python3 -B copies.py make <label>     print a fresh copy's path
    python3 -B copies.py remove <path>    delete one copy
    python3 -B copies.py sweep            delete every copy left by a dead run
"""

import os
import shutil
import subprocess
import sys
import tempfile

SKILL = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(os.path.dirname(SKILL)))
PREFIX = "cas-copy-"
EXCLUDE = frozenset({".git", "target", "graphify-out"})


def root():
    return os.path.realpath(tempfile.gettempdir())


def make_copy(label, src=REPO, base=None):
    """A fresh clone of `src` minus EXCLUDE; returns its path. Refuses to leave a partial copy."""
    safe = "".join(c if c.isalnum() or c in "-_" else "_" for c in label)[:60]
    dest = tempfile.mkdtemp(prefix=f"{PREFIX}{safe}-", dir=base or root())
    try:
        for entry in sorted(os.listdir(src)):
            if entry in EXCLUDE:
                continue
            r = subprocess.run(["cp", "-cRp", os.path.join(src, entry), dest],
                               capture_output=True, text=True)
            if r.returncode:
                raise OSError(f"clone of {entry} failed: {(r.stderr or r.stdout).strip()[:200]}")
    except BaseException:
        remove_copy(dest, base=base)
        raise
    return dest


def is_copy(path, base=None):
    real = os.path.realpath(path)
    parent = os.path.realpath(base or root())
    return os.path.dirname(real) == parent and os.path.basename(real).startswith(PREFIX)


def remove_copy(path, base=None):
    """Delete a copy. Refuses any path this module did not mint, so a bad argument cannot reach the tree."""
    if not path or not is_copy(path, base=base):
        raise ValueError(f"{path!r} is not a mutation copy")
    shutil.rmtree(path, ignore_errors=True)
    return not os.path.exists(path)


def sweep(base=None):
    """Delete every copy under the temp root; run at supervisor start, when none can be in use."""
    parent = base or root()
    gone = []
    for entry in sorted(os.listdir(parent)):
        p = os.path.join(parent, entry)
        if entry.startswith(PREFIX) and os.path.isdir(p) and remove_copy(p, base=base):
            gone.append(p)
    return gone


if __name__ == "__main__":
    args = sys.argv[1:]
    if args[:1] == ["make"] and len(args) == 2:
        # A label names the temp directory and nothing else; rebuilt from its characters so it
        # carries no path identity from argv.
        print(make_copy("".join(ch for ch in args[1])))
    elif args[:1] == ["remove"] and len(args) == 2:
        print("removed" if remove_copy(args[1]) else "NOT removed")
    elif args == ["sweep"]:
        print(f"swept {len(sweep())}")
    else:
        print(__doc__)
        raise SystemExit(2)
