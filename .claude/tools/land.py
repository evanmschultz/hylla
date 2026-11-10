"""Land a clean, committed lane: merge it, reap it.

Landing carries reviewed commits, never loose work. Commit intended changes before
landing so staged, unstaged and untracked bytes cannot enter main by accident.
Main must also have no loose changes to paths the merge writes.

    python3 -B land.py <lane> -m "type(scope): subject"
    python3 -B land.py <lane> --check      # report readiness, change nothing
    python3 -B land.py <lane> --reap       # already-merged lane: delete it only
    python3 -B land.py <lane> --discard    # UNMERGED lane whose tip tag archive/<lane> holds
    python3 -B land.py --repo <bage> <lane> --reap [--base origin/main]
                                           # another repository's lane (`lanes.py --repo`)
    python3 -B land.py pr [--timeout S]    # local main to the remote through ONE pull request

MAIN REACHES THE REMOTE ONLY THROUGH A PULL REQUEST (DL-675). Landing a lane merges it into LOCAL
main and pushes nothing; `land.py pr` then carries every landing since the last one as one batch.
It refuses unless the §2.1 gate recorded GATE_RESULT: PASS on local main's exact head (the stamp
in `<git common dir>/hylla-gate-stamps/`, DL-675 item 4); this tool does not run the gate. It pushes
branch `land/<sha12>` at that head with --no-verify (DL-436 item 2), opens a pull request into main,
and waits, bounded by --timeout, until GitHub's required checks pass on that SHA. Until release,
it also requires the distinct `ci-job changed` completion receipt for the current origin/main base. It merges with `gh pr merge --merge --match-head-commit <sha>`
(never --auto, never --admin), confirms the request is MERGED with no auto-merge left on and that
the remote's main holds the head, then fast-forwards local main and deletes the batch branch. Any
step that fails stops the run naming its command; none falls back to pushing main. A re-run reuses
the batch branch and its open pull request. A lane named `pr` cannot be landed by name.

ANOTHER REPOSITORY'S LANE (an owned package such as bage) is merged by its own pull request, so
only --reap is offered. It must be merged into --base, default `origin/main`: the branch it was cut
from, which a package repository's local `main` lags. Its branch goes by compare-and-delete at the
tip that was checked, since `branch -d` asks the lagging `main`. Its one build dir is
`<name>-gate-lane-<lane>` (`reap.lane_prefix`), cleaned from that repository's own checkout; a
same-named Hylla lane's build dirs and test runtime are not its to touch.

ONLY COMMITTED WORK LANDS: `-m` supplies the merge subject, not permission to stage or commit.
A clean lane whose branch holds commits main lacks merges, reaps and rebuilds main's graph.
So does a `work/<lane>` branch whose worktree is already gone.

EVERY PATH THAT REMOVES A LANE DROPS ITS DISPOSITION (`lane.<lane>.*` in the common git config,
`worktrees.record_mint`), so a later lane of the same name starts with none: this one, and
`worktrees.remove`, `recover --remove`, `stale --delete` and `reap.py sweep` through
`worktrees.forget_settled`, which keeps a disposition only while its lane is registered or its
branch holds unmerged work. The sweep is the backstop for a lane removed by hand.

REFUSES rather than guesses:
  · a lane with nothing to commit and no commit main lacks
  · a lane holding staged, unstaged or untracked work, naming every path
  · a lane whose committed Rust does not pass rustfmt
  · main holding uncommitted changes to any path the lane also touches, which
    is the merge-abort case
  · a commit subject that is not a conventional one-liner under 72 chars
  · on either path, a lane whose lock names a LIVE pid that is not this process
    or one of its ancestors: that lane is another session's work in progress.
    A lock naming a dead pid is stale and is lifted; the owner landing its own
    lane is the owner acting

A landing never stages or commits lane files. Its merge sets GRAPHIFY_SKIP_HOOK=1 because
main's graph is rebuilt in the foreground, not by a competing post-merge hook.
Only `pr`'s pushes pass --no-verify; the local gate and pull request checks guard publication.

A LANDING ENDS BY REBUILDING MAIN'S GRAPH (`lanegraph.rebuild`), waited for and bounded; a failed
rebuild exits 1 after the merge and reap, naming the step.

DISCARDING a superseded lane is a reap without the merged check, and the tag replaces it: the
branch goes only when tag `archive/<lane>` points at exactly its tip, so every discarded commit stays
reachable and the branch comes back with `git branch work/<lane> archive/<lane>`. It refuses
uncommitted changes, which no tag keeps, and a live owner, as --reap does. Hylla's own lanes only.

REAPING a lane, on every path, removes everything the lane minted: its
worktree and branch, its six build dirs (`cargo clean`), and its test runtime
(`lanetest.release`: recorded processes stopped by exact pid + identity, its
`cas-sim-<job>-*` simulators, its data dir). Every process that can write into
the lane (a file open for writing there, or a graphify run in or naming it) is
waited for first, bounded by LAND_SETTLE_SECONDS; one still running then fails
the reap BEFORE git deregisters anything. A lane folder git already deregistered
is removed only when every file in it matches the merged branch; otherwise the
reap refuses and names the files that differ.
"""

import argparse
import fcntl
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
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
import laneclaim  # noqa: E402

# The main checkout as git records it, so a lane's copy of this tool lands through main.
REPO = Path(worktrees.primary_checkout(Path(__file__).resolve().parents[2]))
LANES = Path(worktrees.lanes_root(str(REPO)))
SUBJECT_MAX = 72
TYPES = ("feat", "fix", "refactor", "chore", "docs", "test", "ci", "style", "perf")


def run(args: list[str], cwd: Path, env: dict | None = None) -> subprocess.CompletedProcess:
    return subprocess.run(args, cwd=cwd, capture_output=True, text=True, env=env)


# The foreground rebuild owns main's graph; hooks must not start a competing rebuild.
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


def landing_dirty_paths(cwd: Path) -> set[str]:
    """Keep exact names and both rename endpoints; status must not refresh the index."""
    try:
        done = subprocess.run(
            ["git", "status", "--porcelain=v1", "-z", "--untracked-files=all",
             "--ignore-submodules=none"], cwd=cwd, capture_output=True,
            env={**os.environ, "GIT_OPTIONAL_LOCKS": "0"})
    except OSError as error:
        raise Refusal(f"git status in {cwd} could not run: {error}") from error
    if done.returncode:
        raise Refusal(f"git status in {cwd} failed (exit {done.returncode}): "
                      f"{os.fsdecode(done.stderr or done.stdout)}; cannot verify clean landing")
    if not done.stdout:
        return set()
    fields = done.stdout.split(b"\0")
    if fields.pop() != b"":
        raise Refusal(f"git status in {cwd} returned unterminated status")
    paths, index = set(), 0
    while index < len(fields):
        record = fields[index]
        index += 1
        if (len(record) < 4 or record[2:3] != b" " or
                any(code not in b" MADRCUT?!" for code in record[:2])):
            raise Refusal(f"git status in {cwd} returned malformed status: {record!r}")
        paths.add(os.fsdecode(record[3:]))
        if b"R" in record[:2] or b"C" in record[:2]:
            if index == len(fields) or not fields[index]:
                raise Refusal(f"git status in {cwd} omitted a rename/copy source")
            paths.add(os.fsdecode(fields[index]))
            index += 1
    return paths


def require_clean_landing(lane: Path) -> None:
    if dirty := landing_dirty_paths(lane):
        raise Refusal("lane holds uncommitted changes; commit intended work before landing: "
                      + ", ".join(sorted(dirty)))


# Index writers normally finish quickly; a stale lock must not hold landing indefinitely.
INDEX_LOCK_WAIT_S = 30.0
# Polling avoids process-owner guesses and leaves short index writes room to finish.
INDEX_LOCK_POLL_S = 0.1


