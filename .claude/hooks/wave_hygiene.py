"""Report wave hygiene the orchestrator is supposed to keep, at the end of a turn.

His standing rule is one sequence per finished unit: checks, merge, delete the dead
branch AND its worktree, push — immediately, never batched. Everything here is a
state a human would otherwise have to notice: work stranded in a lane, a branch
whose worktree is gone, commits that exist in one place only, development junk
left in the tree.

Reports, never blocks. A turn can legitimately end mid-wave; the point is that
nobody has to remember to look.
"""

import json
import subprocess
import sys
import time
from pathlib import Path

REPO = Path("/Users/evanschultz/Developer/hylla/hylla/main")
# Resolved from THIS file, not from REPO: a hook running inside a lane must read the lane's own
# tools, or it imports a copy that does not yet carry the change under test.
sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "tools"))
# ONE source of truth for lane naming — see the note in land.py.
from worktrees import BRANCH_PREFIX, PREFIX  # noqa: E402

LANES = REPO.parent / "lanes"
BUILD_ROOT = Path("/Volumes/HyllaBuild")
JUNK_SUFFIX = (".png", ".jpeg", ".jpg", ".gif", ".webp")
# A lane an agent holds keeps getting touched. Below this, assume it is live.
IDLE_SECONDS = 45 * 60


def git(*args: str, cwd: Path = REPO) -> str:
    try:
        return subprocess.run(
            ["git", *args], cwd=cwd, capture_output=True, text=True, timeout=30
        ).stdout.strip()
    except Exception:
        return ""


def lanes_with_uncommitted() -> list[str]:
    """Uncommitted work in a lane is NORMAL while its agent is building.

    It only matters once nobody is touching it — that is work nobody will
    come back for. Flagging a live lane trains the reader to ignore this.
    """
    out = []
    if not LANES.is_dir():
        return out
    for lane in sorted(LANES.glob(f"{PREFIX}*")):
        if not (lane / ".git").exists():
            continue
        if _touched_within(lane, IDLE_SECONDS):
            continue
        dirty = [
            line
            for line in git("status", "--porcelain", cwd=lane).splitlines()
            if line.strip()
        ]
        if dirty:
            out.append(f"{lane.name} ({len(dirty)} file(s))")
    return out


def spent_lanes_still_present() -> list[str]:
    """A lane is spent when its work has landed and nothing is left in it.

    A lane cut at main's tip is an ancestor of main too, so "merged" alone
    flags live work. What separates the two is that main has moved PAST a
    spent lane — the merge that took its work is a commit the lane lacks.
    """
    merged = {
        line.strip().lstrip("+ ").strip()
        for line in git("branch", "--merged", "main").splitlines()
        if BRANCH_PREFIX in line
    }
    out = []
    for branch in sorted(merged):
        lane = LANES / f"{PREFIX}{branch.removeprefix(BRANCH_PREFIX)}"
        if not lane.is_dir():
            continue
        behind = git("rev-list", "--count", f"{branch}..main")
        if not behind.isdigit() or int(behind) == 0:
            continue
        if any(line.strip() for line in git("status", "--porcelain", cwd=lane).splitlines()):
            continue
        if _touched_within(lane, IDLE_SECONDS):
            continue
        out.append(branch)
    return out


def _touched_within(lane: Path, seconds: float) -> bool:
    """A lane someone is working in keeps getting touched; a finished one stops.

    Git cannot say which lane is assigned, so recent activity is the only
    signal available.

    THE BUILD DIRECTORY COUNTS TOO, and leaving it out was wrong: a reviewer
    re-runs the builder's commands, which writes to the lane's target dir and
    not to the worktree. So a lane under active review looks abandoned by its
    worktree alone, and three were reported stranded while their reviews ran.
    """
    newest = 0.0
    candidates = [
        lane,
        lane / ".git",
        BUILD_ROOT / f"hylla-gate-lane-{lane.name.removeprefix(PREFIX)}",
    ]
    try:
        candidates.extend(c for c in lane.iterdir() if c.name != ".git")
    except OSError:
        pass
    for path in candidates:
        try:
            newest = max(newest, path.stat().st_mtime)
        except OSError:
            continue
    return (time.time() - newest) < seconds


def main() -> int:
    notes: list[str] = []

    unpushed = git("log", "--oneline", "origin/main..main")
    count = len([line for line in unpushed.splitlines() if line.strip()])
    if count:
        notes.append(f"{count} commit(s) on main exist only on this machine")

    dirty = lanes_with_uncommitted()
    if dirty:
        notes.append("work stranded in a lane: " + ", ".join(dirty))

    idle = spent_lanes_still_present()
    if idle:
        # Git cannot tell a lane awaiting its agent from one whose work landed:
        # both are clean and behind main. So this asks rather than asserts.
        notes.append(
            f"{len(idle)} clean lane(s) behind main — reap any whose work is done: "
            + ", ".join(idle)
        )

    junk = [
        line[3:]
        for line in git("status", "--porcelain").splitlines()
        if line.startswith("?? ") and line.lower().endswith(JUNK_SUFFIX)
    ]
    if junk:
        notes.append("development captures left in the tree: " + ", ".join(junk[:6]))

    if not notes:
        return 0
    print(
        json.dumps(
            {
                "hookSpecificOutput": {
                    "hookEventName": "Stop",
                    "additionalContext": "WAVE HYGIENE — "
                    + " · ".join(notes)
                    + ". The standing rule is checks, merge, delete the branch and its"
                    " worktree, push, the moment a unit is done.",
                }
            }
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
