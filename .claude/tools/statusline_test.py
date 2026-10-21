"""statusline must count what is stranded or left behind, say nothing when nothing is, and never
read a git failure as a clean tree.

Runs against a throwaway bare-root layout: a real git repository as `main/` beside the bare root's
own entries, and real worktrees as lanes. The real checkout is never read.
"""

import contextlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import statusline as sl  # noqa: E402

failures = []
OLD = time.time() - 2 * sl.IDLE_SECONDS


def fail(msg):
    failures.append(msg)


def git(*args, cwd):
    p = subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True)
    if p.returncode:
        raise AssertionError(f"git {args}: {p.stderr}")
    return p.stdout


def touch(path: Path, body: str = "x\n"):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(body)


def layout():
    """(bare root, main): a committed repo whose .gitignore hides every PNG, as the real one does,
    with origin/main at its tip, so nothing is unpushed."""
    bare = Path(tempfile.mkdtemp(prefix="statusline-"))
    main = bare / "main"
    main.mkdir()
    touch(main / ".gitignore", "*.png\n/target/\n/graphify-out/\n/.playwright-mcp/\n"
          "/.hylla/\n/Temp.md\n/notes/\n")
    touch(main / "README.md")
    # Tracked, so git lists an ignored file inside it by name rather than folding the dir.
    touch(main / "crates/a/lib.rs")
    git("init", "-q", "-b", "main", cwd=main)
    git("config", "user.email", "t@t", cwd=main)
    git("config", "user.name", "t", cwd=main)
    git("add", "-A", cwd=main)
    git("commit", "-q", "-m", "feat(x): one", cwd=main)
    git("update-ref", "refs/remotes/origin/main", "HEAD", cwd=main)
    (bare / "lanes").mkdir()
    return bare, main


def lane(main: Path, name: str, idle: bool) -> Path:
    path = main.parent / "lanes" / f"{sl.PREFIX}{name}"
    git("worktree", "add", "-q", "-b", f"{sl.BRANCH_PREFIX}{name}", str(path), cwd=main)
    if idle:
        age(path)
    return path


def age(path: Path):
    for p in [path, *path.iterdir()]:
        os.utime(p, (OLD, OLD))


def tree_junk():
    bare, main = layout()
    try:
        for rel in ("shot.png", "crates/a/deep.PNG", "Temp.md", ".playwright-mcp/page.yml",
                    "notes/n.txt"):
            touch(main / rel)
        for rel in ("target/debug/x", "graphify-out/graph.json", ".hylla/MACHINE.md"):
            touch(main / rel)
        got = set(sl.ignored_junk(main))
        want = {"shot.png", "crates/a/deep.PNG", "Temp.md", ".playwright-mcp/", "notes/"}
        if got != want:
            fail(f"ignored_junk: missed {sorted(want - got)}, falsely named {sorted(got - want)}")
    finally:
        shutil.rmtree(bare, True)


def image_inside_a_kept_ignored_dir():
    """git folds an ignored dir to one line, so reading only that line never sees an image in it."""
    bare, main = layout()
    try:
        touch(main / ".hylla/MACHINE.md")
        touch(main / ".hylla/probe/cap.png")
        got = sl.ignored_junk(main)
        if not any(p.rstrip("/").endswith("cap.png") for p in got):
            fail(f"ignored_junk missed an image inside the kept .hylla/ dir: {got}")
        if any(p.rstrip("/").endswith("MACHINE.md") for p in got):
            fail(f"ignored_junk named per-host state as junk: {got}")
        touch(main / ".gitignore", (main / ".gitignore").read_text() + "/crates/a/gen/\n")
        touch(main / "crates/a/gen/apple/icon.png")
        touch(main / "crates/a/node_modules/pkg/logo.png")
        touch(main / "crates/a/dist/logo.png")
        touch(main / "notes/shot.png")
        got = sl.ignored_junk(main)
        if "crates/a/gen/apple/icon.png" not in got:
            fail(f"ignored_junk missed an image in an ignored subtree: {got}")
        if any("node_modules" in p or "/dist/" in p for p in got):
            fail(f"ignored_junk named package or build output: {got}")
        if "notes/" not in got or "notes/shot.png" in got:
            fail(f"a junk dir must be named once, not also by its images: {got}")
    finally:
        shutil.rmtree(bare, True)