def wait_before_local_merge(cwd: Path, source: str) -> None:
    """Wait only for an existing lock, without running or repairing a failed merge."""
    def read_git(*args: str) -> str:
        try:
            done = run(["git", "rev-parse", *args], cwd, NO_GRAPH_REBUILD)
        except OSError as error:
            raise Refusal(f"cannot check merge state in {cwd}: {error}") from error
        if done.returncode or not done.stdout.strip():
            raise Refusal(f"cannot check merge state in {cwd}: "
                          f"{(done.stderr or done.stdout).strip()}")
        return done.stdout.strip()

    def git_path(name: str) -> Path:
        path = Path(read_git("--path-format=absolute", "--git-path", name))
        return path if path.is_absolute() else cwd / path

    # Resolve the index itself: GIT_INDEX_FILE relocates it, not the literal index.lock path.
    lock = Path(str(git_path("index")) + ".lock")
    if not os.path.lexists(lock):
        return
    started = time.monotonic()
    attempts = 0

    def diagnostic() -> str:
        return (f"index lock {lock}; elapsed {time.monotonic() - started:.3f}s; "
                f"attempts {attempts}")

    state_paths = tuple(git_path(name) for name in (
        "MERGE_HEAD", "CHERRY_PICK_HEAD", "REVERT_HEAD", "rebase-merge", "rebase-apply",
        "sequencer"))

    def snapshot() -> tuple:
        return (read_git("--verify", "HEAD^{commit}"),
                read_git("--verify", f"{source}^{{commit}}"),
                landing_dirty_paths(cwd),
                tuple(os.path.lexists(path) for path in state_paths))

    before = snapshot()
    if any(before[3]):
        raise Refusal(f"operation in progress before merge; {diagnostic()}")
    print(f"waiting before merge: {diagnostic()}", flush=True)
    while os.path.lexists(lock):
        left = INDEX_LOCK_WAIT_S - (time.monotonic() - started)
        if left <= 0:
            raise Refusal(f"timed out before merge; {diagnostic()}")
        attempts += 1
        time.sleep(min(INDEX_LOCK_POLL_S, left))
    after = snapshot()
    changed = [name for name, old, new in zip(
        ("HEAD", "source OID", "cleanliness", "in-progress state"), before, after) if old != new]
    if changed:
        raise Refusal(f"merge state drift during wait ({', '.join(changed)}); {diagnostic()}")
    print(f"ok wait before merge: {diagnostic()}", flush=True)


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


def _worktree_entry(lane: Path) -> dict | None:
    """Git's porcelain record for `lane`, or None when git does not list it. A listing that fails
    is a refusal: it cannot say whose lane this is, or whether git still knows it."""
    done = run(["git", "worktree", "list", "--porcelain"], REPO)
    if done.returncode != 0:
        raise Refusal(f"git worktree list failed (exit {done.returncode}): "
                      f"{(done.stderr or done.stdout).strip()}; cannot tell whose lane this is")
    real = os.path.realpath(lane)
    for block in done.stdout.split("\n\n"):
        fields = dict(line.partition(" ")[::2] for line in block.splitlines() if line)
        if fields.get("worktree") and os.path.realpath(fields["worktree"]) == real:
            return fields
    return None


def registered(lane: Path) -> bool:
    return _worktree_entry(lane) is not None


def lock_reason(lane: Path) -> str | None:
    """The reason git's lock on `lane` carries ('' for a bare lock); None when it is not locked or
    not registered."""
    entry = _worktree_entry(lane)
    return entry.get("locked") if entry else None


def _ancestry() -> set[int]:
    """This process and every process above it."""
    pids, pid = set(), os.getpid()
    while pid > 1 and pid not in pids:
        pids.add(pid)
        parent = run([lanetest.PS, "-o", "ppid=", "-p", str(pid)], Path("/")).stdout.strip()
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


def _claim_identity(pid):
    ident = lanetest.identity(pid)
    executable = lanetest.executable(pid) if ident else None
    if not ident or not executable:
        raise Refusal(f"cannot verify handover process {pid}")
    return {"pid": pid, "start": ident[0], "executable": executable}


def _claim_ancestry(pid):
    result = []
    while pid > 1 and pid not in result:
        result.append(pid)
        parent = lanetest._ps("-o", "ppid=", "-p", str(pid))
        if parent.returncode or not parent.stdout.strip().isdigit():
            raise Refusal(f"cannot verify ancestry of {pid}")
        pid = int(parent.stdout.strip())
    return result


def _claim_snapshot(lane, claim, selected, root, state):
    import lanes

    job = claim["job"]
    worktrees._check_job(job)
    if lane != lane.resolve() or lane != LANES.resolve() / (PREFIX + job):
        raise Refusal("handover path is not the canonical job path")
    lanes.validate_queue_state(state, os.path.join(root, lanes.QUEUE_STATE))
    runs = []
    for kind in ("holders", "waiters", "simulators"):
        for row in state.get(kind, []):
            if row["job"] == job:
                runs.append(row)
    # Retained records are deliberately not pruned: unknown and stale bindings need review.
    testdir = Path(root) / (lanetest.TESTDIR_PREFIX + job)
    runs.extend(lanetest.records(str(testdir)))
    try:
        with (testdir / "agents.json").open() as source:
            agents = json.load(source)
        if not isinstance(agents, dict) or agents:
            raise Refusal("lane has retained or unknown agent run bindings")
    except FileNotFoundError:
        pass  # No runtime directory or holder file means no recorded agent binding.
    head = run(["git", "rev-parse", "--verify", "HEAD"], lane)
    if head.returncode:
        raise Refusal("cannot verify handover HEAD")
    target = _claim_identity(selected["pid"])
    if target != selected or target["pid"] not in _ancestry():
        raise Refusal("selected orchestrator is not the verified caller or its ancestor")
    return {"job": job, "path": str(lane), "lock_reason": lock_reason(lane),
            "head": head.stdout.strip(), "clean": not changed_paths(lane), "runs": runs,
            "owner": _claim_identity(claim["owner"]["pid"]), "target": target,
            "owner_ancestry": _claim_ancestry(claim["owner"]["pid"]),
            "target_ancestry": _claim_ancestry(target["pid"]),
            "selected_orchestrator": selected}


def emit_claim(lane: Path, job: str, selected_pid: int, *, until: float) -> str:
    """Emit a cooperative no-more-writes attestation, not proof of confinement."""
    import lanes

    try:
        worktrees._check_job(job)
        reason = lock_reason(lane)
        owner = worktrees._PID.search(reason or "")
        ancestry = _claim_ancestry(os.getpid())
        if not owner or int(owner.group(1)) not in ancestry:
            raise Refusal("claim emission requires the locked owner in caller ancestry")
        selected = _claim_identity(selected_pid)
        root = reaptool._root(None)
        try:
            with open(os.path.join(root, lanes.QUEUE_STATE)) as source:
                state = json.load(source)
        except FileNotFoundError:
            state = {"settings": dict(lanes.QUEUE_DEFAULTS), "holders": [], "waiters": []}
        snapshot = _claim_snapshot(
            lane, {"job": job, "owner": {"pid": int(owner.group(1))}},
            selected, root, state)
        snapshot["owner_ancestry"] = ancestry
        return laneclaim.emit(snapshot, now=time.time(), until=until)
    except (laneclaim.ClaimError, worktrees.WorktreeError, lanetest.LaneTestError,
            lanes.LaneError, reaptool.ReapError, OSError, ValueError, KeyError, TypeError) as exc:
        raise Refusal(f"claim emission refused: {exc}") from exc


def transfer_claim(lane: Path, payload: str, observed: dict, *, now=None):
    """Consume a cooperative no-writes attestation, not a sandbox guarantee.

    The selected identity comes from the orchestrator's observations, never a session label.
    The stable ownership and admission locks exclude cooperating ownership/run changes.
    """
    import lanes

    try:
        claim = laneclaim.parse(payload)
        selected = observed["selected_orchestrator"]
        root = reaptool._root(None)
        with worktrees._locked(str(REPO)):
            with open(os.path.join(root, lanes.QUEUE_LOCK), "a+") as queue_lock:
                fcntl.flock(queue_lock, fcntl.LOCK_EX)
                try:
                    with open(os.path.join(root, lanes.QUEUE_STATE)) as source:
                        state = json.load(source)
                except FileNotFoundError:
                    state = {"settings": dict(lanes.QUEUE_DEFAULTS), "holders": [], "waiters": []}
                fresh = _claim_snapshot(lane, claim, selected, root, state)
                laneclaim.validate(payload, fresh, now=time.time() if now is None else now)
                # Re-read immediately before publication; a changed premise leaves the old lock intact.
                again = _claim_snapshot(lane, claim, selected, root, state)
                laneclaim.validate(payload, again, now=time.time() if now is None else now)
                location = run(["git", "rev-parse", "--path-format=absolute", "--git-path", "locked"], lane)
                if location.returncode:
                    raise Refusal("cannot locate handover ownership lock")
                lock = Path(location.stdout.strip())
                if lock.read_text().rstrip("\n") != fresh["lock_reason"]:
                    raise Refusal("handover ownership lock changed")
                # Replace the reason atomically: no unlocked interval and no rollback unlock shortcut.
                temporary = None
                try:
                    with tempfile.NamedTemporaryFile(mode="w", dir=lock.parent,
                                                     prefix="handover-", delete=False) as output:
                        temporary = Path(output.name)
                        output.write(worktrees.lock_reason(claim["job"], selected["pid"]) + "\n")
                        output.flush()
                        os.fsync(output.fileno())
                    final = _claim_snapshot(lane, claim, selected, root, state)
                    laneclaim.validate(payload, final, now=time.time() if now is None else now)
                    if lock.read_text().rstrip("\n") != fresh["lock_reason"]:
                        raise Refusal("handover ownership lock changed before publication")
                    os.replace(temporary, lock)
                    temporary = None
                finally:
                    if temporary is not None:
                        primary = sys.exception()
                        try:
                            temporary.unlink()
                        except OSError as cleanup:
                            if primary is None:
                                raise
                            raise Refusal(f"{primary}; temporary cleanup failed: {cleanup}") from primary
    except (laneclaim.ClaimError, worktrees.WorktreeError, lanetest.LaneTestError,
            lanes.LaneError, reaptool.ReapError, OSError, ValueError, KeyError, TypeError) as exc:
        raise Refusal(f"handover refused: {exc}") from exc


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
    """(problems, paths) for committed work; loose lane files always refuse landing."""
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

    require_clean_landing(lane)
    lane_paths = branch_paths(branch)
    if not ahead_of_main(branch):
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


