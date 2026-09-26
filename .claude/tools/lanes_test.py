"""lanes.py against a real temp repo, real cargo and a real APFS clone.

Each case builds a two-crate workspace depending on `cfg-if` from the local registry cache
(`--offline`), so a seed has one registry dependency to keep Fresh and two local packages a lane
must recompile. Nothing here touches the real scratch root: every root is under BOX, and
CASCADE_REAP_CONFINE_ROOT makes any path outside it raise.
"""

import atexit
import fcntl
import os
import shutil
import subprocess
import sys
import tempfile

TOOLS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TOOLS)
import lanes  # noqa: E402
import reap  # noqa: E402

BOX = tempfile.mkdtemp(dir="/private/tmp", prefix="lanes-test-box-")
atexit.register(shutil.rmtree, BOX, True)
os.environ[reap.CONFINE_VAR] = BOX
os.environ.pop(reap.REQUIRE_MOUNT_VAR, None)
os.environ.pop(reap.SESSION_ROOT_VAR, None)
os.environ["CARGO_NET_OFFLINE"] = "true"
os.environ["PATH"] = lanes.CARGO_BIN + os.pathsep + os.environ["PATH"]

STEPS = {"workspace": [("cli", ["cargo", "build", "--locked", "--offline"])]}
lanes.STEPS = STEPS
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
    write(f"{repo}/.gitignore", "/target\n")
    subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=repo, check=True,
                   capture_output=True)
    git("init", "-q", "-b", "main", cwd=repo)
    git("config", "user.email", "t@t", cwd=repo)
    git("config", "user.name", "t", cwd=repo)
    git("add", "-A", cwd=repo)
    git("commit", "-q", "-m", "feat(x): crates", cwd=repo)
    reap.init_root(root, repo=repo)
    os.environ[reap.SCRATCH_VAR] = root
    return repo, root


def attempt(fn):
    try:
        return fn(), None
    except Exception as e:  # noqa: BLE001 - the case asserts on it
        return None, e


def warm_lane_runs_its_own_code():
    """Deps stay Fresh; both local packages recompile; the binary is the LANE's code.

    Lane sources are back-dated below the seed's outputs: the case where freshness by mtime alone
    would hand the lane main's `util`. Only `cargo clean -p` makes it compile its own.
    """
    repo, root = make_case("warm")
    lanes.refresh(repo, ["workspace"], root)
    lane, targets = lanes.new(repo, "probe", ["workspace"], root, pnpm=False)
    write(f"{lane}/util/src/lib.rs", "pub fn v() -> u32 { 2 }\n")
    for d, _, files in os.walk(lane):
        if "/.git" in d or "/target" in d:
            continue
        for f in files:
            os.utime(os.path.join(d, f), (PAST, PAST))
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
    seed_out = subprocess.run([os.path.join(lanes.seed_path(root, "workspace"), "debug", "app")],
                              capture_output=True, text=True).stdout.strip()
    if seed_out != "1":
        fail(f"the lane's build reached back into the seed (seed binary prints {seed_out!r})")


def stale_seed_refused():
    repo, root = make_case("stale")
    lanes.refresh(repo, ["workspace"], root)
    write(f"{repo}/util/Cargo.toml",
          '[package]\nname = "util"\nversion = "0.0.0"\nedition = "2021"\n'
          '[dependencies]\nitoa = "=1.0.18"\n')
    subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=repo, check=True,
                   capture_output=True)
    git("commit", "-q", "-am", "feat(x): itoa", cwd=repo)
    lane = lanes._lane_path(repo, "stale")
    _, err = attempt(lambda: lanes.new(repo, "stale", ["workspace"], root, pnpm=False))
    if err is None or "STALE" not in str(err):
        fail(f"a seed built from another Cargo.lock was used without --allow-stale-seed ({err})")
    if os.path.lexists(lane) or os.path.lexists(lanes.lane_target(root, "stale", "workspace")):
        fail("a refused stale-seed lane still created its worktree or build dir")
    _, err = attempt(lambda: lanes.new(repo, "stale", ["workspace"], root, pnpm=False,
                                       allow_stale=True))
    if err is not None:
        fail(f"--allow-stale-seed still refused: {err}")
    lanes.refresh(repo, ["workspace"], root)
    if lanes.seed_status(root, "workspace", repo)[0] != "fresh":
        fail("a refresh from the new main did not make the seed fresh")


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
        _, err = attempt(lambda: lanes.new(repo, "locked", ["workspace"], root, pnpm=False))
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
    _, err = attempt(lambda: lanes.new(repo, "taken", ["workspace"], root, pnpm=False))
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
    _, err = attempt(lambda: lanes.new(repo, "dev-phone", ["tauri"], root, pnpm=False))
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
    """F1: no two jobs share a bundle identifier; a job that cannot carry one verbatim is refused."""
    for bad in ("a.b", "a_b", "A-B", "A", "a.", "a-", "a_"):
        _, err = attempt(lambda b=bad: lanes.app_identity(b))
        if err is None:
            fail(f"app_identity accepted {bad!r}, which collides with another job's identifier")
    seen = {}
    for job in ("a", "a-b", "ab", "a-b-c", "lane2"):
        ident, _ = lanes.app_identity(job)
        if ident in seen:
            fail(f"{job!r} and {seen[ident]!r} share identifier {ident}")
        seen[ident] = job
        if ident != f"app.hylla.test.{job}":
            fail(f"{job!r} did not carry verbatim into its identifier: {ident}")
    repo, root = make_case("ident")
    lanes.refresh(repo, ["workspace"], root)
    _, err = attempt(lambda: lanes.new(repo, "a_b", ["workspace"], root, pnpm=False))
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


def sweep_keeps_seeds():
    repo, root = make_case("sweep")
    lanes.refresh(repo, ["workspace"], root)
    env = dict(os.environ, **{reap.IDLE_VAR: "0"})
    rep = reap.sweep(root=root, repo=repo, env=env, now=4e9,
                     lsof=lambda: "p1\nn/nowhere\n", registry=os.path.join(root, "nope.json"),
                     session_scratch=None)
    if any(p.endswith(lanes.SEEDS) for p, _, _ in rep["deleted"]) \
            or not os.path.isdir(lanes.seed_path(root, "workspace")):
        fail("sweep deleted the warm seeds")


def main():
    for case in (warm_lane_runs_its_own_code, stale_seed_refused, failed_refresh_keeps_seed,
                 clone_waits_for_swap, refuses_what_it_did_not_mint,
                 dead_refresh_leftovers_cleared, sweep_keeps_seeds, identities_never_collide,
                 seed_child_symlink_refused):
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