def test_runner_output_is_not_junk():
    bare, main = layout()
    try:
        touch(main / ".gitignore", (main / ".gitignore").read_text()
              + "test-results/\nplaywright-report/\n")
        touch(main / "crates/a/test-results/run-1/shot.png")
        touch(main / "crates/a/playwright-report/data/trace.png")
        touch(main / "crates/a/stray.png")
        got = sl.ignored_junk(main)
        if any("test-results" in p or "playwright-report" in p for p in got):
            fail(f"ignored_junk named test-runner output: {got}")
        if "crates/a/stray.png" not in got:
            fail(f"ignored_junk stopped naming a real capture beside test output: {got}")
    finally:
        shutil.rmtree(bare, True)


def bare_root_junk():
    """A stray in the bare root is junk, dot-files included; git's own entries and the layout's
    are not."""
    bare, main = layout()
    try:
        lanes = bare / "lanes"
        for name in ("HEAD", "config", "packed-refs", "cas-worktrees.lock", "cas-reap-live.json",
                     "CLAUDE.md", ".mcp.json"):
            touch(bare / name)
        for name in ("objects", "refs", "hooks", "worktrees", ".claude"):
            (bare / name).mkdir()
        for name in ("discussion.md", "capture.png", ".wave-hygiene-last"):
            touch(bare / name)
        got = sl.bare_junk(bare, sl.bare_layout(main, lanes))
        want = [".wave-hygiene-last", "capture.png", "discussion.md"]
        if got != want:
            fail(f"bare_junk named {got}, not {want}")
        if sl.bare_junk(bare / "absent", set()) != []:
            fail("bare_junk of a missing dir must report nothing, not crash")
    finally:
        shutil.rmtree(bare, True)


def lanes_are_judged_by_idleness():
    """An idle dirty lane is parked; a busy dirty lane is not. An idle clean lane behind main is
    to reap; one main has not moved past is not."""
    bare, main = layout()
    try:
        lanes = bare / "lanes"
        parked = lane(main, "parked", idle=False)
        touch(parked / "wip.rs")
        age(parked)
        busy = lane(main, "busy", idle=False)
        touch(busy / "wip.rs")
        spent = lane(main, "spent", idle=True)
        fresh = lane(main, "fresh", idle=True)
        # main moves past `spent` and `fresh` alike; `fresh` then gets main's tip, so main is not
        # past it.
        touch(main / "next.rs")
        git("add", "-A", cwd=main)
        git("commit", "-q", "-m", "feat(x): two", cwd=main)
        git("merge", "-q", "--ff-only", "main", cwd=fresh)
        age(spent)
        age(fresh)
        got = sl.lanes_with_uncommitted(lanes)
        if got != [f"{parked.name} (1 file(s))"]:
            fail(f"parked lanes: {got}")
        got = sl.spent_lanes_still_present(main, lanes)
        if got != [f"{sl.BRANCH_PREFIX}spent"]:
            fail(f"lanes to reap: {got}")
    finally:
        shutil.rmtree(bare, True)


def unlanded_lanes_are_counted():
    """A clean lane whose branch holds commits main lacks, with no standing lease or keep, is
    neither parked nor to reap, so it gets its own count: `N unlanded`. A leased one is not
    counted."""
    import worktrees
    bare, main = layout()
    try:
        for name in ("stranded", "leased"):
            path = lane(main, name, idle=False)
            touch(path / f"{name}.rs")
            git("add", "-A", cwd=path)
            git("commit", "-q", "-m", f"feat(x): {name}", cwd=path)
            age(path)
        worktrees.record_mint(str(main), "leased", "card-l")
        found = sl.collect(main, bare / "lanes")
        got = found.get("unlanded", [])
        if len(got) != 1 or not got[0].startswith(f"{sl.BRANCH_PREFIX}stranded:"):
            fail(f"unlanded lanes: {got}")
        if found["parked"] or found["to_reap"]:
            fail(f"control: a clean committed lane read as parked or to reap: {found}")
        if "1 unlanded" not in sl.summary(found):
            fail(f"the line does not say `1 unlanded`: {sl.summary(found)!r}")
    finally:
        shutil.rmtree(bare, True)


