"""wave_hygiene must name ignored junk in the tree and stray files in the bare root, and nothing else.

Runs against a throwaway bare-root layout: a real git repository as `main/` beside the bare root's
own entries. The real checkout is never read.
"""

import contextlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import wave_hygiene as wh  # noqa: E402

failures = []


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
    """(bare root, main): a committed repo whose .gitignore hides every PNG, as the real one does."""
    bare = Path(tempfile.mkdtemp(prefix="wave-hygiene-"))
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
    return bare, main


def tree_junk():
    bare, main = layout()
    try:
        # Junk: a capture at the root and deep down, a stray note, an MCP screenshot dir, a dir
        # nobody expects.
        for rel in ("shot.png", "crates/a/deep.PNG", "Temp.md", ".playwright-mcp/page.yml",
                    "notes/n.txt"):
            touch(main / rel)
        # Expected: build output and per-host state.
        for rel in ("target/debug/x", "graphify-out/graph.json", ".hylla/MACHINE.md"):
            touch(main / rel)
        got = set(wh.ignored_junk(main))
        want = {"shot.png", "crates/a/deep.PNG", "Temp.md", ".playwright-mcp/", "notes/"}
        if got != want:
            fail(f"ignored_junk: missed {sorted(want - got)}, falsely named {sorted(got - want)}")
    finally:
        shutil.rmtree(bare, True)


def image_inside_a_kept_ignored_dir():
    """An image under an ignored dir that is kept (`.hylla/`) is still a capture: git folds the dir
    to one `!! .hylla/` line, so reading only that line never sees the image. main/.hylla held 24
    evidence PNGs that this report called clean."""
    bare, main = layout()
    try:
        touch(main / ".hylla/MACHINE.md")
        touch(main / ".hylla/evidence/cap.png")
        got = wh.ignored_junk(main)
        if not any(p.rstrip("/").endswith("cap.png") for p in got):
            fail(f"ignored_junk missed an image inside the kept .hylla/ dir: {got}")
        if any(p.rstrip("/").endswith("MACHINE.md") for p in got):
            fail(f"ignored_junk named per-host state as junk: {got}")
        # A whole ignored subtree of a tracked dir, as mobile/src-tauri/gen is.
        touch(main / ".gitignore", (main / ".gitignore").read_text() + "/crates/a/gen/\n")
        touch(main / "crates/a/gen/apple/icon.png")
        # Package assets and bundler output are not captures; a junk dir is named once.
        touch(main / "crates/a/node_modules/pkg/logo.png")
        touch(main / "crates/a/dist/logo.png")
        touch(main / "notes/shot.png")
        got = wh.ignored_junk(main)
        if "crates/a/gen/apple/icon.png" not in got:
            fail(f"ignored_junk missed an image in an ignored subtree: {got}")
        if any("node_modules" in p or "/dist/" in p for p in got):
            fail(f"ignored_junk named package or build output: {got}")
        if "notes/" not in got or "notes/shot.png" in got:
            fail(f"a junk dir must be named once, not also by its images: {got}")
    finally:
        shutil.rmtree(bare, True)


def test_runner_output_is_not_junk():
    """Playwright writes hundreds of images per run into a rotated, ignored run dir. Naming them
    changed the report on every e2e run, so it spoke on every prompt about files nobody left."""
    bare, main = layout()
    try:
        touch(main / ".gitignore", (main / ".gitignore").read_text()
              + "test-results/\nplaywright-report/\n")
        touch(main / "crates/a/test-results/run-1/shot.png")
        touch(main / "crates/a/playwright-report/data/trace.png")
        touch(main / "crates/a/stray.png")
        got = wh.ignored_junk(main)
        if any("test-results" in p or "playwright-report" in p for p in got):
            fail(f"ignored_junk named test-runner output: {got}")
        if "crates/a/stray.png" not in got:
            fail(f"ignored_junk stopped naming a real capture beside test output: {got}")
    finally:
        shutil.rmtree(bare, True)


def bare_root_junk():
    bare, main = layout()
    try:
        lanes = bare / "lanes"
        lanes.mkdir()
        last = bare / ".wave-hygiene-last"
        for name in ("HEAD", "config", "packed-refs", "cas-worktrees.lock", "cas-reap-live.json",
                     "CLAUDE.md", ".mcp.json", last.name):
            touch(bare / name)
        for name in ("objects", "refs", "hooks", "worktrees", ".claude"):
            (bare / name).mkdir()
        for name in ("discussion.md", "capture.png", "probe.py", ".attach-work-test.log"):
            touch(bare / name)
        got = wh.bare_junk(bare, wh.bare_layout(main, lanes, last))
        want = [".attach-work-test.log", "capture.png", "discussion.md", "probe.py"]
        if got != want:
            fail(f"bare_junk named {got}, not {want}")
        if wh.bare_junk(bare / "absent", set()) != []:
            fail("bare_junk of a missing dir must report nothing, not crash")
    finally:
        shutil.rmtree(bare, True)


def report_names_both_and_stays_quiet():
    """End to end through main(): both findings reach the context, bounded, and an unchanged
    report is not repeated."""
    bare, main = layout()
    saved = (wh.REPO, wh.LANES, wh.LAST_REPORT)
    try:
        wh.REPO, wh.LANES, wh.LAST_REPORT = main, bare / "lanes", bare / ".wave-hygiene-last"
        for i in range(wh.SHOWN + 3):
            touch(main / f"cap{i:02}.png")
        touch(bare / "scratch.py")

        def run():
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                wh.main()
            return out.getvalue()

        first = run()
        if not first:
            return fail("main() said nothing about junk in the tree and the bare root")
        text = json.loads(first)["hookSpecificOutput"]["additionalContext"]
        if "cap00.png" not in text or "(+3 more)" not in text:
            fail(f"tree junk not named with its overflow counted: {text}")
        if "scratch.py" not in text:
            fail(f"bare-root junk not named: {text}")
        if run():
            fail("an unchanged report was repeated")
        os.remove(bare / "scratch.py")
        if not run():
            fail("a changed report was not given")
    finally:
        wh.REPO, wh.LANES, wh.LAST_REPORT = saved
        shutil.rmtree(bare, True)


def main():
    for case in (tree_junk, image_inside_a_kept_ignored_dir, test_runner_output_is_not_junk,
                 bare_root_junk, report_names_both_and_stays_quiet):
        try:
            case()
        except Exception as e:  # noqa: BLE001 - a crashing case is a failure, never a skip
            fail(f"{case.__name__} crashed: {type(e).__name__}: {e}")
    for f in failures:
        print(f)
    print(f"wave_hygiene: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
