"""Land a finished lane: commit it, merge it, reap it.

His standing rule is one sequence per finished unit — checks, merge, delete the
branch AND its worktree, push — run the moment the unit is done rather than
batched. Doing that by hand eight times in a day produced a real failure: main
still held uncommitted copies of the files being landed, so the merge aborted
with "would be overwritten". This refuses that case up front instead.

    python3 -B land.py <lane> -m "type(scope): subject"
    python3 -B land.py <lane> --check      # report readiness, change nothing
    python3 -B land.py <lane> --reap       # already-merged lane: delete it only
    python3 -B land.py <lane> --discard    # UNMERGED lane whose tip tag archive/<lane> holds
    python3 -B land.py --repo <bage> <lane> --reap [--base origin/main]
                                           # another repository's lane (`lanes.py --repo`)

ANOTHER REPOSITORY'S LANE (an owned package such as bage) is merged by its own pull request, so
only --reap is offered. It must be merged into --base, default `origin/main`: the branch it was cut
from, which a package repository's local `main` lags. Its branch goes by compare-and-delete at the
tip that was checked, since `branch -d` asks the lagging `main`. Its one build dir is
`<name>-gate-lane-<lane>` (`reap.lane_prefix`), cleaned from that repository's own checkout; a
same-named Hylla lane's build dirs and test runtime are not its to touch.

A LANE WHOSE WORK IS ALREADY COMMITTED LANDS THE SAME WAY: `-m` on a clean lane whose branch holds
commits main lacks skips the stage and commit and merges, reaps and rebuilds as for any landing.
So does a `work/<lane>` branch whose worktree is already gone. Committing is how work leaves the
"parked" count, so refusing a committed lane is what stranded it.

EVERY PATH THAT REMOVES A LANE DROPS ITS DISPOSITION (`lane.<lane>.*` in the common git config,
`worktrees.record_mint`), so a later lane of the same name starts with none: this one, and
`worktrees.remove`, `recover --remove`, `stale --delete` and `reap.py sweep` through
`worktrees.forget_settled`, which keeps a disposition only while its lane is registered or its
branch holds unmerged work. The sweep is the backstop for a lane removed by hand.

REFUSES rather than guesses:
  · a lane with nothing to commit and no commit main lacks
  · a lane whose formatting is dirty — the commit hook denies it anyway, and
    failing here names the cause instead of leaving it to the hook
  · main holding uncommitted changes to any path the lane also touches, which
    is the merge-abort case
  · a commit subject that is not a conventional one-liner under 72 chars
  · on either path, a lane whose lock names a LIVE pid that is not this process
    or one of its ancestors: that lane is another session's work in progress.
    A lock naming a dead pid is stale and is lifted; the owner landing its own
    lane is the owner acting

Never passes --no-verify: the hooks are the point. The landing commit and the merge set
GRAPHIFY_SKIP_HOOK=1 and nothing else does: the post-commit graph block would rebuild a lane
about to be deleted, detached and by absolute path, recreating the deleted lane's folder, and the
post-merge one would rebuild main in the background while this rebuilds it in the foreground.

A LANDING ENDS BY REBUILDING MAIN'S GRAPH (`lanegraph.rebuild`), waited for and bounded; a failed
rebuild exits 1 after the merge and reap, naming the step.

DISCARDING a superseded lane is a reap without the merged check, and the tag replaces it: the
branch goes only when tag `archive/<lane>` points at exactly its tip, so every discarded commit stays
reachable and the branch comes back with `git branch work/<lane> archive/<lane>`. It refuses
uncommitted changes, which no tag keeps, and a live owner, as --reap does. Hylla's own lanes only.

REAPING a lane, on every path, removes everything the lane minted: its
worktree and branch, its six build dirs (`cargo clean`), and its test runtime
(`lanetest.release`: recorded processes stopped by exact pid + identity, its
`cas-sim-<job>-*` simulators, its data dir). A graphify rebuild still working in
the lane is waited for first, bounded by LAND_SETTLE_SECONDS.
"""