def _under(path: str, lane: Path) -> bool:
    return any(path == root or path.startswith(root + os.sep)
               for root in {str(lane), os.path.realpath(lane)})


# A whole-system listing; reap's own snapshot of every open file has the same bound.
LISTING_TIMEOUT_S = 600


def lane_processes(lane: Path) -> tuple[list[int], list[int]]:
    """(writers, parked): pids that can write into `lane`, and pids whose only tie to it is a
    working directory there. This process and its ancestors are neither.

    A writer holds a file under the lane open for writing, or is a graphify run whose cwd is in
    the lane or whose command line names it: graphify's post-commit rebuild runs detached, writes
    by ABSOLUTE path, and between two writes holds nothing open. One `lsof` listing of every open
    file, and one `ps` listing; a listing that cannot run, or is not lsof's
    (`lanetest.listing_failure`), is a refusal, never "no writers": read as none, a reap
    deregisters a lane something still writes into.
    """
    mine = _ancestry()
    files, why = lanetest.lsof_run([lanetest.LSOF, "-n", "-P", "-w", "-Fpfan"],
                                   timeout=LISTING_TIMEOUT_S)
    why = why or lanetest.listing_failure(files, "an")
    if why:
        raise Refusal(f"cannot list the processes working in {lane}: {lanetest.LSOF}: {why}")
    try:
        procs = run([lanetest.PS, "-axo", "pid=,command="], Path("/"))
    except OSError as e:
        raise Refusal(f"cannot list the processes working in {lane}: {e}") from e
    if procs.returncode != 0:
        raise Refusal(f"cannot list the processes working in {lane}: ps exit {procs.returncode}")
    writers, cwd = set(), set()
    pid, fd, mode = None, "", ""
    for line in lanetest.lsof_lines(files.stdout):
        tag, value = line[:1], line[1:]
        if tag == "p":
            pid, fd, mode = int(value), "", ""
        elif tag == "f":
            fd, mode = value, ""
        elif tag == "a":
            mode = value
        elif tag == "n" and pid is not None and _under(value, lane):
            if fd == "cwd":
                cwd.add(pid)
            elif mode in ("w", "u"):
                writers.add(pid)
    named = re.compile("|".join(re.escape(r) for r in {str(lane), os.path.realpath(lane)})
                       + r"(?=$|[/\s'\"])")
    for line in procs.stdout.splitlines():
        head, _, command = line.strip().partition(" ")
        if head.isdigit() and "graphify" in command:
            if int(head) in cwd or named.search(command):
                writers.add(int(head))
    writers -= mine
    return sorted(writers), sorted(cwd - writers - mine)


def _alive(pid: int) -> bool:
    # `kill(pid, 0)` succeeds on a zombie, which can write nothing; `identity` reads it as gone.
    return lanetest.identity(pid) is not None


def settle(lane: Path) -> list[int]:
    """Wait, bounded, for every process that can write into the lane. Returns those still running.

    The caller deregisters nothing while one runs: `worktree remove --force` deregisters before it
    deletes, so a writer racing it strands a folder git no longer knows. A process whose only tie
    is a working directory there (a parked shell) writes nothing and is reported, not waited for.
    """
    if not lane.is_dir():
        return []
    writers, parked = lane_processes(lane)
    if parked:
        print(f"NOTE pids {parked} have their cwd in the lane and write nothing; not waited for")
    if writers:
        print(f"waiting up to {SETTLE_S:g}s for pids {writers} writing into the lane")
    deadline = time.monotonic() + SETTLE_S
    while writers and time.monotonic() < deadline:
        time.sleep(0.5)
        writers = [p for p in writers if _alive(p)]
        if not writers:
            # A rebuild can start another writer as it ends; ask again before calling it quiet.
            writers = lane_processes(lane)[0]
    return writers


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


def leftover_differences(lane: Path, ref: str) -> list[str]:
    """Paths in a deregistered lane folder that `ref`'s tree does not hold as they stand: changed,
    retyped or untracked, each as `<status> <path>`. Empty means every file there is in `ref`.

    Read through a throwaway index and the repository's own git dir, because the folder's `.git`
    names an admin dir git already deleted. A file missing from the folder is no loss, since `ref`
    holds it; an ignored file is build output, as `git status` reads it for a registered lane.
    """
    common = run(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], REPO)
    if common.returncode != 0:
        raise Refusal(f"git rev-parse --git-common-dir failed: {common.stderr.strip()}")
    with tempfile.TemporaryDirectory(prefix="land-leftover-") as tmp:
        env = {**os.environ, "GIT_INDEX_FILE": os.path.join(tmp, "index")}
        git = ["git", f"--git-dir={common.stdout.strip()}", f"--work-tree={lane}"]
        steps = [git + ["read-tree", ref], git + ["update-index", "-q", "--refresh"],
                 git + ["diff-files", "--name-status", "--no-renames", "-z"],
                 git + ["ls-files", "--others", "--exclude-standard", "-z"]]
        out = []
        for cmd in steps:
            done = run(cmd, lane, env)
            # `update-index --refresh` exits 1 when a file differs; `diff-files` is what reports it.
            if done.returncode not in ((0, 1) if "update-index" in cmd else (0,)):
                raise Refusal(f"`{' '.join(cmd)}` failed (exit {done.returncode}): "
                              f"{(done.stderr or done.stdout).strip()}; cannot tell work from "
                              "trash")
            out.append(done.stdout)
    fields = out[2].split("\0")
    differ = [f"{s} {p}" for s, p in zip(fields[::2], fields[1::2]) if p and s != "D"]
    differ += [f"?? {p}" for p in out[3].split("\0") if p]
    return sorted(differ)


def _snapshot(lane: Path) -> tuple[list[Path], list[Path]]:
    """(entries, dirs) under `lane`: every file and symlink, and every real directory, deepest
    first. Only these are removed, so whatever lands after the snapshot survives."""
    entries, dirs = [], []
    for top, subdirs, names in os.walk(lane, topdown=False, followlinks=False):
        for d in subdirs:
            path = Path(top) / d
            (entries if path.is_symlink() else dirs).append(path)
        entries += [Path(top) / n for n in names]
    return entries, dirs + [lane]


def recover_deregistered(lane: Path, ref: str) -> int:
    """Remove a lane folder git already deregistered, once nothing in it differs from `ref`.

    The listing is taken BEFORE the compare and only what it named is removed, file by file, then
    each directory with `rmdir`: a file written after the listing keeps its directory, and the
    lane, on disk and the failure says so.
    """
    step = "reap deregistered lane"
    entries, dirs = _snapshot(lane)
    differ = leftover_differences(lane, ref)
    if differ:
        shown = ", ".join(differ[:20]) + (f", and {len(differ) - 20} more" if len(differ) > 20
                                          else "")
        print(f"FAILED at {step}: {lane} differs from {ref}, so it may hold work; look at it "
              f"before removing it: {shown}", file=sys.stderr)
        return 1
    for path in entries:
        try:
            path.unlink()
        except FileNotFoundError:
            pass
        except OSError as e:
            print(f"FAILED at {step}: cannot remove {path}: {e}", file=sys.stderr)
            return 1
    for path in dirs:
        try:
            path.rmdir()
        except OSError:
            pass  # the verdict is whether the lane is gone, asked below
    if os.path.lexists(lane):
        held = sorted(p.name for p in lane.iterdir()) if lane.is_dir() else ["<not a dir>"]
        print(f"FAILED at {step}: {lane} still holds {held}, written after it matched {ref}",
              file=sys.stderr)
        return 1
    print(f"ok {step} (every file matched {ref})")
    return 0


