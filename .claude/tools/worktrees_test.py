"""worktrees.py against a THROWAWAY repository: create, remove, crash recovery, and what must survive.

Every case runs in a fresh temp repo, never this project's, so no test can touch real branches.
"""

import atexit
import contextlib
import fcntl
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import worktrees as wt  # noqa: E402

# Every scratch root lives in BOX, and reap refuses any root or delete outside it: a create that
# forgets its scratch root fails loud rather than sweeping the real scratch volume.
BOX = tempfile.mkdtemp(dir="/private/tmp", prefix="wt-test-box-")
atexit.register(shutil.rmtree, BOX, True)
os.environ[wt.reap.CONFINE_VAR] = BOX
for _v in (wt.reap.SESSION_ROOT_VAR, wt.reap.REQUIRE_MOUNT_VAR):
    os.environ.pop(_v, None)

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


def commit_file(repo, name, text="x\n"):
    with open(os.path.join(repo, name), "w") as fh:
        fh.write(text)
    git(repo, "add", name)
    git(repo, "commit", "-q", "-m", name)


# The declared scratch root is a fresh dir in BOX (reap refuses any root outside the declared one).
with tempfile.TemporaryDirectory() as tmp, \
        tempfile.TemporaryDirectory(dir=BOX, prefix="wt-test-") as scratch:
    repo = fresh_repo(tmp)

    # SCRATCH ROOT: undeclared refuses before any git write, naming the variable
    os.environ.pop(wt.reap.SCRATCH_VAR, None)
    _, err = attempt(lambda: wt.create(repo, "noroot", env={wt.reap.MIN_FREE_VAR: "0"}))
    check("create refuses when the scratch root is undeclared, naming the variable",
          isinstance(err, wt.WorktreeError) and wt.reap.SCRATCH_VAR in str(err)
          and git(repo, "branch", "--list", wt.BRANCH_PREFIX + "noroot").strip() == "", repr(err))
    os.environ[wt.reap.SCRATCH_VAR] = scratch
    os.environ[wt.reap.REQUIRE_MOUNT_VAR] = "1"
    try:
        _, err = attempt(lambda: wt.create(repo, "unmounted", env={wt.reap.MIN_FREE_VAR: "0"}))
    finally:
        os.environ.pop(wt.reap.REQUIRE_MOUNT_VAR)
    check("create refuses a scratch root that is not a mounted volume when the mount is required",
          isinstance(err, wt.WorktreeError) and wt.reap.REQUIRE_MOUNT_VAR in str(err)
          and git(repo, "branch", "--list", wt.BRANCH_PREFIX + "unmounted").strip() == "", repr(err))
    _, err = attempt(lambda: wt.create(repo, "unmarked", env={wt.reap.MIN_FREE_VAR: "0"}))
    check("create refuses a declared root with no init-root marker, before any git write",
          isinstance(err, wt.WorktreeError) and wt.reap.MARKER in str(err)
          and git(repo, "branch", "--list", wt.BRANCH_PREFIX + "unmarked").strip() == "", repr(err))
    wt.reap.init_root(scratch)

    # DISK GUARD: runs before any git write
    os.environ.pop(wt.reap.MIN_FREE_VAR, None)
    _, err = attempt(lambda: wt.create(repo, "guard"))
    check("create refuses when the free-space minimum is undeclared, naming the variable",
          isinstance(err, wt.WorktreeError) and wt.reap.MIN_FREE_VAR in str(err), repr(err))
    _, err = attempt(lambda: wt.create(repo, "guard", env={wt.reap.MIN_FREE_VAR: "5"},
                                       free=lambda p: 2**30, tmp_root=scratch))
    check("below the minimum with no declared idle window, create refuses naming it",
          isinstance(err, wt.WorktreeError) and wt.reap.IDLE_VAR in str(err), repr(err))

    # AUTOMATIC SWEEP below the minimum: injected clock, lsof listing and registry
    env = {wt.reap.MIN_FREE_VAR: "5", wt.reap.IDLE_VAR: "6"}
    reg = os.path.join(tmp, "live.json")
    lsof_text = lambda: "p1\nfcwd\nn/nowhere\n"  # noqa: E731
    sweeps = []

    def lock_is_free():
        with open(os.path.join(wt.common_dir(repo), wt.reap.WORKTREES_LOCK), "a") as fh:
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
    path = attempt(lambda: wt.create(repo, "swept", env=env, free=freed, sweep=fake_sweep,
                                     tmp_root=scratch))
    check("create sweeps, re-measures, and succeeds when the sweep frees enough",
          path[1] is None and os.path.isdir(path[0]) and not os.path.exists(dead) and len(sweeps) == 1,
          repr(path))
    check("the automatic sweep never trims the standing dirs",
          os.path.isdir(std_inc) and not sweeps[0].get("trim_standing"), str(sweeps))
    check("the automatic sweep keeps a live-registry unit", os.path.isdir(live_unit), "")
    check(f"create sweeps INSIDE {wt.reap.WORKTREES_LOCK}, so no lane registers mid-sweep",
          sweeps and sweeps[0]["lock_free"] is False, str(sweeps))
    check("create's sweep does not re-take the lock it already holds",
          sweeps and sweeps[0].get("hold_worktrees_lock") is False, str(sweeps))
    wt.remove(repo, "swept", tmp_root=scratch)

    # Canned sweep results name paths in the test's own scratch, never a real /private/tmp path.
    def failing_sweep(**kw):
        raise PermissionError(13, "Permission denied", os.path.join(scratch, "x"))

    _, err = attempt(lambda: wt.create(repo, "oserr", env=env, free=lambda p: 2**30,
                                       sweep=failing_sweep, tmp_root=scratch))
    check("an OSError from the automatic sweep becomes a WorktreeError",
          isinstance(err, wt.WorktreeError) and "Permission denied" in str(err), repr(err))

    stuck = os.path.join(scratch, "hylla-stuck")

    def partial_sweep(**kw):
        return {"deleted": [], "kept": [], "notes": [], "dry_run": False,
                "failed": [(stuck, "Permission denied")]}

    _, err = attempt(lambda: wt.create(repo, "partial", env=env, free=lambda p: 2**30,
                                       sweep=partial_sweep, tmp_root=scratch))
    check("a refusal after a sweep with failed deletes names each failure",
          isinstance(err, wt.WorktreeError) and stuck in str(err)
          and "Permission denied" in str(err), repr(err))

    def leftover_failing_sweep(**kw):
        return {"deleted": [], "kept": [], "notes": [], "dry_run": False, "failed": [],
                "leftover_failed": [("leftovers of gonejob", "LaneTestError: fixture")]}

    said = io.StringIO()
    with contextlib.redirect_stderr(said):
        _, err = attempt(lambda: wt.create(repo, "leftfail", env=env, free=lambda p: 2**30,
                                           sweep=leftover_failing_sweep, tmp_root=scratch))
    line = "FAILED leftover pass leftovers of gonejob: LaneTestError: fixture"
    check("a sweep's failed leftover pass is said on stderr as a FAILED line",
          f"disk guard sweep: {line}" in said.getvalue(), said.getvalue())
    check("a refusal after a sweep with a failed leftover pass names it",
          isinstance(err, wt.WorktreeError) and line in str(err), repr(err))

    _, err = attempt(lambda: wt.create(repo, "guard", env=env, free=lambda p: 2**30,
                                       sweep=fake_sweep, tmp_root=scratch))
    check("create refuses when still short after the sweep, listing what it kept and why",
          isinstance(err, wt.WorktreeError) and "below the declared minimum" in str(err)
          and f"kept {live_unit}: unit is in the live registry" in str(err)
          and "still short after an automatic sweep" in str(err), repr(err))
    check("a refused create leaves no worktree and no branch",
          not os.path.exists(os.path.join(wt.lanes_root(repo), wt.PREFIX + "guard"))
          and git(repo, "branch", "--list", wt.BRANCH_PREFIX + "guard").strip() == "", "")
    n = len(sweeps)
    attempt(lambda: wt.create(repo, "roomy", env=env, free=lambda p: 10 * 2**30, sweep=fake_sweep,
                              tmp_root=scratch))
    check("create does not sweep when the volume is above the minimum", len(sweeps) == n, str(sweeps))
    wt.remove(repo, "roomy", tmp_root=scratch)
    check("every automatic sweep ran on the test's own scratch root, never the default",
          sweeps and all(s.get("root") == scratch for s in sweeps), str(sweeps))

    # GUARD: with the declared root pointing outside the box and no root passed, create refuses
    # before sweeping anything. The outside root carries a valid marker, written by hand (init-root
    # is itself confined to the box), so the confinement is the only guard left to refuse it.
    outside_root = tempfile.mkdtemp(dir=os.path.dirname(BOX), prefix="wt-test-outside-root-")
    atexit.register(shutil.rmtree, outside_root, True)
    with open(os.path.join(outside_root, wt.reap.MARKER), "w") as fh:
        fh.write(os.path.realpath(outside_root) + "\n")
    spied = []
    os.environ[wt.reap.SCRATCH_VAR] = outside_root
    try:
        _, err = attempt(lambda: wt.create(repo, "realroot", env=env, free=lambda p: 2**30,
                                           sweep=lambda **kw: spied.append(kw) or {}))
    finally:
        os.environ[wt.reap.SCRATCH_VAR] = scratch
    check("a create reaching a marked root outside the box refuses under the test confinement, unswept",
          isinstance(err, wt.WorktreeError) and wt.reap.CONFINE_VAR in str(err) and spied == []
          and not os.path.exists(os.path.join(wt.lanes_root(repo), wt.PREFIX + "realroot")), repr(err))
    # The deleter is a recorder here, so even a broken guard deletes nothing real.
    removed, real_remove = [], wt.reap._remove
    wt.reap._remove = removed.append
    os.environ[wt.reap.SCRATCH_VAR] = outside_root
    try:
        _, err = attempt(lambda: wt.reap.sweep(root=None, repo=repo, env=env,
                                               lsof=lsof_text, registry=reg, dry_run=True))
    finally:
        wt.reap._remove = real_remove
        os.environ[wt.reap.SCRATCH_VAR] = scratch
    check("reap.sweep of a marked root outside the box refuses under the test confinement",
          isinstance(err, wt.reap.ConfinementError) and removed == [], repr(err))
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
          git(path, "rev-parse", "--abbrev-ref", "HEAD").strip() == wt.BRANCH_PREFIX + "job1")
    lanes = wt.list_lanes(repo)
    check("the lane is locked with a `lane pid=` reason",
          any(lane.get("locked", "").startswith("lane pid=") for lane in lanes), str(lanes))
    check("the lane prefix has one owner, reap", wt.PREFIX == wt.reap.WORKTREE_PREFIX, wt.PREFIX)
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
    ghost = os.path.join(wt.lanes_root(repo), wt.PREFIX + "ghost")
    os.makedirs(ghost)
    ghost_t = os.path.join(scratch, "hylla-gate-lane-ghost")
    mkdirs(ghost_t)
    _, err = attempt(lambda: wt.remove(repo, "ghost"))
    check("a failed worktree removal raises and never reaps the target dirs",
          isinstance(err, wt.WorktreeError) and os.path.isdir(ghost_t), repr(err))
    subprocess.run(["rm", "-rf", ghost], check=True)
    check("remove deletes a merged branch",
          wt.BRANCH_PREFIX + "job1" not in git(repo, "branch", "--list", wt.BRANCH_PREFIX + "job1"),
          str(done))

    # REMOVE, unmerged: branch must survive
    path2 = wt.create(repo, "job2")
    with open(os.path.join(path2, "b.txt"), "w") as fh:
        fh.write("b\n")
    git(path2, "add", "b.txt")
    git(path2, "commit", "-q", "-m", "work")
    done = wt.remove(repo, "job2")
    check("remove never deletes a branch with unmerged work",
          wt.BRANCH_PREFIX + "job2" in git(repo, "branch", "--list", wt.BRANCH_PREFIX + "job2"),
          str(done))
    check("the unmerged branch is reported as kept", any("KEPT" in d for d in done), str(done))

    # RECOVER: a crashed job (dead pid) is cleaned; a live job is kept
    dead = wt.create(repo, "crashed", pid=999999)
    live = wt.create(repo, "running", pid=os.getpid())
    report = wt.recover(repo)
    check("recover REPORTS by default and removes nothing without --remove",
          os.path.isdir(dead) and dead in report["removed"] and not report["remove"], str(report))

    # A lane git locked without this tooling's `pid=` stamp: undecidable, so it must survive.
    unstamped = wt.create(repo, "unstamped", pid=999997)
    git(repo, "worktree", "unlock", unstamped)
    git(repo, "worktree", "lock", "--reason", "locked by hand", unstamped)
    # A killed job's uncommitted edits are work; `worktree remove --force` would delete them.
    dirty = wt.create(repo, "dirtycrash", pid=999996)
    with open(os.path.join(dirty, "unsaved.txt"), "w") as fh:
        fh.write("work nobody committed\n")
    # A lane minted under the older `cascade pid=` stamp is still this tooling's, so a crashed one
    # is still recovered.
    legacy = wt.create(repo, "legacystamp", pid=999992)
    git(repo, "worktree", "unlock", legacy)
    git(repo, "worktree", "lock", "--reason", "cascade pid=999992 job=legacystamp", legacy)

    report = wt.recover(repo, remove=True)
    check("recover still removes a crashed lane carrying the older `cascade pid=` stamp",
          not os.path.exists(legacy), str(report))
    check("recover keeps a lane whose lock reason names no pid",
          os.path.isdir(unstamped) and unstamped in report["kept_unstamped"], str(report))
    check("recover keeps a crashed lane with uncommitted changes",
          os.path.isdir(dirty) and dirty in report["kept_dirty"], str(report))
    check("recover removes a crashed job's lane", not os.path.exists(dead), str(report))
    check("recover never touches a live job's lane", os.path.isdir(live), str(report))
    check("recover reports the kept live lane", live in report["kept_live"], str(report))
    check("recover reports orphan branches instead of deleting them",
          wt.BRANCH_PREFIX + "crashed" in report["orphan_branches"]
          and wt.BRANCH_PREFIX + "job2" in report["orphan_branches"], str(report))
    check("orphan branches still exist after recover",
          wt.BRANCH_PREFIX + "crashed" in git(repo, "branch", "--list",
                                              wt.BRANCH_PREFIX + "crashed"), "")

    # RESUME SAFETY. The stamped pid is the Claude session's and dies on every restart, so a dead
    # pid alone must never reap committed-but-unlanded work: a clean lane whose branch holds a
    # commit main lacks is KEPT, in report mode and under --remove alike.
    resumed = wt.create(repo, "resumed", pid=999991)
    commit_file(resumed, "landed-later.txt")
    report = wt.recover(repo)
    check("recover does not even PROPOSE a clean lane holding unmerged commits",
          resumed not in report["removed"]
          and any(k.startswith(resumed + ":") for k in report["kept_unmerged"]), str(report))
    report = wt.recover(repo, remove=True)
    check("recover --remove keeps a dead-pid clean lane holding unmerged commits",
          os.path.isdir(resumed) and any(k.startswith(resumed + ":") and "1 commit(s) not in main"
                                         in k for k in report["kept_unmerged"]), str(report))
    check("the kept unmerged lane with no disposition is printed UNACCOUNTED, never as a plain keep",
          f"UNACCOUNTED {resumed}:" in wt.format_recover(report)
          and f"keep {resumed}:" not in wt.format_recover(report), wt.format_recover(report))
    # Dirty AND unmerged, after a restart: kept.
    both = wt.create(repo, "resumeddirty", pid=999990)
    commit_file(both, "c.txt")
    with open(os.path.join(both, "wip.txt"), "w") as fh:
        fh.write("wip\n")
    report = wt.recover(repo, remove=True)
    check("recover keeps a dead-pid lane that is dirty and unmerged", os.path.isdir(both), str(report))
    # The other direction: once main holds the lane's commits, the same clean dead-pid lane IS
    # reapable, so the refusal above is the merge test and not a blanket keep.
    git(repo, "merge", "-q", "--no-ff", "-m", "merge resumed", wt.BRANCH_PREFIX + "resumed")
    report = wt.recover(repo, remove=True)
    check("recover removes the same lane once its branch is fully merged",
          not os.path.exists(resumed) and resumed in report["removed"], str(report))
    # An unreadable default branch keeps every lane rather than guessing.
    lone = wt.create(repo, "nobase", pid=999989)
    saved_default = wt.default_branch

    def no_base(_repo):
        raise wt.WorktreeError("cannot determine the default branch")

    wt.default_branch = no_base
    try:
        report = wt.recover(repo, remove=True)
    finally:
        wt.default_branch = saved_default
    check("recover keeps a lane when the default branch cannot be read",
          os.path.isdir(lone) and any(k.startswith(lone + ":") and "unreadable" in k
                                      for k in report["kept_unmerged"]), str(report))
    wt.recover(repo, remove=True)
    for w in (both,):
        git(repo, "worktree", "unlock", w)
        git(repo, "worktree", "remove", "--force", w)

    # A PREFIXED BRANCH CHECKED OUT IN A NON-LANE WORKTREE IS HELD, NOT ORPHANED — reporting it
    # sends the next reader to delete live work. Only a scan of EVERY worktree can see that; a scan
    # of lanes alone reports it, and no other case here covers that direction.
    plain = os.path.join(tmp, "plain-checkout")
    git(repo, "worktree", "add", "-q", "-b", wt.BRANCH_PREFIX + "held", plain, "main")
    report = wt.recover(repo)
    check("a prefixed branch checked out in a NON-lane worktree is not reported orphan",
          wt.BRANCH_PREFIX + "held" not in report["orphan_branches"], str(report))
    # Positive control on that assertion: the same branch MUST be seen once nothing holds it, or
    # the check above passes for a branch the scan never considered.
    git(repo, "worktree", "remove", "--force", plain)
    report = wt.recover(repo)
    check("the same branch IS reported orphan once no worktree checks it out",
          wt.BRANCH_PREFIX + "held" in report["orphan_branches"], str(report))

    # A REAPED WORKTREE DOES NOT MEAN A REAPED TARGET DIR. `hylla-gate-lane-dev-phone-tauri` held
    # the developer's running Dev app long after its lane was gone, so recover's refusal has to
    # reach the report: a kept dir nobody is told about is a kept dir the next reader assumes went.
    heldjob = wt.create(repo, "heldtgt", pid=999995)
    held_t = os.path.join(scratch, "hylla-gate-lane-heldtgt")
    mkdirs(held_t)
    saved_lsof = wt.reap.lsof_snapshot
    wt.reap.lsof_snapshot = lambda: f"p1\nf3\nn{os.path.realpath(held_t)}/deps/libsql.rlib\n"
    try:
        report = wt.recover(repo, remove=True)
    finally:
        wt.reap.lsof_snapshot = saved_lsof
    check("recover removes the crashed worktree whose target dir is held",
          not os.path.exists(heldjob), str(report))
    check("recover keeps a held target dir and says so",
          os.path.isdir(held_t) and any(d.startswith(held_t + ":") for d in report["kept_dirty"]),
          str(report))

    # RECOVER after the directory itself vanished (process killed mid-cleanup)
    gone = wt.create(repo, "vanished", pid=999998)
    subprocess.run(["rm", "-rf", gone], check=True)
    report = wt.recover(repo, remove=True)
    check("recover prunes a lane whose directory is gone",
          all(not lane["worktree"].endswith(wt.PREFIX + "vanished") for lane in wt.list_lanes(repo)),
          str(report))

    # RECOVER reaps EVERY build dir a lane owns, and nothing a look-alike or a live lane owns.
    # Suffixes spelled out here, so emptying the shared list cannot empty the test.
    probe = wt.create(repo, "probe", pid=999994)
    owned = [os.path.join(scratch, "hylla-gate-lane-probe" + s)
             for s in ("", "-tauri", "-mobile", "-rel", "-doclint", "-docwarn")]
    lookalike = [os.path.join(scratch, "hylla-gate-lane-probe2" + s) for s in ("", "-mobile", "-rel")]
    sib = wt.create(repo, "sib", pid=999993)
    sib_rel = wt.create(repo, "sib-rel", pid=os.getpid())
    sib_rel_t = os.path.join(scratch, "hylla-gate-lane-sib-rel")
    mkdirs(*owned, *lookalike, sib_rel_t)
    report = wt.recover(repo, remove=True)
    check("recover reaps all six of a crashed lane's build dirs",
          not os.path.exists(probe) and not any(os.path.exists(p) for p in owned), str(report))
    check("recover leaves a lane whose name only shares a prefix (probe vs probe2)",
          all(os.path.isdir(p) for p in lookalike), str(report))
    check("recover leaves a live lane's dir that reads as a suffix of a crashed one (sib + -rel)",
          not os.path.exists(sib) and os.path.isdir(sib_rel) and os.path.isdir(sib_rel_t)
          and any(d.startswith(sib_rel_t + ":") for d in report["kept_dirty"]), str(report))
    wt.remove(repo, "sib-rel")

    wt.remove(repo, "running")