import argparse
import os
import re
import shutil
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
# ONE source of truth for the lane naming: a second hardcoded copy drifts, and a tool then mints a
# name the sweep does not recognise as owned.
from worktrees import BRANCH_PREFIX, PREFIX  # noqa: E402
import reap as reaptool  # noqa: E402  (`reap` is this module's own verb)
import lanegraph  # noqa: E402
import lanetest  # noqa: E402
import worktrees  # noqa: E402

REPO = worktrees.main_checkout(Path(__file__).resolve().parents[2])
LANES = REPO.parent / "lanes"
SUBJECT_MAX = 72
TYPES = ("feat", "fix", "refactor", "chore", "docs", "test", "ci", "style", "perf")


def run(args: list[str], cwd: Path, env: dict | None = None) -> subprocess.CompletedProcess:
    return subprocess.run(args, cwd=cwd, capture_output=True, text=True, env=env)


# The lane is deleted seconds after its last commit, so graphify's post-commit rebuild of it is
# pure waste — and, run detached with absolute paths, it recreates the deleted lane's folder.
NO_GRAPH_REBUILD = {**os.environ, "GRAPHIFY_SKIP_HOOK": "1"}


class Refusal(RuntimeError):
    pass


def changed_paths(cwd: Path) -> set[str]:
    """Uncommitted paths. A `git status` that FAILS is a refusal, never an empty set: an empty set
    reads as a clean lane, and `worktree remove --force` then deletes whatever it could not read."""
    done = run(["git", "status", "--porcelain"], cwd)
    if done.returncode != 0:
        raise Refusal(f"git status in {cwd} failed (exit {done.returncode}): "
                      f"{(done.stderr or done.stdout).strip()}; cannot tell work from trash")
    out = done.stdout
    paths = set()
    for line in out.splitlines():
        if len(line) > 3:
            paths.add(line[3:].strip().split(" -> ")[-1])
    return paths


def subject_problem(subject: str) -> str | None:
    if len(subject) > SUBJECT_MAX:
        return f"subject is {len(subject)} chars, over {SUBJECT_MAX}"
    if "\n" in subject:
        return "subject must be one line"
    head = subject.split(":", 1)[0]
    kind = head.split("(", 1)[0]
    if kind not in TYPES:
        return f"'{kind}' is not a conventional type {TYPES}"
    body = subject.split(":", 1)[1].strip() if ":" in subject else ""
    if not body:
        return "subject has no message after the colon"
    if body.endswith("."):
        return "subject ends with a period"
    return None


# Anchored to a COMMENT, so this file naming the markers does not trip its own
# guard and no path needs carving out of the scan — a carve-out could only make
# the guard refuse less.
#
# RANGES over the INTENT rather than enumerating phrasings. The first cut listed
# two exact strings and a third spelling walked straight past it ("SCRATCH PROBE
# — delete this file"), which is the enumeration failure: a list of known
# spellings refuses only what someone already thought of. Two shapes catch the
# intent instead — a comment that asks for the file's removal, and a comment
# that labels the file disposable — plus the falsifier-mutation marker, which is
# a fixed convention rather than prose.
#
# The removal arms take the bare imperative verb only. Past and third-person
# forms DESCRIBE a deletion in code meant to stay — `card deleted after the
# read began` refused a real land — while a scratch file ASKS for its own.
SCRATCH_MARKER = re.compile(
    r"^\s*(?://|#|/\*|\*)[^\n]{0,40}?(?:"
    r"\b(?:delete|remove)\s+(?:this|the)\s+(?:file|probe)"
    r"|\b(?:delete|remove)\s+(?:after|once|when)\b"
    # SCRATCH/THROWAWAY/DISPOSABLE only. "temp" is ordinary production prose —
    # `crash-safe (temp file → fsync → atomic rename)` tripped an earlier cut of
    # this arm, and a guard that cries wolf on real code gets switched off.
    r"|\b(?:SCRATCH|THROWAWAY|DISPOSABLE)\b[^\n]{0,20}\b(?:PROBE|FILE|SCRIPT|TEST|HARNESS)\b"
    r"|MUTANT-\d"
    r")",
    re.MULTILINE | re.IGNORECASE,
)

SCRATCH_MARKER_SOURCES = frozenset({".claude/tools/land.py", ".claude/tools/land_test.py"})


