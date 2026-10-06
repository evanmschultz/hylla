"""lsp.py and the `hylla-lsp` plugin against real checkouts, a real scratch root and real servers.

The two end-to-end cases start the real rust-analyzer and the pinned TypeScript server through
lsp.py and read their `initialize` reply: a wrapper that resolves the wrong binary, or none, fails
there. The suite touches one dir of the real scratch root, its own leased BOX: every root a case
uses is under it, and CASCADE_REAP_CONFINE_ROOT makes any path outside it raise.
WHY BOX IS UNDER THE SCRATCH ROOT: the real rust-analyzer runs cargo there, and anywhere else that
build lands on the boot disk.
"""

import atexit
import contextlib
import hashlib
import io
import json
import os
import shutil
import signal
import subprocess
import sys
import tempfile
import time

TOOLS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TOOLS)
import lanes  # noqa: E402
import lsp  # noqa: E402
import reap  # noqa: E402

CHECKOUT = os.path.dirname(os.path.dirname(TOOLS))
# Read before the confinement below, which would refuse the real root.
try:
    SCRATCH = reap.scratch_root()
except reap.ReapError as e:
    sys.exit(f"lsp_test: the suite has nowhere to build: {e}")
# Leased to this run: a sweep keeps it while the suite lives and takes it if the suite is killed.
BOX = reap.lease(f"hylla-lsp-test-{os.getpid()}", root=SCRATCH, owner=os.getpid())
atexit.register(shutil.rmtree, BOX, True)
os.environ[reap.CONFINE_VAR] = BOX
os.environ.pop(reap.REQUIRE_MOUNT_VAR, None)

failures = []


def fail(msg):
    failures.append(msg)


def scratch():
    """An initialised scratch root inside BOX."""
    root = os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="root-"))
    with open(os.path.join(root, reap.MARKER), "w", encoding="utf-8") as fh:
        fh.write(root)
    return root


def env_with(root):
    return {**os.environ, reap.SCRATCH_VAR: root}


def other(root, checkout, name=None):
    """The dir a checkout that is no lane builds in: its name, then a hash of where it is."""
    real = os.path.realpath(checkout)
    tag = hashlib.sha256(real.encode()).hexdigest()[:8]
    return os.path.join(root, f"{lsp.RA_PREFIX}{name or os.path.basename(real)}-{tag}")


def test_the_suite_builds_only_under_the_declared_scratch_root():
    # The real rust-analyzer case runs cargo under BOX: anywhere else it fills the boot disk.
    if os.path.dirname(os.path.realpath(BOX)) != SCRATCH:
        fail(f"the suite's box {BOX!r} is not directly under the scratch root {SCRATCH!r}")
    if reap.lease_refusal(BOX) != f"leased to live pid {os.getpid()}":
        fail(f"the suite's box is not leased to the suite, so a sweep may take it mid-run: "
             f"{reap.lease_refusal(BOX)!r}")


def test_lane_checkout_checks_in_its_own_lane_dir():
    root = scratch()
    for name in ("wt-alpha", "cas-wt-alpha"):
        got = lsp.rust_target_dir(f"/x/lanes/{name}", env_with(root))
        want = os.path.join(root, reap.LANE_PREFIX + "alpha", "rust-analyzer")
        if got != want:
            fail(f"{name}: rust-analyzer target {got!r}, want {want!r}")


def test_two_lanes_never_share_a_target():
    root = scratch()
    a = lsp.rust_target_dir("/x/lanes/wt-alpha", env_with(root))
    b = lsp.rust_target_dir("/x/lanes/wt-beta", env_with(root))
    if a == b or a.startswith(b + os.sep) or b.startswith(a + os.sep):
        fail(f"two lanes share a rust-analyzer target: {a!r} vs {b!r}")


def test_main_checkout_never_uses_a_gate_dir():
    root = scratch()
    got = lsp.rust_target_dir("/x/main", env_with(root))
    if got != other(root, "/x/main"):
        fail(f"main: rust-analyzer target {got!r}")
    rel = os.path.relpath(got, root).split(os.sep)[0]
    if rel in reap.STANDING or rel.startswith(reap.LANE_PREFIX):
        fail(f"main's rust-analyzer target {got!r} is a gate or lane dir")


def test_undeclared_scratch_root_refuses_naming_the_variable():
    env = {k: v for k, v in os.environ.items() if k != reap.SCRATCH_VAR}
    try:
        got = lsp.rust_target_dir("/x/lanes/wt-alpha", env)
    except lsp.LspError as e:
        if reap.SCRATCH_VAR not in str(e):
            fail(f"undeclared root refused without naming {reap.SCRATCH_VAR}: {e}")
        return
    fail(f"undeclared scratch root was accepted: {got!r}")


def test_rust_env_pins_target_and_rustup_cargo():
    root = scratch()
    env = {**env_with(root), "CARGO_BUILD_TARGET_DIR": "/elsewhere", "PATH": "/usr/local/bin"}
    got = lsp.rust_env("/x/lanes/wt-alpha", env)
    if got.get("CARGO_TARGET_DIR") != lsp.rust_target_dir("/x/lanes/wt-alpha", env):
        fail(f"CARGO_TARGET_DIR not pinned: {got.get('CARGO_TARGET_DIR')!r}")
    if "CARGO_BUILD_TARGET_DIR" in got:
        fail("CARGO_BUILD_TARGET_DIR survived: it would move rust-analyzer's cargo elsewhere")
    if not got["PATH"].startswith(lanes.CARGO_BIN + os.pathsep):
        fail(f"PATH does not start with rustup's cargo: {got['PATH']!r}")


def test_typescript_is_the_checkouts_own_pinned_server():
    got = lsp.typescript_argv(CHECKOUT)
    want = [os.path.join(CHECKOUT, "app", "node_modules", ".bin", "tsc"), "--lsp", "--stdio"]
    if got != want:
        fail(f"typescript argv {got!r}, want {want!r}")


def test_typescript_without_node_modules_refuses_naming_the_fix():
    bare = tempfile.mkdtemp(dir=BOX, prefix="bare-")
    try:
        got = lsp.typescript_argv(bare)
    except lsp.LspError as e:
        if "pnpm install" not in str(e):
            fail(f"missing node_modules refused without naming `pnpm install`: {e}")
        return
    fail(f"a checkout without app/node_modules was accepted: {got!r}")


