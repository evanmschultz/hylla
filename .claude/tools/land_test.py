"""The subject guard must refuse exactly what the commit rules refuse."""

import atexit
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

TOOL = Path(__file__).with_name("land.py")
sys.path.insert(0, str(TOOL.parent))

import land  # noqa: E402
import reap  # noqa: E402
from land import subject_problem  # noqa: E402

# `land.reap` cleans build dirs under whatever `reap.py root` resolves, in a child process that
# inherits this env: without a box of its own, this suite would reach the real scratch root.
BOX = tempfile.mkdtemp(dir="/private/tmp", prefix="land-test-box-")
atexit.register(shutil.rmtree, BOX, True)
# The scratch root sits one level inside the box: confinement admits paths strictly INSIDE it.
SCRATCH = os.path.join(BOX, "scratch")
os.mkdir(SCRATCH)
os.environ[reap.CONFINE_VAR] = BOX
os.environ[reap.SCRATCH_VAR] = SCRATCH
os.environ.pop(reap.REQUIRE_MOUNT_VAR, None)
os.environ.pop(reap.SESSION_ROOT_VAR, None)
reap.init_root(SCRATCH)
# CI's runners have no git identity; a developer's machine does, in the global config. A setup
# commit that needs that identity passes here and fails there, and the failure surfaces as a wrong
# verdict much later. So every git in this suite sees CI's condition: no global or system config,
# and no identity guessed from the host name. A repository a case commits in declares its own.
GITCONFIG = os.path.join(BOX, "gitconfig")
with open(GITCONFIG, "w") as _fh:
    _fh.write("[user]\n\tuseConfigOnly = true\n")
os.environ["GIT_CONFIG_GLOBAL"] = GITCONFIG
os.environ["GIT_CONFIG_NOSYSTEM"] = "1"
import lanetest  # noqa: E402
import lanegraph  # noqa: E402

# Every full landing rebuilds the test repo's graph; its log stays in the box.
lanegraph.LOG = os.path.join(BOX, "graphify-rebuild.log")
# CI's lint job has no graphify, so landings rebuild with a stand-in that graphs every tracked file
# of the checkout it runs in: enough to show WHICH checkout was rebuilt and WHEN. Real graphify runs
# in `real_graphify_failures` wherever it is installed.
REAL_GRAPHIFY = shutil.which(lanegraph.GRAPHIFY)
FAKE_GRAPHIFY = os.path.join(BOX, "fake-graphify")
with open(FAKE_GRAPHIFY, "w") as _fh:
    _fh.write(
        f"#!{sys.executable}\n"
        "import json, os, subprocess, sys\n"
        "assert sys.argv[1:] == ['update', '.'], sys.argv\n"
        "files = subprocess.run(['git', 'ls-files'], capture_output=True, text=True,\n"
        "                       check=True).stdout.split()\n"
        "os.makedirs('graphify-out', exist_ok=True)\n"
        "with open('graphify-out/graph.json', 'w') as fh:\n"
        "    json.dump({'nodes': [{'id': f, 'source_file': f} for f in files]}, fh)\n")
os.chmod(FAKE_GRAPHIFY, 0o755)
lanegraph.GRAPHIFY = FAKE_GRAPHIFY

# No case creates a simulator; an empty listing keeps every release off the real simctl.
lanetest.SIM_RUNNER = lambda argv: ((0, '{"devices": {}}', "") if argv[:3] == ["xcrun", "simctl", "list"]
                                    else (1, "", f"unexpected {argv}"))
# A settle that waited the production bound would hold a failing case for minutes.
land.SETTLE_S = 20.0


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
        # The lane launched a test app: reaping it must stop exactly that process.
        app = lanetest.spawn("probe", ["/bin/sleep", "300"], "app", SCRATCH)
        # Positive control: with both conditions cleared it must actually reap,
        # or the two refusals above prove nothing about the guard.
        if reap() != 0:
            bad.append("--reap refused a merged, clean lane")
        elif lane.exists():
            bad.append("--reap returned ok but left the lane directory")
        if lanetest.identity(app) is not None:
            os.kill(app, 9)
            bad.append("--reap left the lane's recorded test app running")
        if os.path.lexists(lanetest.testdir("probe", SCRATCH)):
            bad.append("--reap left the lane's test data dir")
    return bad


