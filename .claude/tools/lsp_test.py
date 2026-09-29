"""lsp.py and the `hylla-lsp` plugin against real checkouts, a real scratch root and real servers.

The two end-to-end cases start the real rust-analyzer and the pinned TypeScript server through
lsp.py and read their `initialize` reply: a wrapper that resolves the wrong binary, or none, fails
there. Nothing here touches the real scratch root: every root is under BOX, and
CASCADE_REAP_CONFINE_ROOT makes any path outside it raise.
"""

import atexit
import json
import os
import shutil
import subprocess
import sys
import tempfile

TOOLS = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, TOOLS)
import lanes  # noqa: E402
import lsp  # noqa: E402
import reap  # noqa: E402

CHECKOUT = os.path.dirname(os.path.dirname(TOOLS))
BOX = tempfile.mkdtemp(dir="/private/tmp", prefix="lsp-test-box-")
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
    if got != os.path.join(root, "hylla-ra-main"):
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
    env = {**env_with(root), "CARGO_BUILD_TARGET_DIR": "/elsewhere", "PATH": "/opt/homebrew/bin"}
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
        if "${CLAUDE_PROJECT_DIR}/.claude/tools/lsp.py" not in argv:
            fail(f"server {name} does not run this checkout's lsp.py: {argv!r}")
            continue
        lang = argv[-1]
        if lang not in lsp.LANGUAGES:
            fail(f"server {name} asks lsp.py for {lang!r}, which it does not start")
        for ext in s["extensionToLanguage"]:
            seen[ext] = lang
    for ext, lang in {".rs": "rust", ".ts": "typescript", ".tsx": "typescript",
                      ".js": "typescript", ".mts": "typescript"}.items():
        if seen.get(ext) != lang:
            fail(f"{ext} is served by {seen.get(ext)!r}, want {lang!r}")


def test_project_settings_turn_off_the_generic_servers():
    with open(os.path.join(CHECKOUT, ".claude", "settings.json"), encoding="utf-8") as fh:
        plugins = json.load(fh)["enabledPlugins"]
    for pid in ("typescript-lsp@claude-plugins-official", "rust-analyzer-lsp@claude-plugins-official"):
        if plugins.get(pid) is not False:
            fail(f"{pid} is not disabled for this repo: two servers would claim one extension")
    if plugins.get("hylla-lsp@skills-dir") is not True:
        fail("hylla-lsp@skills-dir is not enabled for this repo")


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
        p.kill()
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
    for name, fn in sorted(globals().items()):
        if name.startswith("test_") and callable(fn):
            fn()
    for f in failures:
        print("FAIL", f)
    print(f"lsp: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