def test_unknown_language_exits_non_zero():
    p = subprocess.run([sys.executable, "-B", os.path.join(TOOLS, "lsp.py"), "cobol"],
                       capture_output=True, text=True, timeout=30)
    if p.returncode == 0 or "cobol" not in p.stderr:
        fail(f"unknown language: exit {p.returncode}, stderr {p.stderr!r}")


def test_plugin_routes_every_extension_through_this_checkouts_wrapper():
    path = os.path.join(CHECKOUT, ".claude", "skills", "hylla-lsp", ".claude-plugin",
                        "plugin.json")
    with open(path, encoding="utf-8") as fh:
        servers = json.load(fh)["lspServers"]
    seen = {}
    for name, s in servers.items():
        argv = [s["command"], *s.get("args", [])]
        if argv[:3] != ["python3", "-B", "${CLAUDE_PROJECT_DIR}/.claude/tools/lsp.py"]:
            fail(f"server {name} does not run this checkout's lsp.py: {argv!r}")
            continue
        lang = argv[-1]
        if len(argv) != 4 or lang not in lsp.LANGUAGES:
            fail(f"server {name} asks lsp.py for {argv[3:]!r}, which it does not start")
        # A server rooted anywhere else answers for another checkout's files.
        if s.get("workspaceFolder") != "${CLAUDE_PROJECT_DIR}":
            fail(f"server {name} is rooted at {s.get('workspaceFolder')!r}, not the session's "
                 f"checkout")
        for ext, language_id in s["extensionToLanguage"].items():
            seen[ext] = (lang, language_id)
    # (the server lsp.py starts, the LSP language id the file is opened as)
    want = {".rs": ("rust", "rust"),
            ".ts": ("typescript", "typescript"), ".mts": ("typescript", "typescript"),
            ".cts": ("typescript", "typescript"), ".tsx": ("typescript", "typescriptreact"),
            ".js": ("typescript", "javascript"), ".mjs": ("typescript", "javascript"),
            ".cjs": ("typescript", "javascript"), ".jsx": ("typescript", "javascriptreact")}
    for ext in sorted(set(want) | set(seen)):
        if seen.get(ext) != want.get(ext):
            fail(f"{ext} is served by {seen.get(ext)!r}, want {want.get(ext)!r}")


def test_project_settings_turn_off_the_generic_servers():
    with open(os.path.join(CHECKOUT, ".claude", "settings.json"), encoding="utf-8") as fh:
        plugins = json.load(fh)["enabledPlugins"]
    for pid in ("typescript-lsp@claude-plugins-official", "rust-analyzer-lsp@claude-plugins-official"):
        if plugins.get(pid) is not False:
            fail(f"{pid} is not disabled for this repo: two servers would claim one extension")
    if plugins.get("hylla-lsp@skills-dir") is not True:
        fail("hylla-lsp@skills-dir is not enabled for this repo")


def test_checkout_name_decides_the_target():
    root = scratch()
    lane = os.path.join(root, reap.LANE_PREFIX + "{}", "rust-analyzer")
    for checkout, want in (
            ("/x/lanes/wt-alpha/", lane.format("alpha")),
            ("/x/lanes/wt-a-b", lane.format("a-b")),
            ("/x/main/", other(root, "/x/main")),
            # A prefix with no job after it names no lane: its dir would be every lane's parent.
            ("/x/wt-", other(root, "/x/wt-")),
            ("/x/cas-wt-", other(root, "/x/cas-wt-")),
            ("/x/water", other(root, "/x/water")),
            # A name lanes.py cannot mint: as a lane it would build inside lane alpha's Tauri dir.
            ("/x/lanes/wt-alpha-tauri", other(root, "/x/lanes/wt-alpha-tauri")),
            ("/x/lanes/cas-wt-alpha-tauri", other(root, "/x/lanes/cas-wt-alpha-tauri")),
            ("/x/my notes", other(root, "/x/my notes", "my_notes"))):
        got = lsp.rust_target_dir(checkout, env_with(root))
        if got != want:
            fail(f"{checkout}: rust-analyzer target {got!r}, want {want!r}")
    a, b = (lsp.rust_target_dir(c, env_with(root)) for c in ("/x/main", "/y/main"))
    if a == b:
        fail(f"two checkouts named main share a rust-analyzer target: {a!r}")


# What the wrapper started, as the started process saw it: a real server cannot report the env and
# cwd it was handed, so the cases below put this where the wrapper looks for one. `env` by full
# path: one case hands the server a PATH holding nothing but rustup's bin.
PROBE = ('#!/bin/sh\n'
         '{ printf "cwd=%s\\n" "$(pwd -P)"; printf "argv=%s\\n" "$*"; printf "exe=%s\\n" "$0";\n'
         '  /usr/bin/env; } > "$LSP_PROBE_OUT"\n')
# rustup and its `rust-analyzer` proxy in one file, as rustup installs them. Asked `which`, it
# records where it was asked and exits $LSP_RUSTUP_WHICH (default 0), printing on success where
# the toolchain's own server is, as rustup does. Run as the proxy, it records that and fails: the
# proxy is never the server to start.
RUSTUP = ('#!/bin/sh\n'
          'case "$0" in */rustup)\n'
          '  pwd -P > "${LSP_ASKED:-/dev/null}"\n'
          '  if [ "${LSP_RUSTUP_WHICH:-0}" = 0 ]; then\n'
          '    printf "%s\\n" "$HOME/toolchain/bin/rust-analyzer"; fi\n'
          '  exit "${LSP_RUSTUP_WHICH:-0}";;\n'
          'esac\n'
          'printf "proxy=%s\\n" "$0" > "$LSP_PROBE_OUT"\n'
          'exit 99\n')
