"""The Claude Code status line: the developer's own line and a short hygiene count, on ONE line.

The hygiene part names what a human would otherwise have to notice: commits on main that exist
only on this machine, lanes whose committed work main lacks and nobody accounts for (no standing
lease or keep, `worktrees.unlanded`), lanes left idle with uncommitted work, clean lanes behind
main that may be spent, and junk left in the tree or the bare root. It says nothing when all are
zero.

A status line runs locally and costs no tokens, which is why this is not a prompt hook: a hook's
context is read by the model on every prompt. `--details` prints the full lists for a person or
an agent who wants them.

A project `statusLine` replaces the user's own, so the developer's line (when he has one) is run
with the same input and the count is appended to it.

The git reads take over a second on this tree and the line must render in well under 200 ms, so
the line NEVER runs them: it prints the last cached count and, when that count is older than
CACHE_SECONDS, starts a detached `--refresh` that rewrites the cache for the next render. Its one
git command is `git worktree list`, which names the main checkout (`REPO`).
"""

import fcntl
import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

# The tools need 3.11 and `python3` can resolve to macOS's 3.9, which blanks the whole line, the
# developer's own part included. Re-run under the interpreter the guards use.
if sys.version_info < (3, 11) and not os.environ.get("STATUSLINE_REEXEC"):
    sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "hooks"))
    from fail_closed import guard_interpreter  # noqa: E402

    newer = guard_interpreter()
    if newer:
        os.environ["STATUSLINE_REEXEC"] = "1"
        os.execv(newer, [newer, "-B", __file__] + sys.argv[1:])

sys.path.insert(0, str(Path(__file__).resolve().parent))
# ONE source of truth for lane naming — see the note in land.py.
from reap import (REGISTRY_NAME, WORKTREES_LOCK, ReapError, fseventsd_rss_bytes,  # noqa: E402
                  fseventsd_warning, scratch_root)
from worktrees import BRANCH_PREFIX, BUILD_DIRS, PREFIX  # noqa: E402
import worktrees  # noqa: E402


def one_line(text: str) -> str:
    """git's stderr can run to several lines; the status line must stay one row."""
    return " ".join(text.split())


# The main checkout as git records it, so a lane's copy counts for main. One `git worktree list`
# (about 30 ms, measured here), the only git a render runs. Unreadable, the line says so in place
# of the count and keeps the developer's own part.
try:
    REPO = Path(worktrees.primary_checkout(Path(__file__).resolve().parents[2]))
    LANES = Path(worktrees.lanes_root(str(REPO)))
    REPO_ERROR = None
except (worktrees.WorktreeError, OSError) as _e:
    # Nothing counts lanes without a main checkout, so there is no lanes folder to name.
    REPO, REPO_ERROR, LANES = Path(__file__).resolve().parents[2], one_line(str(_e)), None


def build_root() -> Path | None:
    """The declared build-scratch root, or None when this machine declares none: a lane's build
    dir is then simply not one of the signals `_touched_within` reads."""
    try:
        return Path(scratch_root())
    except ReapError:
        return None
PERSONAL_LINE = Path.home() / ".claude" / "statusline-command.sh"
JUNK_SUFFIX = (".png", ".jpeg", ".jpg", ".gif", ".webp")
# Ignored top-level entries of main/ that belong there: build output, and per-host state the
# layout needs (`.hylla/MACHINE.md`, the downloaded native libs in `vendor/`).
MAIN_EXPECTED = BUILD_DIRS | {".hylla", "vendor", ".DS_Store"}
# Dirs whose images are a package's assets, a bundler's output, or a test runner's output, never a
# capture someone left.
IMAGE_OWNERS = BUILD_DIRS | {"dist", "dist-mobile", "test-results", "playwright-report"}
# A bare repository's own entries. `gk` is a git client's per-repository state.
GIT_DIR_NAMES = frozenset({"HEAD", "config", "description", "hooks", "info", "objects", "refs",
                           "packed-refs", "logs", "index", "COMMIT_EDITMSG", "FETCH_HEAD",
                           "ORIG_HEAD", "worktrees", "gk"})