def branches(repo):
    return set(git(repo, "for-each-ref", "--format=%(refname:short)", "refs/heads/").split())


# STALE: every merged shape, every kept shape, and --delete removing exactly the merged set.
with tempfile.TemporaryDirectory() as tmp, \
        tempfile.TemporaryDirectory(dir=BOX, prefix="wt-test-") as scratch:
    os.environ[wt.reap.SCRATCH_VAR] = scratch
    wt.reap.init_root(scratch)
    os.environ[wt.reap.MIN_FREE_VAR] = "0"
    repo = fresh_repo(tmp)
    reg = os.path.join(tmp, "live.json")

    git(repo, "checkout", "-q", "-b", "anc")
    commit_file(repo, "anc.txt")
    git(repo, "checkout", "-q", "main")
    git(repo, "merge", "-q", "--no-ff", "-m", "merge anc", "anc")

    git(repo, "checkout", "-q", "-b", "squash")
    commit_file(repo, "sq1.txt")
    commit_file(repo, "sq2.txt")
    git(repo, "checkout", "-q", "main")
    git(repo, "merge", "-q", "--squash", "squash")
    git(repo, "commit", "-q", "-m", "squash")

    git(repo, "checkout", "-q", "-b", "squash-behind")
    commit_file(repo, "sb.txt")
    git(repo, "checkout", "-q", "main")
    commit_file(repo, "main-moved.txt")
    git(repo, "merge", "-q", "--squash", "squash-behind")
    git(repo, "commit", "-q", "-m", "squash behind")

    git(repo, "checkout", "-q", "-b", "empty")
    git(repo, "commit", "-q", "--allow-empty", "-m", "nothing")
    git(repo, "checkout", "-q", "main")

    unm = os.path.join(tmp, "unm")
    git(repo, "worktree", "add", "-q", "-b", "unmerged", unm, "main")
    commit_file(unm, "u.txt")
    with open(os.path.join(unm, "wip.txt"), "w") as fh:
        fh.write("wip\n")

    wf_root = os.path.join(repo, ".claude", "worktrees")
    wf_clean, wf_dirty = os.path.join(wf_root, "wf_clean"), os.path.join(wf_root, "wf_dirty")
    git(repo, "worktree", "add", "-q", "-b", "worktree-wf_clean", wf_clean, "main")
    git(repo, "worktree", "add", "-q", "-b", "worktree-wf_dirty", wf_dirty, "main")
    with open(os.path.join(wf_dirty, "a.txt"), "w") as fh:
        fh.write("edited\n")
    detached = os.path.join(tmp, "det")
    git(repo, "worktree", "add", "-q", "--detach", detached, "main")

    lane = wt.create(repo, "lane1")
    git(repo, "branch", wt.BRANCH_PREFIX + "u7-work", "main")
    wt.reap.live_add("U7", reg)

    report = wt.stale(repo, registry=reg)
    cls = {it["branch"]: it for it in report["items"]}
    check("stale: the default branch is not listed", "main" not in cls, str(sorted(cls, key=str)))
    check("stale: merged by ancestry", cls["anc"]["class"] == "MERGED"
          and "ancestor" in cls["anc"]["reason"], str(cls.get("anc")))
    check("stale: squash-merged, same tree", cls["squash"]["class"] == "MERGED"
          and "tree equals" in cls["squash"]["reason"], str(cls.get("squash")))
    check("stale: squash-merged after the default branch moved, same net patch",
          cls["squash-behind"]["class"] == "MERGED" and "net patch" in cls["squash-behind"]["reason"],
          str(cls.get("squash-behind")))
    check("stale: a branch with no diff against the default branch", cls["empty"]["class"] == "MERGED"
          and "no diff" in cls["empty"]["reason"], str(cls.get("empty")))
    check("stale: unmerged with its unique commit and uncommitted file counts",
          cls["unmerged"]["class"] == "UNMERGED"
          and cls["unmerged"]["reason"] == "1 unique commits, 1 uncommitted files", str(cls.get("unmerged")))
    lane1, u7 = wt.BRANCH_PREFIX + "lane1", wt.BRANCH_PREFIX + "u7-work"
    check(f"stale: a locked {wt.PREFIX} lane is LIVE", cls[lane1]["class"] == "LIVE",
          str(cls.get(lane1)))
    check("stale: a branch named in the live registry is LIVE though merged",
          cls[u7]["class"] == "LIVE", str(cls.get(u7)))
    check("stale: a detached merged worktree is listed",
          cls[None]["class"] == "MERGED" and os.path.realpath(cls[None]["worktree"]) == os.path.realpath(detached), str(cls.get(None)))
    wf = sorted(it["branch"] for it in report["items"] if it["workflow"])
    check("stale: workflow-tool worktrees are reported as such",
          wf == ["worktree-wf_clean", "worktree-wf_dirty"], str(wf))
    text = wt.format_stale(report)
    check("stale: the printed report names the workflow section and says report only",
          "workflow-tool" in text and "report only" in text and "wf_dirty" in text, text)
    before = branches(repo)
    check("stale without --delete deletes nothing", report["actions"] == [] and before >= {
        "anc", "squash", "squash-behind", "empty", "worktree-wf_clean"}, str(before))
    _, err = attempt(lambda: wt.stale(repo, base="nope", registry=reg))
    check("stale refuses an unknown --base", isinstance(err, wt.WorktreeError), repr(err))

    report = wt.stale(repo, delete=True, registry=reg)
    after = branches(repo)
    check("stale --delete removes exactly the merged branches",
          before - after == {"anc", "squash", "squash-behind", "empty", "worktree-wf_clean"},
          f"deleted {sorted(before - after)}; actions {report['actions']}")
    check("stale --delete removes a clean merged worktree and a detached merged one",
          not os.path.exists(wf_clean) and not os.path.exists(detached), str(report["actions"]))
    check("stale --delete never forces a dirty worktree, and reports it",
          os.path.isfile(os.path.join(wf_dirty, "a.txt")) and "worktree-wf_dirty" in after
          and any("KEPT worktree-wf_dirty" in a and "uncommitted" in a for a in report["actions"]),
          str(report["actions"]))
    check("stale --delete keeps the locked lane, the live-registry branch and the unmerged work",
          os.path.isdir(lane) and {lane1, u7, "unmerged"} <= after
          and os.path.isfile(os.path.join(unm, "wip.txt")), str(after))
    wt.remove(repo, "lane1")