# A server with what rust-analyzer leaves behind: a child in its own process group, as its build
# scripts' cargo is, and one leading a group of its own. It exits 7 when its stdin closes.
FAMILY = ('#!/bin/sh\n'
          '/bin/sleep 600 &\n'
          'same=$!\n'
          f'{sys.executable} -c \'import os; os.setpgid(0, 0); '
          'open(os.environ["LSP_PROBE_OUT"] + ".own", "w").close(); '
          'os.execv("/bin/sleep", ["sleep", "601"])\' &\n'
          'own=$!\n'
          'while [ ! -e "$LSP_PROBE_OUT.own" ]; do /bin/sleep 0.05; done\n'
          'printf "server=%s\\nsame_group=%s\\nown_group=%s\\n" "$$" "$same" "$own" '
          '> "$LSP_PROBE_OUT"\n'
          '/bin/cat > /dev/null\n'
          'exit 7\n')
# A server that exits at once and leaves a child no SIGTERM stops.
STUBBORN = ('#!/bin/sh\n'
            '/bin/sh -c \'trap "" TERM; echo $$ > "$LSP_PROBE_OUT"; '
            'while :; do /bin/sleep 1; done\' &\n'
            'while [ ! -s "$LSP_PROBE_OUT" ]; do /bin/sleep 0.05; done\n')
# A server that exits at once and leaves a child that needs a second to stop cleanly once asked.
GRACEFUL = ('#!/bin/sh\n'
            f'{sys.executable} -c \'\n'
            'import os, signal, time\n'
            'out = os.environ["LSP_PROBE_OUT"]\n'
            'def stop(*_):\n'
            '    signal.signal(signal.SIGTERM, signal.SIG_IGN)\n'
            '    time.sleep(1)\n'
            '    open(out + ".clean", "w").close()\n'
            '    os._exit(0)\n'
            'signal.signal(signal.SIGTERM, stop)\n'
            'with open(out, "w") as fh:\n'
            '    fh.write(str(os.getpid()))\n'
            'while True:\n'
            '    time.sleep(1)\n'
            '\' &\n'
            'while [ ! -s "$LSP_PROBE_OUT" ]; do /bin/sleep 0.05; done\n')
# A server the kernel kills, as one out of memory is.
KILLED = '#!/bin/sh\nkill -KILL $$\n'
# The one message a server writes; anything else on the wrapper's stdout breaks the client's framing.
FRAME = b'Content-Length: 2\r\n\r\n{}'
# A server that writes FRAME and nothing else.
FRAMES = '#!/bin/sh\nprintf "Content-Length: 2\\r\\n\\r\\n{}"\n'
# rustup that never answers `which`, as one waiting on a download: it records its pid and waits.
RUSTUP_HANGS = ('#!/bin/sh\n'
                'case "$0" in */rustup) echo $$ > "$LSP_ASKED"; exec /bin/sleep 600;; esac\n'
                + PROBE.split("\n", 1)[1])
# Every way of naming Homebrew, which is never where this checkout's server comes from.
BREW = ("brew", "/opt/homebrew", "/usr/local/cellar", "linuxbrew")


def git(*a, cwd):
    p = subprocess.run(["git", *a], cwd=cwd, capture_output=True, text=True)
    if p.returncode:
        raise AssertionError(f"git {a}: {p.stderr}")
    return p.stdout


def _executable(path, text=PROBE, mode=0o755):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as fh:
        fh.write(text)
    os.chmod(path, mode)
    return path


def _copy_tools(dest):
    """These tools, as a checkout carries them: lsp.py finds its checkout from its own path."""
    tools = os.path.join(dest, ".claude", "tools")
    os.makedirs(tools)
    for name in sorted(os.listdir(TOOLS)):
        if name.endswith(".py") and not name.endswith("_test.py"):
            shutil.copy(os.path.join(TOOLS, name), tools)


_CHECKOUTS = {}


def checkouts():
    """{name: path}: one real repository carrying these tools, checked out every way a session
    meets it. `main` is the repository, `wt-alpha` and `wt-docs` are real lane worktrees beside it,
    and `notes` is a plain directory that is no checkout of anything."""
    if _CHECKOUTS:
        return _CHECKOUTS
    base = os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="repo-"))
    main_dir = os.path.join(base, "main")
    _copy_tools(main_dir)
    git("init", "-q", "-b", "main", cwd=main_dir)
    git("config", "user.email", "t@t", cwd=main_dir)
    git("config", "user.name", "t", cwd=main_dir)
    git("add", "-A", cwd=main_dir)
    git("commit", "-q", "-m", "chore(tools): the tools", cwd=main_dir)
    _CHECKOUTS["main"] = main_dir
    for lane in ("wt-alpha", "wt-docs"):
        path = os.path.join(base, "lanes", lane)
        git("worktree", "add", "-q", "-b", lane, path, cwd=main_dir)
        _CHECKOUTS[lane] = path
    notes = os.path.join(base, "elsewhere", "notes")
    _copy_tools(notes)
    _CHECKOUTS["notes"] = notes
    return _CHECKOUTS


def _tree(path):
    found = set()
    for parent, dirs, files in os.walk(path):
        found.update(os.path.relpath(os.path.join(parent, n), path) for n in dirs + files)
    return found


def _home(server=PROBE):
    """A HOME whose rustup toolchain carries `server` as its rust-analyzer, or that holds nothing."""
    if server:
        return _rustup_home(RUSTUP, server)
    return os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="home-"))


def _toolchain_server(home):
    """Where RUSTUP says the toolchain's server is, under `home`."""
    return os.path.join(home, "toolchain", "bin", "rust-analyzer")


def _rustup_home(rustup, server=None):
    """A HOME as rustup installs one: `rustup`, and `rust-analyzer` a link to it. `rustup` is the
    text of a stand-in, or None for a link to this host's real rustup, which finds no toolchain
    under this HOME. `server`, when given, is the toolchain's own server."""
    home = _home(None)
    path = os.path.join(home, ".cargo", "bin", "rustup")
    if rustup:
        _executable(path, rustup)
    else:
        os.makedirs(os.path.dirname(path))
        os.symlink(os.path.realpath(os.path.join(lanes.CARGO_BIN, "rustup")), path)
    os.symlink("rustup", os.path.join(os.path.dirname(path), "rust-analyzer"))
    if server:
        _executable(_toolchain_server(home), server)
    return home