def self_declared_scratch(lane: Path, paths: set[str]) -> set[str]:
    """Paths whose own comments say they are not meant to be kept.

    A reviewer's throwaway probe reached main through `git add -A` and turned
    the ingest suite red; a falsifier mutation reached it the same way and
    shipped a silent clamp against NO-SILENT-CAPS. Both announce themselves in
    a comment, so the commit is the place to read them.
    """
    found = set()
    for rel in paths:
        # The two files that DEFINE the marker quote every spelling it hunts,
        # so a content scan can never land an edit to either of them.
        if rel in SCRATCH_MARKER_SOURCES:
            continue
        target = lane / rel
        if not target.is_file():
            continue
        try:
            if SCRATCH_MARKER.search(target.read_text(errors="replace")):
                found.add(rel)
        except OSError:
            continue
    return found


def lock_reason(lane: Path) -> str | None:
    """The reason git's lock on `lane` carries ('' for a bare lock); None when it is not locked or
    not registered. A listing that fails is a refusal: it cannot say whose lane this is."""
    done = run(["git", "worktree", "list", "--porcelain"], REPO)
    if done.returncode != 0:
        raise Refusal(f"git worktree list failed (exit {done.returncode}): "
                      f"{(done.stderr or done.stdout).strip()}; cannot tell whose lane this is")
    real = os.path.realpath(lane)
    for block in done.stdout.split("\n\n"):
        fields = dict(line.partition(" ")[::2] for line in block.splitlines() if line)
        if fields.get("worktree") and os.path.realpath(fields["worktree"]) == real:
            return fields.get("locked")
    return None


def _ancestry() -> set[int]:
    """This process and every process above it."""
    pids, pid = set(), os.getpid()
    while pid > 1 and pid not in pids:
        pids.add(pid)
        parent = run(["ps", "-o", "ppid=", "-p", str(pid)], Path("/")).stdout.strip()
        if not parent.isdigit():
            break
        pid = int(parent)
    return pids


def owner_refusal(lane: Path) -> str | None:
    """Why `lane` is another live session's, or None.

    The lock's pid is the Claude session that minted the lane (`lanes.py new`), so the session
    landing its own lane finds that pid among its ancestors and proceeds. A lock with no pid is
    not this tooling's claim, and is left to `remove_worktree` as before.
    """
    reason = lock_reason(lane)
    m = worktrees._PID.search(reason or "")
    if not m:
        return None
    pid = int(m.group(1))
    if pid in _ancestry() or not _alive(pid):
        return None
    return (f"lane is locked by live pid {pid} ({reason}): its owner is still running; land it "
            "from that session, or once that process has ended")


def branch_paths(branch: str) -> set[str]:
    """Paths the branch changes since it left main: what its merge writes into main's tree. A
    branch that does not exist changes nothing; a diff that fails is a refusal."""
    if not commit_of(f"refs/heads/{branch}"):
        return set()
    done = run(["git", "diff", "--name-only", f"main...{branch}"], REPO)
    if done.returncode != 0:
        raise Refusal(f"git diff main...{branch} failed: {(done.stderr or done.stdout).strip()}")
    return {p for p in done.stdout.splitlines() if p.strip()}


def ahead_of_main(branch: str) -> int:
    """Commits on `branch` main lacks; 0 for a branch that does not exist."""
    if not commit_of(f"refs/heads/{branch}"):
        return 0
    done = run(["git", "rev-list", "--count", f"main..{branch}"], REPO)
    if done.returncode != 0 or not done.stdout.strip().isdigit():
        raise Refusal(f"git rev-list main..{branch} failed: {(done.stderr or done.stdout).strip()}")
    return int(done.stdout.strip())