# WHITESPACE, A TAG SHADOWING THE DEFAULT BRANCH, AND IGNORED FILES: each would delete unmerged work.
with tempfile.TemporaryDirectory() as tmp:
    repo = fresh_repo(tmp)
    reg = os.path.join(tmp, "live.json")
    with open(os.path.join(repo, ".gitignore"), "w") as fh:
        fh.write("*.env\ntarget/\n")
    git(repo, "add", ".gitignore")
    git(repo, "commit", "-q", "-m", "ignore")

    git(repo, "switch", "-q", "-c", "ws")
    commit_file(repo, "w.txt", "x  y\n")
    git(repo, "switch", "-q", "main")
    commit_file(repo, "w.txt", "x y\n")
    commit_file(repo, "later.txt")

    git(repo, "switch", "-q", "-c", "tagged")
    commit_file(repo, "t.txt")
    git(repo, "tag", "main")
    git(repo, "switch", "-q", "main")

    ign, bld = os.path.join(tmp, "ign"), os.path.join(tmp, "bld")
    git(repo, "worktree", "add", "-q", "-b", "ign", ign, "refs/heads/main")
    git(repo, "worktree", "add", "-q", "-b", "bld", bld, "refs/heads/main")
    with open(os.path.join(ign, "secret.env"), "w") as fh:
        fh.write("KEY=1\n")
    os.makedirs(os.path.join(bld, "target", "debug"))
    with open(os.path.join(bld, "target", "debug", "out.o"), "w") as fh:
        fh.write("o\n")

    report = wt.stale(repo, registry=reg)
    cls = {it["branch"]: it for it in report["items"]}
    check("stale: a branch differing only in whitespace from a patch on main is UNMERGED",
          cls["ws"]["class"] == "UNMERGED", str(cls.get("ws")))
    check("stale: a tag named main does not stand in for refs/heads/main",
          cls["tagged"]["class"] == "UNMERGED"
          and report["base"] == "main", str(cls.get("tagged")))
    check("stale: a merged worktree's non-build ignored files are recorded, build output is not",
          cls["ign"]["ignored"] == ["secret.env"] and cls["bld"]["ignored"] == [],
          f"{cls['ign'].get('ignored')} {cls['bld'].get('ignored')}")
    report = wt.stale(repo, delete=True, registry=reg)
    after = branches(repo)
    check("stale --delete keeps whitespace-different and tag-shadowed work",
          {"ws", "tagged"} <= after, str(after))
    check("stale --delete keeps a merged worktree holding an ignored secret, and says why",
          os.path.isfile(os.path.join(ign, "secret.env")) and "ign" in after
          and any("KEPT ign" in a and "secret.env" in a for a in report["actions"]),
          str(report["actions"]))
    check("stale --delete removes a merged worktree whose only ignored files are build output",
          not os.path.exists(bld) and "bld" not in after, str(report["actions"]))


