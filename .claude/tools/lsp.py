"""Start a language server for Claude Code's LSP tool, rooted in the checkout holding this file.

    python3 -B .claude/tools/lsp.py rust|typescript

The `hylla-lsp` plugin (`.claude/skills/hylla-lsp/`) runs `${CLAUDE_PROJECT_DIR}/.claude/tools/lsp.py`,
so the checkout is always the session's own: main, or the lane it was started in.

rust: rust-analyzer. Its `cargo check` builds in `<scratch root>/hylla-gate-lane-<job>/rust-analyzer`
for lane `wt-<job>`, and in `<scratch root>/hylla-ra-<checkout>` for any other checkout.
- WHY A SUBDIR OF THE LANE'S DIR: land.py and reap.py clean it with the lane, yet it holds its own
  cargo lock, so a re-check never waits on the lane's build and the build never waits on it.
- WHY NEVER A GATE DIR: every checkout would queue on one lock and overwrite one another's output.
- WHY RUSTUP FIRST ON PATH: Homebrew rust shadows rustup (HYLLA §11), and rust-toolchain.toml
  binds only through rustup. The job bound is the lanes' own, so N sessions cannot fill the cores.

typescript: the checkout's own pinned TypeScript, `app/node_modules/.bin/tsc --lsp --stdio`.
- WHY NOT typescript-language-server: TypeScript 7 ships no tsserver.js for it to load.

Every refusal exits non-zero and names the fix, so a server that cannot start shows as failed in
`/plugin`, never as an LSP that silently answers nothing.
"""

import os
import shutil
import sys

TOOLS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TOOLS)
import lanes  # noqa: E402
import reap  # noqa: E402

CHECKOUT = os.path.dirname(os.path.dirname(TOOLS))
LANGUAGES = ("rust", "typescript")
RA_PREFIX = "hylla-ra-"


class LspError(RuntimeError):
    pass


def _lane_job(checkout):
    name = os.path.basename(os.path.normpath(checkout))
    for prefix in reap.LANE_WORKTREE_PREFIXES:
        if name.startswith(prefix) and len(name) > len(prefix):
            return name[len(prefix):]
    return None


def rust_target_dir(checkout, env=None):
    """Where this checkout's rust-analyzer runs `cargo check`. Refuses an undeclared scratch root."""
    try:
        root = reap.scratch_root(env)
    except reap.ReapError as e:
        raise LspError(f"rust-analyzer has nowhere to build: {e}") from e
    job = _lane_job(checkout)
    if job:
        return os.path.join(lanes.lane_target(root, job, "workspace"), "rust-analyzer")
    return os.path.join(root, RA_PREFIX + os.path.basename(os.path.normpath(checkout)))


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


def rust_argv(env):
    exe = shutil.which("rust-analyzer", path=env.get("PATH"))
    if not exe:
        raise LspError("rust-analyzer is not on PATH: `rustup component add rust-analyzer` or "
                       "`brew install rust-analyzer`")
    return [exe]


def typescript_argv(checkout):
    tsc = os.path.join(checkout, "app", "node_modules", ".bin", "tsc")
    if not os.access(tsc, os.X_OK):
        raise LspError(f"{tsc} is missing: run `pnpm install` in {os.path.join(checkout, 'app')}")
    return [tsc, "--lsp", "--stdio"]


def main(argv):
    if len(argv) != 1 or argv[0] not in LANGUAGES:
        print(f"usage: lsp.py {'|'.join(LANGUAGES)} (got {' '.join(argv) or 'nothing'})",
              file=sys.stderr)
        return 2
    try:
        if argv[0] == "rust":
            env = rust_env(CHECKOUT)
            cmd = rust_argv(env)
        else:
            env = dict(os.environ)
            cmd = typescript_argv(CHECKOUT)
    except LspError as e:
        print(f"lsp.py {argv[0]}: {e}", file=sys.stderr)
        return 1
    os.chdir(CHECKOUT)
    os.execve(cmd[0], cmd, env)
    return 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