def readiness(lane_name: str) -> tuple[list[str], set[str]]:
    """(problems, paths): paths are the lane's uncommitted ones, or, for a lane whose work is
    already committed (or a branch whose worktree is gone), the ones its branch changes."""
    lane = LANES / f"{PREFIX}{lane_name}"
    branch = f"{BRANCH_PREFIX}{lane_name}"
    problems: list[str] = []
    if not (lane / ".git").exists():
        if os.path.lexists(lane):
            return [f"{lane} is not a worktree git knows; look at it before landing"], set()
        if not ahead_of_main(branch):
            return [f"no worktree at {lane}, and no branch {branch} holding commits main "
                    "lacks"], set()
        paths = branch_paths(branch)
        overlap = changed_paths(REPO) & paths
        if overlap:
            problems.append("main holds uncommitted changes to paths this lane also touches, so "
                            "the merge would abort: " + ", ".join(sorted(overlap)[:4]))
        return problems, paths
    if owned := owner_refusal(lane):
        problems.append(owned)

    lane_paths = changed_paths(lane)
    if not lane_paths:
        if ahead_of_main(branch):
            lane_paths = branch_paths(branch)
        else:
            problems.append("lane has nothing to commit and no commit main lacks")

    fmt = run(["cargo", "fmt", "--all", "--", "--check"], lane)
    if fmt.returncode != 0:
        problems.append("lane is rustfmt-dirty; the commit hook will deny it")

    if scratch := self_declared_scratch(lane, lane_paths):
        problems.append(
            "lane holds files that declare themselves temporary; `git add -A` "
            "cannot tell them from work: " + ", ".join(sorted(scratch))
        )

    overlap = changed_paths(REPO) & lane_paths
    if overlap:
        problems.append(
            "main holds uncommitted changes to paths this lane also touches, so "
            "the merge would abort: " + ", ".join(sorted(overlap)[:4])
        )
    return problems, lane_paths


GENERATED = "graphify-out"
# The graphify hook's own ceiling is 600 s; most rebuilds end in seconds. Past this, land proceeds
# and says which pid may still write, rather than holding the landing for the whole ceiling.
SETTLE_S = float(os.environ.get("LAND_SETTLE_SECONDS", "300"))


def cwd_holders(lane: Path) -> list[int]:
    """Pids whose working directory is inside `lane`, per one `lsof -d cwd` listing.

    The graphify post-commit hook rebuilds detached with its cwd in the lane and writes by
    ABSOLUTE path, so after the lane is deleted it recreates `<lane>/graphify-out`. Waiting for
    these pids is the only point at which that can be prevented without killing someone's process.
    """
    out = run(["lsof", "-n", "-P", "-w", "-a", "-d", "cwd", "-Fpn"], Path("/"))
    real = os.path.realpath(lane)
    pids, pid = [], None
    for line in out.stdout.splitlines():
        if line.startswith("p"):
            pid = int(line[1:])
        elif line.startswith("n") and pid is not None and pid != os.getpid():
            path = line[1:]
            if path == real or path.startswith(real + os.sep):
                pids.append(pid)
    return sorted(set(pids))


def _alive(pid: int) -> bool:
    # `kill(pid, 0)` succeeds on a zombie, which can write nothing; `identity` reads it as gone.
    return lanetest.identity(pid) is not None


def _is_graphify(pid: int) -> bool:
    # Waited on, never killed: a name match may choose whom to WAIT for, never whom to stop.
    return "graphify" in run(["ps", "-o", "command=", "-p", str(pid)], Path("/")).stdout


def settle(lane: Path) -> list[int]:
    """Wait, bounded, for the graphify rebuilds working in the lane. Returns those still running.

    Any other process working in the lane is reported and not waited for: land runs on finished
    work, and a shell parked in the lane would otherwise hold every landing for the whole bound.
    """
    holders = cwd_holders(lane) if lane.is_dir() else []
    others = [p for p in holders if not _is_graphify(p)]
    if others:
        print(f"NOTE pids {others} have their cwd in the lane; not waited for")
    holders = [p for p in holders if p not in others]
    if holders:
        print(f"waiting up to {SETTLE_S:g}s for pids {holders} working in the lane "
              "(graphify's post-commit rebuild writes into it)")
    deadline = time.monotonic() + SETTLE_S
    while holders and time.monotonic() < deadline:
        holders = [p for p in holders if _alive(p)]
        if holders:
            time.sleep(0.5)
    if holders:
        print(f"NOTE pids {holders} still run; they may recreate {lane / GENERATED} after it is "
              f"deleted: `land.py {lane.name[len(PREFIX):]} --reap` removes that later")
    return holders


def _only_generated(lane: Path) -> bool:
    return lane.is_dir() and sorted(p.name for p in lane.iterdir()) in ([], [GENERATED])