def make_lane(root: Path, name: str, merged: bool = True) -> tuple[Path, Path, Path, str]:
    """(repo, lanes, lane, branch): a crate repo with one committed lane, merged or not."""
    repo, lanes = root / "main", root / "lanes"
    (repo / "src").mkdir(parents=True)
    lanes.mkdir()
    git("init", "-q", "-b", "main", cwd=repo)
    git("config", "user.email", "t@t", cwd=repo)
    git("config", "user.name", "t", cwd=repo)
    (repo / "Cargo.toml").write_text('[package]\nname = "probe"\nversion = "0.0.0"\nedition = "2021"\n')
    (repo / "src" / "lib.rs").write_text("pub fn f() {}\n")
    (repo / ".gitignore").write_text("/target\ngraphify-out/\n")
    git("add", "-A", cwd=repo)
    git("commit", "-q", "-m", "feat(x): crate", cwd=repo)
    lane, branch = lanes / f"{land.PREFIX}{name}", f"{land.BRANCH_PREFIX}{name}"
    git("worktree", "add", "-q", "-b", branch, str(lane), cwd=repo)
    (lane / "b.txt").write_text("two\n")
    if merged:
        git("add", "-A", cwd=lane)
        git("commit", "-q", "-m", "feat(x): two", cwd=lane)
        git("merge", "--no-ff", "-q", branch, "-m", "merge: two", cwd=repo)
    land.REPO, land.LANES = repo, lanes
    return repo, lanes, lane, branch


def land_main(*argv) -> int:
    saved = sys.argv
    sys.argv = ["land.py", *argv]
    try:
        return land.main()
    finally:
        sys.argv = saved


# Writes `<lane>/graphify-out` by ABSOLUTE path, as graphify's detached rebuild does, so it
# recreates the folder after the lane is deleted. The literal "graphify" in its argv is what
# `land.settle` waits on.
WRITER = (
    "import os, sys, time\n"
    "lane, delay, span = sys.argv[1], float(sys.argv[2]), float(sys.argv[3])\n"
    "time.sleep(delay)\n"
    "end = time.monotonic() + span\n"
    "while time.monotonic() < end:\n"
    "    try:\n"
    "        os.makedirs(os.path.join(lane, 'graphify-out'), exist_ok=True)\n"
    "        open(os.path.join(lane, 'graphify-out', 'graph.json'), 'w').close()\n"
    "    except OSError:\n"
    "        pass\n"
    "    time.sleep(0.02)\n"
)


def retry_after_deregister_failures() -> list[str]:
    """The reported bug: a racing writer makes the first remove fail "Directory not empty" AFTER git
    deregistered the lane, so the retry reads "is not a working tree" — which was printed as a
    failure, skipping the branch and build-dir cleanup.

    The race is injected deterministically: the first remove runs for real and then the writer's
    file lands, with git's own stderr for that state. The retry and everything after are real.
    """
    bad = []
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        repo, _, lane, branch = make_lane(Path(tmp), "race")
        real_run, fired = land.run, []

        def racing(args, cwd, *rest):
            done = real_run(args, cwd, *rest)
            if args[:3] == ["git", "worktree", "remove"] and not fired:
                fired.append(True)
                (lane / "graphify-out").mkdir(parents=True, exist_ok=True)
                return subprocess.CompletedProcess(
                    args, 255, "", f"error: failed to delete '{lane}': Directory not empty\n")
            return done

        land.run = racing
        try:
            rc = land_main("race", "--reap")
        finally:
            land.run = real_run
        if not fired:
            bad.append("control: the injected race never fired")
        if rc != 0:
            bad.append("a lane git deregistered mid-remove was reported as a failure")
        if lane.exists():
            bad.append("the deregistered lane's folder was left behind")
        if git("branch", "--list", branch, cwd=repo).stdout.strip():
            bad.append("the branch was left behind after the deregistered-lane path")
    return bad


def locked_lane_failures() -> list[str]:
    """`lanes.py new` locks every lane so `recover` can read its owner; landing must still reap it."""
    import worktrees
    bad = []
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        repo, _, lane, branch = make_lane(Path(tmp), "held")
        locked = git("worktree", "lock", "--reason", worktrees.lock_reason("held", os.getpid()),
                     str(lane), cwd=repo)
        if locked.returncode:
            return [f"control: could not lock the lane: {locked.stderr.strip()}"]
        if "locked" not in git("worktree", "list", "--porcelain", cwd=repo).stdout:
            bad.append("control: git does not list the lane as locked")
        if land_main("held", "--reap") != 0:
            bad.append("--reap refused a merged, clean lane because it was locked")
        if lane.exists():
            bad.append("--reap left a locked lane's folder")
        if git("branch", "--list", branch, cwd=repo).stdout.strip():
            bad.append("--reap left a locked lane's branch")
    return bad


