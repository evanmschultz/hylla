"""Isolated mutation copies: where a review lens breaks the code, watches the test go red, and restores.

Both lenses mutate, in any family: a lens never edits the live tree, and two lenses never share a copy.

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


# What Cargo itself puts at a target dir's root. Anything else there — a verdict, a mutant, a probe's
# stdout — may be evidence, so a dir carrying it is never deleted.
CARGO_ROOT_ENTRIES = frozenset({
    "CACHEDIR.TAG", ".rustc_info.json", ".future-incompat-report.json", ".package-cache",
    ".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock",
    "debug", "release", "doc", "tmp", "nextest", "llvm-cov-target", "package", "criterion", "build",
})
LOCK_NAMES = (".cargo-lock", ".cargo-build-lock", ".cargo-artifact-lock")
# Artifact trees hold no locks and are huge; walking them would make every check a full scan.
LOCKLESS_DIRS = frozenset({"deps", "build", "incremental", ".fingerprint", "examples"})
QUIET_SECONDS = 600


def _is_triple(name):
    return name.count("-") >= 2 and name.replace("-", "").replace("_", "").isalnum()


def is_cargo_target(path):
    """A Cargo target dir: CACHEDIR.TAG plus `.rustc_info.json`, and nothing at its root Cargo did not put there."""
    if os.path.islink(path) or not os.path.isdir(path):
        return False
    try:
        entries = os.listdir(path)
    except OSError:
        return False
    return ("CACHEDIR.TAG" in entries and ".rustc_info.json" in entries
            and all(e in CARGO_ROOT_ENTRIES or _is_triple(e) for e in entries))


def _busy(path, now=None):
    """Why a target dir must be left alone: a held build lock, or a write within QUIET_SECONDS."""
    now = time.time() if now is None else now
    for dirpath, dirnames, filenames in os.walk(path):
        dirnames[:] = [d for d in dirnames if d not in LOCKLESS_DIRS]
        try:
            if now - os.stat(dirpath).st_mtime < QUIET_SECONDS:
                return f"written within {QUIET_SECONDS}s: {dirpath}"
        except OSError:
            return f"unreadable: {dirpath}"
        for name in filenames:
            if name in LOCK_NAMES:
                try:
                    with open(os.path.join(dirpath, name), "a") as fh:
                        fcntl.flock(fh, fcntl.LOCK_EX | fcntl.LOCK_NB)
                        fcntl.flock(fh, fcntl.LOCK_UN)
                except OSError:
                    return f"build lock held: {os.path.join(dirpath, name)}"
    return None


def remove_cargo_target(path, protected=(), now=None):
    """Delete an idle Cargo target dir; (removed, reason) — reason names why it was kept."""
    real = os.path.realpath(path)
    if any(real == os.path.realpath(p) for p in protected):
        return False, "a standing gate dir, never deleted"
    if not is_cargo_target(path):
        return False, "not a pure Cargo target dir"
    busy = _busy(path, now=now)
    if busy:
        return False, busy
    shutil.rmtree(path, ignore_errors=True)
    return not os.path.exists(path), None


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


def _excluded(dirpath, name, at_root):
    """EXCLUDE at the root; a nested `.git` or Cargo target dir anywhere."""
    if at_root and name in EXCLUDE:
        return True
    p = os.path.join(dirpath, name)
    return (name == ".git" or (name == "target" and os.path.isfile(os.path.join(p, "CACHEDIR.TAG")))) \
        and not os.path.islink(p)


def scan(top, excluded=None):
    """{relative path: signature} for `top` minus excluded entries; symlinked dirs are not entered.

    `excluded`, when a list, collects the relative paths skipped, so a slot can delete what a job
    left there.
    """
    out = {}
    for dirpath, dirnames, filenames in os.walk(top):
        rel_dir = os.path.relpath(dirpath, top)
        at_root = rel_dir == "."
        kept = []
        for name in dirnames + filenames:
            rel = name if at_root else os.path.join(rel_dir, name)
            if _excluded(dirpath, name, at_root):
                if excluded is not None:
                    excluded.append(rel)
                continue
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
            # THE LIVE SCAN COMES FIRST. A file that changes while the clone runs then differs from
            # the recorded live signature, so the next sync rewrites it instead of trusting the clone.
            live = scan(self.src)
            os.mkdir(self.path)
            try:
                _clone_into(self.src, self.path)
                nested = []
                scan(self.path, nested)
                for rel in nested:
                    _clear(os.path.join(self.path, rel))
                _stamp_fresh(self.path)
            except BaseException:
                self.remove()
                raise
            mine = scan(self.path)
            self.manifest = {rel: (sig, mine.get(rel)) for rel, sig in live.items()}
            return len(live)
        return self.sync()

    def sync(self):
        trash = []
        live, mine = scan(self.src), scan(self.path, trash)
        for rel in sorted(set(mine) - set(live), key=lambda r: r.count(os.sep), reverse=True):
            _clear(os.path.join(self.path, rel))
        for rel in trash:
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
            try:
                if want[0] == "L":
                    os.symlink(want[1], dest)
                elif want[0] == "F":
                    shutil.copyfile(os.path.join(self.src, rel), dest)
                    os.chmod(dest, want[4])
                else:
                    continue
            except FileNotFoundError:
                # Deleted from the live tree mid-sync: absent here too, and unrecorded, so the next
                # sync decides from a fresh scan.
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


def sweep(base=None, slots_only=False):
    """Delete copies under the temp root. The supervisor sweeps SLOTS only, under the run lock; a manual
    `copies.py make` copy may be in use by an Agent-tool lens, so only an explicit `copies.py sweep`
    deletes those."""
    parent = base or root()
    gone = []
    for entry in sorted(os.listdir(parent)):
        p = os.path.join(parent, entry)
        wanted = entry.startswith(SLOT_PREFIX if slots_only else PREFIX)
        if wanted and os.path.isdir(p) and remove_copy(p, base=base):
            gone.append(p)
    return gone


class RunLock:
    """One supervisor per temp root: slot paths are fixed, so a second run would share and sweep them."""

    def __init__(self, base=None):
        self.path = os.path.join(base or root(), "cas-supervisor.lock")
        self.fh = None

    def acquire(self):
        """True when this process now holds the lock; False when another supervisor does."""
        self.fh = open(self.path, "a")
        try:
            fcntl.flock(self.fh, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            self.fh.close()
            self.fh = None
            return False
        return True

    def release(self):
        if self.fh:
            fcntl.flock(self.fh, fcntl.LOCK_UN)
            self.fh.close()
            self.fh = None


if __name__ == "__main__":
    args = sys.argv[1:]
    if args[:1] == ["make"] and len(args) == 2:
        # A label names the temp directory and nothing else; rebuilt from its characters so it
        # carries no path identity from argv.
        print(make_copy("".join(ch for ch in args[1])))
    elif args[:1] == ["remove"] and len(args) == 2:
        print("removed" if remove_copy(args[1]) else "NOT removed")
    elif args == ["sweep"]:
        if not RunLock().acquire():
            print("a supervisor holds the run lock; its slots are in use — not sweeping")
            raise SystemExit(1)
        print(f"swept {len(sweep())}")
    else:
        print(__doc__)
        raise SystemExit(2)
