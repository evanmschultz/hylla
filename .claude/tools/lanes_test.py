"""lanes.py against a real temp repo, real cargo and a real APFS clone.

Each case builds a two-crate workspace depending on `cfg-if` from the local registry cache
(`--offline`), so a seed has one registry dependency to keep Fresh and two local packages a lane
must recompile. Nothing here touches the real scratch root: every root is under BOX, and
CASCADE_REAP_CONFINE_ROOT makes any path outside it raise.
"""

import ast
import atexit
import contextlib
import fcntl
import hashlib
import io
import json
import os
import re
import shlex
import shutil
import subprocess
import sys
import tempfile
import time
from unittest import SkipTest

TOOLS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TOOLS)
import lanegraph  # noqa: E402
import lanes  # noqa: E402
import lanetest  # noqa: E402
import reap  # noqa: E402

BOX = tempfile.mkdtemp(dir="/private/tmp", prefix="lanes-test-box-")
atexit.register(shutil.rmtree, BOX, True)
PERMISSIVE_GUARDS = {"load1_limit": 1000000.0, "pressure_max": 4, "free_memory_min_pct": 1,
                     "app_memory_limit_bytes": 2 ** 60}
# Every `new` builds a real graph; its log stays in the box, never the host's shared log. The env
# carries it to the rebuilds the git hooks start.
lanegraph.LOG = os.path.join(BOX, "graphify-rebuild.log")
os.environ["LANE_GRAPH_LOG"] = lanegraph.LOG
# The hooks `new` installs start a detached graph rebuild on every commit; one outliving its case
# writes into a box being deleted. Only `hooks_lease_and_rebuild_on_commit` lets them run.
os.environ["GRAPHIFY_SKIP_HOOK"] = "1"
os.environ[reap.CONFINE_VAR] = BOX
# Temporary fixture roots and their children must not inherit the host's lane headroom policy.
# Dedicated disk cases declare their own minimum and restore this fixture declaration.
os.environ[reap.MIN_FREE_VAR] = "0"
os.environ.pop(reap.REQUIRE_MOUNT_VAR, None)
os.environ.pop(reap.SESSION_ROOT_VAR, None)
os.environ["CARGO_NET_OFFLINE"] = "true"
# A wrapper inherited from the caller's shell would start a compiler-cache daemon per temp root
# that outlives the suite.
for _name in ("RUSTC_WRAPPER", "CARGO_BUILD_RUSTC_WRAPPER"):
    os.environ.pop(_name, None)
# The machine's own window hook is never reached from here: a case that needs one declares its
# stand-in.
os.environ.pop(lanes.focus.PARK_HOOK_VAR, None)
os.environ["PATH"] = lanes.CARGO_BIN + os.pathsep + os.environ["PATH"]

# The real declaration, kept before the cases swap in one cheap step.
DECLARED_STEPS = lanes.STEPS
STEPS = {"workspace": [("cli", ["cargo", "build", "--locked", "--offline"])]}
lanes.STEPS = STEPS
CHECKOUT = os.path.dirname(os.path.dirname(TOOLS))
# Where this checkout's xtask builds when a case asks the real gate map: the caller's own dir, as
# the gate's `tool-suites` step passes it.
MAP_TARGET = os.environ.get("CARGO_TARGET_DIR")
# The cases point this variable at box roots, so the host's own declaration is only readable here.
DECLARED_SCRATCH = os.environ.get(reap.SCRATCH_VAR)
CFG_IF = "=1.0.4"
PAST = 946684800  # 2000-01-01: older than any seed output

failures = []


def fail(msg):
    failures.append(msg)


def git(*a, cwd):
    p = subprocess.run(["git", *a], cwd=cwd, capture_output=True, text=True)
    if p.returncode:
        raise AssertionError(f"git {a}: {p.stderr}")
    return p.stdout


def write(path, text):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as fh:
        fh.write(text)


def make_case(name):
    """(repo, root): a committed two-crate workspace, and an initialised scratch root."""
    base = tempfile.mkdtemp(dir=BOX, prefix=name + "-")
    repo, root = os.path.join(base, "main"), os.path.join(base, "scratch")
    os.makedirs(root)
    write(f"{repo}/Cargo.toml", '[workspace]\nmembers = ["app", "util"]\nresolver = "2"\n')
    write(f"{repo}/app/Cargo.toml",
          '[package]\nname = "app"\nversion = "0.0.0"\nedition = "2021"\n[dependencies]\n'
          f'cfg-if = "{CFG_IF}"\nutil = {{ path = "../util" }}\n')
    write(f"{repo}/app/src/main.rs", "fn main() { println!(\"{}\", util::v()); }\n")
    write(f"{repo}/util/Cargo.toml", '[package]\nname = "util"\nversion = "0.0.0"\nedition = "2021"\n')
    write(f"{repo}/util/src/lib.rs", "pub fn v() -> u32 { 1 }\n")
    # graphify-out as the real repository ignores it: every lane now carries one.
    write(f"{repo}/.gitignore", "/target\ngraphify-out/\n")
    subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=repo, check=True,
                   capture_output=True)
    git("init", "-q", "-b", "main", cwd=repo)
    git("config", "user.email", "t@t", cwd=repo)
    git("config", "user.name", "t", cwd=repo)
    git("add", "-A", cwd=repo)
    git("commit", "-q", "-m", "feat(x): crates", cwd=repo)
    reap.init_root(root, repo=repo)
    os.environ[reap.SCRATCH_VAR] = root
    # `new` refuses on an undeclared cap; only the cap cases make it bind.
    declare_lane_cap(root, 1000, 1)
    return repo, root


# The declared lane cap's own file, beside the run policy and never inside it: an older lanes.py
# refuses any key it does not know in the policy.
LANE_CAP_FILE = ".hylla-lane-cap.json"


def declare_lane_cap(root, cap, floor):
    write(os.path.join(root, LANE_CAP_FILE), json.dumps({"lane_cap": cap, "lane_cap_floor": floor}))


def read_lane_cap(root):
    with open(os.path.join(root, LANE_CAP_FILE)) as fh:
        return json.load(fh)


def attempt(fn):
    try:
        return fn(), None
    except Exception as e:  # noqa: BLE001 - the case asserts on it
        return None, e


def new(*args, **kw):
    """`lanes.new` owned by this process: a suite run outside a Claude session has no `claude`
    ancestor, and the default lookup would refuse every case."""
    kw.setdefault("owner", os.getpid())
    kw.setdefault("card", "test-card")
    return lanes.new(*args, **kw)


def owner_process():
    return subprocess.Popen(["/bin/sleep", "300"])


def lane_lock(repo, lane):
    """The lock reason git holds for `lane`, or None when it is not locked."""
    block = {}
    for chunk in git("worktree", "list", "--porcelain", cwd=repo).split("\n\n"):
        fields = dict(line.partition(" ")[::2] for line in chunk.splitlines() if line)
        if os.path.realpath(fields.get("worktree", "")) == os.path.realpath(lane):
            block = fields
    return block.get("locked")


def locked_lane_is_recoverable():
    """The lane carries its owner's pid in the lock `recover` reads: live while the owner runs,
    crashed once it is gone."""
    import worktrees
    repo, root = make_case("owned")
    lanes.refresh(repo, ["workspace"], root)
    owner = owner_process()
    try:
        lane, _ = new(repo, "owned", ["workspace"], root, pnpm=False, owner=owner.pid)
        reason = lane_lock(repo, lane)
        if reason != worktrees.lock_reason("owned", owner.pid):
            fail(f"lane lock reason is {reason!r}, not {worktrees.lock_reason('owned', owner.pid)!r}")
        rep = worktrees.recover(repo)
        if os.path.realpath(lane) not in {os.path.realpath(p) for p in rep["kept_live"]}:
            fail(f"recover did not keep a lane whose owner runs: {rep}")
    finally:
        owner.kill()
        owner.wait()
    rep = worktrees.recover(repo)
    if os.path.realpath(lane) not in {os.path.realpath(p) for p in rep["removed"]}:
        fail(f"recover would not remove a clean lane whose owner is gone: {rep}")
    if not os.path.isdir(lane):
        fail("recover in report mode removed the lane")


def owner_is_never_guessed():
    dead = owner_process()
    dead.kill()
    dead.wait()
    for bad in (dead.pid, 1, 0, -5):
        _, err = attempt(lambda b=bad: lanes.owner_pid(b))
        if err is None:
            fail(f"owner_pid accepted {bad}, which no running process owns")
    saved = lanes.OWNER_COMM
    try:
        lanes.OWNER_COMM = "no-such-process-name-anywhere"
        _, err = attempt(lambda: lanes.owner_pid())
        if err is None or "--owner-pid" not in str(err):
            fail(f"owner_pid guessed an owner with no such ancestor ({err})")
        parent = subprocess.run(["ps", "-o", "comm=", "-p", str(os.getppid())],
                                capture_output=True, text=True).stdout.strip()
        lanes.OWNER_COMM = os.path.basename(parent)
        got, err = attempt(lambda: lanes.owner_pid())
        if got != os.getppid():
            fail(f"control: owner_pid did not find the named ancestor {parent!r} ({got}, {err})")
    finally:
        lanes.OWNER_COMM = saved
    repo, root = make_case("unowned")
    lanes.refresh(repo, ["workspace"], root)
    _, err = attempt(lambda: lanes.new(repo, "unowned", ["workspace"], root, pnpm=False,
                                       owner=dead.pid, card="test-card"))
    if err is None or os.path.lexists(lanes._lane_path(repo, "unowned")) \
            or os.path.lexists(lanes.lane_target(root, "unowned", "workspace")):
        fail(f"new minted a lane for a dead owner ({err})")


def fixture_refresh_ignores_host_free_space():
    """Fixture admission must not depend on the developer's boot volume."""
    child = '''
import os
import subprocess
import sys
from types import SimpleNamespace
from unittest.mock import patch
sys.path.insert(0, sys.argv[1])
import lanes_test as suite
observed = []
assert os.environ[suite.reap.MIN_FREE_VAR] == "0", "fixture inherited host minimum"
child = subprocess.run(
    [sys.executable, "-c", "import os, sys; print(os.environ[sys.argv[1]])",
     suite.reap.MIN_FREE_VAR], capture_output=True, text=True, check=True)
assert child.stdout.strip() == "0", "fixture child inherited host minimum"

def fixture_statvfs(path):
    resolved = os.path.realpath(path)
    assert os.path.commonpath([resolved, suite.BOX]) == suite.BOX, resolved
    observed.append(resolved)
    return SimpleNamespace(f_bavail=1, f_frsize=2**30)

with patch.object(os, "statvfs", fixture_statvfs):
    repo, root = suite.make_case("host-free-space")
    print("fixture ready", flush=True)
    _, error = suite.attempt(lambda: suite.lanes.refresh(repo, ["workspace"], root))
assert observed, "fixture refresh did not reach the external free-space reader"
assert error is None, f"fixture refresh depends on host free space: {error!r}"
assert os.path.isdir(suite.lanes.seed_path(root, "workspace"))
'''
    env = dict(os.environ)
    env[reap.MIN_FREE_VAR] = "35"
    result = subprocess.run([sys.executable, "-B", "-c", child, TOOLS], env=env,
                            capture_output=True, text=True)
    assert "fixture ready" in result.stdout, (result.stdout, result.stderr)
    assert result.returncode == 0, (result.stdout, result.stderr)


def real_disk_guard_obeys_declared_minimum():
    """Fixture isolation must leave the real guard's refusal and control intact."""
    from types import SimpleNamespace
    from unittest.mock import patch

    observed = []

    def statvfs(path):
        observed.append(path)
        return SimpleNamespace(f_bavail=available[0], f_frsize=2**30)

    root = os.path.join(BOX, "disk-guard-boundary")
    write(os.path.join(root, reap.MARKER), os.path.realpath(root) + "\n")
    available = [9]
    with patch.dict(os.environ, {reap.SCRATCH_VAR: root}), patch.object(os, "statvfs", statvfs):
        assert reap.free_bytes(root) == 9 * 2**30
        _, error = attempt(lambda: reap.check_free(
            [root], env={reap.MIN_FREE_VAR: "10"}, root=root))
        assert isinstance(error, reap.DiskGuardError), repr(error)
        assert "9.0 GiB free" in str(error) and "=10" in str(error), str(error)
        available[0] = 11
        reap.check_free([root], env={reap.MIN_FREE_VAR: "10"}, root=root)
    assert observed == [root, root, root], observed


def short_disk_refused_before_any_write():
    """Below the declared minimum, new sweeps first (without re-taking the lane lock) and refuses
    while still short, before any clone or worktree exists."""
    repo, root = make_case("disk")
    lanes.refresh(repo, ["workspace"], root)
    calls = []

    def sweep(**kw):
        calls.append(kw)
        return {"deleted": [], "kept": [], "notes": [], "failed": []}

    env = {reap.MIN_FREE_VAR: "10"}
    saved = {k: os.environ.get(k) for k in env}
    os.environ.update(env)
    try:
        _, err = attempt(lambda: new(repo, "disk", ["workspace"], root, pnpm=False,
                                     free=lambda p: 0, sweep=sweep))
        if not isinstance(err, reap.DiskGuardError):
            fail(f"a short disk did not refuse the lane with the disk guard ({err!r})")
        if not calls or calls[0].get("hold_worktrees_lock") is not False:
            fail(f"a short disk did not sweep first, lock-free ({calls})")
        if os.path.lexists(lanes._lane_path(repo, "disk")) \
                or os.path.lexists(lanes.lane_target(root, "disk", "workspace")):
            fail("a lane refused for disk still left its worktree or build dir")
        calls.clear()
        lane, _ = new(repo, "disk", ["workspace"], root, pnpm=False,
                      free=lambda p: 1 << 50, sweep=sweep)
        if calls:
            fail("new swept although every volume had room")
        if not os.path.isdir(lane):
            fail("control: a lane with room was not minted")
    finally:
        for k, v in saved.items():
            if v is None:
                os.environ.pop(k, None)
            else:
                os.environ[k] = v


def unsigned_mobile_seed_drops_only_the_signing_team():
    """An unsigned seed must not bake the caller's signing team into tracked project inputs."""
    repo, root = make_case("seedteam")
    os.makedirs(os.path.join(repo, "mobile"))
    os.makedirs(lanes.seeds_dir(root), exist_ok=True)
    saved_run, saved_steps = lanes._run, lanes.STEPS
    saved_env = {key: os.environ.get(key) for key in ("APPLE_DEVELOPMENT_TEAM", "KEEP_SEED_ENV")}
    calls = []

    class BoundaryReached(Exception):
        pass

    def boundary(argv, cwd, env, log):
        calls.append((list(argv), dict(env)))
        if argv[:3] == ["pnpm", "tauri", "ios"]:
            raise BoundaryReached()
        return 0

    try:
        os.environ["APPLE_DEVELOPMENT_TEAM"] = "test-team"
        os.environ["KEEP_SEED_ENV"] = "kept"
        lanes._run = boundary
        lanes.STEPS = {"mobile": [("ios-sim", dict(DECLARED_STEPS["mobile"])["ios-sim"])]}
        _, error = attempt(lambda: lanes._refresh_one(root, repo, "mobile", "unused", None,
                                                    os.getpid(), None))
        if not isinstance(error, BoundaryReached):
            return fail(f"seed did not reach the external iOS build boundary: {error!r}")
        if len(calls) != 2 or calls[0][0] != lanes.PNPM_INSTALL:
            fail(f"seed did not install then build: {[argv for argv, _ in calls]}")
        for argv, env in calls:
            if "APPLE_DEVELOPMENT_TEAM" in env:
                fail(f"unsigned mobile seed inherited signing team: {argv}")
            if env.get("KEEP_SEED_ENV") != "kept":
                fail(f"unsigned mobile seed lost unrelated env: {argv}")
        if os.environ.get("APPLE_DEVELOPMENT_TEAM") != "test-team":
            fail("seed changed its caller's signing environment")
    finally:
        lanes._run, lanes.STEPS = saved_run, saved_steps
        for key, value in saved_env.items():
            if value is None:
                os.environ.pop(key, None)
            else:
                os.environ[key] = value


def lane_env_matches_the_seed():
    """Profile settings match seeds and printed env; only cargo children carry the job bound."""
    cores = os.cpu_count() or 1
    saved = os.environ.pop(lanes.JOBS_VAR, None)
    try:
        if lanes.build_jobs() != max(1, cores // lanes.JOBS_SHARE):
            fail(f"default job share is {lanes.build_jobs()}, not cores // {lanes.JOBS_SHARE}")
        for bad in ("0", "-1", str(cores + 1), "x", "2.5"):
            _, err = attempt(lambda b=bad: lanes.build_jobs({lanes.JOBS_VAR: b}))
            if err is None:
                fail(f"build_jobs accepted CARGO_BUILD_JOBS={bad}")
        if lanes.build_jobs({lanes.JOBS_VAR: "2"}) != 2:
            fail("an exported CARGO_BUILD_JOBS was not the lane's bound")
        env = lanes.cargo_env("/nowhere")
        for k, v in {**lanes.PROFILE_ENV, lanes.JOBS_VAR: str(lanes.build_jobs())}.items():
            if env.get(k) != v:
                fail(f"cargo_env carries {k}={env.get(k)!r}, not {v!r}")
        repo, root = make_case("envline")
        lines = lanes.env_lines("envline", root)
        for k, v in lanes.PROFILE_ENV.items():
            if not all(f"{k}={v}" in line for line in lines[:3]):
                fail(f"an env line lacks {k}={v}: {lines[:3]}")
        # No compiler wrapper: sccache keys a Rust unit by its source path and CARGO_TARGET_DIR, so
        # measured cross-lane reuse was zero, and every lane paid for a server it never hit.
        wrapped = [k for k in lanes.lane_env() if k == "RUSTC_WRAPPER" or k.startswith("SCCACHE_")]
        if wrapped or any("SCCACHE" in line or "RUSTC_WRAPPER" in line for line in lines):
            fail(f"the lane env still wires a compiler cache: {wrapped} {lines}")
        lanes.refresh(repo, ["workspace"], root)
        seed =lanes.seed_path(root, "workspace")
        stamp = lanes.read_stamp(seed)
        if stamp.get("profile_env") != lanes.PROFILE_ENV:
            fail(f"the seed stamp records profile env {stamp.get('profile_env')!r}")
        if lanes.seed_status(root, "workspace", repo)[0] != "fresh":
            fail("control: a seed just refreshed is not fresh")
        stamp["profile_env"] = {"CARGO_INCREMENTAL": "0"}
        with open(os.path.join(seed, lanes.STAMP), "w") as fh:
            json.dump(stamp, fh)
        state, why = lanes.seed_status(root, "workspace", repo)
        if state != "stale" or "profile env" not in why:
            fail(f"a seed built under another profile env reads {state}: {why}")
        # A stamp from before the field: measured to reuse fully, so fresh, and said so.
        del stamp["profile_env"]
        with open(os.path.join(seed, lanes.STAMP), "w") as fh:
            json.dump(stamp, fh)
        state, why = lanes.seed_status(root, "workspace", repo)
        if state != "fresh" or "profile env not recorded" not in why:
            fail(f"a seed stamped before the profile env field reads {state}: {why}")
    finally:
        if saved is not None:
            os.environ[lanes.JOBS_VAR] = saved


def warm_lane_runs_its_own_code():
    """Direct Cargo rebuilds an ordinary changed source and executes its new output.

    Hand-backdating a changed input after preparation is unsupported. Backdated inputs presented
    before preparation are covered by unchanged_units_and_preparation_controls.
    """
    repo, root = make_case("warm")
    lanes.refresh(repo, ["workspace"], root)
    lane, targets = new(repo, "probe", ["workspace"], root, pnpm=False)
    write(f"{lane}/util/src/lib.rs", "pub fn v() -> u32 { 2 }\n")
    # The seed's own CARGO_INCREMENTAL=0, as the §2.1 gate exports it: with a different setting the
    # profile alone dirties local packages, and the case would pass without the guard under test.
    p = subprocess.run(["cargo", "build", "-v", "--locked", "--offline"], cwd=lane,
                       env=lanes.cargo_env(targets["workspace"], {"CARGO_INCREMENTAL": "0"}),
                       capture_output=True, text=True)
    if p.returncode:
        return fail(f"lane build failed: {p.stderr[-800:]}")
    if "Fresh cfg-if" not in p.stderr:
        fail("registry dependency cfg-if was not Fresh in the cloned lane dir")
    for local in ("util", "app"):
        if f"Compiling {local} " not in p.stderr:
            fail(f"local package {local} was not recompiled in the lane: main's build would run")
    out = subprocess.run([os.path.join(targets["workspace"], "debug", "app")],
                         capture_output=True, text=True).stdout.strip()
    if out != "2":
        fail(f"lane binary printed {out!r}, not the lane's 2: another checkout's code ran")
    seed_result = subprocess.run([os.path.join(lanes.seed_path(root, "workspace"), "debug", "app")],
                                 capture_output=True, text=True)
    if seed_result.returncode or seed_result.stdout.strip() != "1":
        fail(f"the lane build changed the seed binary: {seed_result}")


def reused_manifest_dir_reads_lane_bytes():
    """Retained code reads the runtime package, not the seed's source tree."""
    repo, root = make_case("manifest-dir")
    write(f"{repo}/app/fixture.txt", "seed-value")
    write(f"{repo}/app/src/main.rs", 'fn main() { let root = std::env::var('
          '"CARGO_MANIFEST_DIR").expect("runtime package"); println!("{}", '
          'std::fs::read_to_string(std::path::Path::new(&root).join("fixture.txt")).unwrap()); }\n')
    git("add", "app", cwd=repo)
    git("commit", "-qm", "test(x): manifest path", cwd=repo)
    lanes.refresh(repo, ["workspace"], root)
    lane, targets = new(repo, "manifest-dir", ["workspace"], root, pnpm=False)
    write(f"{lane}/app/fixture.txt", "lane-value")
    p = subprocess.run(["cargo", "build", "-v", "--locked", "--offline"], cwd=lane,
                       env=lanes.cargo_env(targets["workspace"]), capture_output=True, text=True)
    assert p.returncode == 0, p.stderr
    binary = os.path.join(targets["workspace"], "debug", "app")
    runtime_env = {**os.environ, "CARGO_MANIFEST_DIR": os.path.join(lane, "app")}
    result = subprocess.run([binary], env=runtime_env, capture_output=True, text=True)
    assert result.returncode == 0 and result.stdout.strip() == "lane-value", (
        "retained runtime manifest consumer read another checkout", result, p.stderr)
    assert "Fresh app" in p.stderr and "Compiling app" not in p.stderr, p.stderr


def retained_nextest_archive_reads_relocated_fixture():
    """Runtime remapping must work without the build checkout or its target directory."""
    repo, root = make_case("nextest-relocation")
    write(f"{repo}/app/fixture.txt", "archive-source-value")
    write(f"{repo}/app/tests/relocation.rs", r'''#[test]
fn retained_archive_reads_relocated_fixture() {
    let original = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    assert!(!original.exists(), "build checkout is still available");
    let runtime = std::env::var("CARGO_MANIFEST_DIR").unwrap();
    assert_ne!(std::path::Path::new(&runtime), original);
    let fixture = std::fs::read_to_string(
        std::path::Path::new(&runtime).join("fixture.txt")).unwrap();
    std::fs::write(std::env::var("PROBE_OUT").unwrap(),
        format!("{}\n{}\n{}\nselected\n", original.display(), runtime, fixture)).unwrap();
}
''')
    with open(os.path.join(CHECKOUT, ".github", "workflows", "ci.yml")) as fh:
        pins = set(re.findall(r"cargo-nextest@([0-9.]+)", fh.read()))
    assert len(pins) == 1, pins
    version = subprocess.run(["cargo", "nextest", "--version"], cwd=repo,
                             capture_output=True, text=True, timeout=30)
    assert version.returncode == 0 and version.stdout.split()[1] in pins, version
    archive = os.path.join(root, "retained.tar.zst")
    target = os.path.join(root, "archive-build")
    env = lanes.cargo_env(target)
    env.pop("CARGO_MANIFEST_DIR", None)
    built = subprocess.run(["cargo", "nextest", "archive", "--locked", "--offline",
                            "-p", "app", "--test", "relocation", "--archive-file", archive],
                           cwd=repo, env=env, capture_output=True, text=True, timeout=180)
    assert built.returncode == 0, (built.stdout, built.stderr)
    relocated = os.path.join(os.path.dirname(repo), "relocated")
    shutil.copytree(repo, relocated, ignore=shutil.ignore_patterns(".git", "target"))
    expected_fixture = "relocated-lane-value"
    write(f"{relocated}/app/fixture.txt", expected_fixture)
    marker = os.path.join(root, "relocation-completed.txt")
    extracted = os.path.join(root, "extracted")
    os.mkdir(extracted)
    os.rename(repo, repo + "-unavailable")
    os.rename(target, target + "-unavailable")
    try:
        assert not os.path.exists(repo) and not os.path.exists(target)
        assert not os.path.exists(marker)
        run_env = lanes.cargo_env(os.path.join(root, "archive-run"), {"PROBE_OUT": marker})
        run_env.pop("CARGO_MANIFEST_DIR", None)
        ran = subprocess.run(["cargo", "nextest", "run", "--archive-file", archive,
                              "--workspace-remap", relocated, "--extract-to", extracted,
                              "-E", "test(=retained_archive_reads_relocated_fixture)",
                              "--no-fail-fast"], cwd=relocated, env=run_env,
                             capture_output=True, text=True, timeout=60)
        assert ran.returncode == 0, (ran.stdout, ran.stderr)
        with open(marker) as fh:
            facts = fh.read().splitlines()
        assert facts == [os.path.realpath(os.path.join(repo, "app")),
                         os.path.realpath(os.path.join(relocated, "app")),
                         expected_fixture, "selected"], facts
        assert not os.path.exists(target), "archive run rebuilt the original target"
        print("nextest archive: retained test read relocated fixture with source unavailable")
    finally:
        os.rename(repo + "-unavailable", repo)
        os.rename(target + "-unavailable", target)


def preparation_guards_without_reseed_debt():
    from unittest.mock import patch

    for set_name in lanes.SETS:
        target = lanes.lane_target("/control", "control", set_name)
        marker = os.path.join(target, ".hylla-preparing")
        with patch.object(lanes.reap, "_root", return_value="/control"), \
                patch.object(lanes.os.path, "lexists", side_effect=lambda path: path == marker), \
                patch.object(lanes, "owed_sets") as owed:
            _, err = attempt(lambda: lanes.settle_owed("/repo", "control"))
            assert isinstance(err, lanes.LaneError) and "interrupted" in str(err), err
            owed.assert_not_called()
        for command in ("env", "cli", "app", "graph"):
            with patch.object(lanes.reap, "_root", return_value="/control"), \
                    patch.object(lanes.os.path, "lexists", side_effect=lambda path: path == marker), \
                    patch.object(lanes, "owed_sets") as owed, \
                    patch.object(lanes.lanetest, "run_guards"), \
                    patch.object(lanes.worktrees, "lease_from_checkout") as lease:
                _, err = attempt(lambda: lanes.main([command, "control"]))
                assert isinstance(err, lanes.LaneError) and "interrupted" in str(err), err
                owed.assert_not_called()
                lease.assert_not_called()


def clone_marks_before_copying_any_stamp():
    from unittest.mock import mock_open, patch

    for set_name in lanes.SETS:
        target = lanes.lane_target("/control", "control", set_name)
        events = []
        with patch.object(lanes.os.path, "lexists", return_value=False), \
                patch.object(lanes.reap, "_confine"), \
                patch.object(lanes.os, "mkdir", side_effect=lambda path: events.append("mkdir")), \
                patch("builtins.open", mock_open()) as opened, \
                patch.object(lanes.reap, "write_cargo_tag"), \
                patch.object(lanes.subprocess, "run") as run:
            def copied(*args, **kwargs):
                opened.assert_called_once_with(os.path.join(target, ".hylla-preparing"),
                                               "x", encoding="utf-8")
                assert events == ["mkdir"]
                assert args[0][-2:] == ["/seed/.", target]
                return subprocess.CompletedProcess(args[0], 0)
            run.side_effect = copied
            lanes.clone("/seed", target, preparing=True)


def recovery_requires_complete_generation():
    from unittest.mock import patch

    stamp = {"lock_sha256": "a" * 64, "profile_sha256": "b" * 64, "commit": "c" * 40,
             "toolchain": "rustc control", "built_at": "control", "profile_env": {},
             "steps": ["cli"], "inputs": {"src/lib.rs": "d" * 64}}
    assert lanes._valid_generation(stamp)
    for field in stamp:
        incomplete = {k: v for k, v in stamp.items() if k != field}
        assert not lanes._valid_generation(incomplete), field
    for current, recovery in (({}, stamp), (None, {})):
        old = "/control/hylla-seeds/old-workspace-999999999"
        with patch.object(lanes.os, "listdir", return_value=[os.path.basename(old)]), \
                patch.object(lanes.lanetest, "_alive", return_value=False), \
                patch.object(lanes, "_seed_lock", return_value=contextlib.nullcontext()), \
                patch.object(lanes, "read_stamp", side_effect=[current, recovery]), \
                patch.object(lanes.os.path, "lexists", return_value=current is not None), \
                patch.object(lanes, "_minted_seed_child"), \
                patch.object(lanes.os, "rename") as rename, \
                patch.object(lanes.shutil, "rmtree") as remove:
            _, err = attempt(lambda: lanes._clear_dead_refreshes("/repo", "/control"))
            assert isinstance(err, lanes.LaneError), err
            rename.assert_not_called()
            remove.assert_not_called()


LIGHT_REUSE_CASES = (preparation_guards_without_reseed_debt, clone_marks_before_copying_any_stamp,
                     recovery_requires_complete_generation)


def unchanged_units_and_preparation_controls():
    repo, root = make_case("reuse-inputs")
    lanes.refresh(repo, ["workspace"], root)
    lane, targets = new(repo, "reuse-inputs", ["workspace"], root, pnpm=False)
    target = targets["workspace"]
    p = subprocess.run(["cargo", "build", "-v", "--locked", "--offline"], cwd=lane,
                       env=lanes.cargo_env(target), capture_output=True, text=True)
    assert p.returncode == 0, p.stderr
    assert "Fresh util" in p.stderr and "Fresh app" in p.stderr, p.stderr
    # Different committed branch and dirty materialized bytes are separate controls.
    write(f"{lane}/util/src/lib.rs", "pub fn v() -> u32 { 2 }\n")
    git("commit", "-qam", "test(x): branch leaf", cwd=lane)
    os.utime(f"{lane}/util/src/lib.rs", (PAST, PAST))
    lanes.prepare_inputs(lane, target, "workspace")
    assert os.stat(f"{lane}/util/src/lib.rs").st_mtime > PAST
    p = subprocess.run(["cargo", "build", "-v", "--locked", "--offline"], cwd=lane,
                       env=lanes.cargo_env(target), capture_output=True, text=True)
    assert p.returncode == 0, p.stderr
    assert "Compiling util" in p.stderr and "Compiling app" in p.stderr, p.stderr
    assert "Fresh cfg-if" in p.stderr, p.stderr
    for folder, expected in ((target, "2"), (lanes.seed_path(root, "workspace"), "1")):
        result = subprocess.run([os.path.join(folder, "debug", "app")],
                                capture_output=True, text=True)
        assert result.returncode == 0 and result.stdout.strip() == expected, result
    write(f"{lane}/util/src/lib.rs", "pub fn v() -> u32 { 3 }\n")
    os.utime(f"{lane}/util/src/lib.rs", (PAST, PAST))
    lanes.prepare_inputs(lane, target, "workspace")
    assert os.stat(f"{lane}/util/src/lib.rs").st_mtime > PAST
    future = os.path.join(target, "future-cache-control")
    write(future, "future")
    os.utime(future, (time.time() + 3600, time.time() + 3600))
    _, err = attempt(lambda: lanes.prepare_inputs(lane, target, "workspace"))
    assert isinstance(err, lanes.LaneError) and "future cached" in str(err), err
    _, err = attempt(lambda: lanes.read_stamp(target))
    assert isinstance(err, lanes.LaneError) and "interrupted" in str(err), err


BAKER_BUILD = """fn main() {
    let out = std::env::var("OUT_DIR").unwrap();
    std::fs::write(format!("{out}/data.txt"), "x").unwrap();
    std::fs::write(format!("{out}/list"), format!("{out}/data.txt")).unwrap();
    println!("cargo:LIST={out}/list");
    println!("cargo:rerun-if-env-changed=BAKER_NEVER_SET");
}
"""
READER_BUILD = """fn main() {
    let list = std::env::var("DEP_BAKER_LIST").unwrap();
    let data = std::fs::read_to_string(&list).unwrap();
    if let Err(e) = std::fs::read_to_string(data.trim()) {
        panic!("baked path {data}: {e}");
    }
}
"""


def make_baked_case(name):
    """(repo, root): a local `app` whose build script reads a file list a REGISTRY package's build
    script wrote, holding that package's absolute OUT_DIR: tauri's permission lists, in small.

    `baker` comes from a directory source standing in for crates.io at one fixed path outside the
    repo, so it is not a local package and no checkout changes its fingerprint.
    """
    base = tempfile.mkdtemp(dir=BOX, prefix=name + "-")
    repo, root, vendor = (os.path.join(base, d) for d in ("main", "scratch", "vendor"))
    os.makedirs(root)
    write(f"{vendor}/baker/Cargo.toml", '[package]\nname = "baker"\nversion = "0.1.0"\n'
          'edition = "2021"\nlinks = "baker"\nbuild = "build.rs"\n')
    write(f"{vendor}/baker/build.rs", BAKER_BUILD)
    write(f"{vendor}/baker/src/lib.rs", "")
    write(f"{vendor}/baker/.cargo-checksum.json", json.dumps({"files": {}, "package": "0" * 64}))
    write(f"{repo}/.cargo/config.toml", '[source.crates-io]\nreplace-with = "vendored"\n'
          f'[source.vendored]\ndirectory = "{vendor}"\n')
    write(f"{repo}/Cargo.toml", '[workspace]\nmembers = ["app"]\nresolver = "2"\n')
    write(f"{repo}/app/Cargo.toml", '[package]\nname = "app"\nversion = "0.0.0"\nedition = "2021"\n'
          'build = "build.rs"\n[dependencies]\nbaker = "=0.1.0"\n')
    write(f"{repo}/app/build.rs", READER_BUILD)
    write(f"{repo}/app/src/main.rs", "fn main() {}\n")
    write(f"{repo}/.gitignore", "/target\ngraphify-out/\n")
    subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=repo, check=True,
                   capture_output=True)
    git("init", "-q", "-b", "main", cwd=repo)
    git("config", "user.email", "t@t", cwd=repo)
    git("config", "user.name", "t", cwd=repo)
    git("add", "-A", cwd=repo)
    git("commit", "-q", "-m", "feat(x): baked", cwd=repo)
    reap.init_root(root, repo=repo)
    os.environ[reap.SCRATCH_VAR] = root
    # `new` refuses an undeclared cap; this case tests baked paths, so the cap is set out of reach.
    declare_lane_cap(root, 1000, 1)
    return repo, root


def in_another_process(fn):
    """Run `fn` in a forked child, so it sees another pid; returns its error text, or None.

    A refresh names its build dir after its pid: two in one process build at ONE path, which is
    exactly the case where a baked path happens to resolve.
    """
    r, w = os.pipe()
    pid = os.fork()
    if pid == 0:
        os.close(r)
        try:
            fn()
        except BaseException as e:  # noqa: BLE001 - the parent asserts on it
            os.write(w, f"{type(e).__name__}: {e}".encode()[-4000:] or b"failed")
        os._exit(0)
    os.close(w)
    with os.fdopen(r, "rb") as fh:
        text = fh.read().decode(errors="replace")
    os.waitpid(pid, 0)
    return text or None


def baked_paths_are_rebuilt_in_every_clone():
    """A registry package whose build script bakes its OUT_DIR into a file stays FRESH in a lane's
    clone, its files pointed at the clone with their mtimes kept: unrewritten, a dependant reads
    paths of the dir the seed was built in, which the swap renamed away; cleaned instead, it and
    everything above it rebuild in every clone."""
    repo, root = make_baked_case("baked")
    saved = lanes.PATH_BAKED
    lanes.PATH_BAKED = {**saved, "workspace": ["baker"]}
    try:
        lanes.refresh(repo, ["workspace"], root)
        seed = lanes.seed_path(root, "workspace")
        lists = [os.path.join(d, "list") for d, _, files in os.walk(seed) if "list" in files]
        baked = [open(p).read() for p in lists]
        # The premise, on the seed itself: without it nothing below could tell a fix from no bug.
        if len(baked) != 1 or f"build-workspace-{os.getpid()}" not in baked[0] \
                or os.path.exists(baked[0]):
            return fail(f"control: the seed's baked list is not a dead build-dir path: {baked}")
        err = in_another_process(lambda: lanes.refresh(repo, ["workspace"], root))
        if err:
            fail(f"a second refresh, cloned from a seed with baked paths, failed: {err[-600:]}")
        seed_mtime = os.stat(lists[0]).st_mtime_ns
        lane, targets = new(repo, "baked", ["workspace"], root, pnpm=False)
        target = targets["workspace"]
        mine = [os.path.join(d, "list") for d, _, files in os.walk(target) if "list" in files]
        if len(mine) != 1 or not open(mine[0]).read().startswith(target + os.sep) \
                or os.stat(mine[0]).st_mtime_ns != seed_mtime:
            fail(f"the clone's baked list is not this dir's, mtime kept: {mine}")
        p = subprocess.run(["cargo", "build", "-v", "--locked", "--offline"], cwd=lane,
                           env=lanes.cargo_env(target), capture_output=True, text=True)
        if p.returncode:
            fail(f"a lane cloned from a seed with baked paths cannot build: {p.stderr[-600:]}")
        if "Fresh baker" not in p.stderr or "Compiling baker" in p.stderr:
            fail(f"the path-baked package was rebuilt in the clone, not kept Fresh:\n"
                 f"{p.stderr[-1200:]}")
        lanes.PATH_BAKED = {**saved, "workspace": ["no-such-package"]}
        _, err = attempt(lambda: lanes.rewrite_baked(target, "workspace"))
        if not isinstance(err, lanes.LaneError):
            fail("a path-baked package the clone holds no build of passed quietly")
        lanes.PATH_BAKED = {**saved, "workspace": ["baker"]}
        run = os.path.dirname(os.path.dirname(mine[0]))
        write(os.path.join(run, "root-output"), "/elsewhere/out\n")
        _, err = attempt(lambda: lanes.rewrite_baked(target, "workspace"))
        if not isinstance(err, lanes.LaneError):
            fail("a root-output naming some other run dir was rewritten by guesswork")
    finally:
        lanes.PATH_BAKED = saved
    for s in ("tauri", "mobile"):
        if "tauri" not in lanes.PATH_BAKED[s]:
            fail(f"the {s} set no longer cleans tauri, whose permission lists bake its OUT_DIR")


def retained_generated_consumer_executes_lane_paths():
    repo, root = make_baked_case("retained-consumer")
    write(f"{repo}/app/build.rs", READER_BUILD.replace(
        'let data =', 'println!("cargo:rustc-env=RETAINED_LIST={list}");\n    let data ='))
    write(f"{repo}/app/src/main.rs", 'fn main() { let list = std::fs::read_to_string('
          'env!("RETAINED_LIST")).unwrap(); println!("{}", '
          'std::fs::read_to_string(list.trim()).unwrap()); }\n')
    git("commit", "-qam", "test(x): retained generated consumer", cwd=repo)
    saved = lanes.PATH_BAKED
    lanes.PATH_BAKED = {**saved, "workspace": ["baker"]}
    try:
        lanes.refresh(repo, ["workspace"], root)
        lane, targets = new(repo, "retained", ["workspace"], root, pnpm=False)
        target = targets["workspace"]
        assert seed_units(target, "app"), "consumer removed before relocation control"
        for directory, _, files in os.walk(target):
            if "data.txt" in files:
                write(os.path.join(directory, "data.txt"), "lane-generated-value")
        p = subprocess.run(["cargo", "build", "-v", "--locked", "--offline"], cwd=lane,
                           env=lanes.cargo_env(target), capture_output=True, text=True)
        assert p.returncode == 0, p.stderr
        result = subprocess.run([os.path.join(target, "debug", "app")],
                                capture_output=True, text=True)
        assert result.returncode == 0 and result.stdout.strip() == "lane-generated-value", (
            "generated-path consumer read a dead or foreign path", result, p.stderr)
        if "Fresh app" in p.stderr and "Compiling app" not in p.stderr:
            print("generated consumer: retained reuse")
        else:
            assert "Compiling app" in p.stderr, p.stderr
            print("generated consumer: safe rebuild, not retained reuse")
    finally:
        lanes.PATH_BAKED = saved


def baked_rewrite_touches_only_exported_files():
    """Only files the run exports as metadata are rewritten, under any target triple: a file it
    names to cargo (`rerun-if-changed`) and one no dependant is told about (tauri's iOS run keeps
    a read-only SwiftPM checkout in its OUT_DIR) are left as they are."""
    base = tempfile.mkdtemp(dir=BOX, prefix="exported-")
    target = os.path.join(base, "lane")
    old_root = "/gone/build-tauri-1"
    run = os.path.join(target, "aarch64-apple-ios-sim", "debug", "build", "tauri-0123456789abcdef")
    old_out = f"{old_root}/aarch64-apple-ios-sim/debug/build/tauri-0123456789abcdef/out"
    write(os.path.join(run, "root-output"), old_out + "\n")
    write(os.path.join(run, "output"), f"cargo:rerun-if-changed={old_out}/watched\n"
          f"cargo:rustc-link-search=native={old_out}/lib\n"
          f"cargo:core__PERMISSION_FILES_PATH={old_out}/list\n")
    for name in ("list", "watched", "swift/.git/config"):
        write(os.path.join(run, "out", name), f'["{old_out}/x.toml"]')
    locked = os.path.join(run, "out", "swift/.git/config")
    os.chmod(locked, 0o444)
    saved = lanes.PATH_BAKED
    lanes.PATH_BAKED = {**saved, "workspace": ["tauri"]}
    try:
        got, err = attempt(lambda: lanes.rewrite_baked(target, "workspace"))
    finally:
        lanes.PATH_BAKED = saved
    if err or got != 1:
        return fail(f"rewrite of one exported list returned {got!r} ({err!r})")
    new_out = os.path.join(run, "out")
    if open(os.path.join(new_out, "list")).read() != f'["{new_out}/x.toml"]':
        fail("the exported list was not pointed at the clone")
    for name in ("watched", "swift/.git/config"):
        if open(os.path.join(new_out, name)).read() != f'["{old_out}/x.toml"]':
            fail(f"{name}, which no dependant is told about, was rewritten")


BIN_EXE_TEST = '''#[test]
fn runs_the_bin() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_app")).output().expect("spawn the bin");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "1");
}
'''


def baked_bin_paths_rebuild_in_every_clone():
    """A test that spawns its package's binary through `env!("CARGO_BIN_EXE_app")` runs in a lane
    cloned from the seed: kept fresh, it holds the path of the dir the seed was built in, which the
    swap renamed away, and fails to spawn."""
    repo, root = make_case("bin-exe")
    write(f"{repo}/app/tests/bin.rs", BIN_EXE_TEST)
    git("add", "app", cwd=repo)
    git("commit", "-qm", "test(x): spawn the bin", cwd=repo)
    saved = lanes.STEPS
    lanes.STEPS = {"workspace": [("tests", ["cargo", "test", "--locked", "--offline", "--no-run"])]}
    try:
        lanes.refresh(repo, ["workspace"], root)
        seed = lanes.seed_path(root, "workspace")
        baked = [line for d in stale_d_files(seed) for line in d[1]]
        # The premise, on the seed itself: without it nothing below could tell a fix from no bug.
        if not baked or any(os.path.exists(v) for v in baked):
            return fail(f"control: the seed's test holds no dead CARGO_BIN_EXE path: {baked}")
        lane, targets = new(repo, "bin-exe", ["workspace"], root, pnpm=False)
        p = subprocess.run(["cargo", "test", "-v", "--locked", "--offline", "--test", "bin"],
                           cwd=lane, env=lanes.cargo_env(targets["workspace"]),
                           capture_output=True, text=True)
        if p.returncode:
            fail(f"a lane test spawning its bin failed in a clone: {(p.stdout + p.stderr)[-1200:]}")
        if "Fresh cfg-if" not in p.stderr:
            fail("a unit with no stale path was rebuilt, not kept Fresh")
    finally:
        lanes.STEPS = saved


def stale_d_files(target):
    """(path, CARGO_BIN_EXE values) of each `deps/*.d` in `target` naming an absolute bin path."""
    found = []
    deps = os.path.join(target, "debug", "deps")
    for name in sorted(os.listdir(deps)):
        if name.endswith(".d"):
            with open(os.path.join(deps, name)) as fh:
                values = [ln.split("=", 1)[1].strip() for ln in fh
                          if ln.startswith("# env-dep:CARGO_BIN_EXE_") and "=/" in ln]
            if values:
                found.append((name, values))
    return found


def stale_env_units_drop_only_dead_paths():
    """In a clone, a unit whose dep-info names an env value under the seed's old build dir, or
    under any path that is gone, loses its fingerprint; a placeholder, a value in the clone, one in
    the lane checkout and a live registry path keep theirs; a dep-info that does not decode is
    dropped; a dep-info with no fingerprint of its own is refused."""
    base = tempfile.mkdtemp(dir=BOX, prefix="stale-env-")
    target, checkout = os.path.join(base, "lane"), os.path.join(base, "checkout")
    old = os.path.join(base, "gone", "build-workspace-1")
    live = os.path.join(base, "registry", "cfg-if")
    os.makedirs(live)
    os.makedirs(checkout)
    # The old build dir's bin still exists here, so only the learned build dir can condemn it.
    write(f"{old}/debug/app", "")
    deps = os.path.join(target, "debug", "deps")
    units = {
        "bin-1111111111111111": f"CARGO_BIN_EXE_app={old}/debug/app",
        "out-2222222222222222": f"OUT_DIR={old}/debug/build/x-0000000000000000/out",
        "man-3333333333333333": f"CARGO_MANIFEST_DIR={base}/gone/src-1/app",
        "holder-4444444444444444": "CARGO_BIN_EXE_app=placeholder:app",
        "own-5555555555555555": f"CARGO_BIN_EXE_app={target}/debug/app",
        "lane-6666666666666666": f"CARGO_MANIFEST_DIR={checkout}/app",
        "reg-7777777777777777": f"CARGO_MANIFEST_DIR={live}",
        "unset-8888888888888888": "HOME_NOT_SET",
    }
    for stem, env in units.items():
        write(os.path.join(deps, stem + ".d"), f"{old}/debug/deps/{stem}.d: src/lib.rs\n\n"
              f"src/lib.rs:\n\n# env-dep:{env}\n")
        os.makedirs(os.path.join(target, "debug", ".fingerprint", "pkg-" + stem.split("-")[1]))
    with open(os.path.join(deps, "bad-9999999999999999.d"), "wb") as fh:
        fh.write(b"\xff\xfe not utf-8\n# env-dep:X=\xff\n")
    os.makedirs(os.path.join(target, "debug", ".fingerprint", "pkg-9999999999999999"))
    got, err = attempt(lambda: lanes.drop_stale_env_units(target, checkout))
    if err:
        return fail(f"drop_stale_env_units raised {err!r}")
    left = sorted(n.split("-")[1] for n in os.listdir(os.path.join(target, "debug", ".fingerprint")))
    want = sorted(s.split("-")[1] for s in ("holder-4444444444444444", "own-5555555555555555",
                                            "lane-6666666666666666", "reg-7777777777777777",
                                            "unset-8888888888888888"))
    if left != want:
        fail(f"fingerprints kept {left}, want {want}")
    if got != (4, 9):
        fail(f"drop_stale_env_units returned {got!r}, want (4 dropped, 9 units)")
    write(os.path.join(deps, "lost-aaaaaaaaaaaaaaaa.d"), f"x: y\n# env-dep:OUT_DIR={old}/out\n")
    _, err = attempt(lambda: lanes.drop_stale_env_units(target, checkout))
    if not isinstance(err, lanes.LaneError):
        fail("a dep-info with no fingerprint of its own passed quietly")


def graph_sources(checkout):
    with open(lanegraph.graph_json(checkout)) as fh:
        return {n.get("source_file") or "" for n in json.load(fh)["nodes"]}


def lane_has_its_own_graph():
    """`new` builds the lane's own graph of the lane's own branch with real graphify, logs where and
    when, and names the query line; a build that fails fails `new`."""
    repo, root = make_case("graph")
    # Only on the lane's branch: a graph copied from main, or built anywhere else, lacks it.
    git("checkout", "-q", "-b", "side", cwd=repo)
    write(f"{repo}/util/src/extra.rs", "pub fn only_on_side() -> u32 { 7 }\n")
    git("add", "-A", cwd=repo)
    git("commit", "-q", "-m", "feat(x): side", cwd=repo)
    git("checkout", "-q", "main", cwd=repo)
    lanes.refresh(repo, ["workspace"], root)
    lane, _ = new(repo, "graphed", ["workspace"], root, pnpm=False, base="side")
    if not os.path.isfile(lanegraph.graph_json(lane)):
        return fail("a lane was minted with no graphify graph")
    sources = graph_sources(lane)
    if not any(s.endswith("util/src/extra.rs") for s in sources):
        fail(f"the lane's graph lacks its own branch's file: {sorted(sources)}")
    if os.path.exists(lanegraph.graph_json(repo)):
        fail("minting a lane wrote a graph into main")
    with open(lanegraph.LOG) as fh:
        logged = fh.read()
    if f"start cwd={os.path.realpath(lane)} " not in logged or "exit=0" not in logged:
        fail(f"the rebuild log does not name the lane's cwd and exit: {logged[-400:]!r}")
    lines = lanes.env_lines("graphed", root, repo=repo)
    if not any(lanegraph.graph_json(lane) in line and "project_path" in line for line in lines):
        fail(f"the env lines do not name the lane's graph: {lines}")

    # A graphify that fails, and one that exits 0 and writes nothing: both refuse loudly.
    saved = lanegraph.GRAPHIFY
    try:
        for fake, job in (("/usr/bin/false", "graphfail"), ("/usr/bin/true", "graphnone")):
            lanegraph.GRAPHIFY = fake
            _, err = attempt(lambda j=job: new(repo, j, ["workspace"], root, pnpm=False))
            if not isinstance(err, lanes.LaneError) or "WITHOUT a graph" not in str(err):
                fail(f"a lane whose graph build ran {fake} was minted quietly ({err!r})")
    finally:
        lanegraph.GRAPHIFY = saved


def move_mains_lock(repo, dep='itoa = "=1.0.18"', body="itoa::Buffer::new().format(5u8).len() "
                    "as u32 + 2"):
    write(f"{repo}/util/Cargo.toml", '[package]\nname = "util"\nversion = "0.0.0"\n'
          f'edition = "2021"\n[dependencies]\n{dep}\n')
    write(f"{repo}/util/src/lib.rs", f"pub fn v() -> u32 {{ {body} }}\n")
    subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=repo, check=True,
                   capture_output=True)
    git("commit", "-q", "-am", "feat(x): dep", cwd=repo)


def stale_seed_refreshes_itself():
    """DL-591: a seed main's lock outgrew is rebuilt by `new` itself, never refused for a person to
    remember `seed refresh`; --allow-stale-seed still clones it as it is."""
    repo, root = make_case("stale")
    lanes.refresh(repo, ["workspace"], root)
    move_mains_lock(repo)
    _, err = attempt(lambda: new(repo, "stale-ok", ["workspace"], root, pnpm=False,
                                 allow_stale=True))
    if err is not None:
        fail(f"--allow-stale-seed refused: {err}")
    if lanes.seed_status(root, "workspace", repo)[0] != "stale":
        fail("--allow-stale-seed refreshed the seed it was told to use as it is")
    _, err = attempt(lambda: new(repo, "stale", ["workspace"], root, pnpm=False))
    if err is not None:
        return fail(f"a lane over a stale seed was refused instead of refreshing it: {err}")
    seed = lanes.read_stamp(lanes.seed_path(root, "workspace"))
    if lanes.seed_status(root, "workspace", repo)[0] != "fresh":
        fail("`new` over a stale seed did not refresh it")
    if not lanes._same_seed(lanes.read_stamp(lanes.lane_target(root, "stale", "workspace")), seed):
        fail("`new` over a stale seed cloned something other than the refreshed seed")


def refresh_builds_from_empty():
    """A refresh never starts from the previous seed: cargo has no GC, so a seed cloned forward
    keeps every old unit it ever built and only grows."""
    repo, root = make_case("fromempty")
    lanes.refresh(repo, ["workspace"], root)
    seed = lanes.seed_path(root, "workspace")
    left_over = os.path.join(seed, "debug", "deps", "libold-0000000000000000.rlib")
    write(left_over, "an artifact no current build makes\n")
    cloned = []
    saved = lanes.clone

    def spy(src, dest):
        cloned.append(src)
        return saved(src, dest)

    lanes.clone = spy
    try:
        lanes.refresh(repo, ["workspace"], root)
    finally:
        lanes.clone = saved
    if any(os.path.realpath(s) == os.path.realpath(seed) for s in cloned):
        fail(f"refresh cloned the previous seed: {cloned}")
    if os.path.lexists(os.path.join(seed, "debug", "deps", "libold-0000000000000000.rlib")):
        fail("the refreshed seed still holds an artifact only the previous seed had")
    if lanes.seed_status(root, "workspace", repo)[0] != "fresh":
        fail("a seed refreshed from empty is not fresh")


def seed_units(seed, package):
    """Every path in the seed's debug dir that cargo named after `package`'s crate."""
    crate = package.replace("-", "_")
    found = []
    for d, dirs, files in os.walk(os.path.join(seed, "debug")):
        for n in dirs + files:
            stem = n[3:] if n.startswith("lib") else n
            if stem == package or stem.startswith((package + "-", crate + "-", crate + ".")) \
                    or stem == crate:
                found.append(os.path.relpath(os.path.join(d, n), seed))
    return found


def seed_keeps_local_units():
    """Local units must survive publication, or lane reuse has no positive control."""
    repo, root = make_case("slim")
    lanes.refresh(repo, ["workspace"], root)
    seed = lanes.seed_path(root, "workspace")
    # Positive control: the dependency a lane needs warm is still there.
    if not seed_units(seed, "cfg-if"):
        fail("control: the refreshed seed holds no cfg-if unit, so nothing below can discriminate")
    for local in ("app", "util"):
        left = seed_units(seed, local)
        if not left:
            fail(f"the refreshed seed lost local package {local}")
    if lanes.seed_status(root, "workspace", repo)[0] != "fresh":
        fail("a seed retaining local packages no longer reads fresh")


def failed_publication_restores_seed():
    repo, root = make_case("publish-rollback")
    lanes.refresh(repo, ["workspace"], root)
    seed = lanes.seed_path(root, "workspace")
    before = lanes.read_stamp(seed)
    rename = os.rename

    def fail_publication(src, dest):
        if os.path.basename(src).startswith("build-") and dest == seed:
            raise OSError("second rename control")
        return rename(src, dest)

    lanes.os.rename = fail_publication
    try:
        _, err = attempt(lambda: lanes.refresh(repo, ["workspace"], root))
    finally:
        lanes.os.rename = rename
    assert isinstance(err, OSError) and "second rename control" in str(err), err
    assert lanes.read_stamp(seed) == before, (
        f"failed publication did not restore seed {seed}; expected generation {before!r}"
    )
    # A crash between renames leaves only old; dead-refresh recovery must restore it.
    old = os.path.join(lanes.seeds_dir(root), "old-workspace-999999999")
    rename(seed, old)
    lanes._clear_dead_refreshes(repo, root)
    assert lanes.read_stamp(seed) == before and not os.path.exists(old), (
        f"dead-refresh recovery did not restore seed {seed}; expected generation {before!r} "
        f"and no retained directory {old}"
    )


def refresh_refuses_headroom_before_staging():
    repo, root = make_case("refresh-headroom")
    check_free = lanes.reap.check_free

    def refuse(*args, **kwargs):
        raise reap.DiskGuardError("headroom control")

    lanes.reap.check_free = refuse
    try:
        _, err = attempt(lambda: lanes.refresh(repo, ["workspace"], root))
    finally:
        lanes.reap.check_free = check_free
    assert isinstance(err, reap.DiskGuardError), err
    assert not os.path.lexists(lanes.seeds_dir(root))


def failed_refresh_keeps_seed():
    repo, root = make_case("broken")
    lanes.refresh(repo, ["workspace"], root)
    before = lanes.read_stamp(lanes.seed_path(root, "workspace"))
    write(f"{repo}/util/src/lib.rs", "pub fn v() -> u32 { not rust }\n")
    git("commit", "-q", "-am", "fix(x): break", cwd=repo)
    _, err = attempt(lambda: lanes.refresh(repo, ["workspace"], root))
    if err is None:
        return fail("a refresh whose build failed reported success")
    after = lanes.read_stamp(lanes.seed_path(root, "workspace"))
    if after != before:
        fail("a failed refresh replaced or damaged the working seed")
    left = sorted(os.listdir(lanes.seeds_dir(root)))
    if [n for n in left if n.startswith(("build-", "old-", "src-"))]:
        fail(f"a failed refresh left its scratch behind: {left}")
    if "src-" in git("worktree", "list", cwd=repo):
        fail("a failed refresh left its source worktree registered")


def clone_waits_for_swap():
    """A clone never reads a seed mid-swap: it waits on the lock, and a stuck lock is loud."""
    repo, root = make_case("lock")
    lanes.refresh(repo, ["workspace"], root)
    fh = open(os.path.join(lanes.seeds_dir(root), lanes.LOCK), "a")
    fcntl.flock(fh, fcntl.LOCK_EX)
    saved, lanes.LOCK_WAIT_S = lanes.LOCK_WAIT_S, 0.5
    try:
        _, err = attempt(lambda: new(repo, "locked", ["workspace"], root, pnpm=False))
    finally:
        lanes.LOCK_WAIT_S = saved
        fcntl.flock(fh, fcntl.LOCK_UN)
        fh.close()
    if err is None:
        fail("a lane cloned the seed while a refresh held the swap lock")
    if os.path.lexists(lanes.lane_target(root, "locked", "workspace")):
        fail("a lane that could not take the lock still left a build dir")
    if os.path.lexists(lanes._lane_path(repo, "locked")):
        fail("a lane that could not take the lock still created its worktree")


def refuses_what_it_did_not_mint():
    repo, root = make_case("mint")
    lanes.refresh(repo, ["workspace"], root)
    taken = lanes.lane_target(root, "taken", "workspace")
    write(os.path.join(taken, "work.txt"), "someone's\n")
    _, err = attempt(lambda: new(repo, "taken", ["workspace"], root, pnpm=False))
    if err is None or not os.path.isfile(os.path.join(taken, "work.txt")):
        fail("new cloned over an existing build dir")
    # Each layer alone: new() refuses before touching anything, and clone() refuses on its own.
    if err is not None and "another lane of that name" not in str(err):
        fail(f"new reached past its existing-target check: {err}")
    if os.path.lexists(lanes._lane_path(repo, "taken")):
        fail("new created a worktree for a lane whose build dir already exists")
    _, err = attempt(lambda: lanes.clone(lanes.seed_path(root, "workspace"), taken))
    if err is None or not os.path.isfile(os.path.join(taken, "work.txt")) \
            or os.path.lexists(os.path.join(taken, "debug")):
        fail("clone wrote into an existing destination")
    _, err = attempt(lambda: new(repo, "dev-phone", ["tauri"], root, pnpm=False))
    if err is None or "Dev app" not in str(err):
        fail(f"new accepted a job whose build dir is the Dev app's ({err})")
    if os.path.lexists(lanes._lane_path(repo, "dev-phone")):
        fail("a refused dev-phone lane still created a worktree")
    for bad in (os.path.join(root, "hylla-gate"), os.path.join(lanes.seeds_dir(root), "workspace"),
                os.path.join(lanes.seeds_dir(root), "old-workspace-x")):
        _, err = attempt(lambda b=bad: lanes._minted_seed_child(root, b, "old-"))
        if err is None:
            fail(f"_minted_seed_child accepted {bad}")
    _, err = attempt(lambda: lanes._minted_seed_child(
        root, os.path.join(lanes.seeds_dir(root), "old-workspace-12"), "old-"))
    if err is not None:
        fail(f"control: _minted_seed_child refused its own name ({err})")


def identities_never_collide():
    """F1: live lanes never share a bundle identifier, and the identifier names the lane's SLOT,
    never its job, so the Dock keeps one tile per slot instead of one per job ever run. A job a
    test dir cannot carry is refused."""
    repo, root = make_case("ident")
    for bad in ("a.b", "a_b", "A-B", "A", "a.", "a-", "a_"):
        _, err = attempt(lambda b=bad: lanes.app_identity(b, root))
        if err is None:
            fail(f"app_identity accepted {bad!r}")
    seen = {}
    for job in ("a", "a-b", "ab", "a-b-c", "lane2"):
        ident, product = lanes.app_identity(job, root)
        if ident in seen:
            fail(f"live lanes {job!r} and {seen[ident]!r} share identifier {ident}")
        seen[ident] = job
        tail = ident.rsplit(".", 1)[-1]
        if not lanetest.SLOT_TAIL.fullmatch(tail) or not lanetest.TEST_ID.fullmatch(ident):
            fail(f"{job!r}'s identifier {ident} is not its slot's")
        if not product.startswith("Hylla Test "):
            fail(f"{job!r}'s product {product!r} lost the `Hylla Test ` prefix the window rules match")
    first = lanes.app_identity("a", root)
    lanetest.release("a", root, sims=False)
    if lanes.app_identity("next", root) != first:
        fail("a released lane's slot identity was not reused by the next lane")
    lanes.refresh(repo, ["workspace"], root)
    _, err = attempt(lambda: new(repo, "a_b", ["workspace"], root, pnpm=False))
    if err is None or os.path.lexists(lanes._lane_path(repo, "a_b")):
        fail("new created a lane whose name cannot carry an identifier one-to-one")


def seed_child_symlink_refused():
    """M15b: a symlink named like a seed child is never deleted through."""
    repo, root = make_case("seedlink")
    lanes.refresh(repo, ["workspace"], root)
    outside = tempfile.mkdtemp(dir=BOX, prefix="precious-")
    link = os.path.join(lanes.seeds_dir(root), "old-workspace-12")
    os.symlink(outside, link)
    _, err = attempt(lambda: lanes._minted_seed_child(root, link, "old-"))
    if err is None:
        fail("_minted_seed_child accepted a symlink")


def dead_refresh_leftovers_cleared():
    """A refresh clears what a KILLED refresh left, and nothing a live one still owns."""
    repo, root = make_case("dead")
    lanes.refresh(repo, ["workspace"], root)
    live = subprocess.Popen(["/bin/sleep", "120"])
    try:
        dead_pid = 999999
        dead = os.path.join(lanes.seeds_dir(root), f"build-workspace-{dead_pid}")
        held = os.path.join(lanes.seeds_dir(root), f"build-workspace-{live.pid}")
        for d in (dead, held):
            os.makedirs(d)
        lanes.refresh(repo, ["workspace"], root)
        if os.path.lexists(dead):
            fail("refresh left a dead refresh's build dir")
        if not os.path.isdir(held):
            fail("refresh deleted a build dir whose refresh is still running")
    finally:
        live.kill()
        live.wait()


def cargo_tag_bytes(path):
    try:
        with open(os.path.join(path, reap.CACHEDIR_TAG), encoding="utf-8") as fh:
            return fh.read()
    except FileNotFoundError:
        return None


def lane_dirs_carry_cargos_tag():
    """A seed and every lane cloned from it carry cargo's own CACHEDIR.TAG, so `cargo clean` on a
    landed lane frees it. The seed's dir existed before cargo ran, and cargo tags only a dir it
    creates: every clone was untagged, and landing kept them all."""
    repo, root = make_case("tagged")
    lanes.refresh(repo, ["workspace"], root)
    seed = lanes.seed_path(root, "workspace")
    if cargo_tag_bytes(seed) != reap.CARGO_TAG_BODY:
        fail(f"a refreshed seed carries no cargo tag: {cargo_tag_bytes(seed)!r}")
    # A seed minted before this fix: its clones must be tagged all the same.
    with contextlib.suppress(FileNotFoundError):
        os.unlink(os.path.join(seed, reap.CACHEDIR_TAG))
    lane, targets = new(repo, "tagged", ["workspace"], root, pnpm=False)
    target = targets["workspace"]
    if cargo_tag_bytes(target) != reap.CARGO_TAG_BODY:
        fail(f"a lane cloned from an untagged seed carries no cargo tag: {cargo_tag_bytes(target)!r}")
    status, detail = reap.cargo_clean(target, lane)
    left = [f for _, _, fs in os.walk(target) for f in fs if f.endswith(".rlib")]
    if status != "cleaned" or left:
        fail(f"cargo clean did not free a lane's build dir: {status} {detail} ({len(left)} rlibs)")


def sweep_keeps_seeds():
    repo, root = make_case("sweep")
    lanes.refresh(repo, ["workspace"], root)
    env = dict(os.environ, **{reap.IDLE_VAR: "0"})
    rep = reap.sweep(root=root, repo=repo, env=env, now=4e9,
                     lsof=lambda: "p1\nfcwd\nn/nowhere\n", registry=os.path.join(root, "nope.json"),
                     session_scratch=None)
    if any(p.endswith(lanes.SEEDS) for p, _, _ in rep["deleted"]) \
            or not os.path.isdir(lanes.seed_path(root, "workspace")):
        fail("sweep deleted the warm seeds")


def make_foreign_case(name):
    """(bage, home, root): a bare clone named `bage` holding a root workspace and nothing else, its
    `main` worktree, and `origin/main` one commit AHEAD of `main` (the package repository's local
    main lags its remote); `home` is the case's own repository standing in for Hylla."""
    home, root = make_case(name)
    bage = os.path.join(os.path.dirname(home), "bage")
    git("clone", "-q", "--bare", home, bage, cwd=os.path.dirname(home))
    ahead = os.path.join(os.path.dirname(home), "ahead")
    git("worktree", "add", "-q", "-b", "ahead", ahead, "main", cwd=bage)
    git("config", "user.email", "t@t", cwd=ahead)
    git("config", "user.name", "t", cwd=ahead)
    write(f"{ahead}/util/src/lib.rs", "pub fn v() -> u32 { 3 }\n")
    git("commit", "-q", "-am", "feat(x): three", cwd=ahead)
    git("update-ref", "refs/remotes/origin/main", "ahead", cwd=bage)
    git("worktree", "remove", "--force", ahead, cwd=bage)
    git("branch", "-D", "ahead", cwd=bage)
    git("worktree", "add", "-q", os.path.join(bage, "main"), "main", cwd=bage)
    return bage, home, root


def cli(argv):
    """(exit code or the error raised, stdout) of `lanes.main(argv)`."""
    import io
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        rc, err = attempt(lambda: lanes.main(argv))
    return (rc if err is None else err), out.getvalue()


def foreign_lane_builds_cold_on_its_own_base():
    """`lanes.py --repo <bage> new <job>`: the sets are what the repository HAS (a root workspace
    only), so nothing asks for a Tauri or mobile lock; no seed is read or written; the lane is a
    branch from origin/main and ONE empty build dir under the repository's own prefix, stamped with
    its owner before the sweep can see it, and cargo builds the lane's code there, cold."""
    bage, home, root = make_foreign_case("foreign")
    saved_min = os.environ.get(reap.MIN_FREE_VAR)
    os.environ[reap.MIN_FREE_VAR] = "0"
    # The home whose unaccounted lanes refuse a foreign mint is the case's, never this machine's.
    saved_repo, reap.REPO = reap.REPO, home
    try:
        _foreign_lane_case(bage, home, root)
    finally:
        reap.REPO = saved_repo
        if saved_min is None:
            os.environ.pop(reap.MIN_FREE_VAR, None)
        else:
            os.environ[reap.MIN_FREE_VAR] = saved_min


def _foreign_lane_case(bage, home, root):
    if lanes.available_sets(bage, "origin/main") != ["workspace"]:
        fail(f"a root-workspace repository reports sets {lanes.available_sets(bage, 'origin/main')}")
    git("checkout", "-q", "-b", "withtauri", cwd=home)
    write(f"{home}/app/src-tauri/Cargo.lock", "# stand-in\n")
    git("add", "-A", cwd=home)
    git("commit", "-q", "-m", "feat(x): tauri lock", cwd=home)
    git("checkout", "-q", "main", cwd=home)
    if lanes.available_sets(home, "withtauri") != ["tauri", "workspace"]:
        fail(f"control: a committed tauri lock is not a set: {lanes.available_sets(home, 'withtauri')}")

    pid = str(os.getpid())
    rc, out = cli(["--repo", bage, "new", "speed", "--no-pnpm", "--owner-pid", pid,
                   "--card", "test-card"])
    if rc != 0:
        return fail(f"lanes.py --repo <bage> new failed: {rc!r}\n{out}")
    lane = lanes._lane_path(bage, "speed")
    target = os.path.join(root, "bage-gate-lane-speed")
    want = git("rev-parse", "origin/main", cwd=bage).strip()
    if git("rev-parse", "HEAD", cwd=lane).strip() != want:
        fail("the lane was not cut from origin/main")
    if f"pid={pid}" not in (lane_lock(bage, lane) or ""):
        fail(f"the lane is not locked to its owner: {lane_lock(bage, lane)!r}")
    if cargo_tag_bytes(target) != reap.CARGO_TAG_BODY:
        fail(f"the lane's build dir carries no cargo tag: {cargo_tag_bytes(target)!r}")
    owner, why = reap.read_lane_owner(target)
    if why or owner != {"repo": os.path.realpath(bage), "job": "speed"}:
        fail(f"the lane's build dir is not stamped with its owner: {owner} {why}")
    # The marker and the declared lane cap are the case's own setup, never a mint's leftovers.
    left = sorted(n for n in os.listdir(root) if n not in (reap.MARKER, LANE_CAP_FILE))
    if left != ["bage-gate-lane-speed"]:
        fail(f"a foreign lane left more than its one build dir in the root (no seed, no mint): {left}")
    if "bage-gate-lane-speed" not in out or "cold" not in out or "-tauri" in out \
            or "HYLLA_DATA_DIR" in out:
        fail(f"the env lines do not name the one cold build dir alone: {out}")
    p = subprocess.run(["cargo", "build", "--locked", "--offline"], cwd=lane,
                       env=lanes.cargo_env(target), capture_output=True, text=True)
    if p.returncode:
        return fail(f"the foreign lane does not build: {p.stderr[-800:]}")
    got = subprocess.run([os.path.join(target, "debug", "app")], capture_output=True,
                         text=True).stdout.strip()
    if got != "3":
        fail(f"the foreign lane ran {got!r}, not origin/main's 3")
    rep = reap.sweep(root=root, repo=home, env=dict(os.environ, **{reap.IDLE_VAR: "0"}), now=4e9,
                     lsof=lambda: "p1\nfcwd\nn/nowhere\n", registry=os.path.join(root, "nope.json"),
                     session_scratch=None)
    if not os.path.isdir(target) or any(x == target for x, _, _ in rep["deleted"]):
        fail("a sweep at idle 0 deleted a live foreign lane's build dir")

    for argv, what in ((["seed", "refresh"], "a seed refresh"), (["seed", "status"], "seed status"),
                       (["new", "x", "--set", "tauri", "--no-pnpm", "--owner-pid", pid,
                         "--card", "test-card"], "--set"),
                       (["cli", "speed"], "cli"), (["release", "speed"], "release")):
        rc, _ = cli(["--repo", bage, *argv])
        if not isinstance(rc, lanes.LaneError):
            fail(f"{what} for another repository was not refused ({rc!r})")
    if os.path.lexists(lanes.seeds_dir(root)):
        fail("a command for another repository wrote the seeds dir")
    rc, _ = cli(["--repo", bage, "new", "speed", "--no-pnpm", "--owner-pid", pid,
                 "--card", "test-card"])
    if not isinstance(rc, lanes.LaneError):
        fail(f"a second lane of the same name was minted ({rc!r})")

    # A short disk sweeps with THIS repository's lanes, holding its lock: a sweep handed `bage`
    # reads every live Hylla lane's build dir as unowned.
    calls = []

    def sweep(**kw):
        calls.append(kw)
        return {"deleted": [], "kept": [], "notes": [], "failed": []}

    os.environ[reap.MIN_FREE_VAR] = "10"
    _, err = attempt(lambda: lanes.new_foreign(bage, "short", root, owner=os.getpid(), home=home,
                                               free=lambda p: 0, sweep=sweep, card="test-card"))
    if not isinstance(err, reap.DiskGuardError) or not calls \
            or calls[0].get("repo") != home or calls[0].get("hold_worktrees_lock") is not True:
        fail(f"a short disk did not sweep with the home repository under its lock: {err!r} {calls}")
    if os.path.lexists(lanes._lane_path(bage, "short")) \
            or os.path.lexists(os.path.join(root, "bage-gate-lane-short")):
        fail("a foreign lane refused for disk still left its worktree or build dir")


def new_inside_another_repository_names_it():
    """`new` with no --repo, run inside bage (its root or its `main`), would mint a lane of THIS
    repository cut from bage's base name: refused, naming bage and `--repo`, before any worktree,
    branch or build dir exists in either repository. From a checkout of this repository, or from
    a directory in no repository, nothing is refused."""
    bage, home, root = make_foreign_case("unnamed")
    pid = str(os.getpid())
    saved_repo, reap.REPO = reap.REPO, home
    saved_cwd = os.getcwd()
    saved_min = os.environ.get(reap.MIN_FREE_VAR)
    os.environ[reap.MIN_FREE_VAR] = "0"
    state = lambda: [git("worktree", "list", "--porcelain", cwd=r) + git("branch", "-a", cwd=r)
                     for r in (home, bage)]
    try:
        before = state()
        for where in (os.path.join(bage, "main"), bage):
            os.chdir(where)
            # --docs only keeps a wrong mint from building a seed; the refusal precedes it.
            rc, out = cli(["new", "readywait", "--base", "origin/main", "--docs",
                           "--owner-pid", pid, "--card", "test-card"])
            if not isinstance(rc, lanes.LaneError) or os.path.realpath(bage) not in str(rc) \
                    or "--repo" not in str(rc):
                fail(f"`new` with no --repo inside {where} was not refused naming bage: {rc!r}\n{out}")
        if state() != before:
            fail("a refused `new` still changed a repository's worktrees or branches")
        # The marker and the declared lane cap are the case's own setup, never a mint's leftovers.
        left = sorted(n for n in os.listdir(root) if n not in (reap.MARKER, LANE_CAP_FILE))
        if left or os.path.lexists(lanes._lane_path(home, "readywait")):
            fail(f"a refused `new` left a lane or build dir: {left}")
        for where in (home, root):
            os.chdir(where)
            _, err = attempt(lambda: lanes.refuse_unnamed_other_repo(os.getcwd()))
            if err is not None:
                fail(f"`new` with no --repo from {where} was refused: {err!r}")
    finally:
        os.chdir(saved_cwd)
        reap.REPO = saved_repo
        if saved_min is None:
            os.environ.pop(reap.MIN_FREE_VAR, None)
        else:
            os.environ[reap.MIN_FREE_VAR] = saved_min


HUB_ID = "com.apple.dt.Devices"
FRONT_ASN = "ASN:0x0-0xd33d33:"


class FakeXcode:
    """simctl, xcode-select, lsappinfo and open for sim_run. The viewer it "opens" is a real
    `sleep`, so `lanetest.record` can read its identity and `release` has a process to stop."""

    def __init__(self, dev, running=(), devices=(), device_namespace=None):
        self.dev, self.hub, self.calls, self.started = dev, list(running), [], []
        # Providers for one simulator service share identities, including deleted-device history.
        self.device_namespace = (device_namespace if device_namespace is not None else
                                 {"devices": {d["udid"]: dict(d) for d in devices}, "serial": 0})
        self.devices = self.device_namespace["devices"]
        # The recorded runtimes plus "rt", the runtime the slot and viewer cases boot.
        rt = {"identifier": "rt", "name": "rt", "isAvailable": True,
              "supportedDeviceTypes": [_devtype("iPhone 17")]}
        self.runtimes = {"runtimes": RECORDED_RUNTIMES["runtimes"] + [rt]}

    def __call__(self, argv):
        self.calls.append(list(argv))
        if argv == ["xcode-select", "-p"]:
            return (0, self.dev + "\n", "")
        if argv[:3] == ["xcrun", "simctl", "create"]:
            while True:
                self.device_namespace["serial"] += 1
                udid = f"UDID-SIM-{self.device_namespace['serial']}"
                if udid not in self.devices:
                    break
            self.devices[udid] = {"name": argv[3], "udid": udid, "state": "Shutdown"}
            return (0, udid + "\n", "")
        if argv[:3] == ["xcrun", "simctl", "boot"]:
            self.devices[argv[3]]["state"] = "Booted"
            return (0, "", "")
        if argv[:3] == ["xcrun", "simctl", "bootstatus"]:
            booted = self.devices.get(argv[3], {}).get("state") == "Booted"
            return (0, "", "") if booted else (1, "", "not booting")
        if argv[:3] == ["xcrun", "simctl", "shutdown"]:
            if argv[3] in self.devices:
                self.devices[argv[3]]["state"] = "Shutdown"
            return (0, "", "")
        if argv[:3] == ["xcrun", "simctl", "delete"]:
            return (0, "", "") if self.devices.pop(argv[3], None) else (1, "", "no such device")
        if argv[:4] == ["xcrun", "simctl", "list", "runtimes"]:
            return (0, json.dumps(self.runtimes), "")
        if argv[:4] == ["xcrun", "simctl", "list", "devices"]:
            return (0, json.dumps({"devices": {"rt": list(self.devices.values())}}), "")
        if argv[:3] == ["xcrun", "simctl", "install"]:
            return (0, "", "")
        if argv[:3] == ["xcrun", "simctl", "launch"]:
            return (0, "io.t.app: 4242\n", "")
        if argv[0] == "open":
            viewer = subprocess.Popen(["/bin/sleep", "300"])
            self.started.append(viewer)
            self.hub.append(viewer.pid)
            return (0, "", "")
        if argv == ["lsappinfo", "front"]:
            return (0, FRONT_ASN + "\n", "")
        if argv[:2] == ["lsappinfo", "find"]:
            pids = self.hub if argv[2] == f"bundleid={HUB_ID}" else []
            return (0, " ".join(f'ASN:0x0-0x{p:x}-"Device_Hub":' for p in pids) + "\n", "")
        if argv[:2] == ["lsappinfo", "info"]:
            # The record macOS 27.0.1 prints for `-only`: every unasked field NULL, keys unquoted.
            if argv[-1] == FRONT_ASN:
                return (0, f"[ NULL ]  {FRONT_ASN} (in front) \n"
                           '    bundleID="com.mitchellh.ghostty"\n    bundle path=[ NULL ] \n'
                           "    executable path=[ NULL ] \n    pid = 46702 !cgsConnection "
                           "!signalled type=[ NULL ]  flavor=[ NULL ]  Version=[ NULL ]  "
                           "Arch=!!none \n\n", "")
            pid = int(argv[-1].split("-0x")[1].rstrip(":"), 16)
            return (0, "[ NULL ]  [ NULL ]  \n    bundleID=[ NULL ] \n    bundle path=[ NULL ] \n"
                       f"    executable path=[ NULL ] \n    pid = {pid} !cgsConnection !signalled "
                       "type=[ NULL ]  flavor=[ NULL ]  Version=[ NULL ]  Arch=!!none \n\n", "")
        return (1, "", f"unexpected {argv}")

    def opens(self):
        return [c for c in self.calls if c[0] == "open"]

    def stop(self):
        for p in self.started:
            p.kill()
            p.wait()


def permissive_guards(root):
    """Guards no host reading fails, so a case's admission and launches stay its own subject. A
    child process reads the real sysctl and this file."""
    lanes.write_run_guards(root, PERMISSIVE_GUARDS)
    lanes.write_sim_boot_limit(root, 1000000.0)


def fake_xcode_root(name):
    """(Developer dir whose sibling Applications/ holds a Device Hub bundle, scratch root)."""
    import plistlib
    base = tempfile.mkdtemp(dir=BOX, prefix=name + "-")
    dev = os.path.join(base, "Xcode.app", "Contents", "Developer")
    hub = os.path.join(base, "Xcode.app", "Contents", "Applications", "DeviceHub.app", "Contents")
    os.makedirs(dev)
    os.makedirs(hub)
    with open(os.path.join(hub, "Info.plist"), "wb") as fh:
        plistlib.dump({"CFBundleIdentifier": HUB_ID}, fh)
    root = os.path.join(base, "scratch")
    os.makedirs(root)
    reap.init_root(root, repo="/nonexistent-repo")
    os.environ[reap.SCRATCH_VAR] = root
    permissive_guards(root)
    return dev, root


IDLE = lambda: (0.0, 0.0, 0.0)  # noqa: E731 - a host load these cases never wait on


def run_sim(job, root, fake, show, load=IDLE, wait_s=5.0, poll_s=0.05):
    return lanes.sim_run(job, "/x/App.app", "io.t.app", "iPhone 17", "rt", 300, root=root,
                         runner=fake, show=show, watch_s=0, focus_runner=fake,
                         sleep=lambda s: None, load=load, boot_wait_s=wait_s,
                         boot_poll_s=poll_s)


def creates(fake):
    return [c for c in fake.calls if c[:3] == ["xcrun", "simctl", "create"]]


def _devtype(name, family="iPhone"):
    slug = name.replace(" ", "-").replace("(", "").replace(")", "")
    return {"bundlePath": f"/Library/Developer/CoreSimulator/Profiles/DeviceTypes/{name}"
                          ".simdevicetype",
            "name": name, "productFamily": family,
            "identifier": f"com.apple.CoreSimulator.SimDeviceType.{slug}"}


# Shaped like `xcrun simctl list runtimes --json` from Xcode 27, trimmed to the fields read. Only the
# iOS 27.1 entry is real: it supports ONE device type, and neither the old default nor the newest Pro
# is it. The rest is edited to reach edge cases: iOS 27.0 lists an iPad first, so "the first type"
# and "the first iPhone" differ, and the unavailable 26.4 and iPad-only runtimes are made up.
RECORDED_RUNTIMES = {"runtimes": [
    {"identifier": "com.apple.CoreSimulator.SimRuntime.iOS-27-0", "name": "iOS 27.0",
     "version": "27.0", "isAvailable": True, "platform": "iOS",
     "supportedDeviceTypes": [_devtype("iPad Pro 13-inch (M5)", "iPad"),
                              _devtype("iPhone 18 Pro"), _devtype("iPhone 17")]},
    {"identifier": "com.apple.CoreSimulator.SimRuntime.iOS-27-1", "name": "iOS 27.1",
     "version": "27.1", "isAvailable": True, "platform": "iOS",
     "supportedDeviceTypes": [_devtype("iPhone Duo")]},
    {"identifier": "com.apple.CoreSimulator.SimRuntime.iOS-26-4", "name": "iOS 26.4",
     "version": "26.4", "isAvailable": False, "platform": "iOS",
     "availabilityError": "runtime bundle missing",
     "supportedDeviceTypes": [_devtype("iPhone 17")]},
    {"identifier": "com.apple.CoreSimulator.SimRuntime.iPadOS-x", "name": "iPadOS x",
     "version": "1.0", "isAvailable": True, "platform": "iOS",
     "supportedDeviceTypes": [_devtype("iPad Air", "iPad")]},
]}
IOS_27_0 = "com.apple.CoreSimulator.SimRuntime.iOS-27-0"
IOS_27_1 = "com.apple.CoreSimulator.SimRuntime.iOS-27-1"


def sim_device_type_comes_from_the_runtime():
    """`simctl create` refused 'Incompatible device' when a fixed default device type was not one
    the chosen runtime supports: an omitted type is the runtime's own first iPhone, a given one
    is checked against the runtime and refused naming what it supports."""
    pick = lanes.sim_device_type
    got = pick(RECORDED_RUNTIMES, IOS_27_1)
    if got != "com.apple.CoreSimulator.SimDeviceType.iPhone-Duo":
        fail(f"iOS 27.1's only device type was not chosen: {got!r}")
    got = pick(RECORDED_RUNTIMES, IOS_27_0)
    if got != "com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro":
        fail(f"iOS 27.0's first iPhone was not chosen: {got!r}")
    if pick(RECORDED_RUNTIMES, "iOS 27.0") != got:
        fail("the runtime's name did not resolve like its identifier")
    got = pick(RECORDED_RUNTIMES, "com.apple.CoreSimulator.SimRuntime.iPadOS-x")
    if got != "com.apple.CoreSimulator.SimDeviceType.iPad-Air":
        fail(f"a runtime with no iPhone did not fall to its first supported type: {got!r}")
    for given in ("iPhone 17", "com.apple.CoreSimulator.SimDeviceType.iPhone-17"):
        got = pick(RECORDED_RUNTIMES, IOS_27_0, given)
        if got != "com.apple.CoreSimulator.SimDeviceType.iPhone-17":
            fail(f"a supported given type {given!r} resolved to {got!r}")
    for runtime, given, why in (
            (IOS_27_1, "iPhone 17", "iPhone Duo"),
            (IOS_27_1, "iPhone 18 Pro", "iPhone Duo"),
            ("com.apple.CoreSimulator.SimRuntime.iOS-99-0", None, IOS_27_1),
            ("com.apple.CoreSimulator.SimRuntime.iOS-26-4", None, "runtime bundle missing")):
        try:
            got = pick(RECORDED_RUNTIMES, runtime, given)
            fail(f"{runtime} with {given!r} was accepted as {got!r}")
        except lanes.LaneError as e:
            if why not in str(e):
                fail(f"the refusal of {runtime} with {given!r} does not name {why!r}: {e}")
    try:
        pick({"runtimes": []}, IOS_27_1)
        fail("no installed runtime at all was accepted")
    except lanes.LaneError:
        pass


def _rt(ident, version, available=True, platform="iOS", types=("iPhone 17",)):
    return {"identifier": ident, "name": ident, "version": version, "isAvailable": available,
            "platform": platform, "supportedDeviceTypes": [_devtype(t) for t in types]}


def sim_runtime_omitted_is_the_newest_available_ios():
    """A fixed default runtime (iOS 26.4) was not installed: omitted, the runtime is the newest
    AVAILABLE iOS one simctl lists, by version and never by list order; given, it resolves by
    name or identifier to the identifier."""
    got = lanes.sim_runtime(RECORDED_RUNTIMES)
    if got != IOS_27_1:
        fail(f"the newest available iOS runtime was not chosen: {got!r}")
    if lanes.sim_runtime(RECORDED_RUNTIMES, "iOS 27.0") != IOS_27_0:
        fail("a runtime given by name did not resolve to its identifier")
    listing = {"runtimes": [
        _rt("ios-27-10", "27.10"), _rt("ios-27-9", "27.9"),
        _rt("ios-28-0-gone", "28.0", available=False),
        _rt("watch-30", "30.0", platform="watchOS"), _rt("vision-40", "40.0", platform="xrOS")]}
    got = lanes.sim_runtime(listing)
    if got != "ios-27-10":
        fail(f"27.10 is newer than 27.9 and the only newer ones are unavailable or not iOS: {got!r}")
    for listing, why in (({"runtimes": []}, "no available iOS runtime"),
                         ({"runtimes": [_rt("w", "30.0", platform="watchOS"),
                                        _rt("old", "26.4", available=False)]},
                          "no available iOS runtime")):
        try:
            got = lanes.sim_runtime(listing)
            fail(f"a listing with no available iOS runtime picked {got!r}")
        except lanes.LaneError as e:
            if why not in str(e):
                fail(f"the refusal does not say {why!r}: {e}")
    rt, dt = lanes.sim_pick(RECORDED_RUNTIMES)
    if (rt, dt) != (IOS_27_1, "com.apple.CoreSimulator.SimDeviceType.iPhone-Duo"):
        fail(f"omitting both did not pick the newest runtime and its own iPhone: {(rt, dt)}")
    rt, dt = lanes.sim_pick(RECORDED_RUNTIMES, "iOS 27.0", "iPhone 17")
    if (rt, dt) != (IOS_27_0, "com.apple.CoreSimulator.SimDeviceType.iPhone-17"):
        fail(f"a given runtime and type did not resolve to identifiers: {(rt, dt)}")


def sim_pick_verb_prints_the_pair_or_refuses():
    """`lanes.py sim-pick` is what self-pair.sh and sim-run.sh call, so they choose exactly as
    `sim` does: it prints `<runtime> <device type>` and exits 0, or refuses naming why."""
    saved = lanes.sim_runtimes
    lanes.sim_runtimes = lambda runner=None: RECORDED_RUNTIMES
    try:
        rc, out = cli(["sim-pick"])
        if rc != 0 or out != f"{IOS_27_1} com.apple.CoreSimulator.SimDeviceType.iPhone-Duo\n":
            fail(f"bare sim-pick: rc {rc!r}, printed {out!r}")
        rc, out = cli(["sim-pick", "--runtime", "iOS 27.0"])
        if rc != 0 or out != f"{IOS_27_0} com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro\n":
            fail(f"sim-pick --runtime: rc {rc!r}, printed {out!r}")
        rc, out = cli(["sim-pick", "--runtime", IOS_27_1, "--device-type", "iPhone 17"])
        if not isinstance(rc, lanes.LaneError) or "iPhone Duo" not in str(rc) or out:
            fail(f"an unsupported type was not refused naming the supported ones: {rc!r} {out!r}")
    finally:
        lanes.sim_runtimes = saved


class _Reached(Exception):
    """A stub of a step that starts something real was reached."""


def _stub_sim_starts():
    """Replace every step of sim_run that starts something real (the focus watch, the boot slot,
    the keeper) with a recorder that raises, so no case here can ever spawn a process. Returns
    (the list each reached step's name is appended to, a function that restores them)."""
    reached = []
    saved = (lanes.focus.Watch, lanes.sim_boot_slot, lanes.lanetest.spawn_keeper)

    class Watch:
        def __init__(self, *a, **k):
            reached.append("watch")

        def start(self):
            return self

        def stop(self):
            return None

    @contextlib.contextmanager
    def slot(*a, **k):
        reached.append("slot")
        yield

    def keeper(*a, **k):
        reached.append("keeper")
        raise _Reached("keeper")

    lanes.focus.Watch, lanes.sim_boot_slot, lanes.lanetest.spawn_keeper = Watch, slot, keeper

    def restore():
        lanes.focus.Watch, lanes.sim_boot_slot, lanes.lanetest.spawn_keeper = saved
    return reached, restore


def sim_refuses_an_unsupported_device_type_before_creating():
    """A device type or runtime that cannot be created refuses before the focus watch, the boot
    slot or a keeper is reached, naming what would work. Positive control: a supported pair DOES
    reach all three, so a stub that is never called cannot pass this."""
    dev, root = fake_xcode_root("simtype")
    fake = FakeXcode(dev)
    reached, restore = _stub_sim_starts()
    try:
        for device_type, runtime, why in (("iPhone 18 Pro", IOS_27_1, "iPhone Duo"),
                                          (None, "com.apple.CoreSimulator.SimRuntime.iOS-26-4",
                                           "runtime bundle missing")):
            try:
                lanes.sim_run("typed", "/x/App.app", "io.t.app", device_type, runtime, 300,
                              root=root, runner=fake, watch_s=0, focus_runner=fake,
                              sleep=lambda s: None, load=IDLE)
                fail(f"{device_type!r} on {runtime} reached simctl")
            except lanes.LaneError as e:
                if why not in str(e):
                    fail(f"the refusal does not name {why!r}: {e}")
            except _Reached:
                fail(f"{device_type!r} on {runtime} reached a keeper before refusing")
            if reached:
                fail(f"{device_type!r} on {runtime} refused only after starting {reached}")
            del reached[:]
        try:
            lanes.sim_run("typed", "/x/App.app", "io.t.app", None, None, 300, root=root,
                          runner=fake, watch_s=0, focus_runner=fake, sleep=lambda s: None,
                          load=IDLE)
            fail("control: the stubbed keeper was not reached")
        except _Reached:
            pass
        if reached != ["watch", "slot", "keeper"]:
            fail(f"control: a supported pair reached {reached}, not watch, slot, keeper")
    finally:
        restore()
    if creates(fake):
        fail(f"a refused device type still created a simulator: {creates(fake)}")


def sim_omitted_runtime_and_type_create_the_newest_pair():
    """With neither --runtime nor --device-type, `sim` creates on the newest available iOS
    runtime with that runtime's own iPhone. The keeper is stubbed to this process's pid, so no
    process is spawned."""
    dev, root = fake_xcode_root("simpick")
    fake = FakeXcode(dev)
    reached, restore = _stub_sim_starts()
    lanetest.ensure("picked", root)
    lanetest.record("picked", os.getpid(), "keeper", root)
    lanes.lanetest.spawn_keeper = lambda *a, **k: os.getpid()
    try:
        lanes.sim_run("picked", "/x/App.app", "io.t.app", None, None, 300, root=root,
                      runner=fake, watch_s=0, focus_runner=fake, sleep=lambda s: None,
                      load=IDLE)
    finally:
        restore()
    made = creates(fake)
    want = ["com.apple.CoreSimulator.SimDeviceType.iPhone-Duo", IOS_27_1]
    if len(made) != 1 or made[0][4:] != want:
        fail(f"omitted runtime and type created {made}, not one {want}")


def sim_failed_mint_releases_only_its_keeper_and_device():
    import devices
    from unittest.mock import patch

    lanetest.LIBRARY = os.path.join(BOX, "Library")

    class FailedXcode(FakeXcode):
        def __init__(self, dev, stage):
            super().__init__(dev)
            self.stage = stage

        def __call__(self, argv):
            if argv[:3] == ["xcrun", "simctl", self.stage]:
                self.calls.append(list(argv))
                return (1, "", f"injected {self.stage} failure")
            return super().__call__(argv)

    for stage in ("create", "boot", "bootstatus", "install", "launch", None):
        dev, root = fake_xcode_root("simfailure")
        fake = FailedXcode(dev, stage)
        job = "failedmint"
        existing_keeper = lanetest.spawn_keeper(job, 300, root)
        fake.devices["EXISTING"] = {
            "name": devices.sim_name(job, existing_keeper),
            "udid": "EXISTING", "state": "Shutdown",
        }
        keepers = []
        spawn = lanes.lanetest.spawn_keeper

        def keeper(*args, **kwargs):
            pid = spawn(*args, **kwargs)
            keepers.append(pid)
            return pid

        try:
            with patch.object(lanes.lanetest, "spawn_keeper", keeper):
                try:
                    run_sim(job, root, fake, show=False)
                    if stage is not None:
                        fail(f"{stage}: simulator failure returned success")
                except (lanes.LaneError, devices.DeviceError) as err:
                    if stage is None or f"injected {stage} failure" not in str(err):
                        fail(f"{stage}: lost original failure: {err}")
            if len(keepers) != 1:
                fail(f"{stage}: expected one keeper, got {keepers}")
            elif lanes.lanetest._alive(keepers[0]) != (stage is None):
                fail(f"{stage}: keeper lifetime does not match mint success")
            if not lanetest._alive(existing_keeper) or "EXISTING" not in fake.devices:
                fail(f"{stage}: failure cleanup touched an earlier keeper or device")
            made = {key: value for key, value in fake.devices.items() if key != "EXISTING"}
            if bool(made) != (stage is None):
                fail(f"{stage}: device lifetime does not match mint success: {made}")
        finally:
            lanes.lanetest.release(job, root, sim_runner=fake, lsof=lambda: "p1\nfcwd\nn/nowhere\n")


def sim_failed_mint_reports_cleanup_failure_and_still_stops_keeper():
    from unittest.mock import patch

    lanetest.LIBRARY = os.path.join(BOX, "Library")
    dev, root = fake_xcode_root("simcleanup")

    class FailedDelete(FakeXcode):
        def __call__(self, argv):
            if argv[:3] in (["xcrun", "simctl", "install"],
                            ["xcrun", "simctl", "delete"]):
                self.calls.append(list(argv))
                return (1, "", f"injected {argv[2]} failure")
            return super().__call__(argv)

    fake = FailedDelete(dev)
    job = "cleanupfailed"
    keepers = []
    spawn = lanetest.spawn_keeper

    def keeper(*args, **kwargs):
        pid = spawn(*args, **kwargs)
        keepers.append(pid)
        return pid

    try:
        with patch.object(lanetest, "spawn_keeper", keeper):
            try:
                run_sim(job, root, fake, show=False)
                fail("install and delete failures returned success")
            except lanes.LaneError as err:
                for text in ("injected install failure", "injected delete failure",
                             "failed mint cleanup"):
                    if text not in str(err):
                        fail(f"cleanup failure lost {text!r}: {err}")
        if len(keepers) != 1 or lanetest._alive(keepers[0]):
            fail(f"delete failure left its keeper running: {keepers}")
        if len(fake.devices) != 1:
            fail("control: the failing delete did not leave its device")
    finally:
        cleanup = FakeXcode(dev, devices=list(fake.devices.values()))
        lanetest.release(job, root, sim_runner=cleanup, lsof=lambda: "p1\nfcwd\nn/nowhere\n")


def sim_boot_waits_for_the_one_machine_slot():
    """Two lane simulators booting at once took the load to ~700: a boot waits, bounded and
    reported, while another job holds the machine's one boot slot, and refuses when the wait runs
    out, having created nothing."""
    import lanetest
    lanetest.LIBRARY = os.path.join(BOX, "Library")
    unheld = lambda: "p1\nfcwd\nn/nowhere\n"  # noqa: E731
    dev, root = fake_xcode_root("simslot")
    fake = FakeXcode(dev)
    lock = os.path.join(root, lanes.SIM_BOOT_LOCK)
    holder = subprocess.Popen(
        [sys.executable, "-c", "import fcntl,sys,time\nf=open(sys.argv[1],'a')\n"
         "fcntl.flock(f,fcntl.LOCK_EX)\nf.write('pid 1 job other\\n');f.flush()\nprint('held',"
         "flush=True)\ntime.sleep(300)\n", lock], stdout=subprocess.PIPE, text=True)
    try:
        if holder.stdout.readline().strip() != "held":
            fail("control: the holder never took the boot slot")
            return
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            try:
                run_sim("slotted", root, fake, show=False, wait_s=0.5)
                fail("a boot went ahead while another job held the machine's one boot slot")
            except lanes.LaneError as e:
                if "boot slot" not in str(e) or "0.5" not in str(e):
                    fail(f"the refusal does not name the slot and the bounded wait: {e}")
        if creates(fake):
            fail(f"a refused boot still created a simulator: {creates(fake)}")
        if "waiting" not in out.getvalue():
            fail(f"the wait was not reported: {out.getvalue()!r}")
    finally:
        holder.kill()
        holder.wait()
    try:
        run_sim("slotted", root, fake, show=False, wait_s=5)
    except lanes.LaneError as e:
        fail(f"the boot did not go ahead once the slot was free: {e}")
    if len(creates(fake)) != 1:
        fail(f"the freed boot created {len(creates(fake))} simulators, not one")
    with contextlib.suppress(Exception):
        lanetest.release("slotted", root, sim_runner=fake, lsof=unheld)


def sim_boot_waits_for_the_load_limit():
    """A boot starts only under the declared 1-minute load limit: it waits while the load is over
    it and boots once it drops, and refuses after a bounded wait while it stays over."""
    import lanetest
    lanetest.LIBRARY = os.path.join(BOX, "Library")
    unheld = lambda: "p1\nfcwd\nn/nowhere\n"  # noqa: E731
    dev, root = fake_xcode_root("simload")
    lanes.write_sim_boot_limit(root, 108.0)
    limit = lanetest.read_sim_boot_limit(root)
    if limit != 108.0:
        fail(f"the boot limit {limit} is not the declared 108")
    fake = FakeXcode(dev)
    high = lambda: (limit + 1.0, 0.0, 0.0)  # noqa: E731
    out = io.StringIO()
    with contextlib.redirect_stdout(out):
        try:
            run_sim("loaded", root, fake, show=False, load=high, wait_s=0.3)
            fail("a boot went ahead over the load limit")
        except lanes.LaneError as e:
            if str(limit) not in str(e) and f"{limit:g}" not in str(e):
                fail(f"the load refusal does not name the limit {limit}: {e}")
    if creates(fake):
        fail(f"a boot refused for load still created a simulator: {creates(fake)}")
    if "load" not in out.getvalue():
        fail(f"the load wait was not reported: {out.getvalue()!r}")
    # The rule is UNDER the limit: a load exactly at it still waits, and the bounded wait refuses.
    at = lambda: (float(limit), 0.0, 0.0)  # noqa: E731
    with contextlib.redirect_stdout(io.StringIO()):
        try:
            run_sim("loaded", root, fake, show=False, load=at, wait_s=0.3)
            fail("a boot went ahead with the load exactly at the limit")
        except lanes.LaneError as e:
            if f"load1 {limit:.1f}, boot limit {limit:g}" not in str(e):
                fail(f"the at-limit refusal is not the load refusal: {e}")
    if creates(fake):
        fail(f"a boot refused at the load limit still created a simulator: {creates(fake)}")
    readings = iter([limit + 5.0, limit + 1.0, limit - 1.0])
    falling = lambda: (next(readings, limit - 1.0), 0.0, 0.0)  # noqa: E731
    try:
        run_sim("loaded", root, fake, show=False, load=falling, wait_s=5)
    except lanes.LaneError as e:
        fail(f"the boot did not go ahead once the load dropped: {e}")
    if next(readings, None) is not None:
        fail("the boot went ahead before the load dropped under the limit")
    with contextlib.suppress(Exception):
        lanetest.release("loaded", root, sim_runner=fake, lsof=unheld)


def sim_second_boot_for_a_job_is_refused_and_release_deletes_it():
    """One booted simulator per job: a second `sim` for the same job is refused while the first is
    booted, and `release` deletes it, after which the job may boot again."""
    import lanetest
    lanetest.LIBRARY = os.path.join(BOX, "Library")
    unheld = lambda: "p1\nfcwd\nn/nowhere\n"  # noqa: E731
    dev, root = fake_xcode_root("simonce")
    fake = FakeXcode(dev)
    udid = run_sim("once", root, fake, show=False)[0]
    try:
        run_sim("once", root, fake, show=False)
        fail("a second simulator booted for a job that has one booted")
    except lanes.LaneError as e:
        if "release" not in str(e) or udid not in str(e):
            fail(f"the refusal does not name the booted device and `release`: {e}")
    if len(creates(fake)) != 1:
        fail(f"the refused second boot created a simulator: {creates(fake)}")
    other = run_sim("other", root, fake, show=False)[0]
    if other == udid:
        fail("control: another job's simulator reused the first job's udid")
    rep = lanetest.release("once", root, sim_runner=fake, lsof=unheld)
    if udid in fake.devices or not any(udid in s for s in rep["sims"]):
        fail(f"release did not delete the job's simulator: {rep} {fake.devices}")
    if other not in fake.devices:
        fail("release of one job deleted another job's simulator")
    try:
        run_sim("once", root, fake, show=False)
    except lanes.LaneError as e:
        fail(f"a job could not boot again after release: {e}")
    for job in ("once", "other"):
        with contextlib.suppress(Exception):
            lanetest.release(job, root, sim_runner=fake, lsof=unheld)


def pid_alive(pid):
    state = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)], capture_output=True, text=True)
    return bool(state.stdout.strip()) and not state.stdout.strip().startswith("Z")


def sim_viewer_is_opt_in_reused_and_closed():
    """Device Hub pile-up: a viewer only on --show, never `-n`, one per host however many runs, and
    `release` closes the one this lane opened and never one it found running."""
    import lanetest
    lanetest.LIBRARY = os.path.join(BOX, "Library")
    sims = lambda argv: (0, json.dumps({"devices": {}}), "")  # noqa: E731
    # Nothing under BOX is held open; a real host-wide lsof takes minutes under load.
    unheld = lambda: "p1\nfcwd\nn/nowhere\n"  # noqa: E731
    dev, root = fake_xcode_root("simshow")
    # Three simulators coexist while this fixture checks that they share one viewer.
    lanes.show_queue(root, {"slots": 3}, out=lambda _: None)
    fake = FakeXcode(dev)

    def launch(job, runner, show):
        try:
            return run_sim(job, root, runner, show=show)
        except lanes.LaneError as error:
            raise lanes.LaneError(f"viewer fixture launch {job}: {error}") from error

    try:
        _, _, _, verdict, viewer = launch("headless", fake, show=False)
        if viewer is not None or fake.opens() or any(c == ["lsappinfo", "find", f"bundleid={HUB_ID}"]
                                                     for c in fake.calls):
            fail(f"a sim run without --show touched a viewer: {viewer} {fake.calls}")
        if lanes.focus.failed(verdict):
            fail(f"control: the fake front failed the watch: {verdict}")

        _, _, _, _, first = launch("shown", fake, show=True)
        # Another job: one job boots one simulator at a time
        # (`sim_second_boot_for_a_job_is_refused_and_release_deletes_it`).
        _, _, _, _, second = launch("shown-again", fake, show=True)
        opens = fake.opens()
        if len(opens) != 1:
            fail(f"two --show runs opened {len(opens)} viewers (the pile-up): {opens}")
        elif opens[0] != ["open", "-g", "-a", os.path.join(os.path.dirname(dev), "Applications",
                                                           "DeviceHub.app")]:
            fail(f"the viewer was not opened with `open -g` and without `-n`: {opens[0]}")
        if not first or first[1] is not True or not second or second[1] is not False \
                or second[0] != first[0]:
            fail(f"the second run did not reuse the first run's viewer: {first} {second}")
        roles = [r["role"] for r in lanetest.records(lanetest.testdir("shown", root))]
        if roles.count("viewer") != 1:
            fail(f"the viewer this lane opened is recorded {roles.count('viewer')} times: {roles}")
        rep = lanetest.release("shown", root, sim_runner=sims, lsof=unheld)
        if not first or pid_alive(first[0]):
            fail(f"release left open the viewer this lane opened: {rep}")

        theirs = subprocess.Popen(["/bin/sleep", "300"])
        found = FakeXcode(dev, running=[theirs.pid], device_namespace=fake.device_namespace)
        try:
            prior_udids = set(fake.devices)
            code, probe_udid, error = found(["xcrun", "simctl", "create",
                                            "identity-control", "iPhone 17", "rt"])
            if code or probe_udid.strip() in prior_udids:
                fail("viewer fixture's second device provider reused an existing UDID: "
                     f"{probe_udid.strip()!r} {error}")
                return
            found(["xcrun", "simctl", "delete", probe_udid.strip()])
            _, _, _, _, got = launch("reuser", found, show=True)
            if found.opens() or got != (theirs.pid, False):
                fail(f"a running viewer was not reused as-is: {got} {found.opens()}")
            lanetest.release("reuser", root, sim_runner=sims, lsof=unheld)
            if not pid_alive(theirs.pid):
                fail("release closed a viewer this lane found running, not one it opened")
        finally:
            found.stop()
            theirs.kill()
            theirs.wait()
    finally:
        fake.stop()
        for job in ("headless", "shown", "shown-again", "reuser"):
            with contextlib.suppress(Exception):
                lanetest.release(job, root, sim_runner=sims, lsof=unheld)


class FakeWatch:
    """focus.Watch's surface for launch_app: records the order of start, park and stop."""

    def __init__(self, log):
        self.log, self.pids = log, set()

    def start(self):
        self.log.append("watch")
        return self

    def stop(self):
        self.log.append("stop")
        return {"took": [], "front_at_start": [], "notes": [], "errors": [], "seen": []}


def app_launch_parks_its_window():
    """A tiling window manager hands the front to a sibling lane window when a lane app quits.
    Every launch parks its window while the watch runs, after starting the lane's watcher, so a
    window that appears after a park gave up is still parked; a window that cannot be parked fails
    the launch with the app still recorded, so `release` stops it and its watcher. The park is
    given the app's own bundle id."""
    import lanetest
    lanetest.LIBRARY = os.path.join(BOX, "Library")
    unheld = lambda: "p1\nfcwd\nn/nowhere\n"  # noqa: E731
    sims = lambda argv: (0, json.dumps({"devices": {}}), "")  # noqa: E731
    _, root = fake_xcode_root("parks")
    conf = {"identifier": "app.hylla.test.parked"}
    for job, refuse in (("parked", False), ("unparked", True)):
        app = subprocess.Popen(["/bin/sleep", "300"])
        log = []

        def park(pid, bundle_id, app=app, log=log, refuse=refuse):
            log.append(("park", pid, bundle_id))
            if refuse:
                raise lanes.focus.FocusError("the window hook found no window")
            return "parked 1 window(s)"

        def keep(kjob, kroot, log=log):
            log.append(("keep", kjob, kroot))
            return 4242

        def tie(tjob, pid, owner, troot, log=log):
            log.append(("tie", tjob, pid, owner, troot))
            return 4343
        try:
            got, err = attempt(lambda: lanes.launch_app(
                job, "/x/App.app", conf, "/x/data", root=root, watch_s=0,
                launch=lambda bundle, env, logf, args=(), app=app: app.pid, park=park,
                sleep=lambda s: None, watch=lambda ids, log=log: FakeWatch(log), keep=keep,
                owner=os.getpid(), tie=tie))
            want = ["watch", ("tie", job, app.pid, os.getpid(), root), ("keep", job, root),
                    ("park", app.pid, conf["identifier"]), "stop"]
            if not refuse and (err or not got[2].startswith("parked 1 window(s)")
                               or "watcher pid 4242" not in got[2] or log != want):
                fail(f"launch did not start the watcher, then park its window: {got} {err} {log}")
            if refuse and log[:4] != want[:4]:
                fail(f"a launch whose window could not be parked had no watcher first: {log}")
            if refuse and not isinstance(err, lanes.focus.FocusError):
                fail(f"a window that could not be parked did not fail the launch: {got} {err}")
            if refuse and log[-1] != "stop":
                fail(f"a failed park left the watch running: {log}")
            pids = [r.get("pid") for r in lanetest.records(lanetest.testdir(job, root))]
            if app.pid not in pids:
                fail(f"{job}: the app was not recorded before parking, so release cannot stop it")
            lanetest.release(job, root, sim_runner=sims, lsof=unheld)
            if pid_alive(app.pid):
                fail(f"{job}: release left the launched app running")
        finally:
            app.kill()
            app.wait()


def screen_hook(spaces, parking="D"):
    """{PARK_TEST_WINDOW_HOOK: a stand-in hook}: its query form answers `focused <s>` for each of
    `spaces` in turn, then the last, and `parking <parking>`. The window manager sits behind the
    hook, outside this repository, so the hook is the true boundary."""
    folder = tempfile.mkdtemp(dir=BOX, prefix="screen-hook-")
    write(os.path.join(folder, "spaces.json"), json.dumps(list(spaces)))
    hook = os.path.join(folder, "park-test-window")
    write(hook, f"#!{sys.executable} -B\nimport json, os, sys\n"
                "if sys.argv[1:] != ['workspace']:\n    sys.exit(75)\n"
                "path = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'spaces.json')\n"
                "spaces = json.load(open(path))\n"
                "now = spaces.pop(0) if len(spaces) > 1 else spaces[0]\n"
                "json.dump(spaces, open(path, 'w'))\n"
                f"print('focused ' + now)\nprint('parking {parking}')\n")
    os.chmod(hook, 0o755)
    return {lanes.focus.PARK_HOOK_VAR: hook}


def watches_fail_when_the_screen_moves():
    """A window manager moved the developer's screen to the parking workspace while the front app
    stayed his, and every watch read only the front app. `focus-check` and the launch's own watch
    fail when the focused workspace moves to the parking workspace the hook names, and pass while
    it stays or moves between the developer's own workspaces."""
    import io
    import lanetest
    lanetest.LIBRARY = os.path.join(BOX, "Library")
    unheld = lambda: "p1\nfcwd\nn/nowhere\n"  # noqa: E731
    sims = lambda argv: (0, json.dumps({"devices": {}}), "")  # noqa: E731
    dev, root = fake_xcode_root("screen")
    lanetest.ensure("screen", root)
    try:
        for spaces, want in ((["S", "D"], 1), (["S"], 0), (["S", "T"], 0)):
            out, saved = io.StringIO(), sys.stdout
            sys.stdout = out
            try:
                code, err = attempt(lambda: lanes.focus_check(
                    "screen", 0, root=root, sleep=lambda s: None,
                    runner=FakeXcode(dev), environ=screen_hook(spaces)))
            finally:
                sys.stdout = saved
            said = out.getvalue()
            if err or code != want or (want and "SCREEN MOVED TO THE PARKING" not in said) \
                    or (spaces == ["S", "T"] and "not to the parking workspace D" not in said):
                fail(f"focus-check over workspaces {spaces} exited {code}, want {want}: "
                     f"{err!r} {said!r}")
        conf = {"identifier": "app.hylla.test.screen"}
        for spaces, moved in ((["S", "D"], True), (["S"], False), (["S", "T"], False)):
            app = subprocess.Popen(["/bin/sleep", "300"])
            try:
                got, err = attempt(lambda: lanes.launch_app(
                    "screen", "/x/App.app", conf, "/x/data", root=root, watch_s=0,
                    launch=lambda bundle, env, logf, args=(), app=app: app.pid,
                    park=lambda pid, bundle_id: "parked", sleep=lambda s: None,
                    keep=lambda job, r: None, owner=os.getpid(), tie=lambda *a: None,
                    watch=lambda ids, spaces=spaces: lanes.focus.Watch(
                        ids, runner=FakeXcode(dev), environ=screen_hook(spaces))))
                verdict = got[1] if got else None
                if err or lanes.focus.failed(verdict) != moved \
                        or bool(verdict["moved"]) != moved:
                    fail(f"the launch's watch over workspaces {spaces} gave failed="
                         f"{verdict and lanes.focus.failed(verdict)}, want {moved}: "
                         f"{err!r} {verdict}")
            finally:
                lanetest.release("screen", root, sim_runner=sims, lsof=unheld)
                app.kill()
                app.wait()
                lanetest.ensure("screen", root)
    finally:
        lanetest.release("screen", root, sim_runner=sims, lsof=unheld)


def app_launch_names_its_owner():
    """A lane app left for `release` outlived the agent that launched it (DL-663). A launch with
    no owner process is refused before anything starts; the owner watch goes to the real spawn,
    recorded under the lane as `owner`, so `release` stops it too."""
    import lanetest
    lanetest.LIBRARY = os.path.join(BOX, "Library")
    _, root = fake_xcode_root("owned")
    conf = {"identifier": "app.hylla.test.owned"}
    launched = []
    got, err = attempt(lambda: lanes.launch_app(
        "owned", "/x/App.app", conf, "/x/data", root=root, watch_s=0,
        launch=lambda *a, **kw: launched.append(a) or 1, sleep=lambda s: None,
        watch=lambda ids: FakeWatch([]), keep=lambda *a: None, owner=None))
    if not isinstance(err, lanes.LaneError) or launched:
        fail(f"a launch with no owner was not refused before it ran: {got} {err!r} {launched}")
    spawned = []
    got, err = attempt(lambda: lanes.focus.spawn_owner_watch(
        "owned", 4321, 99, root, spawn=lambda *a: spawned.append(a) or 7,
        armed=lambda job, pid, r: None))
    if got != 7 or not spawned or spawned[0][2] != "owner" \
            or spawned[0][1][-9:] != ["quit-with-owner", "--app", "4321", "--owner", "99",
                                      "--job", "owned", "--root", root]:
        fail(f"the owner watch is not spawned as the lane's `owner` record: {got} {err} {spawned}")


def app_relaunch_retires_the_earlier_owner_watch():
    """Owner A launched the job, its app was quit from the Dock, and owner B relaunched it without
    `release`. A's watch, still on A, would release B's launch when A ended; B's launch stops it
    before B's own watch is recorded, and B's app keeps running."""
    import lanetest
    lanetest.LIBRARY = os.path.join(BOX, "Library")
    unheld = lambda: "p1\nfcwd\nn/nowhere\n"  # noqa: E731
    sims = lambda argv: (0, json.dumps({"devices": {}}), "")  # noqa: E731
    _, root = fake_xcode_root("relaunch")
    conf = {"identifier": "app.hylla.test.relaunch"}
    a_watch = subprocess.Popen(["/bin/sleep", "300"])
    b_app = subprocess.Popen(["/bin/sleep", "300"])
    order = []
    try:
        lanetest.record("relaunch", a_watch.pid, "owner", root)

        def tie(job, pid, owner, troot):
            order.append(("tie", a_watch.poll() is not None))
            return 4343
        got, err = attempt(lambda: lanes.launch_app(
            "relaunch", "/x/App.app", conf, "/x/data", root=root, watch_s=0,
            launch=lambda bundle, env, logf, args=(): b_app.pid, park=lambda *a: "parked",
            sleep=lambda s: None, watch=lambda ids: FakeWatch([]), keep=lambda *a: None,
            owner=os.getpid(), tie=tie))
        try:
            a_watch.wait(timeout=20)
        except subprocess.TimeoutExpired:
            pass
        if err or order != [("tie", True)] or b_app.poll() is not None:
            fail(f"a relaunch did not retire the earlier owner watch before its own, or ended its "
                 f"own app: {got} {err!r} {order} b_alive={b_app.poll() is None}")
    finally:
        for p in (a_watch, b_app):
            p.kill()
            p.wait()
        lanetest.release("relaunch", root, sim_runner=sims, lsof=unheld)


def app_launch_fails_when_the_owner_watch_does():
    """A watch that died or never armed left the app running with nothing to quit it, and the
    launch said it succeeded. The launch now fails loudly, and the app it started is quit."""
    import lanetest
    lanetest.LIBRARY = os.path.join(BOX, "Library")
    unheld = lambda: "p1\nfcwd\nn/nowhere\n"  # noqa: E731
    sims = lambda argv: (0, json.dumps({"devices": {}}), "")  # noqa: E731
    _, root = fake_xcode_root("unarmed")
    conf = {"identifier": "app.hylla.test.unarmed"}
    app = subprocess.Popen(["/bin/sleep", "300"])

    def tie(*a):
        raise lanes.focus.FocusError("the owner watch exited before it armed")
    try:
        got, err = attempt(lambda: lanes.launch_app(
            "unarmed", "/x/App.app", conf, "/x/data", root=root, watch_s=0,
            launch=lambda bundle, env, logf, args=(): app.pid, park=lambda *a: "parked",
            sleep=lambda s: None, watch=lambda ids: FakeWatch([]), keep=lambda *a: None,
            owner=os.getpid(), tie=tie))
        try:
            app.wait(timeout=20)
        except subprocess.TimeoutExpired:
            pass
        if err is None:
            fail(f"a launch whose owner watch failed reported success: {got}")
        if app.poll() is None:
            fail(f"a launch whose owner watch failed left its app running: {err!r}")
    finally:
        lanetest.release("unarmed", root, sim_runner=sims, lsof=unheld)
        app.kill()
        app.wait()


def app_launch_without_a_hook_starts_no_watcher():
    """With no window hook declared a watcher has nothing to call, so it exits at once; one that
    exits before `record()` reads it failed the launch it served, on any machine without this
    one's setup. The launch starts no watcher, says once that nothing is parked, and succeeds.
    The race is made certain: the stand-in spawn records a watcher that has already exited."""
    import lanetest
    lanetest.LIBRARY = os.path.join(BOX, "Library")
    unheld = lambda: "p1\nfcwd\nn/nowhere\n"  # noqa: E731
    sims = lambda argv: (0, json.dumps({"devices": {}}), "")  # noqa: E731
    _, root = fake_xcode_root("nohook")
    conf = {"identifier": "app.hylla.test.nohook"}
    app = subprocess.Popen(["/bin/sleep", "300"])
    spawned = []

    def racing_spawn(job, argv, role, r=None, **kw):
        spawned.append(list(argv))
        gone = subprocess.Popen(["/usr/bin/true"])
        gone.wait()
        lanetest.record(job, gone.pid, role, r)
        return gone.pid
    saved_spawn, saved_hook = lanetest.spawn, os.environ.pop(lanes.focus.PARK_HOOK_VAR, None)
    lanetest.spawn = racing_spawn
    try:
        got, err = attempt(lambda: lanes.launch_app(
            "nohook", "/x/App.app", conf, "/x/data", root=root, watch_s=0,
            launch=lambda bundle, env, logf, args=(): app.pid,
            sleep=lambda s: None, watch=lambda ids: FakeWatch([]), owner=os.getpid(),
            tie=lambda *a: None))
        if err or spawned:
            fail(f"a launch with no window hook declared started a watcher, or failed: "
                 f"{err!r} spawned={spawned}")
        parked = got[2] if got else ""
        if parked.count(lanes.focus.PARK_HOOK_VAR) != 1 or "watcher" in parked:
            fail(f"a launch with no hook did not say once that nothing is parked: {parked!r}")
        roles = [r.get("role") for r in lanetest.records(lanetest.testdir("nohook", root))]
        if roles != ["app"]:
            fail(f"a launch with no hook recorded more than its app: {roles}")
        lanetest.release("nohook", root, sim_runner=sims, lsof=unheld)
    finally:
        lanetest.spawn = saved_spawn
        if saved_hook is not None:
            os.environ[lanes.focus.PARK_HOOK_VAR] = saved_hook
        app.kill()
        app.wait()


HOME_VARS = ("ZDOTDIR", "HISTFILE", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME",
             "XDG_STATE_HOME")


def app_launch_gets_a_lane_home():
    """A lane app given the developer's HOME rooted its explorer, search and terminals at his home
    folder; macOS asked him for Desktop, Documents and Downloads, and its terminals ran his shell
    startup files and history. Every launch carries the job's own HOME, ZDOTDIR, HISTFILE and XDG
    dirs inside its test dir, opens on a folder there, and no caller can point one elsewhere."""
    import lanetest
    lanetest.LIBRARY = os.path.join(BOX, "Library")
    unheld = lambda: "p1\nfcwd\nn/nowhere\n"  # noqa: E731
    sims = lambda argv: (0, json.dumps({"devices": {}}), "")  # noqa: E731
    _, root = fake_xcode_root("lanehome")
    conf = {"identifier": "app.hylla.test.homed"}
    real = lanes.focus.real_home()
    app = subprocess.Popen(["/bin/sleep", "300"])
    seen = []

    def launch(bundle, env, logf, args=(), app=app):
        seen.append((dict(env), list(args)))
        return app.pid

    def run(job, env):
        return attempt(lambda: lanes.launch_app(
            job, "/x/App.app", conf, "/x/data", root=root, env=env, watch_s=0, launch=launch,
            park=lambda pid, bundle_id: "parked", sleep=lambda s: None,
            watch=lambda ids: FakeWatch([]),
            keep=lambda *a: 4242, owner=os.getpid(), tie=lambda *a: None))
    try:
        _, err = run("homed", {"TAURI_WEBDRIVER_PORT": "1"})
        home = os.path.join(lanetest.testdir("homed", root), "home")
        env, args = seen[-1] if seen else ({}, [])
        if err or env.get("HOME") != home:
            fail(f"the launch did not carry the job's own HOME {home}: {env.get('HOME')} {err}")
        if env.get("ZDOTDIR") != home:
            fail(f"ZDOTDIR is not the lane HOME whose startup files were written: {env}")
        for var in HOME_VARS:
            value = env.get(var) or ""
            if not value.startswith(home + os.sep) and value != home:
                fail(f"{var}={value!r} is not inside the lane HOME {home}")
        if env.get("HYLLA_DATA_DIR") != "/x/data" or env.get("TAURI_WEBDRIVER_PORT") != "1":
            fail(f"the launch lost the data dir or the caller's own variables: {env}")
        workspace = os.path.join(home, "workspace")
        if args != [workspace] or not os.path.isdir(workspace):
            fail(f"the app is not launched on a folder inside its lane HOME: {args}")
        for name in (".zshenv", ".zprofile", ".zshrc", ".zlogin"):
            path = os.path.join(home, name)
            text = ""
            if os.path.isfile(path):
                with open(path, encoding="utf-8") as fh:
                    text = fh.read()
            code = [ln for ln in text.splitlines() if ln.strip() and not ln.startswith("#")]
            if not code or any(not ln.startswith("export HISTFILE=") for ln in code) \
                    or real in text:
                fail(f"{name} is not the minimal startup file that sources nothing: {text!r}")
        for bad in ({"HOME": real}, {"ZDOTDIR": real}, {"HISTFILE": real + "/.zsh_history"},
                    {"XDG_CONFIG_HOME": "/tmp"}):
            before = len(seen)
            _, err = run("homed", bad)
            if not isinstance(err, lanes.focus.FocusError) or len(seen) != before:
                fail(f"a caller's {bad} was not refused before launch: {err}")
        rep = lanetest.release("homed", root, sim_runner=sims, lsof=unheld)
        if os.path.lexists(home):
            fail(f"release left the lane HOME behind: {rep}")

        # A data dir from before lane HOMEs may hold spaces rooted at the developer's home, which
        # a relaunch restores and authorizes.
        old, old_data = lanetest.ensure("olddata", root)
        shutil.rmtree(os.path.join(old, "home"), ignore_errors=True)
        with open(os.path.join(old_data, "settings.db"), "w") as fh:
            fh.write("saved spaces\n")
        before = len(seen)
        _, err = run("olddata", {})
        if not isinstance(err, lanetest.LaneTestError) or len(seen) != before \
                or "lanes.py release olddata" not in str(err):
            fail(f"a data dir from before lane HOMEs was launched, not refused: {err!r}")
        if os.path.lexists(os.path.join(old, "home")):
            fail("the refused launch added a HOME to a data dir from before lane HOMEs")
        lanetest.release("olddata", root, sim_runner=sims, lsof=unheld)
    finally:
        app.kill()
        app.wait()


ENV_FROM_NAME = "LANES_TEST_PROVIDER_API_KEY"
ENV_FROM_VALUE = "sk-lanes-test-never-in-argv-9f3c"


def app_env_from_reaches_the_app_outside_argv():
    """`app --env-from NAME`: the caller's value reaches the app through the environment of the
    `open` that launches it, never through `open --env`, which puts it in argv where any process
    reads it. Measured: an app `open -g -n` launches inherits that environment. Refused, naming
    only NAME, when NAME is unset, not a variable name, the lane's own, or also given by --env."""
    import lanetest
    lanetest.LIBRARY = os.path.join(BOX, "Library")
    unheld = lambda: "p1\nfcwd\nn/nowhere\n"  # noqa: E731
    sims = lambda argv: (0, json.dumps({"devices": {}}), "")  # noqa: E731
    _, root = fake_xcode_root("envfrom")
    script = os.path.join(root, "probe")
    write(script, "#!/bin/sh\nexit 0\n")
    os.chmod(script, 0o755)
    bundle = lanes.focus.wrap_binary(script, "app.hylla.test.envfrom", dest_dir=root)
    conf = {"identifier": "app.hylla.test.envfrom"}
    app = subprocess.Popen(["/bin/sleep", "300"])
    calls, state = [], {"opened": False}

    def runner(argv, env=None):
        calls.append((list(argv), dict(env) if env is not None else None))
        if argv[0] == "open":
            state["opened"] = True
            return 0, "", ""
        if argv[:2] == ["lsappinfo", "find"]:
            return 0, ("ASN:0x0-0x1234:" if state["opened"] else ""), ""
        if argv[:2] == ["lsappinfo", "info"]:
            return 0, f'"pid"={app.pid}', ""
        return 1, "", f"unexpected {argv}"

    def launch(bundle, env, logf, args=(), inherit=None):
        return lanes.focus.launch(bundle, env, logf, runner=runner, args=args, inherit=inherit)

    def run(inherit):
        return attempt(lambda: lanes.launch_app(
            "envfrom", bundle, conf, os.path.join(root, "data"), root=root, env={},
            inherit=inherit, watch_s=0, launch=launch, park=lambda pid, bundle_id: "parked",
            sleep=lambda s: None, watch=lambda ids: FakeWatch([]), owner=os.getpid(),
            tie=lambda *a: None))
    try:
        _, err = run({ENV_FROM_NAME: ENV_FROM_VALUE})
        opens = [(a, e) for a, e in calls if a[0] == "open"]
        if err or len(opens) != 1:
            return fail(f"--env-from launch: {err!r}, open calls {opens}")
        argv, env = opens[0]
        if (env or {}).get(ENV_FROM_NAME) != ENV_FROM_VALUE:
            fail(f"--env-from: {ENV_FROM_NAME} did not reach the app's environment")
        leaked = [a for a, _ in calls if any(ENV_FROM_VALUE in x for x in a)]
        if leaked:
            fail(f"--env-from: the value reached argv: {leaked}")
        if any(ENV_FROM_NAME in x for x in argv):
            fail(f"--env-from: {ENV_FROM_NAME} was named on open's argv: {argv}")
        lanetest.release("envfrom", root, sim_runner=sims, lsof=unheld)
        # A value the home guard refuses is refused without being shown.
        calls.clear()
        state["opened"] = False
        bad = "$" + ENV_FROM_VALUE
        _, err = run({ENV_FROM_NAME: bad})
        if not isinstance(err, lanes.focus.FocusError) or any(a[0] == "open" for a, _ in calls):
            fail(f"--env-from with a value the home guard refuses was launched: {err!r}")
        elif ENV_FROM_VALUE in str(err) or ENV_FROM_NAME not in str(err):
            fail(f"--env-from refusal showed the value, or did not name the variable: {err}")
        lanetest.release("envfrom", root, sim_runner=sims, lsof=unheld)
    finally:
        app.kill()
        app.wait()

    saved = dict(os.environ)
    try:
        os.environ[ENV_FROM_NAME] = ENV_FROM_VALUE
        os.environ.pop("LANES_TEST_UNSET_VAR", None)
        # Every name below except the unset one HOLDS a made-up value, so each refusal can only
        # come from its own guard, never from the unset check behind it.
        for name, value in (("NOT-A-NAME", "made-up-not-a-name"),
                            ("HYLLA_DATA_DIR", "/made/up/data"),
                            ("TAURI_WEBDRIVER_PORT", "4444"),
                            ("LANES_TEST_EMPTY_VAR", "")):
            os.environ[name] = value
        for argv, needles in (
                (["--env-from", "LANES_TEST_UNSET_VAR"], ("LANES_TEST_UNSET_VAR", "not set")),
                (["--env-from", "LANES_TEST_EMPTY_VAR"], ("LANES_TEST_EMPTY_VAR", "not set")),
                (["--env-from", "NOT-A-NAME"], ("NOT-A-NAME", "not a variable name")),
                (["--env-from", "HOME"], ("HOME", "the lane sets HOME itself")),
                (["--env-from", "HYLLA_DATA_DIR"],
                 ("HYLLA_DATA_DIR", "the lane sets HYLLA_DATA_DIR itself")),
                (["--env-from", "TAURI_WEBDRIVER_PORT"],
                 ("TAURI_WEBDRIVER_PORT", "the lane sets TAURI_WEBDRIVER_PORT itself")),
                (["--env-from", ENV_FROM_NAME, "--env", f"{ENV_FROM_NAME}=x"],
                 (ENV_FROM_NAME, "also given by --env")),
                (["--env-from", ENV_FROM_NAME, "--env-from", ENV_FROM_NAME],
                 (ENV_FROM_NAME, "named twice"))):
            try:
                got, out = cli(["app", "envfrom", *argv])
            except SystemExit as e:
                got, out = e, ""
            if not isinstance(got, lanes.LaneError) or any(n not in str(got) for n in needles):
                fail(f"app {argv} was not refused by its own guard {needles}: {got!r} {out}")
            elif ENV_FROM_VALUE in str(got) + out:
                fail(f"app {argv}: the refusal showed the value: {got}")
    finally:
        os.environ.clear()
        os.environ.update(saved)


def read(path):
    with open(path, encoding="utf-8") as fh:
        return fh.read()


def gate_recipe():
    """The §2.1 recipe's bash block, continuation lines joined: the gate as it is run."""
    text = read(os.path.join(CHECKOUT, "docs", "constitution", "gate.md"))
    blocks = [b.split("```", 1)[0] for b in text.split("```bash")[1:]]
    recipe = [b for b in blocks if "GATE_RESULT: PASS" in b]
    if len(recipe) != 1:
        raise AssertionError(f"gate.md holds {len(recipe)} recipe blocks, not one")
    return recipe[0].replace("\\\n", " ")


def build_key(argv):
    """What decides a step's dependency units: tool, mode, --all-targets and the feature set."""
    words = list(argv)
    if words[:2] == ["pnpm", "tauri"]:
        words = words[1:]
    tool = " ".join(w for w in words[:3] if not w.startswith("-")) if words[0] == "tauri" \
        else words[1]
    feats = set()
    for i, w in enumerate(words):
        if w in ("--features", "-F", "-f") and i + 1 < len(words):
            feats.update(f for f in words[i + 1].split(",") if f)
    cut = words.index("--") if "--" in words else len(words)
    return (tool, "--all-targets" in words[:cut], frozenset(feats))


def gate_cargo_commands(manifest):
    """Every cargo argv in the gate recipe that builds `manifest`. A `cargo xtask` line that names
    the manifest builds xtask, in the workspace's dir, which the workspace set's xtask step seeds."""
    import shlex
    out = []
    for line in gate_recipe().splitlines():
        line = line.strip()
        if not line or line.startswith("#") or manifest not in line:
            continue
        words = shlex.split(line, comments=True)
        if "cargo" in words and words[words.index("cargo") + 1:][:1] != ["xtask"]:
            out.append(words[words.index("cargo"):])
    return out


def steps_cover_what_lanes_build():
    """Compile steps need matching seed artifacts; lint stays in the actual gate."""
    import re
    import shlex
    for set_name, tool_dir in (("tauri", "app"), ("mobile", "mobile")):
        if set_name not in DECLARED_STEPS:
            fail(f"no seed steps for {set_name}")
            continue
        have = {build_key(lanes._argv(set_name, a, "o.json")[0]) for _, a in DECLARED_STEPS[set_name]}
        rs = read(os.path.join(CHECKOUT, "xtask", "src", "ci_job.rs"))
        arm = rs.split('"tauri-suites" => {', 1)[1].split("out.push(task(", 1)[0]
        lint = re.findall(r'"([^"]+)"', arm.split("let lint", 1)[1].split("][..]", 1)[0])
        if lint != ["clippy", "--locked", "--manifest-path", "--all-targets", "--", "-D",
                    "warnings"]:
            fail(f"control: ci-job tauri-suites no longer requires strict clippy: {lint}")
        if any(a[:2] == ["cargo", "clippy"] for _, a in DECLARED_STEPS[set_name]):
            fail(f"{set_name}: seed materialization includes lint")
        check = ["cargo", "check", "--locked", "--all-targets"]
        if check not in [argv for _, argv in DECLARED_STEPS[set_name]]:
            fail(f"{set_name}: seed lacks gate lint's compile selection: {check}")
        want = ["cargo", "nextest", "run", "--locked", "--no-run"]
        if build_key(want) not in have:
            fail(f"{set_name}: ci-job tauri-suites builds {want}, which no seed step does")
        for _, argv in DECLARED_STEPS[set_name]:
            got, rel = lanes._argv(set_name, argv, "o.json")
            if argv[0] != "cargo" and rel != tool_dir:
                fail(f"{set_name}: a tauri CLI step runs from {rel!r}, not {tool_dir!r}")
            if "--" in got and got.index("--manifest-path") > got.index("--"):
                fail(f"{set_name}: --manifest-path lands past `--`, where the compiler gets it: "
                     f"{got}")
    gate = gate_cargo_commands("app/src-tauri/Cargo.toml")
    if len(gate) < 3:
        fail(f"control: the gate recipe yields {len(gate)} app/src-tauri cargo commands: {gate}")
    have = {build_key(lanes._argv("tauri", a, "o.json")[0]) for _, a in DECLARED_STEPS["tauri"]}
    for argv in gate:
        if argv[:2] == ["cargo", "clippy"]:
            continue
        if build_key(argv) not in have:
            fail(f"the gate builds {shlex.join(argv)}, which no tauri seed step does")
    steps = dict(DECLARED_STEPS["tauri"])
    if steps.get("app-wdio") != steps.get("app", []) + ["--features", "wdio"]:
        fail(f"app-wdio is not the app step plus --features wdio: {steps.get('app-wdio')}")
    scripts = json.loads(read(os.path.join(CHECKOUT, "mobile", "package.json")))["scripts"]
    sim = shlex.split(scripts["ios:build:sim"].split("&&", 1)[1])
    seeded = dict(DECLARED_STEPS["mobile"]).get("ios-sim", [])
    if seeded[:1] != ["pnpm"] or seeded[1:-2] != sim or seeded[-2:] != ["--config", "{override}"]:
        fail(f"mobile's ios-sim step is not production ios:build:sim ({sim}) plus the seed override: "
             f"{seeded}")


def xtask_key(argv):
    """What decides xtask's dependency units: build or nextest, the `-p` selection, the feature
    flags and the profile. `run` builds what `build` builds, so it keys as `build`."""
    words = list(argv)
    mode = {"run": "build", "build": "build", "nextest": "nextest"}.get(words[1], words[1])
    cut = words.index("--") if "--" in words else len(words)
    pkgs = frozenset(words[i + 1] for i in range(cut - 1) if words[i] in ("-p", "--package"))
    flags = set(w for w in words[:cut] if w in ("--workspace", "--all-features",
                                              "--all-targets", "--release"))
    for i in range(cut - 1):
        if words[i] in ("--profile", "--features", "-F"):
            flags.add(f"{words[i]}={words[i + 1]}")
    return (mode, pkgs, frozenset(flags))


def workspace_steps_seed_xtask():
    """Every gate step that selects xtask alone (`cargo xtask …` through the repo alias, and
    gate-tests) has a workspace seed step with the same mode, selection and flags: selected alone,
    xtask's dependencies unify fewer features than under `--workspace`, so with no such step they
    build cold in every lane."""
    import shlex
    alias = read(os.path.join(CHECKOUT, ".cargo", "config.toml"))
    line = [ln for ln in alias.splitlines() if ln.strip().startswith("xtask")]
    if len(line) != 1:
        return fail(f".cargo/config.toml holds {len(line)} xtask alias lines, not one")
    expand = shlex.split(line[0].split("=", 1)[1].strip().strip('"'))
    wanted = set()
    for raw in gate_recipe().splitlines():
        raw = raw.strip()
        if not raw or raw.startswith("#"):
            continue
        words = shlex.split(raw, comments=True)
        for i, w in enumerate(words[:-1]):
            if w != "cargo":
                continue
            cmd = words[i:]
            if cmd[1] == "xtask":
                cmd = ["cargo", *expand]
            elif "xtask" not in cmd:
                continue
            wanted.add(xtask_key(cmd))
    if not any(k[0] == "nextest" for k in wanted) or not any(k[0] == "build" for k in wanted):
        return fail(f"control: the gate recipe yields no xtask build and nextest pair: {wanted}")
    have = {xtask_key(a) for _, a in DECLARED_STEPS["workspace"]}
    for key in sorted(wanted, key=repr):
        if key not in have:
            fail(f"the gate selects xtask as {key}, which no workspace seed step does")


def gate_step_argv(tier):
    """The cargo argv of the recipe's `runs <tier> && step <tier> ...` line, or None."""
    import shlex
    head = f"runs {tier} && step {tier} "
    lines = [ln.strip() for ln in gate_recipe().splitlines() if ln.strip().startswith(head)]
    if len(lines) != 1:
        return None
    words = shlex.split(lines[0], comments=True)
    return words[words.index("cargo"):] if "cargo" in words else None


def workspace_steps_match_the_gate_compile():
    """Discovery needs matching compile artifacts; strict lint remains a separate gate check."""
    seeded = dict(DECLARED_STEPS["workspace"])
    if "clippy" in seeded or any(a[:2] == ["cargo", "clippy"] for a in seeded.values()):
        fail("workspace seed materialization includes lint")
    lint = gate_step_argv("clippy")
    if lint != ["cargo", "clippy", "--workspace", "--all-targets", "--all-features",
                "--", "-D", "warnings"]:
        fail(f"control: the actual workspace gate no longer requires strict clippy: {lint}")
    if lint:
        check = ["cargo", "check", *lint[2:lint.index("--")]]
        seed_check = [word for word in seeded.get("check", []) if word != "--locked"]
        if seed_check != check:
            fail(f"workspace seed check {seed_check} differs from gate lint selection {check}")
    for tier, step in (("discovery", "tests"),):
        gate = gate_step_argv(tier)
        if not gate:
            fail(f"control: the gate recipe has no single `runs {tier}` cargo line")
            continue
        seed = [w for w in seeded.get(step, []) if w != "--locked"]
        if seed != gate:
            fail(f"seed step {step} builds {seed}, the gate's {tier} {gate}")
        if "--workspace" not in gate or "-p" in gate or "--package" in gate:
            fail(f"the gate's {tier} is not workspace-scoped: {gate}")
    import shlex
    parts = [ln for ln in gate_recipe().splitlines() if 'step "partition' in ln]
    if len(parts) != 1:
        fail(f"control: the gate recipe holds {len(parts)} partition lines, not one")
        return
    words = shlex.split(parts[0].strip(), comments=True)
    words = words[words.index("cargo"):]
    run_only = {"--no-fail-fast"}
    kept = [w for i, w in enumerate(words)
            if w not in run_only and not w.startswith("--test-threads")
            and w != "--partition" and (i == 0 or words[i - 1] != "--partition")]
    if kept != ["cargo", "nextest", "run", "${GATE_TEST_SCOPE[@]}", "--all-features"]:
        fail(f"the partitions build {kept}, not discovery's features over GATE_TEST_SCOPE")


def app_wdio_builds_the_seeded_argv():
    """`lanes.py app --wdio` runs the app-wdio step's own argv, bundling added, so the seed's
    WebDriver build is Fresh in the lane."""
    repo, root = make_case("wdio")
    os.makedirs(os.path.join(lanes._lane_path(repo, "wdio"), "app"), exist_ok=True)
    lanes.STEPS = DECLARED_STEPS
    log = os.path.join(BOX, f"pnpm-wdio-{os.getpid()}.jsonl")
    # Every Hylla function here runs for real (write_override, _run, build_app); only pnpm, the
    # external tool at the boundary, is the fake, because the real one is a full Tauri build.
    with fake_pnpm(log):
        try:
            for wdio, step in ((True, "app-wdio"), (False, "app")):
                if os.path.exists(log):
                    os.remove(log)
                got, err = attempt(lambda w=wdio: lanes.build_app(repo, "wdio", root=root, wdio=w))
                if err is not None:
                    return fail(f"app (wdio={wdio}) failed: {err!r}")
                bundle, conf, _, _ = got
                override = os.path.join(lanes.lanetest.ensure("wdio", root)[0], "tauri.desktop.lane.json")
                want, _ = lanes._argv("tauri", lanes._step("tauri", step), override)
                want = [x for a in want for x in (["--bundles", "app"] if a == "--no-bundle"
                                                  else [a])]
                calls = [json.loads(ln) for ln in open(log).read().splitlines()]
                if [c["argv"] for c in calls] != [want[1:]] or \
                        not calls[0]["cwd"].endswith(os.sep + "app"):
                    fail(f"app (wdio={wdio}) ran {calls}, not the {step} step {want}")
                if conf["identifier"] != "app.hylla.test.slot1" or not os.path.isdir(bundle):
                    fail(f"app (wdio={wdio}) wrote override {conf} and returned {bundle}")
        finally:
            lanes.STEPS = STEPS


def file_modes_flag_rides_every_lane_and_the_gate():
    """A lane's env line and the gate recipe both set the flag that turns a mode-000 test's skip
    into a failure, under the name the Rust check reads: a lane runs as the developer, whose file
    system obeys permission bits, so a skip there would hide a test that proves nothing."""
    source = read(os.path.join(CHECKOUT, "crates", "hylla-config", "src", "file_modes_test_env.rs"))
    if f'"{lanes.FILE_MODES_REQUIRED_VAR}"' not in source:
        fail(f"hylla-config does not read {lanes.FILE_MODES_REQUIRED_VAR}")
    if lanes.FILE_MODES_REQUIRED_VAR.startswith("HYLLA_"):
        fail(f"{lanes.FILE_MODES_REQUIRED_VAR} is in the product's namespace")
    if lanes.file_modes_env() != {lanes.FILE_MODES_REQUIRED_VAR: "1"}:
        fail(f"file_modes_env() is {lanes.file_modes_env()}")
    repo, root = make_case("filemodesenv")
    first = lanes.env_lines("filemodesenv", root, repo=repo)[0]
    if f"{lanes.FILE_MODES_REQUIRED_VAR}=1" not in first.split():
        fail(f"the lane's export line lacks {lanes.FILE_MODES_REQUIRED_VAR}=1: {first}")
    if not re.search(rf"^export [^\n]*\b{lanes.FILE_MODES_REQUIRED_VAR}=1\b", gate_recipe(), re.M):
        fail(f"the gate recipe does not export {lanes.FILE_MODES_REQUIRED_VAR}=1")


def pdfium_env_points_every_lane_at_the_integration_checkout():
    """A lane's env line and the gate recipe hand tests the same two pdfium variables, the names
    the Rust finder reads, with the dir in the integration checkout: a lane has no `vendor/` of its
    own, and only the flag turns a missing library from a passing skip into a failure."""
    source = read(os.path.join(CHECKOUT, "crates", "hylla-config", "src", "pdfium_test_env.rs"))
    for var in (lanes.PDFIUM_DIR_VAR, lanes.PDFIUM_REQUIRED_VAR):
        if f'"{var}"' not in source:
            fail(f"hylla-config's finder does not read {var}")
        if var.startswith("HYLLA_"):
            fail(f"{var} is in the product's namespace, which reads it as configuration")
    # This project's bare layout: a lane beside main/ borrows main's copy.
    bare = os.path.join(CHECKOUT, *lanes.PDFIUM_VENDOR)
    if os.path.basename(os.path.dirname(CHECKOUT)) == "lanes":
        bare = os.path.join(os.path.dirname(os.path.dirname(CHECKOUT)), "main", *lanes.PDFIUM_VENDOR)
    if lanes.pdfium_dir(CHECKOUT) != bare:
        fail(f"this checkout's pdfium dir is {lanes.pdfium_dir(CHECKOUT)}, not {bare}")
    # An ordinary repository: the dir is the repository's own, whichever checkout asks.
    repo, root = make_case("pdfiumenv")
    want = os.path.join(repo, *lanes.PDFIUM_VENDOR)
    if lanes.pdfium_dir(repo) != want:
        fail(f"an ordinary repository's pdfium dir is {lanes.pdfium_dir(repo)}, not {want}")
    first = lanes.env_lines("pdfiumenv", root, repo=repo)[0]
    for k, v in {lanes.PDFIUM_DIR_VAR: want, lanes.PDFIUM_REQUIRED_VAR: "1"}.items():
        if f"{k}={v}" not in first.split():
            fail(f"the lane's export line lacks {k}={v}: {first}")
    recipe = gate_recipe()
    if "lanes.py pdfium-dir" not in recipe:
        fail("the gate recipe does not ask lanes.py for the pdfium dir")
    if not re.search(rf"^export [^\n]*\b{lanes.PDFIUM_DIR_VAR}\b[^\n]*"
                     rf"\b{lanes.PDFIUM_REQUIRED_VAR}=1\b", recipe, re.M):
        fail("the gate recipe does not export both pdfium variables, the flag set")
    out = subprocess.run([sys.executable, "-B", os.path.join(TOOLS, "lanes.py"), "pdfium-dir"],
                         capture_output=True, text=True)
    if out.returncode or out.stdout.strip() != bare:
        fail(f"`lanes.py pdfium-dir` printed {out.stdout.strip()!r} (exit {out.returncode}), "
             f"not {bare}")


def gate_env_is_the_lane_env():
    """The gate exports exactly PROFILE_ENV, and the env line a lane agent copies carries it and
    names `reseed`: one source, so a lane's test units are the gate's."""
    exported = {}
    for line in gate_recipe().splitlines():
        line = line.strip()
        if line.startswith("export CARGO_") and "=" in line:
            k, v = line[len("export "):].split("=", 1)
            if k not in ("CARGO_TARGET_DIR",):
                exported[k] = v.split()[0] if v else v
    if exported != lanes.PROFILE_ENV:
        fail(f"the gate exports {exported}; lanes build under {lanes.PROFILE_ENV}")
    repo, root = make_case("gateenv")
    lines = lanes.env_lines("gateenv", root, repo=repo)
    if not any("reseeds its build dirs by itself" in ln and "hooks check" in ln for ln in lines):
        fail(f"the env lines do not say a merge reseeds the lane by itself: {lines}")
    # The gate line's GATE_NAME, under the recipe's own naming, is exactly this lane's three dirs:
    # anything else runs the lane's gate on another lane's artifacts, or on cold ones.
    import re
    named = [m.group(1) for ln in lines for m in [re.search(r"GATE_NAME=(\S+)", ln)] if m]
    recipe = gate_recipe()
    if len(named) != 1 or "GATE_BASE=main" not in next(ln for ln in lines if "GATE_NAME=" in ln):
        fail(f"the env lines carry no single gate line with GATE_BASE=main: {lines}")
    else:
        for set_name, var in (("workspace", "GATE_TARGET"), ("tauri", "GATE_TAURI"),
                              ("mobile", "GATE_MOBILE")):
            m = re.search(rf'{var}="\$GATE_ROOT/\$GATE_NAME([^"]*)"', recipe)
            if not m:
                fail(f"the recipe does not name {var} from GATE_NAME")
                continue
            got = os.path.join(root, named[0] + m.group(1))
            if got != lanes.lane_target(root, "gateenv", set_name):
                fail(f"{set_name}: the gate line builds in {got}, the lane owns "
                     f"{lanes.lane_target(root, 'gateenv', set_name)}")


def seed_stamp_records_profile_tables():
    """A seed built under other `[profile]` tables than base's is stale though the lock agrees:
    every unit's hash carries its profile. A stamp without the hash is stale too."""
    repo, root = make_case("profiles")
    lanes.refresh(repo, ["workspace"], root)
    seed = lanes.seed_path(root, "workspace")
    stamp = lanes.read_stamp(seed)
    if stamp.get("profile_sha256") != lanes.profile_sha_in(repo, "workspace"):
        fail(f"the stamp does not record the manifest's [profile] hash: {stamp}")
    if lanes.seed_status(root, "workspace", repo)[0] != "fresh":
        fail("control: a seed just refreshed is not fresh")
    with open(f"{repo}/Cargo.toml", "a") as fh:
        fh.write('\n[profile.dev]\ndebug = "line-tables-only"\n')
    git("commit", "-q", "-am", "build(x): profile", cwd=repo)
    state, why = lanes.seed_status(root, "workspace", repo)
    if state != "stale" or "[profile]" not in why:
        fail(f"a seed built under other [profile] tables reads {state}: {why}")
    # Reordered keys are the same tables.
    a = lanes.profile_sha('[profile.dev]\nopt-level = 0\ndebug = false\n', "a")
    b = lanes.profile_sha('[profile.dev]\ndebug = false\nopt-level = 0\n', "b")
    if a != b:
        fail("the [profile] hash depends on key order")
    lanes.refresh(repo, ["workspace"], root)
    stamp = lanes.read_stamp(seed)
    del stamp["profile_sha256"]
    with open(os.path.join(seed, lanes.STAMP), "w") as fh:
        json.dump(stamp, fh)
    state, why = lanes.seed_status(root, "workspace", repo)
    if state != "stale" or "[profile]" not in why:
        fail(f"a stamp with no [profile] hash reads {state}: {why}")


def seed_stamp_records_step_inputs():
    """A step whose argv changed builds other units than the seed holds, though its name did not:
    the seed reads stale and names the step. So does every other input the step runner builds
    from: the set's manifest, the tool dir, each field of the seed's override, the frontend dir.
    A stamp with no input hashes, or a step without them, is stale too."""
    repo, root = make_case("stepargv")
    make_desktop(repo)
    with cheap_desktop_seed():
        lanes.refresh(repo, ["workspace", "tauri"], root)
    seed = lanes.seed_path(root, "workspace")
    stamp = lanes.read_stamp(seed)
    # Named here, never read from lanes.py: the argv's own hash is sha256 of its JSON.
    want = {n: hashlib.sha256(json.dumps(a).encode()).hexdigest()
            for n, a in lanes.STEPS["workspace"]}
    recorded = {n: h.get("argv") for n, h in (stamp.get("step_inputs_sha256") or {}).items()}
    if recorded != want:
        fail(f"the stamp does not record each step's argv hash: {stamp.get('step_inputs_sha256')}")
    if lanes.seed_status(root, "workspace", repo)[0] != "fresh":
        fail("control: a seed just refreshed is not fresh")
    saved = lanes.STEPS["workspace"]
    try:
        lanes.STEPS["workspace"] = [(n, a + ["--quiet"]) for n, a in saved]
        state, why = lanes.seed_status(root, "workspace", repo)
        if state != "stale" or "cli" not in why or "argv" not in why:
            fail(f"a seed built from another argv for step cli reads {state}: {why}")
    finally:
        lanes.STEPS["workspace"] = saved
    if lanes.seed_status(root, "workspace", repo)[0] != "fresh":
        fail("control: the declared argv restored reads not fresh")
    manifest = lanes.SETS["workspace"]["manifest"]
    try:
        lanes.SETS["workspace"]["manifest"] = "Cargo.toml"
        state, why = lanes.seed_status(root, "workspace", repo)
        if state != "stale" or "command" not in why or "--manifest-path" not in why:
            fail(f"a seed built under another manifest for its set reads {state}: {why}")
    finally:
        lanes.SETS["workspace"]["manifest"] = manifest
    # The tauri CLI's step: its tool dir, override and frontend dir are inputs as well.
    tool_argv = ["pnpm", "tauri", "build", "--config", lanes.OVERRIDE_WORD]
    desktop = lanes.seed_path(root, "tauri")
    tauri_stamp = lanes.read_stamp(desktop)
    with open(os.path.join(desktop, lanes.STAMP), "w") as fh:
        json.dump(dict(tauri_stamp, step_inputs_sha256={
            "check": lanes.step_input_shas("tauri", tool_argv)}), fh)
    with cheap_desktop_seed():
        lanes.STEPS["tauri"] = [("check", tool_argv)]
        if lanes.seed_status(root, "tauri", repo)[0] != "fresh":
            fail(f"control: the tool step as recorded reads "
                 f"{lanes.seed_status(root, 'tauri', repo)}")
        for label, key, change in (
                ("identifier", "overrides", lambda: lanes.SEED_OVERRIDES["tauri"].update(
                    identifier="app.hylla.test.other")),
                ("productName", "overrides", lambda: lanes.SEED_OVERRIDES["tauri"].update(
                    productName="Other")),
                ("beforeBuildCommand", "overrides",
                 lambda: lanes.SEED_OVERRIDES["tauri"]["build"].update(
                     beforeBuildCommand="pnpm build")),
                ("TOOL_DIR", "command", lambda: lanes.TOOL_DIR.update(tauri="elsewhere")),
                ("FRONTEND_DIST", "frontend", lambda: lanes.FRONTEND_DIST.update(
                    tauri="app/other-dist")),
                # The install that runs before a non-cargo step builds what that step reads.
                ("PNPM_INSTALL", "install", lambda: lanes.PNPM_INSTALL.append("--prefer-offline"))):
            kept = (json.loads(json.dumps(lanes.SEED_OVERRIDES)), dict(lanes.TOOL_DIR),
                    dict(lanes.FRONTEND_DIST))
            install = list(lanes.PNPM_INSTALL)
            change()
            try:
                state, why = lanes.seed_status(root, "tauri", repo)
                if state != "stale" or key not in why or "check" not in why:
                    fail(f"a seed whose {label} changed reads {state}: {why}")
            finally:
                for live, was in zip((lanes.SEED_OVERRIDES, lanes.TOOL_DIR, lanes.FRONTEND_DIST),
                                     kept):
                    live.clear()
                    live.update(was)
                lanes.PNPM_INSTALL[:] = install
        if lanes.seed_status(root, "tauri", repo)[0] != "fresh":
            fail("control: every input restored reads not fresh")
    for broken in (None, {}, "x", {"cli": "0" * 64}, {"cli": {"argv": "0" * 64}}):
        mutated = dict(stamp)
        if broken is None:
            mutated.pop("step_inputs_sha256", None)
        else:
            mutated["step_inputs_sha256"] = broken
        with open(os.path.join(seed, lanes.STAMP), "w") as fh:
            json.dump(mutated, fh)
        state, why = lanes.seed_status(root, "workspace", repo)
        if state != "stale" or ("cli" not in why and "input" not in why):
            fail(f"a stamp whose input hashes are {broken!r} reads {state}: {why}")
    # Every recorded step is checked, not only the first: the real sets hold several, and a
    # change to the one that sorts last builds other units just the same.
    two = [saved[0], ("zz-later", saved[0][1] + ["-p", "later"])]
    with open(os.path.join(seed, lanes.STAMP), "w") as fh:
        json.dump(dict(stamp, steps=sorted(n for n, _ in two),
                       step_inputs_sha256={n: lanes.step_input_shas("workspace", a)
                                           for n, a in two}), fh)
    try:
        lanes.STEPS["workspace"] = two
        state, why = lanes.seed_status(root, "workspace", repo)
        if state != "fresh":
            fail(f"control: two steps recorded as declared read {state}: {why}")
        lanes.STEPS["workspace"] = [two[0], (two[1][0], two[1][1] + ["--quiet"])]
        state, why = lanes.seed_status(root, "workspace", repo)
        if state != "stale" or "zz-later" not in why:
            fail(f"a seed whose last step's argv changed reads {state}: {why}")
    finally:
        lanes.STEPS["workspace"] = saved


def merge_main_into(lane, message):
    git("config", "user.email", "t@t", cwd=lane)
    git("config", "user.name", "t", cwd=lane)
    git("merge", "-q", "--no-ff", "main", "-m", message, cwd=lane)


def sentinel(target):
    """A file in the build dir that only a reseed's clean removes."""
    path = os.path.join(target, "debug", "lanes-test-sentinel")
    write(path, "lane's own\n")
    return path


def reseed_swaps_a_moved_lane_for_the_new_seed():
    """After main's lock moves and the seed is refreshed, merging main into a lane and running
    `reseed` swaps its build dir for the new seed: the new dependency and the local package
    identical to the seed's are Fresh, the package the lane changed compiles, its code runs. Run
    again it does nothing. A stale seed, a held cargo lock and a running lane app each refuse with
    the dir untouched."""
    repo, root = make_case("reseed")
    lanes.refresh(repo, ["workspace"], root)
    lane, targets = new(repo, "reseed", ["workspace"], root, pnpm=False)
    target = targets["workspace"]
    mark = sentinel(target)
    got = lanes.reseed(repo, "reseed", root=root)
    if got.get("workspace", ("",))[0] != "current" or not os.path.isfile(mark):
        fail(f"reseed of a lane that matches its seed did more than nothing: {got}")

    # The lane's own change, which no seed holds: stdout stays util's answer, stderr marks the
    # lane's app.
    git("config", "user.email", "t@t", cwd=lane)
    git("config", "user.name", "t", cwd=lane)
    write(f"{lane}/app/src/main.rs",
          'fn main() { println!("{}", util::v()); eprintln!("lane app"); }\n')
    git("commit", "-q", "-am", "feat(x): lane app", cwd=lane)

    write(f"{repo}/util/Cargo.toml", '[package]\nname = "util"\nversion = "0.0.0"\n'
          'edition = "2021"\n[dependencies]\nitoa = "=1.0.18"\n')
    write(f"{repo}/util/src/lib.rs", "pub fn v() -> u32 { itoa::Buffer::new().format(5u8).len() "
          "as u32 + 2 }\n")
    subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=repo, check=True,
                   capture_output=True)
    git("commit", "-q", "-am", "feat(x): itoa", cwd=repo)
    merge_main_into(lane, "merge: main")
    _, err = attempt(lambda: lanes.reseed(repo, "reseed", root=root))
    if not isinstance(err, lanes.LaneError) or "seed refresh" not in str(err) \
            or not os.path.isfile(mark):
        fail(f"reseed against a stale seed did not refuse with the dir untouched ({err!r})")
    lanes.refresh(repo, ["workspace"], root)

    lock = os.path.join(target, "debug", ".cargo-lock")
    write(lock, "")
    fh = open(lock, "a")
    fcntl.flock(fh, fcntl.LOCK_EX)
    try:
        _, err = attempt(lambda: lanes.reseed(repo, "reseed", root=root))
    finally:
        fcntl.flock(fh, fcntl.LOCK_UN)
        fh.close()
    if not isinstance(err, lanes.LaneError) or "build" not in str(err) or not os.path.isfile(mark):
        fail(f"reseed while a cargo lock was held did not refuse untouched ({err!r})")

    import lanetest
    app = owner_process()
    try:
        lanetest.record("reseed", app.pid, "app", root)
        _, err = attempt(lambda: lanes.reseed(repo, "reseed", root=root))
        if not isinstance(err, lanes.LaneError) or "release" not in str(err) \
                or not os.path.isfile(mark):
            fail(f"reseed while the lane app ran did not refuse untouched ({err!r})")
    finally:
        app.kill()
        app.wait()

    got = lanes.reseed(repo, "reseed", root=root)
    if got.get("workspace", ("",))[0] != "reseeded" or os.path.exists(mark):
        fail(f"reseed after main's lock moved did not swap the dir: {got}")
    if not lanes._same_seed(lanes.read_stamp(target),
                            lanes.read_stamp(lanes.seed_path(root, "workspace"))):
        fail("the reseeded dir does not carry the current seed's stamp")
    p = subprocess.run(["cargo", "build", "-v", "--locked", "--offline"], cwd=lane,
                       env=lanes.cargo_env(target), capture_output=True, text=True)
    if p.returncode:
        return fail(f"the reseeded lane does not build: {p.stderr[-800:]}")
    if "Fresh itoa" not in p.stderr:
        fail("the new dependency was not Fresh from the new seed")
    # util's bytes are main's, which the new seed compiled: reused. app's are the lane's own.
    if "Fresh util " not in p.stderr or "Compiling util " in p.stderr:
        fail("local package util, identical to the new seed's, was not reused Fresh")
    if "Compiling app " not in p.stderr:
        fail("local package app, changed by the lane, was not compiled in the reseeded lane")
    ran = subprocess.run([os.path.join(target, "debug", "app")], capture_output=True, text=True)
    out = ran.stdout.strip()
    if out != "3":
        fail(f"the reseeded lane ran {out!r}, not its merged code's 3")
    if ran.stderr.strip() != "lane app":
        fail(f"the reseeded lane ran the seed's app, not the lane's own: {ran.stderr!r}")

    mark = sentinel(target)
    got = lanes.reseed(repo, "reseed", root=root)
    if got.get("workspace", ("",))[0] != "current" or not os.path.isfile(mark):
        fail(f"a second reseed was not a no-op: {got}")

    # The lane's own lock change: the dir is already the current seed's clone, so it is kept.
    write(f"{lane}/app/Cargo.toml", '[package]\nname = "app"\nversion = "0.0.0"\nedition = "2021"\n'
          f'[dependencies]\ncfg-if = "{CFG_IF}"\nutil = {{ path = "../util" }}\n'
          'ryu = "=1.0.20"\n')
    subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=lane, check=True,
                   capture_output=True)
    got = lanes.reseed(repo, "reseed", root=root)
    if got.get("workspace", ("",))[0] != "kept" or not os.path.isfile(mark):
        fail(f"reseed of a lane whose own lock moved touched the current seed's clone: {got}")

    saved, reap.REPO = reap.REPO, repo
    try:
        rc, out = cli(["reseed", "reseed"])
    finally:
        reap.REPO = saved
    if rc != 0 or "kept workspace" not in out:
        fail(f"`lanes.py reseed` did not report per set: {rc!r} {out}")


def copy_tools(repo):
    """The real tools, committed into a case's repo: the hooks run the checkout's own lanes.py."""
    dest = os.path.join(repo, ".claude", "tools")
    os.makedirs(dest)
    for name in os.listdir(TOOLS):
        if name.endswith(".py") and not name.endswith("_test.py"):
            shutil.copy2(os.path.join(TOOLS, name), dest)
    git("add", "-A", cwd=repo)
    git("commit", "-q", "-m", "chore(x): tools", cwd=repo)


def stamp_as_declared(root, set_name):
    """Record the seed as built from the DECLARED argv: the hooks run the copied lanes.py, whose
    STEPS are the real ones, while the suite builds its one cheap step. Without this the hook
    reads the seed stale by argv and rebuilds it with the real steps."""
    seed = lanes.seed_path(root, set_name)
    stamp = lanes.read_stamp(seed)
    stamp["step_inputs_sha256"] = {n: lanes.step_input_shas(set_name, a)
                                   for n, a in DECLARED_STEPS[set_name]}
    with open(os.path.join(seed, lanes.STAMP), "w", encoding="utf-8") as fh:
        json.dump(stamp, fh)


def git_out(*a, cwd):
    p = subprocess.run(["git", *a], cwd=cwd, capture_output=True, text=True)
    return p.returncode, p.stdout + p.stderr


def merge_into_a_lane_reseeds_it_by_itself():
    """DL-591 item 1, held end to end: `new` installs the after-merge hooks, and a plain
    `git merge main` into a lane whose lock moved swaps its build dir for the refreshed seed with
    nobody running `reseed`. A merge stopped on a conflict and finished by `git commit` does the
    same through post-commit."""
    repo, root = make_case("hooked")
    copy_tools(repo)
    lanes.refresh(repo, ["workspace"], root)
    lane, targets = new(repo, "hooked", ["workspace"], root, pnpm=False)
    problems = lanes.hooks_problems(repo)
    if problems:
        return fail(f"`new` left the after-merge hooks out: {problems}")
    target = targets["workspace"]
    git("config", "user.email", "t@t", cwd=lane)
    git("config", "user.name", "t", cwd=lane)

    mark = sentinel(target)
    move_mains_lock(repo)
    # In-process, under the suite's one cheap step; the hook's lanes.py would build the real ones.
    lanes.refresh(repo, ["workspace"], root)
    stamp_as_declared(root, "workspace")
    rc, out = git_out("merge", "--no-ff", "main", "-m", "merge: main", cwd=lane)
    seed = lanes.read_stamp(lanes.seed_path(root, "workspace"))
    if rc or os.path.exists(mark) or not lanes._same_seed(lanes.read_stamp(target), seed):
        fail(f"`git merge main` after main's lock moved left the lane's build dir unreseeded "
             f"(exit {rc}):\n{out[-1500:]}")

    mark = sentinel(target)
    write(f"{lane}/util/src/lib.rs", "pub fn v() -> u32 { 40 }\n")
    git("commit", "-q", "-am", "feat(x): lane's own", cwd=lane)
    move_mains_lock(repo, 'ryu = "=1.0.20"', "ryu::Buffer::new().format(1.5f64).len() as u32")
    lanes.refresh(repo, ["workspace"], root)
    stamp_as_declared(root, "workspace")
    rc, _ = git_out("merge", "--no-ff", "main", "-m", "merge: main", cwd=lane)
    if rc == 0:
        return fail("the conflict case merged cleanly; it proves nothing about post-commit")
    if not os.path.isfile(mark):
        fail("a merge stopped on a conflict already reseeded, before its commit")
    write(f"{lane}/util/src/lib.rs", "pub fn v() -> u32 { 41 }\n")
    git("add", "util/src/lib.rs", cwd=lane)
    rc, out = git_out("commit", "--no-edit", cwd=lane)
    seed = lanes.read_stamp(lanes.seed_path(root, "workspace"))
    if rc or os.path.exists(mark) or not lanes._same_seed(lanes.read_stamp(target), seed):
        fail(f"a conflicted merge finished by `git commit` left the build dir unreseeded "
             f"(exit {rc}):\n{out[-1500:]}")


def after_merge_refreshes_a_stale_seed_then_reseeds():
    """DL-591 item 2: the merge that brings a moved lock into a lane refreshes the stale seed
    itself, then reseeds; with nothing moved it touches nothing; a checkout that is no lane (main)
    has no build dir here and is left alone."""
    repo, root = make_case("aftermerge")
    lanes.refresh(repo, ["workspace"], root)
    lane, targets = new(repo, "aftermerge", ["workspace"], root, pnpm=False)
    target = targets["workspace"]
    mark = sentinel(target)
    got = lanes.after_merge(repo, lane, root)
    if got != {"workspace": ("current", "matches the lane's checkout")} or not os.path.isfile(mark):
        fail(f"after-merge with nothing moved did more than nothing: {got}")
    if lanes.after_merge(repo, repo, root) != {}:
        fail("after-merge acted on the main checkout, which owns no lane build dir")
    move_mains_lock(repo)
    merge_main_into(lane, "merge: main")
    got = lanes.after_merge(repo, lane, root)
    if lanes.seed_status(root, "workspace", repo)[0] != "fresh":
        fail("after-merge left main's moved lock with a stale seed")
    if got.get("workspace", ("",))[0] != "reseeded" or os.path.exists(mark):
        fail(f"after-merge did not reseed the moved lane: {got}")


def constitution_install_answers_its_own_yes_where_a_document_is_declared():
    """The Rust verb does the install; lanes.py only calls it, in the checkout's own build dir,
    answering its yes (a lane is the agents' own), and only where the checkout declares one."""
    from unittest.mock import patch
    box = tempfile.mkdtemp(dir=BOX, prefix="consti-")
    calls = []

    def fake(argv, cwd, env=None, log=None, stdin=None):
        calls.append((argv, cwd, (env or {}).get("CARGO_TARGET_DIR"), stdin))
        return 0.0

    with patch.object(lanes, "_run", fake):
        lanes.install_constitution(box, "/t")
        if calls:
            fail(f"a checkout declaring no constitution was installed: {calls}")
        write(f"{box}/constitutions/hylla.json", "{}")
        lanes.install_constitution(box, "/t")
    want = [(["cargo", "xtask", "constitution", "install", "--root", box], box, "/t", "yes\n")]
    if calls != want:
        fail(f"the install call was {calls}, not {want}")


def new_and_after_merge_install_the_constitution():
    """A minted lane is installed before anyone launches in it, and a merge into it installs
    again, so the hook never finds an install older than the document."""
    from unittest.mock import patch
    repo, root = make_case("consti-wire")
    lanes.refresh(repo, ["workspace"], root)
    seen = []
    with patch.object(lanes, "install_constitution", lambda c, t: seen.append((c, t))):
        lane, targets = new(repo, "consti-wire", ["workspace"], root, pnpm=False)
        lanes.after_merge(repo, lane, root)
        lanes.after_merge(repo, repo, root)
    want = [(lane, targets["workspace"])] * 2
    if seen != want:
        fail(f"new then after-merge installed {seen}, not {want} (main, owning no lane dir, never)")


def a_merge_on_main_names_the_constitution_install():
    """A merge into a checkout with no lane dir (main) builds nothing from the hook, so it says
    the install may be stale and names the command; with no document it says nothing."""
    import contextlib
    import io
    from unittest.mock import patch
    repo, root = make_case("consti-main")
    calls = []
    for declared in (False, True):
        if declared:
            write(f"{repo}/{lanes.CONSTITUTION}", "{}\n")
        out = io.StringIO()
        with patch.object(lanes, "install_constitution", lambda c, t: calls.append(c)), \
                contextlib.redirect_stdout(out):
            lanes.after_merge(repo, repo, root)
        lines = [ln for ln in out.getvalue().splitlines() if "constitution" in ln]
        want = 1 if declared else 0
        if len(lines) != want:
            fail(f"after a merge on main (document declared: {declared}) the constitution lines "
                 f"were {lines}, not {want}")
        if declared and lines and not (
                "may be stale" in lines[0]
                and f"cargo xtask constitution install --root {repo}" in lines[0]):
            fail(f"the line on main does not say it may be stale and name the command: {lines[0]}")
    if calls:
        fail(f"a merge on main built an install from the hook: {calls}")


def a_refused_after_merge_is_finished_by_the_next_lane_command():
    """A merge that lands while cargo builds in the lane leaves the after-merge refused. The next
    `lanes.py` command on that lane finishes the owed reseed before it does its own work, and while
    the build still runs it refuses naming the debt. A lane whose state differs only by its own
    change, with no refused merge behind it, is left alone."""
    repo, root = make_case("owed")
    lanes.refresh(repo, ["workspace"], root)
    lane, targets = new(repo, "owed", ["workspace"], root, pnpm=False)
    target = targets["workspace"]
    mark = sentinel(target)
    saved = reap.REPO
    reap.REPO = repo
    try:
        rc, _ = cli(["env", "owed"])
        if rc != 0 or not os.path.isfile(mark):
            fail(f"`env` on a lane that owes nothing touched its dir ({rc!r})")
        move_mains_lock(repo)
        lanes.refresh(repo, ["workspace"], root)
        merge_main_into(lane, "merge: main")
        lock = os.path.join(target, "debug", ".cargo-lock")
        write(lock, "")
        fh = open(lock, "a")
        fcntl.flock(fh, fcntl.LOCK_EX)
        try:
            _, err = attempt(lambda: lanes.after_merge(repo, lane, root))
            if not isinstance(err, lanes.LaneError) or not os.path.isfile(mark):
                return fail(f"control: after-merge under a held cargo lock did not refuse ({err!r})")
            rc, out = cli(["env", "owed"])
            if not isinstance(rc, lanes.LaneError) or "owes" not in str(rc) \
                    or not os.path.isfile(mark):
                fail(f"`env` while the build still ran did not refuse naming the owed reseed: "
                     f"{rc!r} {out}")
        finally:
            fcntl.flock(fh, fcntl.LOCK_UN)
            fh.close()
        rc, out = cli(["env", "owed"])
        seed = lanes.read_stamp(lanes.seed_path(root, "workspace"))
        if rc != 0 or os.path.exists(mark) or not lanes._same_seed(lanes.read_stamp(target), seed):
            fail(f"`env` after the build ended did not finish the owed reseed: {rc!r} {out}")
        if not out.startswith("export "):
            fail(f"`env` printed more than its env line on stdout: {out!r}")

        mark = sentinel(target)
        write(f"{lane}/app/Cargo.toml", '[package]\nname = "app"\nversion = "0.0.0"\n'
              f'edition = "2021"\n[dependencies]\ncfg-if = "{CFG_IF}"\n'
              'util = { path = "../util" }\nryu = "=1.0.20"\n')
        subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=lane, check=True,
                       capture_output=True)
        move_mains_lock(repo, 'ryu = "=1.0.20"', "ryu::Buffer::new().format(1.5f64).len() as u32")
        rc, _ = cli(["env", "owed"])
        if rc != 0 or not os.path.isfile(mark) \
                or lanes.seed_status(root, "workspace", repo)[0] != "stale":
            fail(f"`env` acted on a lane that owed nothing: {rc!r}")
    finally:
        reap.REPO = saved


def hooks_keep_what_others_wrote():
    """Our blocks go in at the top of a hook other tools also own, replace their own older copies,
    never duplicate, and refuse a hook with no #! line. graphify's own blocks are the one thing
    taken out, since ours replace them, and `hooks check` names one left in."""
    repo, _ = make_case("hookshape")
    hooks = lanes.hooks_dir(repo)
    path = os.path.join(hooks, "post-commit")
    other = "# other-tool-start\nexit 0\n# other-tool-end\n"
    graphify = "# graphify-hook-start\necho graphify rebuild\n# graphify-hook-end\n"
    write(path, "#!/bin/sh\n" + graphify + other)
    write(os.path.join(hooks, "post-checkout"),
          "#!/bin/sh\n# graphify-checkout-hook-start\necho g\n# graphify-checkout-hook-end\n")
    lanes.install_hooks(repo)
    lanes.install_hooks(repo)
    with open(path) as fh:
        text = fh.read()
    for mark in (lanes.HOOK_MARK, lanes.LEASE_MARK, lanes.GRAPH_MARK):
        if text.count(f"# {mark}-start") != 1:
            fail(f"post-commit holds the {mark} block {text.count(f'# {mark}-start')} times:\n{text}")
        elif text.index(f"# {mark}-start") > text.index("exit 0"):
            fail(f"the {mark} block sits after another tool's early exit, which would skip it")
    if other not in text:
        fail(f"reinstall lost another tool's block:\n{text}")
    for name in ("post-commit", "post-checkout"):
        with open(os.path.join(hooks, name)) as fh:
            if "graphify-" in fh.read().replace(lanes.GRAPH_MARK, ""):
                fail(f"install left graphify's own block in {name}")
    for name in ("post-merge", "post-rewrite", "post-checkout"):
        with open(os.path.join(hooks, name)) as fh:
            if f"# {lanes.GRAPH_MARK}-start" not in fh.read():
                fail(f"{name} has no graph rebuild block")
    if lanes.hooks_problems(repo):
        fail(f"installed hooks still report problems: {lanes.hooks_problems(repo)}")
    # A bare `python3` can be macOS's 3.9, where every block fails on import.
    for name in lanes._hook_names():
        with open(os.path.join(hooks, name)) as fh:
            body = fh.read()
        if "&& python3 -B" in body or "{ python3 -B" in body:
            fail(f"{name} runs a bare python3, which may be too old for the tools:\n{body}")
        if sys.executable not in body:
            fail(f"{name} does not run the installing interpreter {sys.executable}:\n{body}")
    # graphify's block put back, as `graphify hook install` would: check names it.
    with open(path, "a") as fh:
        fh.write(graphify)
    problems = lanes.hooks_problems(repo)
    if not any("graphify" in p and "post-commit" in p for p in problems):
        fail(f"hooks check passed with graphify's own block back in post-commit: {problems}")
    saved, reap.REPO = reap.REPO, repo
    try:
        rc, out = cli(["hooks", "check"])
    finally:
        reap.REPO = saved
    if rc != 1 or "graphify" not in out:
        fail(f"`lanes.py hooks check` did not fail naming graphify's block: {rc!r} {out}")
    write(path, "echo no shebang\n")
    _, err = attempt(lambda: lanes.install_hooks(repo))
    if not isinstance(err, lanes.LaneError):
        fail(f"a hook with no #! line was edited ({err!r})")


def new_refuses_over_unaccounted_work():
    """`new` refuses while a lane holds unmerged commits with no standing lease or keep, naming it
    and every way out, before any write; a card is required; keep and renew each end it."""
    import worktrees
    repo, root = make_case("unlanded")
    _, err = attempt(lambda: lanes.new(repo, "nocard", [], root, pnpm=False, owner=os.getpid()))
    if not isinstance(err, lanes.LaneError) or "--card" not in str(err) \
            or os.path.lexists(lanes._lane_path(repo, "nocard")):
        fail(f"new minted a lane with no card ({err!r})")
    first, _ = new(repo, "first", [], root, pnpm=False, card="card-1")
    git("config", "user.email", "t@t", cwd=first)
    git("config", "user.name", "t", cwd=first)
    write(f"{first}/util/src/lib.rs", "pub fn v() -> u32 { 9 }\n")
    git("commit", "-q", "-am", "feat(x): first's work", cwd=first)
    second, _ = new(repo, "second", [], root, pnpm=False)
    if not os.path.isdir(second):
        fail("control: a lane under a standing lease blocked the next mint")
    import time as _time
    worktrees.renew(repo, "first", now=_time.time() - 48 * 3600)
    _, err = attempt(lambda: new(repo, "third", ["workspace"], root, pnpm=False))
    text = str(err)
    if not isinstance(err, lanes.LaneError):
        return fail(f"new minted over an unaccounted lane ({err!r})")
    for want in ("work/first", "1 commit(s) not in main", "card card-1", "land.py first -m",
                 "land.py first --discard", "lanes.py keep first", "lanes.py renew first"):
        if want not in text:
            fail(f"the refusal does not say {want!r}:\n{text}")
    if os.path.lexists(lanes._lane_path(repo, "third")) \
            or os.path.lexists(lanes.lane_target(root, "third", "workspace")) \
            or git("branch", "--list", "work/third", cwd=repo).strip():
        fail("a refused mint left a worktree, branch or build dir")
    saved, reap.REPO = reap.REPO, repo
    try:
        rc, out = cli(["keep", "first", "--card", "card-k", "--ruling", "DL-523 item 2"])
        if rc != 0 or "kept work/first until" not in out:
            fail(f"`lanes.py keep` did not keep the lane: {rc!r} {out}")
        third, _ = new(repo, "third", [], root, pnpm=False)
        if not os.path.isdir(third):
            fail("a kept lane still blocked the next mint")
        worktrees.forget(repo, "first")
        rc, _ = cli(["renew", "first"])
        if not isinstance(rc, worktrees.WorktreeError) or "--card" not in str(rc):
            fail(f"`renew` of a lane with no card did not ask for one ({rc!r})")
        rc, out = cli(["renew", "first", "--card", "card-r"])
        if rc != 0 or "leased work/first until" not in out:
            fail(f"`lanes.py renew --card` did not lease the lane: {rc!r} {out}")
        if worktrees.unaccounted(repo):
            fail(f"after keep and renew a lane is still unaccounted: {worktrees.unaccounted(repo)}")
        # `env` renews the lease of the lane it is asked about.
        worktrees.renew(repo, "first", now=_time.time() - 48 * 3600)
        rc, _ = cli(["env", "first"])
        if rc != 0 or worktrees.unaccounted(repo):
            fail(f"`env first` did not renew the lane's lease ({rc!r})")
    finally:
        reap.REPO = saved


def cli_exit(argv):
    """(exit code, SystemExit or error raised, stdout, stderr) of `lanes.main(argv)`. An argparse
    refusal (an unknown verb or flag) is a SystemExit, which `cli` would let end the whole run."""
    out, err = io.StringIO(), io.StringIO()
    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
        try:
            rc = lanes.main(argv)
        except SystemExit as e:
            rc = e
        except Exception as e:  # noqa: BLE001 - the case asserts on it
            rc = e
    return rc, out.getvalue(), err.getvalue()


def commit_at(lane, name, stamp):
    """One commit in `lane` dated `stamp`, so lanes order by their last commit as a case needs.
    No hooks: a lease hook would renew a lease the case lapses on purpose."""
    git("config", "user.email", "t@t", cwd=lane)
    git("config", "user.name", "t", cwd=lane)
    write(f"{lane}/notes/{name}.txt", f"{name}\n")
    git("add", "-A", cwd=lane)
    date = f"@{int(stamp)} +0000"
    p = subprocess.run(["git", "-c", "core.hooksPath=/dev/null", "commit", "-q", "-m",
                        f"feat(x): {name}"], cwd=lane, capture_output=True, text=True,
                       env={**os.environ, "GIT_AUTHOR_DATE": date, "GIT_COMMITTER_DATE": date})
    if p.returncode:
        raise AssertionError(f"commit in {lane}: {p.stderr}")


def left_nothing(repo, root, job):
    """Why a refused mint of `job` still left something, or None."""
    import worktrees
    if os.path.lexists(lanes._lane_path(repo, job)):
        return "a worktree"
    if os.path.lexists(lanes.lane_target(root, job, "workspace")):
        return "a build dir"
    if git("branch", "--list", worktrees.BRANCH_PREFIX + job, cwd=repo).strip():
        return "a branch"
    if job in worktrees.lane_config(repo):
        return "a recorded disposition"
    return None


def new_refuses_at_the_declared_lane_cap():
    """At the declared cap `new` refuses, naming the cap, the live count and the oldest live lanes
    first as the ones to land, and leaves nothing behind; a raised cap mints."""
    repo, root = make_case("lanecap")
    rc, out, err = cli_exit(["queue", "--lane-cap", "2", "--lane-cap-floor", "1"])
    if rc != 0:
        return fail(f"`lanes.py queue --lane-cap 2 --lane-cap-floor 1` did not declare the cap: "
                    f"{rc!r} {err[-300:]}")
    now = time.time()
    older, _ = new(repo, "capolder", [], root, pnpm=False)
    commit_at(older, "capolder", now - 3 * 86400)
    newer, _ = new(repo, "capnewer", [], root, pnpm=False)
    commit_at(newer, "capnewer", now - 3600)
    _, err = attempt(lambda: new(repo, "capthird", [], root, pnpm=False))
    text = str(err)
    if not isinstance(err, lanes.LaneError):
        fail(f"new minted a third lane at a declared cap of 2 ({err!r})")
    else:
        for want in ("cap 2", "2 live", "capolder", "capnewer"):
            if want not in text:
                fail(f"the cap refusal does not say {want!r}:\n{text}")
        if "capolder" in text and "capnewer" in text \
                and text.index("capolder") > text.index("capnewer"):
            fail(f"the cap refusal does not name the oldest live lane first:\n{text}")
    what = left_nothing(repo, root, "capthird")
    if what:
        fail(f"a mint refused at the cap left {what}")
    rc, _, err = cli_exit(["queue", "--lane-cap", "3"])
    if rc != 0:
        return fail(f"`lanes.py queue --lane-cap 3` did not raise the cap: {rc!r} {err[-300:]}")
    third, err = attempt(lambda: new(repo, "capthird", [], root, pnpm=False))
    if err is not None or not os.path.isdir(third[0]):
        fail(f"control: a raised cap of 3 did not mint the third lane ({err!r})")


def lane_cap_undeclared_refuses_new_naming_the_setter():
    """No cap file is no cap: `new` refuses, naming the setter, and mints once it is declared."""
    repo, root = make_case("capunset")
    os.unlink(os.path.join(root, LANE_CAP_FILE))
    _, err = attempt(lambda: new(repo, "capunset", [], root, pnpm=False))
    if not isinstance(err, lanes.LaneError) or "lanes.py queue --lane-cap" not in str(err):
        fail(f"new with no declared lane cap did not refuse naming `lanes.py queue --lane-cap` "
             f"({err!r})")
    what = left_nothing(repo, root, "capunset")
    if what:
        fail(f"a mint refused for an undeclared cap left {what}")
    rc, _, stderr = cli_exit(["queue", "--lane-cap", "2", "--lane-cap-floor", "1"])
    if rc != 0:
        return fail(f"`lanes.py queue --lane-cap 2 --lane-cap-floor 1` refused: {rc!r} "
                    f"{stderr[-300:]}")
    if not os.path.isfile(os.path.join(root, LANE_CAP_FILE)):
        return fail(f"the setter wrote no {LANE_CAP_FILE}")
    lane, err = attempt(lambda: new(repo, "capunset", [], root, pnpm=False))
    if err is not None:
        fail(f"control: new refused once the cap was declared ({err!r})")


def lane_cap_rejects_bad_values_and_round_trips():
    """The setter takes only positive integers with floor <= cap; a bad file refuses `new` naming
    it; a good value reads back exactly and shows in `queue`; the run policy and run queue files
    are never touched."""
    repo, root = make_case("capvalues")
    rc, _, stderr = cli_exit(["queue"])
    if rc != 0:
        return fail(f"control: `lanes.py queue` failed on a fresh root: {rc!r} {stderr[-300:]}")
    kept_files = {}
    for name in (lanes.QUEUE_POLICY, lanes.QUEUE_STATE):
        with open(os.path.join(root, name), "rb") as fh:
            kept_files[name] = fh.read()
    rc, out, stderr = cli_exit(["queue", "--lane-cap", "4", "--lane-cap-floor", "2"])
    if rc != 0:
        return fail(f"`lanes.py queue --lane-cap 4 --lane-cap-floor 2` refused: {rc!r} "
                    f"{stderr[-300:]}")
    if read_lane_cap(root) != {"lane_cap": 4, "lane_cap_floor": 2}:
        fail(f"the cap did not read back as declared: {read_lane_cap(root)}")
    shown = [line for line in out.splitlines() if line.startswith("queue lane cap:")]
    if len(shown) != 1 or "4" not in shown[0] or "2" not in shown[0]:
        fail(f"`lanes.py queue` did not show one `queue lane cap:` line with 4 and 2:\n{out}")
    for argv in (["--lane-cap", "3"], ["--lane-cap-floor", "3"]):
        rc, _, stderr = cli_exit(["queue", *argv])
        if rc != 0:
            fail(f"`lanes.py queue {' '.join(argv)}` refused: {rc!r} {stderr[-300:]}")
    if read_lane_cap(root) != {"lane_cap": 3, "lane_cap_floor": 3}:
        fail(f"one flag at a time did not keep the other value: {read_lane_cap(root)}")
    with open(os.path.join(root, LANE_CAP_FILE), "rb") as fh:
        good = fh.read()
    for argv in (["--lane-cap", "0"], ["--lane-cap", "-1"], ["--lane-cap", "1.5"],
                 ["--lane-cap", "true"], ["--lane-cap", "two"], ["--lane-cap-floor", "0"],
                 ["--lane-cap-floor", "4"], ["--lane-cap", "2"],
                 ["--lane-cap", "2", "--lane-cap-floor", "5"]):
        rc, _, _ = cli_exit(["queue", *argv])
        with open(os.path.join(root, LANE_CAP_FILE), "rb") as fh:
            now_bytes = fh.read()
        if rc == 0 or now_bytes != good:
            fail(f"`lanes.py queue {' '.join(argv)}` was taken ({rc!r}, file now {now_bytes!r})")
        # A non-integer is argparse's to reject; an integer out of range is the setter's, and its
        # refusal must name the file so the user knows which declaration was refused.
        if argv[1] not in ("1.5", "true", "two") \
                and (not isinstance(rc, lanes.LaneError) or LANE_CAP_FILE not in str(rc)):
            fail(f"`lanes.py queue {' '.join(argv)}` was not refused naming {LANE_CAP_FILE} "
                 f"({rc!r})")
    for name, before in kept_files.items():
        with open(os.path.join(root, name), "rb") as fh:
            if fh.read() != before:
                fail(f"setting the lane cap rewrote {name}")
    for bad in ({"lane_cap": 0, "lane_cap_floor": 1}, {"lane_cap": -1, "lane_cap_floor": 1},
                {"lane_cap": 1.5, "lane_cap_floor": 1}, {"lane_cap": True, "lane_cap_floor": 1},
                {"lane_cap": "2", "lane_cap_floor": 1}, {"lane_cap": 2, "lane_cap_floor": 0},
                {"lane_cap": 2, "lane_cap_floor": 3}, {"lane_cap": 2},
                {"lane_cap": 2, "lane_cap_floor": 1, "extra": 1}, [2, 1], "garbled{"):
        write(os.path.join(root, LANE_CAP_FILE), bad if isinstance(bad, str) else json.dumps(bad))
        _, err = attempt(lambda: new(repo, "capbad", [], root, pnpm=False))
        if not isinstance(err, lanes.LaneError) or LANE_CAP_FILE not in str(err):
            fail(f"new took the cap file {bad!r} without refusing naming {LANE_CAP_FILE} "
                 f"({err!r})")
        what = left_nothing(repo, root, "capbad")
        if what:
            fail(f"a mint refused for the cap file {bad!r} left {what}")
            break


def kept_and_merged_unleased_lanes_do_not_count_toward_the_cap():
    """A live lane is registered, unmerged or on a live lease, and not kept. A kept lane and a
    merged lane whose lease lapsed are not counted; a fresh leased lane with no commits is."""
    import worktrees
    repo, root = make_case("capcount")
    declare_lane_cap(root, 2, 1)
    now = time.time()
    kept, _ = new(repo, "capkept", [], root, pnpm=False)
    commit_at(kept, "capkept", now - 2 * 86400)
    worktrees.keep(repo, "capkept", "card-k", "DL-1 item 1")
    merged, _ = new(repo, "capmerged", [], root, pnpm=False)
    commit_at(merged, "capmerged", now - 86400)
    git("-c", "core.hooksPath=/dev/null", "merge", "--no-ff", "-q", "work/capmerged",
        "-m", "merge: capmerged", cwd=repo)
    worktrees.renew(repo, "capmerged", now=now - 48 * 3600)
    fresh, err = attempt(lambda: new(repo, "capfresh", [], root, pnpm=False))
    if err is not None:
        return fail(f"a kept lane or a merged lane with a lapsed lease counted toward a cap of 2 "
                    f"({err!r})")
    fourth, err = attempt(lambda: new(repo, "capfourth", [], root, pnpm=False))
    if err is not None:
        return fail(f"with one live lane under a cap of 2 the next mint refused ({err!r})")
    _, err = attempt(lambda: new(repo, "capfifth", [], root, pnpm=False))
    text = str(err)
    if not isinstance(err, lanes.LaneError):
        return fail(f"a fresh leased lane with no commits did not count: a third live lane "
                    f"minted at a cap of 2 ({err!r})")
    if "2 live" not in text or "capfresh" not in text:
        fail(f"the refusal does not count the fresh leased lane as live:\n{text}")
    for absent in ("capkept", "capmerged"):
        if absent in text:
            fail(f"the refusal names {absent}, which does not count:\n{text}")
    what = left_nothing(repo, root, "capfifth")
    if what:
        fail(f"a mint refused at the cap left {what}")


def cap_is_rechecked_under_the_worktrees_lock():
    """Two mints at cap-1: exactly one mints. `new` takes the worktrees lock twice; the first mint
    is held between the two sections while the second mints to the end. Only a count taken in the
    section that adds the worktree sees the second lane; a count taken earlier lets both through."""
    import threading
    repo, root = make_case("caprace")
    declare_lane_cap(root, 2, 1)
    new(repo, "racebase", [], root, pnpm=False)
    paused, resume = threading.Event(), threading.Event()
    real_install_hooks = lanes.install_hooks
    got = {}

    # `install_hooks` runs after the first lock section and before the second, holding no lock,
    # so the held mint has passed any early count but not yet the one that must refuse it.
    def held(*args, **kw):
        if threading.current_thread() is first:
            paused.set()
            resume.wait(60)
        return real_install_hooks(*args, **kw)

    def mint(job):
        got[job] = attempt(lambda: new(repo, job, [], root, pnpm=False))

    first = threading.Thread(target=mint, args=("racefirst",))
    lanes.install_hooks = held
    try:
        first.start()
        if not paused.wait(30):
            got["racesecond"] = (None, AssertionError("the first mint never passed its first lock"))
        else:
            mint("racesecond")
        resume.set()
        first.join(120)
    finally:
        resume.set()
        lanes.install_hooks = real_install_hooks
    if first.is_alive():
        return fail("the held mint did not finish")
    minted = [job for job in ("racefirst", "racesecond")
              if os.path.isdir(lanes._lane_path(repo, job))]
    if minted != ["racesecond"]:
        fail(f"two mints at cap-1 minted {minted}, not exactly the unheld one: {got}")
    err = got.get("racefirst", (None, None))[1]
    if not isinstance(err, lanes.LaneError) or "cap 2" not in str(err):
        fail(f"the held mint was not refused at the cap in the worktree-adding lock ({err!r})")
    what = left_nothing(repo, root, "racefirst")
    if what:
        fail(f"the held mint refused at the cap left {what}")


def foreign_new_is_not_capped():
    """Another repository's lane is outside the cap: with this repository at its cap, `new` here
    refuses and a foreign lane still mints."""
    bage, home, root = make_foreign_case("capforeign")
    declare_lane_cap(root, 1, 1)
    new(home, "caphome", [], root, pnpm=False)
    _, err = attempt(lambda: new(home, "caphome2", [], root, pnpm=False))
    if not isinstance(err, lanes.LaneError):
        fail(f"control: a home lane minted over a cap of 1 ({err!r})")
    lane, err = attempt(lambda: lanes.new_foreign(bage, "capforeign", root=root,
                                                  owner=os.getpid(), home=home,
                                                  card="test-card"))
    if err is not None:
        fail(f"a foreign lane was refused by this repository's cap ({err!r})")


def note_records_owner_and_next_and_new_owner_flag_records_owner():
    """`new --owner <session>` records the lane's owner; `note` records or replaces its owner and
    next step, each flag alone leaving the other as it was."""
    import worktrees
    repo, root = make_case("capnote")
    saved, reap.REPO = reap.REPO, repo
    try:
        rc, out, err = cli_exit(["--repo", repo, "new", "noted", "--docs", "--card", "test-card",
                                 "--owner-pid", str(os.getpid()), "--owner", "orch"])
        if rc != 0:
            return fail(f"`lanes.py new --owner orch` refused: {rc!r} {err[-300:]}")
        conf = worktrees.lane_config(repo).get("noted", {})
        if conf.get("owner") != "orch":
            fail(f"`new --owner orch` did not record lane.noted.owner: {conf}")
        if conf.get("card") != "test-card":
            fail(f"`new --owner` lost the card the mint records: {conf}")
        steps = ((["--next", "land after the review"], {"owner": "orch",
                                                        "next": "land after the review"}),
                 (["--owner", "b-d1"], {"owner": "b-d1", "next": "land after the review"}),
                 (["--owner", "orch", "--next", "rebase on main"],
                  {"owner": "orch", "next": "rebase on main"}))
        for argv, want in steps:
            rc, _, err = cli_exit(["--repo", repo, "note", "noted", *argv])
            if rc != 0:
                fail(f"`lanes.py note noted {' '.join(argv)}` refused: {rc!r} {err[-300:]}")
                continue
            conf = worktrees.lane_config(repo).get("noted", {})
            got = {k: conf.get(k) for k in want}
            if got != want:
                fail(f"`note noted {' '.join(argv)}` recorded {got}, not {want}")
    finally:
        reap.REPO = saved


def board_lane_blocks(text, jobs):
    """{job: its lines}, in the order printed: a lane's block starts at the first line naming it
    and ends where another lane's starts or at a cap or kept line that names no lane."""
    blocks, current = {}, None
    for line in text.splitlines():
        named = [job for job in jobs if re.search(rf"\b{re.escape(job)}\b", line)]
        if not named and ("of cap" in line or "kept" in line.lower()):
            current = None
        elif named and named[0] not in blocks:
            current = named[0]
            blocks[current] = []
        if current is not None:
            blocks[current].append(line)
    return {job: "\n".join(lines) for job, lines in blocks.items()}


def board_lists_live_lanes_in_priority_order_with_every_field():
    """`lanes.py board` lists every live lane, highest queue priority first, then oldest last
    commit, each with its branch, card, owner, ahead and behind main, last commit age, runs
    running and waiting, and next step; "none recorded" where nothing is; a kept lane only in the
    kept count; the cap line."""
    import worktrees
    repo, root = make_case("capboard")
    declare_lane_cap(root, 5, 2)
    now = time.time()
    oldest, _ = new(repo, "boardold", [], root, pnpm=False, card="card-old")
    commit_at(oldest, "boardold", now - 3 * 86400 - 600)
    worktrees._set(repo, "boardold", "owner", "orch")
    worktrees._set(repo, "boardold", "next", "land after the review")
    urgent, _ = new(repo, "boardhot", [], root, pnpm=False, card="card-hot")
    commit_at(urgent, "boardhot", now - 2 * 3600)
    young, _ = new(repo, "boardyoung", [], root, pnpm=False, card="card-young")
    commit_at(young, "boardyoung", now - 86400 - 600)
    worktrees._set(repo, "boardyoung", "owner", "b-d1")
    worktrees._set(repo, "boardyoung", "next", "write the tests")
    kept, _ = new(repo, "boardkept", [], root, pnpm=False, card="card-kept")
    commit_at(kept, "boardkept", now - 4 * 86400)
    worktrees.keep(repo, "boardkept", "card-k", "DL-1 item 1")
    # Main moves on, so every lane is one commit behind it.
    commit_at(repo, "mainmoves", now - 60)
    permissive_guards(root)
    lanes.queue_priority("boardhot", 5, root=root, out=lambda _: None)
    identity = list(lanetest.identity(os.getpid()))
    lease = lanes.queue_slot(root, 0)
    try:
        with lanes.queue_state(root) as state:
            state["holders"].append({"pid": os.getpid(), "identity": identity, "job": "boardhot",
                                     "token": "priority-v1:boardhot", "slot": 0})
            state["waiters"].append({"pid": os.getpid(), "identity": identity, "job": "boardold",
                                     "token": "priority-v1:boardold"})
        saved, reap.REPO = reap.REPO, repo
        try:
            rc, out, err = cli_exit(["--repo", repo, "board"])
        finally:
            reap.REPO = saved
    finally:
        lease.close()
    if rc != 0:
        return fail(f"`lanes.py board` failed: {rc!r} {err[-300:]}")
    if "boardkept" in out:
        fail(f"`board` lists the kept lane as a row:\n{out}")
    kept_lines = [line for line in out.splitlines() if "kept" in line.lower()]
    if len(kept_lines) != 1 or not re.search(r"\b1\b", kept_lines[0]):
        fail(f"`board` has no single kept line counting 1:\n{out}")
    if "live 3 of cap 5 (floor 2)" not in out:
        fail(f"`board` has no cap line `live 3 of cap 5 (floor 2)`:\n{out}")
    jobs = ("boardhot", "boardold", "boardyoung")
    blocks = board_lane_blocks(out, jobs)
    order = [job for job in blocks]
    if order != list(jobs):
        fail(f"`board` orders the lanes {order}, not priority first then oldest: {list(jobs)}")
    wants = {"boardhot": ("work/boardhot", "card-hot", "ahead 1", "behind 1", "2h",
                          "running 1", "waiting 0"),
             "boardold": ("work/boardold", "card-old", "orch", "land after the review",
                          "ahead 1", "behind 1", "3d", "running 0", "waiting 1"),
             "boardyoung": ("work/boardyoung", "card-young", "b-d1", "write the tests",
                            "ahead 1", "behind 1", "24h", "running 0", "waiting 0")}
    for job, want in wants.items():
        block = blocks.get(job, "")
        for field in want:
            if field not in block:
                fail(f"`board`'s row for {job} does not say {field!r}:\n{block or out}")
    hot = blocks.get("boardhot", "")
    if hot.count("none recorded") < 2:
        fail(f"`board` does not say `none recorded` for boardhot's missing owner and next:\n{hot}")
    for job in ("boardold", "boardyoung"):
        if "none recorded" in blocks.get(job, ""):
            fail(f"`board` says `none recorded` for {job}, which records both:\n{blocks[job]}")


LANE_CAP_CASES = (new_refuses_at_the_declared_lane_cap,
                  lane_cap_undeclared_refuses_new_naming_the_setter,
                  lane_cap_rejects_bad_values_and_round_trips,
                  kept_and_merged_unleased_lanes_do_not_count_toward_the_cap,
                  cap_is_rechecked_under_the_worktrees_lock,
                  foreign_new_is_not_capped,
                  note_records_owner_and_next_and_new_owner_flag_records_owner,
                  board_lists_live_lanes_in_priority_order_with_every_field)


def hooks_lease_and_rebuild_on_commit():
    """The installed hooks, end to end with real git and real graphify: a commit in a lane renews
    its lease and rebuilds its graph in the background to the new HEAD; GRAPHIFY_SKIP_HOOK=1 (what
    land.py sets) starts no rebuild; a merge into the lane rebuilds it too."""
    import time as _time
    import worktrees
    repo, root = make_case("hookrun")
    copy_tools(repo)
    lane, _ = new(repo, "hookrun", [], root, pnpm=False)
    git("config", "user.email", "t@t", cwd=lane)
    git("config", "user.name", "t", cwd=lane)

    def fresh_within(seconds):
        deadline = _time.monotonic() + seconds
        while _time.monotonic() < deadline:
            if lanegraph.freshness(lane)[0] and not lanegraph.busy(lane):
                return True
            _time.sleep(0.5)
        return False

    saved = os.environ.pop("GRAPHIFY_SKIP_HOOK")
    try:
        os.environ["GRAPHIFY_SKIP_HOOK"] = "1"
        write(f"{lane}/util/src/skip.rs", "pub fn skipped() {}\n")
        git("add", "-A", cwd=lane)
        git("commit", "-q", "-m", "feat(x): skipped", cwd=lane)
        if fresh_within(4) or lanegraph.busy(lane):
            fail("a commit under GRAPHIFY_SKIP_HOOK=1 started a graph rebuild")
        del os.environ["GRAPHIFY_SKIP_HOOK"]
        worktrees.renew(repo, "hookrun", now=_time.time() - 48 * 3600)
        write(f"{lane}/util/src/hooked.rs", "pub fn rebuilt_by_the_hook() -> u32 { 5 }\n")
        git("add", "-A", cwd=lane)
        git("commit", "-q", "-m", "feat(x): hooked", cwd=lane)
        if worktrees.unaccounted(repo):
            fail("a commit in the lane did not renew its lease")
        if not fresh_within(240):
            fail(f"the post-commit hook did not rebuild the lane's graph to HEAD: "
                 f"{lanegraph.freshness(lane)[1]}")
        elif not any(s.endswith("util/src/hooked.rs") for s in graph_sources(lane)):
            fail("the rebuilt graph lacks the committed file")
        write(f"{repo}/util/src/frommain.rs", "pub fn from_main() {}\n")
        git("add", "-A", cwd=repo)
        git("commit", "-q", "-m", "feat(x): main moves", cwd=repo)
        git("merge", "-q", "--no-ff", "main", "-m", "merge: main", cwd=lane)
        if not fresh_within(240):
            fail(f"the post-merge hook did not rebuild the lane's graph to HEAD: "
                 f"{lanegraph.freshness(lane)[1]}")

        def builds():
            with open(lanegraph.LOG) as fh:
                return sum(f"start cwd={os.path.realpath(lane)} " in ln for ln in fh)

        # graphify leaves graph.json untouched when a commit changes no topology; one build must
        # still bring the graph to HEAD, never BG_ROUNDS of them.
        for label, rel, text in (("a function body edited in place", "util/src/hooked.rs",
                                  "pub fn rebuilt_by_the_hook() -> u32 { 6 }\n"),
                                 ("a file graphify does not index", "notes.txt", "notes\n")):
            n0 = builds()
            write(f"{lane}/{rel}", text)
            git("add", "-A", cwd=lane)
            git("commit", "-q", "-m", "chore(x): no topology change", cwd=lane)
            if not fresh_within(240):
                fail(f"after a commit changing {label} the hook never brought the graph to HEAD: "
                     f"{lanegraph.freshness(lane)[1]}")
            elif builds() - n0 != 1:
                fail(f"a commit changing {label} ran {builds() - n0} graph builds, want 1")
        # A rebase: post-checkout at its start and post-commit per pick stay out; post-rewrite
        # rebuilds once at its end, at the rebased HEAD.
        write(f"{repo}/util/src/frommain2.rs", "pub fn from_main_again() {}\n")
        git("add", "-A", cwd=repo)
        git("commit", "-q", "-m", "feat(x): main moves again", cwd=repo)
        n0 = builds()
        git("rebase", "-q", "main", cwd=lane)
        if not fresh_within(240):
            fail(f"the post-rewrite hook did not rebuild the rebased lane's graph to HEAD: "
                 f"{lanegraph.freshness(lane)[1]}")
        elif builds() - n0 != 1:
            fail(f"a rebase ran {builds() - n0} graph builds, want 1 (post-checkout mid-rebase "
                 "must start none)")
        elif not any(s.endswith("util/src/frommain2.rs") for s in graph_sources(lane)):
            fail("the graph rebuilt after the rebase lacks main's new file")
    finally:
        os.environ["GRAPHIFY_SKIP_HOOK"] = saved
        fresh_within(240)


def gate_backend_is_the_gate_maps_answer():
    """DL-440: whether a change may run on main's prebuilt binaries is the gate map's answer, on
    this checkout's real map. The desktop app compiles app/src/lib/remote/rpc-vectors.json in, so
    it is a Rust change though it sits in front-end source; the rest of that source is front end."""
    if not MAP_TARGET:
        return fail("gate_backend_is_the_gate_maps_answer needs CARGO_TARGET_DIR for the map's "
                    "xtask build, as the gate's tool-suites step passes it")
    words = "app/src/modules/notices/private-words.json"
    vectors = "app/src/lib/remote/rpc-vectors.json"
    for paths, want in (([vectors], False),
                        (["app/src/App.tsx"], True),
                        (["app/src/App.tsx", "docs/DEFERRED.md"], True),
                        (["app/src/App.tsx", vectors], False),
                        ([words], False),
                        (["app/src/lib/appStore.ts"], False)):
        got, why = lanes.map_backend(CHECKOUT, paths, MAP_TARGET)
        if got is not want:
            fail(f"the gate map's backend for {paths}: {'shared' if got else 'lane'} ({why})")
        elif not want and not any(p in why for p in paths if p != "app/src/App.tsx"):
            fail(f"a lane answer does not name the path that reaches a binary: {why}")


@contextlib.contextmanager
def real_map():
    """The toy repo has no xtask, so its lanes ask this checkout's real gate map (`lanes.MAP_AT`),
    building where the gate's tool-suites step builds it. Each case writes paths the real map
    classifies as the case means them."""
    if not MAP_TARGET:
        raise AssertionError("asking the real gate map needs CARGO_TARGET_DIR for its xtask "
                             "build, as the gate's tool-suites step passes it")
    saved = lanes.MAP_AT
    lanes.MAP_AT = (CHECKOUT, MAP_TARGET)
    try:
        yield
    finally:
        lanes.MAP_AT = saved


def app_backend_asks_the_lanes_own_map():
    """The seam under `lanes.py app`: with no MAP_AT, the map runs in the lane's own checkout and
    builds in the lane's own workspace dir. The toy lane has no xtask, so the real map_backend
    refuses, naming the target; cargo's own error shows it read the lane's config, which it finds
    only from a cwd inside the lane."""
    repo, root = make_case("seam")
    lanes.refresh(repo, ["workspace"], root)
    lane, targets = new(repo, "seam", ["workspace"], root, pnpm=False)
    write(f"{lane}/app/web/page.tsx", "export const x = 1;\n")
    write(f"{lane}/.cargo/config.toml", '[alias]\nxtask = "seam-ran-in-the-lane"\n')
    saved = reap.REPO
    reap.REPO = repo
    try:
        _, err = attempt(lambda: lanes.app_backend(repo, "seam"))
    finally:
        reap.REPO = saved
    want_dir = lanes.lane_target(reap._root(None), "seam", "workspace")
    if not isinstance(err, lanes.LaneError):
        return fail(f"app_backend on a lane with no xtask did not refuse ({err!r})")
    if "seam-ran-in-the-lane" not in str(err) or f"(target {want_dir})" not in str(err):
        fail(f"app_backend did not ask the lane's own checkout and target {want_dir}: {err}")
    if os.path.realpath(want_dir) != os.path.realpath(targets["workspace"]):
        fail(f"the map's target {want_dir} is not the lane's workspace dir {targets['workspace']}")


@real_map()
def front_end_only_reads_the_tree_against_mains_tip():
    """DL-591 item 3's selector: a lane whose tree differs from main's TIP only in front-end paths
    takes main's shared build; a Rust change anywhere, untracked or committed, or Rust main gained
    after the fork, does not; `--backend` overrides, `main` loudly."""
    repo, root = make_case("feonly")
    lanes.refresh(repo, ["workspace"], root)
    lane, _ = new(repo, "feonly", ["workspace"], root, pnpm=False)
    write(f"{lane}/app/web/page.tsx", "export const x = 1;\n")
    write(f"{lane}/docs/note.md", "note\n")
    fe, why = lanes.front_end_only(lane)
    if not fe:
        fail(f"a front-end-only lane was read as Rust: {why}")
    if lanes.app_backend(repo, "feonly")[0] is not True:
        fail("app_backend did not pick main's shared build for a front-end-only lane")
    if lanes.app_backend(repo, "feonly", "lane")[0] is not False:
        fail("--backend lane did not force the lane's own build")
    # Each a Rust change by the real map: the desktop crate, a workspace crate, and a path no rule
    # names, which selects everything.
    for rust in ("app/src-tauri/src/extra.rs", "crates/util/src/more.rs", "util/src/more.rs"):
        write(f"{lane}/{rust}", "pub fn f() {}\n")
        fe, why = lanes.front_end_only(lane)
        if fe or rust not in why:
            fail(f"an untracked {rust} was read as front end, or not named: {why}")
        os.remove(f"{lane}/{rust}")
    write(f"{repo}/util/src/lib.rs", "pub fn v() -> u32 { 9 }\n")
    git("commit", "-q", "-am", "feat(x): main's rust", cwd=repo)
    fe, why = lanes.front_end_only(lane)
    if fe or "util/src/lib.rs" not in why:
        fail(f"Rust main gained after the fork did not keep the lane off the shared build: {why}")
    shared, _ = lanes.app_backend(repo, "feonly", "main")
    if shared is not True:
        fail("--backend main did not force the shared build")


def make_desktop(repo):
    """A one-crate stand-in for app/src-tauri with its own lock, a `wdio` feature, and the
    daemon's own program as a second bin, as the real crate ships it."""
    write(f"{repo}/app/src-tauri/Cargo.toml",
          '[package]\nname = "hylla-app"\nversion = "0.0.0"\nedition = "2021"\n'
          'default-run = "hylla-app"\n[workspace]\n'
          f'[dependencies]\ncfg-if = "{CFG_IF}"\n[features]\nwdio = []\n')
    write(f"{repo}/app/src-tauri/src/main.rs",
          'fn main() { println!("{}", if cfg!(feature = "wdio") { "wdio" } else { "plain" }); }\n')
    write(f"{repo}/app/src-tauri/src/bin/hylla-sessions.rs",
          'fn main() { println!("daemon {}", if cfg!(feature = "wdio") { "wdio" } '
          'else { "plain" }); }\n')
    subprocess.run(["cargo", "generate-lockfile", "--offline", "--manifest-path",
                    "app/src-tauri/Cargo.toml"], cwd=repo, check=True, capture_output=True)
    git("add", "-A", cwd=repo)
    git("commit", "-q", "-m", "feat(x): desktop", cwd=repo)


@contextlib.contextmanager
def cheap_desktop_seed():
    saved = (lanes.STEPS.get("tauri"), lanes.PATH_BAKED["tauri"])
    lanes.STEPS["tauri"] = [("check", ["cargo", "build", "--locked", "--offline"])]
    lanes.PATH_BAKED["tauri"] = []
    try:
        yield
    finally:
        if saved[0] is None:
            lanes.STEPS.pop("tauri", None)
        else:
            lanes.STEPS["tauri"] = saved[0]
        lanes.PATH_BAKED["tauri"] = saved[1]


FAKE_PNPM = r'''
import json, os, subprocess, sys
args = sys.argv[1:]
with open(os.environ["FAKE_PNPM_LOG"], "a") as fh:
    fh.write(json.dumps({"argv": args, "cwd": os.getcwd()}) + "\n")
if args[:2] == ["tauri", "build"]:
    conf = json.load(open(args[args.index("--config") + 1]))
    os.makedirs(os.path.join(os.environ["CARGO_TARGET_DIR"], "debug", "bundle", "macos",
                             conf["productName"] + ".app"), exist_ok=True)
elif args[:2] == ["tauri", "bundle"]:
    # As tauri bundle lays a macOS app out: the main binary, then every other bin of the crate
    # (here the daemon's program), each taken from the target's debug/ by its cargo name.
    conf = json.load(open(args[args.index("--config") + 1]))
    debug = os.path.join(os.environ["CARGO_TARGET_DIR"], "debug")
    macos = os.path.join(debug, "bundle", "macos", conf["productName"] + ".app", "Contents",
                         "MacOS")
    os.makedirs(macos)
    for src, name in ((conf["mainBinaryName"], conf["mainBinaryName"]),
                      ("hylla-sessions", "hylla-sessions")):
        subprocess.run(["cp", "-p", os.path.join(debug, src), os.path.join(macos, name)],
                       check=True)
elif args == ["test:e2e"]:
    ran = subprocess.run([os.path.join(os.environ["HYLLA_E2E_PREBUILT_DIR"], "app")],
                         capture_output=True, text=True)
    open(os.environ["PROBE_OUT"], "w").write(ran.stdout)
else:
    sys.exit(f"fake pnpm: no case for {args}")
'''


@contextlib.contextmanager
def fake_pnpm(log):
    """`pnpm` on PATH as a recorder: the true boundary, an external tool whose real runs are a
    full Tauri build or a Playwright suite. Each call appends {argv, cwd} to `log`."""
    bindir = tempfile.mkdtemp(dir=BOX, prefix="fakepnpm-")
    write(os.path.join(bindir, "pnpm"), f"#!{sys.executable} -I\n{FAKE_PNPM}")
    os.chmod(os.path.join(bindir, "pnpm"), 0o755)
    saved = os.environ["PATH"], os.environ.get("FAKE_PNPM_LOG")
    os.environ["PATH"] = bindir + os.pathsep + saved[0]
    os.environ["FAKE_PNPM_LOG"] = log
    try:
        yield
    finally:
        os.environ["PATH"] = saved[0]
        if saved[1] is None:
            os.environ.pop("FAKE_PNPM_LOG", None)
        else:
            os.environ["FAKE_PNPM_LOG"] = saved[1]


FAKE_VITE = r'''
const fs = require("fs"), http = require("http");
const port = Number(process.argv[process.argv.indexOf("--port") + 1]);
http.createServer((_, res) => res.end(fs.readFileSync("dist/index.html")))
  .listen(port, "localhost");
'''


def shared_app_builds_once_per_main_commit():
    """One dev build of main's desktop app per main commit per variant, from the tauri seed, and
    never in a lane's build dir: a second ask builds nothing, a new main commit rebuilds, each
    variant keeps its own binary, and a lane's own tauri dir is untouched throughout."""
    repo, root = make_case("shared")
    make_desktop(repo)
    with cheap_desktop_seed():
        lanes.refresh(repo, ["workspace", "tauri"], root)
        lane, targets = new(repo, "sharedlane", ["workspace", "tauri"], root, pnpm=False)
        own = targets["tauri"]
        before = sorted(os.walk(own))
        target, name = lanes.shared_app(repo, False, root)
        exe = os.path.join(target, "debug", name)
        out = subprocess.run([exe], capture_output=True, text=True).stdout.strip()
        if out != "plain":
            fail(f"the plain shared binary printed {out!r}")
        first = os.stat(exe).st_mtime_ns
        lanes.shared_app(repo, False, root)
        if os.stat(exe).st_mtime_ns != first:
            fail("a second ask at the same main commit rebuilt the shared app")
        _, wname = lanes.shared_app(repo, True, root)
        if subprocess.run([os.path.join(target, "debug", wname)], capture_output=True,
                          text=True).stdout.strip() != "wdio" or \
                subprocess.run([exe], capture_output=True, text=True).stdout.strip() != "plain":
            fail("the wdio and plain variants do not each keep their own binary")
        daemons = {w: os.path.join(target, "debug", lanes.SHARED_DAEMONS[w]) for w in (False, True)}
        for w, want in ((False, "daemon plain"), (True, "daemon wdio")):
            ran = subprocess.run([daemons[w]], capture_output=True, text=True).stdout.strip() \
                if os.path.isfile(daemons[w]) else None
            if ran != want:
                fail(f"the {want.split()[1]} variant does not keep its own daemon program: {ran!r}")
        # A declared output: a missing daemon rebuilds its variant, as a missing app does.
        # By inode: the clone keeps the build's mtime, and cargo finds the app itself fresh.
        app_ino = os.stat(exe).st_ino
        os.remove(daemons[False])
        lanes.shared_app(repo, False, root)
        if not os.path.isfile(daemons[False]) or os.stat(exe).st_ino == app_ino:
            fail("a missing daemon program did not rebuild the plain variant")
        write(f"{repo}/app/src-tauri/src/main.rs", 'fn main() { println!("plain2"); }\n')
        git("commit", "-q", "-am", "feat(x): desktop moved", cwd=repo)
        lanes.shared_app(repo, False, root)
        out = subprocess.run([exe], capture_output=True, text=True).stdout.strip()
        if out != "plain2":
            fail(f"a new main commit did not rebuild the shared app: it printed {out!r}")
        if sorted(os.walk(own)) != before:
            fail("building the shared app touched a lane's own tauri build dir")


def shared_builds_asked_not_to_build_build_nothing():
    """`build=False`, what a test on the real root asks: a shared build that is current is
    returned as it is; one that is not raises SharedNotBuilt naming the product, why, and the
    seed a build would start from, stale or fresh, and nothing is built, cloned or refreshed."""
    repo, root = make_case("sharednobuild")
    make_desktop(repo)
    saved = lanes.E2E_BINS
    lanes.E2E_BINS = (("app", ["build", "-p", "app"], "debug/app"),)
    try:
        with cheap_desktop_seed():
            lanes.refresh(repo, ["workspace", "tauri"], root)
            seeds = {s: lanes.read_stamp(lanes.seed_path(root, s))["built_at"]
                     for s in ("workspace", "tauri")}
            target = lanes.shared_app_dir(root)
            _, err = attempt(lambda: lanes.shared_app(repo, True, root, build=False))
            if not isinstance(err, lanes.SharedNotBuilt) or "hylla-app-wdio is not built" not in \
                    str(err) or "fresh tauri seed" not in str(err) or os.path.isdir(target):
                fail(f"an unbuilt shared app asked not to build: {err!r}, dir made "
                     f"{os.path.isdir(target)}")
            _, err = attempt(lambda: lanes.shared_e2e(repo, root, build=False))
            if not isinstance(err, lanes.SharedNotBuilt) or "e2e-bins is not built" not in str(err) \
                    or os.path.isdir(os.path.join(root, lanes.SHARED_E2E)):
                fail(f"unbuilt shared e2e binaries asked not to build: {err!r}")
            built, name = lanes.shared_app(repo, True, root)
            exe = os.path.join(built, "debug", name)
            first = os.stat(exe).st_ino
            got, err = attempt(lambda: lanes.shared_app(repo, True, root, build=False))
            if err is not None or got != (built, name) or os.stat(exe).st_ino != first:
                fail(f"control: a current shared app asked not to build: {got} {err!r}")
            old = git("rev-parse", "main", cwd=repo).strip()
            write(f"{repo}/app/src-tauri/src/main.rs", 'fn main() { println!("moved"); }\n')
            git("commit", "-q", "-am", "feat(x): desktop moved", cwd=repo)
            _, err = attempt(lambda: lanes.shared_app(repo, True, root, build=False))
            if not isinstance(err, lanes.SharedNotBuilt) or f"is built for {old[:12]}" not in \
                    str(err) or os.stat(exe).st_ino != first:
                fail(f"a shared app main moved past, asked not to build: {err!r}")
            write(f"{repo}/app/src-tauri/Cargo.toml",
                  '[package]\nname = "hylla-app"\nversion = "0.0.0"\nedition = "2021"\n'
                  'default-run = "hylla-app"\n[workspace]\n'
                  f'[dependencies]\ncfg-if = "{CFG_IF}"\nitoa = "=1.0.18"\n[features]\nwdio = []\n')
            subprocess.run(["cargo", "generate-lockfile", "--offline", "--manifest-path",
                            "app/src-tauri/Cargo.toml"], cwd=repo, check=True, capture_output=True)
            git("commit", "-q", "-am", "build(x): desktop lock moved", cwd=repo)
            _, err = attempt(lambda: lanes.shared_app(repo, True, root, build=False))
            if not isinstance(err, lanes.SharedNotBuilt) or "tauri seed is stale" not in str(err) \
                    or "Cargo.lock" not in str(err):
                fail(f"a shared app over a stale seed, asked not to build: {err!r}")
            now = {s: lanes.read_stamp(lanes.seed_path(root, s))["built_at"] for s in seeds}
            if now != seeds or os.stat(exe).st_ino != first:
                fail(f"asking not to build rebuilt a seed or the shared app: {seeds} -> {now}")
    finally:
        lanes.E2E_BINS = saved


def shared_e2e_verb_builds_once_and_prints_the_bins():
    """`lanes.py shared-e2e [--base B]`: what a direct HYLLA_E2E_PREBUILT_DIR run uses once the
    sweep took the shared e2e dir. It builds B's binaries only when B moved or one is missing, and
    prints the dir holding them by name; a second ask builds nothing."""
    repo, root = make_case("sharede2everb")
    saved = (lanes.E2E_BINS, reap.REPO)
    # One binary of the toy workspace: the real list is three of Hylla's own, a full Rust build,
    # and e2e_bins_match_the_playwright_declaration holds its value.
    lanes.E2E_BINS = (("app", ["build", "-p", "app"], "debug/app"),)
    reap.REPO = repo
    try:
        lanes.refresh(repo, ["workspace"], root)
        rc, out = cli(["shared-e2e"])
        bins = out.strip().splitlines()[-1] if out.strip() else ""
        exe = os.path.join(bins, "app")
        if rc != 0 or bins != os.path.join(root, lanes.SHARED_E2E, "bins") or \
                not os.path.isfile(exe):
            return fail(f"`shared-e2e` did not build and print the bins dir: {rc!r} {out!r}")
        ran = subprocess.run([exe], capture_output=True, text=True).stdout.strip()
        if ran != "1":
            fail(f"the shared e2e binary printed {ran!r}, not main's 1")
        first = os.stat(exe).st_ino
        rc, out = cli(["shared-e2e"])
        if rc != 0 or os.stat(exe).st_ino != first:
            fail(f"a second `shared-e2e` at the same main commit rebuilt: {rc!r} {out!r}")
        os.remove(exe)
        rc, out = cli(["shared-e2e"])
        if rc != 0 or not os.path.isfile(exe):
            fail(f"`shared-e2e` did not rebuild a missing binary: {rc!r} {out!r}")
        git("checkout", "-q", "-b", "side", cwd=repo)
        write(f"{repo}/util/src/lib.rs", "pub fn v() -> u32 { 7 }\n")
        git("commit", "-q", "-am", "feat(x): side", cwd=repo)
        git("checkout", "-q", "main", cwd=repo)
        rc, out = cli(["shared-e2e", "--base", "side"])
        ran = subprocess.run([exe], capture_output=True, text=True).stdout.strip() \
            if os.path.isfile(exe) else None
        stamp = lanes.read_stamp_file(os.path.join(root, lanes.SHARED_E2E, lanes.SHARED_STAMP))
        if rc != 0 or ran != "7" or stamp.get("e2e-bins") != git("rev-parse", "side",
                                                                  cwd=repo).strip():
            fail(f"`shared-e2e --base side` did not build side's binaries: {rc!r} {ran!r} {stamp}")
    finally:
        lanes.E2E_BINS, reap.REPO = saved


def shared_app_verb_builds_once_and_prints_its_dir():
    """`lanes.py shared-app [--base B]`: what the gate's tool-suites step runs before the suites,
    so lanes_pair_test's shared tier has main's wdio desktop. It builds only when B moved or a
    product is missing, and prints the shared dir; a second ask builds nothing."""
    repo, root = make_case("sharedappverb")
    make_desktop(repo)
    saved = reap.REPO
    reap.REPO = repo
    try:
        with cheap_desktop_seed(), fake_pnpm(os.path.join(BOX, f"pnpm-verb-{os.getpid()}.jsonl")):
            lanes.refresh(repo, ["tauri"], root)
            rc, out = cli(["shared-app"])
            target = out.strip().splitlines()[-1] if out.strip() else ""
            exe = os.path.join(target, "debug", lanes.SHARED_VARIANTS[True][0])
            if rc != 0 or target != lanes.shared_app_dir(root) or not os.path.isfile(exe):
                return fail(f"`shared-app` did not build and print the shared dir: {rc!r} {out!r}")
            first = os.stat(exe).st_ino
            rc, out = cli(["shared-app"])
            if rc != 0 or os.stat(exe).st_ino != first:
                fail(f"a second `shared-app` at the same main commit rebuilt: {rc!r} {out!r}")
            if lanes.shared_app(repo, True, root, build=False)[0] != target:
                fail("after `shared-app`, the shared tier's own read still finds it not built")
    finally:
        reap.REPO = saved


def shared_bundle_carries_its_variants_daemon():
    """A bundle of the shared build carries the daemon program of its own variant, never cargo's
    one uplifted `debug/hylla-sessions`, which holds whichever variant built last."""
    repo, root = make_case("sharedbundle")
    make_desktop(repo)
    with cheap_desktop_seed(), fake_pnpm(os.path.join(BOX, f"pnpm-bundle-{os.getpid()}.jsonl")):
        lanes.refresh(repo, ["tauri"], root)
        target, wname = lanes.shared_app(repo, True, root)
        lanes.shared_app(repo, False, root)
        work = tempfile.mkdtemp(dir=BOX, prefix="bundle-")
        conf = {"identifier": "app.hylla.test.x", "productName": "Hylla Test x"}
        app = lanes.bundle_shared(repo, target, wname, os.path.join(work, "tauri.json"), conf,
                                  True, work)
        macos = os.path.join(app, "Contents", "MacOS")
        ran = {n: subprocess.run([os.path.join(macos, n)], capture_output=True,
                                 text=True).stdout.strip() for n in (wname, "hylla-sessions")}
        if ran != {wname: "wdio", "hylla-sessions": "daemon wdio"}:
            fail(f"the wdio bundle does not carry the wdio app and its own daemon: {ran}")


def shared_realapp_refuses_malformed_inventory():
    good = {"ignored": True, "filter-match": {"status": "matches"}}
    bad_cases = [
        {"ignored": True, "filter-match": {"status": "match"}},
        {"ignored": "true", "filter-match": {"status": "matches"}},
        {"ignored": True, "filter-match": {"status": "mismatch"}},
    ]
    saved = lanes.subprocess.run
    try:
        inventory = {"rust-suites": {"probe": {"testcases": {"only": good}}}}
        lanes.subprocess.run = lambda *a, **kw: subprocess.CompletedProcess(
            a, 0, json.dumps(inventory if "!(" not in a[0][-1] else {
                "rust-suites": {"probe": {"testcases": {}}}}), "")
        _, err = attempt(lambda: lanes.shared_realapp_filter(
            ["cargo", "nextest", "run"], BOX, {}, "all()",
            json.dumps([["only", "needs embedded origin"]]), io.StringIO()))
        if not isinstance(err, lanes.LaneError):
            fail("all selected tests skipped was accepted as a passing run")
        for bad in bad_cases:
            inventory = {"rust-suites": {"probe": {"testcases": {"good": good, "bad": bad}}}}
            lanes.subprocess.run = lambda *a, **kw: subprocess.CompletedProcess(
                a, 0, json.dumps(inventory), "")
            _, err = attempt(lambda: lanes.shared_realapp_filter(
                ["cargo", "nextest", "run"], BOX, {}, "all()", "[]", io.StringIO()))
            if not isinstance(err, lanes.LaneError):
                fail(f"malformed inventory was accepted: {bad}")
    finally:
        lanes.subprocess.run = saved


PROBE_TEST = r'''use std::io::{Read, Write};

#[test]
#[ignore]
fn real_app_probe() {
    let url = std::env::var("HYLLA_LANE__DEV_URL").unwrap();
    let port: u16 = url.rsplit(':').next().unwrap().trim_end_matches('/').parse().unwrap();
    let mut s = std::net::TcpStream::connect(("localhost", port)).unwrap();
    s.write_all(b"GET / HTTP/1.0\r\nHost: localhost\r\n\r\n").unwrap();
    let mut page = String::new();
    s.read_to_string(&mut page).unwrap();
    let bin = std::env::var("HYLLA_REALAPP_BIN").unwrap();
    let ran = std::process::Command::new(&bin).output().unwrap();
    // As `wrap_in` (tests/background/mod.rs) finds it: the daemon's program beside the app.
    let daemon = std::path::Path::new(&bin).with_file_name("hylla-sessions");
    let held = std::process::Command::new(&daemon).output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_else(|e| format!("no {}: {e}", daemon.display()));
    let facts = format!("{}\n{}\n{}\n{}\n", std::env::var("CARGO_MANIFEST_DIR").unwrap(),
        String::from_utf8_lossy(&ran.stdout).trim(), held, page.contains("lane-front-end"));
    std::fs::File::create(std::env::var("PROBE_OUT").unwrap()).unwrap()
        .write_all(facts.as_bytes()).unwrap();
}

#[test]
#[ignore]
fn real_app_embedded_probe() {
    panic!("HTTP cannot prove the embedded origin");
}
'''


@real_map()
def gate_tiers_run_on_mains_prebuilt_binaries():
    """DL-591 item 3 in the gate: for a front-end-only lane the real-app and e2e tiers run on
    main's prebuilt binaries and compile nothing. The real-app tests come from main's archive,
    remapped onto the lane's checkout, and get main's wdio app pointed at the lane's own front end;
    e2e gets main's binaries in its prebuilt dir. A lane whose Rust differs from main's tip is
    refused, so the gate compiles it."""
    repo, root = make_case("gatefe")
    make_desktop(repo)
    write(f"{repo}/app/src-tauri/tests/real_app_probe.rs", PROBE_TEST)
    # As the real repository ignores it: `new` pins a tauri lane's cargo there.
    write(f"{repo}/.gitignore", "/target\ngraphify-out/\n.hylla/*\nnode_modules/\n")
    git("add", "-A", cwd=repo)
    git("commit", "-q", "-m", "test(x): probe", cwd=repo)
    probe = os.path.join(BOX, f"probe-{os.getpid()}.txt")
    # server_argv and E2E_ARGV run for real; vite and pnpm, the external tools at the boundary,
    # are the fakes. E2E_BINS is swapped because the real list is three binaries of Hylla's own
    # workspace, a full Rust build; the real list runs in the gate's e2e step (gate.md, `gate-tier
    # e2e` on a `shared` backend), and e2e_bins_match_the_playwright_declaration holds its value.
    saved = (lanes.E2E_BINS, os.environ.get("PROBE_OUT"))
    lanes.E2E_BINS = (("app", ["build", "-p", "app"], "debug/app"),)
    os.environ["PROBE_OUT"] = probe
    try:
        with cheap_desktop_seed(), fake_pnpm(os.path.join(BOX, f"pnpm-gatefe-{os.getpid()}.jsonl")):
            lanes.refresh(repo, ["workspace", "tauri"], root)
            lane, targets = new(repo, "gatefe", ["workspace", "tauri"], root, pnpm=False)
            write(f"{lane}/app/node_modules/vite/bin/vite.js", FAKE_VITE)
            write(f"{lane}/app/dist/index.html", "<p>lane-front-end</p>\n")
            write(f"{lane}/app/web/page.tsx", "export const x = 1;\n")
            before = {s: sorted(os.walk(t)) for s, t in targets.items()}
            if lanes.gate_backend(lane)[0] != "shared":
                return fail(f"a front-end-only lane's gate backend: {lanes.gate_backend(lane)}")
            log_path = os.path.join(BOX, f"gate-tier-{os.getpid()}.log")
            with open(log_path, "w") as log:
                rc = lanes.gate_tier(repo, lane, "real-app", root,
                                     filter_expr="test(real_app_probe)", out=log)
            text = open(log_path).read()
            if rc != 0:
                return fail(f"the prebuilt real-app tier failed ({rc}):\n{text[-1500:]}")
            if "Compiling" in text or "1 passed" not in text:
                fail(f"the prebuilt real-app tier compiled, or ran no test:\n{text[-1500:]}")
            facts = open(probe).read().splitlines()
            want = os.path.realpath(os.path.join(lane, "app", "src-tauri"))
            if facts != [want, "wdio", "daemon wdio", "true"]:
                fail(f"the archived test did not run on the lane's checkout with main's wdio app, "
                     f"its daemon beside it, and the lane's front end: {facts} (want {want})")
            os.remove(probe)
            with open(log_path, "w") as log:
                rc = lanes.gate_tier(repo, lane, "real-app", root,
                                     filter_expr="all()", out=log)
            text = open(log_path).read()
            if rc == 0 or "HTTP cannot prove the embedded origin" not in text:
                fail(f"an undeclared test was silently excluded ({rc}):\n{text}")
            report_path = os.path.join(BOX, "shared-embedded-skips.txt")
            with open(log_path, "w") as log:
                rc = lanes.gate_tier(repo, lane, "real-app", root,
                                     filter_expr="all()", out=log, skip_report=report_path,
                                     embedded_tests=json.dumps([
                                         ["real_app_embedded_probe", "needs embedded origin"],
                                         ["not_selected", "unmatched control"]]))
            report = open(report_path).read()
            if report != "SKIPPED hylla-app::real_app_probe::real_app_embedded_probe: needs embedded origin\n":
                fail(f"skip report did not preserve exact identity and reason: {report!r}")
            text = open(log_path).read()
            if "WARNING embedded declaration matches no selected test: not_selected" not in text:
                fail("an unmatched embedded declaration gave no warning")
            if rc != 0 or "1 passed" not in text or \
                    "SKIPPED hylla-app::real_app_probe::real_app_embedded_probe: needs embedded origin" not in text or \
                    "2 selected = 1 run + 1 SKIPPED" not in text:
                fail(f"shared routing lost a test or hid the embedded skip ({rc}):\n{text}")
            if os.path.isfile(probe):
                os.remove(probe)
            # The plain variant built since leaves its daemon in cargo's one uplifted
            # `debug/hylla-sessions`; the wdio app still runs beside the wdio variant's own.
            lanes.shared_app(repo, False, root)
            with open(log_path, "w") as log:
                rc = lanes.gate_tier(repo, lane, "real-app", root,
                                     filter_expr="test(real_app_probe)", out=log)
            facts = open(probe).read().splitlines() if os.path.isfile(probe) else []
            if rc != 0 or facts[1:3] != ["wdio", "daemon wdio"]:
                fail(f"after a plain build the wdio app did not run beside the wdio variant's "
                     f"daemon ({rc}): {facts}")
            if os.path.isfile(probe):
                os.remove(probe)
            with open(log_path, "w") as log:
                rc = lanes.gate_tier(repo, lane, "e2e", root, out=log)
            if rc != 0 or open(probe).read().strip() != "1":
                fail(f"the prebuilt e2e tier did not run main's binary ({rc}): "
                     f"{open(log_path).read()[-800:]}")
            # The recipe's load-flake runner takes pnpm's place: it must get the same prebuilt dir
            # and start in the lane's app/, so a re-run alone sees the binaries the first run saw.
            told = ("import os; open(os.environ['PROBE_OUT'], 'w').write("
                    "os.environ['HYLLA_E2E_PREBUILT_DIR'] + '|' + os.getcwd() + '|' + "
                    "str(os.path.isfile(os.path.join(os.environ['HYLLA_E2E_PREBUILT_DIR'], "
                    "'app'))))")
            with open(log_path, "w") as log:
                rc = lanes.gate_tier(repo, lane, "e2e", root, out=log,
                                     command=[sys.executable, "-I", "-c", told])
            said = open(probe).read().split("|") if os.path.isfile(probe) else []
            if rc != 0 or len(said) != 3 or not said[0].startswith(
                    os.path.join(root, "hylla-prebuilt-run-")) or \
                    os.path.realpath(said[1]) != os.path.realpath(os.path.join(lane, "app")) or \
                    said[2] != "True":
                fail(f"the e2e tier's command did not run in the lane's app/ on main's prebuilt "
                     f"dir ({rc}): {said}")
            # The real-app runner gets the filter, where the archive run's JUnit report lands, and
            # the nextest command, which it runs itself on the same binaries.
            told = ("import os, sys; open(os.environ['PROBE_OUT'], 'w').write("
                    "'\\n'.join(sys.argv[1:]) + '\\n' + os.environ['HYLLA_REALAPP_BIN'] + '\\n' + "
                    "os.getcwd())")
            with open(log_path, "w") as log:
                rc = lanes.gate_tier(repo, lane, "real-app", root, out=log,
                                     filter_expr="test(real_app_probe)",
                                     command=[sys.executable, "-I", "-c", told])
            said = open(probe).read().splitlines() if os.path.isfile(probe) else []
            if rc != 0 or len(said) < 8 or said[:2] != ["--filter", "test(real_app_probe)"] or \
                    said[2] != "--junit" or said[4:7] != ["--", "cargo", "nextest"] or \
                    "-E" in said or os.path.realpath(said[3]) != os.path.join(
                        want, "target", "nextest", "gate-flakes", "junit.xml") \
                    or not said[-2].startswith(os.path.join(root, "hylla-prebuilt-run-")) or \
                    os.path.realpath(said[-1]) != want:
                fail(f"the real-app runner was not handed the filter, the JUnit path and the "
                     f"nextest command in the crate, on main's app ({rc}): {said}")
            if os.path.isfile(probe):
                os.remove(probe)
            # The runner runs that command more than once, the first run then each re-run, on the
            # one extracted archive: every run after the first must run its test too.
            twice = ("import os, subprocess, sys; cmd = sys.argv[sys.argv.index('--') + 1:]; "
                     "rcs = [subprocess.run(cmd + ['-E', 'test(real_app_probe)']).returncode "
                     "for _ in range(2)]; "
                     "open(os.environ['PROBE_OUT'] + '.rcs', 'w').write(repr(rcs))")
            with open(log_path, "w") as log:
                rc = lanes.gate_tier(repo, lane, "real-app", root, out=log,
                                     filter_expr="test(real_app_probe)",
                                     command=[sys.executable, "-I", "-c", twice])
            rcs = open(probe + ".rcs").read() if os.path.isfile(probe + ".rcs") else "none"
            if rc != 0 or rcs != "[0, 0]":
                fail(f"a re-run on the shared archive did not run ({rc}, exits {rcs}):\n"
                     f"{open(log_path).read()[-1500:]}")
            for p in (probe, probe + ".rcs"):
                if os.path.isfile(p):
                    os.remove(p)
            if {s: sorted(os.walk(t)) for s, t in targets.items()} != before:
                fail("a prebuilt tier wrote into the lane's own build dirs")
            if [p for p in os.listdir(root) if p.startswith("hylla-prebuilt-run-")]:
                fail("a prebuilt tier left its run dir behind")
            write(f"{repo}/util/src/lib.rs", "pub fn v() -> u32 { 9 }\n")
            git("commit", "-q", "-am", "feat(x): main's rust", cwd=repo)
            _, err = attempt(lambda: lanes.gate_tier(repo, lane, "e2e", root))
            if not isinstance(err, lanes.LaneError) or "util/src/lib.rs" not in str(err):
                fail(f"a lane whose Rust differs from main's tip ran on main's binaries ({err!r})")
    finally:
        lanes.E2E_BINS = saved[0]
        if saved[1] is None:
            os.environ.pop("PROBE_OUT", None)
        else:
            os.environ["PROBE_OUT"] = saved[1]


def e2e_bins_match_the_playwright_declaration():
    """The shared e2e build makes exactly the binaries `app/tests/e2e-bins.ts` pins, with its
    buildArgs: a drift would hand the prebuilt tier a binary the compiled tier never runs."""
    with open(os.path.join(CHECKOUT, "app", "tests", "e2e-bins.ts")) as fh:
        ts = fh.read()
    declared = {}
    for m in re.finditer(r'name: "([^"]+)",\s*kind: "(?:bin|example)",\s*buildArgs: \[([^\]]*)\]',
                         ts):
        declared[m.group(1)] = re.findall(r'"([^"]+)"', m.group(2))
    ours = {name: args for name, args, _ in lanes.E2E_BINS}
    if not declared or declared != ours:
        fail(f"lanes.E2E_BINS {ours} differs from e2e-bins.ts {declared}")
    pinned = re.search(r"PINNED_BINARIES[^=]*=\s*\[([^\]]*)\]", ts)
    if not pinned or len(re.findall(r"\w+", pinned.group(1))) != len(lanes.E2E_BINS):
        fail("e2e-bins.ts pins another number of binaries than lanes.E2E_BINS builds")


@real_map()
def fe_lane_app_never_builds_rust():
    """DL-591 item 3, held at the verb: `lanes.py app` on a front-end-only lane takes the shared
    bundle and never the lane build; on a lane with Rust changes, the lane build."""
    repo, root = make_case("feapp")
    lanes.refresh(repo, ["workspace"], root)
    new(repo, "feapp", ["workspace"], root, pnpm=False)
    lane = lanes._lane_path(repo, "feapp")
    calls = []

    # Not stand-ins: each only records that it was chosen and raises at entry, so no build runs
    # and nothing imitates one; the test asserts which of the two `app` dispatches to.
    def lane_build(*a, **kw):
        calls.append("lane")
        raise lanes.LaneError("stop: lane build")

    def shared(*a, **kw):
        calls.append("shared")
        raise lanes.LaneError("stop: shared")

    saved = (lanes.build_app, lanes.shared_bundle, reap.REPO)
    lanes.build_app, lanes.shared_bundle, reap.REPO = lane_build, shared, repo
    try:
        write(f"{lane}/app/web/page.tsx", "export const x = 1;\n")
        cli(["app", "feapp", "--no-launch"])
        write(f"{lane}/util/src/lib.rs", "pub fn v() -> u32 { 2 }\n")
        cli(["app", "feapp", "--no-launch"])
    finally:
        lanes.build_app, lanes.shared_bundle, reap.REPO = saved
    if calls != ["shared", "lane"]:
        fail(f"`app` chose {calls}, not the shared build for front end then the lane's for Rust")


def queue_root():
    root = tempfile.mkdtemp(dir=BOX, prefix="queue-")
    reap.init_root(root)
    os.environ[reap.SCRATCH_VAR] = root
    permissive_guards(root)
    lanes.show_queue(root, {"slots": 1, "load_limit": 36.0, "poll_s": 0.02, "wait_s": 15.0},
                     out=lambda _: None)
    return root


def queue_wait(check, what):
    deadline = time.monotonic() + 15
    while not check():
        if time.monotonic() >= deadline:
            raise AssertionError(f"queue never reached {what}")
        time.sleep(0.02)


def queue_snapshot(root):
    with lanes.queue_state(root) as state:
        lanes.queue_prune(state, root)
        return json.loads(json.dumps(state))


def queue_process(root, job, code, gap=None, path=None):
    """A `lanes.py run` of `code` as `job`; `gap` replaces ADMIT_GAP_S in that process only, and
    `path` its PATH."""
    env = {**os.environ, reap.SCRATCH_VAR: root, **({} if path is None else {"PATH": path})}
    # Synthetic jobs isolate admission; the registered-lane CLI proof is in queueguard_test.
    launcher = ("import sys; sys.path.insert(0, sys.argv[1]); import lanes; "
                "lanes.queue_cwd=lambda job, **_: sys.argv[2]; "
                + ("" if gap is None else f"lanes.ADMIT_GAP_S={gap!r}; ") +
                "sys.exit(lanes.main(['run',sys.argv[3],'--',sys.executable,'-c',sys.argv[4]]))")
    return subprocess.Popen([sys.executable, "-B", "-c", launcher, TOOLS, root, job, code],
                            env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)


def _is_sys_executable(node):
    return (isinstance(node, ast.Attribute) and node.attr == "executable"
            and isinstance(node.value, ast.Name) and node.value.id == "sys")


def _strings(node):
    return "\n".join(n.value for n in ast.walk(node)
                     if isinstance(n, ast.Constant) and isinstance(n.value, str))


def _literal_text(node):
    """The text of a string written out in the source, or None when any part is computed, since a
    computed part may hold the import. An f-string's `!r` value is quoted data in the child's code,
    never a statement, so it adds no text and costs no read."""
    if isinstance(node, ast.Constant) and isinstance(node.value, str):
        return node.value
    if isinstance(node, ast.BinOp) and isinstance(node.op, ast.Add):
        left, right = _literal_text(node.left), _literal_text(node.right)
        return None if left is None or right is None else left + right
    if isinstance(node, ast.JoinedStr):
        parts = ["" if isinstance(part, ast.FormattedValue) and part.conversion == ord("r")
                 and part.format_spec is None else _literal_text(part) for part in node.values]
        return None if None in parts else "".join(parts)
    return None


def bytecode_writers(source, modules):
    """The lines of `source` that start a Python with no `-B` on code that may import one of
    `modules`. `-B` is not inherited, and such a child leaves bytecode beside the guards, where a
    later run reads it. Stdlib-only code writes nothing here. Code that cannot be read counts,
    so a `-c` value with a computed part is flagged, and so is a list that holds only
    `sys.executable`, since what it is added to cannot be read here.

    It reads `sys.executable` only. It does not see a child started through an alias of it, a
    literal `python3`, or a script whose own shebang starts Python (`#!/usr/bin/env python3`); nor
    a script path passed through a call, or child code held inside another string."""
    tree = ast.parse(source)
    names = "|".join(map(re.escape, modules))
    repo_code = re.compile(r"sys\.path|runpy|\bimport\s+[^;\n]*\b(?:%s)\b|\bfrom\s+(?:%s)\s+import"
                           % (names, names))
    functions = [n for n in ast.walk(tree) if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef))]

    def known_code(name):
        """The text a name holds where it is used, read from the innermost scope, or None."""
        around = [f for f in functions if f.lineno <= name.lineno <= f.end_lineno]
        scope = max(around, key=lambda f: f.lineno, default=tree)
        writes = [n for n in ast.walk(scope) if isinstance(n, (ast.Assign, ast.AugAssign))
                  and n.lineno <= name.lineno
                  and any(isinstance(t, ast.Name) and t.id == name.id
                          for t in (n.targets if isinstance(n, ast.Assign) else [n.target]))]
        last = max(writes, key=lambda n: n.lineno, default=None)
        return _literal_text(last.value) if isinstance(last, ast.Assign) else None

    found = []
    for node in ast.walk(tree):
        if isinstance(node, ast.JoinedStr):
            for value, after in zip(node.values, node.values[1:] + [None]):
                if not (isinstance(value, ast.FormattedValue) and _is_sys_executable(value.value)):
                    continue
                tail = after.value if isinstance(after, ast.Constant) else ""
                if not re.match(r"""["']?\s*-B\b""", tail) and repo_code.search(_strings(node)):
                    found.append(node.lineno)
        elif isinstance(node, ast.Constant) and isinstance(node.value, str):
            if (node.value.startswith("#!{python}") and not node.value.startswith("#!{python} -B")
                    and repo_code.search(node.value)):
                found.append(node.lineno)
        elif isinstance(node, (ast.List, ast.Call)):
            items = node.elts if isinstance(node, ast.List) else node.args
            for at, item in enumerate(items):
                if not _is_sys_executable(item):
                    continue
                rest = items[at + 1:]
                flags = []
                while rest and isinstance(rest[0], ast.Constant) and rest[0].value in (
                        "-B", "-I", "-E", "-s", "-u"):
                    flags.append(rest[0].value)
                    rest = rest[1:]
                if "-B" in flags:
                    continue
                if not rest:
                    if isinstance(node, ast.List):
                        found.append(node.lineno)
                    continue
                if isinstance(rest[0], ast.Constant) and rest[0].value == "-c" and len(rest) > 1:
                    code = (known_code(rest[1]) if isinstance(rest[1], ast.Name)
                            else _literal_text(rest[1]))
                    if code is None or repo_code.search(code):
                        found.append(node.lineno)
                elif isinstance(node, ast.List):
                    # A script path: whatever it imports is cached.
                    found.append(node.lineno)
    return found


def no_child_python_writes_bytecode_beside_the_guards():
    """Every suite's child Python that can reach this repository's modules runs with `-B`."""
    modules = ["lanes", "reap"]
    for label, source, want in (
            ("a repo import", 'run([sys.executable, "-c", "import os, lanes"])', [1]),
            ("a from import", 'run([sys.executable, "-c", "from reap import x"])', [1]),
            ("a path insert in a variable",
             'code = "import sys; sys.path.insert(0, x)"\nrun([sys.executable, "-c", code])', [2]),
            ("a parameter it cannot read", 'def f(code):\n    run([sys.executable, "-c", code])\n',
             [2]),
            ("an argument run through a call", 'verb("x", sys.executable, "-c", "import lanes")',
             [1]),
            ("a script path", 'run([sys.executable, LANES])', [1]),
            ("a shebang", 'x = f"#!{sys.executable}\\nimport lanes\\n"', [1]),
            ("a templated shebang", 'x = "#!{python}\\nimport lanes\\n"', [1]),
            ("a computed value", 'code = make()\nrun([sys.executable, "-c", code])', [2]),
            ("a value read from an object", 'run([sys.executable, "-c", CODE.x])', [1]),
            ("a formatted value", 'run([sys.executable, "-c", CODE.format(x)])', [1]),
            ("a computed part of a value", 'run([sys.executable, "-c", "import json;" + more])',
             [1]),
            ("a value grown after it is set",
             'code = "import json"\ncode += more\nrun([sys.executable, "-c", code])', [3]),
            ("a value set twice, the last computed",
             'code = "import json"\ncode = make()\nrun([sys.executable, "-c", code])', [3]),
            ("a command built by adding lists", 'run([sys.executable] + ["-c", "import lanes"])',
             [1]),
            ("a value interpolated as text", 'run([sys.executable, "-c", f"import json; {more}"])',
             [1]),
            ("a repo import beside quoted data",
             'run([sys.executable, "-c", f"import lanes; x = {path!r}"])', [1]),
            ("control: stdlib code holding quoted data",
             'run([sys.executable, "-c", f"import json; x = {path!r}"])', []),
            ("control: a stdlib value in a variable",
             'code = "import json"\nrun([sys.executable, "-c", code])', []),
            ("control: stdlib parts joined", 'run([sys.executable, "-c", "import json;" "x=1"])',
             []),
            ("control: stdlib parts added", 'run([sys.executable, "-c", "import json;" + "x=1"])',
             []),
            ("control: -B before a computed value", 'run([sys.executable, "-B", "-c", make()])',
             []),
            ("control: -B", 'run([sys.executable, "-B", "-c", "import lanes"])', []),
            ("control: -B after -I", 'run([sys.executable, "-I", "-B", "-c", "import lanes"])', []),
            ("control: stdlib only", 'run([sys.executable, "-c", "import json"])', []),
            ("control: another scope's value",
             'def g():\n    code = "import json"\ndef f(code):\n    run([sys.executable, "-B", code])\n',
             []),
            ("control: a shebang with -B", 'x = f"#!{sys.executable} -B\\nimport lanes\\n"', []),
            ("control: a stdlib shebang", 'x = f"#!{sys.executable}\\nimport json\\n"', [])):
        got = bytecode_writers(source, modules)
        assert got == want, f"{label}: {got} != {want}"
    dirs = [TOOLS, os.path.join(CHECKOUT, ".claude", "hooks"), os.path.join(CHECKOUT, ".githooks")]
    modules = sorted(name[:-3] for d in dirs[:2] for name in os.listdir(d) if name.endswith(".py"))
    writers = []
    suites = 0
    for directory in dirs:
        for name in sorted(os.listdir(directory)):
            if name.endswith("_test.py"):
                suites += 1
                with open(os.path.join(directory, name), encoding="utf-8") as fh:
                    writers += [f"{name}:{n}" for n in bytecode_writers(fh.read(), modules)]
    assert suites > 40, f"the scan found only {suites} suites"
    assert not writers, f"child Python with no -B reaching this repository's code: {writers}"


def queue_serializes_fifo_and_keeps_a_killed_wrappers_child():
    root = queue_root()
    # This test replaces only the external load reader, never queue admission or locking.
    launcher = ("import sys,os; sys.path.insert(0, sys.argv[1]); import lanes; "
                "lanes.queue_cwd=lambda job, **_: sys.argv[2]; "
                "sys.exit(lanes.queued_run(sys.argv[3], [sys.executable,'-c',sys.argv[4]], "
                "root=sys.argv[2], load=lambda:(0,0,0)))")
    child = os.path.join(root, "child")
    release = os.path.join(root, "release")
    output = os.path.join(root, "order")
    first_code = (f"import os,time,pathlib; pathlib.Path({child!r}).write_text(str(os.getpid())); "
                  f"\nwhile not pathlib.Path({release!r}).exists(): time.sleep(.02)")
    processes = []
    child_pid = None
    try:
        first = subprocess.Popen([sys.executable, "-B", "-c", launcher, TOOLS, root, "first",
                                  first_code],
                                 stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        processes.append(first)
        queue_wait(lambda: os.path.exists(child), "first child")
        with open(child) as fh:
            child_pid = int(fh.read())
        for job in ("second", "third"):
            code = f"with open({output!r}, 'a') as f: f.write({job!r}+'\\n')"
            processes.append(subprocess.Popen([sys.executable, "-B", "-c", launcher, TOOLS, root,
                                                job, code], stdout=subprocess.PIPE,
                                               stderr=subprocess.PIPE, text=True))
            queue_wait(lambda: len(queue_snapshot(root)["waiters"]) == len(processes) - 1,
                       job + " waiter")
        first.kill()
        first.wait(timeout=5)
        time.sleep(0.15)
        assert not os.path.exists(output), "killed wrapper released its living child's slot"
        assert [w["job"] for w in queue_snapshot(root)["waiters"]] == ["second", "third"]
        write(release, "go")
        for process in processes[1:]:
            stdout, stderr = process.communicate(timeout=15)
            assert process.returncode == 0, (stdout, stderr)
        with open(output) as fh:
            assert fh.read().splitlines() == ["second", "third"]
        assert queue_snapshot(root)["holders"] == []
    finally:
        write(release, "go")
        for process in processes:
            if process.poll() is None:
                process.kill()
            process.communicate(timeout=5)
        if child_pid and lanetest.identity(child_pid):
            os.kill(child_pid, 15)


def queue_waits_for_load_and_reports_timeout():
    root = queue_root()
    ticks, notes = [0], []
    def sleep(_):
        ticks[0] += 1
    # load5 at its limit waits. load1 900 stays under this fixture's declared load1_limit, so it
    # plays no part here; memguard_test owns the load1 guard itself.
    result = lanes.queued_run("load", [sys.executable, "-c", "raise SystemExit(7)"], root=root,
                              load=lambda: (900, 36 if ticks[0] < 2 else 35, 0),
                              sleep=sleep, clock=lambda: ticks[0], out=notes.append)
    assert result == 7 and ticks[0] == 2, (result, ticks, notes)
    assert any("queue place 1" in note and "load1 900.00, load5 36.00" in note
               for note in notes), notes
    ticks[0] = 0
    with lanes.queue_state(root) as state:
        state["settings"]["wait_s"] = 1
    _, error = attempt(lambda: lanes.queued_run("timeout", ["never-start"], root=root,
                       load=lambda: (0, 40, 0), sleep=sleep, clock=lambda: ticks[0],
                       out=lambda _: None))
    assert isinstance(error, lanes.LaneError) and "holders: none" in str(error), error
    assert "load5 40.00" in str(error), error
    assert not queue_snapshot(root)["waiters"]
    ticks[0] = 0
    _, error = attempt(lambda: lanes.queued_run("late", [sys.executable, "-c", "exit(23)"],
                       root=root, load=lambda: (0, 40 if ticks[0] == 0 else 0, 0),
                       sleep=lambda _: ticks.__setitem__(0, 2), clock=lambda: ticks[0],
                       out=lambda _: None))
    assert isinstance(error, lanes.LaneError), f"expired waiter was admitted: {error}"
    assert not queue_snapshot(root)["waiters"]


def queue_cli_settings_and_real_load():
    root = queue_root()
    lanes.show_queue(root, {"load_limit": 1000000.0}, out=lambda _: None)
    # The real load reader and real CLI must execute a child and preserve its exit status.
    process = queue_process(root, "real", "raise SystemExit(9)")
    stdout, stderr = process.communicate(timeout=15)
    assert process.returncode == 9 and "admitted" in stdout, (stdout, stderr)
    for changes in ({"slots": 0}, {"slots": 1.5}, {"load_limit": float("nan")},
                    {"poll_s": -1}, {"wait_s": True}):
        _, error = attempt(lambda: lanes.show_queue(root, changes, out=lambda _: None))
        assert isinstance(error, lanes.LaneError), (changes, error)


def queue_uses_two_slots_and_recovers_killed_children_and_waiters():
    root = queue_root()
    lanes.show_queue(root, {"slots": 2, "load_limit": 1000000.0}, out=lambda _: None)
    processes = []
    children = []
    try:
        for job in ("one", "two"):
            marker = os.path.join(root, job)
            code = (f"import os,time,pathlib; pathlib.Path({marker!r}).write_text(str(os.getpid())); "
                    "time.sleep(30)")
            # No admission gap: this case proves the slots and the recovery; the gap has its own
            # cases in queueguard_test.
            processes.append(queue_process(root, job, code, gap=0))
            queue_wait(lambda: os.path.exists(marker), job + " concurrent child")
            with open(marker) as fh:
                children.append(int(fh.read()))
        assert len(queue_snapshot(root)["holders"]) == 2
        for job in ("dead-waiter", "next"):
            processes.append(queue_process(root, job, "exit(0)", gap=0))
            queue_wait(lambda: len(queue_snapshot(root)["waiters"]) == len(processes) - 2,
                       job + " queued")
        processes[2].kill()
        processes[2].wait(timeout=5)
        os.kill(children[0], 9)
        stdout, stderr = processes[0].communicate(timeout=15)
        assert processes[0].returncode == 137, (stdout, stderr)
        stdout, stderr = processes[3].communicate(timeout=15)
        assert processes[3].returncode == 0, (stdout, stderr)
        assert not queue_snapshot(root)["waiters"]
        lanes.show_queue(root, {"slots": 1}, out=lambda _: None)
        assert len(queue_snapshot(root)["holders"]) == 1
        for changes in ({"wait_s": 2}, {"wait_s": None}, {"poll_s": 0.1}):
            _, error = attempt(lambda: lanes.show_queue(root, changes, out=lambda _: None))
            assert isinstance(error, lanes.LaneError), "wait policy changed under a live holder"
    finally:
        for child in children:
            if lanetest.identity(child):
                os.kill(child, 9)
        for process in processes:
            if process.poll() is None:
                process.kill()
            process.communicate(timeout=5)
    assert not queue_snapshot(root)["holders"]


def queue_rejects_bad_state_and_cleans_spawn_failure():
    root = queue_root()
    _, error = attempt(lambda: lanes.queued_run("spawn", ["/no-such-queue-test-command"],
                       root=root, load=lambda: (0, 0, 0), out=lambda _: None))
    assert isinstance(error, lanes.LaneError) and "cannot start command" in str(error), error
    state = queue_snapshot(root)
    assert not state["holders"] and not state["waiters"], state
    for broken in ([], {}, {**state, "holders": [{}]}, {**state, "waiters": [None]}):
        write(os.path.join(root, lanes.QUEUE_STATE), json.dumps(broken))
        _, error = attempt(lambda: lanes.show_queue(root, out=lambda _: None))
        assert isinstance(error, lanes.LaneError), (broken, error)
    write(os.path.join(root, lanes.QUEUE_STATE), "{")
    _, error = attempt(lambda: lanes.show_queue(root, out=lambda _: None))
    assert isinstance(error, lanes.LaneError), error


def queue_head_ticket_blocks_a_free_slot():
    root = queue_root()
    lanes.show_queue(root, {"load_limit": 1000000.0, "wait_s": 0.3}, out=lambda _: None)
    ticket = {"pid": os.getpid(), "identity": list(lanetest.identity(os.getpid())),
              "job": "head", "token": "live-head"}
    with lanes.queue_state(root) as state:
        state["waiters"].append(ticket)
    lanes.show_queue(root, {"slots": 2}, out=lambda _: None)
    for changes in ({"wait_s": 2}, {"wait_s": None}, {"poll_s": 0.1}):
        _, error = attempt(lambda: lanes.show_queue(root, changes, out=lambda _: None))
        assert isinstance(error, lanes.LaneError), "wait policy changed while a waiter exists"
    process = queue_process(root, "behind", "exit(0)")
    stdout, stderr = process.communicate(timeout=15)
    assert process.returncode != 0 and "queue place 2" in stderr, (stdout, stderr)
    assert "admitted" not in stdout, "CLI bypassed live head ticket with a free slot"
    assert queue_snapshot(root)["waiters"] == [ticket]


def queue_names_background_descendants():
    root = queue_root()
    lanes.show_queue(root, {"load_limit": 1000000.0, "wait_s": 0.5}, out=lambda _: None)
    marker = os.path.join(root, "background")
    code = ("import subprocess,sys,pathlib; "
            "p=subprocess.Popen([sys.executable,'-c','import time; time.sleep(30)'], "
            "close_fds=False, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, "
            "stderr=subprocess.DEVNULL); "
            f"pathlib.Path({marker!r}).write_text(str(p.pid))")
    process = queue_process(root, "leaky", code)
    child = None
    try:
        stdout, stderr = process.communicate(timeout=15)
        assert process.returncode == 0, (stdout, stderr)
        with open(marker) as fh:
            child = int(fh.read())
        notes = []
        lanes.show_queue(root, out=notes.append)
        assert any(f"pids {child}" in note and "job leaky" in note for note in notes), notes
        assert all(f"pids {process.pid}" not in note for note in notes), notes
        blocked = queue_process(root, "blocked", "exit(0)")
        stdout, stderr = blocked.communicate(timeout=15)
        assert blocked.returncode != 0 and f"pids {child}" in stderr, (stdout, stderr)
    finally:
        if child and lanetest.identity(child):
            os.kill(child, 9)
        if process.poll() is None:
            process.kill()
        process.communicate(timeout=5)
    queue_wait(lambda: not queue_snapshot(root)["holders"], "background lease released")


def build_dir_sleeper(root, job, suffix="-tauri", name="hylla-sessions"):
    """A real executable inside `job`'s own build dir, where a lane's test daemon lives. Compiled:
    macOS kills a COPY of a system binary on exec."""
    exe = os.path.join(root, f"hylla-gate-lane-{job}{suffix}", "debug", name)
    os.makedirs(os.path.dirname(exe), exist_ok=True)
    if not os.path.exists(exe):
        subprocess.run(["cc", "-x", "c", "-", "-o", exe], check=True, capture_output=True,
                       text=True,
                       input="#include <unistd.h>\nint main(void) { sleep(300); return 0; }\n")
    return exe


def detached(exe, marker):
    """Python that starts `exe` detached as a sessions daemon is (its own session), keeping the
    run's slot lease open as every inherited fd is, and writes its pid to `marker`."""
    return ("import subprocess,pathlib; "
            f"p=subprocess.Popen([{exe!r}], close_fds=False, start_new_session=True, "
            "stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL); "
            f"pathlib.Path({marker!r}).write_text(str(p.pid))")


def queue_run_ends_its_own_build_dir_leftovers():
    """A test daemon a run started from the job's own build dir, still holding the run's slot
    lease once the command exits, is ended by that run, and the slot is free. A leftover running
    from anywhere else is named and kept, never signalled."""
    root = queue_root()
    lanes.show_queue(root, {"load_limit": 1000000.0, "wait_s": 0.5}, out=lambda _: None)
    ours = os.path.join(root, "ours")
    theirs = os.path.join(root, "theirs")
    code = (detached(build_dir_sleeper(root, "leftover"), ours) + "\n"
            + detached(build_dir_sleeper(root, "other"), theirs))
    process = queue_process(root, "leftover", code)
    pids = []
    try:
        stdout, stderr = process.communicate(timeout=30)
        assert process.returncode == 0, (stdout, stderr)
        for marker in (ours, theirs):
            with open(marker) as fh:
                pids.append(int(fh.read()))
        mine, other = pids
        assert lanetest.identity(mine) is None, \
            f"the run left its own build dir's daemon {mine} running: {stdout}"
        assert f"pid {mine}" in stdout and "hylla-sessions" in stdout, stdout
        assert lanetest.identity(other) is not None, \
            "the run signalled a leftover running from another job's build dir"
        assert f"pid {other}" in stdout and "kept" in stdout, stdout
    finally:
        for pid in pids:
            if lanetest.identity(pid):
                os.kill(pid, 9)
        if process.poll() is None:
            process.kill()
            process.communicate(timeout=5)
    queue_wait(lambda: not queue_snapshot(root)["holders"], "leftover lease released")


def leased_daemon(root, slot, exe):
    """`exe` started detached holding run slot `slot`'s lease, as a test daemon a run started
    holds it after the run is gone. This process lets go of its own copy."""
    lease = lanes.queue_slot(root, slot)
    assert lease is not None, f"control: slot {slot} is already held"
    try:
        p = subprocess.Popen([exe], pass_fds=(lease.fileno(),), start_new_session=True,
                             stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                             stderr=subprocess.DEVNULL)
    finally:
        lease.close()
    assert lanes.queue_slot(root, slot) is None, "control: the daemon does not hold the lease"
    return p.pid


def dead_run(root, job, slot):
    """The queue entry of a run of `job` in `slot` whose wrapper and command have both ended,
    with the command's record beside the slot's lock as a run writes it."""
    ended = subprocess.Popen(["/usr/bin/true"])
    ended.wait()
    gone = ["Thu Jan  1 00:00:00 1970", "/usr/bin/true"]
    token = f"dead-{slot}"
    write(lanes.slot_command_path(root, slot),
          json.dumps({"pid": ended.pid, "identity": gone, "token": token}))
    return {"pid": ended.pid, "identity": gone, "job": job, "token": token, "slot": slot}


def ignores_term(root, job, slot):
    """A leftover in `job`'s build dir that ignores SIGTERM, holding slot `slot`'s lease."""
    exe = os.path.join(root, f"hylla-gate-lane-{job}-tauri", "debug", "stubborn")
    os.makedirs(os.path.dirname(exe), exist_ok=True)
    subprocess.run(["cc", "-x", "c", "-", "-o", exe], check=True, capture_output=True, text=True,
                   input="#include <signal.h>\n#include <unistd.h>\n"
                         "int main(void) { signal(SIGTERM, SIG_IGN); sleep(300); return 0; }\n")
    return leased_daemon(root, slot, exe)


def a_stale_command_record_never_marks_a_live_run_gone():
    """A command record left by an EARLIER run in the slot says nothing of the run holding it now:
    an older runner writes none, and a wrapper can die before it writes its own. Only a record
    carrying the holder's own token judges the run."""
    root = queue_root()
    lanes.show_queue(root, {"slots": 2, "load_limit": 1000000.0}, out=lambda _: None)
    earlier = dead_run(root, "stale", 0)
    daemon = leased_daemon(root, 0, build_dir_sleeper(root, "stale"))
    with lanes.queue_state(root) as state:
        state["holders"] = [{**earlier, "token": "the-run-holding-it-now"}]
    try:
        lanes.end_dead_runs_leftovers("stale", root, lambda _: None)
        assert lanetest.identity(daemon) is not None, \
            "an earlier run's record made the run holding the slot now look gone"
    finally:
        if lanetest.identity(daemon):
            os.kill(daemon, 9)


class _SleepClock:
    """`time` for lanetest, adding up how long it sleeps: the wait apart from the reads."""

    def __init__(self):
        self.slept = 0.0

    def sleep(self, s):
        self.slept += s
        time.sleep(s)

    def __getattr__(self, name):
        return getattr(time, name)


class _SignalLog:
    """`os` for lanetest that logs each signal it sends as ("term", pid), and passes every other
    use, and the signal itself, through to the real `os`."""

    def __init__(self, events):
        self.events = events

    def kill(self, pid, sig):
        if sig:
            self.events.append(("term", pid))
        return os.kill(pid, sig)

    def __getattr__(self, name):
        return getattr(os, name)


class _EventClock(_SleepClock):
    """`_SleepClock` that also logs each wait in `events`."""

    def __init__(self, events):
        super().__init__()
        self.events = events

    def sleep(self, s):
        self.events.append(("sleep", s))
        super().sleep(s)


def grace_windows(events):
    """How many waits began after a signal: one per grace the leftovers were given."""
    return sum(1 for before, after in zip(events, events[1:])
               if before[0] == "term" and after[0] == "sleep")


def leftovers_share_one_grace():
    """Every leftover a release ends is signalled first and waited for together, so the queue
    lock is held about one grace, never one per leftover. Counted, never timed: how many waits
    begin after a signal, whatever each `ps` and `lsof` read costs under the machine's load."""
    root = queue_root()
    lanes.show_queue(root, {"slots": 2, "load_limit": 1000000.0}, out=lambda _: None)
    stubborn = [ignores_term(root, "slow", 0), ignores_term(root, "slow", 1)]
    with lanes.queue_state(root) as state:
        state["holders"] = [dead_run(root, "slow", 0), dead_run(root, "slow", 1)]
    grace, events = 1.0, []
    saved = lanetest.TERM_GRACE_S, lanetest.time, lanetest.os
    clock = _EventClock(events)
    lanetest.TERM_GRACE_S, lanetest.time, lanetest.os = grace, clock, _SignalLog(events)
    try:
        began = time.monotonic()
        report = lanes.end_dead_runs_leftovers("slow", root, lambda _: None)
        took = time.monotonic() - began
        print(f"MEASURE leftovers_share_one_grace: total {took:.2f}s, waiting {clock.slept:.2f}s, "
              f"reads {took - clock.slept:.2f}s, os.getloadavg {os.getloadavg()[0]:.1f}")
        assert len(report["failed"]) == 2, f"both leftovers were not tried: {report}"
        terms = [pid for kind, pid in events if kind == "term"]
        assert sorted(terms) == sorted(stubborn), f"not each leftover signalled once: {events}"
        assert grace_windows(events) == 1, \
            f"{grace_windows(events)} graces opened for two leftovers, not one: {events}"
    finally:
        lanetest.TERM_GRACE_S, lanetest.time, lanetest.os = saved
        for pid in stubborn:
            if lanetest.identity(pid):
                os.kill(pid, 9)


def the_bound_covers_every_run_slot_and_is_said_once():
    """The pass's one bound is checked before each run slot it judges, an older name's slot
    (`<job>-rel`) as much as the job's own: past it no run is read for whether it ended (each such
    read costs up to two `identity` bounds), and the bound is said once, naming what it left."""
    root = queue_root()
    lanes.show_queue(root, {"slots": 3, "load_limit": 1000000.0}, out=lambda _: None)
    leases = [lanes.queue_slot(root, n) for n in range(3)]
    with lanes.queue_state(root) as state:
        state["holders"] = [dead_run(root, "bnd-rel", 0), dead_run(root, "bnd-rel", 1),
                            dead_run(root, "bnd", 2)]
    asked = []
    saved = lanetest.LEFTOVER_PASS_S, lanes._run_gone
    lanetest.LEFTOVER_PASS_S = 0.0
    lanes._run_gone = lambda root, holder: asked.append(holder["slot"]) or saved[1](root, holder)
    try:
        report = lanes.end_dead_runs_leftovers("bnd", root, lambda _: None, orphans=True)
    finally:
        lanetest.LEFTOVER_PASS_S, lanes._run_gone = saved
        for lease in leases:
            lease.close()
        with lanes.queue_state(root) as state:
            state["holders"] = []
    assert not asked, f"run slots {asked} were judged past the bound"
    said = [f for f in report["failed"] if f[0] == "leftovers of bnd" and "bound" in f[1]]
    assert len(said) == 1, f"the bound is said {len(said)} times, not once: {report}"
    assert "slot" in str(said[0]), f"the bound does not say what it left: {said}"


def a_ps_timeout_after_a_term_keeps_what_was_signalled():
    """A `ps` that times out after one leftover is signalled never loses it: the signalled one is
    waited for and said, the next is not signalled on a failed read and is said too, and the
    pass returns its report rather than raising it away."""
    root = queue_root()
    lanes.show_queue(root, {"slots": 2, "load_limit": 1000000.0}, out=lambda _: None)
    pids = [leased_daemon(root, 0, build_dir_sleeper(root, "tto")),
            leased_daemon(root, 1, build_dir_sleeper(root, "tto", name="hylla-app"))]
    with lanes.queue_state(root) as state:
        state["holders"] = [dead_run(root, "tto", 0), dead_run(root, "tto", 1)]
    events = []
    real = lanetest.identity

    def once_after_a_term(pid):
        if any(kind == "term" for kind, _ in events) and "timed out" not in events:
            events.append("timed out")
            raise lanetest.PsTimeout(f"fixture: ps of {pid} timed out")
        return real(pid)

    saved = lanetest.os, lanetest.identity
    lanetest.os, lanetest.identity = _SignalLog(events), once_after_a_term
    try:
        report, error = attempt(lambda: lanes.end_dead_runs_leftovers("tto", root, lambda _: None))
    finally:
        lanetest.os, lanetest.identity = saved
        for pid in pids:
            if real(pid):
                os.kill(pid, 9)
    assert error is None, f"the pass raised and lost its report: {error!r} {events}"
    named = str(report["killed"]) + str(report["failed"])
    for pid in pids:
        assert f"pid {pid}" in named, f"pid {pid} is neither ended nor failed: {report} {events}"


def stuck_ps(reads, stuck=(7, 8, 9)):
    """`identity` whose `ps` times out on every pid in `stuck`, logging each in `reads`."""
    real = lanetest.identity

    def identity(pid):
        if pid in stuck:
            reads.append(pid)
            raise lanetest.PsTimeout(f"fixture: ps of {pid} timed out")
        return real(pid)
    return identity


def a_prune_reads_no_waiter_after_a_ps_timeout():
    """A waiter `ps` cannot read keeps its place for a look, and one prune under the queue's lock
    reads no waiter after a timeout: it costs one `identity` bound, not one per waiter."""
    root = queue_root()
    state = {"holders": [], "waiters": [
        {"pid": n, "identity": ["s", "e"], "job": "stuck", "token": f"t{n}"} for n in (7, 8, 9)]}
    reads, real = [], lanetest.identity
    lanetest.identity = stuck_ps(reads)
    try:
        lanes.queue_prune(state, root)
    finally:
        lanetest.identity = real
    assert len(state["waiters"]) == 3, f"a waiter ps could not read lost its place: {state}"
    assert len(reads) == 1, f"one prune read {len(reads)} waiters after a ps timed out"


def slow_ps_looks_never_end_the_wait():
    """Slow `ps` looks at another waiter never end a waiting run, even with no deadline: each look
    is said loud, with its count, and the run is admitted once `ps` answers. Under load, ending
    the wait would turn slowness into failed runs."""
    root = queue_root()
    slow_reads = 6
    reads, real = [], lanetest.identity

    def identity(pid):
        if pid == 7:
            reads.append(pid)
            if len(reads) <= slow_reads:
                raise lanetest.PsTimeout(f"fixture: ps of {pid} timed out")
            return ("another start", "another program")
        return real(pid)

    lanetest.identity = identity
    try:
        lanes.show_queue(root, {"wait_s": None, "load_limit": 1000000.0}, out=lambda _: None)
        with lanes.queue_state(root) as queue:
            queue["waiters"].append({"pid": 7, "identity": ["s", "e"], "job": "stuck",
                                     "token": "priority-v1:stuck"})
        notes, polls = [], []

        def bounded(s):
            polls.append(s)
            if len(polls) > 200:
                raise AssertionError(f"still waiting after {len(polls)} polls")

        code, error = attempt(lambda: lanes.queued_run(
            "behind", [sys.executable, "-c", "pass"], root=root, load=lambda: (0, 0, 0),
            sleep=bounded, out=notes.append, environ={"PATH": os.environ["PATH"]}))
    finally:
        lanetest.identity = real
        with lanes.queue_state(root) as queue:
            queue["waiters"] = []
    assert error is None and code == 0, \
        f"slow ps looks ended the wait: {error!r} after {len(polls)} polls; {notes[-3:]}"
    said = [n for n in notes if "ps timed out" in n]
    for look in range(1, slow_reads):
        assert any(f"slow look {look} " in n for n in said), \
            f"slow look {look} is not said with its count: {said}"


def waiting_run_with(root, job, identity, command=None, out=None):
    """(exit, error, polls, notes) of a queued run of `command` while `identity` stands in for
    `ps`; the queue is emptied after, whatever the run did."""
    notes = [] if out is None else out
    polls, real = [], lanetest.identity

    def bounded(s):
        polls.append(s)
        if len(polls) > 200:
            raise AssertionError(f"still waiting after {len(polls)} polls")

    lanetest.identity = identity
    try:
        try:
            code, error = attempt(lambda: lanes.queued_run(
                job, command or [sys.executable, "-c", "pass"], root=root,
                load=lambda: (0, 0, 0), sleep=bounded, out=notes.append,
                environ={"PATH": os.environ["PATH"]}))
        except BaseException as e:  # noqa: BLE001 - a raw raise past attempt is what is judged
            code, error = None, e
    finally:
        lanetest.identity = real
        with lanes.queue_state(root) as queue:
            queue["waiters"] = []
    return code, error, polls, notes


def a_slow_ps_on_the_runs_own_pid_is_a_slow_look():
    """The run is the only waiter, so its own pid is read first on every look. A `ps` that times
    out on it is load, not a defect: each such look is said with its count, and the run keeps
    waiting until `ps` answers, then is admitted."""
    root = queue_root()
    lanes.show_queue(root, {"wait_s": None, "load_limit": 1000000.0}, out=lambda _: None)
    me, calls, real = os.getpid(), [], lanetest.identity

    def identity(pid):
        if pid == me:
            calls.append(pid)
            if 2 <= len(calls) <= 4:
                raise lanetest.PsTimeout(f"fixture: ps of {pid} timed out")
        return real(pid)

    code, error, polls, notes = waiting_run_with(root, "headslow", identity)
    assert error is None and code == 0, \
        f"a slow ps on the run's own pid ended the run: {error!r} after {len(polls)} polls"
    said = [n for n in notes if "ps timed out" in n]
    for look in (1, 2, 3):
        assert any(f"slow look {look} " in n and f"own pid {me}" in n for n in said), \
            f"slow look {look} on the run's own pid is not said with its count: {said}"


def a_run_whose_own_pid_reads_gone_fails_naming_it():
    """A run is alive, so `ps` answering that its own pid is no process, or another process,
    is a defect no later look answers: the run fails loud at once with a LaneError naming its
    pid, never a bare StopIteration, and looks no more."""
    me = os.getpid()
    for how, answer in (("absent", None), ("changed", ("another start", "another program"))):
        root = queue_root()
        lanes.show_queue(root, {"wait_s": None, "load_limit": 1000000.0}, out=lambda _: None)
        calls, real = [], lanetest.identity

        def identity(pid, answer=answer, calls=calls, real=real):
            if pid == me:
                calls.append(pid)
                if len(calls) >= 2:
                    return answer
            return real(pid)

        code, error, polls, _ = waiting_run_with(root, "vanish", identity)
        assert isinstance(error, lanes.LaneError) and str(me) in str(error), \
            f"own pid read {how}: not a LaneError naming pid {me}: " \
            f"{type(error).__name__}: {error!r} (exit {code})"
        assert not polls, f"own pid read {how}: the run looked again {len(polls)} times"


class EnoughLooks(Exception):
    """Raised by a bounded sleep: the case has seen the looks it needs."""


def a_run_that_outranks_an_unreadable_waiter_is_admitted():
    """Under a priority policy, a waiter `ps` can never read (pid 7, priority 0) queued first
    keeps its place, but it never holds back a run that outranks it (priority 10). Control: a run
    it is not outranked by waits behind it, and the slow-look line names pid 7, never the run's
    own pid, which `ps` read."""
    me = os.getpid()

    def stuck_first(priority):
        root = queue_root()
        lanes.show_queue(root, {"wait_s": None, "load_limit": 1000000.0}, out=lambda _: None)
        if priority is not None:
            lanes.queue_priority("outranks", priority, root, out=lambda _: None)
        with lanes.queue_state(root) as queue:
            queue["waiters"].append({"pid": 7, "identity": ["s", "e"], "job": "stuck",
                                     "token": "priority-v1:stuck"})
        return root

    reads = []
    code, error, polls, notes = waiting_run_with(stuck_first(10), "outranks", stuck_ps(reads))
    assert reads, "control: ps of the stuck waiter was never asked"
    assert error is None and code == 0, \
        f"a run that outranks a waiter ps cannot read was not admitted: {error!r} after " \
        f"{len(polls)} polls; {[n for n in notes if 'ps timed out' in n][-1:]}"
    root, notes, polls, real = stuck_first(None), [], [], lanetest.identity

    def three(s):
        polls.append(s)
        if len(polls) >= 3:
            raise EnoughLooks()

    lanetest.identity = stuck_ps([])
    try:
        code, error = attempt(lambda: lanes.queued_run(
            "behind", [sys.executable, "-c", "pass"], root=root, load=lambda: (0, 0, 0),
            sleep=three, out=notes.append, environ={"PATH": os.environ["PATH"]}))
    finally:
        lanetest.identity = real
        with lanes.queue_state(root) as queue:
            queue["waiters"] = []
    said = [n for n in notes if "ps timed out" in n]
    assert isinstance(error, EnoughLooks), \
        f"control: a run the stuck waiter is ahead of did not wait behind it: {code} {error!r}"
    assert said and all("pid 7" in n for n in said), \
        f"the slow-look line does not name the waiter ps could not read, pid 7: {said}"
    assert not any(f"own pid {me}" in n for n in said), \
        f"the slow-look line says the run's own pid is unread, though ps read it: {said}"


def a_slow_ps_at_the_command_record_keeps_the_runs_exit():
    """Once admitted, the run reads its command's pid to record it for a later release. A `ps`
    that times out there must not fail the run while its command runs on holding the slot: the
    run waits for the command, returns and records its exit, and the slot is free after."""
    root = queue_root()
    lanes.show_queue(root, {"wait_s": None, "load_limit": 1000000.0}, out=lambda _: None)
    me, admitted, hit, real = os.getpid(), [], [], lanetest.identity

    class Notes(list):
        def append(self, line):
            if "admitted" in line:
                admitted.append(line)
            list.append(self, line)

    def identity(pid):
        if admitted and not hit and pid != me:
            hit.append(pid)
            raise lanetest.PsTimeout(f"fixture: ps of {pid} timed out")
        return real(pid)

    code, error, _, notes = waiting_run_with(
        root, "record", identity, command=[sys.executable, "-c",
                                           "import time; time.sleep(0.5); raise SystemExit(3)"],
        out=Notes())
    child = hit[0] if hit else None
    running = child is not None and lanetest.identity(child) is not None
    if child is not None:
        # The command is this case's own child: wait for its sleep to end, never signal it.
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            try:
                if os.waitpid(child, os.WNOHANG)[0]:
                    break
            except ChildProcessError:
                break
            time.sleep(0.05)
    assert hit, f"control: no ps read of the command's pid was made slow: {notes}"
    assert error is None and code == 3, \
        f"one slow ps at the command record failed the run: {type(error).__name__}: " \
        f"{error!r}; its command {child} still running then: {running}"
    with lanes.queue_history(root) as history:
        rows = [r for r in history["rows"] if r["job"] == "record"]
    assert rows and rows[-1]["exit"] == 3, f"the run's exit is not recorded: {rows}"
    assert not queue_snapshot(root)["holders"], f"the slot is still held: {queue_snapshot(root)}"
    assert any("record" in n and str(child) in n for n in notes), \
        f"the unrecorded command pid is not said: {notes}"


def slots_change_is_saved_before_anything_is_printed():
    """A settings change is saved before the queue prints a line, so a reader that closes stdout
    early (`| head`) can never lose it while the screen showed the new value."""
    root = queue_root()
    lanes.show_queue(root, {"load_limit": 1000000.0}, out=lambda _: None)
    leases = held_by(root, 1)
    try:
        printed = []

        def closed(line):
            if printed:
                raise BrokenPipeError(32, "Broken pipe")
            printed.append(line)

        _, error = attempt(lambda: lanes.show_queue(root, {"slots": 3}, out=closed))
        with open(os.path.join(root, lanes.QUEUE_STATE)) as fh:
            saved = json.load(fh)["settings"]["slots"]
        assert saved == 3, \
            f"a closed stdout lost the slots change: saved {saved}, printed {printed}, {error!r}"
        # The real command, its stdout a pipe nobody reads.
        reader, writer = os.pipe()
        os.close(reader)
        try:
            ran = subprocess.run([sys.executable, "-B", os.path.join(TOOLS, "lanes.py"), "queue",
                                  "--slots", "4"], env={**os.environ, reap.SCRATCH_VAR: root},
                                 stdout=writer, stderr=subprocess.PIPE, text=True, timeout=120)
        finally:
            os.close(writer)
        with open(os.path.join(root, lanes.QUEUE_STATE)) as fh:
            saved = json.load(fh)["settings"]["slots"]
        assert saved == 4, \
            f"`queue --slots 4` with a closed stdout saved {saved} (exit {ran.returncode}): " \
            f"{ran.stderr[-400:]}"
    finally:
        for lease in leases:
            lease.close()
        with lanes.queue_state(root) as state:
            state["holders"] = []


def slots_change_is_saved_when_the_holder_lookup_fails():
    """A settings change is saved whatever the holder lookup does: `lsof` failing while the queue
    lists a holder is said loudly, and the saved state still holds the new value."""
    root = queue_root()
    lanes.show_queue(root, {"load_limit": 1000000.0}, out=lambda _: None)
    leases = held_by(root, 1)
    real = lanetest.LSOF
    printed = []
    lanetest.LSOF = "/nonexistent/lsof"
    try:
        _, error = attempt(lambda: lanes.show_queue(root, {"slots": 4}, out=printed.append))
    finally:
        lanetest.LSOF = real
        for lease in leases:
            lease.close()
    with open(os.path.join(root, lanes.QUEUE_STATE)) as fh:
        saved = json.load(fh)["settings"]["slots"]
    with lanes.queue_state(root) as state:
        state["holders"] = []
    assert saved == 4, f"a failed holder lookup lost the slots change: saved {saved}, {error!r}"
    assert isinstance(error, lanes.LaneError) and \
        "cannot identify run queue slot holders" in str(error), \
        f"a failed holder lookup was not said loudly: {error!r}, printed {printed}"
    assert any('"slots": 4' in line for line in printed), \
        f"the saved settings were not printed beside the failure: {printed}"


def every_queue_line_prints_before_a_failed_lookup_is_raised():
    """With two holders and a waiter, a holder lookup that fails is said on its own line ("pids
    unknown: <error>"), every later holder and waiter line is still printed, and only then is the
    failure raised, so the reader sees the whole queue beside the error."""
    root = queue_root()
    lanes.show_queue(root, {"slots": 2, "load_limit": 1000000.0}, out=lambda _: None)
    leases = held_by(root, 2)
    with lanes.queue_state(root) as state:
        state["waiters"].append({"pid": os.getpid(), "identity": list(lanetest.identity(os.getpid())),
                                 "job": "waits", "token": "priority-v1:waits"})
    real, printed = lanetest.LSOF, []
    lanetest.LSOF = os.path.join(BOX, "no-such-lsof-lines")
    try:
        _, error = attempt(lambda: lanes.show_queue(root, None, out=printed.append))
    finally:
        lanetest.LSOF = real
        for lease in leases:
            lease.close()
        with lanes.queue_state(root) as state:
            state["holders"], state["waiters"] = [], []
    assert isinstance(error, lanes.LaneError) and \
        "cannot identify run queue slot holders" in str(error), \
        f"a failed holder lookup was not raised: {error!r}, printed {printed}"
    for slot in (0, 1):
        assert any(line.startswith(f"holders {slot + 1}: job held-{slot} slot {slot} pids unknown: "
                                   "cannot identify run queue slot holders") for line in printed), \
            f"holder {slot}'s failed lookup is not said on its line: {printed}"
    assert printed and printed[-1] == "waiters 1: job waits pid " + str(os.getpid()), \
        f"the lines after the failed lookup were not all printed before the raise: {printed}"


LSOF_FAKES = {
    # (script, what the holder line must say)
    "garbage": ("printf 'abc\\n-5\\n\\001\\n12x\\n \\n'\nexit 0\n", "not a pid list"),
    "zero": ("echo 0\nexit 0\n", "not a pid list"),
    "negative": ("echo -5\nexit 0\n", "not a pid list"),
    "pid-plus-garbage": ("echo 4242\necho junk\nexit 0\n", "not a pid list"),
    "exit1-stderr": ("echo 'lsof: WARNING odd' >&2\nexit 1\n", "exit 1: lsof: WARNING odd"),
    "empty-exit0": ("exit 0\n", "exited 0 but listed nothing"),
    "empty-exit0-stderr": ("echo 'lsof: odd' >&2\nexit 0\n", "exited 0 but listed nothing"),
    "empty-with-error": ("echo 'lsof: cannot stat' >&2\nexit 2\n", "exit 2: lsof: cannot stat"),
    "not-utf8": ("printf '4242\\377\\n'\nexit 0\n", "not UTF-8"),
    # `-t` prints one pid a line, each ending in "\n", and nothing else: a pid list is split at
    # "\n" alone (`lanetest.lsof_lines`), never at U+2028, a space or a tab.
    "u2028-between": ("printf '4242\\342\\200\\25017\\n'\nexit 0\n", "not a pid list"),
    "two-on-a-line": ("echo '4242 17'\nexit 0\n", "not a pid list"),
    "no-final-newline": ("printf 4242\nexit 0\n", "not a pid list"),
    # `-t` ends each line with "\n" alone, so a raw CR is never lsof's: read as a line end,
    # "4242<CR>17" would be two holders and "4242<CR><LF>" a pid list.
    "cr-between": ("printf '4242\\r17\\n'\nexit 0\n", "not a pid list"),
    "crlf": ("printf '4242\\r\\n'\nexit 0\n", "not a pid list"),
}


def a_garbled_lsof_answer_says_the_read_failed():
    """`lsof` that prints garbage, exits 1 with a message, or exits 0 listing nothing has not
    said who holds a slot: the holder line says the read failed, naming lsof, never "lease
    ended", and the failure is raised. The orphan pass's reader of the same lock
    (`lanetest.lease_holders`) raises on each one too, never "no holder", so the two readers
    agree. Controls: lsof's own "nothing listed" (exit 1, no stderr) is "lease ended" and no
    holder; the real lsof names the holder's pid to both."""
    root = queue_root()
    lanes.show_queue(root, {"load_limit": 1000000.0}, out=lambda _: None)
    real = lanetest.LSOF
    lock = os.path.join(root, ".hylla-run-slot-0.lock")

    def leased(lsof):
        leases = held_by(root, 1)
        lanetest.LSOF = lsof
        try:
            return attempt(lambda: lanetest.lease_holders(lock))
        finally:
            lanetest.LSOF = real
            for lease in leases:
                lease.close()
            with lanes.queue_state(root) as state:
                state["holders"] = []

    def shown(lsof):
        leases = held_by(root, 1)
        printed = []
        lanetest.LSOF = lsof
        try:
            _, error = attempt(lambda: lanes.show_queue(root, None, out=printed.append))
        finally:
            lanetest.LSOF = real
            for lease in leases:
                lease.close()
            with lanes.queue_state(root) as state:
                state["holders"] = []
        return [line for line in printed if line.startswith("holders ")], error

    def fake(name, body):
        path = os.path.join(BOX, f"fake-lsof-{name}")
        with open(path, "w", encoding="utf-8") as fh:
            fh.write("#!/bin/sh\n" + body)
        os.chmod(path, 0o755)
        return path

    for name, (body, says) in LSOF_FAKES.items():
        path = fake(name, body)
        lines, error = shown(path)
        assert len(lines) == 1 and "pids unknown" in lines[0] and path in lines[0] \
            and says in lines[0], f"lsof {name}: the holder line does not say the read failed: {lines}"
        assert "lease ended" not in lines[0], f"lsof {name}: a live holder's lease said ended: {lines}"
        assert isinstance(error, lanes.LaneError) and path in str(error), \
            f"lsof {name}: the failed read was not raised naming lsof: {error!r}"
        pids, error = leased(path)
        assert isinstance(error, lanetest.LaneTestError) and path in str(error) \
            and says in str(error), \
            f"lsof {name}: lease_holders did not raise naming lsof and {says!r}: {pids} {error!r}"
    nothing = fake("nothing", "exit 1\n")
    lines, error = shown(nothing)
    assert error is None and lines and lines[0].endswith("pids none (lease ended during inspection)"), \
        f"control: lsof's own 'nothing listed' is not 'lease ended': {lines} {error!r}"
    pids, error = leased(nothing)
    assert error is None and pids == [], \
        f"control: lsof's own 'nothing listed' is not 'no holder' to lease_holders: {pids} {error!r}"
    lines, error = shown(real)
    assert error is None and lines and lines[0].endswith(f"pids {os.getpid()}"), \
        f"control: the real lsof does not name the holder's pid {os.getpid()}: {lines} {error!r}"
    pids, error = leased(real)
    assert error is None and pids == [os.getpid()], \
        f"control: the real lsof does not name holder {os.getpid()} to lease_holders: {pids} {error!r}"


def a_failed_holder_lookup_never_ends_a_wait():
    """A run waiting behind a held slot while `lsof` answers garbage keeps waiting, and its wait
    line says the read failed ("pids unknown", naming lsof), never "lease ended": a waiting run
    only reports its holders."""
    root = queue_root()
    lanes.show_queue(root, {"wait_s": None, "slots": 1, "load_limit": 1000000.0},
                     out=lambda _: None)
    lsof = os.path.join(BOX, "fake-lsof-wait-garbage")
    with open(lsof, "w", encoding="utf-8") as fh:
        fh.write("#!/bin/sh\nprintf 'abc\\n'\nexit 0\n")
    os.chmod(lsof, 0o755)

    class Waited(Exception):
        pass

    polls, notes = [], []

    def sleep(_):
        polls.append(1)
        if len(polls) >= 3:
            raise Waited()

    leases = held_by(root, 1)
    real = lanetest.LSOF
    lanetest.LSOF = lsof
    try:
        code, error = attempt(lambda: lanes.queued_run(
            "waitsgarbage", [sys.executable, "-c", "pass"], root=root, load=lambda: (0, 0, 0),
            sleep=sleep, out=notes.append, environ={"PATH": os.environ["PATH"]}))
    finally:
        lanetest.LSOF = real
        for lease in leases:
            lease.close()
        with lanes.queue_state(root) as state:
            state["holders"], state["waiters"] = [], []
    assert isinstance(error, Waited) and len(polls) >= 3, \
        f"a failed holder lookup ended the wait: {code} {error!r} after {len(polls)} poll(s)"
    lines = [n for n in notes if "holders:" in n]
    assert lines and all("pids unknown" in n and lsof in n and "not a pid list" in n
                         for n in lines), f"the wait line does not say the read failed: {lines}"
    assert not any("lease ended" in n for n in lines), f"a live holder said ended: {lines}"


def lsof_stand_in(name, body):
    path = os.path.join(BOX, f"fake-lsof-{name}")
    with open(path, "w", encoding="utf-8") as fh:
        fh.write("#!/bin/sh\n" + body)
    os.chmod(path, 0o755)
    return path


def with_lsof(lsof, fn):
    real = lanetest.LSOF
    lanetest.LSOF = lsof
    try:
        return attempt(fn)
    finally:
        lanetest.LSOF = real


def the_port_listener_takes_only_lsofs_pid_list():
    """`port_listener` reads lsof's `-t` answer by the shared rule (`lanetest.lsof_pids`): each
    garbled or failed answer is refused naming lsof and why, never taken for a pid or for "no
    listener". Controls: lsof's own "nothing listed" is "no process listens"; the real lsof names
    this process listening on a port it opened."""
    import socket  # noqa: PLC0415 - only this case listens
    for name, (body, says) in LSOF_FAKES.items():
        lsof = lsof_stand_in(f"port-{name}", body)
        pid, error = with_lsof(lsof, lambda: lanes.port_listener(1))
        assert isinstance(error, lanes.DeclareRefused) and lsof in str(error) \
            and says in str(error), \
            f"port listener {name}: read {pid}, want a refusal naming lsof and {says!r}: {error!r}"
    nothing = lsof_stand_in("port-nothing", "exit 1\n")
    pid, error = with_lsof(nothing, lambda: lanes.port_listener(1))
    assert isinstance(error, lanes.DeclareRefused) and "no process listens" in str(error), \
        f"control: lsof's own 'nothing listed' is not 'no process listens': {pid} {error!r}"
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        sock.listen()
        port = sock.getsockname()[1]
        pid, error = with_lsof(lanetest.LSOF, lambda: lanes.port_listener(port))
    assert error is None and pid == os.getpid(), \
        f"control: the real lsof does not name this process on port {port}: {pid} {error!r}"


# `held_settings(4242)` on each `lsof -a -p 4242 -Ffn` answer: (script, what the refusal must say).
SETTINGS_FAKES = {
    "garbage": ("printf 'abc\\n'\nexit 0\n", "not an -Ffn record of pid 4242"),
    "t-style-pid": ("echo 4242\nexit 0\n", "not an -Ffn record of pid 4242"),
    "other-pid-record": ("printf 'p17\\nf3\\nn/x/settings.db\\n'\nexit 0\n",
                         "not an -Ffn record of pid 4242"),
    "garbage-inside": ("printf 'p4242\\nf3\\njunk\\nn/x/settings.db\\n'\nexit 0\n",
                       "not an -Ffn record of pid 4242"),
    "exit1-stderr": ("echo 'lsof: odd' >&2\nexit 1\n", "exit 1: lsof: odd"),
    "exit1-stderr-listed": ("printf 'p4242\\nf3\\nn/x/settings.db\\n'\necho 'lsof: odd' >&2\n"
                            "exit 1\n", "exit 1: lsof: odd"),
    "empty-exit0": ("exit 0\n", "exited 0 but listed nothing"),
    "empty-with-error": ("echo 'lsof: cannot stat' >&2\nexit 2\n", "exit 2: lsof: cannot stat"),
    "not-utf8": ("printf 'p4242\\nf3\\nn/x/settings.db\\377\\n'\nexit 0\n", "not UTF-8"),
    "no-final-newline": ("printf 'p4242\\nf3\\nn/x/settings.db'\nexit 0\n",
                         "not an -Ffn record of pid 4242"),
    "crlf": ("printf 'p4242\\r\\nf3\\r\\nn/x/settings.db\\r\\n'\nexit 0\n",
             "not an -Ffn record of pid 4242"),
}


def held_settings_takes_only_lsofs_record_of_the_pid():
    """`held_settings` reads lsof's answer by the shared rule (`lanetest.lsof_failure`, then
    `lanetest.fn_record_failure`): a failed exit, garbage, or another pid's record is refused
    naming lsof, never read as "holds no settings.db" or as a path. Controls: lsof's own "nothing
    listed" holds none; a well-formed record names its settings.db; the real lsof names a
    settings.db this process holds open."""
    for name, (body, says) in SETTINGS_FAKES.items():
        lsof = lsof_stand_in(f"settings-{name}", body)
        held, error = with_lsof(lsof, lambda: lanes.held_settings(4242))
        assert isinstance(error, lanes.DeclareRefused) and lsof in str(error) \
            and says in str(error), \
            f"held settings {name}: read {held}, want a refusal naming lsof and {says!r}: {error!r}"
    nothing = lsof_stand_in("settings-nothing", "exit 1\n")
    held, error = with_lsof(nothing, lambda: lanes.held_settings(4242))
    assert error is None and held == [], \
        f"control: lsof's own 'nothing listed' is not 'holds none': {held} {error!r}"
    good = lsof_stand_in("settings-good", "printf 'p4242\\nfcwd\\nn/\\nf3\\nn/x/settings.db\\n"
                                          "f4\\nn/x/other.db\\n'\nexit 0\n")
    held, error = with_lsof(good, lambda: lanes.held_settings(4242))
    assert error is None and held == ["/x/settings.db"], \
        f"control: a well-formed record is not read as /x/settings.db: {held} {error!r}"
    box = tempfile.mkdtemp(dir=BOX, prefix="held-settings-")
    db = os.path.join(box, "settings.db")
    with open(db, "w"):
        held, error = with_lsof(lanetest.LSOF, lambda: lanes.held_settings(os.getpid()))
    assert error is None and [os.path.realpath(p) for p in held] == [os.path.realpath(db)], \
        f"control: the real lsof does not name {db} held open by this process: {held} {error!r}"


def held_settings_reads_a_line_break_name_as_one_line():
    """Real lsof prints U+2028 and U+2029 raw in a file name. `held_settings` splits its answer
    at "\\n" alone (`lanetest.lsof_lines`), so a name ending in "p1" is no second process and the
    record still names the settings.db this process holds. Real lsof escapes a CR, so a CR name
    reads the same way, never refused as a raw CR."""
    box = tempfile.mkdtemp(dir=BOX, prefix="held-settings-break-")
    db = os.path.join(box, "settings.db")
    for char in (chr(0x2028), chr(0x2029), "\r"):
        # The second name's tail, read as a line of its own, would be a settings.db held open.
        with open(os.path.join(box, f"evil{char}p1"), "w"), \
                open(os.path.join(box, f"evil{char}nsettings.db"), "w"), open(db, "w"):
            held, error = with_lsof(lanetest.LSOF, lambda: lanes.held_settings(os.getpid()))
        assert error is None and [os.path.realpath(p) for p in held] == [os.path.realpath(db)], \
            f"real lsof with a {char!r} name: {db} not read: {held} {error!r}"


def a_failed_orphan_listing_is_a_named_failure():
    """A `build_dir_orphans` that raises ends the pass with the failure named for the job's build
    dirs and printed, never a silent pass; the dead run's slot leftover is still ended."""
    root = queue_root()
    leftover = leased_daemon(root, 0, build_dir_sleeper(root, "orphanraise"))
    with lanes.queue_state(root) as state:
        state["holders"] = [dead_run(root, "orphanraise", 0)]
    real = lanetest.build_dir_orphans

    def broken(*_args, **_kw):
        raise RuntimeError("fixture: the orphan listing broke")

    printed = []
    lanetest.build_dir_orphans = broken
    try:
        report, error = attempt(lambda: lanes.end_dead_runs_leftovers(
            "orphanraise", root, printed.append, orphans=True))
    finally:
        lanetest.build_dir_orphans = real
        ended = lanetest.identity(leftover) is None
        if not ended:
            os.kill(leftover, 9)
        with lanes.queue_state(root) as state:
            state["holders"] = []
    assert error is None, f"a raising orphan listing stopped the whole pass: {error!r}"
    want = ("orphans of orphanraise's build dirs", "RuntimeError: fixture: the orphan listing broke")
    assert want in report["failed"], f"the failed orphan listing is not named: {report}"
    assert any(line == f"run orphanraise: could not end {want[0]}: {want[1]}" for line in printed), \
        f"the failed orphan listing is not printed: {printed}"
    assert ended and any(f"pid {leftover}" in k for k in report["killed"]), \
        f"the dead run's slot leftover was not ended beside the failure: {report}"


def a_slow_ps_at_the_start_is_asked_again():
    """A run reads its own identity before it queues: a `ps` that times out once is load, asked
    again; one that times out every try refuses the run, loud."""
    root = queue_root()
    lanes.show_queue(root, {"load_limit": 1000000.0}, out=lambda _: None)
    real = lanetest.identity

    def slow_first(times):
        calls = []

        def identity(pid):
            calls.append(pid)
            if len(calls) <= times:
                raise lanetest.PsTimeout(f"fixture: ps of {pid} timed out")
            return real(pid)
        return identity

    def run():
        return lanes.queued_run("slowstart", [sys.executable, "-c", "pass"], root=root,
                                load=lambda: (0, 0, 0), out=lambda _: None,
                                environ={"PATH": os.environ["PATH"]})

    try:
        lanetest.identity = slow_first(1)
        code, error = attempt(run)
        assert error is None and code == 0, f"a ps slow once refused the run: {code} {error!r}"
        lanetest.identity = slow_first(lanes.RUN_IDENTITY_TRIES)
        code, error = attempt(run)
        assert isinstance(error, lanetest.PsTimeout), \
            f"a ps that timed out every try did not refuse the run: {code} {error!r}"
    finally:
        lanetest.identity = real


def a_stored_entry_from_an_older_name_rule_still_loads():
    """A queue entry or priority stored under a name the older rule allowed (one ending in a
    build-dir suffix) never stops the queue: only new names meet the stricter rule."""
    root = queue_root()
    lanes.show_queue(root, {"load_limit": 1000000.0}, out=lambda _: None)
    with lanes.queue_state(root) as state:
        state["holders"] = [dead_run(root, "old-rel", 0)]
    code = lanes.queued_run("fresh", [sys.executable, "-c", "pass"], root=root,
                            load=lambda: (0, 0, 0), out=lambda _: None,
                            environ={"PATH": os.environ["PATH"]})
    assert code == 0, code
    _, error = attempt(lambda: lanes.queued_run("new-rel", [sys.executable, "-c", "pass"],
                       root=root, load=lambda: (0, 0, 0), out=lambda _: None,
                       environ={"PATH": os.environ["PATH"]}))
    assert error is not None and "-rel" in str(error), f"a new -rel job was let run: {error}"


def release_ends_the_leftovers_of_a_jobs_dead_runs():
    """`release <job>` ends what still holds a run slot of the job once that run's wrapper is gone,
    when it runs from the job's own build dirs. A live run's lease, and another job's, are never
    touched."""
    root = queue_root()
    lanes.show_queue(root, {"slots": 3, "load_limit": 1000000.0}, out=lambda _: None)
    live = {"pid": os.getpid(), "identity": list(lanetest.identity(os.getpid()))}
    pids = [leased_daemon(root, 0, build_dir_sleeper(root, "orphan")),
            leased_daemon(root, 1, build_dir_sleeper(root, "orphan", suffix="")),
            leased_daemon(root, 2, build_dir_sleeper(root, "bystander"))]
    with lanes.queue_state(root) as state:
        state["holders"] = [dead_run(root, "orphan", 0),
                            {**live, "job": "orphan", "token": "t1", "slot": 1},
                            dead_run(root, "bystander", 2)]
    try:
        said = io.StringIO()
        with contextlib.redirect_stdout(said):
            code = lanes.main(["release", "orphan"])
        orphan, running, bystander = pids
        assert lanetest.identity(orphan) is None, \
            f"release left a dead run's daemon holding its slot: {said.getvalue()}"
        assert f"pid {orphan}" in said.getvalue(), said.getvalue()
        assert lanetest.identity(running) is not None, "release ended a LIVE run's process"
        assert lanetest.identity(bystander) is not None, "release ended ANOTHER job's leftover"
        assert code == 0, (code, said.getvalue())
        assert [h["slot"] for h in queue_snapshot(root)["holders"]] == [1, 2], \
            queue_snapshot(root)
    finally:
        for pid in pids:
            if lanetest.identity(pid):
                os.kill(pid, 9)
        with lanes.queue_state(root) as state:
            state["holders"] = []


def release_spares_a_killed_wrappers_live_command():
    """A run whose wrapper was killed while its command lives keeps its slot on purpose; release
    takes it for a live run and touches nothing it holds, the job's own test daemon included."""
    root = queue_root()
    lanes.show_queue(root, {"load_limit": 1000000.0}, out=lambda _: None)
    daemon_marker = os.path.join(root, "daemon")
    command_marker = os.path.join(root, "command")
    code = (detached(build_dir_sleeper(root, "busy"), daemon_marker) + "\n"
            f"import os,time; pathlib.Path({command_marker!r}).write_text(str(os.getpid())); "
            "time.sleep(60)")
    wrapper = queue_process(root, "busy", code)
    pids = []
    try:
        queue_wait(lambda: os.path.exists(command_marker) and os.path.exists(daemon_marker),
                   "the command and its daemon")
        for marker in (daemon_marker, command_marker):
            with open(marker) as fh:
                pids.append(int(fh.read()))
        # Wait, never communicate: the live command still holds the wrapper's pipes open.
        wrapper.kill()
        wrapper.wait(timeout=5)
        daemon, command = pids
        assert lanetest.identity(command) is not None, "control: the command died with its wrapper"
        said = io.StringIO()
        with contextlib.redirect_stdout(said):
            lanes.main(["release", "busy"])
        assert lanetest.identity(command) is not None, f"release ended a live command: {said}"
        assert lanetest.identity(daemon) is not None, \
            f"release ended the daemon of a run whose command still runs: {said.getvalue()}"
    finally:
        for pid in pids:
            if lanetest.identity(pid):
                os.kill(pid, 9)
        if wrapper.poll() is None:
            wrapper.kill()
            wrapper.wait(timeout=5)
    queue_wait(lambda: not queue_snapshot(root)["holders"], "busy lease released")


def renamed(exe, argv0):
    """`exe` started detached with `argv0` as the name it shows `ps`."""
    p = subprocess.Popen([argv0], executable=exe, start_new_session=True,
                         stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                         stderr=subprocess.DEVNULL, close_fds=False)
    return p.pid


def leftovers_are_judged_by_the_binary_never_its_name():
    """What decides is the file a process runs, never the name it gives itself: a binary from
    elsewhere naming itself after the job's daemon is kept, and the job's daemon under another
    name is ended."""
    root = queue_root()
    lanes.show_queue(root, {"slots": 2, "load_limit": 1000000.0}, out=lambda _: None)
    ours = build_dir_sleeper(root, "named")
    outside = build_dir_sleeper(os.path.join(root, "elsewhere"), "named")
    lease = lanes.queue_slot(root, 0)
    try:
        os.set_inheritable(lease.fileno(), True)
        impostor = renamed(outside, ours)
        disguised = renamed(ours, "/bin/sleep")
    finally:
        lease.close()
    try:
        assert lanetest.identity(impostor)[1] == ours, \
            f"control: ps does not show the impostor under the job's name: {lanetest.identity(impostor)}"
        notes = []
        lanes.end_leftovers("named", os.path.join(root, ".hylla-run-slot-0.lock"), root,
                            notes.append)
        assert lanetest.identity(impostor) is not None, \
            f"a binary from outside the job's build dirs was ended for its name: {notes}"
        assert lanetest.identity(disguised) is None, \
            f"the job's own binary under another name was kept: {notes}"
    finally:
        for pid in (impostor, disguised):
            if lanetest.identity(pid):
                os.kill(pid, 9)


def a_leftover_that_cannot_be_ended_never_hides_the_runs_exit():
    """A failure while ending leftovers is said, and the run still records and returns its
    command's own exit."""
    root = queue_root()
    lanes.show_queue(root, {"load_limit": 1000000.0}, out=lambda _: None)
    saved = lanetest.stop_lease_leftovers

    def broken(*_, **__):
        raise OSError("fixture: ps unreadable")

    lanetest.stop_lease_leftovers = broken
    notes = []
    try:
        code = lanes.queued_run("exits", [sys.executable, "-c", "raise SystemExit(5)"], root=root,
                                load=lambda: (0, 0, 0), out=notes.append,
                                environ={"PATH": os.environ["PATH"]})
    finally:
        lanetest.stop_lease_leftovers = saved
    assert code == 5, (code, notes)
    assert any("could not end" in n and "ps unreadable" in n for n in notes), notes
    with lanes.queue_history(root) as history:
        rows = [r for r in history["rows"] if r["job"] == "exits"]
    assert rows and rows[-1]["exit"] == 5, rows


def ending_leftovers_holds_the_queue_so_no_run_takes_the_slot():
    """While release ends a dead run's leftovers no run can be admitted: one admitted then could
    take the slot just freed and lose its own processes to the same pass."""
    root = queue_root()
    lanes.show_queue(root, {"slots": 2, "load_limit": 1000000.0}, out=lambda _: None)
    leftover = leased_daemon(root, 0, build_dir_sleeper(root, "held"))
    with lanes.queue_state(root) as state:
        state["holders"] = [dead_run(root, "held", 0)]
    seen = []
    saved = lanetest._term_all

    def watched(targets, report, *rest):
        with open(os.path.join(root, lanes.QUEUE_LOCK), "a+") as lock:
            try:
                fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
                seen.append("free")
                fcntl.flock(lock, fcntl.LOCK_UN)
            except BlockingIOError:
                seen.append("held")
        return saved(targets, report, *rest)

    lanetest._term_all = watched
    try:
        lanes.end_dead_runs_leftovers("held", root, lambda _: None)
    finally:
        lanetest._term_all = saved
        if lanetest.identity(leftover):
            os.kill(leftover, 9)
    assert seen == ["held"], f"the queue lock was {seen} while a leftover was ended"


def a_job_never_names_another_jobs_build_dir():
    """Each job's build dirs are its own: no job name ends in a build-dir suffix, so job `foo`'s
    `-rel` dir is never job `foo-rel`'s main one."""
    for suffix in reap.LANE_BUILD_SUFFIXES:
        if suffix:
            assert not lanetest.valid_job("foo" + suffix), suffix
    assert lanetest.valid_job("foo-real") and lanetest.valid_job("relay"), "control"


def lanetest_release_ends_a_dead_runs_leftovers():
    """The leftover pass holds the run queue's lock and ends processes, so it is opt-in: a
    library `lanetest.release` (a test's, on any root) leaves a dead run's leftover alone, and a
    release that asks for it, as every release command does, ends it."""
    root = queue_root()
    leftover = leased_daemon(root, 0, build_dir_sleeper(root, "hooked"))
    with lanes.queue_state(root) as state:
        state["holders"] = [dead_run(root, "hooked", 0)]
    try:
        report = lanetest.release("hooked", root)
        assert lanetest.identity(leftover) is not None, \
            f"a library release ran the leftover pass and ended it: {report}"
        report = lanetest.release("hooked", root, leftovers=True)
        assert lanetest.identity(leftover) is None, f"lanetest.release left it running: {report}"
        assert any(f"pid {leftover}" in k for k in report["leftovers"]["killed"]), report
    finally:
        if lanetest.identity(leftover):
            os.kill(leftover, 9)


def queue_reads_the_system_without_the_callers_path():
    """A caller whose PATH lacks the system admin dirs (a trimmed shell's, a hook's) still waits
    behind a holder and has it named: the queue finds its system tools by their own paths."""
    root = queue_root()
    lanes.show_queue(root, {"load_limit": 1000000.0, "wait_s": 0.5}, out=lambda _: None)
    marker = os.path.join(root, "holder")
    code = ("import subprocess,sys,pathlib; "
            "p=subprocess.Popen([sys.executable,'-c','import time; time.sleep(30)'], "
            "close_fds=False, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, "
            "stderr=subprocess.DEVNULL); "
            f"pathlib.Path({marker!r}).write_text(str(p.pid))")
    process = queue_process(root, "holder", code)
    child = None
    trimmed = os.pathsep.join(d for d in os.environ.get("PATH", "").split(os.pathsep)
                              if os.path.realpath(d) not in ("/usr/sbin", "/sbin"))
    try:
        stdout, stderr = process.communicate(timeout=15)
        assert process.returncode == 0, (stdout, stderr)
        with open(marker) as fh:
            child = int(fh.read())
        assert shutil.which("lsof", path=trimmed) is None, f"control: lsof is on {trimmed}"
        blocked = queue_process(root, "nopath", "exit(0)", path=trimmed)
        stdout, stderr = blocked.communicate(timeout=15)
        assert blocked.returncode != 0 and f"job holder slot 0 pids {child}" in stderr, \
            (stdout, stderr)
        assert "admitted" not in stdout, (stdout, stderr)
    finally:
        if child and lanetest.identity(child):
            os.kill(child, 9)
        if process.poll() is None:
            process.kill()
        process.communicate(timeout=5)
    queue_wait(lambda: not queue_snapshot(root)["holders"], "holder lease released")


def system_tools_are_declared_by_absolute_path():
    """Each system tool the queue runs is an absolute path, and one missing there fails loud
    naming that path, never a lookup on the caller's PATH."""
    for name, path in (("lsof", lanetest.LSOF), ("ps", lanetest.PS)):
        assert os.path.isabs(path) and os.path.basename(path) == name, (name, path)
        assert os.access(path, os.X_OK), f"{path} is not on this host"
    root = queue_root()
    saved = lanetest.LSOF
    lanetest.LSOF = os.path.join(BOX, "no-such-lsof")
    try:
        _, error = attempt(lambda: lanes.queue_holder(root, {"job": "x", "slot": 0}))
    finally:
        lanetest.LSOF = saved
    assert isinstance(error, lanes.LaneError) and os.path.join(BOX, "no-such-lsof") in str(error), \
        error


def a_named_case_runs_alone():
    """`--case` runs exactly the cases named and no other, and refuses a name that is no case."""
    here = os.path.abspath(__file__)
    ran = subprocess.run([sys.executable, "-B", here, "--case",
                          "system_tools_are_declared_by_absolute_path"],
                         capture_output=True, text=True, timeout=300)
    passed = [line for line in ran.stdout.splitlines() if line.startswith("PASS ")]
    assert ran.returncode == 0 and passed == ["PASS system_tools_are_declared_by_absolute_path"], \
        f"--case ran {passed} (exit {ran.returncode}): {ran.stderr[-400:]}"
    bad = subprocess.run([sys.executable, "-B", here, "--case", "no_such_case"],
                         capture_output=True, text=True, timeout=300)
    assert bad.returncode == 2 and "no_such_case" in bad.stderr and "PASS" not in bad.stdout, \
        f"an unknown case gave exit {bad.returncode}: {bad.stdout[-200:]} {bad.stderr[-200:]}"


QUEUE_CASES = (queue_run_ends_its_own_build_dir_leftovers,
               release_ends_the_leftovers_of_a_jobs_dead_runs,
               release_spares_a_killed_wrappers_live_command,
               leftovers_are_judged_by_the_binary_never_its_name,
               a_leftover_that_cannot_be_ended_never_hides_the_runs_exit,
               ending_leftovers_holds_the_queue_so_no_run_takes_the_slot,
               a_job_never_names_another_jobs_build_dir,
               lanetest_release_ends_a_dead_runs_leftovers,
               a_stale_command_record_never_marks_a_live_run_gone,
               leftovers_share_one_grace,
               the_bound_covers_every_run_slot_and_is_said_once,
               a_ps_timeout_after_a_term_keeps_what_was_signalled,
               a_prune_reads_no_waiter_after_a_ps_timeout,
               slow_ps_looks_never_end_the_wait,
               a_slow_ps_on_the_runs_own_pid_is_a_slow_look,
               a_run_whose_own_pid_reads_gone_fails_naming_it,
               a_run_that_outranks_an_unreadable_waiter_is_admitted,
               a_slow_ps_at_the_command_record_keeps_the_runs_exit,
               slots_change_is_saved_before_anything_is_printed,
               slots_change_is_saved_when_the_holder_lookup_fails,
               every_queue_line_prints_before_a_failed_lookup_is_raised,
               a_garbled_lsof_answer_says_the_read_failed,
               a_failed_holder_lookup_never_ends_a_wait,
               the_port_listener_takes_only_lsofs_pid_list,
               held_settings_takes_only_lsofs_record_of_the_pid,
               held_settings_reads_a_line_break_name_as_one_line,
               a_failed_orphan_listing_is_a_named_failure,
               a_slow_ps_at_the_start_is_asked_again,
               a_stored_entry_from_an_older_name_rule_still_loads,
               queue_reads_the_system_without_the_callers_path,
               system_tools_are_declared_by_absolute_path,
               queue_head_ticket_blocks_a_free_slot, queue_names_background_descendants,
               queue_uses_two_slots_and_recovers_killed_children_and_waiters,
               queue_rejects_bad_state_and_cleans_spawn_failure,
               queue_serializes_fifo_and_keeps_a_killed_wrappers_child,
               queue_waits_for_load_and_reports_timeout, queue_cli_settings_and_real_load,
               a_named_case_runs_alone, no_child_python_writes_bytecode_beside_the_guards)


REAL_QUEUE_CWD = lanes.queue_cwd


@contextlib.contextmanager
def no_target_env():
    """The suite's own CARGO_TARGET_DIR (the lane's, outside a case's root) never reaches a run:
    a run refuses a target dir outside its root."""
    names = lanes._hook("cargo_target_guard").TARGET_VARS + lanes.BUDGET_VARS
    saved = {k: os.environ.pop(k) for k in names if k in os.environ}
    try:
        yield
    finally:
        os.environ.update(saved)


def env_probe(root, name="child-env.json"):
    """(argv that writes its env as JSON, the file it writes)."""
    dump = os.path.join(root, name)
    return [sys.executable, "-c",
            f"import json,os; json.dump(dict(os.environ), open({dump!r}, 'w'))"], dump


def held_by(root, count):
    """`count` live holders on slots 0.. with their leases held, as other runs would be."""
    leases = [lanes.queue_slot(root, n) for n in range(count)]
    identity = list(lanetest.identity(os.getpid()))
    with lanes.queue_state(root) as state:
        state["holders"] = [{"pid": os.getpid(), "identity": identity, "job": f"held-{n}",
                             "token": f"held-{n}", "slot": n} for n in range(count)]
    return leases


def budget_is_a_share_of_the_cores_by_holders():
    for holders, cores, want in ((1, 12, 12), (2, 12, 6), (6, 12, 2), (13, 12, 1), (3, 1, 1)):
        got = lanes.run_budget(holders, cores)
        assert got == want, f"run_budget({holders}, {cores}) = {got}, not {want}"
    root = queue_root()
    lanes.show_queue(root, {"slots": 4, "load_limit": 1000000.0}, cores=12,
                     out=lambda _: None)
    for before, want in ((0, 12), (1, 6), (3, 3)):
        leases = held_by(root, before)
        try:
            command, dump = env_probe(root)
            notes = []
            code = lanes.queued_run("budget", command, root=root, load=lambda: (0, 0, 0),
                                    out=notes.append, cores=12, environ={"PATH": os.environ["PATH"]})
            assert code == 0, notes
            with open(dump) as fh:
                env = json.load(fh)
            got = {k: env.get(k) for k in lanes.BUDGET_VARS}
            # The budget only lowers a tool: Playwright's own default is half the cores
            # (TestConfig.workers) and Stryker's is app/stryker.config.mjs's 4.
            assert got == {**{k: str(want) for k in lanes.BUDGET_VARS},
                           "PLAYWRIGHT_WORKERS": str(min(want, 6)),
                           "STRYKER_CONCURRENCY": str(min(want, 4))}, (before, got, notes)
            assert any(f"holder {before + 1} of 4; budget {want}" in n for n in notes), notes
        finally:
            for lease in leases:
                lease.close()
            with lanes.queue_state(root) as state:
                state["holders"] = []
    # The ruling keeps the slot count: a run never changes it.
    assert queue_snapshot(root)["settings"]["slots"] == 4
    assert lanes.QUEUE_DEFAULTS["slots"] == 2, lanes.QUEUE_DEFAULTS


def budget_caps_a_higher_caller_value_loudly():
    root = queue_root()
    lanes.show_queue(root, {"slots": 4, "load_limit": 1000000.0}, cores=12,
                     out=lambda _: None)
    command, dump = env_probe(root)
    notes = []
    environ = {"PATH": os.environ["PATH"], "CARGO_BUILD_JOBS": "64",
               "NEXTEST_TEST_THREADS": "num-cpus", "PLAYWRIGHT_WORKERS": "1",
               "STRYKER_CONCURRENCY": "99"}
    assert lanes.queued_run("caps", command, root=root, load=lambda: (0, 0, 0), out=notes.append,
                            cores=4, environ=environ) == 0, notes
    with open(dump) as fh:
        env = json.load(fh)
    got = {k: env[k] for k in lanes.BUDGET_VARS}
    assert got == {"CARGO_BUILD_JOBS": "4", "NEXTEST_TEST_THREADS": "4",
                   "PLAYWRIGHT_WORKERS": "1", "STRYKER_CONCURRENCY": "4",
                   "RUST_TEST_THREADS": "4"}, got
    for line in ("run caps: CARGO_BUILD_JOBS=64 asked, capped to this run's budget 4",
                 "run caps: STRYKER_CONCURRENCY=99 asked, capped to this run's budget 4",
                 "run caps: PLAYWRIGHT_WORKERS=1 kept, the caller's own (budget 4)"):
        assert line in notes, (line, notes)
    marker = os.path.join(root, "must-not-run")
    touch = [sys.executable, "-c", f"import pathlib; pathlib.Path({marker!r}).touch()"]
    _, error = attempt(lambda: lanes.queued_run(
        "caps", touch, root=root, load=lambda: (0, 0, 0), out=lambda _: None, cores=4,
        environ={**environ, "CARGO_BUILD_JOBS": "lots"}))
    assert isinstance(error, lanes.LaneError) and "CARGO_BUILD_JOBS='lots'" in str(error), error
    # A job flag outranks CARGO_BUILD_JOBS, so it cannot be capped through the env: refused.
    _, error = attempt(lambda: lanes.queued_run(
        "caps", ["bash", "-c", f"cargo build -j 64 && {shlex.join(touch)}"], root=root,
        load=lambda: (0, 0, 0), out=lambda _: None, cores=4,
        environ={"PATH": os.environ["PATH"],
                 "CARGO_TARGET_DIR": os.path.join(root, "hylla-gate-lane-caps")}))
    # Over this host's cores too, so the cargo hook's own job rule refuses it first.
    assert isinstance(error, lanes.LaneError) and "job count '64'" in str(error) \
        and "cargo_target_guard's rule" in str(error), error
    assert not os.path.exists(marker), "a refused run started its command"


def history_records_every_field_and_the_peaks():
    root = queue_root()
    lanes.show_queue(root, {"slots": 4, "load_limit": 1000000.0}, cores=12,
                     out=lambda _: None)
    loads = iter([(5.0, 4.0, 3.0)] + [(v, v / 2, 1.0) for v in (7.0, 30.0, 9.0)]
                 + [(9.0, 4.5, 1.0)] * 100)
    counts = iter([1, 4, 2] + [2] * 100)
    stamps = iter(range(1000, 2000, 7))
    code = lanes.queued_run("hist", [sys.executable, "-c", "import time; time.sleep(0.6)"],
                            root=root, load=lambda: next(loads), out=lambda _: None,
                            procs=lambda pid: next(counts), wall=lambda: next(stamps),
                            sample_s=0.1, environ={"PATH": os.environ["PATH"]})
    assert code == 0
    with lanes.queue_history(root) as history:
        rows = list(history["rows"])
    assert len(rows) == 1, rows
    row = rows[0]
    assert set(row) == set(lanes.HISTORY_FIELDS), sorted(row)
    assert row["job"] == "hist" and row["program"] == os.path.basename(sys.executable), row
    assert row["load_at_admission"] == [5.0, 4.0, 3.0], row
    assert row["peak_load1"] == 30.0 and row["peak_load5"] == 15.0, row
    assert row["peak_procs"] == 4 and row["samples"] >= 3, row
    assert row["admitted_at"] == "1970-01-01T00:16:40Z" and row["ended_at"], row
    assert row["exit"] == 0 and row["budget"] >= 1 and row["holders"] == 1, row
    code = lanes.queued_run("hist", [sys.executable, "-c", "raise SystemExit(5)"], root=root,
                            load=lambda: (0, 0, 0), out=lambda _: None,
                            environ={"PATH": os.environ["PATH"]})
    with lanes.queue_history(root) as history:
        assert history["rows"][-1]["exit"] == 5 == code, history["rows"][-1]
    # The real process count: a command and the two sleeps it starts.
    starter = subprocess.Popen([sys.executable, "-c",
                                "import subprocess,sys,time; "
                                "[subprocess.Popen(['/bin/sleep','5']) for _ in range(2)]; "
                                "time.sleep(5)"])
    try:
        deadline = time.monotonic() + 10
        count = 0
        while count < 3 and time.monotonic() < deadline:
            count = lanes.run_procs(starter.pid)
            time.sleep(0.05)
        assert count == 3, f"run_procs counted {count}, not the command and its two children"
    finally:
        subprocess.run(["pkill", "-P", str(starter.pid)])
        starter.kill()
        starter.wait()
    # Bounded, and the drop is counted and said.
    saved = lanes.HISTORY_BOUND
    lanes.HISTORY_BOUND = 3
    try:
        for n in range(4):
            lanes.history_write(root, {**row, "token": f"extra-{n}"})
        notes = []
        lanes.show_history(root, count=0, out=notes.append)
    finally:
        lanes.HISTORY_BOUND = saved
    assert notes[0].startswith("history: 3 rows kept (bound 3, oldest dropped first); "
                               "3 older rows dropped"), notes
    assert len(notes) == 4 and "job hist" in notes[1] and "peak load1 30.0" in notes[1], notes


def lane_tool_paths_preserve_precedence_and_shell_quoting():
    from unittest.mock import patch
    import shlex

    root = queue_root()
    foreign_parent = tempfile.mkdtemp(dir=BOX, prefix="foreign-path-env-")
    foreign_repo = os.path.join(foreign_parent, "bage")
    os.mkdir(foreign_repo)
    git("init", "-q", "-b", "main", cwd=foreign_repo)
    home = os.path.join(BOX, "home with 'quotes' $literal")
    cargo = os.path.join(home, ".cargo", "bin")
    go = os.path.join(home, "go", "bin")
    govm = os.path.join(home, ".govm", "shim")
    local = os.path.join(home, ".local", "bin")
    python = "/opt/homebrew/opt/python@3.14/libexec/bin"
    cases = (
        ([python, "/usr/bin"],
         [cargo, python, "/usr/bin", go, govm, local,
          "/opt/homebrew/bin", "/bin", "/usr/sbin", "/sbin"]),
        ([cargo, python, go, govm, local,
          "/opt/homebrew/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"],
         [cargo, python, go, govm, local,
          "/opt/homebrew/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"]),
        ([python, go, cargo, "/sbin", govm, "/usr/bin", local],
         [cargo, python, go, "/sbin", govm, "/usr/bin", local,
          "/opt/homebrew/bin", "/bin", "/usr/sbin"]),
        ([python, "", "/usr/bin", "/usr/bin"],
         [cargo, python, "", "/usr/bin", "/usr/bin", go, govm, local,
          "/opt/homebrew/bin", "/bin", "/usr/sbin", "/sbin"]),
        ([""], [cargo, "", go, govm, local,
                "/opt/homebrew/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"]),
    )
    git_executable = shutil.which("git")
    assert git_executable is not None, "Git is required for real repository resolution"
    real_run = subprocess.run

    def resolved_git(argv, *args, **kwargs):
        # Empty PATH is test data, not the search path for the prerequisite Git executable.
        if argv[0] == "git":
            argv = [git_executable, *argv[1:]]
        return real_run(argv, *args, **kwargs)

    with patch.object(lanes, "CARGO_BIN", cargo):
        for before, after in cases:
            path = os.pathsep.join(before)
            expected = os.pathsep.join(after)
            assert lanes.tool_path(path, home=home) == expected
            assert lanes.tool_path(expected, home=home) == expected
            with patch.dict(os.environ, {"HOME": home}):
                runtime = lanes.run_env("envjob", BOX, root,
                                        environ={"PATH": path}, out=lambda _: None)
                assert runtime["PATH"] == expected, runtime
                with patch.dict(os.environ, {"PATH": path}), \
                        patch.object(subprocess, "run", side_effect=resolved_git):
                    for foreign in (False, True):
                        repo = foreign_repo if foreign else reap.REPO
                        emitted = lanes.env_lines("envjob", root, repo=repo,
                                                  foreign=foreign)
                        tokens = shlex.split(emitted[0])
                        assert tokens[:2] == ["export", "PATH=" + expected], emitted[0]
                main = lanes.run_env("envjob", BOX, root, main=True,
                                     environ={"PATH": path}, out=lambda _: None)
                assert main["PATH"] == expected, main


def run_applies_the_lane_env_and_its_target_rules():
    root = queue_root()
    job = "envjob"
    lane = lanes._lane_path(reap.REPO, job)
    notes = []
    env = lanes.run_env(job, BOX, root, environ={"PATH": "/usr/bin",
                                                 "CARGO_INCREMENTAL": "1"}, out=notes.append)
    want = lanes.lane_vars(job, "workspace", root, jobs=False)
    assert {k: env.get(k) for k in want} == want, env
    assert env["PATH"].split(os.pathsep)[0] == lanes.CARGO_BIN, env["PATH"]
    assert f"run {job}: CARGO_INCREMENTAL=1 replaced by the lane's 0" in notes, notes
    for sub, set_name in (("app/src-tauri/src", "tauri"), ("mobile/src-tauri", "mobile"),
                          ("app/src", "workspace"), ("crates/x", "workspace")):
        got = lanes.run_env(job, os.path.join(lane, sub), root, environ={}, out=lambda _: None)
        assert got["CARGO_TARGET_DIR"] == lanes.lane_target(root, job, set_name), (sub, got)
        assert (lanes.PDFIUM_DIR_VAR in got) == (set_name == "workspace"), (sub, got)
    # The env line `lanes.py env` prints is the same derivation.
    lines = lanes.env_lines(job, root)
    foreign_parent = tempfile.mkdtemp(dir=BOX, prefix="foreign-env-")
    foreign_repo = os.path.join(foreign_parent, "bage")
    os.mkdir(foreign_repo)
    git("init", "-q", "-b", "main", cwd=foreign_repo)
    for foreign in (False, True):
        repo = foreign_repo if foreign else reap.REPO
        emitted = lanes.env_lines(job, root, repo=repo, foreign=foreign)
        assert not any(f"{lanes.JOBS_VAR}=" in line for line in emitted), emitted
    assert f"CARGO_TARGET_DIR={lanes.lane_target(root, job, 'tauri')} " in lines[1], lines
    own = os.path.join(root, "hylla-gate-lane-other")
    notes = []
    got = lanes.run_env(job, BOX, root, environ={"CARGO_TARGET_DIR": own}, out=notes.append)
    assert got["CARGO_TARGET_DIR"] == own, got
    assert any(f"CARGO_TARGET_DIR={own} kept" in n for n in notes), notes
    for name in lanes._hook("cargo_target_guard").TARGET_VARS:
        _, error = attempt(lambda n=name: lanes.run_env(job, BOX, root,
                                                        environ={n: "/private/tmp/elsewhere"},
                                                        out=lambda _: None))
        assert isinstance(error, lanes.LaneError) and name in str(error), (name, error)
    # The scratch root reaches the child, so a local run never takes a suite's temp-dir fallback
    # (the Tauri suites' test-app wrappers): unset by the caller, or set elsewhere.
    for given in ({}, {reap.SCRATCH_VAR: "/private/tmp/elsewhere"}):
        got = lanes.run_env(job, BOX, root, environ=dict(given), out=lambda _: None)
        assert got[reap.SCRATCH_VAR] == root, (given, got)
    assert f"{reap.SCRATCH_VAR}={root}" in lines[0], lines
    notes = []
    got = lanes.run_env(job, BOX, root, main=True, environ={"PATH": "/usr/bin"}, out=notes.append)
    assert got == {"PATH": lanes.tool_path("/usr/bin"), reap.SCRATCH_VAR: root} \
        and "no lane env applied" in notes[0], (got, notes)


def run_mutants_uses_the_shared_target_fence():
    root = queue_root()
    baseline = os.path.join(root, "hylla-gate-lane-probe")
    isolated = baseline + "-mutants"
    env = {"CARGO_HOME": os.path.join(root, "empty-cargo-home")}
    for command in (["cargo", "mutants", "--in-place"],
                    ["cargo-mutants", "mutants", "--in-place"]):
        why, invocations = lanes.cargo_refusal(
            command, BOX, {**env, "CARGO_TARGET_DIR": isolated}, root)
        assert why is None and invocations, (command, why, invocations)
        why, invocations = lanes.cargo_refusal(
            command, BOX, {**env, "CARGO_TARGET_DIR": baseline}, root)
        assert why is not None and "mut" in why.lower(), (command, why, invocations)


def run_mutants_refuses_foreign_lane_target():
    root = queue_root()
    env = {"CARGO_HOME": os.path.join(root, "empty-cargo-home"),
           "CARGO_TARGET_DIR": os.path.join(root, "bage-gate-lane-probe-mutants")}
    why, invocations = lanes.cargo_refusal(["cargo", "mutants", "--in-place"], BOX, env, root)
    assert why is not None and "mut" in why.lower(), (why, invocations)
    why, invocations = lanes.cargo_refusal(["cargo", "build"], BOX, env, root)
    assert why is None and invocations, (why, invocations)


def queued_mutation_identity_fixture():
    """Real worktrees keep a target-identity failure distinct from a missing lane."""
    repo, root = make_case("queued-mutation-identity")
    for job in ("muta", "mutb"):
        git("worktree", "add", "-q", "--detach", lanes._lane_path(repo, job), "HEAD", cwd=repo)
    permissive_guards(root)
    return repo, root


def queued_mutation_identity_probe(repo, root, command, env, main, rejected):
    """Keep the target guard real and stop before the exact mutation command can run."""
    from unittest.mock import patch
    events, notes = [], []
    real_state, real_popen = lanes.queue_state, lanes.subprocess.Popen

    class QueueBoundary(RuntimeError):
        pass

    class LaunchBoundary(RuntimeError):
        pass

    def state(*args, **kwargs):
        events.append("queue")
        if rejected:
            raise QueueBoundary("mutation reached queue before target identity refusal")
        return real_state(*args, **kwargs)

    def load():
        events.append("load")
        return (0, 0, 0)

    def launch(argv, *args, **kwargs):
        keeper = (len(argv) >= 6 and argv[0:2] == [sys.executable, '-B']
                  and argv[2] == os.path.join(TOOLS, 'queued_run_witness.py')
                  and argv[5:] == command)
        if argv != command and not keeper:
            return real_popen(argv, *args, **kwargs)
        events.append("launch")
        assert events.index("queue") < events.index("load") < events.index("launch"), events
        assert any("admitted;" in line for line in notes), notes
        expected_cwd = repo if main else lanes._lane_path(repo, "muta")
        assert os.path.realpath(kwargs["cwd"]) == os.path.realpath(expected_cwd), kwargs
        assert kwargs["env"]["CARGO_TARGET_DIR"] == env["CARGO_TARGET_DIR"], kwargs
        raise LaunchBoundary("mutation external launch boundary")

    with patch.object(reap, "REPO", repo), \
            patch.object(lanes, "queue_cwd", REAL_QUEUE_CWD), \
            patch.object(lanes, "queue_state", side_effect=state), \
            patch.object(lanes.subprocess, "Popen", side_effect=launch):
        code, error = attempt(lambda: lanes.queued_run(
            "muta", command, root=root, main=main, load=load, out=notes.append,
            cores=4, environ=env))
    detail = (command, main, env, code, error, events, notes)
    if rejected:
        assert isinstance(error, lanes.LaneError), ("missing mutation LaneError", detail)
        assert "mut" in str(error).lower(), detail
        assert not events, ("mutation refusal came after queue/load/launch", detail)
        assert not any("admitted;" in line for line in notes), detail
    else:
        assert type(error) is LaunchBoundary, detail
        # Failed-launch cleanup can access the queue after the launch sentinel.
        assert events.count("launch") == 1, detail
        assert events.index("queue") < events.index("load") < events.index("launch"), detail


def queued_mutation_identity_inputs(root, target_job):
    target = lanes.lane_target(root, target_job, "workspace") + "-mutants"
    return {"PATH": os.environ["PATH"],
            "CARGO_HOME": os.path.join(root, "empty-mutation-cargo-home"),
            "CARGO_TARGET_DIR": target}


def queued_mutation_own_targets_reach_admitted_launch():
    repo, root = queued_mutation_identity_fixture()
    env = queued_mutation_identity_inputs(root, "muta")
    for main in (False, True):
        for command in (["cargo", "mutants", "--in-place"],
                        ["cargo-mutants", "mutants", "--in-place"]):
            queued_mutation_identity_probe(repo, root, command, env, main, rejected=False)


def queued_mutation_targets_keep_the_requested_job_identity():
    repo, root = queued_mutation_identity_fixture()
    env = queued_mutation_identity_inputs(root, "mutb")
    errors = []
    for main in (False, True):
        for command in (["cargo", "mutants", "--in-place"],
                        ["cargo-mutants", "mutants", "--in-place"]):
            _, error = attempt(lambda: queued_mutation_identity_probe(
                repo, root, command, env, main, rejected=True))
            if error is not None:
                errors.append(str(error))
    assert not errors, "\n".join(errors)


def queued_mutation_forwarded_own_targets_reach_admitted_launch():
    repo, root = queued_mutation_identity_fixture()
    env = queued_mutation_identity_inputs(root, "muta")
    target = env["CARGO_TARGET_DIR"]
    for main in (False, True):
        for command in (
                ["cargo", "mutants", "--in-place", "--target-dir", target],
                ["cargo-mutants", "mutants", "--in-place",
                 "--cargo-arg=--config", f'--cargo-arg=build.target-dir="{target}"']):
            queued_mutation_identity_probe(repo, root, command, env, main, rejected=False)


def queued_mutation_forwarded_targets_keep_the_requested_job_identity():
    repo, root = queued_mutation_identity_fixture()
    env = queued_mutation_identity_inputs(root, "muta")
    target = queued_mutation_identity_inputs(root, "mutb")["CARGO_TARGET_DIR"]
    errors = []
    for main in (False, True):
        for command in (
                ["cargo", "mutants", "--in-place", "--target-dir", target],
                ["cargo-mutants", "mutants", "--in-place",
                 "--cargo-arg=--config", f'--cargo-arg=build.target-dir="{target}"']):
            _, error = attempt(lambda: queued_mutation_identity_probe(
                repo, root, command, env, main, rejected=True))
            if error is not None:
                errors.append(str(error))
    assert not errors, "\n".join(errors)


def run_refuses_cargo_outside_the_root_before_it_starts():
    root = queue_root()
    lanes.show_queue(root, {"load_limit": 1000000.0}, out=lambda _: None)
    marker = os.path.join(root, "must-not-run")
    touch = shlex.join([sys.executable, "-c", f"import pathlib; pathlib.Path({marker!r}).touch()"])
    for command in (["bash", "-c", f"CARGO_TARGET_DIR=/private/tmp/x cargo build; {touch}"],
                    ["bash", "-c", f"cargo build --target-dir /private/tmp/x; {touch}"],
                    ["cargo", "build", "--target-dir", "/private/tmp/x"]):
        _, error = attempt(lambda c=command: lanes.queued_run(
            "refuse", c, root=root, load=lambda: (0, 0, 0), out=lambda _: None,
            environ={"PATH": os.environ["PATH"]}))
        assert isinstance(error, lanes.LaneError) and "cargo_target_guard" in str(error) \
            and "/private/tmp/x" in str(error), (command, error)
        assert not os.path.exists(marker), command
        assert not queue_snapshot(root)["waiters"], command
    # Control: read-only cargo runs.
    assert lanes.queued_run("refuse", ["bash", "-c", f"cargo --version >/dev/null; {touch}"],
                            root=root, load=lambda: (0, 0, 0), out=lambda _: None,
                            environ={"PATH": os.environ["PATH"]}) == 0
    assert os.path.exists(marker)


def run_builds_into_the_lanes_dir_never_its_checkout():
    repo, root = make_case("runtarget")
    lane = lanes._lane_path(repo, "runtarget")
    git("worktree", "add", "-q", "--detach", lane, "HEAD", cwd=repo)
    permissive_guards(root)
    lanes.show_queue(root, {"load_limit": 1000000.0}, out=lambda _: None)
    from unittest.mock import patch
    with patch.object(lanes, "queue_cwd", REAL_QUEUE_CWD), patch.object(reap, "REPO", repo):
        code = lanes.queued_run("runtarget", ["cargo", "build", "--offline", "-q"], root=root,
                                load=lambda: (0, 0, 0), out=lambda _: None)
    assert code == 0
    assert not os.path.exists(os.path.join(lane, "target")), "the run built into the lane"
    built = os.path.join(lanes.lane_target(root, "runtarget", "workspace"), "debug", "app")
    assert os.path.isfile(built), f"no binary at {built}"


def simulator_boots_take_the_one_boot_slot():
    root = queue_root()
    lanes.show_queue(root, {"slots": 4, "load_limit": 1000000.0}, cores=12,
                     out=lambda _: None)
    fake = os.path.join(root, "bin")
    marker = os.path.join(root, "booted")
    write(os.path.join(fake, "xcrun"), f"#!/bin/sh\necho \"$@\" >> {marker}\n")
    os.chmod(os.path.join(fake, "xcrun"), 0o755)
    xcrun = os.path.join(fake, "xcrun")
    assert lanes.boots_simulator([xcrun, "simctl", "boot", "X"])
    assert lanes.boots_simulator(["bash", "-c", f"{xcrun} simctl bootstatus X -b"])
    assert not lanes.boots_simulator([xcrun, "simctl", "list"])
    from unittest.mock import patch
    lock = open(os.path.join(root, lanes.SIM_BOOT_LOCK), "a+")
    fcntl.flock(lock, fcntl.LOCK_EX)
    try:
        with patch.object(lanes, "SIM_BOOT_WAIT_S", 0.3), patch.object(lanes, "SIM_BOOT_POLL_S",
                                                                         0.05):
            _, error = attempt(lambda: lanes.queued_run(
                "boot", [xcrun, "simctl", "boot", "X"], root=root, load=lambda: (0, 0, 0),
                out=lambda _: None, environ={"PATH": os.environ["PATH"]}))
            assert isinstance(error, lanes.LaneError) and "boot slot" in str(error), error
            assert not os.path.exists(marker), "a second boot ran while one held the slot"
            # A command that boots nothing is not held by the boot slot.
            assert lanes.queued_run("noboot", [xcrun, "simctl", "list"], root=root,
                                    load=lambda: (0, 0, 0), out=lambda _: None,
                                    environ={"PATH": os.environ["PATH"]}) == 0
            import devices
            created = []
            with patch.object(devices, "sim_create",
                              lambda job, **kw: created.append(job) or "UDID"):
                _, error = attempt(lambda: devices.main(["sim", "create", "devboot",
                                                         "--device-type", "t", "--runtime", "r",
                                                         "--boot"]))
                assert isinstance(error, devices.DeviceError) and "boot slot" in str(error), error
                assert not created, "devices.py booted while the slot was held"
    finally:
        lock.close()
    assert lanes.queued_run("boot", [xcrun, "simctl", "boot", "X"], root=root,
                            load=lambda: (0, 0, 0), out=lambda _: None,
                            environ={"PATH": os.environ["PATH"]}) == 0
    with open(marker) as fh:
        assert fh.read().splitlines() == ["simctl list", "simctl boot X"]
    import devices
    created = []
    # The machine's own load is not this case's subject.
    with patch.object(devices, "sim_create", lambda job, **kw: created.append(job) or "UDID"), \
            patch.object(lanes, "sim_boot_look", lambda root, load1: (True, "clear")):
        assert devices.main(["sim", "create", "devboot", "--device-type", "t", "--runtime", "r",
                             "--boot"]) == 0
    assert created == ["devboot"]


def sim_boot_accepts_load94_under_declared108():
    root = queue_root()
    lanes.write_sim_boot_limit(root, 108.0)
    with lanes.sim_boot_slot("load94", root, load=lambda: (94.0, 200.0, 200.0), wait_s=0):
        pass


def sim_boot_waits_at_load110_over_declared108():
    root = queue_root()
    lanes.write_sim_boot_limit(root, 108.0)
    notes = io.StringIO()
    with contextlib.redirect_stdout(notes):
        _, error = attempt(lambda: _sim_boot_once(root, 110.0))
    assert isinstance(error, lanes.LaneError), error
    assert "limit 108" in str(error), error
    # Refusal must release the same boot lock.
    _sim_boot_once(root, 0.0)


def _sim_boot_once(root, current):
    with lanes.sim_boot_slot("declared", root, load=lambda: (current, 0.0, 0.0), wait_s=0):
        pass


def sim_boot_honors_changed_declared_limit():
    root = queue_root()
    lanes.write_sim_boot_limit(root, 90.0)
    ticks, sleeps = [0.0], []

    def change_limit(seconds):
        sleeps.append(seconds)
        lanes.write_sim_boot_limit(root, 108.0)
        ticks[0] += seconds

    with contextlib.redirect_stdout(io.StringIO()):
        with lanes.sim_boot_slot("changed", root, load=lambda: (94.0, 0.0, 0.0),
                                 wait_s=1, poll_s=0.1, sleep=change_limit,
                                 clock=lambda: ticks[0]):
            assert sleeps == [0.1], sleeps
    lanes.write_sim_boot_limit(root, 90.0)
    _, error = attempt(lambda: _sim_boot_once(root, 94.0))
    assert isinstance(error, lanes.LaneError) and "limit 90" in str(error), error


def budget_run(root, job, command, cores=4, out=None, environ=None):
    """(exit, error, notes) of a queued run with a stubbed idle load."""
    notes = []
    code, error = attempt(lambda: lanes.queued_run(
        job, command, root=root, load=lambda: (0, 0, 0), out=out or notes.append, cores=cores,
        environ={"PATH": os.environ["PATH"], **(environ or {})}))
    return code, error, notes


def budget_refuses_a_value_the_command_raises_itself():
    root = queue_root()
    lanes.show_queue(root, {"slots": 4, "load_limit": 1000000.0}, cores=12,
                     out=lambda _: None)
    marker = os.path.join(root, "must-not-run")
    touch = shlex.join([sys.executable, "-c", f"import pathlib; pathlib.Path({marker!r}).touch()"])
    # Alone on 4 cores the budget is 4: a value of 5 can never be given, so it refuses before the
    # wait, and 4 stands, said.
    for over, at in (
            (["env", "CARGO_BUILD_JOBS=5", "bash", "-c", touch],
             ["env", "CARGO_BUILD_JOBS=4", "bash", "-c", touch]),
            (["bash", "-c", f"CARGO_BUILD_JOBS=4 NEXTEST_TEST_THREADS=5 {touch}"],
             ["bash", "-c", f"CARGO_BUILD_JOBS=4 NEXTEST_TEST_THREADS=4 {touch}"]),
            (["bash", "-c", f"export STRYKER_CONCURRENCY=5; {touch}"],
             ["bash", "-c", f"export STRYKER_CONCURRENCY=4; {touch}"]),
            (["bash", "-c", f"PLAYWRIGHT_WORKERS=lots {touch}"], None)):
        _, error, _ = budget_run(root, "own", over)
        assert isinstance(error, lanes.LaneError) and "before the wait" in str(error) \
            and "cannot be capped from outside" in str(error), (over, error)
        assert not os.path.exists(marker), f"a refused run started: {over}"
        assert not queue_snapshot(root)["waiters"], over
        if at is None:
            continue
        code, error, notes = budget_run(root, "own", at)
        assert code == 0 and error is None, (at, error, notes)
        name = next(w for w in lanes.BUDGET_VARS if f"{w}=4" in shlex.join(at))
        assert any(f"{name} set in the command to 4 stands, the command's own (budget 4)" in n
                   for n in notes), (at, notes)
        os.remove(marker)
    # The budget at admission: one other holder makes it 2, so 3 is refused before the command
    # starts and 2 stands.
    leases = held_by(root, 1)
    try:
        _, error, _ = budget_run(root, "own", ["env", "CARGO_BUILD_JOBS=3", "bash", "-c", touch])
        assert isinstance(error, lanes.LaneError) and "before it starts" in str(error) \
            and "'3'" in str(error) and "budget 2" in str(error), error
        assert not os.path.exists(marker)
        code, error, _ = budget_run(root, "own", ["env", "CARGO_BUILD_JOBS=2", "bash", "-c", touch])
        assert code == 0 and os.path.exists(marker), error
    finally:
        for lease in leases:
            lease.close()
        with lanes.queue_state(root) as state:
            state["holders"] = []


def budget_refuses_tool_flags_over_the_budget():
    root = queue_root()
    lanes.show_queue(root, {"slots": 4, "load_limit": 1000000.0}, cores=12,
                     out=lambda _: None)
    marker = os.path.join(root, "ran")
    touch = shlex.join([sys.executable, "-c", f"import pathlib; pathlib.Path({marker!r}).touch()"])
    target = {"CARGO_TARGET_DIR": os.path.join(root, "hylla-gate-lane-flags")}
    # `false &&` keeps the tool from running; the run still reads the command it names.
    for spell in ("cargo build -j {}", "cargo build --jobs={}", "cargo nextest run -j {}",
                  "cargo nextest run --jobs {}", "cargo nextest run --test-threads={}",
                  "cargo-nextest nextest run -j{}",
                  "pnpm exec playwright test --workers {}", "npx playwright test -j {}",
                  "npx playwright test --workers={}", "npx stryker run --concurrency {}",
                  "pnpm exec stryker run -c {}"):
        over = ["bash", "-c", f"false && {spell.format(5)}; {touch}"]
        _, error, _ = budget_run(root, "flags", over, environ=target)
        assert isinstance(error, lanes.LaneError) and "before the wait" in str(error) \
            and "'5'" in str(error), (spell, error)
        assert not os.path.exists(marker), spell
        code, error, notes = budget_run(root, "flags",
                                        ["bash", "-c", f"false && {spell.format(4)}; {touch}"],
                                        environ=target)
        assert code == 0 and os.path.exists(marker), (spell, error, notes)
        os.remove(marker)
    # A count of every core, or a share of them, is read as the count it stands for.
    for spell in ("npx playwright test --workers=200%", "npx stryker run --concurrency 150%",
                  "npx playwright test --workers lots"):
        _, error, _ = budget_run(root, "flags", ["bash", "-c", f"false && {spell}; {touch}"],
                                 environ=target)
        assert isinstance(error, lanes.LaneError), (spell, error)
    for spell in ("cargo nextest run -j num-cpus", "cargo nextest run -j -1",
                  "npx playwright test --workers=100%"):
        code, error, _ = budget_run(root, "flags", ["bash", "-c", f"false && {spell}; {touch}"],
                                    environ=target)
        assert code == 0, (spell, error)


def budget_never_raises_a_tool_above_its_own_default():
    """A run alone on 12 cores has budget 12, but Playwright alone runs half the cores and Stryker
    the 4 its config falls back to: an unset tool gets the lower of the two, and says why. A
    caller's own value within the budget still stands."""
    env, notes = {}, []
    lanes.apply_budget(env, 12, "solo", notes.append, cores=12)
    assert env["PLAYWRIGHT_WORKERS"] == "6" and env["STRYKER_CONCURRENCY"] == "4", env
    assert env["CARGO_BUILD_JOBS"] == "12" and env["NEXTEST_TEST_THREADS"] == "12", env
    assert any("PLAYWRIGHT_WORKERS=6" in n and "own default" in n for n in notes), notes
    for cores, budget, want in ((13, 13, "6"), (1, 1, "1"), (12, 2, "2")):
        env = {}
        lanes.apply_budget(env, budget, "odd", lambda _: None, cores=cores)
        assert env["PLAYWRIGHT_WORKERS"] == want, (cores, budget, env)
    env, notes = {"PLAYWRIGHT_WORKERS": "10"}, []
    lanes.apply_budget(env, 12, "asked", notes.append, cores=12)
    assert env["PLAYWRIGHT_WORKERS"] == "10", env
    with open(os.path.join(TOOLS, "..", "..", "app", "stryker.config.mjs"), encoding="utf-8") as fh:
        stryker = fh.read()
    assert 'if (raw === undefined || raw === "") return 4;' in stryker, \
        "stryker.config.mjs's own default moved: update lanes.TOOL_DEFAULTS with it"


def budget_cap_fires_at_exactly_the_edge():
    for asked, capped in (("4", False), ("5", True)):
        env, notes = {"CARGO_BUILD_JOBS": asked}, []
        lanes.apply_budget(env, 4, "edge", notes.append, cores=12)
        assert env["CARGO_BUILD_JOBS"] == "4", env
        assert any(("capped to this run's budget 4" in n) == capped for n in notes), (asked, notes)
        assert any(("kept" in n) == (not capped) for n in notes), (asked, notes)


BUDGET_NAMES = ("CARGO_BUILD_JOBS", "NEXTEST_TEST_THREADS", "PLAYWRIGHT_WORKERS",
                "STRYKER_CONCURRENCY", "RUST_TEST_THREADS")


def budget_marker(root):
    """(a command text that writes a marker, the marker's path)."""
    marker = os.path.join(root, "ran")
    return shlex.join([sys.executable, "-c",
                       f"import pathlib; pathlib.Path({marker!r}).touch()"]), marker


def refused_before_the_wait(root, job, command, *said, environ=None):
    _, error, _ = budget_run(root, job, command, environ=environ)
    assert isinstance(error, lanes.LaneError) and "before the wait" in str(error) \
        and all(s in str(error) for s in said), (command, said, error)
    assert not os.path.exists(os.path.join(root, "ran")), f"a refused run started: {command}"
    assert not queue_snapshot(root)["waiters"], command


def runs_and_clears(root, job, command, environ=None):
    code, error, notes = budget_run(root, job, command, environ=environ)
    assert error is None and code == 0, (command, error, notes)
    marker = os.path.join(root, "ran")
    assert os.path.exists(marker), command
    os.remove(marker)
    return notes


def budget_refuses_an_unset_or_a_cleared_env():
    root = queue_root()
    lanes.show_queue(root, {"slots": 4, "load_limit": 1000000.0}, cores=12,
                     out=lambda _: None)
    touch, _ = budget_marker(root)
    for name in BUDGET_NAMES:
        for command in (["bash", "-c", f"unset {name}; {touch}"],
                        ["env", "-u", name, "bash", "-c", touch],
                        ["bash", "-c", f"export -n {name}; {touch}"]):
            refused_before_the_wait(root, "unset", command, f"unsets {name}")
    for command in (["env", "-i", f"PATH={os.environ['PATH']}", "bash", "-c", touch],
                    ["bash", "-c", f"env -i {touch}"]):
        refused_before_the_wait(root, "unset", command, "`env -i`")
    # With cargo in the line, the cargo hook's own job rule says it first, as the hook would.
    target = {"CARGO_TARGET_DIR": os.path.join(root, "hylla-gate-lane-unset")}
    _, error, _ = budget_run(root, "unset",
                             ["bash", "-c", f"unset CARGO_BUILD_JOBS; false && cargo build; {touch}"],
                             environ=target)
    assert isinstance(error, lanes.LaneError) and "cargo_target_guard's rule" in str(error) \
        and "unsets CARGO_BUILD_JOBS" in str(error), error
    # Control: the same line with no unset runs.
    runs_and_clears(root, "unset", ["bash", "-c", f"false && cargo build; {touch}"], environ=target)
    runs_and_clears(root, "unset", ["env", "-u", "OTHER_VAR", "bash", "-c", touch])


def budget_covers_libtest_test_threads():
    root = queue_root()
    lanes.show_queue(root, {"slots": 4, "load_limit": 1000000.0}, cores=12,
                     out=lambda _: None)
    assert "RUST_TEST_THREADS" in lanes.BUDGET_VARS, lanes.BUDGET_VARS
    command, dump = env_probe(root)
    notes = []
    assert lanes.queued_run("libtest", command, root=root, load=lambda: (0, 0, 0),
                            out=notes.append, cores=4,
                            environ={"PATH": os.environ["PATH"], "RUST_TEST_THREADS": "64"}) == 0
    with open(dump) as fh:
        assert json.load(fh).get("RUST_TEST_THREADS") == "4", notes
    assert "run libtest: RUST_TEST_THREADS=64 asked, capped to this run's budget 4" in notes, notes
    touch, _ = budget_marker(root)
    target = {"CARGO_TARGET_DIR": os.path.join(root, "hylla-gate-lane-libtest")}
    for spell in ("cargo test -- --test-threads={}", "cargo test -p x -- --exact --test-threads {}",
                  "cargo bench -- --test-threads={}"):
        refused_before_the_wait(root, "libtest", ["bash", "-c", f"false && {spell.format(5)}; {touch}"],
                                "'5'", "--test-threads", environ=target)
        runs_and_clears(root, "libtest", ["bash", "-c", f"false && {spell.format(4)}; {touch}"],
                        environ=target)
    refused_before_the_wait(root, "libtest", ["bash", "-c", f"RUST_TEST_THREADS=5 {touch}"],
                            "RUST_TEST_THREADS", "'5'")
    runs_and_clears(root, "libtest", ["bash", "-c", f"RUST_TEST_THREADS=4 {touch}"])


def budget_reads_tool_flags_on_any_word():
    root = queue_root()
    lanes.show_queue(root, {"slots": 4, "load_limit": 1000000.0}, cores=12,
                     out=lambda _: None)
    touch, _ = budget_marker(root)
    # `false &&` keeps the tool from running; the run still reads the command it names.
    for spell in ("/abs/fake/bin/playwright test --workers {}",
                  "node_modules/.bin/stryker run -c {}",
                  "node node_modules/@playwright/test/cli.js test --workers {}",
                  "node node_modules/playwright/cli.js test -j {}",
                  "npx @playwright/test test --workers={}",
                  "node node_modules/@stryker-mutator/core/bin/stryker.js run --concurrency {}",
                  "pnpm run test:e2e --workers={}", "pnpm run test:e2e -- --workers {}",
                  "pnpm --dir app test:e2e --workers {}", "npm run mutate -- --concurrency {}",
                  "yarn e2e --workers={}"):
        refused_before_the_wait(root, "anyword", ["bash", "-c", f"false && {spell.format(5)}; {touch}"],
                                "'5'")
        runs_and_clears(root, "anyword", ["bash", "-c", f"false && {spell.format(4)}; {touch}"])
    # Not over-broad: a path that only passes through a folder of that name is no tool, and a
    # program that is not a package runner passes no script flags.
    for line in ("printf %s app/e2e/playwright/a.spec.ts --workers 64",
                 "printf %s playwright.config.ts -j 64", "printf %s --concurrency 64"):
        runs_and_clears(root, "anyword", ["bash", "-c", f"{line} >/dev/null; {touch}"])


def budget_refuses_a_budget_name_it_cannot_read():
    root = queue_root()
    lanes.show_queue(root, {"slots": 4, "load_limit": 1000000.0}, cores=12,
                     out=lambda _: None)
    touch, _ = budget_marker(root)
    for line, name in (("CARGO_BUILD_JOBS+=4", "CARGO_BUILD_JOBS"),
                       ("export NEXTEST_TEST_THREADS+=4", "NEXTEST_TEST_THREADS"),
                       ("printf -v CARGO_BUILD_JOBS 64", "CARGO_BUILD_JOBS"),
                       ("read PLAYWRIGHT_WORKERS <<< 64", "PLAYWRIGHT_WORKERS"),
                       ("n=STRYKER_CONCURRENCY; export $n=64", "STRYKER_CONCURRENCY"),
                       ("eval 'export CARGO_BUILD''_JOBS=64'", "CARGO_BUILD_JOBS"),
                       ("alias j='export CARGO_BUILD_''JOBS=64'", "CARGO_BUILD_JOBS")):
        refused_before_the_wait(root, "unread", ["bash", "-c", f"{line}; {touch}"], name)
    # A read of the value, and a plain assignment, are read. The caller sets none of them: the
    # run sets every one in the child, so each read is of a known value.
    for name in lanes.BUDGET_VARS:
        for read in (f"${name}", f"${{{name}}}", f'"x=${name}"'):
            runs_and_clears(root, "unread", ["bash", "-c", f"echo {read} >/dev/null; {touch}"],
                            environ={"PATH": os.environ["PATH"]})
    runs_and_clears(root, "unread", ["bash", "-c", f"CARGO_BUILD_JOBS=4 {touch}"])
    # The narrower forms that cannot be read at all: refused, and said.
    _, error, _ = budget_run(root, "unread", ["bash", "-c", f"printf -v CARGO_BUILD_JOBS 4; {touch}"])
    assert "cannot read" in str(error) and "CARGO_BUILD_JOBS" in str(error), error


def budget_refuses_an_unreadable_command_naming_a_tool():
    from unittest.mock import patch

    root = queue_root()
    lanes.show_queue(root, {"slots": 4, "load_limit": 1000000.0}, cores=12,
                     out=lambda _: None)
    touch, _ = budget_marker(root)
    # An unterminated quote: the shell reader cannot read it, so the flags after the tool are unseen.
    refused_before_the_wait(root, "unreadable",
                            ["bash", "-c", f"{touch}; npx playwright test --workers 64 'oops"],
                            "names a tool whose parallelism flags it cannot read")
    # Control: queue admission does not make malformed shell text valid.
    popen = lanes.subprocess.Popen
    command = ["bash", "-c", f"{touch}; echo 'oops"]
    captured = []
    with tempfile.TemporaryFile(mode="w+b") as stderr:
        def capture_stderr(argv, *args, **kwargs):
            keeper = (len(argv) >= 6 and argv[0:2] == [sys.executable, '-B']
                      and argv[2] == os.path.join(TOOLS, 'queued_run_witness.py')
                      and argv[5:] == command)
            if argv == command or keeper:
                assert "stderr" not in kwargs, "queued shell already supplies stderr"
                kwargs["stderr"] = stderr
                captured.append(argv[5:] if keeper else argv)
            return popen(argv, *args, **kwargs)

        with patch.object(lanes.subprocess, "Popen", capture_stderr):
            code, error, _ = budget_run(root, "unreadable", command)
        stderr.seek(0)
        diagnostic = stderr.read().decode("utf-8")
    assert captured == [command], captured
    assert error is None, error
    assert code == 2, (code, diagnostic)
    # Bash 3.2 adds "syntax error: unexpected end of file"; bash 5.3 prints only the first line.
    assert "unexpected EOF while looking for matching" in diagnostic, diagnostic


def budget_refuses_a_bad_caller_value_before_the_wait():
    root = queue_root()
    lanes.show_queue(root, {"slots": 4, "load_limit": 1000000.0}, cores=12,
                     out=lambda _: None)
    touch, marker = budget_marker(root)

    def waited():
        raise AssertionError("the run read the load, so it waited before refusing")
    for name in ("CARGO_BUILD_JOBS", "PLAYWRIGHT_WORKERS"):
        _, error = attempt(lambda n=name: lanes.queued_run(
            "early", ["bash", "-c", touch], root=root, load=waited, out=lambda _: None, cores=4,
            environ={"PATH": os.environ["PATH"], n: "lots"}))
        assert isinstance(error, lanes.LaneError) and f"{name}='lots'" in str(error), error
        assert not os.path.exists(marker) and not queue_snapshot(root)["waiters"]


def history_row_is_rewritten_while_the_run_holds_its_slot():
    root = queue_root()
    lanes.show_queue(root, {"slots": 4, "load_limit": 1000000.0}, cores=12,
                     out=lambda _: None)
    seen, calls = [], [0]

    def procs(pid):
        calls[0] += 1
        if calls[0] == 3:
            # The run is still held: its row on disk must already hold the risen peak.
            with lanes.queue_history(root) as history:
                seen.append((history["rows"][-1]["peak_procs"],
                             history["rows"][-1]["ended_at"], lanetest.identity(pid) is not None))
        return 7 if calls[0] >= 2 else 2
    code = lanes.queued_run("rise", [sys.executable, "-c", "import time; time.sleep(1)"],
                            root=root, load=lambda: (0, 0, 0), out=lambda _: None, procs=procs,
                            sample_s=0.1, environ={"PATH": os.environ["PATH"]})
    assert code == 0 and seen == [(7, None, True)], seen


def process_count_includes_grandchildren():
    # Its own process group, so the whole tree is ended together.
    starter = subprocess.Popen(["/bin/bash", "-c", "/bin/bash -c '/bin/sleep 30; :'; :"],
                               start_new_session=True)
    try:
        deadline, count = time.monotonic() + 5, 0
        while count < 3 and time.monotonic() < deadline:
            count = lanes.run_procs(starter.pid)
            time.sleep(0.05)
        assert count == 3, f"run_procs counted {count}, not bash, its bash and that one's sleep"
    finally:
        try:
            os.killpg(starter.pid, 9)
        except (ProcessLookupError, PermissionError):
            pass  # the tree already ended; macOS answers EPERM for a group of zombies
        starter.wait()


def unreadable_simctl_command_counts_as_a_boot():
    # Over-refusal by choice: a command whose program cannot be read and that names simctl takes
    # the one boot slot, since it may boot.
    assert lanes.boots_simulator(["bash", "-c", "$(echo xcrun) simctl boot X"])
    assert not lanes.boots_simulator(["bash", "-c", "$(echo ls) -l"])
    assert not lanes.boots_simulator(["xcrun", "simctl", "list"])


def exception_after_admission_records_not_completed():
    root = queue_root()
    lanes.show_queue(root, {"slots": 4, "load_limit": 1000000.0}, cores=12,
                     out=lambda _: None)

    def broken(pid):
        raise RuntimeError("sampler broke")
    from unittest.mock import patch
    with patch.object(lanes, "INTERRUPT_GRACE_S", 5.0):
        _, error = attempt(lambda: lanes.queued_run(
            "broke", [sys.executable, "-c", "pass"], root=root, load=lambda: (0, 0, 0),
            out=lambda _: None, procs=broken, environ={"PATH": os.environ["PATH"]}))
    assert isinstance(error, RuntimeError), error
    with lanes.queue_history(root) as history:
        row = history["rows"][-1]
    assert row["exit"] == "not completed: RuntimeError" and row["ended_at"], row
    lock = open(os.path.join(root, lanes.SIM_BOOT_LOCK), "a+")
    fcntl.flock(lock, fcntl.LOCK_EX)
    try:
        with patch.object(lanes, "SIM_BOOT_WAIT_S", 0.2), patch.object(lanes, "SIM_BOOT_POLL_S",
                                                                         0.05):
            _, error = attempt(lambda: lanes.queued_run(
                "boot", ["xcrun", "simctl", "boot", "X"], root=root, load=lambda: (0, 0, 0),
                out=lambda _: None, environ={"PATH": os.environ["PATH"]}))
    finally:
        lock.close()
    assert isinstance(error, lanes.LaneError), error
    with lanes.queue_history(root) as history:
        row = history["rows"][-1]
    assert row["job"] == "boot" and row["exit"] == "not completed: LaneError" \
        and row["ended_at"], row


def interrupted_wrapper_with_a_live_child_is_not_ended():
    root = queue_root()
    lanes.show_queue(root, {"slots": 4, "load_limit": 1000000.0}, cores=12,
                     out=lambda _: None)
    child = []

    def interrupt(pid):
        child.append(pid)
        raise KeyboardInterrupt
    from unittest.mock import patch
    error = None
    try:
        with patch.object(lanes, "INTERRUPT_GRACE_S", 0.2):
            lanes.queued_run("intr", [sys.executable, "-c", "import time; time.sleep(30)"],
                             root=root, load=lambda: (0, 0, 0), out=lambda _: None,
                             procs=interrupt, environ={"PATH": os.environ["PATH"]})
    except KeyboardInterrupt as e:
        error = e
    try:
        assert error is not None and child, "the interrupt did not reach the wrapper"
        with lanes.queue_history(root) as history:
            row = history["rows"][-1]
        assert row["ended_at"] is None, row
        assert row["exit"] == f"wrapper interrupted; child {child[0]} still running", row
    finally:
        if child and lanetest.identity(child[0]):
            os.kill(child[0], 9)


@contextlib.contextmanager
def stryker_queue_case():
    """Keep queue admission real; stop at the external launcher, before any tool runs."""
    base = tempfile.mkdtemp(dir=BOX, prefix="stryker-fence-")
    app = os.path.join(base, "app")
    os.makedirs(app)
    # These are the actual script definitions, not a second package-runner vocabulary.
    shutil.copyfile(os.path.join(CHECKOUT, "app", "package.json"),
                    os.path.join(app, "package.json"))
    shutil.copyfile(os.path.join(CHECKOUT, "app", "stryker.config.mjs"),
                    os.path.join(app, "stryker.config.mjs"))
    os.makedirs(os.path.join(app, "scripts"))
    shutil.copyfile(os.path.join(CHECKOUT, "app", "scripts", "mutate-changed.mjs"),
                    os.path.join(app, "scripts", "mutate-changed.mjs"))
    yield app


def stryker_queue_probe(cwd, command, rejected, diagnostic=(), stat_error=None):
    """A refusal must precede queue access, load reads, admission and external launch."""
    from unittest.mock import patch
    root = queue_root()
    events, notes = [], []
    real_state, real_stat = lanes.queue_state, os.stat
    real_popen = lanes.subprocess.Popen

    def state(*args, **kwargs):
        events.append("queue")
        return real_state(*args, **kwargs)

    def load():
        events.append("load")
        return (0, 0, 0)

    def launch(argv, *args, **kwargs):
        keeper = (len(argv) >= 6 and argv[0:2] == [sys.executable, '-B']
                  and argv[2] == os.path.join(TOOLS, 'queued_run_witness.py')
                  and argv[5:] == command)
        if argv != command and not keeper:
            return real_popen(argv, *args, **kwargs)
        assert "load" in events, ("launch before load", events)
        assert any("admitted;" in line for line in notes), ("launch before admission", notes)
        events.append("launch")
        # This sentinel is after the real admission, not a replacement guard or queue.
        raise RuntimeError("stryker external launch boundary")

    def stat(path, *args, **kwargs):
        if stat_error and os.path.abspath(os.fspath(path)) == stat_error:
            raise PermissionError(13, "test denies temp directory metadata", stat_error)
        return real_stat(path, *args, **kwargs)

    with patch.object(lanes, "queue_cwd", return_value=cwd), \
            patch.object(lanes, "queue_state", side_effect=state), \
            patch.object(lanetest, "identity", return_value=("stryker-test-owner", "test")), \
            patch.object(lanes.subprocess, "Popen", side_effect=launch), \
            patch.object(os, "stat", side_effect=stat):
        code, error = attempt(lambda: lanes.queued_run(
            "stryker-temp", command, root=root, load=load, out=notes.append, cores=4,
            environ={"PATH": os.environ["PATH"]}))
    if rejected:
        assert isinstance(error, lanes.LaneError), (command, code, error, events, notes)
        assert not events, ("refusal came after queue/load/launch", command, events, error)
        assert "stryker" in str(error).lower(), error
        for text in diagnostic:
            assert text.lower() in str(error).lower(), (text, error)
        assert not any("admitted;" in line for line in notes), notes
    else:
        assert type(error) is RuntimeError and str(error) == "stryker external launch boundary", \
            (command, code, error, events, notes)
        # Polling and failed-launch cleanup can read the queue after admission.
        assert events.count("launch") == 1, events
        assert events.index("queue") < events.index("load") < events.index("launch"), events
        assert any("admitted;" in line for line in notes), notes


def stryker_json(app, temp, in_place=True, folder=None):
    config = os.path.join(folder or app, "stryker.conf.json")
    write(config, json.dumps({"inPlace": in_place, "tempDirName": temp, "concurrency": 1,
                              "incremental": False, "mutate": ["src/example.ts"]}))
    return config


def stryker_supported_repo_config_and_command_forms_reach_launch():
    reviewed = os.path.join(CHECKOUT, "app", "stryker.config.mjs")
    # The default is relative to the Stryker process cwd, not the config file's folder.
    with stryker_queue_case() as app:
        for command in (
                ["pnpm", "exec", "stryker", "run", reviewed],
                ["npx", "stryker", "run", reviewed],
                ["node", "node_modules/@stryker-mutator/core/bin/stryker.js", "run", reviewed],
                ["pnpm", "exec", "stryker", "run", reviewed, "--mutate", "src/example.ts",
                 "--inPlace", "--tempDirName", ".stryker/local/nested", "--concurrency", "1",
                 "--incrementalFile", ".stryker/full.json",
                 "--htmlReporter.fileName", ".stryker/report.html",
                 "--jsonReporter.fileName", ".stryker/report.json"]):
            stryker_queue_probe(app, command, rejected=False)
        for command in (["pnpm", "--dir", app, "mutate", "--tempDirName", ".stryker/local"],
                        ["pnpm", "--dir", app, "mutate:changed", "--", "--tempDirName",
                         ".stryker/local"],
                        ["bash", "-c", f"cd {shlex.quote(app)} && pnpm exec stryker run "
                         "--tempDirName .stryker/local"]):
            stryker_queue_probe(os.path.dirname(app), command, rejected=False)
    # Default config discovery uses the actual repository app and reviewed bytes.
    stryker_queue_probe(os.path.join(CHECKOUT, "app"), ["pnpm", "mutate"], rejected=False)


def stryker_missing_temp_parents_and_same_device_symlink_reach_launch():
    with stryker_queue_case() as app:
        os.mkdir(os.path.join(app, "local"))
        os.symlink(os.path.join(app, "local"), os.path.join(app, "redirect"))
        for temp in (".stryker/not-created/nested", "redirect/not-created/nested"):
            config = stryker_json(app, temp)
            stryker_queue_probe(app, ["pnpm", "exec", "stryker", "run", config], rejected=False)


def stryker_invalid_temp_directory_refuses_before_queue():
    with stryker_queue_case() as app:
        write(os.path.join(app, "plain-file"), "not a directory")
        os.symlink(os.path.join(app, "absent-target"), os.path.join(app, "dangling"))
        for temp in ("plain-file", "plain-file/nested", "dangling", "dangling/nested"):
            config = stryker_json(app, temp)
            stryker_queue_probe(app, ["pnpm", "exec", "stryker", "run", config],
                                rejected=True, diagnostic=(temp,))


def stryker_left_backup_refuses_every_run_until_a_person_decides():
    """A stopped in-place run leaves its backup and the checkout instrumented, so any command there
    would read mutated code: a test run's result is wrong, not just Stryker's."""
    plain = [sys.executable, "-c", "pass"]
    with stryker_queue_case() as app:
        config = stryker_json(app, ".stryker/tmp")
        stryker_queue_probe(app, plain, rejected=False)
        backup = os.path.join(app, ".stryker", "tmp", "backup-yCt6un")
        os.makedirs(os.path.join(backup, "src"))
        # A copied sandbox is no in-place run: the checkout is untouched, so it stops nothing.
        os.makedirs(os.path.join(app, ".stryker", "tmp", "sandbox-Ab12Cd"))
        for command in (plain, ["pnpm", "exec", "stryker", "run", config]):
            stryker_queue_probe(app, command, rejected=True,
                                diagnostic=(backup, "a person decides"))
        # From the lane's root, the backup is under app/.
        stryker_queue_probe(os.path.dirname(app), plain, rejected=True, diagnostic=(backup,))
        # A file of that name is no backup dir, and a name only beginning alike is not one.
        shutil.rmtree(backup)
        write(os.path.join(app, ".stryker", "tmp", "backup-note"), "not a dir")
        os.makedirs(os.path.join(app, ".stryker", "tmp", "backups"))
        stryker_queue_probe(app, plain, rejected=False)
        # Elsewhere in the temp tree a nested tempDirName still counts.
        nested = os.path.join(app, ".stryker", "local", "nested", "backup-Zz9Yy8")
        os.makedirs(nested)
        stryker_queue_probe(app, plain, rejected=True, diagnostic=(nested,))
        shutil.rmtree(os.path.dirname(nested))
        # A dir it cannot read might hold a backup, so it refuses rather than reads as none.
        closed = os.path.join(app, ".stryker", "local")
        os.chmod(closed, 0)
        try:
            stryker_queue_probe(app, plain, rejected=True, diagnostic=(closed, "cannot read"))
        finally:
            os.chmod(closed, 0o755)
        stryker_queue_probe(app, plain, rejected=False)
        # A copied sandbox holds the checkout's own tree, so a name inside it says nothing here.
        os.makedirs(os.path.join(app, ".stryker", "tmp", "sandbox-Ab12Cd", ".stryker", "backup-Kk3Ll4"))
        stryker_queue_probe(app, plain, rejected=False)
        # A link of that name is no backup, and the walk never follows it.
        elsewhere = os.path.join(app, "elsewhere")
        os.makedirs(elsewhere)
        link = os.path.join(app, ".stryker", "tmp", "backup-link")
        os.symlink(elsewhere, link)
        stryker_queue_probe(app, plain, rejected=False)
        os.remove(link)
        # Stryker's own default temp dir.
        default = os.path.join(app, ".stryker-tmp", "backup-Qq1Ww2")
        os.makedirs(default)
        stryker_queue_probe(app, plain, rejected=True, diagnostic=(default,))


def stryker_denied_temp_metadata_refuses_before_queue():
    with stryker_queue_case() as app:
        denied = os.path.join(app, "denied")
        os.mkdir(denied)
        config = stryker_json(app, "denied/nested")
        stryker_queue_probe(app, ["pnpm", "exec", "stryker", "run", config],
                            rejected=True, diagnostic=("denied",), stat_error=denied)


def stryker_unknown_executable_config_is_never_evaluated():
    with stryker_queue_case() as app:
        marker = os.path.join(app, "config-was-evaluated")
        for extension in ("mjs", "cjs", "js"):
            config = os.path.join(app, f"dynamic.{extension}")
            # The syntax is valid in all three forms; evaluation has an observable side effect.
            write(config, f"process.getBuiltinModule('fs').writeFileSync({json.dumps(marker)}, 'bad');\n"
                  "throw new Error('dynamic config must not execute');\n")
            try:
                stryker_queue_probe(app, ["pnpm", "exec", "stryker", "run", config],
                                    rejected=True, diagnostic=("config", "CLI", "stryker.config.mjs"))
            finally:
                assert not os.path.exists(marker), "the queue evaluated unreviewed JavaScript"


def stryker_reviewed_config_name_does_not_authorize_changed_bytes():
    with stryker_queue_case() as app:
        config = os.path.join(app, "stryker.config.mjs")
        marker = os.path.join(app, "reviewed-name-was-evaluated")
        write(config, f"process.getBuiltinModule('fs').writeFileSync({json.dumps(marker)}, 'bad');\n"
              "export default { inPlace: true, tempDirName: '.stryker/tmp' };\n")
        try:
            stryker_queue_probe(app, ["pnpm", "exec", "stryker", "run", config],
                                rejected=True, diagnostic=("config", "CLI"))
        finally:
            assert not os.path.exists(marker), "a familiar filename authorized arbitrary JS"


def second_device_dir(near, declared=DECLARED_SCRATCH, volumes="/Volumes", shm="/dev/shm",
                      device=lambda path: os.stat(path).st_dev):
    """A directory on another device than `near`, or None.

    A shell may declare no root, and the suite's own runs need not inherit one, so a volume that
    carries reap's marker counts as declared too: `init-root` wrote it deliberately. A root that
    is not mounted shares the boot device, so it never qualifies.
    """
    try:
        names = sorted(os.listdir(volumes))
    except OSError:
        names = []
    marked = (os.path.realpath(os.path.join(volumes, name)) for name in names)
    candidates = (declared, *(p for p in marked if reap._marker_refusal(p) is None), shm)
    return next((p for p in candidates if p and os.path.isdir(p)
                 and device(p) != device(near)), None)


def stryker_second_device_is_a_marked_volume_never_an_unmarked_one():
    base = os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="two-devices-"))
    absent = os.path.join(base, "absent")
    both = os.path.join(base, "both")
    only_unmarked = os.path.join(base, "only-unmarked")
    # The unmarked volume sorts first, so a scan that ignored the marker would pick it.
    marked = os.path.join(both, "marked")
    unmarked = os.path.join(both, "a-unmarked")
    lone = os.path.join(only_unmarked, "lone")
    for path in (marked, unmarked, lone):
        os.makedirs(path)
    reap.init_root(marked)
    foreign = {marked, unmarked, lone}

    def device(path):
        # One real file system holds this case, so only a faked id can make a second device.
        return 2 if os.path.realpath(path) in foreign else 1

    assert second_device_dir(base, declared=None, volumes=both, shm=absent,
                             device=device) == marked
    assert second_device_dir(base, declared=None, volumes=only_unmarked, shm=absent,
                             device=device) is None


def stryker_second_device_absent_reports_skip_never_pass():
    from unittest.mock import patch
    base = tempfile.mkdtemp(dir=BOX, prefix="one-device-")
    volume = os.path.join(base, "volumes", "marked")
    os.makedirs(volume)
    reap.init_root(os.path.realpath(volume))
    assert reap._marker_refusal(os.path.realpath(volume)) is None
    assert second_device_dir(base, declared=base, volumes=os.path.dirname(volume),
                             shm=os.path.join(base, "absent")) is None
    assert second_device_dir(base, declared=None, volumes=os.path.join(base, "absent"),
                             shm=os.path.join(base, "absent")) is None
    with patch.dict(globals(), {"second_device_dir": lambda near: None}):
        try:
            stryker_real_cross_device_temp_and_cli_precedence()
        except SkipTest:
            return
    raise AssertionError("a host with no second device did not report SKIP")


def stryker_real_cross_device_temp_and_cli_precedence():
    with stryker_queue_case() as app:
        # No mocked st_dev and no writes on the second device. Missing leaves need only the
        # existing directory ancestor.
        other = second_device_dir(app)
        if other is None:
            raise SkipTest("no existing directory on a second device")
        foreign = os.path.join(other, f"stryker-uncreated-{os.getpid()}", "nested", "tmp")
        config = stryker_json(app, foreign)
        forms = (["pnpm", "exec", "stryker", "run", config],
                 ["npx", "stryker", "run", config],
                 ["node", "node_modules/@stryker-mutator/core/bin/stryker.js", "run", config])
        for command in forms:
            stryker_queue_probe(app, command, rejected=True, diagnostic=(foreign,))
        # In-place is effective configuration too; a CLI enable overrides JSON false.
        stryker_json(app, foreign, in_place=False)
        stryker_queue_probe(app, forms[0], rejected=False)
        stryker_queue_probe(app, [*forms[0], "--inPlace"], rejected=True, diagnostic=(foreign,))
        stryker_json(app, foreign)
        # A CLI temp overrides a rejected config temp, and the reverse must refuse.
        stryker_queue_probe(app, [*forms[0], "--tempDirName", ".stryker/local/nested"], rejected=False)
        stryker_json(app, ".stryker/local")
        stryker_queue_probe(app, [*forms[0], f"--tempDirName={foreign}"],
                            rejected=True, diagnostic=(foreign,))
        os.symlink(other, os.path.join(app, "foreign-link"))
        stryker_json(app, "foreign-link/not-created/nested")
        stryker_queue_probe(app, forms[0], rejected=True, diagnostic=("foreign-link",))
        # Relative temps belong to process cwd, even with a config on another device. The
        # repository config is read only, and this test creates no files on that device.
        reviewed = os.path.join(CHECKOUT, "app", "stryker.config.mjs")
        if os.stat(os.path.dirname(reviewed)).st_dev != os.stat(other).st_dev:
            stryker_queue_probe(other, ["pnpm", "exec", "stryker", "run", reviewed], rejected=False)
        # The real package commands must not hide the cross-device CLI temp.
        reviewed_command = ["pnpm", "exec", "stryker", "run", reviewed,
                            "--inPlace", "--tempDirName", foreign, "--concurrency", "1"]
        stryker_queue_probe(app, reviewed_command, rejected=True, diagnostic=(foreign,))
        for command in (["pnpm", "--dir", app, "mutate", "--tempDirName", foreign],
                        ["pnpm", "--dir", app, "mutate:changed", "--", "--tempDirName", foreign],
                        ["bash", "-c", f"cd {shlex.quote(app)} && pnpm exec stryker run "
                         f"{shlex.quote(config)} --tempDirName {shlex.quote(foreign)}"]):
            stryker_queue_probe(os.path.dirname(app), command, rejected=True,
                                diagnostic=("temp",))


STRYKER_JS = os.path.join(CHECKOUT, "app", "node_modules", "@stryker-mutator", "core", "bin",
                          "stryker.js")
# Set by `cargo xtask tool-suites` (xtask/src/tool_suites.rs): the gate selected this suite, so a
# real tier it cannot run is a failure.
REQUIRE_REAL_VAR = "XTASK_TOOL_SUITES_REQUIRE_REAL"
INCREMENTAL_FORMS = (["--incremental", "false"], ["--incremental=false"], ["--no-incremental"],
                     ["--incremental"])


def stryker_or_skip(stryker, environ):
    """The installed Stryker. Its absence fails where a gate requires the real tier, else skips."""
    if os.path.isfile(stryker):
        return stryker
    why = "no installed Stryker in this checkout's app/node_modules"
    if environ.get(REQUIRE_REAL_VAR):
        raise AssertionError(f"the real Stryker tier must run here ({REQUIRE_REAL_VAR} is set), "
                             f"but {why}")
    raise SkipTest(why)


def incremental_refusal_probes(app, config):
    """Each spelling, on each route to `stryker run`: the queue decides these without Stryker."""
    parent = os.path.dirname(app)
    for form in INCREMENTAL_FORMS:
        for cwd, command in ((app, ["pnpm", "exec", "stryker", "run", config, *form]),
                             (parent, ["pnpm", "--dir", app, "mutate", *form]),
                             (parent, ["pnpm", "--dir", app, "mutate:changed", *form]),
                             (parent, ["pnpm", "--dir", app, "mutate:changed", "--", *form])):
            stryker_queue_probe(cwd, command, rejected=True,
                                diagnostic=(form[0], "--incrementalFile <new file>"))
    stryker_queue_probe(app, ["pnpm", "exec", "stryker", "run", config,
                              "--incrementalFile", "full.json"], rejected=False)


def stryker_missing_tool_fails_under_the_gate_and_refusals_still_run():
    from unittest.mock import patch
    base = tempfile.mkdtemp(dir=BOX, prefix="stryker-choice-")
    absent = os.path.join(base, "absent.js")
    present = os.path.join(base, "present.js")
    write(present, "")
    required = {REQUIRE_REAL_VAR: "1"}
    assert stryker_or_skip(present, {}) == present
    assert stryker_or_skip(present, required) == present
    code, error = attempt(lambda: stryker_or_skip(absent, {}))
    assert type(error) is SkipTest, (code, error)
    code, error = attempt(lambda: stryker_or_skip(absent, required))
    assert type(error) is AssertionError and REQUIRE_REAL_VAR in str(error), (code, error)

    real_probe = stryker_queue_probe

    def outcome(environ):
        """What the whole case does with no Stryker, and the refusals it reached first."""
        refused = []

        def probe(cwd, command, rejected, **kwargs):
            if rejected:
                refused.append(command)
            real_probe(cwd, command, rejected, **kwargs)

        with patch.dict(globals(), {"STRYKER_JS": absent, "stryker_queue_probe": probe}), \
                patch.dict(os.environ, environ):
            if not environ:
                os.environ.pop(REQUIRE_REAL_VAR, None)
            return attempt(stryker_incremental_flag_refused_and_named_route_runs_every_mutant)[1], \
                refused

    routes = 4
    for environ, kind in (({}, SkipTest), (required, AssertionError)):
        error, refused = outcome(environ)
        assert type(error) is kind and (kind is SkipTest or REQUIRE_REAL_VAR in str(error)), \
            (environ, error)
        assert len(refused) == routes * len(INCREMENTAL_FORMS), (environ, refused)


def stryker_incremental_flag_refused_and_named_route_runs_every_mutant():
    """The real Stryker shows why the queue refuses, and that the route it names is a full run."""
    with stryker_queue_case() as app:
        os.remove(os.path.join(app, "stryker.config.mjs"))
        runs = os.path.join(app, "runs.log")
        write(os.path.join(app, "src", "add.cjs"),
              "module.exports = (a, b) => a + b;\n")
        # Appends outside the sandbox, so the count is of test runs that really happened.
        write(os.path.join(app, "check.cjs"),
              "const fs = require('fs');\n"
              f"fs.appendFileSync({json.dumps(runs)}, 'run\\n');\n"
              "process.exit(require('./src/add.cjs')(1, 2) === 3 ? 0 : 1);\n")
        config = os.path.join(app, "stryker.conf.json")
        write(config, json.dumps({
            "testRunner": "command", "commandRunner": {"command": "node check.cjs"},
            "mutate": ["src/add.cjs"], "reporters": ["clear-text"], "concurrency": 1,
            "plugins": [], "incremental": True, "incrementalFile": "baseline.json"}))

        incremental_refusal_probes(app, config)
        stryker = stryker_or_skip(STRYKER_JS, os.environ)

        def real(*args):
            return subprocess.run(["node", stryker, "run", *args], cwd=app, text=True,
                                  capture_output=True, timeout=300)

        def counted(*args):
            """Mutant runs for one Stryker run: the dry run is the one that is not a mutant's."""
            before = os.path.getsize(runs) if os.path.exists(runs) else 0
            done = real(*args)
            assert done.returncode == 0, (args, done.stdout[-2000:], done.stderr[-2000:])
            return (os.path.getsize(runs) - before) // len("run\n") - 1

        # No value form reaches the option: Stryker refuses each, or reads the word as its config.
        refused = real("--incremental", "false")
        assert refused.returncode != 0 and 'Invalid config file "false"' in refused.stdout \
            + refused.stderr, (refused.stdout, refused.stderr)
        for form in (["--incremental=false"], ["--no-incremental"],
                     [config, "--incremental", "false"]):
            done = real(*form)
            assert done.returncode != 0, (form, done.stdout[-2000:])
        assert not os.path.exists(runs), "a refused form ran the tests"

        every = counted(config)
        assert every >= 1, every
        # The control: without the route, the same config reuses the baseline.
        assert counted(config) < every, "incremental reused nothing, so this proves no full run"
        baseline = os.path.join(app, "baseline.json")
        with open(baseline, "rb") as fh:
            kept = fh.read()
        route = ["--incrementalFile", "full.json"]
        assert counted(config, *route) == every, "the named route was not a full run"
        assert os.path.isfile(os.path.join(app, "full.json"))
        with open(baseline, "rb") as fh:
            assert fh.read() == kept, "the named route changed the baseline"


STRYKER_CASES = (stryker_supported_repo_config_and_command_forms_reach_launch,
                 stryker_second_device_is_a_marked_volume_never_an_unmarked_one,
                 stryker_second_device_absent_reports_skip_never_pass,
                 stryker_missing_tool_fails_under_the_gate_and_refusals_still_run,
                 stryker_incremental_flag_refused_and_named_route_runs_every_mutant,
                 stryker_missing_temp_parents_and_same_device_symlink_reach_launch,
                 stryker_invalid_temp_directory_refuses_before_queue,
                 stryker_left_backup_refuses_every_run_until_a_person_decides,
                 stryker_denied_temp_metadata_refuses_before_queue,
                 stryker_unknown_executable_config_is_never_evaluated,
                 stryker_reviewed_config_name_does_not_authorize_changed_bytes,
                 stryker_real_cross_device_temp_and_cli_precedence)


BUDGET_CASES = (budget_is_a_share_of_the_cores_by_holders, budget_caps_a_higher_caller_value_loudly,
                budget_refuses_a_value_the_command_raises_itself,
                budget_refuses_tool_flags_over_the_budget, budget_cap_fires_at_exactly_the_edge,
                budget_never_raises_a_tool_above_its_own_default,
                budget_refuses_an_unset_or_a_cleared_env, budget_covers_libtest_test_threads,
                budget_reads_tool_flags_on_any_word, budget_refuses_a_budget_name_it_cannot_read,
                budget_refuses_an_unreadable_command_naming_a_tool,
                budget_refuses_a_bad_caller_value_before_the_wait,
                history_row_is_rewritten_while_the_run_holds_its_slot,
                process_count_includes_grandchildren,
                unreadable_simctl_command_counts_as_a_boot,
                exception_after_admission_records_not_completed,
                interrupted_wrapper_with_a_live_child_is_not_ended,
                history_records_every_field_and_the_peaks,
                lane_tool_paths_preserve_precedence_and_shell_quoting,
                run_applies_the_lane_env_and_its_target_rules,
                run_mutants_uses_the_shared_target_fence,
                run_mutants_refuses_foreign_lane_target,
                queued_mutation_own_targets_reach_admitted_launch,
                queued_mutation_forwarded_own_targets_reach_admitted_launch,
                queued_mutation_targets_keep_the_requested_job_identity,
                queued_mutation_forwarded_targets_keep_the_requested_job_identity,
                run_refuses_cargo_outside_the_root_before_it_starts,
                run_builds_into_the_lanes_dir_never_its_checkout,
                simulator_boots_take_the_one_boot_slot,
                sim_boot_accepts_load94_under_declared108,
                sim_boot_waits_at_load110_over_declared108,
                sim_boot_honors_changed_declared_limit)


DISK_CASES = (fixture_refresh_ignores_host_free_space, real_disk_guard_obeys_declared_minimum)


def run_named(names):
    """Named cases keep a focused failure separate from unrelated suite prerequisites."""
    known = {c.__name__: c for c in QUEUE_CASES + BUDGET_CASES + DISK_CASES + STRYKER_CASES
             + LANE_CAP_CASES
             + (unsigned_mobile_seed_drops_only_the_signing_team, lane_env_matches_the_seed,)}
    unknown = [n for n in names if n not in known]
    if not names or unknown:
        print(f"lanes_test: --case names no known case: {unknown or 'none given'}; "
              f"cases: {', '.join(sorted(known))}", file=sys.stderr)
        return 2
    from unittest.mock import patch
    for name in names:
        before = len(failures)
        try:
            with patch.object(lanes, "queue_cwd", return_value=BOX), no_target_env():
                known[name]()
            print(f"{'PASS' if len(failures) == before else 'FAIL'} {name}")
        except SkipTest as e:
            print(f"SKIP {name}: {e}")
        except Exception as e:  # noqa: BLE001 - a crashing case is a failure, never a skip
            fail(f"{name} crashed: {type(e).__name__}: {e}")
    for failure in failures:
        print(failure)
    return 1 if failures else 0


def main():
    if sys.argv[1:2] == ["--case"]:
        return run_named(sys.argv[2:])
    for case in LIGHT_REUSE_CASES:
        try:
            case()
            print(f"PASS {case.__name__}")
        except Exception as e:  # noqa: BLE001 - a broken control must fail the suite
            fail(f"{case.__name__}: {type(e).__name__}: {e}")
    if sys.argv[1:] == ["--reuse-light-only"]:
        for failure in failures:
            print(failure)
        return 1 if failures else 0
    if sys.argv[1:] == ["--reuse-only"]:
        for case in (refresh_refuses_headroom_before_staging, failed_publication_restores_seed,
                     seed_keeps_local_units, unchanged_units_and_preparation_controls,
                     reused_manifest_dir_reads_lane_bytes,
                     retained_nextest_archive_reads_relocated_fixture, warm_lane_runs_its_own_code,
                     baked_paths_are_rebuilt_in_every_clone,
                     baked_bin_paths_rebuild_in_every_clone,
                     retained_generated_consumer_executes_lane_paths):
            try:
                case()
            except Exception as e:  # noqa: BLE001 - preserve the failing control's evidence
                fail(f"{case.__name__}: {type(e).__name__}: {e}")
        for failure in failures:
            print(failure)
        return 1 if failures else 0
    for case in QUEUE_CASES + BUDGET_CASES + STRYKER_CASES:
        try:
            from unittest.mock import patch
            with patch.object(lanes, "queue_cwd", return_value=BOX), no_target_env():
                case()
            print(f"PASS {case.__name__}")
        except SkipTest as e:
            print(f"SKIP {case.__name__}: {e}")
        except Exception as e:  # noqa: BLE001 - a crashing case is a failure, never a skip
            fail(f"{case.__name__} crashed: {type(e).__name__}: {e}")
    if sys.argv[1:] == ["--queue-only"]:
        for failure in failures:
            print(failure)
        return 1 if failures else 0
    if sys.platform != "darwin":
        # Seeds are APFS clones (`cp -c`) and lanes launch macOS apps and simulators; hosted lint
        # runs on Linux, where none of it exists.
        print(f"SKIP every lanes case: needs macOS, this host is {sys.platform}")
        return 0
    for case in (app_env_from_reaches_the_app_outside_argv,
                 app_launch_gets_a_lane_home, app_launch_parks_its_window,
                 app_launch_without_a_hook_starts_no_watcher, app_launch_names_its_owner,
                 app_launch_fails_when_the_owner_watch_does,
                 app_relaunch_retires_the_earlier_owner_watch,
                 watches_fail_when_the_screen_moves,
                 sim_viewer_is_opt_in_reused_and_closed,
                 sim_device_type_comes_from_the_runtime,
                 sim_refuses_an_unsupported_device_type_before_creating,
                 sim_runtime_omitted_is_the_newest_available_ios,
                 sim_pick_verb_prints_the_pair_or_refuses,
                 sim_omitted_runtime_and_type_create_the_newest_pair,
                 sim_failed_mint_releases_only_its_keeper_and_device,
                 sim_failed_mint_reports_cleanup_failure_and_still_stops_keeper,
                 sim_boot_waits_for_the_one_machine_slot, sim_boot_waits_for_the_load_limit,
                 sim_second_boot_for_a_job_is_refused_and_release_deletes_it,
                 warm_lane_runs_its_own_code, stale_seed_refreshes_itself,
                 merge_into_a_lane_reseeds_it_by_itself,
                 after_merge_refreshes_a_stale_seed_then_reseeds,
                 constitution_install_answers_its_own_yes_where_a_document_is_declared,
                 new_and_after_merge_install_the_constitution,
                 a_merge_on_main_names_the_constitution_install,
                 a_refused_after_merge_is_finished_by_the_next_lane_command,
                 hooks_keep_what_others_wrote, new_refuses_over_unaccounted_work,
                 *LANE_CAP_CASES,
                 hooks_lease_and_rebuild_on_commit, gate_backend_is_the_gate_maps_answer,
                 app_backend_asks_the_lanes_own_map,
                 front_end_only_reads_the_tree_against_mains_tip,
                 shared_app_builds_once_per_main_commit,
                 shared_builds_asked_not_to_build_build_nothing,
                 shared_e2e_verb_builds_once_and_prints_the_bins,
                 shared_bundle_carries_its_variants_daemon, fe_lane_app_never_builds_rust,
                 shared_app_verb_builds_once_and_prints_its_dir,
                 gate_tiers_run_on_mains_prebuilt_binaries,
                 shared_realapp_refuses_malformed_inventory,
                 e2e_bins_match_the_playwright_declaration,
                 refresh_builds_from_empty,
                 failed_refresh_keeps_seed, seed_keeps_local_units,
                 refresh_refuses_headroom_before_staging, failed_publication_restores_seed,
                 unchanged_units_and_preparation_controls, reused_manifest_dir_reads_lane_bytes,
                 retained_nextest_archive_reads_relocated_fixture,
                 retained_generated_consumer_executes_lane_paths,
                 clone_waits_for_swap, refuses_what_it_did_not_mint,
                 dead_refresh_leftovers_cleared, sweep_keeps_seeds, identities_never_collide,
                 seed_child_symlink_refused, locked_lane_is_recoverable, owner_is_never_guessed,
                 fixture_refresh_ignores_host_free_space,
                 real_disk_guard_obeys_declared_minimum,
                 short_disk_refused_before_any_write, lane_env_matches_the_seed,
                 unsigned_mobile_seed_drops_only_the_signing_team,
                 lane_dirs_carry_cargos_tag, lane_has_its_own_graph,
                 baked_paths_are_rebuilt_in_every_clone,
                 baked_rewrite_touches_only_exported_files,
                 baked_bin_paths_rebuild_in_every_clone, stale_env_units_drop_only_dead_paths,
                 foreign_lane_builds_cold_on_its_own_base,
                 new_inside_another_repository_names_it,
                 steps_cover_what_lanes_build, workspace_steps_seed_xtask,
                 workspace_steps_match_the_gate_compile,
                 app_wdio_builds_the_seeded_argv, gate_env_is_the_lane_env,
                 pdfium_env_points_every_lane_at_the_integration_checkout,
                 file_modes_flag_rides_every_lane_and_the_gate,
                 seed_stamp_records_profile_tables, seed_stamp_records_step_inputs,
                 reseed_swaps_a_moved_lane_for_the_new_seed):
        try:
            case()
        except Exception as e:  # noqa: BLE001 - a crashing case is a failure, never a skip
            fail(f"{case.__name__} crashed: {type(e).__name__}: {e}")
    for f in failures:
        print(f)
    print(f"lanes: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