def summary_is_short_and_silent_when_clean():
    if sl.summary({"unpushed": [], "parked": [], "to_reap": [], "junk": []}) != "":
        fail("a clean state must print nothing")
    got = sl.summary({"unpushed": ["a", "b"], "parked": [], "to_reap": ["x"], "junk": ["j"]})
    if got != "hygiene: 2 unpushed · 1 lanes to reap · 1 junk files":
        fail(f"summary: {got!r}")
    text = sl.details({"junk": [f"j{i:02}" for i in range(sl.SHOWN + 3)]})
    if "j00" not in text or "(+3 more)" not in text or f"j{sl.SHOWN:02}" in text:
        fail(f"details must show {sl.SHOWN} and count the rest: {text}")


def a_large_fseventsd_is_on_the_line_with_its_fix():
    """The scan reads fseventsd's memory; over the limit the line carries the warning verbatim."""
    warn = "fseventsd uses 15.0 GiB (over 2): `sudo killall fseventsd` frees it; his call"
    bare, main = layout()

    def unreadable():
        raise sl.ReapError("ps: unreadable")
    try:
        found = sl.collect(main, bare / "lanes", fseventsd=lambda: warn)
        if found.get("warnings") != [warn]:
            fail(f"the scan did not carry the fseventsd warning: {found}")
        if warn not in sl.summary(found) or warn not in sl.details(found):
            fail(f"the line or the details lack it: {sl.summary(found)!r}")
        quiet = sl.collect(main, bare / "lanes", fseventsd=lambda: None)
        if quiet.get("warnings") or sl.summary(quiet) != "":
            fail(f"control: a small fseventsd still shows: {quiet}")
        broken = sl.collect(main, bare / "lanes", fseventsd=unreadable)
        if not any("fseventsd unreadable" in w for w in broken.get("warnings", [])):
            fail(f"an unreadable fseventsd must say so, never read as small: {broken}")
    finally:
        shutil.rmtree(bare, True)


def run_main(*argv: str, stdin: bytes = b"") -> tuple[int, str]:
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        code = sl.main(["statusline.py", *argv], stdin)
    return code, out.getvalue()


class Spawns:
    """Stands in for the detached refresh inside main(): records each request and, when `run`,
    does the refresh in-process so the next render can be checked."""

    def __init__(self, run: bool = True):
        self.calls, self.run = 0, run

    def __call__(self, repo, lanes, cache):
        self.calls += 1
        if self.run:
            sl.refresh(repo, lanes, cache, time.time())


@contextlib.contextmanager
def pointed_at(main: Path, personal: Path, cache: Path, spawns: Spawns | None = None):
    saved = (sl.REPO, sl.LANES, sl.CACHE, sl.PERSONAL_LINE, sl.spawn_refresh)
    sl.REPO, sl.LANES = main, main.parent / "lanes"
    sl.CACHE, sl.PERSONAL_LINE = cache, personal
    sl.spawn_refresh = spawns or Spawns()
    try:
        yield sl.spawn_refresh
    finally:
        sl.REPO, sl.LANES, sl.CACHE, sl.PERSONAL_LINE, sl.spawn_refresh = saved


def age_cache(cache: Path, seconds: float):
    saved = json.loads(cache.read_text())
    saved["at"] -= seconds
    cache.write_text(json.dumps(saved))