def _session_env(root, home, out, extra=None):
    """A session's env. An `extra` value of None removes that variable."""
    env = {"PATH": "/usr/bin:/bin", "HOME": home, reap.CONFINE_VAR: BOX, "LSP_PROBE_OUT": out}
    if root is not None:
        env[reap.SCRATCH_VAR] = root
    env.update(extra or {})
    return {k: v for k, v in env.items() if v is not None}


def _session(checkout, args, root, home, extra=None, cwd=None):
    """Run `checkout`'s own lsp.py as a session would. Returns (the finished process, what the
    probe saw or None, every path the run added to or removed from the checkout and the scratch
    root)."""
    out = os.path.join(tempfile.mkdtemp(dir=BOX, prefix="probe-"), "seen")
    env = _session_env(root, home, out, extra)
    watched = [checkout] + ([root] if root and os.path.isdir(root) else [])
    before = [_tree(p) for p in watched]
    argv = [sys.executable, "-B", os.path.join(checkout, ".claude", "tools", "lsp.py"), *args]
    p = subprocess.run(argv, cwd=cwd or BOX, env=env, stdin=subprocess.DEVNULL,
                       capture_output=True, text=True, timeout=60)
    changed = set()
    for path, was in zip(watched, before):
        changed |= {os.path.join(path, rel) for rel in _tree(path) ^ was}
    seen = None
    if os.path.exists(out):
        with open(out, encoding="utf-8") as fh:
            seen = dict(line.rstrip("\n").split("=", 1) for line in fh if "=" in line)
    return p, seen, changed


def test_every_checkout_shape_starts_rust_analyzer_pinned_and_writes_nothing():
    root, home, where = scratch(), _home(), checkouts()
    os.makedirs(os.path.join(root, reap.LANE_PREFIX + "alpha"))
    lane = os.path.join(root, reap.LANE_PREFIX + "{}", "rust-analyzer")
    # Every way a caller's env could send cargo to `<workspace>/target` or to another lane.
    hostile = {"CARGO_TARGET_DIR": "target", "CARGO_BUILD_TARGET_DIR": "target",
               "CARGO_BUILD_BUILD_DIR": "/elsewhere"}
    default_jobs = str(max(1, (os.cpu_count() or 1) // lanes.JOBS_SHARE))
    for name, want, extra, jobs in (
            ("main", other(root, where["main"]), {}, default_jobs),
            ("wt-alpha", lane.format("alpha"), {}, default_jobs),
            ("wt-alpha", lane.format("alpha"), {lanes.JOBS_VAR: "1"}, "1"),
            # A docs lane has no build dir, and starting the server must not make one.
            ("wt-docs", lane.format("docs"), {}, default_jobs),
            ("notes", other(root, where["notes"]), {}, default_jobs),
            # A session env with no PATH at all still finds rustup's server.
            ("wt-alpha", lane.format("alpha"), {"PATH": None}, default_jobs)):
        p, seen, changed = _session(where[name], ["rust"], root, home, {**hostile, **extra})
        if p.returncode or seen is None:
            fail(f"{name}: rust-analyzer was not started: exit {p.returncode}, {p.stderr!r}")
            continue
        for key, value in (("CARGO_TARGET_DIR", want), (lanes.JOBS_VAR, jobs),
                           ("cwd", where[name]), ("argv", ""), ("exe", _toolchain_server(home))):
            if seen.get(key) != value:
                fail(f"{name}: the server saw {key}={seen.get(key)!r}, want {value!r}")
        for key in reap.CARGO_DIR_ENV:
            if key in seen:
                fail(f"{name}: the server saw {key}={seen[key]!r}: cargo would build there")
        if not seen.get("PATH", "").startswith(os.path.join(home, ".cargo", "bin") + os.pathsep):
            fail(f"{name}: the server's PATH does not start with rustup's: {seen.get('PATH')!r}")
        if changed:
            fail(f"{name}: starting the server wrote {sorted(changed)}")


def test_typescript_starts_in_its_checkout_from_any_cwd():
    root, home = scratch(), _home()
    checkout = os.path.join(os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="ts-")), "wt-ts")
    _copy_tools(checkout)
    _executable(os.path.join(checkout, "app", "node_modules", ".bin", "tsc"))
    # TypeScript builds nothing, so what stops rust-analyzer must not stop it, and the session's
    # env reaches it as it was.
    for label, case_root, extra in (
            ("scratch root declared", root, {}),
            ("no scratch root", None, {}),
            ("scratch root never initialised", os.path.realpath(tempfile.mkdtemp(dir=BOX)), {}),
            ("zero jobs", root, {lanes.JOBS_VAR: "0"}),
            ("a caller's cargo dirs", root, {"CARGO_TARGET_DIR": "target",
                                             "CARGO_BUILD_TARGET_DIR": "target"})):
        p, seen, changed = _session(checkout, ["typescript"], case_root, home, extra)
        if p.returncode or seen is None:
            fail(f"typescript, {label}: not started: exit {p.returncode}, {p.stderr!r}")
            continue
        for key, value in (("cwd", checkout), ("argv", "--lsp --stdio"),
                           ("PATH", "/usr/bin:/bin"), *extra.items()):
            if seen.get(key) != value:
                fail(f"typescript, {label}: the server saw {key}={seen.get(key)!r}, want {value!r}")
        if changed:
            fail(f"typescript, {label}: starting the server wrote {sorted(changed)}")


