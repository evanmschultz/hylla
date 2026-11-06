"""The subject guard must refuse exactly what the commit rules refuse."""

import atexit
import contextlib
import io
import json
import os
import select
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
# A reap runs `gate-run prune` last. A toy repository has no xtask, so a stand-in records where it
# ran and with which target dir; `gate_prune_failures` reads that record.
PRUNE_LOG = os.path.join(BOX, "gate-prune.log")
land.GATE_PRUNE = [sys.executable, "-c",
                   "import os\n"
                   f"open({PRUNE_LOG!r}, 'a').write(os.getcwd() + '\\t' + "
                   "os.environ['CARGO_TARGET_DIR'] + '\\t' + "
                   "os.environ['PATH'].split(os.pathsep)[0] + '\\n')\n"
                   "print('gate-run prune: stand-in')\n"]
REAL_PRUNE_QUEUE, land.PRUNE_QUEUE = land.PRUNE_QUEUE, []
# `land.py pr --gate-run` runs `gate-run accept`; the stand-in records each call and answers as
# FAKE_ACCEPT says: pass (the PASS line, exit 0), fail (exit 1), noline (exit 0, no PASS line) or
# lineexit (the PASS line, exit 3).
ACCEPT_LOG = os.path.join(BOX, "gate-accept.log")
land.GATE_ACCEPT = [sys.executable, "-c",
                    "import json, os, sys\n"
                    f"open({ACCEPT_LOG!r}, 'a').write(json.dumps({{'cwd': os.getcwd(), "
                    "'argv': sys.argv[1:], 'target': os.environ['CARGO_TARGET_DIR'], "
                    "'path0': os.environ['PATH'].split(os.pathsep)[0]}) + '\\n')\n"
                    "mode = os.environ.get('FAKE_ACCEPT', 'pass')\n"
                    "if mode == 'fail':\n"
                    "    sys.exit('gate-run accept: the chain is broken')\n"
                    "if mode != 'noline':\n"
                    "    print('GATE_RUN_ACCEPT: PASS')\n"
                    "sys.exit(3 if mode == 'lineexit' else 0)\n"]
REAL_ACCEPT_QUEUE, land.ACCEPT_QUEUE = land.ACCEPT_QUEUE, []
# `land.py pr --e2e-waiver` on a stamp asks `gate-plan` which tiers the light plan runs; the
# stand-in records each call and prints the recipe's assignments for the tiers FAKE_PLAN lists
# (e2e always off, as the light plan leaves it to the pull request), or fails on `fail`. It prints
# FAKE_SCOPE as `GATE_STAMP_SCOPE=`, shell-quoted as gate_map.rs `sh_quote` does, and no scope line
# when FAKE_SCOPE is unset; FAKE_PLAN_DONE=0 drops the end line, as a plan cut short would.
PLAN_LOG = os.path.join(BOX, "gate-plan.log")
REAL_GATE_PLAN, land.GATE_PLAN = getattr(land, "GATE_PLAN", None), [sys.executable, "-c",
                  "import json, os, sys\n"
                  f"open({PLAN_LOG!r}, 'a').write(json.dumps({{'cwd': os.getcwd(), "
                  "'argv': sys.argv[1:], 'target': os.environ['CARGO_TARGET_DIR']}) + '\\n')\n"
                  "plan = os.environ.get('FAKE_PLAN', 'lint,tests')\n"
                  "if plan == 'fail':\n"
                  "    sys.exit('gate-plan: no merge-base')\n"
                  "scope = os.environ.get('FAKE_SCOPE')\n"
                  "if scope is not None:\n"
                  "    print(\"GATE_STAMP_SCOPE='\" + scope.replace(\"'\", \"'\\\\''\") + \"'\")\n"
                  "for t in plan.split(','):\n"
                  "    print(f\"GATE_RUN_{t.replace('-', '_')}=1\")\n"
                  "print('GATE_RUN_e2e=0')\n"
                  "if os.environ.get('FAKE_PLAN_DONE') != '0':\n"
                  "    print('GATE_PLAN_DONE=1')\n"]
REAL_PLAN_QUEUE, land.PLAN_QUEUE = getattr(land, "PLAN_QUEUE", []), []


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
    """Landing committed work must not start a lane's post-commit writer or main's merge rebuild.

    The writer runs outside the lane, so settling the lane cannot stop a rebuild from a new commit.
    """
    bad = []
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        repo, _, lane, branch = make_lane(Path(tmp), "hook", merged=False)
        git("add", "-A", cwd=lane)
        committed = git("commit", "-q", "-m", "feat(x): intended hook work", cwd=lane)
        if committed.returncode:
            return [f"control: fixture commit failed: {committed.stderr}"]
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
        git("add", "-A", cwd=lane)
        committed = git("commit", "-q", "-m", "feat(x): intended graph work", cwd=lane)
        if committed.returncode:
            return [f"control: fixture commit failed: {committed.stderr}"]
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
                git("add", "-A", cwd=lane)
                committed = git("commit", "-q", "-m", "feat(x): intended graph failure work", cwd=lane)
                if committed.returncode:
                    bad.append(f"control: fixture commit failed: {committed.stderr}")
                    continue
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

        # A normal lane app can keep an executable open without holding Cargo's build lock.
        live = built("hylla-gate-lane-ordinary")
        holder = subprocess.Popen([sys.executable, "-c",
                                   "import sys,time; f=open(sys.argv[1], 'rb'); "
                                   "print('ready', flush=True); time.sleep(300)",
                                   str(next(live.rglob("*.rlib")))],
                                  stdout=subprocess.PIPE, text=True)
        try:
            assert holder.stdout.readline().strip() == "ready"
            if land.clean_build_dirs("ordinary", root=scratch) != 0:
                bad.append("live ordinary app cleanup did not report a deferred clean")
            if not any(live.rglob("*.rlib")):
                bad.append("exact land cleanup removed a live ordinary app's outputs")
        finally:
            holder.terminate()
            holder.wait(timeout=10)
        land.clean_build_dirs("ordinary", root=scratch)
        if any(live.rglob("*.rlib")):
            bad.append("ordinary app outputs were not reclaimed after their holder stopped")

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
        # argparse exits on a flag it does not know; that is a refusal to report, not a crash.
        try:
            rc = land_main(*argv)
        except SystemExit as e:
            rc = e.code if isinstance(e.code, int) else 1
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


def dirty_landing_failures() -> list[str]:
    """Dirty input must not turn a landing request into authority to commit it."""
    import worktrees

    bad = []
    cases = ("untracked", "unstaged", "staged", "partial", "rename")
    for case in cases:
        for check_only in (True, False):
            label = f"dirty {case} {'--check' if check_only else '-m'}"
            with tempfile.TemporaryDirectory(dir=BOX) as tmp:
                root = Path(tmp)
                repo, _, lane, branch = make_lane(root, "dirty", merged=False)

                def checked_git(*args, cwd=lane):
                    done = git(*args, cwd=cwd)
                    if done.returncode:
                        raise AssertionError(f"{label}: fixture git {args!r}: {done.stderr}")
                    return done.stdout

                original = " original -> file .txt"
                (lane / original).write_bytes(b"committed original\n")
                checked_git("add", "-A")
                checked_git("commit", "-q", "-m", "feat(x): committed control")
                checked_git("worktree", "lock", "--reason",
                            worktrees.lock_reason("dirty", os.getpid()), str(lane), cwd=repo)
                worktrees.record_mint(str(repo), "dirty", "card-dirty")
                if case == "untracked":
                    paths = [f" untracked -> file {n} .txt" for n in range(6)]
                    for path in paths:
                        (lane / path).write_bytes(b"untracked bytes\x00\xff\n")
                elif case == "rename":
                    renamed = " renamed -> file .txt"
                    checked_git("mv", "--", original, renamed)
                    paths = [original, renamed]
                else:
                    paths = [original]
                    (lane / original).write_bytes(b"first edit\x00\xff\n")
                    if case in ("staged", "partial"):
                        checked_git("add", "--", original)
                    if case == "partial":
                        (lane / original).write_bytes(b"second edit\x00\xfe\n")

                hook_log = root / "hooks-called"
                common = Path(checked_git("rev-parse", "--git-common-dir", cwd=repo).strip())
                if not common.is_absolute():
                    common = repo / common
                for hook_name in ("pre-commit", "post-commit", "post-merge"):
                    hook = common / "hooks" / hook_name
                    hook.write_text(f"#!{sys.executable}\n"
                                    "from pathlib import Path\n"
                                    f"with Path({str(hook_log)!r}).open('a') as log:\n"
                                    f"    log.write({hook_name!r} + '\\n')\n")
                    hook.chmod(0o755)

                def raw_git(cwd, *args):
                    done = subprocess.run(["git", *args], cwd=cwd, capture_output=True,
                                          env={**os.environ, "GIT_OPTIONAL_LOCKS": "0"})
                    if done.returncode:
                        raise AssertionError(f"{label}: snapshot {args!r}: {done.stderr!r}")
                    return done.stdout

                index = Path(checked_git("rev-parse", "--git-path", "index").strip())
                if not index.is_absolute():
                    index = lane / index

                def snapshot():
                    files = {}
                    for name, checkout in (("main", repo), ("lane", lane)):
                        if checkout.exists():
                            files[name] = {
                                str(p.relative_to(checkout)): p.read_bytes()
                                for p in checkout.rglob("*")
                                if p.is_file() and ".git" not in p.relative_to(checkout).parts
                            }
                    return {
                        "files": files,
                        "index": index.read_bytes() if index.exists() else None,
                        "main index": (common / "index").read_bytes(),
                        "lane HEAD": ((index.parent / "HEAD").read_bytes()
                                      if (index.parent / "HEAD").exists() else None),
                        "refs": raw_git(repo, "show-ref"),
                        "main HEAD": raw_git(repo, "rev-parse", "HEAD"),
                        "registration and lock": raw_git(repo, "worktree", "list", "--porcelain", "-z"),
                        "config": (common / "config").read_bytes(),
                        "hooks": hook_log.read_bytes() if hook_log.exists() else None,
                    }

                calls = []
                real_run = land.run

                def recording_run(args, cwd, env=None):
                    calls.append(tuple(args))
                    return real_run(args, cwd, env)

                with patched_env({"GIT_OPTIONAL_LOCKS": "0"}):
                    before = snapshot()
                    observed_paths = land.landing_dirty_paths(lane)
                    if observed_paths != set(paths):
                        bad.append(f"{label}: exact dirty paths differ: "
                                   f"expected {set(paths)!r}, got {observed_paths!r}")
                    land.run = recording_run
                    try:
                        args = ("--check",) if check_only else ("-m", "feat(x): refuse dirty input")
                        rc, out, err = land_capture("dirty", *args)
                    finally:
                        land.run = real_run
                    after = snapshot()
                if rc != 1 or "REFUSE:" not in out + err:
                    bad.append(f"{label}: expected explicit refusal, got {rc}: {out!r} {err!r}")
                for path in paths:
                    if path not in out + err:
                        bad.append(f"{label}: refusal did not name exact path {path!r}: {out!r} {err!r}")
                for key in before:
                    if before[key] != after[key]:
                        bad.append(f"{label}: changed {key} before refusing")
                forbidden = {"add", "commit", "merge", "update-ref", "branch"}
                for call in calls:
                    if (len(call) > 1 and call[0] == "git" and
                            (call[1] in forbidden or call[1:3] == ("worktree", "remove") or
                             call[1:3] == ("worktree", "unlock"))):
                        bad.append(f"{label}: attempted mutation before refusal: {call!r}")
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


def broken_gitfile(repo: Path, lane: Path) -> None:
    """The state a failed `worktree remove` leaves: git's admin dir for the lane is gone, so the
    lane's `.git` names nothing, while every file is still on disk."""
    admin = Path(git("rev-parse", "--path-format=absolute", "--git-dir", cwd=lane).stdout.strip())
    shutil.rmtree(admin)
    git("worktree", "prune", cwd=repo)


