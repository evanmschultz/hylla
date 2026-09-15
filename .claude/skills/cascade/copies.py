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

THE SUPERVISOR USES SLOTS, NOT FRESH COPIES. Cargo keys a workspace crate's artifacts on its source
path, so every fresh random path rebuilds the workspace crates into the shared gate dir under new
names that nothing ever reuses or deletes. A slot keeps ONE path per concurrent job: its artifacts are
overwritten and reused, so the gate dir is bounded by the slot count instead of growing every run.
A slot is resynced from the live tree before each job and deleted when the run ends.

A RESYNC MUST NEVER LEAVE A FILE OLDER THAN AN ARTIFACT BUILT FROM DIFFERENT BYTES. Cargo decides
freshness by mtime, and a clone keeps the source's mtime: restore a mutated file with its old mtime
and Cargo serves the artifact compiled from the mutation, a false result nothing reports. So every
file that changed on EITHER side since the last sync is rewritten with a fresh mtime, and a new slot
is stamped fresh throughout, because the gate dir may hold that path's artifacts from an earlier run.

    python3 -B copies.py make <label>     print a fresh copy's path
    python3 -B copies.py remove <path>    delete one copy
    python3 -B copies.py sweep            delete every copy and slot left by a dead run
"""

import fcntl
import os
import shutil
import stat
import subprocess
import sys
import tempfile
import time

SKILL = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(os.path.dirname(SKILL)))
PREFIX = "cas-copy-"
SLOT_PREFIX = PREFIX + "slot-"
EXCLUDE = frozenset({".git", "target", "graphify-out"})


def root():
    return os.path.realpath(tempfile.gettempdir())


def _clone_into(src, dest):
    for entry in sorted(os.listdir(src)):
        if entry in EXCLUDE:
            continue
        r = subprocess.run(["cp", "-cRp", os.path.join(src, entry), dest], capture_output=True, text=True)
        if r.returncode:
            raise OSError(f"clone of {entry} failed: {(r.stderr or r.stdout).strip()[:200]}")


def make_copy(label, src=REPO, base=None):
    """A fresh clone of `src` minus EXCLUDE; returns its path. Refuses to leave a partial copy."""
    safe = "".join(c if c.isalnum() or c in "-_" else "_" for c in label)[:60]
    dest = tempfile.mkdtemp(prefix=f"{PREFIX}{safe}-", dir=base or root())
    try:
        _clone_into(src, dest)
    except BaseException:
        remove_copy(dest, base=base)
        raise
    return dest


TMP_ROOTS = ("/private/tmp",)


def tmp_entries(roots=None):
    """Every top-level entry of the temp roots agents write to: the system temp dir and /private/tmp."""
    out = set()
    for r in {os.path.realpath(x) for x in (roots or TMP_ROOTS + (root(),))}:
        try:
            out.update(os.path.join(r, e) for e in os.listdir(r))
        except OSError:
            continue
    return out


def is_cargo_target(path):
    """A Cargo target dir marks itself with CACHEDIR.TAG; a repo copy or an evidence dir does not."""
    return (not os.path.islink(path) and os.path.isdir(path)
            and os.path.isfile(os.path.join(path, "CACHEDIR.TAG")))


def _build_locks(path, depth=2):
    top = path.rstrip(os.sep).count(os.sep)
    for dirpath, dirnames, filenames in os.walk(path):
        if dirpath.count(os.sep) - top >= depth:
            dirnames[:] = []
        if ".cargo-lock" in filenames:
            yield os.path.join(dirpath, ".cargo-lock")


def remove_cargo_target(path):
    """Delete a Cargo target dir unless a build holds its lock; True when it is gone."""
    if not is_cargo_target(path):
        return False
    for lock in _build_locks(path):
        try:
            with open(lock, "a") as fh:
                fcntl.flock(fh, fcntl.LOCK_EX | fcntl.LOCK_NB)
                fcntl.flock(fh, fcntl.LOCK_UN)
        except OSError:
            return False
    shutil.rmtree(path, ignore_errors=True)
    return not os.path.exists(path)


def size_gib(path):
    r = subprocess.run(["du", "-sk", path], capture_output=True, text=True)
    try:
        return round(int(r.stdout.split()[0]) / (1024 * 1024), 1)
    except (IndexError, ValueError):
        return -1.0


def _sig(path):
    """What identifies one entry's state: type plus, for a file, size, mtime, ctime and mode."""
    st = os.lstat(path)
    if stat.S_ISLNK(st.st_mode):
        return ("L", os.readlink(path))
    if stat.S_ISDIR(st.st_mode):
        return ("D",)
    if stat.S_ISREG(st.st_mode):
        return ("F", st.st_size, st.st_mtime_ns, st.st_ctime_ns, stat.S_IMODE(st.st_mode))
    return ("O",)