# DIRTY: a lane at main's tip holding uncommitted work is never MERGED, and --delete never takes it.
# `showUntrackedFiles=no` hides untracked work from a plain `status --porcelain`; it must not hide it here.
with tempfile.TemporaryDirectory() as tmp:
    repo = fresh_repo(tmp)
    reg = os.path.join(tmp, "live.json")
    mod, untr, clean = (os.path.join(tmp, n) for n in ("mod", "untr", "clean"))
    for path, branch in ((mod, "mod"), (untr, "untr"), (clean, "clean")):
        git(repo, "worktree", "add", "-q", "-b", branch, path, "main")
    with open(os.path.join(mod, "a.txt"), "w") as fh:
        fh.write("live edit\n")
    git(untr, "config", "status.showUntrackedFiles", "no")
    with open(os.path.join(untr, "new.txt"), "w") as fh:
        fh.write("live new file\n")

    report = wt.stale(repo, registry=reg)
    cls = {it["branch"]: it for it in report["items"]}
    check("dirty: a lane at main's tip with a modified file is DIRTY, not MERGED",
          cls["mod"]["class"] == "DIRTY", str(cls.get("mod")))
    check("dirty: a lane at main's tip with only an untracked file is DIRTY, config notwithstanding",
          cls["untr"]["class"] == "DIRTY", str(cls.get("untr")))
    check("dirty: control, a clean lane at main's tip is still MERGED",
          cls["clean"]["class"] == "MERGED", str(cls.get("clean")))
    text = wt.format_stale(report)
    check("dirty: the printed report names the class and counts it",
          "DIRTY    mod:" in text and "dirty 2" in text, text)

    report = wt.stale(repo, delete=True, registry=reg)
    after = branches(repo)
    check("dirty: stale --delete keeps a modified lane's worktree, file and branch",
          os.path.isfile(os.path.join(mod, "a.txt")) and "mod" in after
          and open(os.path.join(mod, "a.txt")).read() == "live edit\n", str(report["actions"]))
    check("dirty: stale --delete keeps an untracked-only lane's worktree, file and branch",
          os.path.isfile(os.path.join(untr, "new.txt")) and "untr" in after, str(report["actions"]))
    check("dirty: stale --delete says why it kept each dirty lane",
          any(a.startswith("KEPT mod:") and "uncommitted" in a for a in report["actions"])
          and any(a.startswith("KEPT untr:") for a in report["actions"]), str(report["actions"]))
    check("dirty: control, stale --delete still removes the clean merged lane",
          not os.path.exists(clean) and "clean" not in after, str(report["actions"]))


# HIDDEN EDITS: `assume-unchanged` and `skip-worktree` make a real edit invisible to `status`, and
# `worktree remove` without --force then deletes it.
with tempfile.TemporaryDirectory() as tmp:
    repo = fresh_repo(tmp)
    reg = os.path.join(tmp, "live.json")
    lanes = {flag: os.path.join(tmp, name) for flag, name in
             (("--assume-unchanged", "hid-au"), ("--skip-worktree", "hid-sw"))}
    for flag, path in lanes.items():
        git(repo, "worktree", "add", "-q", "-b", os.path.basename(path), path, "main")
        with open(os.path.join(path, "a.txt"), "w") as fh:
            fh.write("hidden edit\n")
        git(path, "update-index", flag, "a.txt")
        check(f"hidden: {flag} really hides the edit from `git status` (precondition)",
              git(path, "status", "--porcelain").strip() == "", git(path, "status", "--porcelain"))
    report = wt.stale(repo, registry=reg)
    cls = {it["branch"]: it for it in report["items"]}
    for flag, path in lanes.items():
        name = os.path.basename(path)
        check(f"hidden: a lane at main's tip with a {flag} edit is DIRTY, not MERGED",
              cls[name]["class"] == "DIRTY", str(cls.get(name)))
    report = wt.stale(repo, delete=True, registry=reg)
    after = branches(repo)
    for flag, path in lanes.items():
        name = os.path.basename(path)
        f = os.path.join(path, "a.txt")
        check(f"hidden: stale --delete keeps a {flag} lane, its edit and its branch",
              os.path.isfile(f) and open(f).read() == "hidden edit\n" and name in after,
              str(report["actions"]))


def remote_heads(bare):
    out = subprocess.run(["git", "ls-remote", bare], capture_output=True, text=True, check=True).stdout
    return {ref for _, ref in (line.split("\t") for line in out.splitlines())}


# REMOTE: a local bare repository stands in for the remote; gh is an injected function.
with tempfile.TemporaryDirectory() as tmp:
    repo = fresh_repo(tmp)
    reg = os.path.join(tmp, "live.json")
    bare = os.path.join(tmp, "remote.git")
    subprocess.run(["git", "init", "-q", "--bare", "-b", "main", bare], check=True)
    git(repo, "remote", "add", "origin", bare)

    git(repo, "branch", "r-merged", "main")
    git(repo, "switch", "-q", "-c", "r-squash")
    commit_file(repo, "rs.txt")
    git(repo, "switch", "-q", "main")
    git(repo, "merge", "-q", "--squash", "r-squash")
    git(repo, "commit", "-q", "-m", "squash r-squash")
    git(repo, "switch", "-q", "-c", "r-unmerged")
    commit_file(repo, "ru.txt")
    git(repo, "switch", "-q", "main")
    git(repo, "branch", "r-pr", "main")
    git(repo, "tag", "v1")
    git(repo, "push", "-q", "origin", "main", "r-merged", "r-squash", "r-unmerged", "r-pr", "v1")

    other = os.path.join(tmp, "other")
    subprocess.run(["git", "clone", "-q", bare, other], check=True)
    git(other, "config", "user.email", "t@example.invalid")
    git(other, "config", "user.name", "t")
    git(other, "switch", "-q", "-c", "r-foreign")
    commit_file(other, "rf.txt")
    git(other, "push", "-q", "origin", "r-foreign")

    prs = lambda repo, remote: {"r-pr"}  # noqa: E731

    def gh_down(repo, remote):
        raise wt.WorktreeError("gh: not found")

    start = remote_heads(bare)
    report = wt.stale(repo, registry=reg, pr_heads=prs)
    rc = {it["branch"]: it["class"] for it in report["remote_items"]}
    check("remote: classified against the remote default branch, which is not listed",
          report["remote"] == "origin" and report["remote_base"] == "main" and "main" not in rc,
          str(report))
    check("remote: merged by ancestry and by squash are MERGED",
          rc.get("r-merged") == "MERGED" and rc.get("r-squash") == "MERGED", str(rc))
    check("remote: unique commits are UNMERGED, an open PR is OPEN-PR, an unfetched tip UNDECIDABLE",
          rc.get("r-unmerged") == "UNMERGED" and rc.get("r-pr") == "OPEN-PR"
          and rc.get("r-foreign") == "UNDECIDABLE", str(rc))
    check("remote: report mode deletes nothing on the remote and fetches nothing",
          remote_heads(bare) == start and report["remote_actions"] == []
          and git(repo, "for-each-ref", "refs/remotes/origin/r-foreign").strip() == "", str(report))
    text = wt.format_stale(report)
    check("remote: the printed report has a remote section and says report only",
          "remote origin (default branch main)" in text and "OPEN-PR" in text
          and "stale --delete-remote removes MERGED" in text, text)

    report = wt.stale(repo, registry=reg, delete_remote=True, pr_heads=gh_down)
    check("remote: a gh failure makes every remote branch UNDECIDABLE and deletes none",
          remote_heads(bare) == start and report["remote_items"]
          and all(it["class"] == "UNDECIDABLE" for it in report["remote_items"]), str(report))
    report = wt.stale(repo, registry=reg)
    check("remote: the real gh query refuses a non-GitHub remote, keeping every branch",
          all(it["class"] == "UNDECIDABLE" and "not a GitHub remote" in it["reason"]
              for it in report["remote_items"]), str(report["remote_items"]))

    report = wt.stale(repo, registry=reg, delete_remote=True, pr_heads=prs)
    left = remote_heads(bare)
    check("remote --delete-remote deletes exactly the MERGED branches",
          start - left == {"refs/heads/r-merged", "refs/heads/r-squash"},
          f"{sorted(start - left)} {report['remote_actions']}")
    check("remote --delete-remote keeps main, tags, UNMERGED, OPEN-PR and the fetched foreign work",
          {"refs/heads/main", "refs/tags/v1", "refs/heads/r-unmerged", "refs/heads/r-pr",
           "refs/heads/r-foreign"} <= left
          and {it["branch"]: it["class"] for it in report["remote_items"]}.get("r-foreign") == "UNMERGED",
          f"{sorted(left)} {report['remote_items']}")

    git(repo, "push", "-q", "origin", "main:refs/heads/r-lease")
    moved = git(repo, "rev-parse", "main~1").strip()
    acts = wt._delete_remote_merged(repo, "origin", "main", [
        {"branch": "r-lease", "tip": moved, "class": "MERGED"},
        {"branch": "main", "tip": moved, "class": "MERGED"}])
    check("remote: a tip that moved since classification is refused by the lease; main never goes",
          {"refs/heads/r-lease", "refs/heads/main"} <= remote_heads(bare)
          and any("KEPT remote origin/r-lease" in a for a in acts)
          and any("KEPT remote origin/main" in a for a in acts), str(acts))

