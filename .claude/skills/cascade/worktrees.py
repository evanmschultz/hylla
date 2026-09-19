"""Per-job git worktrees for builders: create, remove, and recover after a crash.

A builder works on its OWN branch in its OWN worktree, never in `main/` (HYLLA §6: each cascade gets its
own branch and worktree, merged then deleted). Lenses keep their no-`.git` clones (`copies.py`): they
need no branch, and a clone has no git reach at all.

WHY THESE FLAGS, each measured or documented (docs/evidence/AGENT_ISOLATION_RESEARCH_2026-09-17.md):
- `--no-track` from a SHA: tracking writes `.git/config`, and concurrent adds then collide on its lock.
- `--lock --reason "... pid=N"`: a concurrent `git worktree prune` cannot remove a live job's worktree,
  and recovery can tell a dead job's worktree from a live one by the PID in the reason.
- One fcntl lock around every add and remove, because `flock(1)` is absent on this machine and git's
  own locks are per file, not per operation.

NOTHING HERE DELETES A BRANCH WITH UNMERGED WORK. `remove` uses `branch -d`, which refuses unmerged
commits; recovery REPORTS leftover branches rather than force-deleting them, because an abandoned
branch and an unmerged finished one look identical from here.
"""

import contextlib
import fcntl
import os
import re
import subprocess
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import reap  # noqa: E402

PREFIX = "cas-wt-"
BRANCH_PREFIX = "cas/"
_JOB = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,80}$")
_PID = re.compile(r"pid=(\d+)")


class WorktreeError(RuntimeError):
    pass


def _git(repo, *args, check=True):
    p = subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True)
    if check and p.returncode:
        raise WorktreeError(f"git {' '.join(args)}: {(p.stderr or p.stdout).strip()}")
    return p.stdout


def common_dir(repo):
    """The shared git dir every worktree of this repository points at."""
    d = _git(repo, "rev-parse", "--git-common-dir").strip()
    return os.path.realpath(d if os.path.isabs(d) else os.path.join(repo, d))


def lanes_root(repo):
    """Where job worktrees live: BESIDE every working tree, never inside one.

    A lane inside a working tree is a directory an ingest or a search of that tree would walk. With a
    bare repository (this project's layout) the lanes sit in the bare root beside `main/`; with an
    ordinary repository they sit in a sibling `<name>-lanes` directory.
    """
    common = common_dir(repo)
    if os.path.basename(common) == ".git":
        top = os.path.dirname(common)
        return os.path.join(os.path.dirname(top), os.path.basename(top) + "-lanes")
    return os.path.join(common, "lanes")


@contextlib.contextmanager
def _locked(repo):
    path = os.path.join(common_dir(repo), reap.WORKTREES_LOCK)
    with open(path, "a") as fh:
        fcntl.flock(fh, fcntl.LOCK_EX)
        try:
            yield
        finally:
            fcntl.flock(fh, fcntl.LOCK_UN)


def _check_job(job):
    if not _JOB.match(job):
        raise WorktreeError(f"job name {job!r} is not a safe branch/path component")


def _ensure_free(repo, paths, env, tmp_root, free, sweep):
    """Below the minimum, sweep finished scratch and re-measure; refuse only if still short.

    WHY AUTOMATIC: a full disk stalls every lane until a human deletes scratch the sweep can already
    prove finished. The sweep never trims the standing dirs; that stays an explicit choice. The
    caller holds cas-worktrees.lock, so the sweep must not take it again.
    """
    need = reap.min_free_bytes(env)
    if all(free(p) >= need for p in paths):
        return
    report = sweep(root=tmp_root, repo=repo, env=env, hold_worktrees_lock=False)
    failed = report.get("failed", [])
    for path, size, why in report["deleted"]:
        print(f"disk guard sweep: deleted {path} ({reap._gib(size)}): {why}", file=sys.stderr)
    for path, err in failed:
        print(f"disk guard sweep: FAILED delete {path}: {err}", file=sys.stderr)
    try:
        reap.check_free(paths, env=env, root=tmp_root, free=free)
    except reap.DiskGuardError as e:
        kept = "\n".join(f"  kept {p}: {why}" for p, why in report["kept"]) or "  (nothing kept)"
        notes = "".join(f"\n  NOTE {n}" for n in report["notes"])
        fails = "".join(f"\n  FAILED delete {p}: {err}" for p, err in failed)
        raise reap.DiskGuardError(f"{e}\nstill short after an automatic sweep that deleted "
                                  f"{len(report['deleted'])} paths{notes}{fails}\n{kept}") from None