def recover_failures() -> list[str]:
    """Card 1f510dca: a lane git deregistered while its files stayed ("gitfile does not point to a
    valid repository") is reaped once every file in it matches the merged branch, and refused,
    naming the files, when one differs. Real repository, real admin dir removed."""
    bad = []
    for case in ("matches", "modified", "untracked", "in-run"):
        with tempfile.TemporaryDirectory(dir=BOX) as tmp:
            name = f"rec{case.replace('-', '')}"
            repo, _, lane, branch = make_lane(Path(tmp), name)
            # Build output (ignored) and a file the failed remove already deleted are no loss.
            (lane / "target").mkdir()
            (lane / "target" / "out.bin").write_text("built\n")
            if case != "in-run":
                (lane / "src" / "lib.rs").unlink()
            if case == "modified":
                (lane / "b.txt").write_text("changed after the merge\n")
            if case == "untracked":
                (lane / "notes.md").write_text("never committed\n")
            if case == "in-run":
                real_run, fired = land.run, []

                def racing(args, cwd, *rest):
                    if args[:3] == ["git", "worktree", "remove"] and not fired:
                        fired.append(True)
                        broken_gitfile(repo, lane)
                        (lane / "src" / "lib.rs").unlink()
                        return subprocess.CompletedProcess(
                            args, 255, "", f"error: failed to delete '{lane}': Directory not "
                            "empty\n")
                    return real_run(args, cwd, *rest)

                land.run = racing
                try:
                    rc, _, err = land_capture(name, "--reap")
                finally:
                    land.run = real_run
                if not fired:
                    bad.append("in-run: control: the injected failed remove never fired")
            else:
                broken_gitfile(repo, lane)
                if git("status", "--porcelain", cwd=lane).returncode == 0:
                    bad.append(f"{case}: control: git status still works in the broken lane")
                rc, _, err = land_capture(name, "--reap")
            branch_left = git("branch", "--list", branch, cwd=repo).stdout.strip()
            if case in ("matches", "in-run"):
                if rc != 0:
                    bad.append(f"{case}: --reap refused a deregistered lane matching its merged "
                               f"branch: {err!r}")
                if lane.exists():
                    bad.append(f"{case}: --reap left the deregistered lane on disk")
                if branch_left:
                    bad.append(f"{case}: --reap left the merged branch")
            else:
                culprit = "b.txt" if case == "modified" else "notes.md"
                if rc == 0:
                    bad.append(f"{case}: --reap removed a deregistered lane holding a difference")
                if culprit not in err:
                    bad.append(f"{case}: the refusal does not name {culprit}: {err!r}")
                if not (lane / culprit).is_file():
                    bad.append(f"{case}: --reap deleted {culprit}")
                if not branch_left:
                    bad.append(f"{case}: --reap deleted the branch of a lane it refused")
    return bad


WRITER_HOLD = (
    "import sys, time\n"
    "with open(sys.argv[1], 'w') as fh:\n"
    "    fh.write('x')\n"
    "    fh.flush()\n"
    "    time.sleep(float(sys.argv[2]))\n"
)