# FETCH CONFIG MAPPING ONTO refs/heads: --delete-remote's prune must never reach a local branch.
def ref_sha(repo, ref):
    p = subprocess.run(["git", "-C", repo, "rev-parse", "--verify", "--quiet", ref],
                       capture_output=True, text=True)
    return p.stdout.strip() or None


for label, clone_args, fetch_spec in (("heads refspec", ["--bare"], "+refs/heads/*:refs/heads/*"),
                                      ("mirror clone", ["--mirror"], None)):
    with tempfile.TemporaryDirectory() as tmp:
        seed = fresh_repo(tmp)
        remote = os.path.join(tmp, "remote.git")
        subprocess.run(["git", "init", "-q", "--bare", "-b", "main", remote], check=True)
        git(seed, "branch", "shared")
        git(seed, "branch", "r-merged")
        git(seed, "push", "-q", remote, "main", "shared", "r-merged")
        proj = os.path.join(tmp, "proj.git")
        subprocess.run(["git", "clone", "-q", *clone_args, remote, proj], check=True)
        if fetch_spec:
            git(proj, "config", "remote.origin.fetch", fetch_spec)
        git(proj, "config", "user.email", "t@example.invalid")
        git(proj, "config", "user.name", "t")
        lane = os.path.join(tmp, "lane")
        git(proj, "worktree", "add", "-q", "-b", "lane", lane, "main")
        commit_file(lane, "l.txt")
        git(lane, "switch", "-q", "-c", "wip-other", "main")
        commit_file(lane, "w.txt")
        git(lane, "switch", "-q", "shared")
        commit_file(lane, "s.txt")
        git(lane, "switch", "-q", "lane")
        git(seed, "switch", "-q", "-c", "r-new")
        commit_file(seed, "rn.txt")
        git(seed, "switch", "-q", "main")
        git(seed, "push", "-q", remote, "r-new")
        kept = {b: ref_sha(proj, f"refs/heads/{b}") for b in ("lane", "wip-other", "shared", "main")}
        reg = os.path.join(tmp, "live.json")
        no_prs = lambda repo, remote: set()  # noqa: E731

        for delete in (False, True):
            report = wt.stale(proj, registry=reg, delete=delete, delete_remote=True, pr_heads=no_prs)
            now = {b: ref_sha(proj, f"refs/heads/{b}") for b in kept}
            check(f"remote fetch ({label}, delete={delete}): ran, and fetched into refs/remotes only",
                  report["remote_error"] is None and ref_sha(proj, "refs/remotes/origin/r-new")
                  and ref_sha(proj, "refs/heads/r-new") is None, f"{report['remote_error']}")
            check(f"remote fetch ({label}, delete={delete}): local-only and diverged branches and "
                  "their unpushed commits survive",
                  now == kept and all(wt._has_commit(proj, s) for s in kept.values())
                  and os.path.isfile(os.path.join(lane, "l.txt")), f"{kept} -> {now}")
        check(f"remote fetch ({label}): the merged remote branches, one sharing a diverged local "
              "branch's name, were push-deleted",
              not {"refs/heads/r-merged", "refs/heads/shared"} & remote_heads(remote),
              str(report["remote_actions"]))
        if fetch_spec:
            git(seed, "push", "-q", remote, "main:refs/heads/r-merged2")
            git(proj, "remote", "set-url", "--push", "origin", os.path.join(tmp, "elsewhere.git"))
            report = wt.stale(proj, registry=reg, delete_remote=True, pr_heads=no_prs)
            check("remote: a push URL differing from the fetch URL refuses remote deletion",
                  "push URLs" in (report["remote_error"] or "")
                  and "refs/heads/r-merged2" in remote_heads(remote), str(report["remote_error"]))

# A REMOTE DELETE NEVER REACHES A LOCAL REF: git >= 2.56 maps a push to a bare URL onto the uniquely
# matching remote's fetch refspec, which in a `+refs/heads/*:refs/heads/*` bare clone is the
# same-named local branch. The delete itself, with no fetch or classification in front of it.
with tempfile.TemporaryDirectory() as tmp:
    seed = fresh_repo(tmp)
    remote = os.path.join(tmp, "remote.git")
    subprocess.run(["git", "init", "-q", "--bare", "-b", "main", remote], check=True)
    git(seed, "push", "-q", remote, "main", "main:refs/heads/shared")
    proj = os.path.join(tmp, "proj.git")
    subprocess.run(["git", "clone", "-q", "--bare", remote, proj], check=True)
    git(proj, "config", "remote.origin.fetch", "+refs/heads/*:refs/heads/*")
    remote_tip = ref_sha(remote, "refs/heads/shared")
    tree = git(proj, "rev-parse", "shared^{tree}").strip()
    local_tip = git(proj, "-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit-tree",
                    "-p", "shared", "-m", "unpushed", tree).strip()
    git(proj, "update-ref", "refs/heads/shared", local_tip, remote_tip)
    acts = wt._delete_remote_merged(proj, "origin", "main",
                                    [{"branch": "shared", "tip": remote_tip, "class": "MERGED"}])
    check("remote delete: the remote branch goes, the same-named local branch and its unpushed "
          "commit stay (bare clone, +refs/heads/*:refs/heads/*)",
          ref_sha(remote, "refs/heads/shared") is None
          and ref_sha(proj, "refs/heads/shared") == local_tip and wt._has_commit(proj, local_tip)
          and any("deleted remote branch origin/shared" in a for a in acts),
          f"local {ref_sha(proj, 'refs/heads/shared')} want {local_tip}; {acts}")

# REPOSITORY IDENTITY: one key per GitHub repository whatever the spelling; anything else verbatim.
SAME = ("https://github.com/o/r", "https://github.com/o/r.git", "https://github.com/o/r/",
        "git@github.com:o/r.git", "git@github.com:o/r", "ssh://git@github.com/o/r.git",
        "github.com:o/r.git", "https://x-access-token:T@github.com/o/r.git")
check("repo_key: every GitHub spelling of o/r is one key",
      {wt.repo_key(u) for u in SAME} == {"github:o/r"}, str({u: wt.repo_key(u) for u in SAME}))
for a, b in (("https://github.com/o/r", "https://github.com/o/r2"),
             ("https://github.com/o/r", "https://github.com/O/r"),
             ("https://github.com/o/r", "https://github.com.evil.example/o/r"),
             ("https://github.com/o/r", "https://github.com/o/r/extra"),
             ("git@gitlab.com:o/r.git", "https://gitlab.com/o/r"),
             ("alice@host:r", "bob@host:r"), ("ssh://alice@host/r", "host:r"),
             ("/srv/a.git", "/srv/b.git")):
    check(f"repo_key: {a} and {b} are different repositories", wt.repo_key(a) != wt.repo_key(b),
          f"{wt.repo_key(a)} {wt.repo_key(b)}")


def seeded_bare(path, *branches):
    """A bare repository at `path` holding main plus each branch at main's tip; returns that tip."""
    subprocess.run(["git", "init", "-q", "--bare", "-b", "main", path], check=True)
    seed = fresh_repo(os.path.dirname(path) + os.sep + "seed-" + os.path.basename(path))
    for b in branches:
        git(seed, "branch", b)
    git(seed, "push", "-q", path, "main", *branches)
    return git(seed, "rev-parse", "main").strip()