def live_owner_failures() -> list[str]:
    """A lane locked by ANOTHER live process is its owner's, not ours to land or reap; once that
    pid is gone the stale lock is lifted and the lane reaps.

    The owner here is a sibling `sleep`, never an ancestor: `locked_lane_failures` covers the lane
    whose owner is the process landing it.
    """
    import worktrees
    bad = []
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        repo, _, lane, branch = make_lane(Path(tmp), "owned")
        owner = subprocess.Popen(["/bin/sleep", "300"])
        reason = worktrees.lock_reason("owned", owner.pid)
        try:
            if git("worktree", "lock", "--reason", reason, str(lane), cwd=repo).returncode:
                return ["control: could not lock the lane"]
            if land_main("owned", "--reap") == 0:
                bad.append("--reap reaped a lane whose owner pid is alive")
            if not lane.is_dir() or not git("branch", "--list", branch, cwd=repo).stdout.strip():
                bad.append("--reap removed a live owner's lane or branch")
            if reason not in git("worktree", "list", "--porcelain", cwd=repo).stdout:
                bad.append("--reap lifted a live owner's lock")
            problems, _ = land.readiness("owned")
            if not any(str(owner.pid) in p for p in problems):
                bad.append(f"--check does not name the live owner: {problems}")
            if land.remove_worktree(lane) == 0 or not lane.is_dir():
                bad.append("remove_worktree unlocked and removed a live owner's lane")
        finally:
            owner.kill()
            owner.wait()
        if land_main("owned", "--reap") != 0:
            bad.append("--reap refused a lane whose lock names a dead pid")
        if lane.exists():
            bad.append("--reap left a dead owner's lane on disk")
    return bad


def hook_rebuild_failures() -> list[str]:
    """The full commit+merge path must not start graphify's rebuild of a lane it is deleting.

    The hook's writer runs OUTSIDE the lane, so `settle` cannot see it: only the skip variable on
    the commit keeps the folder from coming back.
    """
    bad = []
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        repo, _, lane, branch = make_lane(Path(tmp), "hook", merged=False)
        writer = Path(tmp) / "writer.py"
        writer.write_text(WRITER)
        hook = Path(git("rev-parse", "--git-common-dir", cwd=repo).stdout.strip())
        hook = (repo / hook if not hook.is_absolute() else hook) / "hooks" / "post-commit"
        hook.parent.mkdir(exist_ok=True)
        hook.write_text(
            "#!/bin/sh\n"
            '[ "${GRAPHIFY_SKIP_HOOK:-0}" = "1" ] && exit 0\n'
            'LANE="$(pwd)"\n'
            f'( cd / && exec "{sys.executable}" -B "{writer}" "$LANE" 0.5 3 ) >/dev/null 2>&1 &\n')
        hook.chmod(0o755)
        # The merge into main fires post-merge, whose graph block would rebuild main in the
        # background while land rebuilds it in the foreground: land skips it too.
        merged_marker = Path(tmp) / "post-merge-rebuilt"
        post_merge = hook.with_name("post-merge")
        post_merge.write_text("#!/bin/sh\n"
                              '[ "${GRAPHIFY_SKIP_HOOK:-0}" = "1" ] && exit 0\n'
                              f'touch "{merged_marker}"\n')
        post_merge.chmod(0o755)
        rc = land_main("hook", "-m", "feat(x): land it")
        time.sleep(4.5)
        if rc != 0:
            bad.append("the full land path failed")
        if merged_marker.exists():
            bad.append("land's merge into main started the post-merge graph rebuild")
        if lane.exists():
            bad.append(f"a graphify rebuild recreated the landed lane: {sorted(os.listdir(lane))}")
        if git("branch", "--list", branch, cwd=repo).stdout.strip():
            bad.append("the full land path left the branch")
    return bad


def landed_graph_failures(graphify: str, name: str) -> list[str]:
    """A landing rebuilds MAIN's graph after the merge, so main's graph holds the lane's code."""
    bad = []
    saved = lanegraph.GRAPHIFY
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        repo, _, lane, _ = make_lane(Path(tmp), name, merged=False)
        (lane / "src" / "landed.rs").write_text("pub fn landed_here() -> u32 { 3 }\n")
        lanegraph.GRAPHIFY = graphify
        try:
            rc = land_main(name, "-m", "feat(x): land with a graph")
        finally:
            lanegraph.GRAPHIFY = saved
        graph = Path(lanegraph.graph_json(repo))
        if rc != 0:
            bad.append("a landing whose graph rebuild succeeds exited non-zero")
        if not graph.is_file():
            return bad + ["a landing left main with no graphify graph"]
        sources = {n.get("source_file") or "" for n in json.loads(graph.read_text())["nodes"]}
        if not any(s.endswith("src/landed.rs") for s in sources):
            bad.append(f"main's graph lacks the landed lane's file: {sorted(sources)}")
        logged = Path(lanegraph.LOG).read_text()
        if f"start cwd={os.path.realpath(repo)} " not in logged:
            bad.append(f"the rebuild log does not name main's cwd: {logged[-300:]!r}")
    return bad


