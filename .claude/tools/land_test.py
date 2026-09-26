"""The subject guard must refuse exactly what the commit rules refuse."""

import atexit
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

TOOL = Path(__file__).with_name("land.py")
sys.path.insert(0, str(TOOL.parent))

import land  # noqa: E402
import reap  # noqa: E402
from land import subject_problem  # noqa: E402

# `land.reap` cleans build dirs under whatever `reap.py root` resolves, in a child process that
# inherits this env: without a box of its own, this suite would reach the real scratch root.
BOX = tempfile.mkdtemp(dir="/private/tmp", prefix="land-test-box-")
atexit.register(shutil.rmtree, BOX, True)
os.environ[reap.CONFINE_VAR] = BOX
os.environ[reap.SCRATCH_VAR] = BOX
os.environ.pop(reap.REQUIRE_MOUNT_VAR, None)
reap.init_root(BOX)


def git(*args, cwd):
    return subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True)


def reap_guard_failures() -> list[str]:
    """--reap must refuse an unmerged branch and a dirty lane.

    Run against a real repository: the guard reads `git branch --merged` and
    `git status`, so a stub of either would be testing the stub.
    """
    bad = []
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        repo, lanes = root / "main", root / "lanes"
        repo.mkdir()
        lanes.mkdir()
        git("init", "-q", "-b", "main", cwd=repo)
        git("config", "user.email", "t@t", cwd=repo)
        git("config", "user.name", "t", cwd=repo)
        (repo / "a.txt").write_text("one\n")
        git("add", "-A", cwd=repo)
        git("commit", "-q", "-m", "feat(x): one", cwd=repo)

        # Derived from the constant, never spelled out: a test that hardcodes the prefix
        # keeps passing after a rename while the tool mints something else.
        lane = lanes / f"{land.PREFIX}probe"
        git("worktree", "add", "-q", "-b", f"{land.BRANCH_PREFIX}probe", str(lane), cwd=repo)
        (lane / "b.txt").write_text("two\n")
        git("add", "-A", cwd=lane)
        git("commit", "-q", "-m", "feat(x): two", cwd=lane)

        land.REPO, land.LANES = repo, lanes

        def reap():
            argv = sys.argv
            sys.argv = ["land.py", "probe", "--reap"]
            try:
                return land.main()
            finally:
                sys.argv = argv

        if reap() == 0:
            bad.append("--reap accepted an UNMERGED branch")

        git("merge", "--no-ff", "-q", f"{land.BRANCH_PREFIX}probe", "-m", "merge: two", cwd=repo)
        (lane / "c.txt").write_text("three\n")
        if reap() == 0:
            bad.append("--reap accepted a lane holding uncommitted work")

        (lane / "c.txt").unlink()
        # Positive control: with both conditions cleared it must actually reap,
        # or the two refusals above prove nothing about the guard.
        if reap() != 0:
            bad.append("--reap refused a merged, clean lane")
        elif lane.exists():
            bad.append("--reap returned ok but left the lane directory")
    return bad

def orphan_lane_failures() -> list[str]:
    """A lane git already deregistered is reaped when it holds only generated
    output, and REFUSED when it holds anything else.

    The commit hook rebuilds graphify in the background, so it can recreate the
    directory after `worktree remove` has deregistered the lane and before the
    removal lands — leaving a folder git no longer knows about.
    """
    bad = []
    for leftover, should_reap in (("graphify-out", True), ("work.txt", False)):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            repo, lanes = root / "main", root / "lanes"
            repo.mkdir()
            lanes.mkdir()
            git("init", "-q", "-b", "main", cwd=repo)
            git("config", "user.email", "t@t", cwd=repo)
            git("config", "user.name", "t", cwd=repo)
            (repo / "a.txt").write_text("one\n")
            git("add", "-A", cwd=repo)
            git("commit", "-q", "-m", "feat(x): one", cwd=repo)

            name = "orphan"
            lane = lanes / f"{land.PREFIX}{name}"
            branch = f"{land.BRANCH_PREFIX}{name}"
            git("worktree", "add", "-q", "-b", branch, str(lane), cwd=repo)
            (lane / "b.txt").write_text("two\n")
            git("add", "-A", cwd=lane)
            git("commit", "-q", "-m", "feat(x): two", cwd=lane)
            git("merge", "--no-ff", "-q", branch, "-m", "merge: two", cwd=repo)

            git("worktree", "remove", "--force", str(lane), cwd=repo)
            lane.mkdir()
            target = lane / leftover
            target.mkdir() if leftover == "graphify-out" else target.write_text("x\n")

            land.REPO, land.LANES = repo, lanes
            argv = sys.argv
            sys.argv = ["land.py", name, "--reap"]
            try:
                rc = land.main()
            finally:
                sys.argv = argv

            if should_reap:
                if rc != 0:
                    bad.append("--reap refused a deregistered lane holding only generated output")
                elif lane.exists():
                    bad.append("--reap returned ok but left a deregistered lane directory")
            else:
                if rc == 0:
                    bad.append("--reap deleted a deregistered lane holding real work")
                if not target.exists():
                    bad.append("--reap destroyed work in a deregistered lane")
    return bad