# PUSH TARGET: pushInsteadOf rewrites even an explicit push URL, so the delete checks where it goes.
with tempfile.TemporaryDirectory() as tmp:
    bare, other = os.path.join(tmp, "remote.git"), os.path.join(tmp, "other.git")
    tip = seeded_bare(bare, "r-merged")
    subprocess.run(["git", "clone", "-q", "--bare", bare, other], check=True)
    repo = fresh_repo(os.path.join(tmp, "work"))
    git(repo, "remote", "add", "origin", "alias:remote")
    git(repo, "config", f"url.{bare}.insteadOf", "alias:remote")
    git(repo, "config", f"url.{other}.pushInsteadOf", bare)
    item = [{"branch": "r-merged", "tip": tip, "class": "MERGED"}]
    check("push target: git reports the pushInsteadOf destination, not the URL passed",
          wt.push_target(repo, bare, "refs/heads/r-merged", tip) == other, "")
    acts = wt._delete_remote_merged(repo, "origin", "main", item)
    check("push target: an insteadOf + pushInsteadOf chain to another repository refuses the delete",
          "refs/heads/r-merged" in remote_heads(bare) and "refs/heads/r-merged" in remote_heads(other)
          and len(acts) == 1 and acts[0].startswith("KEPT remote origin/r-merged: a push would go to")
          and other in acts[0], str(acts))
    report = wt.stale(repo, registry=os.path.join(tmp, "live.json"), delete_remote=True,
                      pr_heads=lambda r, m: set())
    check("push target: stale --delete-remote over the chain deletes in neither repository",
          "refs/heads/r-merged" in remote_heads(bare) and "refs/heads/r-merged" in remote_heads(other)
          and report["remote_actions"] and all(a.startswith("KEPT") for a in report["remote_actions"]),
          f"{report['remote_error']} {report['remote_actions']}")
    git(repo, "config", "--unset", f"url.{other}.pushInsteadOf")
    acts = wt._delete_remote_merged(repo, "origin", "main", item)
    check("push target: control, without the rewrite the same delete goes through",
          "refs/heads/r-merged" not in remote_heads(bare) and "refs/heads/r-merged" in remote_heads(other)
          and acts == [f"deleted remote branch origin/r-merged (was {tip[:10]})"], str(acts))

# GITHUB https -> ssh pushInsteadOf, served offline: a fake ssh runs the pack command in a local
# directory laid out like github.com, so `git@github.com:o/r.git` is <gh>/o/r.git.
with tempfile.TemporaryDirectory() as tmp:
    gh = os.path.join(tmp, "gh")
    os.makedirs(os.path.join(gh, "o"))
    os.makedirs(os.path.join(gh, "evil"))
    tip = seeded_bare(os.path.join(gh, "o", "r.git"), "r-gh", "r-chain")
    subprocess.run(["git", "clone", "-q", "--bare", os.path.join(gh, "o", "r.git"),
                    os.path.join(gh, "evil", "r.git")], check=True)
    fake_ssh = os.path.join(tmp, "fake-ssh")
    with open(fake_ssh, "w") as fh:
        fh.write('#!/bin/sh\ncase "$1" in *github.com) ;; *) exit 1 ;; esac\n'
                 f'cd "{gh}" || exit 1\ncmd=$2\nexec sh -c "git ${{cmd#git-}}"\n')
    os.chmod(fake_ssh, 0o755)
    saved_env = {k: os.environ.get(k) for k in ("GIT_SSH_COMMAND", "GIT_SSH_VARIANT")}
    os.environ.update(GIT_SSH_COMMAND=fake_ssh, GIT_SSH_VARIANT="simple")
    try:
        repo = fresh_repo(os.path.join(tmp, "work"))
        git(repo, "remote", "add", "origin", "https://github.com/o/r.git")
        git(repo, "config", "url.git@github.com:.pushInsteadOf", "https://github.com/")
        item = [{"branch": "r-gh", "tip": tip, "class": "MERGED"}]
        to = wt.push_target(repo, "https://github.com/o/r.git", "refs/heads/r-gh", tip)
        acts, err = attempt(lambda: wt._delete_remote_merged(repo, "origin", "main", item))
        check("github: the https -> ssh pushInsteadOf reaches the same repository and deletes",
              err is None and wt.repo_key(to) == "github:o/r" and to != "https://github.com/o/r.git"
              and "refs/heads/r-gh" not in remote_heads(os.path.join(gh, "o", "r.git"))
              and acts == [f"deleted remote branch origin/r-gh (was {tip[:10]})"], f"{to} {acts}")

        git(repo, "remote", "set-url", "origin", "ghalias:o/r.git")
        git(repo, "config", "url.https://github.com/.insteadOf", "ghalias:")
        git(repo, "config", "url.git@github.com:evil/r.git.pushInsteadOf", "https://github.com/o/r.git")
        item = [{"branch": "r-chain", "tip": tip, "class": "MERGED"}]
        acts, err = attempt(lambda: wt._delete_remote_merged(repo, "origin", "main", item))
        check("github: a chain rewriting the push to another GitHub repository sharing the tip refuses",
              err is None and "refs/heads/r-chain" in remote_heads(os.path.join(gh, "o", "r.git"))
              and "refs/heads/r-chain" in remote_heads(os.path.join(gh, "evil", "r.git"))
              and len(acts) == 1 and "a push would go to github.com:evil/r.git" in acts[0], str(acts))
    finally:
        for k, v in saved_env.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v

with tempfile.TemporaryDirectory() as tmp:
    repo = os.path.join(tmp, "trunk")
    os.makedirs(repo)
    git(repo, "init", "-q", "-b", "trunk")
    _, err = attempt(lambda: wt.default_branch(repo))
    check("stale refuses to guess a default branch that is neither origin/HEAD, main nor master",
          isinstance(err, wt.WorktreeError), repr(err))

# A LANE OF ANOTHER REPOSITORY: `recover --remove --repo <bage>` reaps its `bage-gate-lane-<job>`
# build dir, never the same-named `hylla-gate-lane-<job>`, which only Hylla's own lanes decide.
with tempfile.TemporaryDirectory() as tmp, \
        tempfile.TemporaryDirectory(dir=BOX, prefix="wt-test-") as scratch:
    os.environ[wt.reap.SCRATCH_VAR] = scratch
    wt.reap.init_root(scratch)
    src = fresh_repo(tmp)
    bage = os.path.join(tmp, "bage")
    subprocess.run(["git", "clone", "-q", "--bare", src, bage], check=True, capture_output=True)
    git(bage, "worktree", "add", "-q", os.path.join(bage, "main"), "main")
    lanes = {}
    for job, pid in (("crashed", 999999), ("alive", os.getpid())):
        lanes[job] = os.path.join(bage, "lanes", wt.PREFIX + job)
        git(bage, "worktree", "add", "-q", "--lock", "--reason", wt.lock_reason(job, pid),
            "-b", wt.BRANCH_PREFIX + job, lanes[job], "main")
    built = {job: os.path.join(scratch, "bage-gate-lane-" + job) for job in lanes}
    decoy = os.path.join(scratch, "hylla-gate-lane-crashed")
    mkdirs(*built.values(), decoy)
    for job, path in built.items():
        wt.reap.write_lane_owner(path, bage, job)
    saved_lsof = wt.reap.lsof_snapshot
    wt.reap.lsof_snapshot = lambda: "p1\nfcwd\nn/nowhere\n"
    try:
        rc = wt.main(["recover", "--remove", "--repo", bage])
    finally:
        wt.reap.lsof_snapshot = saved_lsof
    check("recover --repo <another repository> removes its crashed lane",
          rc == 0 and not os.path.exists(lanes["crashed"]), str(rc))
    check("recover --repo <another repository> reaps that lane's own build dir",
          not os.path.exists(built["crashed"]), "")
    check("recover of another repository's lane never touches the same-named Hylla build dir",
          os.path.isdir(decoy), "")
    check("recover of another repository keeps its live lane and that lane's build dir",
          os.path.isdir(lanes["alive"]) and os.path.isdir(built["alive"]), "")

# UNLANDED LANES: a `work/*` branch holding commits main lacks is accounted for only while its
# lease or an unexpired KEEP stands; otherwise it is UNACCOUNTED, wherever it is listed.
HOUR = 3600


def lane_at(repo, job, commits=1):
    """A worktree on `work/<job>` beside the repo, as lanes.py places it, holding `commits` commits."""
    path = os.path.join(wt.lanes_root(repo), wt.PREFIX + job)
    git(repo, "worktree", "add", "-q", "-b", wt.BRANCH_PREFIX + job, path, "main")
    for i in range(commits):
        commit_file(path, f"{job}-{i}.txt")
    return path


def states(repo, now):
    return {it["job"]: it["state"] for it in wt.unlanded(repo, now=now)}


def run_cli(*argv, stdin=""):
    p = subprocess.run([sys.executable, "-B", os.path.join(os.path.dirname(wt.__file__),
                                                          "worktrees.py"), *argv],
                       input=stdin, capture_output=True, text=True)
    return p.returncode, p.stdout, p.stderr