def real_graphify_failures() -> list[str]:
    """The same landing with the real graphify, wherever it is installed; a declared SKIP where not."""
    if REAL_GRAPHIFY is None:
        print("SKIP  real graphify landing: graphify is not installed here (the stand-in case ran)")
        return []
    return landed_graph_failures(REAL_GRAPHIFY, "realgraph")


def main_graph_failures() -> list[str]:
    """A rebuild that fails, or exits 0 and writes nothing, fails the landing after its merge."""
    bad = landed_graph_failures(FAKE_GRAPHIFY, "graph")
    saved = lanegraph.GRAPHIFY
    try:
        for fake, name in (("/usr/bin/false", "graphfail"), ("/usr/bin/true", "graphnone")):
            with tempfile.TemporaryDirectory(dir=BOX) as tmp:
                repo, _, lane, _ = make_lane(Path(tmp), name, merged=False)
                (lane / "src" / "more.rs").write_text("pub fn more() {}\n")
                lanegraph.GRAPHIFY = fake
                if land_main(name, "-m", "feat(x): land it") == 0:
                    bad.append(f"a landing whose graph rebuild ran {fake} reported success")
                if "merge: feat(x): land it" not in git("log", "--oneline", "-1", cwd=repo).stdout:
                    bad.append(f"control: the {name} landing did not merge before the rebuild")
                lanegraph.GRAPHIFY = saved
    finally:
        lanegraph.GRAPHIFY = saved
    return bad


def settle_failures() -> list[str]:
    """A graphify rebuild already working in the lane is waited for before the lane is deleted."""
    bad = []
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        _, _, lane, _ = make_lane(Path(tmp), "settle")
        writer = Path(tmp) / "graphify-writer.py"
        writer.write_text(WRITER)
        proc = subprocess.Popen([sys.executable, "-B", str(writer), str(lane), "1.5", "0.2"],
                                cwd=lane, start_new_session=True)
        time.sleep(0.3)
        rc = land_main("settle", "--reap")
        proc.wait(timeout=30)
        time.sleep(0.5)
        if rc != 0:
            bad.append("--reap failed while a rebuild worked in the lane")
        if lane.exists():
            bad.append(f"a rebuild running in the lane recreated it after --reap: "
                       f"{sorted(os.listdir(lane))}")
    return bad

def corrupt_index_failures() -> list[str]:
    """F3: a `git status` that fails is a refusal, never a clean lane."""
    bad = []
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        _, _, lane, _ = make_lane(Path(tmp), "corrupt")
        (lane / "work.txt").write_text("uncommitted\n")
        index = git("rev-parse", "--git-path", "index", cwd=lane).stdout.strip()
        index = Path(index) if os.path.isabs(index) else lane / index
        index.write_bytes(b"not an index at all")
        if git("status", "--porcelain", cwd=lane).returncode == 0:
            return ["control: a corrupt index did not make git status fail"]
        rc = land_main("corrupt", "--reap")
        if rc == 0:
            bad.append("--reap accepted a lane whose git status failed")
        if not (lane / "work.txt").is_file():
            bad.append("--reap deleted work in a lane it could not read")
    return bad


def deregistered(root: Path, name: str) -> Path:
    """A merged lane git has already deregistered, its folder re-created empty."""
    _, _, lane, _ = make_lane(root, name)
    git("worktree", "remove", "--force", str(lane), cwd=land.REPO)
    lane.mkdir()
    return lane


def refill_failures() -> list[str]:
    """M18: work written after the leftovers check and before the delete survives."""
    bad = []
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        lane = deregistered(Path(tmp), "refill")
        (lane / "work.txt").write_text("landed in the window\n")
        real = land._only_generated
        land._only_generated = lambda p: True  # the check already passed; the refill came after
        try:
            rc = land_main("refill", "--reap")
        finally:
            land._only_generated = real
        if not (lane / "work.txt").is_file():
            bad.append("work written after the check was deleted with the lane")
        if rc == 0:
            bad.append("--reap reported success over a lane it could not remove")
    return bad