def remove_worktree(lane: Path, ref: str | None = None) -> int:
    """`git worktree remove`, finishing a lane git already deregistered.

    `worktree remove --force` DEREGISTERS the lane before deleting its files, so a writer racing
    the delete leaves "Directory not empty" with the lane already gone from git — and a retry then
    reads "is not a working tree". Both mean the same state: finish it by hand when the folder
    holds nothing but regenerated output, or when every file in it matches `ref` (the merged
    branch); refuse, naming the files, when anything differs.
    """
    step = "reap worktree"
    # Asked again here, at the unlock: an owner can have taken the lane since the caller checked.
    if owned := owner_refusal(lane):
        print(f"FAILED at {step}: {owned}", file=sys.stderr)
        return 1
    if os.path.lexists(lane):
        try:
            worktrees.preserve_browser_evidence(str(REPO), str(lane),
                                                lane.name[len(PREFIX):])
        except worktrees.WorktreeError as error:
            print(f"FAILED at {step}: {error}", file=sys.stderr)
            return 1
    # `lanes.py new` locks every lane so `recover` can read its owner, and a single --force does
    # not remove a locked worktree. An unlock that fails (lane not locked, already deregistered)
    # changes nothing; the remove below is what decides.
    reason = next((entry.get("locked", "") for entry in worktrees.list_lanes(str(REPO))
                   if entry["worktree"] == str(lane)), "")

    def relock():
        entry = next((entry for entry in worktrees.list_lanes(str(REPO))
                      if entry["worktree"] == str(lane)), None)
        if entry is not None and entry.get("locked") != reason:
            worktrees._git(str(REPO), "worktree", "lock", "--reason", reason, str(lane))

    cmd = ["git", "worktree", "remove", "--force", str(lane)]
    try:
        run(["git", "worktree", "unlock", str(lane)], REPO)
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
                if ref is not None and lane.is_dir():
                    return recover_deregistered(lane, ref)
                held = sorted(p.name for p in lane.iterdir()) if lane.is_dir() else ["<not a dir>"]
                print(f"FAILED at {step}: deregistered but still holds {held}", file=sys.stderr)
                return 1
            print(f"ok {step} (already deregistered)")
            return 0
        print(f"FAILED at {step}: {err}", file=sys.stderr)
        return 1
    finally:
        primary = sys.exception()
        try:
            relock()
        except BaseException as error:
            if primary is None:
                raise
            message = f"FAILED at {step}: cannot restore lock on {lane}: {error}"
            primary.add_note(message)
            print(message, file=sys.stderr)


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


def reap(lane: Path, branch: str, prefix: str | None = None, tip: str | None = None,
         base: str = "main") -> int:
    """`prefix` is set for another repository's lane: its build-dir prefix. `tip` is set wherever
    `branch -d` cannot decide: the branch goes only while it still points at the tip that was
    checked (another repository's merge, or the archive tag of a discard). A folder git already
    deregistered is compared with the branch (`base` once the branch is gone)."""
    if running := settle(lane):
        print(f"FAILED at reap worktree: pids {running} still write into {lane} after "
              f"{SETTLE_S:g}s; nothing was deregistered. Re-run `land.py "
              f"{lane.name[len(PREFIX):]} --reap` once they end", file=sys.stderr)
        return 1
    generated = lane / GENERATED
    if generated.is_dir():
        shutil.rmtree(generated, ignore_errors=True)
        print("ok clear generated output")

    ref = tip or (branch if commit_of(f"refs/heads/{branch}") else base)
    if rc := remove_worktree(lane, ref):
        return rc
    if rc := delete_branch(branch, tip):
        return rc

    if os.path.lexists(lane) and not (_only_generated(lane) and _drop_generated_lane(lane)):
        held = sorted(p.name for p in lane.iterdir()) if lane.is_dir() else ["<not a dir>"]
        print(f"FAILED at reap worktree: {lane} came back holding {held}", file=sys.stderr)
        return 1
    run(["git", "worktree", "prune"], REPO)
    job = lane.name[len(PREFIX):]
    if rc := forget_disposition(job):
        return rc
    if rc := reap_derived_data():
        return rc
    root = scratch_root()
    if root is None:
        return 1
    if prefix:
        # lanes.py mints no test runtime for another repository's lane; one of this name is a
        # Hylla lane's.
        return clean_build_dirs(job, root, prefix)
    return clean_build_dirs(job, root) or release_test_runtime(job, root)


# Run last, after every other step of a Hylla lane's land, reap or discard, once its branch is
# gone: the gate payloads and stamps no ref or worktree reaches any more go with it (`gate-run
# prune`, xtask/src/gate_run.rs). A suite on a toy repository, which has no xtask, swaps in a
# stand-in and runs it outside the queue.
GATE_PRUNE = ["cargo", "xtask", "gate-run", "prune"]
# It builds xtask, so it waits its turn in the heavy-run queue like every build, in main.
PRUNE_QUEUE = [sys.executable, "-B", str(Path(__file__).with_name("lanes.py")), "run", "--main",
               "gate-prune", "--"]
# Main's standing gate dir (`STANDING` in reap.py): the xtask the gate itself builds there.
GATE_PRUNE_TARGET = "hylla-gate"


def prune_gate_records() -> int:
    """Loud on failure, with the command to re-run by hand: nothing after it depends on it, and
    the land, reap or discard before it has already happened."""
    root = scratch_root()
    if root is None:
        print("FAILED at prune gate records: no scratch root; re-run by hand from the main "
              f"checkout: {' '.join(PRUNE_QUEUE + GATE_PRUNE)}", file=sys.stderr)
        return 1
    target = str(root / GATE_PRUNE_TARGET)
    path = f"{Path.home() / '.cargo' / 'bin'}{os.pathsep}{os.environ.get('PATH', '')}"
    env = {**os.environ, "CARGO_TARGET_DIR": target, "PATH": path}
    argv = PRUNE_QUEUE + GATE_PRUNE
    by_hand = (f"re-run by hand: cd {shlex.quote(str(REPO))} && CARGO_TARGET_DIR="
               f"{shlex.quote(target)} PATH=\"$HOME/.cargo/bin:$PATH\" "
               f"{' '.join(shlex.quote(a) for a in argv)}")
    try:
        done = run(argv, REPO, env)
    except OSError as e:
        print(f"FAILED at prune gate records: could not run: {e}; {by_hand}", file=sys.stderr)
        return 1
    if done.stdout.strip():
        print(done.stdout.strip())
    if done.returncode:
        print(f"FAILED at prune gate records: exited {done.returncode}: {done.stderr.strip()}; "
              f"{by_hand}", file=sys.stderr)
        return 1
    return 0


def reap_derived_data() -> int:
    """Xcode's DerivedData of every lane that is gone, this one included: a lane's iOS build leaves
    one there, outside every build dir this reap cleans."""
    try:
        report = reaptool.reap_derived_data(str(LANES))
    except (reaptool.ReapError, OSError) as e:
        print(f"FAILED at reap DerivedData: {e}", file=sys.stderr)
        return 1
    for path, why in report["deleted"]:
        print(f"ok removed DerivedData {path}: {why}")
    return 0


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
    # A registered checkout must prove itself clean; a folder git already deregistered is left to
    # `remove_worktree`, which deletes it only when nothing in it differs from the archived tip.
    if registered(lane) and (dirty := changed_paths(lane)):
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
    assert tip is not None  # The refusal above protects both reap and the recovery message.
    if rc := reap(lane, branch, tip=tip):
        return rc
    print(f"discarded {branch} (unmerged, tip {tip[:12]}); tag {tag} keeps it: recover with "
          f"`git branch {branch} {tag}`")
    return prune_gate_records()


def scratch_root() -> Path | None:
    found = run([sys.executable, "-B", str(Path(__file__).with_name("reap.py")), "root"], REPO)
    if found.returncode != 0:
        print(f"FAILED: no declared scratch root: {found.stderr.strip()}", file=sys.stderr)
        return None
    return Path(found.stdout.strip())


def release_test_runtime(job: str, root: Path) -> int:
    """Stop what `lanes.py app|sim` launched for the lane and what its ended runs left, then
    delete its test data dir."""
    if not lanetest.valid_job(job):
        # lanes.py never mints a test runtime for such a name, so there is nothing of it to stop.
        return 0
    try:
        report = lanetest.release(job, str(root), leftovers=True)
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


PR_BRANCH_PREFIX = "land/"
# A pull request's checks on this repository take minutes to most of an hour (the macOS Tauri
# suites are the long pole); past this the wait is a failure, never a merge.
PR_TIMEOUT_S = float(os.environ.get("LAND_PR_TIMEOUT_SECONDS", "5400"))
PR_INTERVAL_S = int(os.environ.get("LAND_PR_INTERVAL_SECONDS", "10"))
# What `gh pr checks` says when GitHub has not yet registered a pull request's checks: asked again
# until the timeout, never read as "no checks, so green".
NO_CHECKS_YET = re.compile(r"no (required )?checks reported", re.IGNORECASE)
# The roll-up every ci.yml job feeds (DL-676 item 6, `ROLLUP_JOB` in xtask/src/ci_job.rs). The wait
# needs THIS check to have passed on the exact head: a list of whatever checks are reported can be
# green while the one that judges the change has not started.
ROLLUP_CHECK = "ci-result"
# Where the §2.1 gate records a PASS, under the git common dir, one file per tree
# (`STAMP_DIR` in xtask/src/gate_stamp.rs; xtask's tests hold the two names equal).
GATE_STAMP_DIR = "hylla-gate-stamps"
# Bounds each single gh call inside the wait, so one hung call cannot outlive --timeout.
GH_CALL_S = 120.0
# With no stamp for the tree, a fix commit lands on a gate-run chain instead (DL ruling on card
# 6804537e): `gate-run accept` proves the chain covers the plan, with e2e, on the exact head.
GATE_ACCEPT = ["cargo", "xtask", "gate-run", "accept"]
# It builds xtask, so it waits its turn in the heavy-run queue like every build, in main.
ACCEPT_QUEUE = [sys.executable, "-B", str(Path(__file__).with_name("lanes.py")), "run", "--main",
                "gate-accept", "--"]
