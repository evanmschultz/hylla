"""worktrees.py against a THROWAWAY repository: create, remove, crash recovery, and what must survive.

Every case runs in a fresh temp repo, never this project's, so no test can touch real branches.
"""

import os
import subprocess
import sys
import tempfile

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


with tempfile.TemporaryDirectory() as tmp:
    repo = fresh_repo(tmp)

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

    # REMOVE, merged: branch goes with it
    done = wt.remove(repo, "job1")
    check("remove deletes the worktree", not os.path.exists(path), str(done))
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