with tempfile.TemporaryDirectory() as tmp:
    repo = fresh_repo(tmp)
    t0 = time.time()
    a = lane_at(repo, "alpha", commits=2)
    check("an unmerged lane with no disposition is UNACCOUNTED, with its commits ahead",
          [(it["job"], it["state"], it["ahead"]) for it in wt.unlanded(repo, now=t0)]
          == [("alpha", "UNACCOUNTED", 2)], str(wt.unlanded(repo, now=t0)))
    _, err = attempt(lambda: wt.record_mint(repo, "alpha", "", now=t0))
    check("minting refuses an empty card", isinstance(err, wt.WorktreeError), repr(err))
    _, err = attempt(lambda: wt.record_mint(repo, "alpha", "two words", now=t0))
    check("minting refuses a card key with whitespace", isinstance(err, wt.WorktreeError), repr(err))
    wt.record_mint(repo, "alpha", "card-a1", now=t0)
    stored = subprocess.run(["git", "config", "--file", os.path.join(wt.common_dir(repo), "config"),
                             "--get", "lane.alpha.card"], capture_output=True, text=True).stdout.strip()
    check("the card is stored in the COMMON git config, where every worktree reads it",
          stored == "card-a1", stored)
    check("a minted lane is leased for a day", states(repo, t0 + 23 * HOUR) == {"alpha": "leased"},
          str(states(repo, t0 + 23 * HOUR)))
    check("past its lease the lane is UNACCOUNTED again",
          states(repo, t0 + 25 * HOUR) == {"alpha": "UNACCOUNTED"}, str(states(repo, t0 + 25 * HOUR)))
    check("the unaccounted list names exactly the expired lane",
          [it["job"] for it in wt.unaccounted(repo, now=t0 + 25 * HOUR)] == ["alpha"], "")

    # The post-commit hook renews by checkout; main and a foreign path renew nothing.
    check("lease_from_checkout renews the lane a checkout is",
          wt.lease_from_checkout(a, now=t0 + 25 * HOUR) == "alpha"
          and states(repo, t0 + 48 * HOUR) == {"alpha": "leased"}, str(states(repo, t0 + 48 * HOUR)))
    check("lease_from_checkout renews nothing for main", wt.lease_from_checkout(repo) is None, "")

    # KEEP: card, ruling and an expiry; defaults to seven days; refuses what cannot be a keep.
    for label, kw in (("no ruling", {"card": "k1", "ruling": ""}),
                      ("a bad card", {"card": "k 1", "ruling": "DL-523"}),
                      ("an expiry already past", {"card": "k1", "ruling": "DL-523",
                                                  "until": "2000-01-01"}),
                      ("an unreadable expiry", {"card": "k1", "ruling": "DL-523", "until": "soon"})):
        _, err = attempt(lambda kw=kw: wt.keep(repo, "alpha", now=t0 + 50 * HOUR, **kw))
        check(f"keep refuses {label}", isinstance(err, wt.WorktreeError), repr(err))
    _, err = attempt(lambda: wt.keep(repo, "nosuch", card="k1", ruling="DL-1", now=t0))
    check("keep refuses a lane with no branch", isinstance(err, wt.WorktreeError), repr(err))
    t1 = t0 + 50 * HOUR
    until = wt.keep(repo, "alpha", card="k1", ruling="DL-523 item 2", now=t1)
    check("keep defaults to seven days", abs(until - (t1 + 7 * 24 * HOUR)) < 2, str(until - t1))
    check("a kept lane is accounted for until its keep runs out",
          states(repo, t1 + 6 * 24 * HOUR) == {"alpha": "kept"}, str(states(repo, t1 + 6 * 24 * HOUR)))
    check("past its keep the lane is UNACCOUNTED again",
          states(repo, t1 + 8 * 24 * HOUR) == {"alpha": "UNACCOUNTED"}, "")
    until = wt.keep(repo, "alpha", card="k1", ruling="DL-523", until="2099-01-02", now=t1)
    check("keep takes a date as the end of that day",
          time.strftime("%Y-%m-%d", time.gmtime(until)) == "2099-01-02", str(until))

    # renew: a lane with no card needs one named; a renew with one leases it.
    b = lane_at(repo, "bravo")
    _, err = attempt(lambda: wt.renew(repo, "bravo", now=t0))
    check("renew refuses a lane that has no card and names none", isinstance(err, wt.WorktreeError)
          and "--card" in str(err), repr(err))
    wt.renew(repo, "bravo", card="card-b", now=t0)
    check("renew with a card leases the lane", states(repo, t0 + HOUR).get("bravo") == "leased", "")

    # A branch with no worktree is work too.
    git(repo, "branch", wt.BRANCH_PREFIX + "charlie", wt.BRANCH_PREFIX + "bravo")
    check("an unmerged branch with no worktree is UNACCOUNTED",
          states(repo, t0 + HOUR).get("charlie") == "UNACCOUNTED", str(states(repo, t0 + HOUR)))

    # Merged lanes are not unlanded: by ancestry, and by a squash merge with an expired lease.
    git(repo, "merge", "-q", "--no-ff", "-m", "merge bravo", wt.BRANCH_PREFIX + "bravo")
    d = lane_at(repo, "delta")
    git(repo, "merge", "-q", "--squash", wt.BRANCH_PREFIX + "delta")
    git(repo, "commit", "-q", "-m", "squash delta")
    got = states(repo, t0 + 100 * HOUR)
    check("a merged lane and a squash-merged lane are not unlanded",
          "bravo" not in got and "charlie" not in got and "delta" not in got and got.get("alpha"),
          str(got))

    # A job name reused: minting it again drops an old KEEP.
    wt.record_mint(repo, "alpha", "card-a2", now=t1 + 8 * 24 * HOUR)
    cfg = wt.lane_config(repo).get("alpha", {})
    check("minting again replaces the card and drops the old keep",
          cfg.get("card") == "card-a2" and "keep" not in cfg, str(cfg))
    wt.forget(repo, "alpha")
    check("forget removes the lane's whole disposition", "alpha" not in wt.lane_config(repo), "")
    wt.forget(repo, "alpha")  # a second forget of nothing is not an error

    # The refusal names each lane with commits ahead, age and card, and gives every way out.
    later = t0 + 400 * HOUR
    text = wt.format_refusal(wt.unaccounted(repo, now=later), now=later)
    for want in ("work/alpha", "2 commit(s)", "card none", "land.py alpha -m",
                 "git tag archive/alpha work/alpha", "land.py alpha --discard",
                 "lanes.py keep alpha --card", "lanes.py renew alpha"):
        check(f"the refusal says {want!r}", want in text, text)

    # recover says UNACCOUNTED, not "keep", for such a lane; a leased one stays a plain keep.
    wt.renew(repo, "alpha", card="card-a3", now=time.time() - 48 * HOUR)
    git(repo, "worktree", "lock", "--reason", wt.lock_reason("alpha", 999981), a)
    printed = wt.format_recover(wt.recover(repo))
    check("recover prints UNACCOUNTED for an unmerged lane with no standing disposition",
          f"UNACCOUNTED {a}" in printed and f"keep {a}:" not in printed, printed)
    wt.renew(repo, "alpha", now=time.time())
    printed = wt.format_recover(wt.recover(repo))
    check("recover keeps a leased unmerged lane as before",
          f"keep {a}:" in printed and "UNACCOUNTED" not in printed, printed)
    wt.renew(repo, "alpha", now=time.time() - 48 * HOUR)

    # THE HOOKS. Stop: one block per stop, never while already continuing from a stop hook.
    rc, out, err = run_cli("unlanded", "--repo", repo, "--hook", "stop",
                           stdin=json.dumps({"stop_hook_active": False}))
    decision = json.loads(out) if out.strip() else {}
    check("the Stop hook blocks while a lane is unaccounted, naming it and the ways out",
          rc == 0 and decision.get("decision") == "block" and "work/alpha" in decision.get("reason", "")
          and "lanes.py keep" in decision.get("reason", ""), f"{rc} {out!r} {err!r}")
    rc, out, err = run_cli("unlanded", "--repo", repo, "--hook", "stop",
                           stdin=json.dumps({"stop_hook_active": True}))
    check("the Stop hook never blocks a turn a stop hook is already continuing",
          rc == 0 and not out.strip(), f"{rc} {out!r} {err!r}")
    saved_off = os.environ.get(wt.STOP_OFF_VAR)
    os.environ[wt.STOP_OFF_VAR] = "off"
    try:
        rc, out, err = run_cli("unlanded", "--repo", repo, "--hook", "stop",
                               stdin=json.dumps({"stop_hook_active": False}))
    finally:
        if saved_off is None:
            os.environ.pop(wt.STOP_OFF_VAR)
        else:
            os.environ[wt.STOP_OFF_VAR] = saved_off
    check("the Stop hook's off switch silences it", rc == 0 and not out.strip(), f"{rc} {out!r}")
    rc, out, err = run_cli("unlanded", "--repo", repo, "--hook", "stop", stdin="not json")
    check("the Stop hook does not block on input it cannot read, and says why",
          rc != 0 and not out.strip() and err.strip(), f"{rc} {out!r} {err!r}")
    rc, out, err = run_cli("unlanded", "--repo", repo, "--hook", "session-start", stdin="{}")
    check("the SessionStart hook lists every unmerged lane with card and disposition",
          rc == 0 and "work/alpha" in out and "UNACCOUNTED" in out and "card-a3" in out
          and "{job}" not in out, f"{rc} {out!r} {err!r}")
    wt.renew(repo, "alpha", now=time.time())
    rc, out, err = run_cli("unlanded", "--repo", repo, "--hook", "stop",
                           stdin=json.dumps({"stop_hook_active": False}))
    check("the Stop hook stays silent while every unmerged lane is leased or kept",
          rc == 0 and not out.strip(), f"{rc} {out!r} {err!r}")
    rc, out, err = run_cli("unlanded", "--repo", repo, "--hook", "session-start", stdin="{}")
    check("the SessionStart hook still lists a leased lane", rc == 0 and "leased" in out, out)
    git(repo, "merge", "-q", "--no-ff", "-m", "merge alpha", wt.BRANCH_PREFIX + "alpha")
    git(repo, "worktree", "unlock", a)
    rc, out, err = run_cli("unlanded", "--repo", repo, "--hook", "session-start", stdin="{}")
    check("the SessionStart hook is quiet when nothing is unlanded", rc == 0 and not out.strip(),
          f"{rc} {out!r} {err!r}")
    # The hook command the post-commit block runs renews the committing lane's lease.
    wt.renew(repo, "alpha", now=time.time() - 48 * HOUR)
    rc, out, err = run_cli("lease", "--checkout", b)
    check("`worktrees.py lease --checkout <lane>` renews that lane's lease",
          rc == 0 and states(repo, time.time()).get("bravo") in (None, "leased")
          and wt.lane_config(repo)["bravo"].get("lease"), f"{rc} {out!r} {err!r}")
    rc, out, err = run_cli("lease", "--checkout", repo)
    check("`lease` in main is a quiet no-op", rc == 0, f"{rc} {err!r}")

    # The Stop hook cannot read the lanes: it BLOCKS, saying so, once per stop; never silent.
    nogit = os.path.join(tmp, "not-a-repo")
    os.makedirs(nogit)
    rc, out, err = run_cli("unlanded", "--repo", nogit, "--hook", "stop",
                           stdin=json.dumps({"stop_hook_active": False}))
    decision = json.loads(out) if out.strip().startswith("{") else {}
    check("the Stop hook blocks, naming the failure, when it cannot read the lanes",
          rc == 0 and decision.get("decision") == "block"
          and "cannot read" in decision.get("reason", "") and nogit in decision.get("reason", ""),
          f"{rc} {out!r} {err!r}")
    rc, out, err = run_cli("unlanded", "--repo", nogit, "--hook", "stop",
                           stdin=json.dumps({"stop_hook_active": True}))
    check("an unreadable lane list still blocks at most once per stop",
          rc == 0 and not out.strip(), f"{rc} {out!r} {err!r}")
    saved_unlanded = wt.unlanded

    def broken(*a, **k):
        raise RuntimeError("a defect in the listing itself")
    wt.unlanded = broken
    try:
        rc, out, err = wt.hook(repo, "stop", json.dumps({"stop_hook_active": False}))
    finally:
        wt.unlanded = saved_unlanded
    decision = json.loads(out) if out.strip().startswith("{") else {}
    check("the Stop hook blocks on any failure reading the lanes, not only a git one",
          rc == 0 and decision.get("decision") == "block"
          and "a defect in the listing itself" in decision.get("reason", ""), f"{rc} {out!r} {err!r}")