GATE_ACCEPT_TARGET = "hylla-gate"
# The heavy tiers a chain must cover: the stamp path holds a PASS to `e2e-full` too.
ACCEPT_HEAVY = "e2e"
ACCEPT_PASS = "GATE_RUN_ACCEPT: PASS"
PAYLOAD_DIGEST = re.compile(r"[0-9a-f]{64}")
# `--e2e-waiver <card>` names the board card where the developer ruled that the pull request's
# hosted e2e stands in for the local full run. A key is checked by shape only: the ruling lives on
# the board, and the waiver's job is to make the exception loud and traceable, not to judge it.
CARD_KEY = re.compile(r"[a-z0-9-]+")
# A waived stamp still has to cover every tier the light plan runs. The record holds no plan, so
# the plan comes from the map itself, every selected tier included whatever the stamps say.
GATE_PLAN = ["cargo", "xtask", "gate-plan", "--shell", "--no-stamps"]
PLAN_QUEUE = [sys.executable, "-B", str(Path(__file__).with_name("lanes.py")), "run", "--main",
              "gate-plan", "--"]
PLAN_RUN = re.compile(r"GATE_RUN_([a-z0-9_]+)=([01])")
PLAN_DONE = "GATE_PLAN_DONE=1"
PLAN_SCOPE = "GATE_STAMP_SCOPE="


def card_key_problem(key: str) -> str | None:
    """Why `key` is not a board card key, or None."""
    if not CARD_KEY.fullmatch(key):
        return (f"--e2e-waiver {key!r} is not a board card key (lowercase letters, digits and "
                "hyphens): name the card that holds the developer's ruling")
    return None


MERGE_NARROWING = ("XTASK_CI_TEST_SHARD", "XTASK_CI_E2E_SHARD",
                   "XTASK_CI_FRONTEND_UNIT_SHARD", "XTASK_CI_TEST_PACKAGES")


def unnarrowed_scope(scope: object) -> bool:
    return (isinstance(scope, dict) and isinstance(scope.get("environment"), dict) and
            all(scope["environment"].get(key) is None for key in MERGE_NARROWING))


def scope_key(scope: object) -> dict | None:
    """The part of a gate scope that decides whether a PASS tested the plan's tiers. The
    environment is left out, as `gate-run` leaves it out of a tier's definition (it is a part of
    its own there); every other field, the merge-base and the test arguments included, must agree."""
    if not isinstance(scope, dict):
        return None
    return {k: v for k, v in scope.items() if k != "environment"}


def read_light_plan(base_ref: str) -> tuple[dict, list[str], list[str]] | str:
    """Keep the selected scope, jobs and tiers together for one landing attempt."""
    root = scratch_root()
    if root is None:
        return "no scratch root is declared, so `gate-plan` has no build dir to run in"
    path = f"{Path.home() / '.cargo' / 'bin'}{os.pathsep}{os.environ.get('PATH', '')}"
    env = {**os.environ, "CARGO_TARGET_DIR": str(root / GATE_ACCEPT_TARGET), "PATH": path}
    argv = PLAN_QUEUE + GATE_PLAN + ["--base", base_ref]
    try:
        done = run(argv, REPO, env)
    except OSError as e:
        return f"`{' '.join(argv)}` could not run: {e}"
    if done.returncode != 0 or PLAN_DONE not in done.stdout.splitlines():
        return (f"`{' '.join(argv)}` gave no whole plan (exit {done.returncode}): "
                f"{(done.stderr or done.stdout).strip()[-600:]}")
    lines = done.stdout.splitlines()
    scopes = [line[len(PLAN_SCOPE):] for line in lines if line.startswith(PLAN_SCOPE)]
    if len(scopes) != 1:
        return (f"`{' '.join(argv)}` printed {len(scopes) or 'no'} GATE_STAMP_SCOPE line(s), "
                "not one, so no PASS can be matched to the plan's scope")
    try:
        words = shlex.split(scopes[0])
        planned = scope_key(json.loads(words[0])) if len(words) == 1 else None
    except ValueError:
        planned = None
    if planned is None:
        return f"`{' '.join(argv)}` printed a GATE_STAMP_SCOPE that is not one JSON object"
    if planned.get("backend_base") != commit_of("origin/main"):
        return "the gate plan base no longer equals origin/main"
    try:
        job_lines = [shlex.split(line.split("=", 1)[1]) for line in lines
                     if line.startswith("GATE_SELECTED_JOBS=")]
        jobs = json.loads(job_lines[0][0]) if len(job_lines) == 1 and len(job_lines[0]) == 1 else None
        if not isinstance(jobs, list) or not all(isinstance(j, str) for j in jobs):
            return "gate-plan gave no selected job list"
    except (ValueError, IndexError):
        return "gate-plan gave no selected job list"
    runs = [m.group(1).replace("_", "-") for line in lines
            if (m := PLAN_RUN.fullmatch(line.strip())) and m.group(2) == "1"]
    return planned, jobs, runs


def light_plan_refusal(sha: str, on_head: list[dict], base_ref: str,
                       parsed_plan: tuple[dict, list[str], list[str]] | None = None) -> str | None:
    """Match both local checkpoints to the plan while checking its base afresh."""
    plan = read_light_plan(base_ref) if parsed_plan is None else parsed_plan
    if isinstance(plan, str):
        return plan
    planned, jobs, runs = plan
    current_base = commit_of("origin/main")
    if current_base is None or planned.get("backend_base") != current_base:
        return "the gate plan base no longer equals origin/main"
    try:
        common = step("read receipt store", ["git", "rev-parse", "--path-format=absolute",
                                             "--git-common-dir"], REPO).stdout.strip()
        receipt = json.loads((Path(common) / GATE_STAMP_DIR / f"{sha}.changed.json").read_text())
        tree = step("read receipt tree", ["git", "rev-parse", f"{sha}^{{tree}}"], REPO).stdout.strip()
    except (OSError, ValueError, IndexError) as error:
        return f"no readable ci-job changed completion receipt: {error}"
    if not isinstance(receipt, dict):
        return "ci-job changed receipt is not a JSON object"
    for field, expected in (("schema", 1), ("command", "ci-job changed"), ("head", sha),
                            ("tree", tree), ("base", current_base), ("jobs", jobs)):
        if receipt.get(field) != expected:
            return f"ci-job changed receipt has wrong {field}"
    for field in ("quiet_before", "quiet_after"):
        if receipt.get(field) is not True:
            return f"ci-job changed receipt lacks {field}"
    if not unnarrowed_scope(receipt.get("scope")):
        return "ci-job changed receipt has a narrowing override"
    if scope_key(receipt.get("scope")) != planned:
        return "ci-job changed receipt has wrong scope"
    matching = [p for p in on_head if scope_key(p.get("scope")) == planned
                and unnarrowed_scope(p.get("scope")) and isinstance(p.get("tiers"), list)]
    if not matching:
        return "no recipe PASS covers the current base and selected scope"
    recorded = {t for p in matching for t in p["tiers"] if isinstance(t, str)}
    missing = [t for t in runs if t not in recorded]
    if missing:
        return (f"the gate's PASS on {sha[:12]} lacks {', '.join(missing)}, which the plan "
                f"against {base_ref} runs; only a PASS on that plan's scope (GATE_STAMP_SCOPE, "
                "environment aside, with no narrowing override) counts")
    return None


def chain_refusal(sha: str, digest: str, base_ref: str,
                  e2e_waiver: str | None = None) -> str | None:
    """Refuse unless `gate-run accept` proves the chain ending at payload `digest` covers the
    plan for `sha`'s tree against `base_ref`, heavy e2e included, with `sha` itself as the run's
    head. Only its PASS line with exit 0 lands. Under an e2e waiver the plan is the light one:
    every tier but the heavy e2e."""
    if not PAYLOAD_DIGEST.fullmatch(digest):
        return (f"--gate-run {digest!r} is not a gate-run payload digest (the GATE_RUN= line "
                "`cargo xtask gate-run record` printed)")
    root = scratch_root()
    if root is None:
        return "no scratch root is declared, so `gate-run accept` has no build dir to run in"
    target = str(root / GATE_ACCEPT_TARGET)
    path = f"{Path.home() / '.cargo' / 'bin'}{os.pathsep}{os.environ.get('PATH', '')}"
    env = {**os.environ, "CARGO_TARGET_DIR": target, "PATH": path}
    heavy = [] if e2e_waiver is not None else ["--heavy", ACCEPT_HEAVY]
    argv = ACCEPT_QUEUE + GATE_ACCEPT + ["--run", digest, "--base", base_ref,
                                         *heavy, "--head", sha]
    try:
        done = run(argv, REPO, env)
    except OSError as e:
        return f"`{' '.join(argv)}` could not run: {e}"
    said = (done.stderr or done.stdout).strip()
    if done.returncode != 0:
        return (f"`gate-run accept` refused the chain ending at {digest[:12]}: exited "
                f"{done.returncode}: {said}")
    if ACCEPT_PASS not in done.stdout.splitlines():
        return (f"`gate-run accept` printed no {ACCEPT_PASS} for the chain ending at "
                f"{digest[:12]}: {said}")
    print(done.stdout.strip())
    return None