def unremovable_failures() -> list[str]:
    """F4: a lane that did not actually go is a loud failure, never "ok ... already deregistered"."""
    import stat
    bad = []
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        lane = deregistered(Path(tmp), "stuck")
        stuck = lane / land.GENERATED / "pinned"
        stuck.parent.mkdir()
        stuck.write_text("x")
        # macOS: an immutable flag. Elsewhere: a read-only parent refuses the unlink, which root
        # ignores — so root without chflags has no way to pin the file, and the case is skipped aloud.
        if hasattr(os, "chflags"):
            pin, unpin = (lambda: os.chflags(stuck, stat.UF_IMMUTABLE)), (lambda: os.chflags(stuck, 0))
        elif os.geteuid() != 0:
            pin, unpin = (lambda: os.chmod(stuck.parent, 0o555)), (lambda: os.chmod(stuck.parent, 0o755))
        else:
            print("SKIP  unremovable lane: root on a platform without chflags cannot pin a file")
            return bad
        pin()
        try:
            rc = land_main("stuck", "--reap")
            if rc == 0:
                bad.append("--reap reported success while the lane is still on disk")
            if not lane.exists():
                bad.append("control: the pinned file did not keep the lane on disk")
        finally:
            unpin()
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
                # Refused at the worktree step, before anything else goes: the branch still names
                # the work a reader must look at.
                if not git("branch", "--list", branch, cwd=repo).stdout.strip():
                    bad.append("--reap deleted the branch of a lane it then refused to remove")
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

        # A lane `lanes.py` cloned from an untagged seed: the seed stamp and no CACHEDIR.TAG, which
        # `cargo clean --target-dir` refuses on its own. Landing must still free it.
        seeded = built("hylla-gate-lane-seeded")
        (seeded / "CACHEDIR.TAG").unlink()
        (seeded / reap.SEED_STAMP).write_text('{"lock_sha256": "' + "ab" * 32
                                              + '", "toolchain": "rustc 1.98.1"}')
        if land.clean_build_dirs("seeded", root=scratch) != 0:
            bad.append("clean_build_dirs failed on a seeded lane's build dir")
        if any(seeded.rglob("*.rlib")):
            bad.append("landing a seeded lane left its build dir full")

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


def foreign_reap_failures() -> list[str]:
    """`--repo <another repository> <job> --reap` reaps THAT repository's lane: its worktree, its
    branch once merged into the base it was cut from (`origin/main`, which the local `main` of a
    package repository lags), and its own `<name>-gate-lane-<job>` build dir. A same-named Hylla
    lane's build dir and test runtime are not its to touch, and nothing but --reap is offered."""
    bad = []
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        root = Path(tmp)
        src = root / "src"
        (src / "src").mkdir(parents=True)
        git("init", "-q", "-b", "main", cwd=src)
        git("config", "user.email", "t@t", cwd=src)
        git("config", "user.name", "t", cwd=src)
        (src / "Cargo.toml").write_text('[package]\nname = "probe"\nversion = "0.0.0"\nedition = "2021"\n')
        (src / "src" / "lib.rs").write_text("pub fn f() {}\n")
        (src / ".gitignore").write_text("/target\ngraphify-out/\n")
        # Committed, as bage's is: a build that writes a lock file leaves the lane dirty.
        subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=src, check=True,
                       capture_output=True)
        git("add", "-A", cwd=src)
        git("commit", "-q", "-m", "feat(x): crate", cwd=src)
        bage = root / "bage"
        lane, branch = bage / "lanes" / f"{land.PREFIX}speed", f"{land.BRANCH_PREFIX}speed"
        # A clone does not carry `src`'s local identity, and the lane's commit needs one. Every step
        # is checked: an unchecked failed commit leaves the lane dirty and its branch at main, which
        # reads as --reap refusing a merged lane.
        def setup(*steps) -> str | None:
            for args, cwd in steps:
                done = git(*args, cwd=cwd)
                if done.returncode:
                    return (f"control: git {' '.join(args[:2])} in the other repository failed: "
                            f"{(done.stderr or done.stdout).strip()}")
            return None

        failed = setup(
            (("clone", "-q", "--bare", str(src), str(bage)), root),
            (("config", "user.email", "t@t"), bage),
            (("config", "user.name", "t"), bage),
            (("worktree", "add", "-q", str(bage / "main"), "main"), bage),
            (("update-ref", "refs/remotes/origin/main", "main"), bage),
            (("worktree", "add", "-q", "--lock", "--reason", "lane pid=999999 job=speed",
              "-b", branch, str(lane), "main"), bage))
        if not failed:
            (lane / "fast.txt").write_text("fast\n")
            failed = setup((("add", "-A"), lane), (("commit", "-q", "-m", "perf(x): fast"), lane))
        if failed:
            return [failed]
        target = Path(SCRATCH) / "bage-gate-lane-speed"
        decoy = Path(SCRATCH) / "hylla-gate-lane-speed"
        for t in (target, decoy):
            done = subprocess.run(["cargo", "build", "-q", "--offline"], cwd=lane,
                                  env={**os.environ, "CARGO_TARGET_DIR": str(t)},
                                  capture_output=True, text=True)
            if done.returncode != 0:
                return [f"could not build a real target dir to clean: {done.stderr.strip()}"]
        reap.write_lane_owner(str(target), str(bage), "speed")
        app = lanetest.spawn("speed", ["/bin/sleep", "300"], "app", SCRATCH)
        saved = land.REPO, land.LANES
        try:
            for argv in (("-m", "feat(x): land it"), ("--check",)):
                if land_main("--repo", str(bage), "speed", *argv) == 0 or not lane.is_dir():
                    bad.append(f"another repository's lane was offered {argv[0]}, not only --reap")
            if land_main("--repo", str(bage), "speed", "--reap") == 0 or not lane.is_dir():
                bad.append("--reap took another repository's lane not yet merged into origin/main")
            # Merged on the remote only: the package's local main still lags, as bage's does.
            tip = git("rev-parse", branch, cwd=bage).stdout.strip()
            git("update-ref", "refs/remotes/origin/main", tip, cwd=bage)
            if land_main("--repo", str(bage), "speed", "--reap") != 0:
                bad.append("--reap refused another repository's lane merged into origin/main")
            if lane.exists():
                bad.append("--reap left another repository's lane worktree")
            if git("branch", "--list", branch, cwd=bage).stdout.strip():
                bad.append("--reap left another repository's merged lane branch")
            if target.exists() and any(target.rglob("*.rlib")):
                bad.append("--reap left cargo artifacts in another repository's lane build dir")
            if not any(decoy.rglob("*.rlib")):
                bad.append("--reap of another repository's lane cleaned the same-named Hylla dir")
            if lanetest.identity(app) is None:
                bad.append("--reap of another repository's lane stopped a Hylla lane's test app")
        finally:
            land.REPO, land.LANES = saved
            if lanetest.identity(app) is not None:
                os.kill(app, 9)
            lanetest.release("speed", SCRATCH)
            shutil.rmtree(decoy, ignore_errors=True)
            shutil.rmtree(target, ignore_errors=True)
    return bad