def test_every_refusal_exits_1_names_the_fix_and_starts_nothing():
    root, home, where = scratch(), _home(), checkouts()
    unmarked = os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="unmarked-"))
    locked = os.path.join(os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="ts-")), "wt-locked")
    _copy_tools(locked)
    _executable(os.path.join(locked, "app", "node_modules", ".bin", "tsc"), mode=0o644)
    for label, checkout, language, case_root, case_home, extra, needle in (
            ("no scratch root", where["wt-alpha"], "rust", None, home, {}, reap.SCRATCH_VAR),
            ("no scratch root, main", where["main"], "rust", None, home, {}, reap.SCRATCH_VAR),
            ("relative scratch root", where["wt-alpha"], "rust", "scratch", home, {},
             "not an absolute path"),
            ("scratch root never initialised", where["wt-alpha"], "rust", unmarked, home, {},
             reap.MARKER),
            ("zero jobs", where["wt-alpha"], "rust", root, home, {lanes.JOBS_VAR: "0"},
             lanes.JOBS_VAR),
            ("all cores but one", where["wt-alpha"], "rust", root, home, {lanes.JOBS_VAR: "-1"},
             lanes.JOBS_VAR),
            ("jobs not a number", where["wt-alpha"], "rust", root, home,
             {lanes.JOBS_VAR: "many"}, lanes.JOBS_VAR),
            ("no rustup", where["wt-alpha"], "rust", root, _home(None), {},
             "rustup component add rust-analyzer"),
            # This host's shape: rustup's proxy is always there, the component is not.
            ("only rustup's proxy, real rustup", where["wt-alpha"], "rust", root,
             _rustup_home(None), {}, "rustup component add rust-analyzer"),
            ("only rustup's proxy", where["wt-alpha"], "rust", root, _rustup_home(RUSTUP),
             {"LSP_RUSTUP_WHICH": "1", "LSP_ASKED": os.devnull},
             "rustup component add rust-analyzer"),
            ("docs lane, no node_modules", where["wt-docs"], "typescript", root, home, {},
             "pnpm install"),
            ("not a checkout, no node_modules", where["notes"], "typescript", root, home, {},
             "pnpm install"),
            ("tsc not executable", locked, "typescript", root, home, {}, "pnpm install")):
        p, seen, changed = _session(checkout, [language], case_root, case_home, extra)
        if p.returncode != 1:
            fail(f"{label}: exit {p.returncode}, want 1: {p.stderr!r}")
        if not p.stderr.startswith(f"lsp.py {language}: ") or needle not in p.stderr:
            fail(f"{label}: refused without naming {needle!r}: {p.stderr!r}")
        if "Traceback" in p.stderr or p.stdout:
            fail(f"{label}: a refusal is one line on stderr: {p.stdout!r} {p.stderr!r}")
        if seen is not None:
            fail(f"{label}: a server was started anyway: {seen.get('argv')!r}")
        if changed:
            fail(f"{label}: the refusal wrote {sorted(changed)}")


def test_wrong_arguments_exit_2_with_usage_and_start_nothing():
    root, home, where = scratch(), _home(), checkouts()
    for args in ([], ["cobol"], ["Rust"], ["rust", "typescript"], ["rust", "--version"]):
        p, seen, changed = _session(where["wt-alpha"], args, root, home)
        if p.returncode != 2 or not p.stderr.startswith("usage: lsp.py rust|typescript"):
            fail(f"{args}: exit {p.returncode}, stderr {p.stderr!r}")
        if seen is not None or changed:
            fail(f"{args}: a wrong call started {seen and seen.get('argv')!r}, wrote "
                 f"{sorted(changed)}")


def test_only_the_server_rustup_names_for_the_checkout_is_started():
    root, where = scratch(), checkouts()
    elsewhere = os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="standalone-"))
    # A standalone install on PATH, as Homebrew or a download puts one.
    _executable(os.path.join(elsewhere, "rust-analyzer"))
    # A standalone server in rustup's own bin, where rustup's proxy would otherwise be.
    beside = _home(None)
    _executable(os.path.join(beside, ".cargo", "bin", "rustup"), RUSTUP)
    _executable(os.path.join(beside, ".cargo", "bin", "rust-analyzer"))
    # (label, what `rustup which` exits with or None for the real rustup, HOME, whether the
    # toolchain's server is the one to start or else nothing is, where rustup must have been asked
    # or None for never)
    for label, which, home, ours, asked_in in (
            ("the toolchain has it", "0", _rustup_home(RUSTUP, PROBE), True, where["wt-alpha"]),
            ("the toolchain lacks it", "1", _rustup_home(RUSTUP, PROBE), False,
             where["wt-alpha"]),
            ("the toolchain lacks it, real rustup", None, _rustup_home(None), False, None),
            ("no rustup at all", "0", _home(None), False, None),
            ("a standalone server in rustup's bin, the toolchain lacks it", "1", beside, False,
             where["wt-alpha"]),
            ("rustup names a server that is not there", "0", _rustup_home(RUSTUP), False,
             where["wt-alpha"])):
        asked = os.path.join(tempfile.mkdtemp(dir=BOX, prefix="asked-"), "cwd")
        p, seen, _ = _session(where["wt-alpha"], ["rust"], root, home,
                              {"PATH": elsewhere + os.pathsep + "/usr/bin:/bin",
                               "LSP_RUSTUP_WHICH": which, "LSP_ASKED": asked})
        if ours:
            want = _toolchain_server(home)
            if p.returncode or seen is None or seen.get("exe") != want:
                fail(f"{label}: started {seen and seen.get('exe')!r}, want {want!r}: exit "
                     f"{p.returncode}, {p.stderr!r}")
        elif p.returncode != 1 or seen is not None or (
                "run `rustup component add rust-analyzer` in the checkout" not in p.stderr):
            fail(f"{label}: started {seen and (seen.get('exe') or seen.get('proxy'))!r}, exit "
                 f"{p.returncode}, want a refusal naming the rustup fix: {p.stderr!r}")
        # Asked anywhere else, rustup answers for another toolchain than the checkout pins.
        cwd = None
        if os.path.exists(asked):
            with open(asked, encoding="utf-8") as fh:
                cwd = fh.read().strip()
        if which is not None and cwd != asked_in:
            fail(f"{label}: rustup was asked in {cwd!r}, want {asked_in!r}")


def _toolchain_file(listed):
    """A checkout whose rust-toolchain.toml lists `listed` as its components, is the text
    `listed`, or does not exist."""
    checkout = os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="toolchain-"))
    if listed is not None:
        if not isinstance(listed, str):
            listed = ('[toolchain]\nchannel = "1.99.0"\n'
                      f'components = [{", ".join(json.dumps(c) for c in listed)}]\n')
        with open(os.path.join(checkout, "rust-toolchain.toml"), "w", encoding="utf-8") as fh:
            fh.write(listed)
    return checkout


