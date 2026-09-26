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

Never passes --no-verify: the hooks are the point.
"""

import argparse
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
# ONE source of truth for the lane naming. Four files used to hardcode it, which is why the
# rename off cascade's `cas-` prefix never took: deleting the docs left the tools minting it.
from worktrees import BRANCH_PREFIX, PREFIX  # noqa: E402

REPO = Path("/Users/evanschultz/Developer/hylla/hylla/main")
LANES = REPO.parent / "lanes"
SUBJECT_MAX = 72
TYPES = ("feat", "fix", "refactor", "chore", "docs", "test", "ci", "style", "perf")


def run(args: list[str], cwd: Path) -> subprocess.CompletedProcess:
    return subprocess.run(args, cwd=cwd, capture_output=True, text=True)


def changed_paths(cwd: Path) -> set[str]:
    out = run(["git", "status", "--porcelain"], cwd).stdout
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


def readiness(lane_name: str) -> tuple[list[str], set[str]]:
    lane = LANES / f"{PREFIX}{lane_name}"
    problems: list[str] = []
    if not (lane / ".git").exists():
        return [f"no worktree at {lane}"], set()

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


def reap(lane: Path, branch: str) -> int:
    # The commit hook regenerates graphify-out inside the lane and it is
    # gitignored, so `worktree remove` DEREGISTERS the lane and THEN fails with
    # "Directory not empty" — leaving a folder that git no longer knows about
    # and that the next `worktree add` on the same name refuses.
    generated = lane / "graphify-out"
    if generated.is_dir():
        shutil.rmtree(generated, ignore_errors=True)
        print("ok clear generated output")

    for step, cmd in (
        ("reap worktree", ["git", "worktree", "remove", "--force", str(lane)]),
        ("reap branch", ["git", "branch", "-d", branch]),
    ):
        done = run(cmd, REPO)
        if done.returncode != 0:
            err = done.stderr.strip() or done.stdout.strip()
            # A lane already deregistered by a half-failed remove is the case
            # this tool exists to clean up, not a reason to stop.
            if step == "reap worktree" and "is not a working tree" in err:
                # A half-failed earlier remove leaves the folder behind holding
                # nothing but regenerated output. Anything else in it is work.
                leftovers = sorted(p.name for p in lane.iterdir()) if lane.is_dir() else []
                if leftovers and leftovers != ["graphify-out"]:
                    print(f"FAILED at {step}: deregistered but holds {leftovers}")
                    return 1
                shutil.rmtree(lane, ignore_errors=True)
                print("ok reap worktree (already deregistered)")
                continue
            # The commit hook's graphify rebuild runs in the BACKGROUND, so it can
            # recreate the directory between the clear above and this removal.
            if step == "reap worktree" and "not empty" in err:
                shutil.rmtree(generated, ignore_errors=True)
                done = run(cmd, REPO)
                if done.returncode == 0:
                    print("ok reap worktree (after regenerated output)")
                    continue
                err = done.stderr.strip() or done.stdout.strip()
            if step == "reap branch" and "not found" in err:
                print("ok reap branch (already gone)")
                continue
            print(f"FAILED at {step}: {err}", file=sys.stderr)
            return 1
        print(f"ok {step}")

    if lane.exists():
        shutil.rmtree(lane, ignore_errors=True)
        run(["git", "worktree", "prune"], REPO)
        print("ok prune leftover")
    return clean_build_dirs(lane.name[len(PREFIX):])


# One lane owns one dir per package set. `app/src-tauri` and `mobile/src-tauri`
# resolve different packages from the workspace, so each gets its own, and a
# reap that cleans one strands the others — measured at 9.7 GiB on one lane.
BUILD_DIR_SUFFIXES = ("", "-tauri", "-mobile", "-rel", "-doclint", "-docwarn")


def clean_build_dirs(job: str, root: Path | None = None) -> int:
    """`cargo clean` every build dir this lane owned.

    `cargo clean` rather than a delete: it takes cargo's own build lock, so it
    waits behind a build still using the dir instead of pulling files out from
    under it, and it can only remove cargo's own artifacts.
    """
    if root is None:
        found = run([sys.executable, "-B", str(Path(__file__).with_name("reap.py")), "root"], REPO)
        if found.returncode != 0:
            print(f"FAILED at clean build dirs: no declared scratch root: {found.stderr.strip()}", file=sys.stderr)
            return 1
        root = Path(found.stdout.strip())
    for suffix in BUILD_DIR_SUFFIXES:
        target = root / f"hylla-gate-lane-{job}{suffix}"
        if not target.is_dir():
            continue
        env = {**os.environ, "CARGO_TARGET_DIR": str(target)}
        done = subprocess.run(["cargo", "clean"], cwd=REPO, env=env, capture_output=True, text=True)
        if done.returncode != 0:
            print(f"FAILED at clean {target.name}: {done.stderr.strip()}", file=sys.stderr)
            return 1
        freed = (done.stderr.strip().splitlines() or ["cleaned"])[-1].strip()
        print(f"ok clean {target.name} ({freed})")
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

    if args.reap:
        refusals = []
        if changed_paths(lane_dir):
            refusals.append("lane holds uncommitted work; land it instead of reaping it")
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
    for step, cmd, cwd in (
        ("stage", ["git", "add", "-A"], lane),
        ("commit", ["git", "commit", "-q", "-m", args.message], lane),
        ("merge", ["git", "merge", "--no-ff", branch, "-m", f"merge: {args.message}"], REPO),
    ):
        done = run(cmd, cwd)
        if done.returncode != 0:
            print(f"FAILED at {step}: {done.stderr.strip() or done.stdout.strip()}", file=sys.stderr)
            return 1
        print(f"ok {step}")

    if rc := reap(lane, branch):
        return rc
    print(run(["git", "log", "--oneline", "-1"], REPO).stdout.strip())
    return 0


if __name__ == "__main__":
    sys.exit(main())
