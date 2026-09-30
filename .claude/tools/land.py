"""Land a finished lane: commit it, merge it, reap it.

His standing rule is one sequence per finished unit — checks, merge, delete the
branch AND its worktree, push — run the moment the unit is done rather than
batched. Doing that by hand eight times in a day produced a real failure: main
still held uncommitted copies of the files being landed, so the merge aborted
with "would be overwritten". This refuses that case up front instead.

    python3 -B land.py <lane> -m "type(scope): subject"
    python3 -B land.py <lane> --check      # report readiness, change nothing
    python3 -B land.py <lane> --reap       # already-merged lane: delete it only

REFUSES rather than guesses:
  · a lane with nothing to commit
  · a lane whose formatting is dirty — the commit hook denies it anyway, and
    failing here names the cause instead of leaving it to the hook
  · main holding uncommitted changes to any path the lane also touches, which
    is the merge-abort case
  · a commit subject that is not a conventional one-liner under 72 chars
  · on either path, a lane whose lock names a LIVE pid that is not this process
    or one of its ancestors: that lane is another session's work in progress.
    A lock naming a dead pid is stale and is lifted; the owner landing its own
    lane is the owner acting

Never passes --no-verify: the hooks are the point. The landing commit alone sets
GRAPHIFY_SKIP_HOOK=1: that hook rebuilds a graph of a lane about to be deleted,
detached and by absolute path, so it recreated the deleted lane's folder.

A LANDING ENDS BY REBUILDING MAIN'S GRAPH (`lanegraph.rebuild`), waited for and bounded; a failed
rebuild exits 1 after the merge and reap, naming the step.

REAPING a lane, on either path, removes everything the lane minted: its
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

REPO = Path("/Users/evanschultz/Developer/hylla/hylla/main")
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
SCRATCH_MARKER = re.compile(
    r"^\s*(?://|#|/\*|\*)[^\n]{0,40}?(?:"
    r"delet\w+\s+(?:this|the)\s+(?:file|probe)"
    r"|delet\w+\s+(?:after|once|when)\b"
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


def readiness(lane_name: str) -> tuple[list[str], set[str]]:
    lane = LANES / f"{PREFIX}{lane_name}"
    problems: list[str] = []
    if not (lane / ".git").exists():
        return [f"no worktree at {lane}"], set()
    if owned := owner_refusal(lane):
        problems.append(owned)

    lane_paths = changed_paths(lane)
    if not lane_paths:
        problems.append("lane has nothing to commit")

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


def reap(lane: Path, branch: str) -> int:
    running = settle(lane)
    generated = lane / GENERATED
    if generated.is_dir():
        shutil.rmtree(generated, ignore_errors=True)
        print("ok clear generated output")

    if rc := remove_worktree(lane):
        return rc
    done = run(["git", "branch", "-d", branch], REPO)
    if done.returncode == 0:
        print("ok reap branch")
    elif "not found" in (done.stderr + done.stdout):
        print("ok reap branch (already gone)")
    else:
        print(f"FAILED at reap branch: {(done.stderr or done.stdout).strip()}", file=sys.stderr)
        return 1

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
    root = scratch_root()
    if root is None:
        return 1
    return clean_build_dirs(job, root) or release_test_runtime(job, root)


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


def clean_build_dirs(job: str, root: Path | None = None) -> int:
    """`cargo clean` every build dir this lane owned, as `reaptool.lane_build_dirs` names them.

    Which names are this lane's, and which another live lane or the Dev app owns,
    is decided there for `reap_lane` too. `reaptool.cargo_clean` refuses a held
    build lock and a dir cargo did not make. A kept dir is reported, not a
    failure; an ownership listing that cannot be trusted is a failure.
    """
    if root is None:
        found = run([sys.executable, "-B", str(Path(__file__).with_name("reap.py")), "root"], REPO)
        if found.returncode != 0:
            print(f"FAILED at clean build dirs: no declared scratch root: {found.stderr.strip()}", file=sys.stderr)
            return 1
        root = Path(found.stdout.strip())
    dirs, undecidable = reaptool.lane_build_dirs(job, REPO)
    if undecidable:
        print(f"FAILED at clean build dirs: {undecidable}; cleaned nothing", file=sys.stderr)
        return 1
    for name, why in dirs:
        target = root / name
        if not target.is_dir():
            continue
        if why:
            print(f"kept {name}: {why}")
            continue
        status, detail = reaptool.cargo_clean(str(target), REPO)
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
    args = ap.parse_args()

    lane_dir = LANES / f"{PREFIX}{args.lane}"
    branch_name = f"{BRANCH_PREFIX}{args.lane}"

    try:
        return _main(args, lane_dir, branch_name)
    except Refusal as e:
        print(f"REFUSE: {e}", file=sys.stderr)
        return 1


def _main(args, lane_dir: Path, branch_name: str) -> int:
    if args.reap:
        refusals = []
        # A checkout (`.git` present) must prove itself clean. A folder git already deregistered
        # has no status to ask; `remove_worktree` deletes it only when it holds nothing but
        # regenerated output.
        if os.path.lexists(lane_dir / ".git") and changed_paths(lane_dir):
            refusals.append("lane holds uncommitted work; land it instead of reaping it")
        if owned := owner_refusal(lane_dir):
            refusals.append(owned)
        exists = run(["git", "branch", "--list", branch_name], REPO).stdout.strip()
        merged = run(["git", "branch", "--merged", "main", "--list", branch_name], REPO)
        # A branch that is GONE was already reaped; what is left is the
        # directory a half-failed remove stranded, which is exactly this case.
        if exists and branch_name not in merged.stdout:
            refusals.append(f"{branch_name} is not merged into main")
        if refusals:
            for r in refusals:
                print(f"REFUSE: {r}", file=sys.stderr)
            return 1
        return reap(lane_dir, branch_name)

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
    for step, cmd, cwd, env in (
        ("stage", ["git", "add", "-A"], lane, None),
        ("commit", ["git", "commit", "-q", "-m", args.message], lane, NO_GRAPH_REBUILD),
        ("merge", ["git", "merge", "--no-ff", branch, "-m", f"merge: {args.message}"], REPO, None),
    ):
        done = run(cmd, cwd, env)
        if done.returncode != 0:
            print(f"FAILED at {step}: {done.stderr.strip() or done.stdout.strip()}", file=sys.stderr)
            return 1
        print(f"ok {step}")

    if rc := reap(lane, branch):
        return rc
    print(run(["git", "log", "--oneline", "-1"], REPO).stdout.strip())
    return rebuild_main_graph()


def rebuild_main_graph() -> int:
    """Rebuild main's graph now that the lane is in it, and wait for the result.

    Nothing else does: `merge --no-ff` fires post-merge, which is not installed, and post-commit
    exits while MERGE_HEAD exists. Waited for rather than detached because the next dispatch reads
    this graph, and only a waited-for rebuild can fail the landing; a detached one fails into a log.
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