class StepFailed(RuntimeError):
    pass


def step(name: str, cmd: list[str], cwd: Path, env: dict | None = None,
         ok: tuple[int, ...] = (0,)) -> subprocess.CompletedProcess:
    """Run one git or gh step; a failure names the step, the whole command and its output."""
    try:
        done = run(cmd, cwd, env)
    except OSError as e:
        raise StepFailed(f"FAILED at {name}: `{' '.join(cmd)}` could not run: {e}") from e
    if done.returncode not in ok:
        raise StepFailed(f"FAILED at {name}: `{' '.join(cmd)}` exited {done.returncode}: "
                         f"{(done.stderr or done.stdout).strip()}")
    return done


def gate_pass_refusal(sha: str, base_ref: str | None = None,
                      e2e_waiver: str | None = None,
                      parsed_plan: tuple[dict, list[str], list[str]] | None = None) -> str | None:
    """A matching tree alone cannot prove that both checkpoints covered this commit's scope."""
    tree = run(["git", "rev-parse", f"{sha}^{{tree}}"], REPO)
    common = run(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], REPO)
    if tree.returncode or common.returncode:
        return f"cannot read {sha[:12]}'s tree or the git common dir: " \
               f"{(tree.stderr or common.stderr).strip()}"
    path = Path(common.stdout.strip()) / GATE_STAMP_DIR / f"{tree.stdout.strip()}.json"
    how = ("run the §2.1 gate (docs/constitution/gate.md) on local main at this commit, clean, "
           "until GATE_RESULT: PASS")
    try:
        doc = json.loads(path.read_text())
    except FileNotFoundError:
        return f"no gate PASS is recorded for {sha[:12]} ({path} does not exist); {how}"
    except (OSError, ValueError) as e:
        return f"the gate record {path} cannot be read ({e}); {how}"
    passes = doc.get("passes") if isinstance(doc, dict) else None
    if not isinstance(doc, dict) or type(doc.get("schema")) is not int or \
            doc["schema"] not in (2, 3) or \
            doc.get("tree") != tree.stdout.strip() or not isinstance(passes, list):
        return f"the gate record {path} is not a record of tree {tree.stdout.strip()}; {how}"
    heads = [p.get("head") for p in passes if isinstance(p, dict)]
    if sha not in heads:
        seen = ", ".join(sorted({str(h)[:12] for h in heads})) or "none"
        return (f"the gate passed this tree on {seen}, never on {sha[:12]} itself; {how}")
    if base_ref is None:
        return "both local receipts need the origin/main base"
    on_head = [p for p in passes if isinstance(p, dict) and p.get("head") == sha]
    return light_plan_refusal(sha, on_head, base_ref, parsed_plan)


def gate_flakes(sha: str) -> list[str]:
    """The load flakes the gate re-ran alone and passed on exactly `sha` (DL-600), in order.

    Read from the same record `gate_pass_refusal` accepted. A record that names a flake list it
    cannot read raises, so a pull request never claims "no flakes" over a list it could not see."""
    tree = run(["git", "rev-parse", f"{sha}^{{tree}}"], REPO)
    common = run(["git", "rev-parse", "--path-format=absolute", "--git-common-dir"], REPO)
    if tree.returncode or common.returncode:
        raise StepFailed(f"FAILED at read the gate's flakes: cannot read {sha[:12]}'s tree")
    path = Path(common.stdout.strip()) / GATE_STAMP_DIR / f"{tree.stdout.strip()}.json"
    try:
        doc = json.loads(path.read_text())
    except (OSError, ValueError) as e:
        raise StepFailed(f"FAILED at read the gate's flakes: {path} cannot be read ({e})") from e
    if not isinstance(doc, dict):
        raise StepFailed(f"FAILED at read the gate's flakes: {path} is not a gate record")
    out: list[str] = []
    for p in doc.get("passes", []):
        if not isinstance(p, dict) or p.get("head") != sha:
            continue
        flakes = p.get("flakes", [])
        if not isinstance(flakes, list) or not all(isinstance(f, str) for f in flakes):
            raise StepFailed(f"FAILED at read the gate's flakes: {path} holds a `flakes` that is "
                             f"not a list of test ids: {flakes!r}")
        out.extend(f for f in flakes if f not in out)
    return out


def waiver_line(card: str) -> str:
    return (f"WAIVED: local e2e, by {card}. The pull request's hosted e2e job stands in for the "
            "local full e2e run, and must be green before this merges.")


def pr_body(subjects: list[str], flakes: list[str], chain: str | None = None,
            e2e_waiver: str | None = None) -> str:
    """The pull request's body: the landings, then every load flake the gate re-ran (DL-600).
    A landing on a gate-run chain names the chain's last payload, never "the local gate", and
    says where its re-runs are recorded. A waived local e2e run is named first, so no reader
    takes the request for a full local pass."""
    if e2e_waiver is not None:
        return f"{waiver_line(e2e_waiver)}\n\n{pr_body(subjects, flakes, chain)}"
    if chain is None:
        head = "Landed on local main and checked by the local gate:"
    else:
        head = (f"Landed on local main and checked by a gate-run chain ending at payload "
                f"`{chain}` (`cargo xtask gate-run accept`): the tiers the fix touched or that "
                "failed before re-ran, the rest kept from the chain's earlier runs. The load "
                "flakes they re-ran are in the chain's payloads:")
    body = f"{head}\n\n" + "\n".join(f"- {s}" for s in subjects)
    if flakes:
        body += (f"\n\nThe gate re-ran {len(flakes)} load flake(s) alone, twice each, and both "
                 "re-runs passed (DL-600). Each needs a card and a fix, never a raised timeout:"
                 "\n\n" + "\n".join(f"- `{f}`" for f in flakes))
    return body


def _gh_json(name: str, cmd: list[str], deadline: float, ok: tuple[int, ...] = (0,)):
    """One gh call bounded by the wait's deadline, its stdout parsed as JSON. `None` when gh says
    no checks are reported yet."""
    left = min(GH_CALL_S, deadline - time.monotonic())
    if left <= 0:
        raise TimeoutError
    try:
        done = subprocess.run(cmd, cwd=REPO, capture_output=True, text=True, timeout=left)
    except subprocess.TimeoutExpired as e:
        raise TimeoutError from e
    except OSError as e:
        raise StepFailed(f"FAILED at {name}: `{' '.join(cmd)}` could not run: {e}") from e
    said = (done.stderr or done.stdout).strip()
    if NO_CHECKS_YET.search(done.stderr or "") and not done.stdout.strip():
        return None
    if done.returncode not in ok:
        raise StepFailed(f"FAILED at {name}: `{' '.join(cmd)}` exited {done.returncode}: {said}")
    try:
        return json.loads(done.stdout)
    except ValueError as e:
        raise StepFailed(f"FAILED at {name}: `{' '.join(cmd)}` printed no JSON ({e}): "
                         f"{done.stdout.strip()[:300]!r}") from e


def checks_verdict(head: str, sha: str, runs: list, required: list) -> tuple[str, str]:
    """Judge only required checks, after verifying the pull request still carries this head."""
    if head != sha:
        return "fail", (f"the pull request's head is {head[:12]}, not the landed {sha[:12]}; "
                        "something pushed to the batch branch")
    if not required:
        return "wait", "required checks have not been reported yet"
    if any(not isinstance(c, dict) or c.get("bucket") not in
           ("pass", "fail", "cancel", "pending", "skipping") for c in required):
        return "fail", "required checks returned an unknown result"
    red = [c.get("name") for c in required if c.get("bucket") in ("fail", "cancel")]
    if red:
        return "fail", f"required check(s) failed: {', '.join(map(str, red))}"
    pending = [c.get("name") for c in required if c.get("bucket") == "pending"]
    if pending:
        return "wait", f"required check(s) still running: {', '.join(map(str, pending))}"
    return "pass", f"required checks passed on {sha[:12]}"


