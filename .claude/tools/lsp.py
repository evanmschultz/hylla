"""Start a language server for Claude Code's LSP tool, rooted in the checkout holding this file.

    python3 -B .claude/tools/lsp.py rust|typescript

The `hylla-lsp` plugin (`.claude/skills/hylla-lsp/`) runs `${CLAUDE_PROJECT_DIR}/.claude/tools/lsp.py`,
so the checkout is always the session's own: main, or the lane it was started in.

rust: rust-analyzer. Its `cargo check` builds in `<scratch root>/hylla-gate-lane-<job>/rust-analyzer`
for lane `wt-<job>`, and in `<scratch root>/hylla-ra-<checkout>-<path hash>` for any other checkout.
- WHY A SUBDIR OF THE LANE'S DIR: it goes when the lane's dir goes, yet it holds its own cargo
  lock, so a re-check never waits on the lane's build and the build never waits on it. A lane that
  never built has no dir `land.py`'s `cargo clean` accepts: `reap.py` removes that one, with the
  worktree or in the next sweep.
- WHY `hylla-ra-`: the sweep deletes a `hylla-` dir once it is idle. The path hash keeps two
  checkouts with one basename apart.
- WHY NEVER A GATE DIR: every checkout would queue on one lock and overwrite one another's output.
- WHY RUSTUP FIRST ON PATH: rust-toolchain.toml pins the compiler and lists rust-analyzer, and it
  binds only through rustup's proxies, so any other cargo on PATH would check with a toolchain the
  checkout does not pin. The job bound is the lanes' own, so N sessions cannot fill the cores.

typescript: the checkout's own pinned TypeScript, `app/node_modules/.bin/tsc --lsp --stdio`.
- WHY NOT typescript-language-server: TypeScript 7 ships no tsserver.js for it to load.

WHY THE WRAPPER STAYS INSTEAD OF EXEC'ING: rust-analyzer's cargo outlives it, still compiling and
holding the build dir's lock. The server runs in its own session, and everything left in that
session is stopped when the server exits or the wrapper is told to stop. A wrapper killed with
SIGKILL stops nothing.

Every refusal this file makes exits 1 and names the fix, so a server that cannot start shows as
failed in `/plugin`, never as an LSP that silently answers nothing.
"""

import contextlib
import hashlib
import os
import re
import shutil
import signal
import subprocess
import sys
import time

TOOLS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TOOLS)
import lanes  # noqa: E402
import reap  # noqa: E402

CHECKOUT = os.path.dirname(os.path.dirname(TOOLS))
LANGUAGES = ("rust", "typescript")
RA_PREFIX = "hylla-ra-"
STOP_SIGNALS = (signal.SIGTERM, signal.SIGINT, signal.SIGHUP)
# How long the server's session is asked to stop, then how long it is given to die once killed.
TERM_S = 5.0
KILL_S = 5.0
# How long rustup is given to say whether the checkout's toolchain carries the server.
WHICH_S = 10.0


class LspError(RuntimeError):
    pass


class _Stop(Exception):
    pass


def _lane_job(checkout):
    """The job whose lane dir `checkout` owns, or None. A name `lanes.py` cannot mint owns none:
    `wt-<x>-tauri` would otherwise build inside lane `<x>`'s Tauri dir."""
    name = os.path.basename(os.path.normpath(checkout))
    for prefix in reap.LANE_WORKTREE_PREFIXES:
        if name.startswith(prefix):
            try:
                return reap._check_id("lane", name[len(prefix):])
            except reap.ReapError:
                return None
    return None


def _other_dir(real):
    name = re.sub(r"[^A-Za-z0-9._-]", "_", os.path.basename(real))
    return f"{RA_PREFIX}{name}-{hashlib.sha256(os.fsencode(real)).hexdigest()[:8]}"


def rust_target_dir(checkout, env=None):
    """Where this checkout's rust-analyzer runs `cargo check`. Refuses an undeclared scratch root.

    WHY THE RESOLVED PATH DECIDES: a link's own name is not the checkout's. A link named `wt-<job>`
    would build inside that lane's dir, and one checkout would build twice under two names.
    """
    try:
        root = reap.scratch_root(env)
    except reap.ReapError as e:
        raise LspError(f"rust-analyzer has nowhere to build: {e}") from e
    real = os.path.realpath(checkout)
    job = _lane_job(real)
    if job:
        return os.path.join(lanes.lane_target(root, job, "workspace"), "rust-analyzer")
    return os.path.join(root, _other_dir(real))


def rust_env(checkout, env=None):
    """`env` with rust-analyzer's cargo pinned: target dir, rustup first, the lane job bound.

    Not `lanes.cargo_env` whole: its profile env matches a seed, and this dir has no seed, while
    incremental state is what makes a re-check after an edit fast.
    """
    env = os.environ if env is None else env
    out = {k: v for k, v in env.items() if k not in reap.CARGO_DIR_ENV}
    out["CARGO_TARGET_DIR"] = rust_target_dir(checkout, env)
    out["PATH"] = lanes.CARGO_BIN + os.pathsep + env.get("PATH", "")
    try:
        out[lanes.JOBS_VAR] = str(lanes.build_jobs(env))
    except lanes.LaneError as e:
        raise LspError(str(e)) from e
    return out


