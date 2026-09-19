"""worktrees.py against a THROWAWAY repository: create, remove, crash recovery, and what must survive.

Every case runs in a fresh temp repo, never this project's, so no test can touch real branches.
"""

import fcntl
import os
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import worktrees as wt  # noqa: E402

checks = []


def check(name, ok, detail=""):
    checks.append((name, bool(ok), detail))


def git(repo, *args):
    return subprocess.run(["git", "-C", repo, *args], capture_output=True, text=True,
                          check=True).stdout


def fresh_repo(tmp):
    repo = os.path.join(tmp, "proj")
    os.makedirs(repo)
    git(repo, "init", "-q", "-b", "main")
    git(repo, "config", "user.email", "t@example.invalid")
    git(repo, "config", "user.name", "t")
    with open(os.path.join(repo, "a.txt"), "w") as fh:
        fh.write("a\n")
    git(repo, "add", "a.txt")
    git(repo, "commit", "-q", "-m", "seed")
    return repo


def attempt(fn):
    try:
        return fn(), None
    except Exception as e:  # noqa: BLE001
        return None, e


def mkdirs(*paths):
    for p in paths:
        os.makedirs(os.path.join(p, "debug"), exist_ok=True)


# The scratch root must sit under /private/tmp (reap refuses any other), so it is a fresh dir there.
with tempfile.TemporaryDirectory() as tmp, \
        tempfile.TemporaryDirectory(dir="/private/tmp", prefix="wt-test-") as scratch:
    repo = fresh_repo(tmp)
    wt.reap.TMP_ROOT = scratch

    # DISK GUARD: runs before any git write
    os.environ.pop(wt.reap.MIN_FREE_VAR, None)
    _, err = attempt(lambda: wt.create(repo, "guard"))
    check("create refuses when the free-space minimum is undeclared, naming the variable",
          isinstance(err, wt.WorktreeError) and wt.reap.MIN_FREE_VAR in str(err), repr(err))
    _, err = attempt(lambda: wt.create(repo, "guard", env={wt.reap.MIN_FREE_VAR: "5"},
                                       free=lambda p: 2**30))
    check("below the minimum with no declared idle window, create refuses naming it",
          isinstance(err, wt.WorktreeError) and wt.reap.IDLE_VAR in str(err), repr(err))

    # AUTOMATIC SWEEP below the minimum: injected clock, lsof listing and registry
    env = {wt.reap.MIN_FREE_VAR: "5", wt.reap.IDLE_VAR: "6"}
    reg = os.path.join(tmp, "live.json")
    lsof_text = lambda: "p1\nfcwd\nn/nowhere\n"  # noqa: E731
    sweeps = []

    def lock_is_free():
        with open(os.path.join(wt.common_dir(repo), "cas-worktrees.lock"), "a") as fh:
            try:
                fcntl.flock(fh, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                return False
            fcntl.flock(fh, fcntl.LOCK_UN)
            return True

    def fake_sweep(**kw):
        sweeps.append(dict(kw, lock_free=lock_is_free()))
        return wt.reap.sweep(lsof=lsof_text, registry=reg, uid=4242, **kw)

    dead = os.path.join(scratch, "hylla-gate-lane-deadlane-mobile")
    live_unit = os.path.join(scratch, "hylla-gate-mut-BIG")
    std_inc = os.path.join(scratch, "hylla-gate", "debug", "incremental")
    mkdirs(dead, live_unit, std_inc)
    two_days_ago = time.time() - 48 * 3600
    for d in (os.path.join(dead, "debug"), dead):
        os.utime(d, (two_days_ago, two_days_ago))
    wt.reap.live_add("BIG", reg)
    freed = lambda p: 10 * 2**30 if not os.path.exists(dead) else 2**30  # noqa: E731
    path = attempt(lambda: wt.create(repo, "swept", env=env, free=freed, sweep=fake_sweep))
    check("create sweeps, re-measures, and succeeds when the sweep frees enough",
          path[1] is None and os.path.isdir(path[0]) and not os.path.exists(dead) and len(sweeps) == 1,
          repr(path))
    check("the automatic sweep never trims the standing dirs",
          os.path.isdir(std_inc) and not sweeps[0].get("trim_standing"), str(sweeps))
    check("the automatic sweep keeps a live-registry unit", os.path.isdir(live_unit), "")
    check("create sweeps INSIDE cas-worktrees.lock, so no lane registers mid-sweep",
          sweeps and sweeps[0]["lock_free"] is False, str(sweeps))
    check("create's sweep does not re-take the lock it already holds",
          sweeps and sweeps[0].get("hold_worktrees_lock") is False, str(sweeps))
    wt.remove(repo, "swept")

    def failing_sweep(**kw):
        raise PermissionError(13, "Permission denied", "/private/tmp/x")

    _, err = attempt(lambda: wt.create(repo, "oserr", env=env, free=lambda p: 2**30,
                                       sweep=failing_sweep))
    check("an OSError from the automatic sweep becomes a WorktreeError",
          isinstance(err, wt.WorktreeError) and "Permission denied" in str(err), repr(err))

    def partial_sweep(**kw):
        return {"deleted": [], "kept": [], "notes": [], "dry_run": False,
                "failed": [("/private/tmp/hylla-stuck", "Permission denied")]}

    _, err = attempt(lambda: wt.create(repo, "partial", env=env, free=lambda p: 2**30,
                                       sweep=partial_sweep))
    check("a refusal after a sweep with failed deletes names each failure",
          isinstance(err, wt.WorktreeError) and "/private/tmp/hylla-stuck" in str(err)
          and "Permission denied" in str(err), repr(err))

    _, err = attempt(lambda: wt.create(repo, "guard", env=env, free=lambda p: 2**30,
                                       sweep=fake_sweep))
    check("create refuses when still short after the sweep, listing what it kept and why",
          isinstance(err, wt.WorktreeError) and "below the declared minimum" in str(err)
          and f"kept {live_unit}: unit is in the live registry" in str(err)
          and "still short after an automatic sweep" in str(err), repr(err))
    check("a refused create leaves no worktree and no branch",
          not os.path.exists(os.path.join(wt.lanes_root(repo), "cas-wt-guard"))
          and git(repo, "branch", "--list", "cas/guard").strip() == "", "")
    n = len(sweeps)
    attempt(lambda: wt.create(repo, "roomy", env=env, free=lambda p: 10 * 2**30, sweep=fake_sweep))
    check("create does not sweep when the volume is above the minimum", len(sweeps) == n, str(sweeps))
    wt.remove(repo, "roomy")
    _, err = attempt(lambda: wt.create(repo, "x-tauri", env={wt.reap.MIN_FREE_VAR: "0"}))
    check("a lane name ending -tauri is refused (it would alias another lane's tauri dir)",
          isinstance(err, wt.WorktreeError), repr(err))
    os.environ[wt.reap.MIN_FREE_VAR] = "0"

    # CREATE
    path = wt.create(repo, "job1")
    check("create makes the worktree", os.path.isdir(path), path)
    check("the lane sits OUTSIDE the working tree",
          not os.path.realpath(path).startswith(os.path.realpath(repo) + os.sep), path)
    check("the lane is on its own branch",
          git(path, "rev-parse", "--abbrev-ref", "HEAD").strip() == "cas/job1")
    lanes = wt.list_lanes(repo)
    check("the lane is locked with a pid reason",
          any("pid=" in lane.get("locked", "") for lane in lanes), str(lanes))
    _, err = attempt(lambda: wt.create(repo, "job1"))
    check("a live job name is never reused", isinstance(err, wt.WorktreeError), repr(err))
    _, err = attempt(lambda: wt.create(repo, "../escape"))
    check("an unsafe job name is refused", isinstance(err, wt.WorktreeError), repr(err))
    check("the main working tree stays clean", git(repo, "status", "--short").strip() == "",
          git(repo, "status", "--short"))

    # REMOVE, merged: branch and target dirs go with it
    lane_t = os.path.join(scratch, "hylla-gate-lane-job1")
    lane_tt = lane_t + "-tauri"
    neighbour = os.path.join(scratch, "hylla-gate-lane-job10")
    standing = os.path.join(scratch, "hylla-gate")
    mkdirs(lane_t, lane_tt, neighbour, standing)
    done = wt.remove(repo, "job1")
    check("remove deletes the worktree", not os.path.exists(path), str(done))
    check("remove deletes the lane's target dirs and reports them",
          not os.path.exists(lane_t) and not os.path.exists(lane_tt)
          and f"deleted {lane_t}" in done and f"deleted {lane_tt}" in done, str(done))
    check("remove leaves a neighbouring lane's and the standing target dirs",
          os.path.isdir(neighbour) and os.path.isdir(standing), str(done))

    # REMOVE that fails: target dirs survive
    ghost = os.path.join(wt.lanes_root(repo), "cas-wt-ghost")
    os.makedirs(ghost)
    ghost_t = os.path.join(scratch, "hylla-gate-lane-ghost")
    mkdirs(ghost_t)
    _, err = attempt(lambda: wt.remove(repo, "ghost"))
    check("a failed worktree removal raises and never reaps the target dirs",
          isinstance(err, wt.WorktreeError) and os.path.isdir(ghost_t), repr(err))
    subprocess.run(["rm", "-rf", ghost], check=True)
    check("remove deletes a merged branch",
          "cas/job1" not in git(repo, "branch", "--list", "cas/job1"), str(done))

    # REMOVE, unmerged: branch must survive
    path2 = wt.create(repo, "job2")
    with open(os.path.join(path2, "b.txt"), "w") as fh:
        fh.write("b\n")
    git(path2, "add", "b.txt")
    git(path2, "commit", "-q", "-m", "work")
    done = wt.remove(repo, "job2")
    check("remove never deletes a branch with unmerged work",
          "cas/job2" in git(repo, "branch", "--list", "cas/job2"), str(done))
    check("the unmerged branch is reported as kept", any("KEPT" in d for d in done), str(done))

    # RECOVER: a crashed job (dead pid) is cleaned; a live job is kept
    dead = wt.create(repo, "crashed", pid=999999)
    live = wt.create(repo, "running", pid=os.getpid())
    report = wt.recover(repo)
    check("recover removes a crashed job's lane", not os.path.exists(dead), str(report))
    check("recover never touches a live job's lane", os.path.isdir(live), str(report))
    check("recover reports the kept live lane", live in report["kept_live"], str(report))
    check("recover reports orphan branches instead of deleting them",
          "cas/crashed" in report["orphan_branches"] and "cas/job2" in report["orphan_branches"],
          str(report))
    check("orphan branches still exist after recover",
          "cas/crashed" in git(repo, "branch", "--list", "cas/crashed"), "")

    # RECOVER after the directory itself vanished (process killed mid-cleanup)
    gone = wt.create(repo, "vanished", pid=999998)
    subprocess.run(["rm", "-rf", gone], check=True)
    report = wt.recover(repo)
    check("recover prunes a lane whose directory is gone",
          all(not lane["worktree"].endswith("cas-wt-vanished") for lane in wt.list_lanes(repo)),
          str(report))

    wt.remove(repo, "running")

for name, ok, detail in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}" + ("" if ok else f"\n        {detail}"))
print("RESULT:", "PASS" if all(ok for _, ok, _ in checks) else "FAIL")
sys.exit(0 if all(ok for _, ok, _ in checks) else 1)