def test_a_rust_refusal_says_the_toolchain_lists_the_server_only_when_it_does():
    # (label, the checkout's components or None for no file, whether the refusal may say it)
    for label, listed, says in (
            ("listed", ["rustfmt", "rust-analyzer"], True),
            ("not listed", ["rustfmt", "clippy"], False),
            ("only a longer name", ["rust-analyzer-preview"], False),
            ("only in a comment", '[toolchain]\n# components = ["rust-analyzer"]\n'
                                  'components = ["rustfmt"] # not "rust-analyzer"\n', False),
            ("across lines, single quotes", "[toolchain]\ncomponents = [\n  'rustfmt',\n"
                                            "  'rust-analyzer', # the server\n]\n", True),
            ("no rust-toolchain.toml", None, False)):
        checkout = _toolchain_file(listed)
        for shape, home, which in (("no rustup", _home(None), "0"),
                                   ("the toolchain lacks it", _rustup_home(RUSTUP), "1")):
            env = {"PATH": os.path.join(home, ".cargo", "bin"), "HOME": home,
                   "LSP_RUSTUP_WHICH": which}
            try:
                got = lsp.rust_argv(checkout, env, which_s=5)
            except lsp.LspError as e:
                said = "rust-toolchain.toml lists it" in str(e)
                if said != says or "rustup component add rust-analyzer" not in str(e):
                    fail(f"{label}, {shape}: says the toolchain lists it {said}, want {says}: {e}")
            else:
                fail(f"{label}, {shape}: accepted {got!r}")


def test_the_wrapper_loads_under_the_oldest_python3_a_session_may_run():
    # The plugin runs bare `python3`, and macOS's own is 3.9.
    old = "/usr/bin/python3"
    if not os.path.isfile(old):
        print(f"SKIP the wrapper under {old}: not on this host")
        return
    p = subprocess.run([old, "-B", "-c", f"import sys; sys.path.insert(0, {TOOLS!r}); import lsp"],
                       capture_output=True, text=True, timeout=60)
    if p.returncode:
        fail(f"lsp.py does not load under {old}: {p.stderr[-300:]!r}")


def test_no_rust_refusal_names_homebrew():
    root, where = scratch(), checkouts()
    for label, checkout, home, which in (
            ("no rustup", where["wt-alpha"], _home(None), "0"),
            ("the toolchain lacks it", where["wt-alpha"], _rustup_home(RUSTUP, PROBE), "1"),
            ("the toolchain lacks it, real rustup", where["wt-alpha"], _rustup_home(None), None),
            ("rustup names a server that is not there", where["wt-alpha"], _rustup_home(RUSTUP),
             "0"),
            ("a toolchain file that lists it", _toolchain_file(["rust-analyzer"]), _home(None),
             "0")):
        env = {"PATH": os.path.join(home, ".cargo", "bin"), "HOME": home}
        if which is not None:
            env["LSP_RUSTUP_WHICH"] = which
        said = None
        try:
            lsp.rust_argv(checkout, env, which_s=5)
        except lsp.LspError as e:
            said = str(e)
        if said is None or "rustup component add rust-analyzer" not in said:
            fail(f"{label}: not refused with the rustup fix: {said!r}")
        elif any(b in said.lower() for b in BREW):
            fail(f"{label}: the refusal names Homebrew: {said!r}")
    # The wrapper's own stderr too, and its source, where any other refusal text would live.
    p, seen, _ = _session(where["wt-alpha"], ["rust"], root, _home(None))
    if seen is not None or any(b in p.stderr.lower() for b in BREW):
        fail(f"the wrapper's refusal names Homebrew or started a server: {p.stderr!r}")
    with open(os.path.join(TOOLS, "lsp.py"), encoding="utf-8") as fh:
        source = fh.read().lower()
    if any(b in source for b in BREW):
        fail("lsp.py names Homebrew: no refusal may send anyone there")