def land_capture(*argv) -> tuple[int, str, str]:
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        rc = land_main(*argv)
    return rc, out.getvalue(), err.getvalue()


def discard_failures() -> list[str]:
    """--discard removes an UNMERGED lane only while tag archive/<job> holds exactly its tip, the
    lane is clean and no live owner holds it; then it reaps exactly what --reap reaps.

    Real repository, real tags, real cargo artifacts: the guard reads refs and `git status`, and a
    clean that silently did nothing is what the build-dir check exists to catch.
    """
    import worktrees
    bad = []
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        job = "superseded"
        repo, _, lane, branch = make_lane(Path(tmp), job, merged=False)
        git("add", "-A", cwd=lane)
        git("commit", "-q", "-m", "feat(x): first", cwd=lane)
        first = git("rev-parse", "HEAD", cwd=lane).stdout.strip()
        (lane / "c.txt").write_text("three\n")
        git("add", "-A", cwd=lane)
        git("commit", "-q", "-m", "feat(x): second", cwd=lane)
        tip = git("rev-parse", "HEAD", cwd=lane).stdout.strip()
        tag = f"{land.ARCHIVE_PREFIX}{job}"

        def intact(case: str) -> None:
            if not lane.is_dir():
                bad.append(f"{case}: the refused discard removed the worktree")
            if git("rev-parse", "--verify", "--quiet", f"refs/heads/{branch}", cwd=repo).stdout.strip() != tip:
                bad.append(f"{case}: the refused discard moved or deleted the branch")

        # Control: the lane is unmerged, so --reap must still refuse it.
        if land_capture(job, "--reap")[0] == 0:
            bad.append("control: --reap accepted the unmerged lane")

        rc, _, err = land_capture(job, "--discard")
        if rc == 0 or f"no tag {tag}" not in err:
            bad.append(f"--discard without an archive tag was not refused for it: rc={rc} {err!r}")
        intact("no tag")

        # A tag one commit behind the tip would leave the second commit unreachable.
        git("tag", tag, first, cwd=repo)
        rc, _, err = land_capture(job, "--discard")
        if rc == 0 or "not at" not in err:
            bad.append(f"--discard accepted a tag behind the branch tip: rc={rc} {err!r}")
        intact("stale tag")

        # Annotated, so a check that compares the tag object instead of its commit refuses here.
        git("tag", "-d", tag, cwd=repo)
        git("tag", "-a", "-m", "superseded", tag, branch, cwd=repo)
        if git("cat-file", "-t", tag, cwd=repo).stdout.strip() != "tag":
            bad.append("control: the archive tag is not annotated")

        (lane / "wip.txt").write_text("not committed\n")
        rc, _, err = land_capture(job, "--discard")
        if rc == 0 or "wip.txt" not in err:
            bad.append(f"--discard did not refuse a dirty lane naming the path: rc={rc} {err!r}")
        intact("dirty")
        if not (lane / "wip.txt").is_file():
            bad.append("--discard deleted uncommitted work")
        (lane / "wip.txt").unlink()

        owner = subprocess.Popen(["/bin/sleep", "300"])
        reason = worktrees.lock_reason(job, owner.pid)
        try:
            if git("worktree", "lock", "--reason", reason, str(lane), cwd=repo).returncode:
                return bad + ["control: could not lock the lane"]
            rc, _, err = land_capture(job, "--discard")
            if rc == 0 or str(owner.pid) not in err:
                bad.append(f"--discard did not refuse a live owner's lane naming it: rc={rc} {err!r}")
            intact("live owner")
            if reason not in git("worktree", "list", "--porcelain", cwd=repo).stdout:
                bad.append("--discard lifted a live owner's lock")
        finally:
            owner.kill()
            owner.wait()

        if land_capture(job, "--discard", "--reap")[0] == 0:
            bad.append("--discard combined with --reap was accepted")
        intact("combined flags")

        target = Path(SCRATCH) / f"hylla-gate-lane-{job}"
        # Built from main: a build in the lane writes an untracked Cargo.lock, which is a dirty lane.
        done = subprocess.run(["cargo", "build", "-q", "--offline"], cwd=repo,
                              env={**os.environ, "CARGO_TARGET_DIR": str(target)},
                              capture_output=True, text=True)
        if done.returncode != 0:
            return bad + [f"could not build a real target dir to clean: {done.stderr.strip()}"]
        app = lanetest.spawn(job, ["/bin/sleep", "300"], "app", SCRATCH)
        try:
            # Positive control: with the dead owner's stale lock still on the lane, every
            # condition is now met, so the refusals above were the guard and not a broken path.
            rc, out, err = land_capture(job, "--discard")
            if rc != 0:
                bad.append(f"--discard refused a clean lane tagged at its tip: {err!r}")
            if lane.exists():
                bad.append("--discard left the worktree")
            if git("branch", "--list", branch, cwd=repo).stdout.strip():
                bad.append("--discard left the branch")
            if git("rev-parse", "--verify", "--quiet", f"{tag}^{{commit}}", cwd=repo).stdout.strip() != tip:
                bad.append("--discard moved or deleted the archive tag")
            if git("cat-file", "-e", f"{tip}^{{commit}}", cwd=repo).returncode:
                bad.append("the discarded tip is no longer in the repository")
            if tag not in out:
                bad.append(f"--discard did not print the archive tag to recover from: {out!r}")
            if target.exists() and any(target.rglob("*.rlib")):
                bad.append("--discard left cargo artifacts in the lane's build dir")
            if lanetest.identity(app) is not None:
                bad.append("--discard left the lane's recorded test app running")
            if os.path.lexists(lanetest.testdir(job, SCRATCH)):
                bad.append("--discard left the lane's test data dir")
            # Recovery works as printed.
            if git("branch", branch, tag, cwd=repo).returncode or \
                    git("rev-parse", branch, cwd=repo).stdout.strip() != tip:
                bad.append("the printed recovery did not restore the branch at its tip")
        finally:
            if lanetest.identity(app) is not None:
                os.kill(app, 9)
            lanetest.release(job, SCRATCH)
            shutil.rmtree(target, ignore_errors=True)

        # A branch that is gone has nothing to discard, tag or not.
        git("branch", "-D", branch, cwd=repo)
        rc, _, err = land_capture(job, "--discard")
        if rc == 0 or "no branch" not in err:
            bad.append(f"--discard of a missing branch was not refused for it: rc={rc} {err!r}")
    return bad