# Shown per list in --details; the rest is counted, never dropped silently.
SHOWN = 8
# A lane an agent holds keeps getting touched. Below this, assume it is live.
IDLE_SECONDS = 45 * 60
# Card attachments are copied here so they outlive their lane: kept on purpose, never junk.
EVIDENCE = ".hylla/evidence"
# A cached count older than this starts a background refresh. The `refreshInterval` in
# settings.json is LONGER, so each timed render finds the cache stale and asks for a new count;
# the render itself still only reads the file.
CACHE_SECONDS = 25
CACHE = Path(tempfile.gettempdir()) / "hylla-statusline-cache.json"
# Held by the one running refresh, so a burst of renders starts one scan, not one each.
REFRESH_LOCK = CACHE.with_suffix(".lock")
GIT_TIMEOUT = 20
# His line runs in the foreground; past this it is cut off and named rather than stall the render.
PERSONAL_TIMEOUT = 1


class GitError(Exception):
    pass


def git(*args: str, cwd: Path = REPO) -> str:
    """A failed read raises: a git error read as "nothing found" would blank the line over real
    work."""
    try:
        p = subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True,
                           timeout=GIT_TIMEOUT)
    except (OSError, subprocess.TimeoutExpired) as e:
        raise GitError(f"git {args[0]}: {e}") from e
    if p.returncode:
        raise GitError(f"git {args[0]} in {cwd.name}: {p.stderr.strip() or p.returncode}")
    return p.stdout.strip()


def lanes_with_uncommitted(lanes: Path) -> list[str]:
    """Uncommitted work in a lane is NORMAL while its agent is building.

    It only matters once nobody is touching it — that is work nobody will
    come back for. Flagging a live lane trains the reader to ignore this.
    """
    out = []
    if not lanes.is_dir():
        return out
    for lane in sorted(lanes.glob(f"{PREFIX}*")):
        if not (lane / ".git").exists():
            continue
        if _touched_within(lane, IDLE_SECONDS):
            continue
        dirty = [line for line in git("status", "--porcelain", cwd=lane).splitlines()
                 if line.strip()]
        if dirty:
            out.append(f"{lane.name} ({len(dirty)} file(s))")
    return out


def spent_lanes_still_present(repo: Path, lanes: Path) -> list[str]:
    """A lane is spent when its work has landed and nothing is left in it.

    A lane cut at main's tip is an ancestor of main too, so "merged" alone
    flags live work. What separates the two is that main has moved PAST a
    spent lane — the merge that took its work is a commit the lane lacks.
    """
    merged = {
        line.strip().lstrip("+* ").strip()
        for line in git("branch", "--merged", "main", cwd=repo).splitlines()
        if BRANCH_PREFIX in line
    }
    out = []
    for branch in sorted(merged):
        lane = lanes / f"{PREFIX}{branch.removeprefix(BRANCH_PREFIX)}"
        if not lane.is_dir():
            continue
        behind = git("rev-list", "--count", f"{branch}..main", cwd=repo)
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
    signal available. The build directory counts too: a reviewer re-running
    the builder's commands writes the lane's target dir, not its worktree.
    """
    newest = 0.0
    candidates = [lane, lane / ".git"]
    root = build_root()
    if root is not None:
        candidates.append(root / f"hylla-gate-lane-{lane.name.removeprefix(PREFIX)}")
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


def untracked_images(repo: Path) -> list[str]:
    return [line[3:] for line in git("status", "--porcelain", cwd=repo).splitlines()
            if line.startswith("?? ") and line.lower().endswith(JUNK_SUFFIX)]


def ignored_junk(repo: Path) -> list[str]:
    """What `.gitignore` hides that nobody meant to keep: any top-level entry of the tree that is
    not in MAIN_EXPECTED, and an image anywhere, INSIDE an ignored dir too (`*.png` is ignored
    repo-wide, so a capture never shows as untracked, and `git status` folds an ignored dir into one
    line). Images under IMAGE_OWNERS are package or build output, and images under EVIDENCE are
    kept on purpose; neither is named."""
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
                 *(f":(icase)*{s}" for s in JUNK_SUFFIX), f":(exclude){EVIDENCE}", cwd=repo)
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


def bare_layout(repo: Path, lanes: Path) -> set[str]:
    """What the orchestration layout keeps in the bare root beside git's own entries."""
    return {repo.name, lanes.name, ".claude", "CLAUDE.md", ".mcp.json", ".DS_Store",
            REGISTRY_NAME, REGISTRY_NAME + ".lock", WORKTREES_LOCK}