def _alive(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    return True


def _gone(pids, wait_s=5):
    """The pids of `pids` still alive once `wait_s` has passed; they are killed before returning."""
    deadline = time.monotonic() + wait_s
    while any(_alive(p) for p in pids) and time.monotonic() < deadline:
        time.sleep(0.05)
    left = [p for p in pids if _alive(p)]
    for pid in left:
        with contextlib.suppress(ProcessLookupError):
            os.kill(pid, signal.SIGKILL)
    return left


def test_nothing_the_server_started_outlives_it():
    root, home, where = scratch(), _home(FAMILY), checkouts()
    for label, sig, want in (("server exits", None, 7),
                             ("wrapper told to stop", signal.SIGTERM, 128 + signal.SIGTERM),
                             ("wrapper interrupted", signal.SIGINT, 128 + signal.SIGINT),
                             ("wrapper hung up on", signal.SIGHUP, 128 + signal.SIGHUP)):
        out = os.path.join(tempfile.mkdtemp(dir=BOX, prefix="probe-"), "seen")
        argv = [sys.executable, "-B", os.path.join(where["wt-alpha"], ".claude", "tools", "lsp.py"),
                "rust"]
        # Not pipes: whatever outlives the wrapper holds them open, and a read would never end.
        p = subprocess.Popen(argv, cwd=BOX, env=_session_env(root, home, out),
                             stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
                             stderr=subprocess.DEVNULL)
        pids = {}
        try:
            deadline = time.monotonic() + 60
            while not os.path.exists(out) and p.poll() is None and time.monotonic() < deadline:
                time.sleep(0.05)
            if not os.path.exists(out):
                fail(f"{label}: the server never started: {p.poll()}")
                continue
            with open(out, encoding="utf-8") as fh:
                pids = {k: int(v) for k, v in (line.split("=") for line in fh.read().split())}
            if sig is None:
                p.stdin.close()
            else:
                os.kill(p.pid, sig)
            code = p.wait(timeout=60)
            if code != want:
                fail(f"{label}: the wrapper exited {code}, want {want}")
            # No longer than a dead process takes to be reaped: a session reads the wrapper's
            # exit as "stopped".
            left = _gone(list(pids.values()), 2)
            if left:
                fail(f"{label}: still running after the wrapper exited: "
                     f"{sorted(k for k, pid in pids.items() if pid in left)}")
        finally:
            p.kill()
            p.wait()
            # Closed so a server left reading it ends too.
            p.stdin.close()
            _gone(list(pids.values()), 0)


def test_a_process_that_ignores_sigterm_is_killed_and_one_that_survives_is_reported():
    server = _executable(os.path.join(tempfile.mkdtemp(dir=BOX, prefix="stubborn-"), "server"),
                         STUBBORN)
    for label, kill_s, want in (("killed", 30, 0), ("never killed", 0, 1)):
        out = os.path.join(tempfile.mkdtemp(dir=BOX, prefix="probe-"), "seen")
        said = io.StringIO()
        with contextlib.redirect_stderr(said):
            code = lsp.supervise([server], {"LSP_PROBE_OUT": out}, BOX, term_s=0.5, kill_s=kill_s)
        with open(out, encoding="utf-8") as fh:
            pid = int(fh.read())
        left = _gone([pid], 2)
        if code != want or bool(left) != bool(want):
            fail(f"{label}: supervise returned {code}, want {want}; alive after it: {left}")
        if want and (str(pid) not in said.getvalue().split() or "kill -9" not in said.getvalue()):
            fail(f"{label}: the survivor {pid} was not reported with a fix: {said.getvalue()!r}")
        if not want and said.getvalue():
            fail(f"{label}: a clean stop wrote {said.getvalue()!r}")


def _recorded_pid(path):
    """The pid a stand-in wrote to `path`, or None when it never ran."""
    if not os.path.exists(path):
        return None
    with open(path, encoding="utf-8") as fh:
        text = fh.read().strip()
    return int(text) if text.isdigit() else None


def _stop_under_defaults(server):
    """Run `server` through the wrapper's own command line, so the stop timings are the ones main
    passes. Returns (the wrapper's exit code or None if it never exited, what it wrote to stderr,
    whether the process the server left behind outlived it, the probe's path)."""
    root, home, where = scratch(), _home(server), checkouts()
    out = os.path.join(tempfile.mkdtemp(dir=BOX, prefix="probe-"), "seen")
    argv = [sys.executable, "-B", os.path.join(where["wt-alpha"], ".claude", "tools", "lsp.py"),
            "rust"]
    code, survived = None, True
    # Not pipes: a survivor holds them open, and a read would never end.
    with open(out + ".stderr", "w", encoding="utf-8") as err:
        p = subprocess.Popen(argv, cwd=BOX, env=_session_env(root, home, out),
                             stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=err)
        try:
            with contextlib.suppress(subprocess.TimeoutExpired):
                code = p.wait(timeout=60)
        finally:
            p.kill()
            p.wait()
            pid = _recorded_pid(out)
            if pid is not None:
                survived = bool(_gone([pid], 2))
    with open(out + ".stderr", encoding="utf-8") as fh:
        return code, fh.read(), survived, out


def test_the_default_timings_kill_a_process_that_ignores_sigterm():
    code, said, survived, _ = _stop_under_defaults(STUBBORN)
    if code != 0 or survived or said:
        fail(f"a process ignoring SIGTERM under the default timings: the wrapper exited {code}, "
             f"survivor {survived}, stderr {said!r}")


def test_the_default_timings_let_a_process_finish_stopping_before_it_is_killed():
    code, said, survived, out = _stop_under_defaults(GRACEFUL)
    if code != 0 or survived or said or not os.path.exists(out + ".clean"):
        fail(f"a process that needs a second to stop under the default timings: the wrapper "
             f"exited {code}, survivor {survived}, stopped cleanly "
             f"{os.path.exists(out + '.clean')}, stderr {said!r}")


def test_a_server_killed_by_a_signal_exits_128_plus_the_signal():
    root, where = scratch(), checkouts()
    p, _, _ = _session(where["wt-alpha"], ["rust"], root, _home(KILLED))
    if p.returncode != 128 + signal.SIGKILL:
        fail(f"a server killed by SIGKILL: the wrapper exited {p.returncode}, want "
             f"{128 + signal.SIGKILL}: {p.stderr!r}")


def test_only_the_server_writes_to_the_wrappers_stdout():
    root, where = scratch(), checkouts()
    out = os.path.join(tempfile.mkdtemp(dir=BOX, prefix="probe-"), "seen")
    argv = [sys.executable, "-B", os.path.join(where["wt-alpha"], ".claude", "tools", "lsp.py"),
            "rust"]
    p = subprocess.run(argv, cwd=BOX, env=_session_env(root, _rustup_home(RUSTUP, FRAMES), out),
                       stdin=subprocess.DEVNULL, capture_output=True, timeout=60)
    if p.returncode or p.stdout != FRAME:
        fail(f"rustup answered `which` on stdout: the wrapper's stdout is {p.stdout!r}, want "
             f"{FRAME!r}: exit {p.returncode}, {p.stderr!r}")


def test_a_checkout_reached_through_a_symlink_builds_where_it_does_directly():
    root, home, where = scratch(), _home(), checkouts()
    links = os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="links-"))
    # A link's own name decides nothing: `wt-beta` pointing at main would otherwise build in lane
    # beta's dir, and a lane behind any other name would lose its own.
    for name, target in (("alias", "main"), ("alias-notes", "notes"), ("alias-lane", "wt-alpha"),
                         ("wt-beta", "main"), ("wt-gamma", "wt-alpha")):
        link = os.path.join(links, name)
        os.symlink(where[target], link)
        want = lsp.rust_target_dir(where[target], env_with(root))
        got = lsp.rust_target_dir(link, env_with(root))
        if got != want:
            fail(f"{name} -> {target}: rust-analyzer target {got!r}, want {want!r}")
        p, seen, _ = _session(link, ["rust"], root, home)
        if p.returncode or seen is None or seen.get("CARGO_TARGET_DIR") != want:
            fail(f"{name} -> {target}: the server saw CARGO_TARGET_DIR="
                 f"{seen and seen.get('CARGO_TARGET_DIR')!r}, want {want!r}: exit "
                 f"{p.returncode}, {p.stderr!r}")