def discard_race_failures() -> list[str]:
    """A commit landing on the branch after the tag check fails the delete; it is never discarded
    untagged. Injected at the worktree remove, after the check and before the branch delete."""
    bad = []
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        job = "racer"
        repo, _, lane, branch = make_lane(Path(tmp), job, merged=False)
        git("add", "-A", cwd=lane)
        git("commit", "-q", "-m", "feat(x): first", cwd=lane)
        git("tag", f"{land.ARCHIVE_PREFIX}{job}", branch, cwd=repo)
        real_run, late = land.run, []

        def racing(args, cwd, *rest):
            if args[:3] == ["git", "worktree", "remove"] and not late:
                tree = git("rev-parse", f"{branch}^{{tree}}", cwd=repo).stdout.strip()
                late.append(git("commit-tree", tree, "-p", branch, "-m", "late", cwd=repo).stdout.strip())
                git("update-ref", f"refs/heads/{branch}", late[0], cwd=repo)
            return real_run(args, cwd, *rest)

        land.run = racing
        try:
            rc, _, _ = land_capture(job, "--discard")
        finally:
            land.run = real_run
        if not late or not late[0]:
            return bad + ["control: the late commit was never made"]
        if rc == 0:
            bad.append("--discard reported success over a commit that landed after its check")
        if git("rev-parse", "--verify", "--quiet", f"refs/heads/{branch}", cwd=repo).stdout.strip() != late[0]:
            bad.append("--discard deleted a branch holding a commit its archive tag lacks")
    return bad