def _drop_generated_lane(lane: Path) -> bool:
    """Delete a deregistered lane that holds only regenerated output. True when it is gone.

    Deletes `graphify-out` by name and then `rmdir`s the lane, never `rmtree` on the lane itself:
    `rmdir` fails on anything written after the check, so work landing in that window survives.
    """
    shutil.rmtree(lane / GENERATED, ignore_errors=True)
    try:
        lane.rmdir()
    except OSError:
        pass  # the verdict is whether the lane is gone, asked below, never the call's success
    return not os.path.lexists(lane)


def remove_worktree(lane: Path) -> int:
    """`git worktree remove`, finishing a lane git already deregistered.

    `worktree remove --force` DEREGISTERS the lane before deleting its files, so a writer racing
    the delete leaves "Directory not empty" with the lane already gone from git — and a retry then
    reads "is not a working tree". Both mean the same state: finish it by hand when the folder
    holds nothing but regenerated output, refuse when it holds anything else.
    """
    step = "reap worktree"
    # Asked again here, at the unlock: an owner can have taken the lane since the caller checked.
    if owned := owner_refusal(lane):
        print(f"FAILED at {step}: {owned}", file=sys.stderr)
        return 1
    # `lanes.py new` locks every lane so `recover` can read its owner, and a single --force does
    # not remove a locked worktree. An unlock that fails (lane not locked, already deregistered)
    # changes nothing; the remove below is what decides.
    run(["git", "worktree", "unlock", str(lane)], REPO)
    cmd = ["git", "worktree", "remove", "--force", str(lane)]
    done = run(cmd, REPO)
    if done.returncode == 0:
        print(f"ok {step}")
        return 0
    err = done.stderr.strip() or done.stdout.strip()
    if "not empty" in err:
        shutil.rmtree(lane / GENERATED, ignore_errors=True)
        done = run(cmd, REPO)
        if done.returncode == 0:
            print(f"ok {step} (after regenerated output)")
            return 0
        err = done.stderr.strip() or done.stdout.strip()
    if "is not a working tree" in err:
        if os.path.lexists(lane) and not (_only_generated(lane) and _drop_generated_lane(lane)):
            held = sorted(p.name for p in lane.iterdir()) if lane.is_dir() else ["<not a dir>"]
            print(f"FAILED at {step}: deregistered but still holds {held}", file=sys.stderr)
            return 1
        print(f"ok {step} (already deregistered)")
        return 0
    print(f"FAILED at {step}: {err}", file=sys.stderr)
    return 1


def delete_branch(branch: str, tip: str | None) -> int:
    """`branch -d`, or for another repository's lane a compare-and-delete at `tip`, the commit the
    merge check passed: `branch -d` asks HEAD, which there is a `main` lagging the remote."""
    if tip is None:
        done = run(["git", "branch", "-d", branch], REPO)
    elif not run(["git", "rev-parse", "--verify", "--quiet", f"refs/heads/{branch}"], REPO).stdout:
        done = subprocess.CompletedProcess([], 1, "", "not found")
    else:
        done = run(["git", "update-ref", "-d", f"refs/heads/{branch}", tip], REPO)
    if done.returncode == 0:
        print("ok reap branch")
    elif "not found" in (done.stderr + done.stdout):
        print("ok reap branch (already gone)")
    else:
        print(f"FAILED at reap branch: {(done.stderr or done.stdout).strip()}", file=sys.stderr)
        return 1
    return 0


