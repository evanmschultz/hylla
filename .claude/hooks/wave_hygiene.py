"""Report wave hygiene the orchestrator is supposed to keep, when the developer speaks.

His standing rule is one sequence per finished unit: checks, merge, delete the dead
branch AND its worktree, push — immediately, never batched. Everything here is a
state a human would otherwise have to notice: work stranded in a lane, a branch
whose worktree is gone, commits that exist in one place only, development junk
left in the tree (ignored files included, since `.gitignore` hides every PNG) and
in the bare root beside it.

Reports, never blocks. Wired to UserPromptSubmit, NEVER Stop: context emitted on
Stop re-prompts the model, and because it is not a `decision: block` the documented
eight-block loop cap never engages, so the report re-invokes the session forever
with nobody there. It speaks only when the report differs from the last one it
gave: the same paragraph on every prompt costs tokens and tells nobody anything.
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
from reap import REGISTRY_NAME, WORKTREES_LOCK  # noqa: E402
from worktrees import BRANCH_PREFIX, BUILD_DIRS, PREFIX  # noqa: E402

LANES = REPO.parent / "lanes"
BUILD_ROOT = Path("/Volumes/HyllaBuild")
JUNK_SUFFIX = (".png", ".jpeg", ".jpg", ".gif", ".webp")
# Ignored top-level entries of main/ that belong there: build output, and per-host state the
# layout needs (`.hylla/MACHINE.md`, the downloaded native libs in `vendor/`).
MAIN_EXPECTED = BUILD_DIRS | {".hylla", "vendor", ".DS_Store"}
# Dirs whose images are a package's assets, a bundler's output, or a test runner's output, never a
# capture someone left. Playwright's run dirs are rotated by its own config, so naming them made the
# report change on every e2e run and speak on every prompt.
IMAGE_OWNERS = BUILD_DIRS | {"dist", "dist-mobile", "test-results", "playwright-report"}
# A bare repository's own entries. `gk` is a git client's per-repository state.
GIT_DIR_NAMES = frozenset({"HEAD", "config", "description", "hooks", "info", "objects", "refs",
                           "packed-refs", "logs", "index", "COMMIT_EDITMSG", "FETCH_HEAD",
                           "ORIG_HEAD", "worktrees", "gk"})
# Shown per report; the rest is counted, never dropped silently.
SHOWN = 8
# A lane an agent holds keeps getting touched. Below this, assume it is live.
IDLE_SECONDS = 45 * 60
# The bare root: untracked, and shared by every worktree's session, so a report already
# given is not repeated just because the next prompt came from a different lane.
LAST_REPORT = REPO.parent / ".wave-hygiene-last"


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


def ignored_junk(repo: Path) -> list[str]:
    """What `.gitignore` hides that nobody meant to keep: any top-level entry of the tree that is
    not in MAIN_EXPECTED, and an image anywhere, INSIDE an ignored dir too (`*.png` is ignored
    repo-wide, so a capture never shows as untracked, and `git status` folds an ignored dir into one
    line, which hid `.hylla/`'s evidence captures). Images under IMAGE_OWNERS are package or build
    output and are not named."""
    out = []
    for line in git("status", "--porcelain", "--ignored", cwd=repo).splitlines():
        if not line.startswith("!! "):
            continue
        path = line[3:]
        name = path.rstrip("/")
        if "/" not in name and name not in MAIN_EXPECTED and not name.lower().endswith(JUNK_SUFFIX):
            out.append(path)
    junk_dirs = {p.rstrip("/") for p in out if p.endswith("/")}
    images = git("ls-files", "-z", "--others", "--ignored", "--exclude-standard", "--",
                 *(f":(icase)*{s}" for s in JUNK_SUFFIX), cwd=repo)
    for path in images.split("\0"):
        parts = path.split("/")
        if not path or parts[0] in junk_dirs or IMAGE_OWNERS.intersection(parts[:-1]):
            continue
        out.append(path)
    return out


def bare_junk(bare: Path, keep: set[str]) -> list[str]:
    """Entries of the bare root that are neither git's own nor in `keep`, the layout's."""
    try:
        names = sorted(p.name for p in bare.iterdir())
    except OSError:
        return []
    return [n for n in names if n not in GIT_DIR_NAMES and n not in keep]


def bare_layout(repo: Path, lanes: Path, last_report: Path) -> set[str]:
    """What the orchestration layout keeps in the bare root beside git's own entries."""
    return {repo.name, lanes.name, last_report.name, ".claude", "CLAUDE.md", ".mcp.json",
            ".DS_Store", REGISTRY_NAME, REGISTRY_NAME + ".lock", WORKTREES_LOCK}


def _shown(items: list[str]) -> str:
    more = len(items) - SHOWN
    return ", ".join(items[:SHOWN]) + (f" (+{more} more)" if more > 0 else "")


def main() -> int:
    notes: list[str] = []

    unpushed = git("log", "--oneline", "origin/main..main")
    count = len([line for line in unpushed.splitlines() if line.strip()])
    if count:
        notes.append(f"{count} commit(s) on main exist only on this machine")

    dirty = lanes_with_uncommitted()
    if dirty:
        notes.append(
            f"{len(dirty)} parked lane(s), idle, holding unlanded work: " + ", ".join(dirty)
        )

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
        notes.append("development captures left in the tree: " + _shown(junk))

    hidden = ignored_junk(REPO)
    if hidden:
        notes.append(f"ignored junk in {REPO.name}/ (git status hides it): " + _shown(hidden))

    stray = bare_junk(REPO.parent, bare_layout(REPO, LANES, LAST_REPORT))
    if stray:
        notes.append("stray files in the bare root: " + _shown(stray))

    report = " · ".join(notes)
    if not _changed_since_last(report):
        return 0
    if not notes:
        return 0
    print(
        json.dumps(
            {
                "hookSpecificOutput": {
                    "hookEventName": "UserPromptSubmit",
                    "additionalContext": "WAVE HYGIENE — "
                    + report
                    + ". The standing rule is checks, merge, delete the branch and its"
                    " worktree, push, the moment a unit is done.",
                }
            }
        )
    )
    return 0


def _changed_since_last(report: str) -> bool:
    """Record this report and say whether it differs from the last one.

    An empty report is recorded too, so a state that clears and later recurs is
    reported again. An unreadable or unwritable record SPEAKS: repeating a reminder
    costs a paragraph, while swallowing a new one hides stranded work.
    """
    try:
        previous = LAST_REPORT.read_text()
    except OSError:
        previous = None
    try:
        LAST_REPORT.write_text(report)
    except OSError:
        return True
    return previous != report


if __name__ == "__main__":
    sys.exit(main())