def unlanded_lanes(repo: Path) -> list[str]:
    """Lanes holding commits main lacks with no standing lease or keep (`worktrees.unlanded`). A
    clean committed lane is neither parked nor to reap, so without this it shows nowhere."""
    try:
        return [worktrees.describe(it) for it in worktrees.unaccounted(str(repo))]
    except (worktrees.WorktreeError, OSError) as e:
        raise GitError(f"unlanded lanes: {e}") from e


def fseventsd_now() -> str | None:
    """fseventsd's warning as the hourly sweep prints it, or None under the limit."""
    return fseventsd_warning(fseventsd_rss_bytes())


def collect(repo: Path, lanes: Path, fseventsd=None) -> dict[str, list[str]]:
    """Every count; `fseventsd` reads its warning, `fseventsd_now` when not given."""
    fseventsd = fseventsd or fseventsd_now
    unpushed = [line for line in git("log", "--oneline", "origin/main..main", cwd=repo).splitlines()
                if line.strip()]
    junk = (untracked_images(repo) + ignored_junk(repo)
            + [f"{repo.parent.name}/{n}" for n in bare_junk(repo.parent, bare_layout(repo, lanes))])
    # Read, never acted on: the fix needs sudo and is his. Unreadable is said, never read as small.
    try:
        warning = fseventsd()
    except (ReapError, OSError, subprocess.TimeoutExpired) as e:
        warning = f"fseventsd unreadable: {one_line(str(e))}"
    return {
        "unpushed": unpushed,
        "unlanded": unlanded_lanes(repo),
        "parked": lanes_with_uncommitted(lanes),
        "to_reap": spent_lanes_still_present(repo, lanes),
        "junk": junk,
        "warnings": [warning] if warning else [],
    }


# (key, label) in the order the line reads. Plain words, one idea per item.
LABELS = (("unpushed", "unpushed"), ("unlanded", "unlanded"), ("parked", "parked lanes"),
          ("to_reap", "lanes to reap"), ("junk", "junk files"))


def summary(found: dict[str, list[str]]) -> str:
    parts = [f"{len(found[k])} {label}" for k, label in LABELS if found.get(k)]
    # A warning is one sentence that names its fix, so it is shown whole, not counted.
    parts += found.get("warnings") or []
    return "hygiene: " + " · ".join(parts) if parts else ""


def details(found: dict[str, list[str]]) -> str:
    lines = list(found.get("warnings") or [])
    for key, label in LABELS:
        items = found.get(key, [])
        if not items:
            continue
        more = len(items) - SHOWN
        lines.append(f"{len(items)} {label}:")
        lines.extend(f"  {i}" for i in items[:SHOWN])
        if more > 0:
            lines.append(f"  (+{more} more)")
    return "\n".join(lines) or "hygiene: nothing to report"


# A count this old means refreshes are not landing; it is shown with its age, never as current.
STALE_SECONDS = 300


def lock_for(cache: Path) -> Path:
    return cache.with_suffix(".lock")


def refresh(repo: Path, lanes: Path, cache: Path, now: float) -> dict:
    """Run the scan and write the cache. A failed scan is cached as the error, never as a clean
    count, because a blank line reads as "nothing to do"."""
    try:
        entry = {"repo": str(repo), "at": now, "found": collect(repo, lanes)}
    except GitError as e:
        entry = {"repo": str(repo), "at": now, "error": one_line(str(e))}
    tmp = cache.with_suffix(f".{os.getpid()}.tmp")
    tmp.write_text(json.dumps(entry))
    os.replace(tmp, cache)
    return entry