def reap(lane: Path, branch: str, prefix: str | None = None, tip: str | None = None) -> int:
    """`prefix` is set for another repository's lane: its build-dir prefix. `tip` is set wherever
    `branch -d` cannot decide: the branch goes only while it still points at the tip that was
    checked (another repository's merge, or the archive tag of a discard)."""
    running = settle(lane)
    generated = lane / GENERATED
    if generated.is_dir():
        shutil.rmtree(generated, ignore_errors=True)
        print("ok clear generated output")

    if rc := remove_worktree(lane):
        return rc
    if rc := delete_branch(branch, tip):
        return rc

    # A writer that outlived the settle bound can recreate the folder after the remove.
    deadline = time.monotonic() + (SETTLE_S if running else 0)
    while True:
        if _only_generated(lane):
            _drop_generated_lane(lane)
        running = [p for p in running if _alive(p)]
        if not running or time.monotonic() >= deadline:
            break
        time.sleep(0.5)
    if os.path.lexists(lane) and not (_only_generated(lane) and _drop_generated_lane(lane)):
        held = sorted(p.name for p in lane.iterdir()) if lane.is_dir() else ["<not a dir>"]
        print(f"FAILED at reap worktree: {lane} came back holding {held}", file=sys.stderr)
        return 1
    run(["git", "worktree", "prune"], REPO)
    job = lane.name[len(PREFIX):]
    if rc := forget_disposition(job):
        return rc
    root = scratch_root()
    if root is None:
        return 1
    if prefix:
        # lanes.py mints no test runtime for another repository's lane; one of this name is a
        # Hylla lane's.
        return clean_build_dirs(job, root, prefix)
    return clean_build_dirs(job, root) or release_test_runtime(job, root)


ARCHIVE_PREFIX = "archive/"


def commit_of(ref: str) -> str | None:
    """The commit `ref` names, peeled through an annotated tag; None when it names none."""
    done = run(["git", "rev-parse", "--verify", "--quiet", f"{ref}^{{commit}}"], REPO)
    if done.returncode != 0:
        return None
    return done.stdout.strip() or None


def discard(job: str, lane: Path, branch: str) -> int:
    """Reap an unmerged lane once its archive tag holds exactly the branch tip.

    The tag is the only ref left holding those commits once the branch goes, so a tag at any other
    commit would leave some of them to git's gc. The delete is a compare-and-delete at the tip
    checked here: a commit landing after the check fails it instead of going unarchived.
    """
    tag = f"{ARCHIVE_PREFIX}{job}"
    refusals = []
    # A checkout must prove itself clean; a folder git already deregistered is left to
    # `remove_worktree`, which deletes it only when it holds nothing but regenerated output.
    if os.path.lexists(lane / ".git") and (dirty := changed_paths(lane)):
        refusals.append("lane holds uncommitted changes, which no tag keeps; commit them and "
                        "re-tag, or remove them: " + ", ".join(sorted(dirty)))
    if owned := owner_refusal(lane):
        refusals.append(owned)
    tip = commit_of(f"refs/heads/{branch}")
    archived = commit_of(f"refs/tags/{tag}")
    if tip is None:
        refusals.append(f"no branch {branch}: nothing to discard (a lane folder left without its "
                        "branch is --reap's)")
    elif archived is None:
        refusals.append(f"no tag {tag}: tag the tip first (`git tag {tag} {branch}`) so the work "
                        "stays recoverable")
    elif archived != tip:
        refusals.append(f"tag {tag} is at {archived[:12]}, not at {branch}'s tip {tip[:12]}: "
                        "re-tag the tip, or some of the lane's commits would be unreachable")
    if refusals:
        for r in refusals:
            print(f"REFUSE: {r}", file=sys.stderr)
        return 1
    if rc := reap(lane, branch, tip=tip):
        return rc
    print(f"discarded {branch} (unmerged, tip {tip[:12]}); tag {tag} keeps it: recover with "
          f"`git branch {branch} {tag}`")
    return 0


def scratch_root() -> Path | None:
    found = run([sys.executable, "-B", str(Path(__file__).with_name("reap.py")), "root"], REPO)
    if found.returncode != 0:
        print(f"FAILED: no declared scratch root: {found.stderr.strip()}", file=sys.stderr)
        return None
    return Path(found.stdout.strip())


def release_test_runtime(job: str, root: Path) -> int:
    """Stop what `lanes.py app|sim` launched for the lane, then delete its test data dir."""
    if not lanetest.valid_job(job):
        # lanes.py never mints a test runtime for such a name, so there is nothing of it to stop.
        return 0
    try:
        report = lanetest.release(job, str(root))
    except (reaptool.ReapError, lanetest.LaneTestError, OSError) as e:
        print(f"FAILED at release test runtime: {e}", file=sys.stderr)
        return 1
    text = lanetest.format_release(report)
    if text:
        print(text)
    return 1 if report["failed"] else 0