def main_end_to_end():
    """Through main(): ONE line, his line then the count; nothing when clean; the render shows the
    cache and only asks for a refresh, so a new state shows on the render AFTER the refresh."""
    bare, main = layout()
    # Outside the bare root, where the junk count would see them.
    side = Path(tempfile.mkdtemp(prefix="statusline-side-"))
    try:
        personal, cache = side / "personal.sh", side / "cache.json"
        with pointed_at(main, side / "absent.sh", cache) as spawns:
            code, out = run_main()
            if code or out != "hygiene: counting\n" or spawns.calls != 1:
                fail(f"no cache must say counting and ask once: {code} {out!r} {spawns.calls}")
            code, out = run_main()
            if code or out.strip():
                fail(f"a clean layout with no personal line must print nothing: {code} {out!r}")
        touch(personal, "cat\n")
        touch(main / "cap.png")
        touch(bare / "scratch.py")
        touch(main / "feat.rs")
        git("add", "feat.rs", cwd=main)
        git("commit", "-q", "-m", "feat(x): local", cwd=main)
        age_cache(cache, sl.CACHE_SECONDS + 1)
        with pointed_at(main, personal, cache) as spawns:
            _, stale = run_main(stdin=b"MY\nLINE")
            if stale != "MY LINE\n" or spawns.calls != 1:
                fail(f"a stale cache shows the old count and asks once: {stale!r} {spawns.calls}")
            code, out = run_main(stdin=b"MY\nLINE")
            if code or out != "MY LINE  hygiene: 1 unpushed · 2 junk files\n":
                fail(f"the line must be ONE row, his line then the count: {code} {out!r}")
            os.remove(bare / "scratch.py")
            _, again = run_main(stdin=b"MY\nLINE")
            if again != out or spawns.calls != 1:
                fail(f"inside the cache window: the cached count, no refresh: {again!r}")
            code, text = run_main("--details")
            if code or "cap.png" not in text or "feat(x): local" not in text:
                fail(f"--details must name each finding: {code} {text!r}")
            with contextlib.redirect_stderr(io.StringIO()):
                refused = run_main("--bogus")[0]
            if refused != 2:
                fail("an unknown argument must be refused")
    finally:
        shutil.rmtree(bare, True)
        shutil.rmtree(side, True)


def the_render_never_runs_git():
    """However slow the scan, the render reads the cache: it must not call collect at all."""
    bare, main = layout()
    side = Path(tempfile.mkdtemp(prefix="statusline-side-"))
    real = sl.collect
    try:
        cache = side / "cache.json"
        sl.refresh(main, bare / "lanes", cache, time.time() - sl.CACHE_SECONDS - 1)

        def forbidden(*_):
            raise AssertionError("the render ran the git scan")

        sl.collect = forbidden
        with pointed_at(main, side / "absent.sh", cache, Spawns(run=False)) as spawns:
            started = time.monotonic()
            code, out = run_main()
            took = time.monotonic() - started
        if code or out.strip() or spawns.calls != 1:
            fail(f"a stale clean cache renders clean and asks once: {code} {out!r} {spawns.calls}")
        if took >= 0.2:
            fail(f"the render took {took:.3f}s; the bar is 200 ms")
    except AssertionError as e:
        fail(str(e))
    finally:
        sl.collect = real
        shutil.rmtree(bare, True)
        shutil.rmtree(side, True)


def the_detached_refresh_writes_the_cache_once():
    """The real spawn: a separate process writes the cache; a held lock makes a second refresh
    stand aside instead of scanning twice."""
    bare, main = layout()
    side = Path(tempfile.mkdtemp(prefix="statusline-side-"))
    try:
        cache, lanes = side / "cache.json", bare / "lanes"
        touch(main / "cap.png")
        sl.spawn_refresh(main, lanes, cache)
        deadline = time.monotonic() + 30
        while sl.read_cache(main, cache) is None and time.monotonic() < deadline:
            time.sleep(0.05)
        saved = sl.read_cache(main, cache)
        if not saved or saved.get("found", {}).get("junk") != ["cap.png"]:
            fail(f"the detached refresh did not write the count: {saved}")
        with open(sl.lock_for(cache), "a") as held:
            sl.fcntl.flock(held, sl.fcntl.LOCK_EX | sl.fcntl.LOCK_NB)
            if not sl.refresh_running(cache):
                fail("a held lock must read as a refresh in progress")
            if sl.refresh_once(main, lanes, cache):
                fail("a second refresh ran while the lock was held")
        if sl.refresh_running(cache):
            fail("a released lock must not read as a refresh in progress")
    finally:
        shutil.rmtree(bare, True)
        shutil.rmtree(side, True)