def build_dir_failures() -> list[str]:
    """Reaping a lane cleans every build dir it owned, and only those.

    Built with real cargo artifacts: a `cargo clean` that silently did nothing
    is the failure this exists to catch, and a stub cannot show it.
    """
    bad = []
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        root = Path(tmp)
        repo, scratch, lanes = root / "main", root / "scratch", root / "lanes"
        (repo / "src").mkdir(parents=True)
        scratch.mkdir()
        # A real git repo: the ownership check lists its worktrees.
        git("init", "-q", "-b", "main", cwd=repo)
        git("config", "user.email", "t@t", cwd=repo)
        git("config", "user.name", "t", cwd=repo)
        (repo / "Cargo.toml").write_text('[package]\nname = "probe"\nversion = "0.0.0"\nedition = "2021"\n')
        (repo / "src" / "lib.rs").write_text("pub fn f() {}\n")
        (repo / ".gitignore").write_text("/target\n")
        git("add", "-A", cwd=repo)
        git("commit", "-q", "-m", "feat(x): crate", cwd=repo)
        seed = root / "seed"
        done = subprocess.run(
            ["cargo", "build", "-q", "--offline"],
            cwd=repo,
            env={**os.environ, "CARGO_TARGET_DIR": str(seed)},
            capture_output=True,
            text=True,
        )
        if done.returncode != 0:
            return [f"could not build a real target dir to clean: {done.stderr.strip()}"]

        def built(name: str) -> Path:
            target = scratch / name
            shutil.rmtree(target, ignore_errors=True)
            shutil.copytree(seed, target, symlinks=True)
            return target

        # Spelled out, never read from reap's list, so shrinking that list turns this red.
        owned = [built(f"hylla-gate-lane-probe{s}")
                 for s in ("", "-tauri", "-mobile", "-rel", "-doclint", "-docwarn")]
        # A lane whose name merely STARTS with this one's must survive.
        other = built("hylla-gate-lane-probe2")
        land.REPO = repo
        if land.clean_build_dirs("probe", root=scratch) != 0:
            bad.append("clean_build_dirs reported a failure on real target dirs")
        for target in owned:
            if target.exists() and any(target.rglob("*.rlib")):
                bad.append(f"reap left cargo artifacts in {target.name}")
        if not any(other.rglob("*.rlib")):
            bad.append("reap cleaned a DIFFERENT lane's build dir that shares a name prefix")

        # `probe-rel` is `probe`'s -rel dir OR a live lane of its own: a registered lane owns it.
        git("worktree", "add", "-q", "-b", f"{land.BRANCH_PREFIX}probe-rel",
            str(lanes / f"{land.PREFIX}probe-rel"), cwd=repo)
        owned = [built(f"hylla-gate-lane-probe{s}") for s in ("", "-rel")]
        land.clean_build_dirs("probe", root=scratch)
        if not any(owned[1].rglob("*.rlib")):
            bad.append("landing probe cleaned hylla-gate-lane-probe-rel, which live lane probe-rel owns")
        if any(owned[0].rglob("*.rlib")):
            bad.append("control: with probe-rel live, probe's own dir was not cleaned")

        # The developer's Dev app runs from this dir; nothing holds it between runs.
        dev = built("hylla-gate-lane-dev-phone-tauri")
        land.clean_build_dirs("dev-phone", root=scratch)
        if not any(dev.rglob("*.rlib")):
            bad.append("landing dev-phone cleaned the Dev app's build dir")

        # A listing that fails cannot say who owns what: nothing is cleaned, and it says so.
        target = built("hylla-gate-lane-probe")
        # A crate but not a repo, so `cargo clean` itself would succeed: only the listing refuses.
        land.REPO = root / "not-a-repo"
        shutil.copytree(repo, land.REPO, ignore=shutil.ignore_patterns(".git"))
        rc = land.clean_build_dirs("probe", root=scratch)
        if not any(target.rglob("*.rlib")):
            bad.append("a failed worktree listing still let land clean a build dir")
        if rc == 0:
            bad.append("a failed worktree listing was reported as success")
    return bad