def create(repo, job, base="HEAD", pid=None, tmp_root=None, env=None, free=None, sweep=None):
    """A locked worktree at `lanes/cas-wt-<job>` on new branch `cas/<job>`; returns its path.

    Before any git write, when the scratch volume or the repository's volume is under the declared
    `CASCADE_MIN_FREE_GIB`, sweeps finished scratch and refuses only if the volume is still short:
    a lane's cargo target dir is where the disk goes. The sweep runs inside the lock that registers
    lanes, so no lane can register between the sweep's worktree listing and its deletions.
    """
    _check_job(job)
    try:
        reap._check_id("lane", job)
    except reap.ReapError as e:
        raise WorktreeError(str(e)) from e
    sha = _git(repo, "rev-parse", "--verify", f"{base}^{{commit}}").strip()
    root = lanes_root(repo)
    os.makedirs(root, exist_ok=True)
    path = os.path.join(root, PREFIX + job)
    if os.path.exists(path):
        raise WorktreeError(f"{path} already exists; a job name is never reused while its lane lives")
    reason = f"cascade pid={pid or os.getpid()} job={job}"
    with _locked(repo):
        try:
            _ensure_free(repo, [reap._root(tmp_root), common_dir(repo)], env, tmp_root,
                         free or reap.free_bytes, sweep or reap.sweep)
        except (reap.ReapError, OSError) as e:
            raise WorktreeError(str(e)) from e
        _git(repo, "worktree", "add", "--lock", "--reason", reason, "--no-track",
             "-b", BRANCH_PREFIX + job, path, sha)
    return path


def remove(repo, job, delete_branch=True, tmp_root=None):
    """Remove the job's worktree, then its cargo target dirs; delete its branch only if fully merged.

    The target dirs go only once git no longer lists the worktree, and inside the lock, so a
    concurrent `create` of the same name cannot have its fresh build dir reaped. Returns what it did.
    """
    _check_job(job)
    path = os.path.join(lanes_root(repo), PREFIX + job)
    done = []
    with _locked(repo):
        if os.path.exists(path):
            _git(repo, "worktree", "unlock", path, check=False)
            _git(repo, "worktree", "remove", "--force", path)
            done.append(f"removed {path}")
        _git(repo, "worktree", "prune")
        if os.path.lexists(path) or any(
                lane["worktree"].rsplit("/", 1)[-1] == PREFIX + job for lane in list_lanes(repo)):
            done.append(f"KEPT target dirs of {job}: worktree still present")
        else:
            try:
                report = reap.reap_lane(job, root=tmp_root)
                done += [f"deleted {p}" for p in report["deleted"]]
                done += [f"REFUSED {p}: {why}" for p, why in report["refused"]]
            except reap.ReapError as e:
                done.append(f"REFUSED target dirs of {job}: {e}")
        if delete_branch:
            p = subprocess.run(["git", "-C", repo, "branch", "-d", BRANCH_PREFIX + job],
                               capture_output=True, text=True)
            done.append(f"deleted branch {BRANCH_PREFIX + job}" if p.returncode == 0
                        else f"KEPT branch {BRANCH_PREFIX + job}: {(p.stderr or '').strip()}")
    return done


def _alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False
    except PermissionError:
        return True


def list_lanes(repo):
    """Every job worktree git knows about, with its lock reason."""
    out, cur = [], {}
    for line in _git(repo, "worktree", "list", "--porcelain").splitlines() + [""]:
        if not line:
            if cur.get("worktree", "").rsplit("/", 1)[-1].startswith(PREFIX):
                out.append(cur)
            cur = {}
            continue
        key, _, val = line.partition(" ")
        cur[key] = val
    return out


def recover(repo):
    """Clean up after crashed jobs. Removes lanes whose owning PID is dead; never touches a live one.

    Returns a report: what was removed, what was kept because its owner lives, and every leftover
    `cas/*` branch with no worktree, which is reported for a human decision and never force-deleted.
    """
    report = {"removed": [], "kept_live": [], "orphan_branches": []}
    with _locked(repo):
        for lane in list_lanes(repo):
            path = lane["worktree"]
            m = _PID.search(lane.get("locked", ""))
            if m and _alive(int(m.group(1))):
                report["kept_live"].append(path)
                continue
            _git(repo, "worktree", "unlock", path, check=False)
            if os.path.exists(path):
                _git(repo, "worktree", "remove", "--force", path)
            report["removed"].append(path)
        _git(repo, "worktree", "prune")
        live = {lane.get("branch", "").removeprefix("refs/heads/") for lane in list_lanes(repo)}
        for ref in _git(repo, "for-each-ref", "--format=%(refname:short)",
                        f"refs/heads/{BRANCH_PREFIX}").split():
            if ref not in live:
                report["orphan_branches"].append(ref)
    return report