def committed_lane_failures() -> list[str]:
    """A lane whose work is already committed lands with -m: no stage, no commit, the merge, the
    reap and main's graph as for any landing. So does a branch whose worktree is already gone. A
    lane with nothing to commit and nothing main lacks is still refused. Landing, reaping and
    discarding each drop the lane's recorded disposition (worktrees.record_mint)."""
    import worktrees
    bad = []
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        repo, _, lane, branch = make_lane(Path(tmp), "done", merged=False)
        git("add", "-A", cwd=lane)
        git("commit", "-q", "-m", "feat(x): committed in the lane", cwd=lane)
        tip = git("rev-parse", "HEAD", cwd=lane).stdout.strip()
        worktrees.record_mint(str(repo), "done", "card-done")
        rc, out, err = land_capture("done", "--check")
        if rc != 0 or "READY" not in out:
            bad.append(f"--check refused a clean lane holding commits main lacks: {rc} {out}{err}")
        rc, out, err = land_capture("done", "-m", "feat(x): land committed work")
        if rc != 0:
            bad.append(f"-m refused a clean lane holding commits main lacks: {err!r}")
        if "ok commit" in out:
            bad.append(f"-m made a commit in a lane with nothing to commit: {out!r}")
        if git("merge-base", "--is-ancestor", tip, "main", cwd=repo).returncode:
            bad.append("the committed lane's tip is not in main after landing")
        if lane.exists() or git("branch", "--list", branch, cwd=repo).stdout.strip():
            bad.append("landing a committed lane left its worktree or branch")
        graph = Path(lanegraph.graph_json(repo))
        if not graph.is_file() or "b.txt" not in graph.read_text():
            bad.append("landing a committed lane did not rebuild main's graph with its file")
        if "done" in worktrees.lane_config(str(repo)):
            bad.append("landing left the lane's disposition in the git config")

    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        repo, _, lane, branch = make_lane(Path(tmp), "gone", merged=False)
        git("add", "-A", cwd=lane)
        git("commit", "-q", "-m", "feat(x): committed, then its worktree removed", cwd=lane)
        git("worktree", "remove", "--force", str(lane), cwd=repo)
        rc, out, err = land_capture("gone", "-m", "feat(x): land a branch with no worktree")
        if rc != 0:
            bad.append(f"-m refused a branch whose worktree is gone: {err!r}")
        elif git("branch", "--list", branch, cwd=repo).stdout.strip():
            bad.append("landing a worktree-less branch left the branch")

    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        repo, _, lane, _ = make_lane(Path(tmp), "empty", merged=False)
        (lane / "b.txt").unlink()
        rc, _, err = land_capture("empty", "-m", "feat(x): nothing")
        if rc == 0 or "nothing to commit" not in err:
            bad.append(f"-m accepted a lane with nothing to commit and nothing to merge: {err!r}")

    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        repo, _, lane, _ = make_lane(Path(tmp), "reaped")
        worktrees.record_mint(str(repo), "reaped", "card-r")
        if land_main("reaped", "--reap") != 0 or "reaped" in worktrees.lane_config(str(repo)):
            bad.append("--reap left the lane's disposition in the git config")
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
        # The imperative must survive the narrowing to the bare verb.
        "run.rs": "// delete after the run\nfn f() {}\n",
        "merged.py": "# delete once merged\nprint(1)\n",
        "remove.ts": "// remove this file when the probe lands\n",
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
        # Verbatim from hylla-mcp/src/tools/card.rs, which refused a land:
        # past-tense prose DESCRIBES a deletion, it does not ask for one.
        "card.rs": "    /// card deleted after the read began is either all there or not there,\nfn f() {}\n",
        "window.rs": "// The row is deleted when its window closes.\nfn f() {}\n",
        "gone.rs": "// A peer deleted the file before we read it.\nfn f() {}\n",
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
    failures.extend(retry_after_deregister_failures())
    failures.extend(locked_lane_failures())
    failures.extend(live_owner_failures())
    failures.extend(hook_rebuild_failures())
    failures.extend(main_graph_failures())
    failures.extend(real_graphify_failures())
    failures.extend(settle_failures())
    failures.extend(corrupt_index_failures())
    failures.extend(refill_failures())
    failures.extend(unremovable_failures())
    failures.extend(orphan_lane_failures())
    failures.extend(build_dir_failures())
    failures.extend(foreign_reap_failures())
    failures.extend(discard_failures())
    failures.extend(discard_race_failures())
    failures.extend(committed_lane_failures())
    failures.extend(scratch_guard_failures())

    for line in failures:
        print(line)
    print(f"land: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