REFUSED = [
    ("Feat(x): capitalised type", "not a conventional type"),
    ("banana(x): unknown type", "not a conventional type"),
    ("feat(graph): ends with a period.", "period"),
    ("feat(graph):", "no message"),
    ("feat(graph): " + "x" * 80, "over"),
    ("feat(graph): two\nlines", "one line"),
]

ALLOWED = [
    "feat(graph): labels keep the name that identifies the node",
    "fix(ingest): re-ingest keeps summaries nothing changed under",
    "chore(deps): bage v0.9.2 and the handshake fields it added",
    "test(e2e): the seeded corpus carries declared concept groups",
    "docs(decisions): spawned-agent defaults and no parallelism caps",
]


def scratch_guard_failures() -> list[str]:
    """Shapes that actually reached a lane, plus what must stay allowed."""
    bad = []
    caught = {
        "probe.rs": "//! TEMPORARY REVIEW PROBE — delete after reading.\nfn x() {}\n",
        "clamp.rs": "fn f() {\n    // MUTANT-5: quietly fit it to the cap\n    g()\n}\n",
        "note.py": "# delete after reading\nprint(1)\n",
        # The spelling that walked past the first cut, verbatim from the lane
        # that produced it. Every new spelling belongs here.
        "probe_imports.rs": "// SCRATCH PROBE — delete this file. Emptied because this lane cannot remove it.\n",
        "throwaway.ts": "// throwaway harness, delete once the measurement lands\n",
        "scratch.rs": "//! Temporary file — delete this file when the ruling arrives.\n",
    }
    allowed = {
        # A marker inside a STRING is data, not a comment — this tool's own
        # source is the case that proves the anchor discriminates.
        "tool.py": 'MARKERS = ("MUTANT-1", "delete after reading")\n',
        "real.rs": "/// A mutant-resistant guard on the declared cap.\nfn f() {}\n",
        # Real prose ABOUT deletion, in code meant to stay. Ranging over intent
        # must not flag the delete path itself.
        "delete.rs": "/// Deletes the node and closes its embedding window.\npub fn delete() {}\n",
        "retain.rs": "// The caller decides when to delete the temporary directory.\nfn f() {}\n",
        # Verbatim from hylla-workflow/src/engine.rs, which an earlier cut of
        # the disposable-label arm flagged. A guard that cries wolf on real
        # production prose is a guard someone switches off.
        "engine.rs": "/// crash-safe (temp file → fsync → atomic rename → dir fsync) so a completed\nfn f() {}\n",
        "wal.rs": "//! write-temp → fsync → atomic rename keeps the temp file off the live path\n",
    }
    # The marker's own two sources quote every spelling it hunts, so scanning
    # their content refuses every edit to the guard itself.
    exempt = {rel: "// SCRATCH PROBE — delete this file\n" for rel in land.SCRATCH_MARKER_SOURCES}
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for name, body in {**caught, **allowed, **exempt}.items():
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            (root / name).write_text(body)
        got = land.self_declared_scratch(root, set(caught) | set(allowed) | set(exempt))
    for name in exempt:
        if name in got:
            bad.append(f"scratch guard flagged its own source {name}")
    for name in caught:
        if name not in got:
            bad.append(f"scratch guard MISSED {name}")
    for name in allowed:
        if name in got:
            bad.append(f"scratch guard falsely flagged {name}")
    return bad


def main() -> int:
    failures = []
    for subject, expect in REFUSED:
        got = subject_problem(subject)
        if got is None:
            failures.append(f"should REFUSE {subject!r}")
        elif expect not in got:
            failures.append(f"{subject!r} refused for the wrong reason: {got}")
    for subject in ALLOWED:
        got = subject_problem(subject)
        if got is not None:
            failures.append(f"should ALLOW {subject!r} — got {got}")

    # The tool must never PASS --no-verify; the hooks are the point. Match the
    # quoted argument form, not the bare word — the docstring says the word
    # while promising the opposite, and a substring match cannot tell them
    # apart.
    if '"--no-verify"' in TOOL.read_text() or "'--no-verify'" in TOOL.read_text():
        failures.append("land.py passes --no-verify as an argument")

    failures.extend(reap_guard_failures())
    failures.extend(orphan_lane_failures())
    failures.extend(build_dir_failures())
    failures.extend(scratch_guard_failures())

    for line in failures:
        print(line)
    print(f"land: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