def _rustup_beside(exe):
    """The rustup `exe` is a proxy of, or None."""
    rustup = os.path.join(os.path.dirname(exe), "rustup")
    return rustup if os.path.exists(rustup) and os.path.samefile(exe, rustup) else None


def rust_argv(checkout, env, which_s=WHICH_S):
    """The first rust-analyzer on PATH that can run for `checkout`.

    WHY A RUSTUP PROXY IS ASKED FIRST: rustup installs one whether or not the checkout's toolchain
    carries the component, and without it the proxy fails naming no fix.
    WHY ITS OUTPUT IS CAPTURED: rustup answers on stdout, which is the server's channel.
    WHY THE ANSWER IS BOUNDED: a rustup waiting on a toolchain download would leave the session
    with a server that never starts and says nothing.
    """
    for folder in env.get("PATH", "").split(os.pathsep):
        exe = shutil.which("rust-analyzer", path=folder)
        if not exe:
            continue
        rustup = _rustup_beside(exe)
        if rustup is None:
            return [exe]
        # In the checkout, so its rust-toolchain.toml decides the toolchain asked about.
        try:
            asked = subprocess.run([rustup, "which", "rust-analyzer"], cwd=checkout, env=env,
                                   stdin=subprocess.DEVNULL, capture_output=True,
                                   timeout=which_s)
        except subprocess.TimeoutExpired:
            raise LspError(f"`rustup which rust-analyzer` gave no answer in {which_s:g} s: run "
                           f"it in {checkout} to see what it waits on") from None
        if asked.returncode == 0:
            return [exe]
    raise LspError("rust-analyzer is not installed for this checkout's toolchain: "
                   "rust-toolchain.toml lists it, so run `rustup component add rust-analyzer` "
                   "in the checkout")


def typescript_argv(checkout):
    tsc = os.path.join(checkout, "app", "node_modules", ".bin", "tsc")
    if not os.access(tsc, os.X_OK):
        raise LspError(f"{tsc} is missing: run `pnpm install` in {os.path.join(checkout, 'app')}")
    return [tsc, "--lsp", "--stdio"]


def _session_members(sid):
    """Every live pid in session `sid`.

    WHY THE SESSION, NOT THE PROCESS GROUP: a child may lead a group of its own and is still in
    the session, and an orphan's parent no longer names the server.
    """
    listed = subprocess.run(["/bin/ps", "-axo", "pid="], stdin=subprocess.DEVNULL,
                            capture_output=True, text=True, check=True).stdout
    members = []
    for pid in map(int, listed.split()):
        with contextlib.suppress(OSError):
            if os.getsid(pid) == sid:
                members.append(pid)
    return members


def _end_session(sid, term_s, kill_s):
    """Stop everything in session `sid`: SIGTERM for `term_s`, then SIGKILL for `kill_s`.
    Returns the pids still alive after both."""
    start = time.monotonic()
    while True:
        members = _session_members(sid)
        waited = time.monotonic() - start
        if not members or waited >= term_s + kill_s:
            return members
        for pid in members:
            with contextlib.suppress(OSError):
                os.kill(pid, signal.SIGKILL if waited >= term_s else signal.SIGTERM)
        time.sleep(0.05)


def supervise(cmd, env, cwd, term_s=TERM_S, kill_s=KILL_S):
    """Run the server on this process's stdio and return its exit code, once nothing it started
    is left running."""
    def stop(signum, _frame):
        raise _Stop(signum)

    before = {s: signal.signal(s, stop) for s in STOP_SIGNALS}
    child, left = None, []
    try:
        child = subprocess.Popen(cmd, env=env, cwd=cwd, start_new_session=True)
        code = child.wait()
    except _Stop as e:
        code = 128 + e.args[0]
    finally:
        for s in STOP_SIGNALS:
            signal.signal(s, signal.SIG_IGN)
        if child is not None:
            left = _end_session(child.pid, term_s, kill_s)
        for s, handler in before.items():
            signal.signal(s, handler)
    if left:
        print(f"lsp.py: {cmd[0]} left processes that would not die: "
              f"{' '.join(map(str, left))}: stop them with `kill -9`", file=sys.stderr)
        return 1
    return code if code >= 0 else 128 - code


def main(argv):
    if len(argv) != 1 or argv[0] not in LANGUAGES:
        print(f"usage: lsp.py {'|'.join(LANGUAGES)} (got {' '.join(argv) or 'nothing'})",
              file=sys.stderr)
        return 2
    try:
        if argv[0] == "rust":
            env = rust_env(CHECKOUT)
            cmd = rust_argv(CHECKOUT, env)
        else:
            env = dict(os.environ)
            cmd = typescript_argv(CHECKOUT)
    except LspError as e:
        print(f"lsp.py {argv[0]}: {e}", file=sys.stderr)
        return 1
    return supervise(cmd, env, CHECKOUT)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