def manifest_checkout(repo: Path) -> Path | None:
    """The first checkout of `repo` holding a Cargo.toml: `cargo clean` needs a manifest to run
    from, and another repository's lane is gone by now while its bare root holds none."""
    done = run(["git", "worktree", "list", "--porcelain"], repo)
    for line in done.stdout.splitlines() if done.returncode == 0 else []:
        path = Path(line.partition(" ")[2])
        if line.startswith("worktree ") and (path / "Cargo.toml").is_file():
            return path
    return None


def clean_build_dirs(job: str, root: Path | None = None, prefix: str | None = None) -> int:
    """`cargo clean` every build dir this lane owned, as `reaptool.lane_build_dirs` names them.

    Which names are this lane's, and which another live lane or the Dev app owns,
    is decided there for `reap_lane` too. `reaptool.cargo_clean` refuses a held
    build lock and a dir cargo did not make. A kept dir is reported, not a
    failure; an ownership listing that cannot be trusted is a failure. `prefix`
    names another repository's build dir (`reaptool.lane_prefix`).
    """
    if root is None:
        found = run([sys.executable, "-B", str(Path(__file__).with_name("reap.py")), "root"], REPO)
        if found.returncode != 0:
            print(f"FAILED at clean build dirs: no declared scratch root: {found.stderr.strip()}", file=sys.stderr)
            return 1
        root = Path(found.stdout.strip())
    try:
        dirs, undecidable = reaptool.lane_build_dirs(job, REPO, prefix, str(root))
    except reaptool.ReapError as e:
        print(f"FAILED at clean build dirs: {e}; cleaned nothing", file=sys.stderr)
        return 1
    if undecidable:
        print(f"FAILED at clean build dirs: {undecidable}; cleaned nothing", file=sys.stderr)
        return 1
    cwd = REPO if prefix is None else manifest_checkout(REPO)
    if cwd is None:
        print(f"FAILED at clean build dirs: no checkout of {REPO} holds a Cargo.toml to run "
              "`cargo clean` from; cleaned nothing", file=sys.stderr)
        return 1
    for name, why in dirs:
        target = root / name
        if not target.is_dir():
            continue
        if why:
            print(f"kept {name}: {why}")
            continue
        status, detail = reaptool.cargo_clean(str(target), cwd)
        if status == "failed":
            print(f"FAILED at clean {target.name}: {detail}", file=sys.stderr)
            return 1
        print(f"ok clean {target.name} ({detail})" if status == "cleaned"
              else f"kept {target.name}: {detail}")
    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("lane")
    ap.add_argument("-m", "--message")
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--reap", action="store_true", help="delete an already-merged lane")
    ap.add_argument("--discard", action="store_true",
                    help=f"delete an UNMERGED lane whose tip tag {ARCHIVE_PREFIX}<lane> holds")
    ap.add_argument("--repo", help="another repository whose lane this is (`lanes.py --repo`); "
                                   "only --reap is offered for it")
    ap.add_argument("--base", help="the branch --reap requires the lane merged into: main here, "
                                   "origin/main for another repository")
    args = ap.parse_args()
    if args.discard and (args.reap or args.check or args.message):
        print("REFUSE: --discard takes no --reap, --check or -m: it lands nothing", file=sys.stderr)
        return 2

    global REPO, LANES
    prefix = None
    if args.repo:
        try:
            if not reaptool.is_home(args.repo):
                prefix = reaptool.lane_prefix(args.repo)
        except reaptool.ReapError as e:
            print(f"REFUSE: --repo {args.repo}: {e}", file=sys.stderr)
            return 1
    if prefix:
        if not args.reap:
            print("REFUSE: another repository's lane is merged by its own pull request; only "
                  "--reap is offered for it", file=sys.stderr)
            return 1
        REPO = Path(os.path.realpath(args.repo))
        LANES = Path(worktrees.lanes_root(str(REPO)))
    base = args.base or ("origin/main" if prefix else "main")

    lane_dir = LANES / f"{PREFIX}{args.lane}"
    branch_name = f"{BRANCH_PREFIX}{args.lane}"

    try:
        return _main(args, lane_dir, branch_name, base, prefix)
    except Refusal as e:
        print(f"REFUSE: {e}", file=sys.stderr)
        return 1