def test_a_rustup_that_never_answers_is_refused_and_stopped():
    where, home = checkouts(), _rustup_home(RUSTUP_HANGS)
    asked = os.path.join(tempfile.mkdtemp(dir=BOX, prefix="asked-"), "pid")
    env = {"PATH": os.path.join(home, ".cargo", "bin"), "HOME": home, "LSP_ASKED": asked}
    try:
        try:
            got = lsp.rust_argv(where["wt-alpha"], env, which_s=0.5)
        except lsp.LspError as e:
            if "rustup which rust-analyzer" not in str(e) or "\n" in str(e):
                fail(f"a rustup that never answers was refused without one line naming the "
                     f"command to run: {e}")
        else:
            fail(f"a rustup that never answers was accepted: {got!r}")
    finally:
        pid = _recorded_pid(asked)
        if pid is None or _gone([pid], 2):
            fail(f"the rustup that never answered was never asked, or outlived the refusal: {pid}")


def test_the_wrapper_refuses_a_rustup_that_never_answers_within_its_default_wait():
    root, where = scratch(), checkouts()
    asked = os.path.join(tempfile.mkdtemp(dir=BOX, prefix="asked-"), "pid")
    try:
        p, seen, changed = _session(where["wt-alpha"], ["rust"], root,
                                    _rustup_home(RUSTUP_HANGS), {"LSP_ASKED": asked})
        if p.returncode != 1 or p.stdout or seen is not None or changed:
            fail(f"a rustup that never answers: exit {p.returncode}, stdout {p.stdout!r}, started "
                 f"{seen and seen.get('exe')!r}, wrote {sorted(changed)}")
        if (not p.stderr.startswith("lsp.py rust: ") or p.stderr.count("\n") != 1
                or "rustup which rust-analyzer" not in p.stderr):
            fail(f"a rustup that never answers was refused without one line naming the command "
                 f"to run: {p.stderr!r}")
    finally:
        pid = _recorded_pid(asked)
        if pid is None or _gone([pid], 2):
            fail(f"the rustup that never answered was never asked, or outlived the wrapper: {pid}")


def test_reap_removes_every_dir_the_server_builds_in():
    root, where = scratch(), checkouts()
    env = env_with(root)

    def built(checkout):
        path = lsp.rust_target_dir(checkout, env)
        _executable(os.path.join(path, "debug", "x.rmeta"), "x", 0o644)
        return path

    stale = [built(c) for c in ("/x/lanes/wt-gone", where["main"], where["notes"],
                                "/x/lanes/wt-alpha-tauri")]
    live = built(where["wt-alpha"])
    never_built = built("/x/lanes/wt-docsgone")
    saved = dict(os.environ)
    os.environ.update({reap.SCRATCH_VAR: root, reap.IDLE_VAR: "0"})
    os.environ.pop(reap.SESSION_ROOT_VAR, None)
    try:
        lane = reap.reap_lane("docsgone", root=root, repo=where["main"])
        report = reap.sweep(root=root, repo=where["main"])
    finally:
        os.environ.clear()
        os.environ.update(saved)
    if os.path.exists(os.path.dirname(never_built)):
        fail(f"a lane that never built keeps its rust-analyzer dir when its worktree goes: {lane}")
    for path in stale:
        if os.path.exists(path):
            fail(f"the sweep kept {path}: kept {report['kept']}, unknown {report['unknown']}")
    if not os.path.isdir(live):
        fail(f"the sweep deleted a registered lane's rust-analyzer dir: {report['deleted']}")


def test_a_project_without_the_wrapper_fails_without_writing():
    # The plugin's own command line in a project that carries no lsp.py: the bare root, or any
    # directory that is not a checkout.
    project = os.path.realpath(tempfile.mkdtemp(dir=BOX, prefix="bare-root-"))
    before = _tree(project)
    p = subprocess.run(["python3", "-B", os.path.join(project, ".claude", "tools", "lsp.py"),
                        "rust"], cwd=project, capture_output=True, text=True, timeout=60)
    if p.returncode == 0 or _tree(project) != before:
        fail(f"no lsp.py: exit {p.returncode}, wrote {sorted(_tree(project) ^ before)}")


def _frame(obj):
    body = json.dumps(obj).encode()
    return b"Content-Length: %d\r\n\r\n%s" % (len(body), body)


def _read_message(p, language):
    length = None
    while True:
        line = p.stdout.readline()
        if not line:
            raise AssertionError(f"{language}: server closed stdout: {p.stderr.read()!r}")
        line = line.strip()
        if not line:
            break
        if line.lower().startswith(b"content-length:"):
            length = int(line.split(b":")[1])
    return json.loads(p.stdout.read(length))


def _initialize(language, root):
    """The real server's `initialize` result, through lsp.py, rooted at this checkout."""
    uri = "file://" + CHECKOUT
    req = {"jsonrpc": "2.0", "id": 1, "method": "initialize",
           "params": {"processId": os.getpid(), "rootUri": uri, "capabilities": {},
                      "workspaceFolders": [{"uri": uri, "name": "checkout"}]}}
    p = subprocess.Popen([sys.executable, "-B", os.path.join(TOOLS, "lsp.py"), language],
                         cwd=CHECKOUT, env=env_with(root), stdin=subprocess.PIPE,
                         stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    try:
        p.stdin.write(_frame(req))
        p.stdin.flush()
        # Servers may log before they answer; only the reply carrying our id counts.
        while True:
            msg = _read_message(p, language)
            if msg.get("id") == 1:
                if "error" in msg:
                    raise AssertionError(f"{language}: initialize failed: {msg['error']}")
                return msg.get("result") or {}
    finally:
        # The wrapper's own stop: whatever the server started must not outlive this case.
        p.terminate()
        p.wait(timeout=30)


def test_real_servers_answer_initialize_with_navigation():
    root = scratch()
    for language in ("rust", "typescript"):
        try:
            caps = _initialize(language, root).get("capabilities", {})
        except AssertionError as e:
            fail(str(e))
            continue
        for cap in ("definitionProvider", "referencesProvider"):
            if not caps.get(cap):
                fail(f"{language}: initialize reply lacks {cap}: {sorted(caps)}")


def main():
    ran = 0
    for name, fn in sorted(globals().items()):
        if name.startswith("test_") and callable(fn):
            ran += 1
            try:
                fn()
            except Exception as e:  # noqa: BLE001 - a case that cannot finish is a failure
                fail(f"{name} raised {type(e).__name__}: {e}")
    for f in failures:
        print("FAIL", f)
    print(f"lsp: {ran} test(s), {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