def wait_for_checks(url: str, sha: str, timeout: float, interval: int) -> None:
    """A required check not reported yet is waited for, never read as green."""
    deadline = time.monotonic() + timeout
    why = "nothing read yet"
    while True:
        try:
            view = _gh_json("read the pull request's head",
                            ["gh", "pr", "view", url, "--json", "headRefOid"], deadline)
            runs = None
            # `gh pr checks` exits 8 while checks are pending and 1 when one failed; the JSON
            # it prints says which, so both are read rather than raised.
            required = _gh_json("read the required checks",
                                ["gh", "pr", "checks", url, "--required", "--json",
                                 "name,bucket"], deadline, ok=(0, 1, 8)) or []
        except TimeoutError:
            raise StepFailed(f"FAILED at wait for checks: no verdict within {timeout:g}s "
                             f"({why}); {url} is left open and unmerged") from None
        head = (view or {}).get("headRefOid", "")
        verdict, why = checks_verdict(head, sha, (runs or {}).get("check_runs", []), required)
        if verdict == "pass":
            print(f"ok {why}")
            return
        if verdict == "fail":
            raise StepFailed(f"FAILED at wait for checks: {why}; {url} is left open and unmerged")
        if time.monotonic() + interval >= deadline:
            raise StepFailed(f"FAILED at wait for checks: no verdict within {timeout:g}s "
                             f"({why}); {url} is left open and unmerged")
        time.sleep(interval)


# gh has no command that reads or leaves a merge queue (`gh pr merge` only joins one: Context7
# /websites/cli_github_manual, gh_pr_merge), so both go through GitHub's GraphQL API:
# `PullRequest.mergeQueueEntry` and the `dequeuePullRequest` mutation (Context7
# /websites/github_en_graphql, reference/pulls).
QUEUE_ENTRY_QUERY = ("query($id: ID!) { node(id: $id) { ... on PullRequest { "
                     "mergeQueueEntry { id } } } }")
DEQUEUE_MUTATION = ("mutation($id: ID!) { dequeuePullRequest(input: {id: $id}) { "
                    "clientMutationId } }")


def _gh_graphql(query: str, node: str) -> subprocess.CompletedProcess:
    return run(["gh", "api", "graphql", "-f", f"query={query}", "-f", f"id={node}"], REPO)


def _turn_back_queue(node: str) -> str:
    """Take the pull request out of its merge queue, if it is in one; say what happened.

    Never raises: the caller fails the run whatever this finds, and the message names it."""
    if not node:
        return "its id was not read, so whether a merge queue holds it is UNKNOWN"
    read = _gh_graphql(QUEUE_ENTRY_QUERY, node)
    try:
        data = json.loads(read.stdout) if read.returncode == 0 else None
    except ValueError:
        data = None
    if not isinstance(data, dict) or not isinstance(data.get("data"), dict):
        return ("reading its merge queue entry FAILED, so it may still merge from a queue: "
                f"{(read.stderr or read.stdout).strip()[:300]}")
    if not (data["data"].get("node") or {}).get("mergeQueueEntry"):
        return "no merge queue holds it"
    off = _gh_graphql(DEQUEUE_MUTATION, node)
    if off.returncode != 0:
        return ("a merge queue held it and `dequeuePullRequest` FAILED, so it may still merge "
                f"from the queue: {(off.stderr or off.stdout).strip()[:300]}")
    return "a merge queue held it and `dequeuePullRequest` took it out"


def confirm_merged(url: str) -> None:
    """Raise unless the pull request is MERGED now. `gh pr merge` enables auto-merge, or adds the
    request to a merge queue, when the base asks for that, and exits 0 either way. Either is
    turned back before the raise: auto-merge with `gh pr merge --disable-auto`, a queue entry
    with `dequeuePullRequest`. Nothing is left to merge later unwatched, and a turn-back that
    fails is named as failed."""
    cmd = ["gh", "pr", "view", url, "--json", "state,autoMergeRequest,id"]
    done = step("read the merge", cmd, REPO)
    try:
        view = json.loads(done.stdout)
    except ValueError as e:
        raise StepFailed(f"FAILED at read the merge: `{' '.join(cmd)}` printed no JSON: "
                         f"{done.stdout.strip()[:300]!r}") from e
    if view.get("autoMergeRequest"):
        off = run(["gh", "pr", "merge", url, "--disable-auto"], REPO)
        undone = ("turned it off" if off.returncode == 0
                  else f"FAILED, so it is still on: {(off.stderr or off.stdout).strip()}")
        raise StepFailed(f"FAILED at merge the pull request: `gh pr merge` enabled auto-merge "
                         f"on {url} instead of merging it; `gh pr merge --disable-auto` {undone}; "
                         "nothing was merged")
    if view.get("state") != "MERGED":
        queue = _turn_back_queue(str(view.get("id") or ""))
        raise StepFailed(f"FAILED at merge the pull request: {url} is {view.get('state')}, not "
                         f"MERGED, after `gh pr merge`; {queue}; local main was left as it was")


def pr_land(remote: str, base: str, timeout: float, interval: int,
            gate_run: str | None = None, e2e_waiver: str | None = None) -> int:
    """Land local `base` on the remote through ONE pull request: push a batch branch at local
    `base`'s tip, open the request, wait for its required checks, merge it at exactly that tip,
    fast-forward local `base` to the remote's and delete the batch branch.

    Every lane landed since the last pull request rides in this one batch. Nothing here pushes
    `base` itself: a step that fails stops the run and names its command, and the batch branch
    and request stay for a re-run, which finds and reuses them.
    """
    try:
        return _pr_land(remote, base, timeout, interval, gate_run, e2e_waiver)
    except StepFailed as e:
        print(str(e), file=sys.stderr)
        return 1