def scan(top):
    """{relative path: signature} for `top` minus EXCLUDE at its root; symlinked dirs are not entered."""
    out = {}
    for dirpath, dirnames, filenames in os.walk(top):
        rel_dir = os.path.relpath(dirpath, top)
        at_root = rel_dir == "."
        kept = []
        for name in dirnames + filenames:
            if at_root and name in EXCLUDE:
                continue
            rel = name if at_root else os.path.join(rel_dir, name)
            try:
                out[rel] = _sig(os.path.join(dirpath, name))
            except FileNotFoundError:
                continue
            if out[rel] == ("D",) and name in dirnames:
                kept.append(name)
        dirnames[:] = kept
    return out


def _clear(path):
    if os.path.islink(path) or (os.path.exists(path) and not os.path.isdir(path)):
        os.unlink(path)
    elif os.path.isdir(path):
        shutil.rmtree(path)


def _stamp_fresh(top):
    now = time.time()
    for dirpath, _dirnames, filenames in os.walk(top):
        for name in filenames:
            p = os.path.join(dirpath, name)
            if not os.path.islink(p):
                os.utime(p, (now, now))


class Slot:
    """One reusable mutation copy at a fixed path; `ready()` makes it match the live tree."""

    def __init__(self, index, src=REPO, base=None):
        self.index, self.src, self.base = index, src, base
        self.path = os.path.join(base or root(), f"{SLOT_PREFIX}{index}")
        self.manifest = {}

    def ready(self):
        """Create the slot or resync it; returns the number of entries rewritten."""
        if not os.path.isdir(self.path):
            os.mkdir(self.path)
            try:
                _clone_into(self.src, self.path)
                _stamp_fresh(self.path)
            except BaseException:
                self.remove()
                raise
            live, mine = scan(self.src), scan(self.path)
            self.manifest = {rel: (sig, mine.get(rel)) for rel, sig in live.items()}
            return len(live)
        return self.sync()

    def sync(self):
        live, mine = scan(self.src), scan(self.path)
        for rel in sorted(set(mine) - set(live), key=lambda r: r.count(os.sep), reverse=True):
            _clear(os.path.join(self.path, rel))
        rewritten, manifest = 0, {}
        for rel in sorted(live, key=lambda r: r.count(os.sep)):
            want, have, dest = live[rel], mine.get(rel), os.path.join(self.path, rel)
            if want == ("D",):
                if have != ("D",) or not os.path.isdir(dest):
                    _clear(dest)
                    os.makedirs(dest, exist_ok=True)
                    rewritten += 1
                manifest[rel] = (want, ("D",))
                continue
            if have is not None and self.manifest.get(rel) == (want, have):
                manifest[rel] = (want, have)
                continue
            # Rewritten, never cloned: a fresh write is what gives the file a new mtime.
            _clear(dest)
            if want[0] == "L":
                os.symlink(want[1], dest)
            elif want[0] == "F":
                shutil.copyfile(os.path.join(self.src, rel), dest)
                os.chmod(dest, want[4])
            else:
                continue
            rewritten += 1
            manifest[rel] = (want, _sig(dest))
        self.manifest = manifest
        return rewritten

    def remove(self):
        self.manifest = {}
        if os.path.lexists(self.path):
            return remove_copy(self.path, base=self.base)
        return True


class SlotPool:
    """A fixed set of slots, one per concurrent job; `close()` deletes all of them."""

    def __init__(self, size, src=REPO, base=None):
        self.slots = [Slot(i, src=src, base=base) for i in range(size)]
        self.free = list(range(size))

    def acquire(self):
        if not self.free:
            raise OSError("no free mutation slot")
        i = self.free.pop(0)
        try:
            self.slots[i].ready()
        except BaseException:
            self.free.insert(0, i)
            raise
        return self.slots[i]

    def release(self, slot):
        if slot.index not in self.free:
            self.free.append(slot.index)
            self.free.sort()

    def close(self):
        """Delete every slot; True when none remains on disk."""
        return all([s.remove() for s in self.slots])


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