def refresh_once(repo: Path, lanes: Path, cache: Path) -> bool:
    """`refresh` unless another one holds the lock. False when it stood aside."""
    with open(lock_for(cache), "a") as held:
        try:
            fcntl.flock(held, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            return False
        refresh(repo, lanes, cache, time.time())
        return True


def refresh_running(cache: Path) -> bool:
    try:
        with open(lock_for(cache), "a") as probe:
            fcntl.flock(probe, fcntl.LOCK_EX | fcntl.LOCK_NB)
            return False
    except BlockingIOError:
        return True


def spawn_refresh(repo: Path, lanes: Path, cache: Path) -> None:
    """Detached, in its own session, so the render returns at once and Claude Code cancelling a
    slow render cannot take the scan down with it."""
    subprocess.Popen([sys.executable, "-B", str(Path(__file__).resolve()), "--refresh",
                      str(repo), str(lanes), str(cache)],
                     stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                     stderr=subprocess.DEVNULL, start_new_session=True, close_fds=True)


def read_cache(repo: Path, cache: Path) -> dict | None:
    try:
        saved = json.loads(cache.read_text())
        if saved.get("repo") == str(repo) and isinstance(saved["at"], (int, float)):
            return saved
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        pass
    return None


def hygiene(repo: Path, lanes: Path, cache: Path, now: float, spawn=None) -> str:
    """The count from the cache alone; a stale or missing cache asks for a background refresh.

    Never runs git, so the render costs one file read whatever the tree's size.
    """
    spawn = spawn or spawn_refresh
    saved = read_cache(repo, cache)
    age = now - saved["at"] if saved else None
    if age is None or not 0 <= age < CACHE_SECONDS:
        try:
            if not refresh_running(cache):
                spawn(repo, lanes, cache)
        except OSError as e:
            return f"hygiene refresh failed: {e}"
    if saved is None:
        return "hygiene: counting"
    if "error" in saved:
        return f"hygiene unknown: {one_line(str(saved['error']))}"
    text = summary(saved.get("found") or {})
    if age is not None and age >= STALE_SECONDS:
        text = f"{text or 'hygiene: clean'} ({int(age // 60)}m old)"
    return text


def personal_line(script: Path, stdin: bytes) -> str:
    """His own line, folded to one line so the whole status line stays one row."""
    if not script.is_file():
        return ""
    try:
        p = subprocess.run(["bash", str(script)], input=stdin, capture_output=True,
                           timeout=PERSONAL_TIMEOUT)
    except (OSError, subprocess.TimeoutExpired) as e:
        return f"{script.name} failed: {type(e).__name__}"
    if p.returncode:
        return f"{script.name} exited {p.returncode}"
    return " ".join(p.stdout.decode(errors="replace").split("\n")).strip()


def render(stdin: bytes, now: float, spawn=None) -> str:
    count = (f"hygiene unknown: main checkout: {REPO_ERROR}" if REPO_ERROR
             else hygiene(REPO, LANES, CACHE, now, spawn))
    parts = (personal_line(PERSONAL_LINE, stdin), count)
    return "  ".join(p for p in parts if p)


def main(argv: list[str], stdin: bytes) -> int:
    if argv[1:] == ["--details"]:
        if REPO_ERROR:
            print(f"hygiene unknown: main checkout: {REPO_ERROR}")
            return 1
        try:
            print(details(collect(REPO, LANES)))
        except GitError as e:
            print(f"hygiene unknown: {one_line(str(e))}")
            return 1
        return 0
    if len(argv) == 5 and argv[1] == "--refresh":
        refresh_once(*(Path(a) for a in argv[2:]))
        return 0
    if argv[1:]:
        print("usage: statusline.py [--details | --refresh REPO LANES CACHE]", file=sys.stderr)
        return 2
    line = render(stdin, time.time())
    if line:
        print(line)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv, sys.stdin.buffer.read() if not sys.stdin.isatty() else b""))