def evidence_is_not_junk():
    """Card attachments are copied to .hylla/evidence/ on purpose; a capture elsewhere in .hylla/
    is still junk."""
    bare, main = layout()
    try:
        touch(main / ".hylla/evidence/card-1/shot.png")
        touch(main / ".hylla/stray.png")
        got = sl.ignored_junk(main)
        if any("evidence" in p for p in got):
            fail(f"ignored_junk counted kept evidence: {got}")
        if ".hylla/stray.png" not in got:
            fail(f"excluding evidence must not hide other captures: {got}")
    finally:
        shutil.rmtree(bare, True)


def an_old_count_says_how_old():
    bare, main = layout()
    side = Path(tempfile.mkdtemp(prefix="statusline-side-"))
    try:
        cache = side / "cache.json"
        sl.refresh(main, bare / "lanes", cache, time.time() - 10 * 60)
        got = sl.hygiene(main, bare / "lanes", cache, time.time(), Spawns(run=False))
        if got != "hygiene: clean (10m old)":
            fail(f"a count past STALE_SECONDS must carry its age, never read as current: {got!r}")
    finally:
        shutil.rmtree(bare, True)
        shutil.rmtree(side, True)


def an_unnamed_main_checkout_says_so_and_keeps_his_line():
    """A main checkout git cannot name blanks neither part: his own line stays, and the count says
    why it is unknown. Which checkout a lane's copy names is `worktrees_test`'s ONE MAIN CHECKOUT."""
    side = Path(tempfile.mkdtemp(prefix="statusline-side-"))
    try:
        personal = side / "line.sh"
        personal.write_text("echo his-line\n")
        saved = sl.REPO_ERROR
        sl.REPO_ERROR = "no single worktree holds refs/heads/main"
        try:
            with pointed_at(side, personal, side / "cache.json") as spawns:
                code, out = run_main()
                details = run_main("--details")
        finally:
            sl.REPO_ERROR = saved
        want = "his-line  hygiene unknown: main checkout: no single worktree holds refs/heads/main"
        if code or out.strip() != want or spawns.calls:
            fail(f"an unnamed main checkout rendered {code} {out!r}, refreshes {spawns.calls}")
        if details[0] != 1 or "main checkout" not in details[1]:
            fail(f"--details with an unnamed main checkout: {details}")
    finally:
        shutil.rmtree(side, True)


def a_cache_for_another_repo_is_not_read():
    bare, main = layout()
    side = Path(tempfile.mkdtemp(prefix="statusline-side-"))
    try:
        cache = side / "cache.json"
        cache.write_text(json.dumps({"repo": "/elsewhere", "at": time.time(),
                                     "found": {"junk": ["not-ours"]}}))
        spawns = Spawns(run=False)
        got = sl.hygiene(main, bare / "lanes", cache, time.time(), spawns)
        if got != "hygiene: counting" or spawns.calls != 1:
            fail(f"read another repo's cached result: {got!r} {spawns.calls}")
    finally:
        shutil.rmtree(bare, True)
        shutil.rmtree(side, True)


def a_git_failure_is_never_a_clean_line():
    bare = Path(tempfile.mkdtemp(prefix="statusline-norepo-"))
    try:
        (bare / "main").mkdir()
        with pointed_at(bare / "main", bare / "absent.sh", bare / "cache.json"):
            run_main()
            code, out = run_main()
        if code or not out.startswith("hygiene unknown: git "):
            fail(f"a git failure must say so, never print a clean line: {code} {out!r}")
    finally:
        shutil.rmtree(bare, True)