def _main(args, lane_dir: Path, branch_name: str, base: str = "main",
          prefix: str | None = None) -> int:
    if args.reap:
        refusals = []
        # A checkout (`.git` present) must prove itself clean. A folder git already deregistered
        # has no status to ask; `remove_worktree` deletes it only when it holds nothing but
        # regenerated output.
        if os.path.lexists(lane_dir / ".git") and changed_paths(lane_dir):
            refusals.append("lane holds uncommitted work; land it instead of reaping it")
        if owned := owner_refusal(lane_dir):
            refusals.append(owned)
        # The tip is read BEFORE the merge check, so a commit landing in between makes the
        # compare-and-delete fail instead of deleting a commit nobody checked.
        tip = run(["git", "rev-parse", "--verify", "--quiet", f"refs/heads/{branch_name}"],
                  REPO).stdout.strip() or None
        exists = run(["git", "branch", "--list", branch_name], REPO).stdout.strip()
        merged = run(["git", "branch", "--merged", base, "--list", branch_name], REPO)
        # A branch that is GONE was already reaped; what is left is the
        # directory a half-failed remove stranded, which is exactly this case.
        if merged.returncode != 0:
            refusals.append(f"cannot tell whether {branch_name} is merged into {base}: "
                            f"{(merged.stderr or merged.stdout).strip()}")
        elif exists and branch_name not in merged.stdout:
            refusals.append(f"{branch_name} is not merged into {base}")
        if refusals:
            for r in refusals:
                print(f"REFUSE: {r}", file=sys.stderr)
            return 1
        # Here `branch -d` re-checks the merge against HEAD; another repository's lags its remote.
        return reap(lane_dir, branch_name, prefix, tip if prefix else None)

    if args.discard:
        return discard(args.lane, lane_dir, branch_name)

    problems, _ = readiness(args.lane)
    if args.check:
        print("\n".join(f"REFUSE: {p}" for p in problems) or "READY")
        return 1 if problems else 0

    if not args.message:
        print("REFUSE: -m is required unless --check", file=sys.stderr)
        return 2
    if bad := subject_problem(args.message):
        problems.append(bad)
    if problems:
        for p in problems:
            print(f"REFUSE: {p}", file=sys.stderr)
        return 1

    lane = LANES / f"{PREFIX}{args.lane}"
    branch = f"{BRANCH_PREFIX}{args.lane}"
    steps = []
    if (lane / ".git").exists() and changed_paths(lane):
        steps += [("stage", ["git", "add", "-A"], lane),
                  ("commit", ["git", "commit", "-q", "-m", args.message], lane)]
    else:
        print(f"ok nothing to commit: {branch} already holds the work")
    steps.append(("merge", ["git", "merge", "--no-ff", branch, "-m", f"merge: {args.message}"],
                  REPO))
    for step, cmd, cwd in steps:
        done = run(cmd, cwd, NO_GRAPH_REBUILD)
        if done.returncode != 0:
            print(f"FAILED at {step}: {done.stderr.strip() or done.stdout.strip()}", file=sys.stderr)
            return 1
        print(f"ok {step}")

    if rc := reap(lane, branch):
        return rc
    print(run(["git", "log", "--oneline", "-1"], REPO).stdout.strip())
    return rebuild_main_graph()


def forget_disposition(job: str) -> int:
    """Drop `lane.<job>.*` from the common git config once the lane is gone."""
    try:
        worktrees.forget(str(REPO), job)
    except worktrees.WorktreeError as e:
        print(f"FAILED at forget the lane's disposition: {e}", file=sys.stderr)
        return 1
    return 0


def rebuild_main_graph() -> int:
    """Rebuild main's graph now that the lane is in it, and wait for the result.

    The merge ran with GRAPHIFY_SKIP_HOOK=1, so post-merge's graph block started nothing, and this
    is the one rebuild. Waited for rather than detached because the next dispatch reads this graph,
    and only a waited-for rebuild can fail the landing; a detached one fails into a log.
    """
    try:
        nodes, secs = lanegraph.rebuild(REPO)
    except lanegraph.GraphError as e:
        print(f"FAILED at rebuild main's graph (merge and reap are done): {e}", file=sys.stderr)
        return 1
    print(f"ok rebuild main's graph ({nodes} nodes, {secs:.0f}s)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