def _pr_land(remote: str, base: str, timeout: float, interval: int,
             gate_run: str | None, e2e_waiver: str | None = None) -> int:
    if gate_run is not None or e2e_waiver is not None:
        raise Refusal("until release, a chain or waiver cannot replace either local receipt")
    head = step("read the checked-out branch", ["git", "symbolic-ref", "--short", "HEAD"],
                REPO).stdout.strip()
    if head != base:
        raise StepFailed(f"FAILED at read the checked-out branch: {REPO} is on {head!r}, not "
                         f"{base!r}; the pull request carries local {base}")
    require_clean_landing(REPO)
    narrowing = [key for key in MERGE_NARROWING if key in os.environ]
    if narrowing:
        raise Refusal("merge proof refuses environment overrides: " + ", ".join(narrowing))
    if remote != "origin" or base != "main":
        raise Refusal("local merge receipts require origin/main")
    step(f"fetch {remote}/{base}", ["git", "fetch", "--quiet", remote, base], REPO)
    upstream = f"refs/remotes/{remote}/{base}"
    sha = step(f"read local {base}", ["git", "rev-parse", "--verify", f"refs/heads/{base}"],
               REPO).stdout.strip()
    behind = run(["git", "merge-base", "--is-ancestor", upstream, sha], REPO)
    if behind.returncode != 0:
        raise StepFailed(f"FAILED at compare with {remote}/{base}: local {base} does not contain "
                         f"{remote}/{base} (`git merge-base --is-ancestor {upstream} {sha}` exited "
                         f"{behind.returncode}); merge {remote}/{base} into it first")
    ahead = step(f"count commits {remote}/{base} lacks",
                 ["git", "rev-list", "--count", "--first-parent", f"{upstream}..{sha}"],
                 REPO).stdout.strip()
    if ahead == "0":
        print(f"REFUSE: local {base} holds nothing {remote}/{base} lacks; no pull request to "
              "open", file=sys.stderr)
        return 1
    chain = None
    parsed_plan = read_light_plan(f"{remote}/{base}")
    if isinstance(parsed_plan, str):
        print(f"REFUSE: {parsed_plan}", file=sys.stderr)
        return 1
    checked_tree = step("read checked tree", ["git", "rev-parse", f"{sha}^{{tree}}"],
                        REPO).stdout.strip()
    if why := gate_pass_refusal(sha, f"{remote}/{base}", e2e_waiver, parsed_plan):
        print(f"REFUSE: {why}; run the gate recipe and ci-job changed --base origin/main "
              "on this clean HEAD; a chain or waiver cannot replace either receipt",
              file=sys.stderr)
        return 1
    flakes = gate_flakes(sha) if chain is None else []
    if chain is None:
        print(f"ok the gate passed {sha[:12]}"
              + (f" ({len(flakes)} flakes re-run: {', '.join(flakes)})" if flakes else ""))
    else:
        print(f"ok the gate-run chain ending at {chain[:12]} covers {sha[:12]}")
    if e2e_waiver is not None:
        print(f"WAIVED: local e2e, by {e2e_waiver}; the pull request's hosted e2e must pass "
              "before it merges")
    subjects = step("list the batch", ["git", "log", "--first-parent", "--format=%s",
                                       f"{upstream}..{sha}"], REPO).stdout.splitlines()
    batch = f"{PR_BRANCH_PREFIX}{sha[:12]}"

    # --no-verify: DL-436 item 2 retires the pre-push hook's run; the local gate above is the
    # first check and the pull request's CI the second.
    require_clean_landing(REPO)
    if commit_of("HEAD") != sha:
        raise Refusal("merge proof changed before push: HEAD moved")
    fresh_tree = step("recheck checked tree", ["git", "rev-parse", "HEAD^{tree}"],
                      REPO).stdout.strip()
    if fresh_tree != checked_tree:
        raise Refusal("merge proof changed before push: tree moved")
    if why := gate_pass_refusal(sha, "origin/main", parsed_plan=parsed_plan):
        raise Refusal(f"merge proof changed before push: {why}")
    step(f"push the batch branch {batch}",
         ["git", "push", "--no-verify", "--quiet", remote, f"{sha}:refs/heads/{batch}"], REPO,
         NO_GRAPH_REBUILD)
    print(f"ok push {batch} at {sha[:12]}")

    found = step("find an open pull request for the batch",
                 ["gh", "pr", "list", "--head", batch, "--base", base, "--state", "open",
                  "--json", "url", "--jq", ".[].url"], REPO).stdout.split()
    if len(found) > 1:
        raise StepFailed(f"FAILED at find an open pull request for the batch: {batch} has "
                         f"{len(found)} open pull requests ({', '.join(found)}); close the extra")
    if found:
        url = found[0]
        print(f"ok reuse the open pull request {url}")
        if e2e_waiver is not None:
            # The reused request's body was written by an earlier run, so the waiver is said on
            # it as a comment, before its checks are waited on and it merges.
            step("say the waiver on the reused pull request",
                 ["gh", "pr", "comment", url, "--body", waiver_line(e2e_waiver)], REPO)
            print(f"ok comment the waiver on {url}")
    else:
        title = (subjects[0] if len(subjects) == 1
                 else f"land: {len(subjects)} landings up to {sha[:12]}")
        body = pr_body(subjects, flakes, chain, e2e_waiver)
        created = step("open the pull request",
                       ["gh", "pr", "create", "--base", base, "--head", batch, "--title", title,
                        "--body", body], REPO).stdout.split()
        url = next((w for w in reversed(created) if w.startswith("https://")), "")
        if not url:
            raise StepFailed("FAILED at open the pull request: `gh pr create` printed no pull "
                             f"request URL: {' '.join(created)!r}")
        print(f"ok open {url}")

    wait_for_checks(url, sha, timeout, interval)
    # Never --auto and never --admin: merge now, at exactly the head the checks passed on, or fail.
    step("merge the pull request",
         ["gh", "pr", "merge", url, "--merge", "--match-head-commit", sha], REPO)
    confirm_merged(url)
    print(f"ok merge {url} at {sha[:12]}")

    step(f"fetch {remote}/{base}", ["git", "fetch", "--quiet", remote, base], REPO)
    merged = run(["git", "merge-base", "--is-ancestor", sha, upstream], REPO)
    if merged.returncode != 0:
        raise StepFailed(f"FAILED at confirm the merge: {remote}/{base} does not contain {sha} "
                         f"after `gh pr merge` (`git merge-base --is-ancestor {sha} {upstream}` "
                         f"exited {merged.returncode})")
    before = step(f"read local {base}'s tree", ["git", "rev-parse", f"{sha}^{{tree}}"],
                  REPO).stdout.strip()
    wait_before_local_merge(REPO, upstream)
    step(f"fast-forward local {base}", ["git", "merge", "--ff-only", "--quiet", upstream], REPO,
         NO_GRAPH_REBUILD)
    print(f"ok fast-forward {base} to {remote}/{base}")
    after = step(f"read local {base}'s tree", ["git", "rev-parse", f"{base}^{{tree}}"],
                 REPO).stdout.strip()

    listed = step(f"look for {batch} on {remote}",
                  ["git", "ls-remote", "--heads", remote, f"refs/heads/{batch}"], REPO)
    if listed.stdout.strip():
        step(f"delete the batch branch {batch}",
             ["git", "push", "--no-verify", "--quiet", remote, "--delete", batch], REPO,
             NO_GRAPH_REBUILD)
        print(f"ok delete {batch}")
    else:
        print(f"ok delete {batch} (the remote already deleted it)")
    print(run(["git", "log", "--oneline", "-1"], REPO).stdout.strip())
    # Only a tree another landing changed on the remote needs main's graph rebuilt; the merge
    # commit itself changes no file.
    return rebuild_main_graph() if after != before else 0


def pr_main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser(prog="land.py pr",
                                 description="land local main through one pull request")
    ap.add_argument("--remote", default="origin")
    ap.add_argument("--base", default="main")
    ap.add_argument("--timeout", type=float, default=PR_TIMEOUT_S,
                    help="seconds to wait for the required checks before failing")
    ap.add_argument("--interval", type=int, default=PR_INTERVAL_S,
                    help="seconds between check refreshes")
    ap.add_argument("--gate-run", metavar="DIGEST",
                    help="with no gate stamp for the tree: land on the gate-run chain ending at "
                         "this payload digest, when `gate-run accept` passes it")
    ap.add_argument("--e2e-waiver", metavar="CARD",
                    help="only where the developer ruled it on board card CARD: land without the "
                         "local full e2e run, every other tier still required; the pull "
                         "request's hosted e2e still has to pass")
    args = ap.parse_args(argv)
    try:
        return pr_land(args.remote, args.base, args.timeout, args.interval, args.gate_run,
                       args.e2e_waiver)
    except Refusal as e:
        print(f"REFUSE: {e}", file=sys.stderr)
        return 1


def main() -> int:
    if sys.argv[1:2] == ["pr"]:
        return pr_main(sys.argv[2:])
    ap = argparse.ArgumentParser()
    ap.add_argument("lane")
    ap.add_argument("-m", "--message")
    ap.add_argument("--check", action="store_true")
    ap.add_argument("--emit-claim", action="store_true",
                    help="emit cooperative claim JSON without transferring ownership or landing")
    ap.add_argument("--no-more-writes", action="store_true",
                    help="explicit cooperative attestation that the builder will write no more")
    ap.add_argument("--claim-until", type=float, metavar="TIMESTAMP",
                    help="declared claim expiry as a Unix timestamp")
    ap.add_argument("--transfer-claim", metavar="FILE",
                    help="consume the builder's cooperative no-writes claim; do not land")
    ap.add_argument("--select-orchestrator", type=int, metavar="PID",
                    help="explicitly select this caller or an ancestor, verified at transfer")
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
        if args.emit_claim or args.no_more_writes or args.claim_until is not None:
            if (not args.emit_claim or not args.no_more_writes or args.claim_until is None or
                    args.select_orchestrator is None or args.transfer_claim or args.message or
                    args.check or args.reap or args.discard or args.repo or args.base):
                raise Refusal("emission needs --emit-claim --no-more-writes "
                              "--claim-until and --select-orchestrator only")
            print(emit_claim(lane_dir, args.lane, args.select_orchestrator,
                             until=args.claim_until))
            return 0
        if args.transfer_claim or args.select_orchestrator is not None:
            if (not args.transfer_claim or args.select_orchestrator is None or
                    args.message or args.check or args.reap or args.discard or args.repo or args.base):
                raise Refusal("handover needs --transfer-claim and --select-orchestrator only")
            selected = _claim_identity(args.select_orchestrator)
            transfer_claim(lane_dir, Path(args.transfer_claim).read_text(),
                           {"selected_orchestrator": selected})
            print("ok cooperative lane ownership transferred")
            return 0
        return _main(args, lane_dir, branch_name, base, prefix)
    except Refusal as e:
        print(f"REFUSE: {e}", file=sys.stderr)
        return 1


def _main(args, lane_dir: Path, branch_name: str, base: str = "main",
          prefix: str | None = None) -> int:
    if args.reap:
        refusals = []
        # A registered checkout must prove itself clean. A folder git already deregistered has no
        # status to ask, whatever its `.git` says; `remove_worktree` deletes it only when it holds
        # nothing but regenerated output or every file in it matches the merged branch.
        if registered(lane_dir) and changed_paths(lane_dir):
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
        rc = reap(lane_dir, branch_name, prefix, tip if prefix else None, base)
        return rc if rc or prefix else prune_gate_records()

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
    # Readiness can run format/content checks; refuse edits made during those checks too.
    if (lane / ".git").exists():
        require_clean_landing(lane)
    print(f"ok nothing to commit: {branch} already holds the work")
    steps = [("merge", ["git", "merge", "--no-ff", branch, "-m", f"merge: {args.message}"],
              REPO)]
    for step, cmd, cwd in steps:
        wait_before_local_merge(cwd, branch)
        done = run(cmd, cwd, NO_GRAPH_REBUILD)
        if done.returncode != 0:
            print(f"FAILED at {step}: {done.stderr.strip() or done.stdout.strip()}", file=sys.stderr)
            return 1
        print(f"ok {step}")

    # A merge hook can write lane files; never reap those uncommitted bytes.
    if (lane / ".git").exists():
        require_clean_landing(lane)
    if rc := reap(lane, branch):
        return rc
    print(run(["git", "log", "--oneline", "-1"], REPO).stdout.strip())
    graph = rebuild_main_graph()
    return prune_gate_records() or graph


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