def a_multi_line_git_error_renders_one_row():
    """git's stderr can run to several lines; the cached error, the render and --details must each
    hold it on ONE line, or the status line spills over rows."""
    bare = Path(tempfile.mkdtemp(prefix="statusline-multiline-"))
    real = sl.collect
    error = "git log in main: fatal: bad revision\n  hint: one\n\nhint: two\t end"
    try:
        (bare / "main").mkdir()
        cache = bare / "cache.json"

        def failing(*_):
            raise sl.GitError(error)

        sl.collect = failing
        with pointed_at(bare / "main", bare / "absent.sh", cache):
            run_main()
            cached = json.loads(cache.read_text()).get("error", "")
            if "\n" in cached or "\t" in cached or "  " in cached:
                fail(f"the cached error must be one line: {cached!r}")
            code, out = run_main()
            if code or out.count("\n") != 1 or not out.startswith("hygiene unknown: git log"):
                fail(f"a multi-line git error must render exactly one row: {code} {out!r}")
            # A cache written before the fold still renders one row.
            cache.write_text(json.dumps({"repo": str(bare / "main"), "at": time.time(),
                                         "error": error}))
            code, out = run_main()
            if code or out.count("\n") != 1:
                fail(f"an old multi-line cached error must render one row: {code} {out!r}")
            code, out = run_main("--details")
            if code != 1 or out.count("\n") != 1:
                fail(f"--details must print a multi-line error on one row: {code} {out!r}")
    finally:
        sl.collect = real
        shutil.rmtree(bare, True)


def a_failing_personal_line_is_named():
    bare = Path(tempfile.mkdtemp(prefix="statusline-personal-"))
    try:
        script = bare / "personal.sh"
        touch(script, "exit 3\n")
        got = sl.personal_line(script, b"")
        if got != "personal.sh exited 3":
            fail(f"a failing personal line must be named: {got!r}")
        if sl.personal_line(bare / "absent.sh", b"") != "":
            fail("an absent personal line must print nothing")
    finally:
        shutil.rmtree(bare, True)


def an_old_python3_still_renders_the_line():
    old = Path("/usr/bin/python3")
    if not old.is_file():
        print("SKIP an_old_python3_still_renders_the_line: no /usr/bin/python3")
        return
    version = subprocess.run([str(old), "-c", "import sys; print(sys.version_info >= (3, 11))"],
                             capture_output=True, text=True, check=False).stdout.strip()
    if version != "False":
        print("SKIP an_old_python3_still_renders_the_line: /usr/bin/python3 is not older than 3.11")
        return
    env = {k: v for k, v in os.environ.items() if k != "STATUSLINE_REEXEC"}
    run = subprocess.run([str(old), "-B", str(Path(sl.__file__).resolve()), "--help"],
                         capture_output=True, text=True, env=env, check=False, timeout=30)
    if "Traceback" in run.stderr:
        fail(f"an old python3 must re-run under a new one, not crash: {run.stderr[-300:]!r}")


def main():
    # This machine's fseventsd is not the suite's state: an exact line would change with it. Its
    # own case hands `collect` a reader; the detached refresh's case checks only the junk count.
    sl.fseventsd_now = lambda: None
    for case in (an_old_python3_still_renders_the_line,tree_junk, image_inside_a_kept_ignored_dir, test_runner_output_is_not_junk,
                 bare_root_junk, lanes_are_judged_by_idleness, unlanded_lanes_are_counted,
                 summary_is_short_and_silent_when_clean, a_large_fseventsd_is_on_the_line_with_its_fix,
                 main_end_to_end,
                 the_render_never_runs_git, the_detached_refresh_writes_the_cache_once,
                 evidence_is_not_junk, an_old_count_says_how_old,
                 an_unnamed_main_checkout_says_so_and_keeps_his_line,
                 a_cache_for_another_repo_is_not_read, a_git_failure_is_never_a_clean_line,
                 a_multi_line_git_error_renders_one_row, a_failing_personal_line_is_named):
        try:
            case()
        except Exception as e:  # noqa: BLE001 - a crashing case is a failure, never a skip
            fail(f"{case.__name__} crashed: {type(e).__name__}: {e}")
    for f in failures:
        print(f)
    print(f"statusline: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