# EVERY PATH THAT REMOVES A LANE DROPS ITS DISPOSITION once nothing unmerged needs it: remove,
# recover --remove, stale --delete, and the sweep for a lane removed by hand. A disposition still
# answering for a branch with unmerged work, or for a registered lane, stays.
with tempfile.TemporaryDirectory() as tmp, \
        tempfile.TemporaryDirectory(dir=BOX, prefix="wt-forget-") as scratch:
    repo = fresh_repo(tmp)
    reg = os.path.join(tmp, "live.json")
    os.environ[wt.reap.SCRATCH_VAR] = scratch
    os.environ[wt.reap.MIN_FREE_VAR] = "0"
    wt.reap.init_root(scratch)

    def jobs():
        return set(wt.lane_config(repo))

    live = wt.create(repo, "livelane", pid=os.getpid())
    wt.record_mint(repo, "livelane", "card-live")

    wt.create(repo, "rmmerged")
    wt.record_mint(repo, "rmmerged", "card-rm")
    kept_path = wt.create(repo, "rmunmerged")
    commit_file(kept_path, "unmerged.txt")
    wt.record_mint(repo, "rmunmerged", "card-um")
    wt.keep(repo, "rmunmerged", card="card-um", ruling="DL-1")
    wt.remove(repo, "rmmerged")
    wt.remove(repo, "rmunmerged")
    check("remove drops a merged lane's disposition", "rmmerged" not in jobs(), str(jobs()))
    check("remove keeps the disposition of a branch it kept for unmerged work",
          wt.lane_config(repo).get("rmunmerged", {}).get("keep"), str(wt.lane_config(repo)))

    wt.create(repo, "crashed", pid=999979)
    wt.record_mint(repo, "crashed", "card-c")
    report = wt.recover(repo)
    check("recover without --remove forgets nothing", "crashed" in jobs(), str(jobs()))
    report = wt.recover(repo, remove=True)
    check("recover --remove drops a removed lane's disposition", "crashed" not in jobs(),
          f"{jobs()} {report}")

    loose = wt.create(repo, "loose")
    git(repo, "worktree", "unlock", loose)
    wt.record_mint(repo, "loose", "card-l")
    wt.stale(repo, registry=reg)
    check("stale without --delete forgets nothing", "loose" in jobs(), str(jobs()))
    report = wt.stale(repo, delete=True, registry=reg)
    check("stale --delete drops the disposition of a lane it removed",
          not os.path.exists(loose) and "loose" not in jobs(), f"{jobs()} {report['actions']}")

    # Removed by hand: worktree and branch gone, its config left behind.
    byhand = wt.create(repo, "byhand")
    wt.record_mint(repo, "byhand", "card-h")
    git(repo, "worktree", "unlock", byhand)
    git(repo, "worktree", "remove", "--force", byhand)
    git(repo, "branch", "-D", wt.BRANCH_PREFIX + "byhand")
    lsof_none = lambda: "p1\nfcwd\nn/nowhere\n"  # noqa: E731
    sweep_kw = dict(root=scratch, repo=repo, env={wt.reap.IDLE_VAR: "6"}, lsof=lsof_none,
                    registry=reg, uid=4242)
    dry = wt.reap.sweep(dry_run=True, **sweep_kw)
    check("a dry-run sweep forgets nothing but says what it would",
          "byhand" in jobs() and any("byhand" in n for n in dry["notes"]), str(dry["notes"]))
    swept = wt.reap.sweep(**sweep_kw)
    check("the sweep drops the disposition of a lane removed by hand",
          "byhand" not in jobs() and any("byhand" in n for n in swept["notes"]),
          f"{jobs()} {swept['notes']}")
    check("no removal path dropped a live lane's disposition or an unmerged branch's keep",
          {"livelane", "rmunmerged"} <= jobs(), str(jobs()))
    wt.remove(repo, "livelane")

# ONE MAIN CHECKOUT: every tool names main by git's record (`primary_checkout`), never by folder
# names. Each layout here is one where a folder rule names another path: a bare layout whose
# default-branch worktree is not called `main`, and an ordinary repository whose lane sits where
# `lanes_root` puts it. Each tool runs from a copy inside the lane, as a lane's agent runs it.
TOOLS = os.path.dirname(os.path.abspath(__file__))


def tool_copy(lane):
    dest = os.path.join(lane, ".claude", "tools")
    os.makedirs(dest)
    for name in os.listdir(TOOLS):
        if name.endswith(".py") and not name.endswith("_test.py"):
            shutil.copy2(os.path.join(TOOLS, name), dest)


def mains_named_from(lane):
    probe = ("import sys; sys.path.insert(0, '.claude/tools'); import land, lanes, statusline; "
             "print(land.REPO); print(statusline.REPO); print(lanes.pdfium_dir()); "
             "print(land.LANES); print(statusline.LANES)")
    p = subprocess.run([sys.executable, "-B", "-c", probe], cwd=lane, capture_output=True,
                       text=True)
    return p.stdout.split() if p.returncode == 0 else [f"exit {p.returncode}: {p.stderr[-400:]}"]


with tempfile.TemporaryDirectory(dir=BOX, prefix="wt-main-") as tmp:
    seed = fresh_repo(tmp)
    bare = os.path.join(tmp, "bare")
    subprocess.run(["git", "clone", "-q", "--bare", seed, bare], check=True)
    trunk = os.path.join(bare, "trunk")
    git(bare, "worktree", "add", "-q", trunk, "main")
    in_bare = os.path.join(bare, "lanes", "wt-x")
    git(bare, "worktree", "add", "-q", "-b", "work/x", in_bare, "main")
    plain = os.path.join(tmp, "plain")
    subprocess.run(["git", "clone", "-q", seed, plain], check=True)
    in_plain = os.path.join(wt.lanes_root(plain), "wt-y")
    git(plain, "worktree", "add", "-q", "-b", "work/y", in_plain, "main")
    for label, lane, main in (("a bare layout whose main worktree is `trunk`", in_bare, trunk),
                              ("an ordinary repository's `<name>-lanes` lane", in_plain, plain)):
        main = os.path.realpath(main)
        check(f"one main checkout: git names {label}'s main",
              wt.primary_checkout(lane) == main, wt.primary_checkout(lane))
        tool_copy(lane)
        lanes_dir = os.path.realpath(os.path.dirname(lane))
        want = [main, main, os.path.join(main, "vendor", "pdfium", "lib"), lanes_dir, lanes_dir]
        got = [os.path.realpath(p) for p in mains_named_from(lane)]
        check(f"one main checkout: land, statusline and lanes.pdfium_dir from {label} name it, "
              "and land and statusline name its lanes folder",
              got == want, f"got {got}, want {want}")
    check("one main checkout: no folder-name rule is left beside it",
          not hasattr(wt, "main_checkout"), "worktrees.main_checkout still exists")

for name, ok, detail in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}" + ("" if ok else f"\n        {detail}"))
print("RESULT:", "PASS" if all(ok for _, ok, _ in checks) else "FAIL")
sys.exit(0 if all(ok for _, ok, _ in checks) else 1)