def writer_wait_failures() -> list[str]:
    """Card 1f510dca: the reap waits for EVERY process that can write into the lane before git
    deregisters it — a file held open for writing, and a detached graphify run naming the lane
    from outside it — and a writer outliving the bound fails the reap with the lane still
    registered and its branch kept."""
    bad = []
    saved = land.SETTLE_S
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        # Not graphify, cwd outside the lane, a file under it open for writing.
        _, _, lane, _ = make_lane(Path(tmp), "holder")
        (lane / "target").mkdir()
        hold = Path(tmp) / "hold.py"
        # The writer must survive both the control listing and the reap's own listing.
        hold.write_text("import sys\n"
                        "with open(sys.argv[1], 'w') as fh:\n"
                        "    fh.write('x')\n"
                        "    fh.flush()\n"
                        "    sys.stdout.buffer.write(b'R')\n"
                        "    sys.stdout.buffer.flush()\n"
                        "    sys.stdin.buffer.read()\n")
        proc = subprocess.Popen([sys.executable, "-B", str(hold), str(lane / "target" / "w.log")],
                                cwd="/", start_new_session=True,
                                stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        real_processes, observed = land.lane_processes, []

        def release_observed_writer(path):
            result = real_processes(path)
            if path == lane and proc.pid in result[0]:
                observed.append(proc.pid)
                if not proc.stdin.closed:
                    proc.stdin.close()
            return result

        try:
            assert select.select([proc.stdout], [], [], 30)[0], "writer readiness timed out"
            assert os.read(proc.stdout.fileno(), 1) == b"R", "writer exited before readiness"
            if proc.pid not in real_processes(lane)[0]:
                bad.append("a process holding a lane file open for writing is not read as a writer")
            land.lane_processes = release_observed_writer
            rc, out, err = land_capture("holder", "--reap")
            if not observed:
                bad.append("control: the reap's real listing never observed the writer")
        finally:
            land.lane_processes = real_processes
            if not proc.stdin.closed:
                proc.stdin.close()
            try:
                assert proc.wait(timeout=30) == 0, "writer did not exit cleanly after release"
            finally:
                proc.stdout.close()
        if rc != 0:
            bad.append(f"--reap failed while a writer finished inside the bound: {err!r}")
        if str(proc.pid) not in out:
            bad.append(f"--reap did not name the writer it waited for: {out!r}")
        if lane.exists():
            bad.append("--reap left the lane after waiting for its writer")

    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        # graphify's detached rebuild: cwd `/`, the lane only in its argv, nothing open yet.
        _, _, lane, _ = make_lane(Path(tmp), "detached")
        writer = Path(tmp) / "graphify-writer.py"
        writer.write_text(WRITER)
        proc = subprocess.Popen([sys.executable, "-B", str(writer), str(lane), "1.5", "0.3"],
                                cwd="/", start_new_session=True)
        time.sleep(0.3)
        rc, _, err = land_capture("detached", "--reap")
        proc.wait(timeout=30)
        time.sleep(0.3)
        if rc != 0:
            bad.append(f"--reap failed while a detached graphify run finished in the bound: {err!r}")
        if lane.exists():
            bad.append(f"a detached graphify run naming the lane recreated it: "
                       f"{sorted(os.listdir(lane))}")

    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        repo, _, lane, branch = make_lane(Path(tmp), "outlives")
        (lane / "target").mkdir()
        hold = Path(tmp) / "hold.py"
        hold.write_text(WRITER_HOLD)
        proc = subprocess.Popen([sys.executable, "-B", str(hold), str(lane / "target" / "w.log"),
                                 "120"], cwd="/", start_new_session=True)
        land.SETTLE_S = 1.5
        try:
            time.sleep(0.5)
            rc, _, err = land_capture("outlives", "--reap")
            if rc == 0:
                bad.append("--reap succeeded while a writer outlived the bound")
            if str(proc.pid) not in err:
                bad.append(f"the refusal does not name the live writer: {err!r}")
            if not land.registered(lane) or not (lane / "b.txt").is_file():
                bad.append("--reap deregistered or emptied a lane a writer still held")
            if not git("branch", "--list", branch, cwd=repo).stdout.strip():
                bad.append("--reap deleted the branch while a writer held the lane")
        finally:
            proc.kill()
            proc.wait()
            land.SETTLE_S = saved
        # Positive control: with the writer gone the same reap goes through.
        if land_main("outlives", "--reap") != 0 or lane.exists():
            bad.append("control: --reap still refused once the writer had ended")
    return bad


# Answers a stand-in `lsof` gives to land's listing of every open file: (script, what the refusal
# must say). None of them is lsof's word, so none may read as "no writers".
LISTING_FAKES = {
    "garbage": ("printf 'abc\\n'\nexit 0\n", "not an -Fpfan listing"),
    "pid-plus-garbage": ("printf 'p4242\\nf3\\naw\\nn/x\\njunk\\n'\nexit 0\n",
                         "not an -Fpfan listing"),
    "pid-not-a-number": ("printf 'pabc\\nf3\\naw\\nn/x\\n'\nexit 0\n", "not an -Fpfan listing"),
    "pid-zero": ("printf 'p0\\nf3\\naw\\nn/x\\n'\nexit 0\n", "not an -Fpfan listing"),
    "first-line-not-a-pid": ("printf 'f3\\naw\\nn/x\\n'\nexit 0\n", "not an -Fpfan listing"),
    "name-before-a-file": ("printf 'p4242\\nn/x\\n'\nexit 0\n", "not an -Fpfan listing"),
    "exit1-stderr": ("printf 'p4242\\nf3\\naw\\nn/x\\n'\necho 'lsof: WARNING odd' >&2\nexit 1\n",
                     "exit 1: lsof: WARNING odd"),
    "exit1-listed": ("printf 'p4242\\nf3\\naw\\nn/x\\n'\nexit 1\n", "exit 1"),
    "exit1-empty": ("exit 1\n", "exit 1"),
    "empty-exit0": ("exit 0\n", "exited 0 but listed nothing"),
    "empty-with-error": ("echo 'lsof: cannot stat' >&2\nexit 2\n", "exit 2: lsof: cannot stat"),
    "not-utf8": ("printf 'p4242\\nf3\\naw\\nn/x\\377\\n'\nexit 0\n", "not UTF-8"),
    # Real `lsof -Fpfan` gives each file exactly one `a` line, right after its `f` line, valued
    # ' ', r, w or u. Each answer below names a file under the lane (@LANE@), so one read as a
    # listing hides that file's writer and the reap goes through.
    "access-garbled": ("printf 'p4242\\nf3\\naZ\\nn@LANE@/w.log\\n'\nexit 0\n",
                       "not an -Fpfan listing"),
    "access-two-modes": ("printf 'p4242\\nf3\\narw\\nn@LANE@/w.log\\n'\nexit 0\n",
                         "not an -Fpfan listing"),
    "access-empty": ("printf 'p4242\\nf3\\na\\nn@LANE@/w.log\\n'\nexit 0\n",
                     "not an -Fpfan listing"),
    "access-missing": ("printf 'p4242\\nf3\\nn@LANE@/w.log\\n'\nexit 0\n", "not an -Fpfan listing"),
    "access-after-name": ("printf 'p4242\\nf3\\nn@LANE@/w.log\\naw\\n'\nexit 0\n",
                          "not an -Fpfan listing"),
    "access-twice": ("printf 'p4242\\nf3\\nar\\naw\\nn@LANE@/w.log\\n'\nexit 0\n",
                     "not an -Fpfan listing"),
    "access-nul": ("printf 'p4242\\nf3\\naw\\000\\nn@LANE@/w.log\\n'\nexit 0\n",
                   "not an -Fpfan listing"),
    "access-last-file-cut": ("printf 'p4242\\nf3\\naw\\nn@LANE@/w.log\\nf4\\naw\\n'\nexit 0\n",
                             "not an -Fpfan listing"),
    "blank-in-record": ("printf 'p4242\\nf3\\naw\\n\\nn@LANE@/w.log\\n'\nexit 0\n",
                        "not an -Fpfan listing"),
    "name-twice": ("printf 'p4242\\nf3\\naw\\nn/x\\nn@LANE@/w.log\\n'\nexit 0\n",
                   "not an -Fpfan listing"),
    "nul-in-name": ("printf 'p4242\\nf3\\naw\\nn@LANE@/w\\000.log\\n'\nexit 0\n",
                    "not an -Fpfan listing"),
    # A blank line where the a or the n line is owed fills no field: read as the a line, the
    # writer's mode is lost and its file reads as "not a writer".
    "blank-for-access": ("printf 'p4242\\nf3\\n\\nn@LANE@/w.log\\n'\nexit 0\n",
                         "not an -Fpfan listing"),
    "blank-for-name": ("printf 'p4242\\nf3\\naw\\n\\nf4\\naw\\nn@LANE@/w.log\\n'\nexit 0\n",
                       "not an -Fpfan listing"),
    # Real lsof ends every answer with a newline, so one without it was cut short.
    "no-final-newline": ("printf 'p4242\\nf3\\naw\\nn@LANE@/w.log'\nexit 0\n",
                         "not an -Fpfan listing"),
    # Real lsof escapes a CR in a name and ends lines with "\n" alone, so a raw CR is never its
    # word. Read as a line end, a name ending in "<CR>p<land's own pid>" makes the writer's next
    # file land's own, and CRLF line ends would read as lsof's listing.
    "cr-in-name": (f"printf 'p4242\\nf4\\nar\\nn/tmp/evil\\rp{os.getpid()}\\nf3\\naw\\n"
                   "n@LANE@/w.log\\n'\nexit 0\n", "not an -Fpfan listing"),
    "crlf": ("printf 'p4242\\r\\nf3\\r\\naw\\r\\nn@LANE@/w.log\\r\\n'\nexit 0\n",
             "not an -Fpfan listing"),
}

# Characters str.splitlines breaks a line at and lsof does not, as printf octal escapes. Real lsof
# prints U+2028 and U+2029 raw in a file name and escapes the rest; a reader must split at "\n"
# alone whichever it is given.
LINE_BREAKS = {"U+2028": "\\342\\200\\250", "U+2029": "\\342\\200\\251", "U+0085": "\\302\\205",
               "x0b": "\\013", "x0c": "\\014", "x1c": "\\034", "x1d": "\\035", "x1e": "\\036"}


def fake_listing(name: str, body: str) -> str:
    path = os.path.join(BOX, f"fake-lsof-listing-{name}")
    with open(path, "w", encoding="utf-8") as fh:
        fh.write("#!/bin/sh\n" + body)
    os.chmod(path, 0o755)
    return path


def writer_listing_failures() -> list[str]:
    """Land's listing of the processes that can write into a lane trusts only a whole lsof
    `-Fpfan` listing (`land.listing_failure`). Garbage, a pid plus garbage, a failed exit and bytes
    that are not UTF-8 each refuse naming lsof, never "no writers", and a reap then deregisters
    nothing and keeps the branch. Controls: a well-formed stand-in listing names its writer; the
    real lsof is `writer_wait_failures`."""
    bad = []
    saved = lanetest.LSOF
    for name, (body, says) in LISTING_FAKES.items():
        # A lane of its own per answer: one reaped by mistake must not hide the next case.
        with tempfile.TemporaryDirectory(dir=BOX) as tmp:
            repo, _, lane, branch = make_lane(Path(tmp), "listing")
            lsof = fake_listing(name, body.replace("@LANE@", str(lane)))
            lanetest.LSOF = lsof
            try:
                try:
                    got = land.lane_processes(lane)
                    bad.append(f"lsof {name}: the listing was read as {got}, not refused")
                except land.Refusal as e:
                    if lsof not in str(e) or says not in str(e):
                        bad.append(f"lsof {name}: the refusal does not name lsof and {says!r}: {e}")
                except Exception as e:  # noqa: BLE001 - any other class is the defect named
                    bad.append(f"lsof {name}: raised {type(e).__name__}, not a Refusal: {e}")
                try:
                    rc, _, err = land_capture("listing", "--reap")
                except Exception as e:  # noqa: BLE001 - any other class is the defect named
                    rc, err = None, f"{type(e).__name__}: {e}"
            finally:
                lanetest.LSOF = saved
            if rc == 0:
                bad.append(f"lsof {name}: --reap succeeded on a listing that is not lsof's")
            if rc is None or "cannot list the processes working in" not in err or lsof not in err:
                bad.append(f"lsof {name}: --reap did not refuse naming the listing: {err!r}")
            if not land.registered(lane) or not (lane / "b.txt").is_file():
                bad.append(f"lsof {name}: --reap deregistered or emptied the lane")
            if not git("branch", "--list", branch, cwd=repo).stdout.strip():
                bad.append(f"lsof {name}: --reap deleted the branch")
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        _, _, lane, _ = make_lane(Path(tmp), "listing")
        good = fake_listing("good", f"printf 'p4242\\nfcwd\\nar\\nn/\\nf3\\naw\\nn{lane}/w.log\\n"
                                    f"p4343\\nfcwd\\nar\\nn{lane}\\n'\nexit 0\n")
        lanetest.LSOF = good
        try:
            got = land.lane_processes(lane)
        except Exception as e:  # noqa: BLE001 - the control names whatever it raised
            got = f"{type(e).__name__}: {e}"
        finally:
            lanetest.LSOF = saved
        if got != ([4242], [4343]):
            bad.append(f"control: a well-formed listing is not read as writer 4242, parked 4343: "
                       f"{got!r}")
        if land_main("listing", "--reap") != 0 or lane.exists():
            bad.append("control: --reap with the real lsof did not reap the lane")
    return bad


def line_break_name_failures() -> list[str]:
    """A file name holding a character str.splitlines breaks at (U+2028 and its kin) is one line
    of lsof's listing, so its tail never reads as a process line. Read as one, a name ending in
    "p<land's own pid>" makes the writer's next file land's own, which land drops as its own
    ancestry, and the reap deregisters a lane something writes into. The real lsof proves it for
    the characters it prints raw (U+2028, U+2029); a stand-in proves the rest, which real lsof
    escapes. A CR name under the real lsof proves its escape is read as the name, never refused
    as a raw CR."""
    bad = []
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        _, _, lane, _ = make_lane(Path(tmp), "linebreak")
        (lane / "target").mkdir()
        for name, char in (("U+2028", chr(0x2028)), ("U+2029", chr(0x2029)), ("CR", "\r")):
            evil = os.path.join(tmp, f"evil{char}p{os.getpid()}")
            hold = Path(tmp) / "hold-two.py"
            hold.write_text("import sys, time\n"
                            "a = open(sys.argv[1], 'w')\n"
                            "b = open(sys.argv[2], 'w')\n"
                            "print(1, flush=True)\n"
                            "time.sleep(float(sys.argv[3]))\n")
            proc = subprocess.Popen([sys.executable, "-B", str(hold), evil,
                                     str(lane / "target" / "w.log"), "60"], cwd="/",
                                    stdout=subprocess.PIPE, text=True, start_new_session=True)
            try:
                proc.stdout.readline()
                try:
                    got = land.lane_processes(lane)
                except land.Refusal as e:
                    got = f"Refusal: {e}"
                if not isinstance(got, tuple) or proc.pid not in got[0]:
                    bad.append(f"real lsof, a {name} name: writer {proc.pid} not read: {got!r}")
            finally:
                proc.kill()
                proc.wait()
    saved = lanetest.LSOF
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        _, _, lane, _ = make_lane(Path(tmp), "linebreak")
        for name, octal in LINE_BREAKS.items():
            lsof = fake_listing(f"break-{name}",
                                f"printf 'p4242\\nf4\\nar\\nn/tmp/evil{octal}p{os.getpid()}\\n"
                                f"f3\\naw\\nn{lane}/w.log\\n'\nexit 0\n")
            lanetest.LSOF = lsof
            try:
                got = land.lane_processes(lane)
            except Exception as e:  # noqa: BLE001 - the case names whatever it raised
                got = f"{type(e).__name__}: {e}"
            finally:
                lanetest.LSOF = saved
            if got != ([4242], []):
                bad.append(f"a {name} name: the listing is not read as writer 4242: {got!r}")
    return bad


# A stand-in for `gh` at the true boundary: GitHub. It records every argv, answers from a state
# file, and on `pr merge` makes the merge commit in the real local bare remote, as GitHub would.
FAKE_GH = r'''#!{python}
import json, os, subprocess, sys, time
args = sys.argv[1:]
state_path = os.environ["FAKE_GH_STATE"]
state = json.load(open(state_path)) if os.path.exists(state_path) else {{}}
with open(os.environ["FAKE_GH_LOG"], "a") as fh:
    fh.write(json.dumps(args) + "\n")
remote = os.environ["FAKE_GH_REMOTE"]
def save():
    json.dump(state, open(state_path, "w"))
def git(*a):
    return subprocess.run(["git", f"--git-dir={{remote}}", *a], capture_output=True, text=True,
                          check=True).stdout.strip()
if args[:2] == ["pr", "list"]:
    head = args[args.index("--head") + 1]
    if state.get("open") and state.get("head") == head:
        print(state["url"])
elif args[:2] == ["pr", "create"]:
    if os.environ.get("FAKE_GH_CREATE") == "fail":
        print("GraphQL: could not create", file=sys.stderr)
        sys.exit(1)
    state.update(open=True, head=args[args.index("--head") + 1], url="https://github.com/o/r/pull/7")
    save()
    print("Creating pull request\n" + state["url"])
elif args[:2] == ["pr", "view"]:
    fields = args[args.index("--json") + 1]
    if fields == "headRefOid":
        head = git("rev-parse", "refs/heads/" + state["head"])
        if os.environ.get("FAKE_GH_HEADMOVE"):
            head = "f" * 40
        print(json.dumps({{"headRefOid": head}}))
    else:
        view = {{"state": "MERGED" if state.get("merged") else "OPEN",
                "autoMergeRequest": {{"mergeMethod": "MERGE"}} if state.get("auto") else None}}
        if "id" in fields.split(","):
            view["id"] = "PR_node7"
        print(json.dumps(view))
elif args[:2] == ["api", "graphql"]:
    # GitHub's GraphQL endpoint, for the two merge-queue operations gh has no command for.
    query = next(a[len("query="):] for a in args if a.startswith("query="))
    node = next(a[len("id="):] for a in args if a.startswith("id="))
    mode = os.environ.get("FAKE_GH_QUEUE", "ok")
    if node != "PR_node7" or mode == "readfail":
        print("GraphQL: Could not resolve to a node", file=sys.stderr)
        sys.exit(1)
    if "dequeuePullRequest" in query:
        if mode == "dequeuefail":
            print("GraphQL: dequeue refused", file=sys.stderr)
            sys.exit(1)
        state["queued"] = False
        save()
        print(json.dumps({{"data": {{"dequeuePullRequest": {{"clientMutationId": None}}}}}}))
    else:
        entry = {{"id": "MQE_1"}} if state.get("queued") else None
        print(json.dumps({{"data": {{"node": {{"mergeQueueEntry": entry}}}}}}))
elif args[:1] == ["api"]:
    # GitHub's check runs for one commit, filtered to one name, as `gh api` prints them.
    mode = os.environ.get("FAKE_GH_CHECKS", "pass")
    sha = args[1].split("/commits/")[1].split("/")[0]
    state["api"] = state.get("api", 0) + 1
    save()
    run = {{"id": 1, "name": "ci-result", "head_sha": sha, "status": "completed",
           "conclusion": "success"}}
    if mode == "fail":
        run["conclusion"] = "failure"
    if mode == "hang":
        run.update(status="in_progress", conclusion=None)
    if mode == "othersha":
        run["head_sha"] = "e" * 40
    runs = [run]
    if mode == "missing" or (mode == "late" and state["api"] == 1):
        runs = []
    if mode == "rerun":
        # An older failed run and the newer green re-run: the newest decides.
        runs = [dict(run, id=1, conclusion="failure"), dict(run, id=2)]
    print(json.dumps({{"total_count": len(runs), "check_runs": runs}}))
elif args[:2] == ["pr", "checks"]:
    mode = os.environ.get("FAKE_GH_CHECKS", "pass")
    state["checks"] = state.get("checks", 0) + 1
    save()
    rows = [{{"name": "ci-result", "bucket": "pass"}},
            {{"name": "dependency security", "bucket": "pass"}}]
    code = 0
    if mode == "reqfail":
        rows[1]["bucket"], code = "fail", 1
    if mode == "reqpending" and state["checks"] == 1:
        rows[1]["bucket"], code = "pending", 8
    print(json.dumps(rows))
    sys.exit(code)
elif args[:2] == ["pr", "merge"]:
    if "--disable-auto" in args:
        state["auto"] = False
        save()
        sys.exit(0)
    want = args[args.index("--match-head-commit") + 1]
    head = git("rev-parse", "refs/heads/" + state["head"])
    if head != want or "--merge" not in args:
        print(f"head {{head}} does not match {{want}}", file=sys.stderr)
        sys.exit(1)
    merge_mode = os.environ.get("FAKE_GH_MERGE", "ok")
    if merge_mode == "auto":
        # What gh does when the base asks for it: auto-merge on, exit 0, nothing merged.
        state["auto"] = True
        save()
        sys.exit(0)
    if merge_mode == "queue":
        # What gh does on a base that requires a merge queue: the request joins it, exit 0.
        state["queued"] = True
        save()
        sys.exit(0)
    if merge_mode == "open":
        # Exit 0 and nothing merged, with no queue holding it.
        sys.exit(0)
    env = dict(os.environ, GIT_AUTHOR_NAME="gh", GIT_AUTHOR_EMAIL="gh@x",
               GIT_COMMITTER_NAME="gh", GIT_COMMITTER_EMAIL="gh@x")
    tree = git("rev-parse", head + "^{{tree}}")
    main = git("rev-parse", "refs/heads/main")
    merge = subprocess.run(["git", f"--git-dir={{remote}}", "commit-tree", tree, "-p", main, "-p",
                            head, "-m", "Merge pull request #7"], capture_output=True, text=True,
                           env=env, check=True).stdout.strip()
    git("update-ref", "refs/heads/main", merge, main)
    if os.environ.get("FAKE_GH_AUTODELETE"):
        git("update-ref", "-d", "refs/heads/" + state["head"])
    state["open"] = False
    state["merged"] = True
    save()
elif args[:2] == ["pr", "comment"]:
    if not state.get("open") or args[2] != state.get("url") or "--body" not in args:
        print(f"no open pull request {{args[2:3]}}", file=sys.stderr)
        sys.exit(1)
    print(state["url"] + "#issuecomment-1")
else:
    print(f"fake gh: unexpected {{args}}", file=sys.stderr)
    sys.exit(2)
'''


def pr_setup(root: Path, name: str) -> tuple[Path, Path, Path, dict]:
    """(repo, remote, log, env): a lane landed on local main, a real bare remote holding main's
    previous tip, a pre-receive log of every push, and a fake gh first on PATH."""
    repo, _, _, _ = make_lane(root, name, merged=False)
    lane = land.LANES / f"{land.PREFIX}{name}"
    git("add", "-A", cwd=lane)
    git("commit", "-q", "-m", "feat(x): lane work", cwd=lane)
    remote = root / "remote.git"
    git("init", "-q", "--bare", "-b", "main", str(remote), cwd=root)
    pushes = root / "pushes.log"
    hook = remote / "hooks" / "pre-receive"
    hook.write_text(f"#!/bin/sh\ncat >> '{pushes}'\n")
    hook.chmod(0o755)
    git("remote", "add", "origin", str(remote), cwd=repo)
    git("push", "-q", "origin", "main", cwd=repo)
    pushes.write_text("")
    git("merge", "--no-ff", "-q", f"{land.BRANCH_PREFIX}{name}", "-m", "merge: lane work", cwd=repo)
    git("worktree", "remove", "--force", str(lane), cwd=repo)
    # A pre-push hook that refuses and leaves a mark: a push without --no-verify fails on it.
    hooks = root / "hooks"
    hooks.mkdir()
    (hooks / "pre-push").write_text(f"#!/bin/sh\necho ran >> '{root / 'pre-push.ran'}'\nexit 1\n")
    (hooks / "pre-push").chmod(0o755)
    git("config", "core.hooksPath", str(hooks), cwd=repo)
    record_gate_pass(repo, git("rev-parse", "main", cwd=repo).stdout.strip())
    fakebin = root / "fakebin"
    fakebin.mkdir()
    (fakebin / "gh").write_text(FAKE_GH.format(python=sys.executable))
    (fakebin / "gh").chmod(0o755)
    log = root / "gh.log"
    env = {"PATH": f"{fakebin}{os.pathsep}{os.environ['PATH']}", "FAKE_GH_LOG": str(log),
           "FAKE_GH_STATE": str(root / "gh-state.json"), "FAKE_GH_REMOTE": str(remote)}
    return repo, remote, pushes, env


def stamp_path(repo: Path, sha: str) -> Path:
    tree = git("rev-parse", f"{sha}^{{tree}}", cwd=repo).stdout.strip()
    common = git("rev-parse", "--path-format=absolute", "--git-common-dir", cwd=repo).stdout.strip()
    return Path(common) / land.GATE_STAMP_DIR / f"{tree}.json"


def record_gate_pass(repo: Path, sha: str, flakes: list[str] | None = None,
                     tiers: list[str] | None = None, scope: dict | None = None,
                     more: list[dict] | None = None) -> None:
    """The record the §2.1 gate writes on a PASS at `sha` (xtask/src/gate_stamp.rs), in its
    format: what `land.py pr` must find before it sends anything. `more` adds further passes of
    the same tree, as later gate runs append them."""
    path = stamp_path(repo, sha)
    path.parent.mkdir(parents=True, exist_ok=True)
    tree = path.stem
    path.write_text(json.dumps({"schema": 2, "tree": tree, "passes": [
        {"head": sha, "gate": "hylla-gate",
         "tiers": ["lint", "tests", "e2e"] if tiers is None else tiers,
         "scope": {"merge_base": sha} if scope is None else scope,
         "flakes": flakes or [],
         # A light gate's PASS leaves the e2e its change reaches to the pull request's CI.
         "left_to_ci": [] if tiers is None or "e2e" in tiers else ["e2e"]},
        *(more or [])]}))


def plan_scope(merge_base: str, ci: str | None = None) -> dict:
    """A scope of gate_map.rs `stamp_scope`'s shape, plus the shell plan's backend base."""
    return {"merge_base": merge_base, "arguments": ["GATE_TEST_SCOPE=(-p 'x')"],
            "environment": {"CI": ci, "RUSTFLAGS": None},
            "features": ["workspace:all-features"], "config": "bound by the tree id",
            "backend_base": merge_base}


@contextlib.contextmanager
def patched_env(env: dict):
    saved = {k: os.environ.get(k) for k in env}
    os.environ.update(env)
    try:
        yield
    finally:
        for k, v in saved.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v


def gh_calls(root: Path) -> list[list[str]]:
    path = root / "gh.log"
    return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []


def pr_failures() -> list[str]:
    """DL-675: `land.py pr` lands local main through ONE pull request and never pushes main.

    A real local bare remote (its pre-receive hook logs every push) and a fake `gh` first on PATH,
    which records argv and merges in that remote as GitHub would. Nothing reaches GitHub."""
    bad = []
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        root = Path(tmp)
        repo, remote, pushes, env = pr_setup(root, "prpass")
        sha = git("rev-parse", "main", cwd=repo).stdout.strip()
        batch = f"{land.PR_BRANCH_PREFIX}{sha[:12]}"
        before = git("--git-dir", str(remote), "rev-parse", "main", cwd=root).stdout.strip()
        # The gate re-ran a load flake on this head (DL-600); the pull request must name it.
        flake = "playwright.config.ts [desktop-1280x800] › board.spec.ts › a card opens"
        record_gate_pass(repo, sha, [flake])
        with patched_env(env):
            rc, out, err = land_capture("pr", "--timeout", "30", "--interval", "1")
        calls = gh_calls(root)
        if not calls:
            return ["control: the fake gh was never called (is it first on PATH?)"]
        if rc != 0:
            bad.append(f"pr: a green landing failed: {err!r}")
        made = next((c for c in calls if c[:2] == ["pr", "create"]), [])
        body = made[made.index("--body") + 1] if "--body" in made else ""
        if f"- `{flake}`" not in body or "1 load flake(s)" not in body:
            bad.append(f"pr: the pull request's body does not name the gate's flake: {body!r}")
        if f"1 flakes re-run: {flake}" not in out:
            bad.append(f"pr: the run does not say which flakes the gate re-ran: {out!r}")
        remote_main = git("--git-dir", str(remote), "rev-parse", "main", cwd=root).stdout.strip()
        if git("merge-base", "--is-ancestor", sha, remote_main, cwd=repo).returncode:
            bad.append("pr: the remote's main does not hold the landed tip")
        if git("rev-parse", "main", cwd=repo).stdout.strip() != remote_main:
            bad.append("pr: local main was not fast-forwarded to the remote's")
        pushed = pushes.read_text()
        if "refs/heads/main" in pushed:
            bad.append(f"pr: something pushed main directly: {pushed!r}")
        if f"refs/heads/{batch}" not in pushed:
            bad.append(f"pr: the batch branch {batch} was never pushed: {pushed!r}")
        if git("--git-dir", str(remote), "branch", "--list", batch, cwd=root).stdout.strip():
            bad.append("pr: the batch branch was left on the remote")
        kinds = [c[:1] if c[0] == "api" else c[:2] for c in calls]
        if kinds != [["pr", "list"], ["pr", "create"], ["pr", "view"], ["api"], ["pr", "checks"],
                     ["pr", "merge"], ["pr", "view"]]:
            bad.append(f"pr: unexpected gh sequence {kinds}")
        create = next((c for c in calls if c[:2] == ["pr", "create"]), [])
        if create[create.index("--base") + 1:][:1] != ["main"] or \
                create[create.index("--head") + 1:][:1] != [batch]:
            bad.append(f"pr: gh pr create was not base main, head {batch}: {create}")
        api = next((c for c in calls if c[0] == "api"), ["api", ""])
        if f"/commits/{sha}/check-runs" not in api[1] or "check_name=ci-result" not in api[1]:
            bad.append(f"pr: the wait does not read ci-result on the landed sha: {api}")
        checks = next((c for c in calls if c[:2] == ["pr", "checks"]), [])
        if "--required" not in checks or "--watch" in checks:
            bad.append(f"pr: the required checks are not read once per look: {checks}")
        merge = next((c for c in calls if c[:2] == ["pr", "merge"]), [])
        if merge[-3:] != ["--merge", "--match-head-commit", sha]:
            bad.append(f"pr: the merge is not --merge --match-head-commit <tip>: {merge}")
        if "--auto" in merge or "--admin" in merge:
            bad.append(f"pr: the merge asks for auto-merge or an admin bypass: {merge}")
        if (root / "pre-push.ran").exists():
            bad.append("pr: a push ran the pre-push hook; DL-436 item 2 pushes with --no-verify")
        if before == remote_main:
            bad.append("control: the remote's main never moved")

        # Nothing left to land: refused before any push or gh call.
        n_calls, n_pushed = len(calls), pushes.read_text()
        with patched_env(env):
            rc, _, err = land_capture("pr", "--timeout", "30")
        if rc == 0 or "nothing" not in err:
            bad.append(f"pr: a run with nothing to land was not refused: {err!r}")
        if len(gh_calls(root)) != n_calls or pushes.read_text() != n_pushed:
            bad.append("pr: a run with nothing to land still pushed or called gh")

    # Every way the checks can fail to say "ci-result passed on exactly this head": none merges.
    for mode, extra, expect in (
            ("fail", {}, "`ci-result` ended failure"),
            ("hang", {}, "no verdict within 2s"),
            ("missing", {}, "`ci-result` has not been reported"),
            ("othersha", {}, "`ci-result` has not been reported"),
            ("reqfail", {}, "required check(s) failed: dependency security"),
            ("pass", {"FAKE_GH_HEADMOVE": "1"}, "something pushed to the batch branch")):
        with tempfile.TemporaryDirectory(dir=BOX) as tmp:
            root = Path(tmp)
            label = mode + ("-headmove" if extra else "")
            repo, remote, pushes, env = pr_setup(root, f"pr{label.replace('-', '')}")
            sha = git("rev-parse", "main", cwd=repo).stdout.strip()
            remote_before = git("--git-dir", str(remote), "rev-parse", "main", cwd=root).stdout
            started = time.monotonic()
            with patched_env({**env, **extra, "FAKE_GH_CHECKS": mode}):
                rc, _, err = land_capture("pr", "--timeout", "2", "--interval", "1")
            if rc == 0:
                bad.append(f"pr {label}: a landing whose checks did not pass succeeded")
            if expect not in err:
                bad.append(f"pr {label}: the failure does not say {expect!r}: {err!r}")
            if "left open and unmerged" not in err:
                bad.append(f"pr {label}: the failure does not say the request is left open: "
                           f"{err!r}")
            if time.monotonic() - started > 20:
                bad.append(f"pr {label}: the checks timeout did not bound the wait")
            if any(c[:2] == ["pr", "merge"] for c in gh_calls(root)):
                bad.append(f"pr {label}: merged a pull request whose checks did not pass")
            if git("--git-dir", str(remote), "rev-parse", "main", cwd=root).stdout != remote_before:
                bad.append(f"pr {label}: the remote's main moved")
            if "refs/heads/main" in pushes.read_text():
                bad.append(f"pr {label}: fell back to pushing main")
            if git("rev-parse", "main", cwd=repo).stdout.strip() != sha:
                bad.append(f"pr {label}: local main moved")
            if mode == "fail":
                # A re-run once the checks are green reuses the batch branch and its request.
                with patched_env({**env, "FAKE_GH_CHECKS": "pass", "FAKE_GH_AUTODELETE": "1"}):
                    rc, out, err = land_capture("pr", "--timeout", "30", "--interval", "1")
                creates = [c for c in gh_calls(root) if c[:2] == ["pr", "create"]]
                if rc != 0 or len(creates) != 1 or "reuse" not in out:
                    bad.append(f"pr rerun: did not reuse the open request: rc={rc} "
                               f"creates={len(creates)} {err!r}")
                if "already deleted" not in out:
                    bad.append(f"pr rerun: a branch the remote deleted was not reported: {out!r}")

    # Not reported yet, still running, an older red run under a newer green one: asked again and
    # merged once green.
    for mode in ("late", "reqpending", "rerun"):
        with tempfile.TemporaryDirectory(dir=BOX) as tmp:
            root = Path(tmp)
            repo, remote, pushes, env = pr_setup(root, f"pr{mode}")
            with patched_env({**env, "FAKE_GH_CHECKS": mode}):
                rc, _, err = land_capture("pr", "--timeout", "30", "--interval", "1")
            n = sum(1 for c in gh_calls(root) if c[0] == "api")
            want = 1 if mode == "rerun" else 2
            if rc != 0 or n != want:
                bad.append(f"pr {mode}: not asked again until green: rc={rc} looks={n} {err!r}")

    # gh turns a merge into auto-merge or a queue entry when the base asks, and exits 0: the run
    # must fail, turn the auto-merge or the queue entry back, say so, and leave local main where
    # it was. A turn-back that fails, or a queue it cannot read, is named as such.
    for merge_mode, queue_mode, expect in (
            ("auto", "ok", "enabled auto-merge"),
            ("queue", "ok", "`dequeuePullRequest` took it out"),
            ("queue", "dequeuefail", "`dequeuePullRequest` FAILED, so it may still merge"),
            ("queue", "readfail", "reading its merge queue entry FAILED"),
            ("open", "ok", "no merge queue holds it")):
        label = f"{merge_mode}-{queue_mode}"
        with tempfile.TemporaryDirectory(dir=BOX) as tmp:
            root = Path(tmp)
            repo, remote, pushes, env = pr_setup(root, f"pr{label.replace('-', '')}")
            sha = git("rev-parse", "main", cwd=repo).stdout.strip()
            with patched_env({**env, "FAKE_GH_MERGE": merge_mode, "FAKE_GH_QUEUE": queue_mode}):
                rc, _, err = land_capture("pr", "--timeout", "30", "--interval", "1")
            if rc == 0 or expect not in err:
                bad.append(f"pr merge {label}: not refused as {expect!r}: rc={rc} {err!r}")
            if merge_mode != "auto" and "is OPEN, not MERGED" not in err:
                bad.append(f"pr merge {label}: the state is not named: {err!r}")
            calls = gh_calls(root)
            if merge_mode == "auto" and ["pr", "merge", "https://github.com/o/r/pull/7",
                                          "--disable-auto"] not in calls:
                bad.append(f"pr merge auto: auto-merge was left on: {calls}")
            gh_state = json.loads((root / "gh-state.json").read_text())
            dequeues = [c for c in calls if c[:2] == ["api", "graphql"]
                        and any("dequeuePullRequest" in a for a in c)]
            if label == "queue-ok" and (gh_state.get("queued") or len(dequeues) != 1):
                bad.append(f"pr merge {label}: the merge queue entry was left: {calls}")
            if label == "open-ok" and dequeues:
                bad.append(f"pr merge {label}: dequeued a request no queue held: {calls}")
            if git("rev-parse", "main", cwd=repo).stdout.strip() != sha:
                bad.append(f"pr merge {label}: local main moved")

    # No gate PASS recorded on the exact head: refused before any push or gh call, whether the
    # record is absent or names another commit with the same tree.
    for case in ("absent", "othercommit"):
        with tempfile.TemporaryDirectory(dir=BOX) as tmp:
            root = Path(tmp)
            repo, remote, pushes, env = pr_setup(root, f"prgate{case}")
            sha = git("rev-parse", "main", cwd=repo).stdout.strip()
            stamp_path(repo, sha).unlink()
            if case == "othercommit":
                git("commit", "-q", "--allow-empty", "-m", "chore(x): same tree", cwd=repo)
                record_gate_pass(repo, sha)
            with patched_env(env):
                rc, _, err = land_capture("pr", "--timeout", "30")
            want = "no gate PASS is recorded" if case == "absent" else "never on"
            if rc == 0 or want not in err:
                bad.append(f"pr gate {case}: an ungated head was not refused: rc={rc} {err!r}")
            if pushes.read_text() or gh_calls(root):
                bad.append(f"pr gate {case}: pushed or called gh before refusing")
            if case == "absent":
                # Control on the --no-verify check: the hook does refuse a plain push here.
                plain = git("push", "-q", "origin", "main:refs/heads/probe", cwd=repo)
                if plain.returncode == 0 or not (root / "pre-push.ran").exists():
                    bad.append("control: the refusing pre-push hook did not run on a plain push")

    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        root = Path(tmp)
        repo, remote, pushes, env = pr_setup(root, "prcreate")
        with patched_env({**env, "FAKE_GH_CREATE": "fail"}):
            rc, _, err = land_capture("pr", "--timeout", "30")
        if rc == 0 or "gh pr create" not in err:
            bad.append(f"pr create: a failed gh pr create was not named: rc={rc} {err!r}")
        if "refs/heads/main" in pushes.read_text():
            bad.append("pr create: fell back to pushing main")

    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        root = Path(tmp)
        repo, remote, pushes, env = pr_setup(root, "prdiverged")
        # The remote's main moved past local main: refused before any push.
        other = root / "other"
        git("clone", "-q", str(remote), str(other), cwd=root)
        git("config", "user.email", "t@t", cwd=other)
        git("config", "user.name", "t", cwd=other)
        (other / "z.txt").write_text("elsewhere\n")
        git("add", "-A", cwd=other)
        git("commit", "-q", "-m", "feat(x): elsewhere", cwd=other)
        git("push", "-q", "origin", "main", cwd=other)
        pushes.write_text("")
        with patched_env(env):
            rc, _, err = land_capture("pr", "--timeout", "30")
        if rc == 0 or "does not contain" not in err:
            bad.append(f"pr diverged: local main lacking the remote's was not refused: {err!r}")
        if pushes.read_text() or gh_calls(root):
            bad.append("pr diverged: pushed or called gh before refusing")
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


def gate_prune_failures() -> list[str]:
    """A Hylla lane's reap, discard and land prune the gate records last, once, from main's
    checkout, with main's standing gate dir and cargo's own bin first on PATH, queued as a main
    run. A prune that fails is loud and names the command to re-run, after every other step ran,
    the graph rebuild of a land included; the exit is then non-zero."""
    bad = []
    real = land.GATE_PRUNE
    cargo_bin = str(Path.home() / ".cargo" / "bin")
    if REAL_PRUNE_QUEUE[1:] != ["-B", str(TOOL.with_name("lanes.py")), "run", "--main",
                                "gate-prune", "--"]:
        bad.append(f"the prune is not queued as a main run: {REAL_PRUNE_QUEUE!r}")
    with tempfile.TemporaryDirectory() as tmp:
        repo = make_lane(Path(tmp), "pruned")[0]
        Path(PRUNE_LOG).write_text("")
        rc, out, err = land_capture("pruned", "--reap")
        calls = Path(PRUNE_LOG).read_text().splitlines()
        want = (f"{repo.resolve()}\t{Path(SCRATCH).resolve() / land.GATE_PRUNE_TARGET}"
                f"\t{cargo_bin}")
        if rc != 0:
            bad.append(f"a reap with a prune that succeeds failed: {err.strip()}")
        if calls != [want]:
            bad.append(f"a reap asked the prune {calls!r}, not once as [{want!r}]")
        if "gate-run prune: stand-in" not in out:
            bad.append(f"a reap hid what the prune printed: {out!r}")
    land.GATE_PRUNE = [sys.executable, "-c", "import sys; sys.exit('prune refused')"]
    try:
        with tempfile.TemporaryDirectory() as tmp:
            make_lane(Path(tmp), "unpruned")
            rc, _, err = land_capture("unpruned", "--reap")
            if rc == 0 or "FAILED at prune gate records" not in err or "prune refused" not in err \
                    or "re-run by hand" not in err \
                    or "sys.exit(" not in err.split("re-run by hand", 1)[-1]:
                bad.append(f"a reap whose prune failed returned {rc} and said {err.strip()!r}")
        with tempfile.TemporaryDirectory(dir=BOX) as tmp:
            repo, _, lane, _ = make_lane(Path(tmp), "landed", merged=False)
            git("add", "-A", cwd=lane)
            committed = git("commit", "-q", "-m", "feat(x): intended prune work", cwd=lane)
            if committed.returncode:
                return bad + [f"control: fixture commit failed: {committed.stderr}"]
            rc, _, err = land_capture("landed", "-m", "feat(x): two")
            if rc == 0 or "re-run by hand" not in err:
                bad.append(f"a land whose prune failed returned {rc} and said {err.strip()!r}")
            if not (repo / "graphify-out" / "graph.json").is_file():
                bad.append("a failed prune kept a land from rebuilding main's graph")
    finally:
        land.GATE_PRUNE = real
    return bad


def accept_calls() -> list[dict]:
    path = Path(ACCEPT_LOG)
    return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []


def gate_chain_failures() -> list[str]:
    """With no full-gate stamp for the landed tree, `land.py pr --gate-run <digest>` lands on a
    gate-run chain: `gate-run accept` from main's checkout, queued as a main run, against
    origin/main, with e2e and the exact landed head, and only on its PASS line with exit 0.
    Without the flag the refusal names both ways in; every refusal comes before any push or gh
    call. A stamp, when there is one, is still what decides."""
    bad = []
    digest = "d" * 64
    cargo_bin = str(Path.home() / ".cargo" / "bin")
    if REAL_ACCEPT_QUEUE[1:] != ["-B", str(TOOL.with_name("lanes.py")), "run", "--main",
                                 "gate-accept", "--"]:
        bad.append(f"the accept is not queued as a main run: {REAL_ACCEPT_QUEUE!r}")

    # No stamp, no flag: refused, naming the full gate and --gate-run.
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        root = Path(tmp)
        repo, _, pushes, env = pr_setup(root, "chainnoflag")
        sha = git("rev-parse", "main", cwd=repo).stdout.strip()
        stamp_path(repo, sha).unlink()
        Path(ACCEPT_LOG).write_text("")
        with patched_env(env):
            rc, _, err = land_capture("pr", "--timeout", "30")
        if rc == 0 or "no gate PASS is recorded" not in err or "--gate-run <digest>" not in err:
            bad.append(f"chain: no stamp and no --gate-run was not refused naming both: {err!r}")
        if accept_calls() or pushes.read_text() or gh_calls(root):
            bad.append("chain: a refused run with no --gate-run ran accept, pushed or called gh")

    # No stamp, a chain gate-run accept passes: landed, and the request names the chain.
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        root = Path(tmp)
        repo, remote, pushes, env = pr_setup(root, "chainpass")
        sha = git("rev-parse", "main", cwd=repo).stdout.strip()
        stamp_path(repo, sha).unlink()
        Path(ACCEPT_LOG).write_text("")
        with patched_env({**env, "FAKE_ACCEPT": "pass"}):
            rc, out, err = land_capture("pr", "--gate-run", digest, "--timeout", "30",
                                        "--interval", "1")
        calls = accept_calls()
        want = ["--run", digest, "--base", "origin/main", "--heavy", "e2e", "--head", sha]
        if rc != 0:
            bad.append(f"chain: a landing on an accepted chain failed: {err!r}")
        if [c["argv"] for c in calls] != [want]:
            bad.append(f"chain: accept was asked {[c['argv'] for c in calls]!r}, not once {want!r}")
        elif calls[0]["cwd"] != str(repo.resolve()) or \
                calls[0]["target"] != str(Path(SCRATCH).resolve() / land.GATE_ACCEPT_TARGET) or \
                calls[0]["path0"] != cargo_bin:
            bad.append(f"chain: accept did not run from main's checkout with the standing gate dir "
                       f"and cargo's bin first: {calls[0]!r}")
        made = next((c for c in gh_calls(root) if c[:2] == ["pr", "create"]), [])
        body = made[made.index("--body") + 1] if "--body" in made else ""
        if digest not in body or "gate-run chain" not in body or "local gate:" in body:
            bad.append(f"chain: the request's body does not name the chain: {body!r}")
        remote_main = git("--git-dir", str(remote), "rev-parse", "main", cwd=root).stdout.strip()
        if git("merge-base", "--is-ancestor", sha, remote_main, cwd=repo).returncode:
            bad.append("chain: the remote's main does not hold the landed tip")
        if "refs/heads/main" in pushes.read_text():
            bad.append("chain: something pushed main directly")

    # A chain accept that fails, prints no PASS line, or prints it and exits non-zero, and a flag
    # that is not a digest: refused before any push or gh call.
    for mode, flag, expect in (("fail", digest, "the chain is broken"),
                               ("noline", digest, "no GATE_RUN_ACCEPT: PASS"),
                               ("lineexit", digest, "exited 3"),
                               ("pass", "nope", "not a gate-run payload digest")):
        with tempfile.TemporaryDirectory(dir=BOX) as tmp:
            root = Path(tmp)
            repo, remote, pushes, env = pr_setup(root, f"chain{mode}{len(flag)}")
            sha = git("rev-parse", "main", cwd=repo).stdout.strip()
            stamp_path(repo, sha).unlink()
            Path(ACCEPT_LOG).write_text("")
            with patched_env({**env, "FAKE_ACCEPT": mode}):
                rc, _, err = land_capture("pr", "--gate-run", flag, "--timeout", "30")
            if rc == 0 or expect not in err:
                bad.append(f"chain {mode}/{flag[:4]}: not refused as {expect!r}: rc={rc} {err!r}")
            if pushes.read_text() or gh_calls(root):
                bad.append(f"chain {mode}/{flag[:4]}: pushed or called gh before refusing")
            if flag == "nope" and accept_calls():
                bad.append("chain: a flag that is no digest still ran accept")

    # A stamp on the exact head decides: accept never runs.
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        root = Path(tmp)
        repo, _, _, env = pr_setup(root, "chainstamped")
        Path(ACCEPT_LOG).write_text("")
        with patched_env({**env, "FAKE_ACCEPT": "fail"}):
            rc, _, err = land_capture("pr", "--gate-run", digest, "--timeout", "30",
                                      "--interval", "1")
        if rc != 0 or accept_calls():
            bad.append(f"chain: a stamped head ran accept or failed: rc={rc} {err!r}")
    return bad


def plan_calls() -> list[dict]:
    path = Path(PLAN_LOG)
    return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []


def e2e_waiver_failures() -> list[str]:
    """`land.py pr --e2e-waiver <card>` waives only the local full e2e run, where the developer
    ruled it on that card. A stamp without e2e-full lands only when its PASSes on the exact head,
    on the plan's own scope, hold every tier the light plan runs; a chain lands on `gate-run
    accept` without the heavy e2e. The waiver is said on the run, in the request's body, or once
    as a comment on a reused request; the hosted checks are waited for as ever; and a bad card
    key, a missing tier, another scope or head, an unreadable plan, a changed working tree or no
    flag at all is refused before any push or gh call."""
    bad = []
    card = "q-land-on-hosted-e2e-2026-10-27"
    light = ["lint", "tests"]
    if REAL_PLAN_QUEUE[1:] != ["-B", str(TOOL.with_name("lanes.py")), "run", "--main",
                               "gate-plan", "--"]:
        bad.append(f"the plan is not queued as a main run: {REAL_PLAN_QUEUE!r}")
    # Without --no-stamps the plan would skip every tier the stamp itself claims, and check nothing.
    if REAL_GATE_PLAN != ["cargo", "xtask", "gate-plan", "--shell", "--no-stamps"]:
        bad.append(f"the waiver asks another plan: {REAL_GATE_PLAN!r}")

    # A light PASS (no e2e-full) on the exact head holding the whole light plan: landed, said.
    # Its recorded scope differs from the plan's only in `environment`, which the gate-run chain
    # also leaves out of a tier's definition, so it still counts.
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        root = Path(tmp)
        repo, remote, pushes, env = pr_setup(root, "waivepass")
        sha = git("rev-parse", "main", cwd=repo).stdout.strip()
        record_gate_pass(repo, sha, tiers=light, scope=plan_scope(sha))
        Path(PLAN_LOG).write_text("")
        with patched_env({**env, "FAKE_PLAN": ",".join(light),
                          "FAKE_SCOPE": json.dumps(plan_scope(sha, "1"))}):
            rc, out, err = land_capture("pr", "--e2e-waiver", card, "--timeout", "30",
                                        "--interval", "1")
        if rc != 0:
            bad.append(f"waiver: a waived light PASS did not land: {err!r}")
        if f"WAIVED: local e2e, by {card}" not in out:
            bad.append(f"waiver: the run does not say the waiver loudly: {out!r}")
        calls = plan_calls()
        want = ["--base", "origin/main"]
        if [c["argv"] for c in calls] != [want]:
            bad.append(f"waiver: gate-plan was asked {[c['argv'] for c in calls]!r}, not once "
                       f"{want!r}")
        elif calls[0]["cwd"] != str(repo.resolve()) or \
                calls[0]["target"] != str(Path(SCRATCH).resolve() / land.GATE_ACCEPT_TARGET):
            bad.append(f"waiver: gate-plan did not run from main with the gate dir: {calls[0]!r}")
        gh = gh_calls(root)
        made = next((c for c in gh if c[:2] == ["pr", "create"]), [])
        body = made[made.index("--body") + 1] if "--body" in made else ""
        if not body.startswith(f"WAIVED: local e2e, by {card}.") or "hosted e2e" not in body:
            bad.append(f"waiver: the request's body does not lead with the waiver: {body!r}")
        kinds = [c[:1] if c[0] == "api" else c[:2] for c in gh]
        if kinds != [["pr", "list"], ["pr", "create"], ["pr", "view"], ["api"], ["pr", "checks"],
                     ["pr", "merge"], ["pr", "view"]]:
            bad.append(f"waiver: the hosted checks were not waited for as ever: {kinds}")
        remote_main = git("--git-dir", str(remote), "rev-parse", "main", cwd=root).stdout.strip()
        if git("merge-base", "--is-ancestor", sha, remote_main, cwd=repo).returncode:
            bad.append("waiver: the remote's main does not hold the landed tip")

    # The hosted checks still decide: a red ci-result under a waiver is not merged.
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        root = Path(tmp)
        repo, remote, pushes, env = pr_setup(root, "waivered")
        sha = git("rev-parse", "main", cwd=repo).stdout.strip()
        record_gate_pass(repo, sha, tiers=light, scope=plan_scope(sha))
        with patched_env({**env, "FAKE_PLAN": ",".join(light), "FAKE_GH_CHECKS": "fail",
                          "FAKE_SCOPE": json.dumps(plan_scope(sha))}):
            rc, _, err = land_capture("pr", "--e2e-waiver", card, "--timeout", "2",
                                      "--interval", "1")
        if rc == 0 or "`ci-result` ended failure" not in err or \
                any(c[:2] == ["pr", "merge"] for c in gh_calls(root)):
            bad.append(f"waiver: a red hosted run under a waiver merged or was not named: {err!r}")

    # A request left open by an earlier run is reused, and its body cannot be rewritten in place,
    # so the waiver is said on it once as a comment. With no waiver the reuse says nothing new.
    for label, argv, tiers in (("reuse", ["--e2e-waiver", card], light),
                               ("reusenoflag", [], None)):
        with tempfile.TemporaryDirectory(dir=BOX) as tmp:
            root = Path(tmp)
            repo, remote, pushes, env = pr_setup(root, f"waive{label}")
            sha = git("rev-parse", "main", cwd=repo).stdout.strip()
            record_gate_pass(repo, sha, tiers=tiers, scope=plan_scope(sha))
            url = "https://github.com/o/r/pull/7"
            Path(env["FAKE_GH_STATE"]).write_text(json.dumps(
                {"open": True, "head": f"{land.PR_BRANCH_PREFIX}{sha[:12]}", "url": url}))
            with patched_env({**env, "FAKE_PLAN": ",".join(light),
                              "FAKE_SCOPE": json.dumps(plan_scope(sha))}):
                rc, out, err = land_capture("pr", *argv, "--timeout", "30", "--interval", "1")
            gh = gh_calls(root)
            comments = [c for c in gh if c[:2] == ["pr", "comment"]]
            want = [] if not argv else [["pr", "comment", url, "--body", land.waiver_line(card)]]
            if rc != 0 or "reuse" not in out or any(c[:2] == ["pr", "create"] for c in gh):
                bad.append(f"waiver {label}: the open request was not reused: rc={rc} {err!r}")
            if comments != want:
                bad.append(f"waiver {label}: the reused request was commented {comments!r}, not "
                           f"{want!r}")
            elif want and gh.index(comments[0]) > next(
                    (i for i, c in enumerate(gh) if c[:2] == ["pr", "merge"]), len(gh)):
                bad.append(f"waiver {label}: the waiver was said only after the merge")

    # Refused before any push or gh call: a PASS lacking a light tier, a PASS on another scope or
    # another head standing in for a tier, a plan that cannot be read, cut short or names no
    # scope, a changed working tree, a bad or empty card key, and a light PASS with no flag.
    other = "a" * 40
    for label, tiers, plan, argv, expect, extra in (
            ("lacktier", ["lint"], "lint,tests", ["--e2e-waiver", card], "lacks tests", {}),
            ("lackleaks", light, "lint,tests,tree-leaks", ["--e2e-waiver", card],
             "lacks tree-leaks", {}),
            ("scopemix", ["lint"], "lint,tests", ["--e2e-waiver", card], "lacks tests",
             {"more": lambda sha: [{"head": sha, "gate": "hylla-gate", "tiers": ["tests"],
                                    "scope": plan_scope(other), "flakes": []}]}),
            ("scopenone", light, "lint,tests", ["--e2e-waiver", card], "lacks lint, tests",
             {"scope": plan_scope(other)}),
            ("otherhead", ["lint"], "lint,tests", ["--e2e-waiver", card], "lacks tests",
             {"more": lambda sha: [{"head": other, "gate": "hylla-gate", "tiers": ["tests"],
                                    "scope": plan_scope(sha), "flakes": []}]}),
            ("planfail", light, "fail", ["--e2e-waiver", card], "gave no whole plan", {}),
            ("nodone", light, "lint,tests", ["--e2e-waiver", card], "gave no whole plan",
             {"env": {"FAKE_PLAN_DONE": "0"}}),
            ("noscope", light, "lint,tests", ["--e2e-waiver", card], "no GATE_STAMP_SCOPE",
             {"noscope": True}),
            ("dirty", light, "lint,tests", ["--e2e-waiver", card], "working tree is not clean",
             {"dirty": "tracked"}),
            ("untracked", light, "lint,tests", ["--e2e-waiver", card],
             "working tree is not clean", {"dirty": "untracked"}),
            ("emptykey", light, "lint,tests", ["--e2e-waiver", ""], "not a board card key", {}),
            ("upperkey", light, "lint,tests", ["--e2e-waiver", "Q-Land"], "not a board card key",
             {}),
            ("spacekey", light, "lint,tests", ["--e2e-waiver", "a b"], "not a board card key", {}),
            ("noflag", light, "lint,tests", [], "left the e2e its change reaches", {})):
        with tempfile.TemporaryDirectory(dir=BOX) as tmp:
            root = Path(tmp)
            repo, remote, pushes, env = pr_setup(root, f"waive{label}")
            sha = git("rev-parse", "main", cwd=repo).stdout.strip()
            record_gate_pass(repo, sha, tiers=tiers, scope=extra.get("scope", plan_scope(sha)),
                             more=extra["more"](sha) if "more" in extra else None)
            if extra.get("dirty") == "tracked":
                first = git("ls-files", cwd=repo).stdout.splitlines()[0]
                (repo / first).write_text((repo / first).read_text() + "changed\n")
            elif extra.get("dirty") == "untracked":
                (repo / "stray-untracked.txt").write_text("not committed\n")
            Path(PLAN_LOG).write_text("")
            run_env = {**env, "FAKE_PLAN": plan, **extra.get("env", {})}
            if not extra.get("noscope"):
                run_env["FAKE_SCOPE"] = json.dumps(plan_scope(sha))
            with patched_env(run_env):
                rc, out, err = land_capture("pr", *argv, "--timeout", "30")
            if rc == 0 or expect not in err:
                bad.append(f"waiver {label}: not refused as {expect!r}: rc={rc} {err!r}")
            if pushes.read_text() or gh_calls(root):
                bad.append(f"waiver {label}: pushed or called gh before refusing")
            if "WAIVED" in out:
                bad.append(f"waiver {label}: a refused run still said WAIVED: {out!r}")
            if label.endswith("key") and plan_calls():
                bad.append(f"waiver {label}: a bad card key still ran gate-plan")
            if label in ("noflag", "dirty", "untracked") and plan_calls():
                bad.append(f"waiver {label}: gate-plan ran when nothing should have asked it")

    # A chain under a waiver: `gate-run accept` without the heavy e2e, and still only on its PASS.
    digest = "d" * 64
    for mode in ("pass", "fail"):
        with tempfile.TemporaryDirectory(dir=BOX) as tmp:
            root = Path(tmp)
            repo, remote, pushes, env = pr_setup(root, f"waivechain{mode}")
            sha = git("rev-parse", "main", cwd=repo).stdout.strip()
            stamp_path(repo, sha).unlink()
            Path(ACCEPT_LOG).write_text("")
            with patched_env({**env, "FAKE_ACCEPT": mode}):
                rc, out, err = land_capture("pr", "--gate-run", digest, "--e2e-waiver", card,
                                            "--timeout", "30", "--interval", "1")
            want = ["--run", digest, "--base", "origin/main", "--head", sha]
            if [c["argv"] for c in accept_calls()] != [want]:
                bad.append(f"waiver chain {mode}: accept was asked "
                           f"{[c['argv'] for c in accept_calls()]!r}, not once {want!r}")
            if mode == "pass":
                made = next((c for c in gh_calls(root) if c[:2] == ["pr", "create"]), [])
                body = made[made.index("--body") + 1] if "--body" in made else ""
                if rc != 0 or f"WAIVED: local e2e, by {card}" not in out or \
                        not body.startswith("WAIVED: local e2e") or digest not in body:
                    bad.append(f"waiver chain: an accepted chain under a waiver did not land "
                               f"naming both: rc={rc} {err!r} {body!r}")
            elif rc == 0 or "the chain is broken" not in err or pushes.read_text() or \
                    gh_calls(root):
                bad.append(f"waiver chain fail: a refused chain was not refused before any "
                           f"push: rc={rc} {err!r}")
    return bad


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


def handover_fixture_failures() -> list[str]:
    """Real foreign-owner control before the orchestrator-only transfer is implemented."""
    import laneclaim
    import worktrees

    bad = []
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        repo, _, lane, _ = make_lane(Path(tmp), "handback")
        owner = subprocess.Popen(["/bin/sleep", "300"])
        try:
            reason = worktrees.lock_reason("handback", owner.pid)
            locked = git("worktree", "lock", "--reason", reason, str(lane), cwd=repo)
            if locked.returncode:
                return ["control: fixture lock failed: " + locked.stderr]
            if not land.owner_refusal(lane):
                return ["control: live foreign owner was not refused before transfer"]

            def identity(pid):
                value = lanetest.identity(pid)
                if value is None:
                    raise AssertionError(f"fixture process {pid} disappeared")
                return {"pid": pid, "start": value[0], "executable": lanetest.executable(pid)}

            parent = land.run([lanetest.PS, "-o", "ppid=", "-p", str(owner.pid)], repo)
            if parent.returncode or parent.stdout.strip() != str(os.getpid()):
                return ["control: could not prove fixture owner parent identity"]
            selected = identity(os.getpid())
            observed = {
                "job": "handback", "path": str(lane.resolve()), "lock_reason": reason,
                "head": git("rev-parse", "HEAD", cwd=lane).stdout.strip(),
                "clean": not land.changed_paths(lane), "runs": [],
                "owner": identity(owner.pid), "target": selected,
                "owner_ancestry": [owner.pid, os.getpid()],
                "target_ancestry": sorted(land._ancestry()),
                "selected_orchestrator": selected,
            }
            payload = laneclaim.emit(observed, now=100, until=200)
            transfer = getattr(land, "transfer_claim", None)
            if transfer is None:
                return ["RED: land.transfer_claim is absent; live foreign guard control passed"]
            try:
                transfer(lane, payload, observed, now=200)
            except land.Refusal:
                pass
            else:
                bad.append("stale claim was not refused")
            if land.lock_reason(lane) != reason:
                bad.append("stale claim changed the owner lock")
                return bad
            transfer(lane, payload, observed, now=101)
            expected = worktrees.lock_reason("handback", os.getpid())
            if land.lock_reason(lane) != expected:
                bad.append("valid claim did not transfer to the selected orchestrator")
            if land.owner_refusal(lane):
                bad.append("selected orchestrator cannot use its transferred lane")
        finally:
            owner.kill()
            owner.wait()
    return bad


@contextlib.contextmanager
def handover_cli_fixture():
    """Keep a cooperative owner alive without a run binding or further lane writes."""
    import worktrees

    saved = land.REPO, land.LANES
    with tempfile.TemporaryDirectory(dir=BOX) as tmp:
        repo, _, lane, branch = make_lane(Path(tmp), "cli-handback")
        owner = subprocess.Popen(
            [sys.executable, "-B", "-c",
             "import sys; print('no-more-writes', flush=True); sys.stdin.readline()"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, cwd=repo)
        try:
            assert owner.stdout.readline().strip() == "no-more-writes"
            reason = worktrees.lock_reason("cli-handback", owner.pid)
            done = git("worktree", "lock", "--reason", reason, str(lane), cwd=repo)
            assert done.returncode == 0, done.stderr
            assert land.owner_refusal(lane), "foreign-owner control did not refuse"
            lock = Path(git("rev-parse", "--path-format=absolute", "--git-path", "locked",
                            cwd=lane).stdout.strip())
            original = lock.read_bytes()
            head = git("rev-parse", "HEAD", cwd=lane).stdout.strip()
            yield repo, lane, branch, owner.pid, lock, original, head
        finally:
            owner.stdin.close()
            owner.wait()
            owner.stdout.close()
            land.REPO, land.LANES = saved


@contextlib.contextmanager
def cooperative_handover_peer(repo):
    """Keep a distinct nonancestor alive until the caller closes its input."""
    peer = subprocess.Popen(
        [sys.executable, "-B", "-c", "import sys; sys.stdin.read()"],
        stdin=subprocess.PIPE, cwd=repo)
    try:
        yield peer
    finally:
        peer.stdin.close()
        peer.wait()


def handover_cli_payload(lane, owner, target):
    """Use the transfer's real readers, not an invented clean/no-runs observation."""
    import laneclaim
    import lanes

    selected = land._claim_identity(target)
    root = reap._root(None)
    try:
        with open(os.path.join(root, lanes.QUEUE_STATE)) as source:
            state = json.load(source)
    except FileNotFoundError:
        state = {"settings": dict(lanes.QUEUE_DEFAULTS), "holders": [], "waiters": []}
    snapshot = land._claim_snapshot(
        lane, {"job": "cli-handback", "owner": {"pid": owner}}, selected, root, state)
    now = time.time()
    return laneclaim.emit(snapshot, now=now, until=now + 300)


def handover_cli_transfer_failures() -> list[str]:
    """An accepted CLI control and a live nonancestor selection discriminate ancestry."""
    import worktrees

    bad = []
    for case in ("accepted", "nonancestor"):
        with handover_cli_fixture() as (repo, lane, branch, owner, lock, original, head):
            payload = handover_cli_payload(lane, owner, os.getpid())
            claim = lock.parent / "cooperative-claim.json"
            retained = lock.parent / "handover-other-attempt"
            sentinel = b"another attempt owns these bytes\n"
            retained.write_bytes(sentinel)
            with cooperative_handover_peer(repo) as peer:
                if case == "nonancestor":
                    assert peer.pid not in (owner, os.getpid())
                    data = json.loads(payload)
                    data["target"] = land._claim_identity(peer.pid)
                    claim.write_text(json.dumps(data))
                    selected = peer.pid
                else:
                    claim.write_text(payload)
                    selected = os.getpid()
                rc, out, err = land_capture("cli-handback", "--transfer-claim", str(claim),
                                            "--select-orchestrator", str(selected))
            if case == "accepted":
                if rc != 0 or "ok cooperative lane ownership transferred" not in out:
                    bad.append(f"accepted CLI control failed: rc={rc} {out!r} {err!r}")
                expected = (worktrees.lock_reason("cli-handback", selected) + "\n").encode()
                if lock.read_bytes() != expected or land.owner_refusal(lane):
                    bad.append("accepted CLI did not publish usable selected ownership")
            elif rc == 0 or "not the verified caller or its ancestor" not in err:
                bad.append(f"nonancestor CLI did not refuse for ancestry: rc={rc} {err!r}")
            if case == "nonancestor" and lock.read_bytes() != original:
                bad.append("nonancestor refusal changed the old lock bytes")
            if (not lane.is_dir() or
                    git("rev-parse", branch, cwd=repo).stdout.strip() != head):
                bad.append(f"{case}: transfer landed/reaped/moved the fixture")
            if retained.read_bytes() != sentinel:
                bad.append(f"{case}: CLI changed another attempt's sentinel")
            if [p for p in lock.parent.glob("handover-*") if p != retained]:
                bad.append(f"{case}: CLI left its own handover temporary file")
    return bad


def handover_cli_tempfailure_failures() -> list[str]:
    """External publication failures preserve the old lock and other attempts' files."""
    from unittest.mock import patch

    bad = []
    for case in ("fsync", "final-status", "replace"):
        with handover_cli_fixture() as (_, lane, _, owner, lock, original, _):
            claim = lock.parent / "cooperative-claim.json"
            claim.write_text(handover_cli_payload(lane, owner, os.getpid()))
            retained = lock.parent / "handover-other-attempt"
            retained.write_bytes(b"another attempt owns these bytes\n")
            fired = []
            real_run = land.run
            statuses = []

            def fail_io(*args, **kwargs):
                candidates = [p for p in lock.parent.glob("handover-*") if p != retained]
                assert len(candidates) == 1, "publication seam lacks this attempt's temporary"
                fired.append(str(candidates[0]))
                raise OSError("owned publication failure " + case)

            def status_io(args, cwd, *rest):
                if args == ["git", "status", "--porcelain"]:
                    statuses.append(True)
                    if len(statuses) == 3:
                        try:
                            fail_io()
                        except OSError as exc:
                            return subprocess.CompletedProcess(args, 1, "", str(exc))
                return real_run(args, cwd, *rest)

            seam = (patch.object(land, "run", status_io) if case == "final-status" else
                    patch.object(land.os, case, side_effect=fail_io))
            with seam:
                rc, out, err = land_capture("cli-handback", "--transfer-claim", str(claim),
                                            "--select-orchestrator", str(os.getpid()))
            if not fired:
                bad.append(f"{case}: intended external I/O failure never fired")
            if rc == 0 or "owned publication failure " + case not in err:
                bad.append(f"{case}: CLI did not report the injected failure: {rc} {out!r} {err!r}")
            if lock.read_bytes() != original:
                bad.append(f"{case}: failure changed or unlocked the old ownership lock")
            if not retained.is_file() or retained.read_bytes() != b"another attempt owns these bytes\n":
                bad.append(f"{case}: cleanup touched another attempt's sentinel")
            leftovers = [p.name for p in lock.parent.glob("handover-*") if p != retained]
            if leftovers:
                bad.append(f"{case}: failed attempt left temporary files: {leftovers}")
    return bad


def handover_cli_race_failures() -> list[str]:
    """Owned boundary controls distinguish repeated snapshots and the final byte read."""
    from unittest.mock import patch

    bad = []
    cases = {
        "head-after-first-snapshot": "claim no longer matches observed head",
        "head-after-fsync": "claim no longer matches observed head",
        "lock-after-final-snapshot": "handover ownership lock changed before publication",
    }
    for case, refusal in cases.items():
        with handover_cli_fixture() as (_, lane, _, owner, lock, original, _):
            claim = lock.parent / "cooperative-claim.json"
            claim.write_text(handover_cli_payload(lane, owner, os.getpid()))
            retained = lock.parent / "handover-other-attempt"
            sentinel = b"another attempt owns these bytes\n"
            retained.write_bytes(sentinel)
            expected = original
            fired, statuses = [], []
            real_run, real_fsync = land.run, land.os.fsync
            tree = git("rev-parse", "HEAD^{tree}", cwd=lane)
            assert tree.returncode == 0, tree.stderr
            alternate = git("commit-tree", tree.stdout.strip(), "-p", "HEAD",
                            "-m", "test: same-tree external HEAD update", cwd=lane)
            assert alternate.returncode == 0, alternate.stderr

            def change_head():
                changed = git("update-ref", "HEAD", alternate.stdout.strip(), cwd=lane)
                assert changed.returncode == 0, changed.stderr
                fired.append(case)

            def status_boundary(args, cwd, *rest):
                nonlocal expected
                result = real_run(args, cwd, *rest)
                if args == ["git", "status", "--porcelain"]:
                    statuses.append(True)
                    if case == "head-after-first-snapshot" and len(statuses) == 1:
                        change_head()
                    if case == "lock-after-final-snapshot" and len(statuses) == 3:
                        # Snapshot reason is already read. Only the direct reread sees these bytes.
                        expected = original + b"legitimate concurrent owner update\n"
                        lock.write_bytes(expected)
                        fired.append(case)
                return result

            def fsync_boundary(fd):
                real_fsync(fd)
                if case == "head-after-fsync":
                    change_head()

            with patch.object(land, "run", status_boundary), \
                    patch.object(land.os, "fsync", fsync_boundary):
                rc, out, err = land_capture(
                    "cli-handback", "--transfer-claim", str(claim),
                    "--select-orchestrator", str(os.getpid()))
            if fired != [case]:
                bad.append(f"{case}: intended external boundary did not fire once: {fired}")
            if rc == 0 or refusal not in err:
                bad.append(f"{case}: wrong refusal: rc={rc} {out!r} {err!r}")
            if lock.read_bytes() != expected:
                bad.append(f"{case}: refusal changed current legitimate lock bytes")
            if not retained.is_file() or retained.read_bytes() != sentinel:
                bad.append(f"{case}: cleanup changed another attempt's sentinel")
            leftovers = [p.name for p in lock.parent.glob("handover-*") if p != retained]
            if leftovers:
                bad.append(f"{case}: own temporary files survived: {leftovers}")
    return bad


def handover_cli_emission_failures() -> list[str]:
    """The builder emits through the CLI without transferring ownership or writing git."""
    import laneclaim
    import worktrees

    bad = []
    saved = land.REPO, land.LANES
    try:
        with tempfile.TemporaryDirectory(dir=BOX) as tmp:
            repo, _, lane, branch = make_lane(Path(tmp), "cli-handback")
            reason = worktrees.lock_reason("cli-handback", os.getpid())
            done = git("worktree", "lock", "--reason", reason, str(lane), cwd=repo)
            assert done.returncode == 0, done.stderr
            before = git("worktree", "list", "--porcelain", cwd=repo).stdout
            head = git("rev-parse", branch, cwd=repo).stdout
            real_run, writes = land.run, []

            def readonly_git(args, cwd, *rest):
                if args[:1] == ["git"] and args[1:2] not in (
                        ["status"], ["rev-parse"], ["worktree"]):
                    writes.append(args)
                    raise AssertionError(f"claim emission attempted git mutation: {args}")
                if args[:2] == ["git", "worktree"] and args[2:3] != ["list"]:
                    writes.append(args)
                    raise AssertionError(f"claim emission attempted worktree mutation: {args}")
                return real_run(args, cwd, *rest)

            until = time.time() + 300
            rc_missing, out_missing, _ = land_capture(
                "cli-handback", "--emit-claim", "--select-orchestrator", str(os.getppid()),
                "--claim-until", str(until))
            if rc_missing == 0 or out_missing.strip():
                bad.append("builder CLI emitted without explicit no-more-writes attestation")
            from unittest.mock import patch
            with patch.object(land, "run", readonly_git):
                rc, out, err = land_capture(
                    "cli-handback", "--emit-claim", "--no-more-writes",
                    "--select-orchestrator", str(os.getppid()), "--claim-until", str(until))
            if rc != 0:
                bad.append(f"builder claim-emission CLI failed: rc={rc} {err!r}")
            else:
                try:
                    claim = laneclaim.parse(out)
                    if (claim["owner"] != land._claim_identity(os.getpid()) or
                            claim["target"] != land._claim_identity(os.getppid()) or
                            claim["until"] != until or claim["lock_reason"] != reason or
                            claim["head"] != head.strip()):
                        bad.append("builder CLI emitted a claim with wrong observed identities/lifetime")
                except laneclaim.ClaimError as exc:
                    bad.append(f"builder CLI stdout is not one claim JSON document: {exc}")
            if (writes or git("worktree", "list", "--porcelain", cwd=repo).stdout != before or
                    git("rev-parse", branch, cwd=repo).stdout != head):
                bad.append("builder claim emission changed git ownership or branch state")
        with handover_cli_fixture() as (repo, lane, branch, _, lock, original, head):
            retained = lock.parent / "handover-other-attempt"
            sentinel = b"another attempt owns these bytes\n"
            retained.write_bytes(sentinel)
            rc, out, err = land_capture(
                "cli-handback", "--emit-claim", "--no-more-writes",
                "--select-orchestrator", str(os.getppid()),
                "--claim-until", str(time.time() + 300))
            if rc == 0 or out.strip() or \
                    "claim emission requires the locked owner in caller ancestry" not in err:
                bad.append(f"foreign-owner emission: wrong refusal: {rc} {out!r} {err!r}")
            if lock.read_bytes() != original:
                bad.append("foreign-owner emission changed current legitimate lock bytes")
            if retained.read_bytes() != sentinel:
                bad.append("foreign-owner emission changed another attempt's sentinel")
            if [p for p in lock.parent.glob("handover-*") if p != retained]:
                bad.append("foreign-owner emission left its own temporary files")
            if git("rev-parse", branch, cwd=repo).stdout.strip() != head:
                bad.append("foreign-owner emission moved the fixture branch")
    finally:
        land.REPO, land.LANES = saved
    return bad


def handover_queue_schema_failures() -> list[str]:
    """Current queue declarations must not bypass occupancy or ownership checks."""
    import copy
    import laneclaim
    import lanes
    import worktrees

    bad = []
    legacy = {"settings": dict(lanes.QUEUE_DEFAULTS), "holders": [], "waiters": []}
    idle = {**legacy, "schema": 2, "simulators": [], "simulator_weight": 1}
    identity = lanetest.identity(os.getpid())
    assert identity is not None, "fixture caller identity unavailable"
    simulator = {"job": "cli-handback", "pid": os.getpid(),
                 "identity": list(identity), "udid": "fixture-simulator", "booting": False}
    cases = [("legacy-idle", legacy, True, True),
             ("schema2-idle", idle, True, True),
             ("schema2-declared-weight", {**idle, "simulator_weight": 7}, True, True),
             ("other-job-simulator", {**idle, "simulators": [
                 {**simulator, "job": "other-job"}]}, True, True)]
    for name, row in (("booted", simulator),
                      ("booting", {**simulator, "udid": None, "booting": True})):
        cases.append((name, {**idle, "simulators": [row]}, True, False))
    for kind in ("holders", "waiters"):
        row = {"job": "cli-handback", "pid": os.getpid(),
               "identity": list(identity), "token": "fixture-token"}
        if kind == "holders":
            row["slot"] = 0
        cases.append((kind, {**idle, kind: [row]}, True, False))
    for key, value in (("schema", 3), ("schema", True),
                       ("simulator_weight", 0), ("simulator_weight", True),
                       ("simulators", None), ("simulators", {}), ("unknown", []),
                       ("settings", {}), ("holders", None), ("waiters", {})):
        cases.append((f"invalid-{key}-{value!r}", {**idle, key: value}, False, False))
    for key in ("schema", "simulators", "simulator_weight"):
        cases.append(("missing-" + key,
                      {k: v for k, v in idle.items() if k != key}, False, False))
    for key, value in (("pid", True), ("identity", ["unknown"]),
                       ("job", "../escape"), ("booting", "false"), ("udid", ""),
                       ("unknown", True)):
        cases.append(("invalid-simulator-" + key,
                      {**idle, "simulators": [{**simulator, key: value}]}, False, False))
    cases.append(("duplicate-simulator", {**idle, "simulators": [simulator, simulator]},
                  False, False))

    queue = Path(SCRATCH) / lanes.QUEUE_STATE
    queue_lock = Path(SCRATCH) / lanes.QUEUE_LOCK
    previous = queue.read_bytes() if queue.exists() else None
    queue_lock.touch(exist_ok=True)
    queue_lock_inode = queue_lock.stat().st_ino
    try:
        for name, state, valid, accepted in cases:
            # The queue reader is the producer contract, not a second test-only validator.
            with tempfile.TemporaryDirectory(dir=BOX) as check_root:
                check_path = Path(check_root) / lanes.QUEUE_STATE
                check_path.write_text(json.dumps(copy.deepcopy(state)))
                try:
                    with lanes.queue_state(check_root):
                        pass
                except (lanes.LaneError, lanetest.LaneTestError):
                    if valid:
                        bad.append(f"{name}: fixture rejected by real queue validator")
                        continue
                else:
                    if not valid:
                        bad.append(f"{name}: malformed fixture accepted by real queue validator")
                        continue
            for route in ("emission", "transfer"):
                with handover_cli_fixture() as (repo, lane, branch, owner, lock, original, head):
                    # Emit the transfer control before installing the tested queue state.
                    queue.write_text(json.dumps(legacy))
                    payload = handover_cli_payload(lane, owner, os.getpid())
                    if route == "emission":
                        own_reason = worktrees.lock_reason("cli-handback", os.getpid())
                        lock.write_text(own_reason + "\n")
                        original = lock.read_bytes()
                    claim_path = lock.parent / "cooperative-claim.json"
                    claim_path.write_text(payload)
                    retained = lock.parent / "handover-other-attempt"
                    sentinel = b"another attempt owns these bytes\n"
                    retained.write_bytes(sentinel)
                    queue.write_text(json.dumps(state))
                    queue_bytes = queue.read_bytes()
                    before = git("worktree", "list", "--porcelain", cwd=repo).stdout
                    if route == "emission":
                        args = ("--emit-claim", "--no-more-writes", "--claim-until",
                                str(time.time() + 300))
                    else:
                        args = ("--transfer-claim", str(claim_path))
                    selected = os.getppid() if route == "emission" else os.getpid()
                    rc, out, err = land_capture(
                        "cli-handback", *args, "--select-orchestrator", str(selected))
                    label = f"{name}/{route}"
                    if accepted:
                        if rc != 0:
                            bad.append(f"{label}: valid queue refused: rc={rc} {err!r}")
                        elif route == "emission":
                            emitted = laneclaim.parse(out)
                            if (emitted["owner"] != land._claim_identity(os.getpid()) or
                                    emitted["target"] != land._claim_identity(selected) or
                                    emitted["head"] != head):
                                bad.append(f"{label}: emitted incorrect identity or HEAD")
                        elif "ok cooperative lane ownership transferred" not in out:
                            bad.append(f"{label}: missing transfer confirmation: {out!r}")
                    elif rc == 0 or not err.strip() or (route == "emission" and out.strip()):
                        bad.append(f"{label}: expected loud refusal: {rc} {out!r} {err!r}")
                    expected = ((worktrees.lock_reason("cli-handback", os.getpid()) + "\n").encode()
                                if accepted and rc == 0 and route == "transfer" else original)
                    if lock.read_bytes() != expected:
                        bad.append(f"{label}: changed exact ownership lock bytes unexpectedly")
                    if accepted and rc == 0 and land.owner_refusal(lane):
                        bad.append(f"{label}: selected owner cannot use lane")
                    if not accepted and route == "transfer" and not land.owner_refusal(lane):
                        bad.append(f"{label}: refusal lost foreign-owner protection")
                    if route == "emission" and git(
                            "worktree", "list", "--porcelain", cwd=repo).stdout != before:
                        bad.append(f"{label}: emission changed worktree ownership")
                    if (not lane.is_dir() or
                            git("rev-parse", branch, cwd=repo).stdout.strip() != head):
                        bad.append(f"{label}: changed branch or reaped lane")
                    if retained.read_bytes() != sentinel or [
                            p for p in lock.parent.glob("handover-*") if p != retained]:
                        bad.append(f"{label}: touched another attempt or left a temporary")
                    if queue.read_bytes() != queue_bytes or queue_lock.stat().st_ino != queue_lock_inode:
                        bad.append(f"{label}: changed queue state or replaced admission lock")
    finally:
        if previous is None:
            queue.unlink(missing_ok=True)
        else:
            queue.write_bytes(previous)
    return bad


def main() -> int:
    if sys.argv[1:] == ["--dirty-landing"]:
        failures = dirty_landing_failures() + committed_lane_failures()
        for failure in failures:
            print(failure)
        print(f"dirty landing: 10 refusal cases + committed controls; {len(failures)} failure(s)")
        return int(bool(failures))
    handover_selectors = {
        "--handover-cli-transfer": handover_cli_transfer_failures,
        "--handover-cli-tempfailure": handover_cli_tempfailure_failures,
        "--handover-cli-emission": handover_cli_emission_failures,
        "--handover-cli-races": handover_cli_race_failures,
        "--handover-queue-schema": handover_queue_schema_failures,
    }
    if len(sys.argv) == 2 and sys.argv[1] in handover_selectors:
        failures = handover_selectors[sys.argv[1]]()
        for failure in failures:
            print(failure)
        print(f"{sys.argv[1]}: {len(failures)} failure(s)")
        return int(bool(failures))
    if sys.argv[1:] == ["--handover-fixture"]:
        failures = handover_fixture_failures()
        for failure in failures:
            print(failure)
        print(f"handover fixture: {len(failures)} failure(s)")
        return int(bool(failures))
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

    # A landing never passes --no-verify to a commit or a merge: its hooks are the point. Only a
    # `git push` may (DL-436 item 2 retires the pre-push hook's run; `pr_failures` proves the
    # push skips it). Match the quoted argument form, not the bare word — the docstring says the
    # word, and a substring match cannot tell them apart.
    source = TOOL.read_text()
    if "'--no-verify'" in source or \
            source.count('"--no-verify"') != source.count('["git", "push", "--no-verify"'):
        failures.append("land.py passes --no-verify to something other than `git push`")
    if source.count('["git", "push", "--no-verify"') != 2:
        failures.append("control: land.py's two pr pushes no longer read as `git push "
                        "--no-verify`; the check above would see nothing")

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
    failures.extend(dirty_landing_failures())
    failures.extend(committed_lane_failures())
    failures.extend(recover_failures())
    failures.extend(writer_listing_failures())
    failures.extend(line_break_name_failures())
    failures.extend(writer_wait_failures())
    failures.extend(pr_failures())
    failures.extend(scratch_guard_failures())
    failures.extend(gate_prune_failures())
    failures.extend(gate_chain_failures())
    failures.extend(e2e_waiver_failures())
    failures.extend(handover_fixture_failures())
    failures.extend(handover_cli_transfer_failures())
    failures.extend(handover_cli_tempfailure_failures())
    failures.extend(handover_cli_emission_failures())
    failures.extend(handover_cli_race_failures())
    failures.extend(handover_queue_schema_failures())

    for line in failures:
        print(line)
    print(f"land: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
