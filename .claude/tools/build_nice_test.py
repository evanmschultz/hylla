"""build_nice.py puts an agent's build commands at nice 10 and leaves everything else as written.

Lives here, not beside the hook, so `cargo xtask tool-suites` finds it by its name. Three tiers:
the rewrite table (what changes, what does not, at which delta); the rewritten text RUN by real
zsh and bash, with a fake `pnpm` on PATH that prints its own priority, from a parent at nice 0, 5
and 10; and the same through the real Bash hook chain (`fail_closed.py` with every guard), whose
`updatedInput` is then run.
"""

import json
import os
import shlex
import shutil
import subprocess
import sys
import tempfile

TOOLS = os.path.dirname(os.path.abspath(__file__))
HOOKS = os.path.join(os.path.dirname(TOOLS), "hooks")
REPO = os.path.dirname(os.path.dirname(TOOLS))
sys.path.insert(0, HOOKS)
import build_nice  # noqa: E402

failures = []
count = 0


def check(ok, label, detail=""):
    global count
    count += 1
    print(("ok    " if ok else "FAIL  ") + label)
    if not ok:
        failures.append(f"{label}: {detail}")


N = "nice -n 10 "
REWRITTEN = [
    ("cargo build", N + "cargo build"),
    ("cargo-nextest run", N + "cargo-nextest run"),
    ("pnpm test", N + "pnpm test"),
    ("npx vitest run", N + "npx vitest run"),
    ("node_modules/.bin/vitest run x", N + "node_modules/.bin/vitest run x"),
    ("CARGO_TARGET_DIR=/v/x cargo nextest run -p a",
     "CARGO_TARGET_DIR=/v/x " + N + "cargo nextest run -p a"),
    ("cd /l && CARGO_BUILD_JOBS=4 cargo clippy --all-targets",
     "cd /l && CARGO_BUILD_JOBS=4 " + N + "cargo clippy --all-targets"),
    ("env -C app pnpm build", "env -C app " + N + "pnpm build"),
    ("timeout 600 cargo test", "timeout 600 " + N + "cargo test"),
    ("cargo test 2>&1 | tail -5", N + "cargo test 2>&1 | tail -5"),
    ("git status; pnpm i && git diff", "git status; " + N + "pnpm i && git diff"),
    ("python3 -B .claude/tools/lanes.py env x", N + "python3 -B .claude/tools/lanes.py env x"),
    ("python3.14 -B /r/.claude/tools/land.py x -m 'm'",
     N + "python3.14 -B /r/.claude/tools/land.py x -m 'm'"),
    ("bash /tmp/gate.sh > log 2>&1", N + "bash /tmp/gate.sh > log 2>&1"),
    # The gate's tool suites, run one by one: some build xtask, all are test work.
    ("python3 -B .claude/tools/lanes_test.py", N + "python3 -B .claude/tools/lanes_test.py"),
    ("python3 -B /r/.claude/hooks/fail_closed_test.py",
     N + "python3 -B /r/.claude/hooks/fail_closed_test.py"),
    ("python3 -B .claude/tools/lanegraph.py wait /l", N + "python3 -B .claude/tools/lanegraph.py wait /l"),
    ("(cargo build)", "(" + N + "cargo build)"),
    ("if cargo check; then pnpm test; fi",
     "if " + N + "cargo check; then " + N + "pnpm test; fi"),
    ("for d in a b; do cargo build -p $d; done",
     "for d in a b; do " + N + "cargo build -p $d; done"),
    ("echo 'a; cargo' && cargo b", "echo 'a; cargo' && " + N + "cargo b"),
    # A quoted assignment value holding a blank: once its quotes are gone it no longer reads as an
    # assignment, and the value would be taken for the command word.
    ('RUSTFLAGS="-D warnings" CARGO_BUILD_JOBS=4 cargo clippy --workspace',
     'RUSTFLAGS="-D warnings" CARGO_BUILD_JOBS=4 ' + N + "cargo clippy --workspace"),
    ("NODE_OPTIONS='--max-old-space-size=8192 --trace-warnings' pnpm test",
     "NODE_OPTIONS='--max-old-space-size=8192 --trace-warnings' " + N + "pnpm test"),
    ('A="x y"z cargo build', 'A="x y"z ' + N + "cargo build"),
    ('env RUSTDOCFLAGS="-D warnings" cargo doc', 'env RUSTDOCFLAGS="-D warnings" ' + N
     + "cargo doc"),
]
# The heavy lines the guards allow, spelled as agents spell them, each with a quoted value that
# holds a blank: through the real chain each must come back rewritten, not merely allowed.
# `{target}` is a lane dir under this host's declared scratch root, which the cargo guard requires;
# the root is read at run time because its path is per machine (DL-569).
CHAIN_REWRITTEN = [
    'RUSTFLAGS="-D warnings" CARGO_TARGET_DIR={target} '
    "CARGO_BUILD_JOBS=4 cargo clippy --workspace",
    'RUSTDOCFLAGS="-D warnings" CARGO_TARGET_DIR={target} '
    "CARGO_BUILD_JOBS=4 cargo doc --no-deps",
    "NODE_OPTIONS='--max-old-space-size=8192 --trace-warnings' pnpm test",
]
UNTOUCHED = [
    "git status --short", "rg -n cargo .", "ls -la", "gh run list", "echo cargo build",
    "python3 -B .claude/tools/reap.py root", "python3 -c 'import lanes'",
    "python3 -m pytest", "bash -c 'cargo build'", "nice -n 5 cargo build",
    "nice cargo build", "command -v cargo", "git commit -m 'cargo build'",
    "cat > f <<'EOF'\ncargo build\nEOF", "python3 - <<'EOF'\nimport os\nEOF\ncargo build",
    "case $x in cargo) ;; esac", "", 'GIT_PAGER="less -R" git log', '"A=b c" cargo build',
    # Documented as left alone: a substitution, and a launcher running the command from its args.
    "echo $(cargo metadata)", "ls | xargs cargo build", "find . -exec cargo fmt {} +",
    "python3 -B .claude/tools/reap.py sweep",
]


def table():
    for before, after in REWRITTEN:
        got = build_nice.rewrite(before, 10)
        check(got == after, f"rewritten: {before!r}", f"got {got!r}, want {after!r}")
    for before in UNTOUCHED:
        got = build_nice.rewrite(before, 10)
        check(got is None, f"left as written: {before!r}", f"got {got!r}")
    check(build_nice.rewrite("cargo build", 4) == "nice -n 4 cargo build",
          "the delta is the gap to nice 10, not a fixed 10")
    for delta in (0, -5):
        check(build_nice.rewrite("cargo build", delta) is None,
              f"a session at or past nice 10 (delta {delta}) is left alone")


def fake_bin(tmp):
    """A PATH dir whose `pnpm` prints the nice it runs at."""
    bindir = os.path.join(tmp, "bin")
    os.makedirs(bindir)
    pnpm = os.path.join(bindir, "pnpm")
    with open(pnpm, "w") as fh:
        fh.write("#!/bin/sh\nps -o nice= -p $$\n")
    os.chmod(pnpm, 0o755)
    return bindir


# Runs in a child that first sets ITS OWN priority (the parent's), asks the hook what to run, and
# runs it with the given shell. The hook sees the child's priority as the session's, as in a
# session the hook and the Bash call share the session's.
PARENT = r"""
import json, os, subprocess, sys
target, shell, hook, command = int(sys.argv[1]), sys.argv[2], json.loads(sys.argv[3]), sys.argv[4]
os.nice(target - os.getpriority(os.PRIO_PROCESS, 0))
assert os.getpriority(os.PRIO_PROCESS, 0) == target
payload = json.dumps({"tool_name": "Bash", "tool_input": {"command": command,
                      "description": "d", "timeout": 5000}})
out = subprocess.run(hook, input=payload, capture_output=True, text=True, check=True).stdout
updated = json.loads(out)["hookSpecificOutput"]["updatedInput"] if out.strip() else None
run = updated["command"] if updated else command
r = subprocess.run([shell, "-c", run], capture_output=True, text=True, check=True)
print(json.dumps({"run": run, "nice": int(r.stdout.split()[-1]), "updated": updated}))
"""


def run_from(parent_nice, shell, hook, bindir):
    env = dict(os.environ, PATH=bindir + os.pathsep + os.environ["PATH"])
    p = subprocess.run([sys.executable, "-c", PARENT, str(parent_nice), shell, json.dumps(hook),
                        "pnpm --version"], capture_output=True, text=True, env=env, timeout=120)
    if p.returncode:
        raise AssertionError(p.stderr[-600:])
    return json.loads(p.stdout)


def executed(tmp):
    """The rewritten text, run by a real shell, puts the build at nice 10 from any parent below it,
    and a parent at 10 is left at 10."""
    own = os.getpriority(os.PRIO_PROCESS, 0)
    bindir = fake_bin(tmp)
    hooks = {
        "build_nice.py alone": [sys.executable, "-B", os.path.join(HOOKS, "build_nice.py")],
        "the Bash hook chain": [sys.executable, "-B", os.path.join(HOOKS, "fail_closed.py")]
        + bash_guards(),
    }
    # Positive control: without the hook the fake reports the parent's own priority, so the 10
    # below is the rewrite's doing and not the fake's.
    env = dict(os.environ, PATH=bindir + os.pathsep + os.environ["PATH"])
    plain = subprocess.run(["/bin/sh", "-c", "pnpm"], capture_output=True, text=True, env=env)
    check(plain.stdout.split() == [str(own)],
          f"control: the fake pnpm prints its own nice, {own} here", repr(plain.stdout))
    for parent in (0, 5, 10):
        if parent < own:
            print(f"SKIP  parent at nice {parent}: this suite runs at {own}, and no process may "
                  "lower its own priority")
            continue
        for shell in ("/bin/zsh", "/bin/bash"):
            for label, hook in hooks.items():
                try:
                    got = run_from(parent, shell, hook, bindir)
                except AssertionError as e:
                    check(False, f"{label}, {shell}, parent at nice {parent}", str(e))
                    continue
                check(got["nice"] == 10,
                      f"{label}, {shell}, parent at nice {parent}: the build runs at nice 10",
                      f"ran {got['run']!r} at {got['nice']}")
                if parent < 10:
                    upd = got["updated"] or {}
                    check(upd.get("description") == "d" and upd.get("timeout") == 5000,
                          f"{label}, parent at {parent}: the rewrite keeps every other field",
                          repr(upd))
                else:
                    check(got["updated"] is None,
                          f"{label}, parent at 10: nothing is rewritten", repr(got["updated"]))


def bash_guards():
    """The guards the settings line runs for Bash, read from settings.json itself."""
    with open(os.path.join(REPO, ".claude", "settings.json"), encoding="utf-8") as fh:
        groups = json.load(fh)["hooks"]["PreToolUse"]
    line = next(g for g in groups if g["matcher"] == "Bash")["hooks"][0]["command"]
    words = shlex.split(line.split("||")[0])
    return words[words.index(next(w for w in words if w.endswith("fail_closed.py"))) + 1:]


def wired():
    guards = bash_guards()
    check(guards and guards[-1] == "build_nice.py",
          "settings.json runs build_nice.py in the Bash chain, after every guard", repr(guards))


def chain_still_denies(tmp):
    """A heavy command a guard refuses is still refused: the rewrite never outranks a deny."""
    hook = [sys.executable, "-B", os.path.join(HOOKS, "fail_closed.py")] + bash_guards()
    env = dict(os.environ, CLAUDE_PROJECT_DIR=REPO)
    env.pop("CARGO_TARGET_DIR", None)
    payload = json.dumps({"hook_event_name": "PreToolUse", "tool_name": "Bash",
                          "tool_input": {"command": "cargo build"}, "cwd": REPO})
    p = subprocess.run(hook, input=payload, capture_output=True, text=True, env=env, timeout=60)
    denied = p.returncode == 2 or '"deny"' in p.stdout
    check(denied and "updatedInput" not in p.stdout,
          "the chain still denies `cargo build` with no target dir, and rewrites nothing",
          f"exit={p.returncode} out={p.stdout[-200:]!r} err={p.stderr[-200:]!r}")


def chain_rewrites_quoted_values():
    """A heavy line the guards allow comes back from the real chain under nice, quoted values and
    all; an allow with no rewrite would run the build at the session's priority."""
    hook = [sys.executable, "-B", os.path.join(HOOKS, "fail_closed.py")] + bash_guards()
    env = dict(os.environ, CLAUDE_PROJECT_DIR=REPO)
    if os.getpriority(os.PRIO_PROCESS, 0) >= 10:
        print("SKIP  chain rewrites: this suite runs at nice 10 or above, where nothing is "
              "rewritten")
        return
    import reap
    try:
        target = os.path.join(reap.scratch_root(), "hylla-gate-lane-x")
    except reap.ReapError as e:
        print(f"SKIP  chain rewrites: no declared scratch root, so the cargo guard denies every "
              f"cargo line: {e}")
        return
    for command in (c.replace("{target}", target) for c in CHAIN_REWRITTEN):
        payload = json.dumps({"hook_event_name": "PreToolUse", "tool_name": "Bash",
                              "tool_input": {"command": command}, "cwd": REPO})
        p = subprocess.run(hook, input=payload, capture_output=True, text=True, env=env,
                           timeout=60)
        try:
            got = json.loads(p.stdout)["hookSpecificOutput"]["updatedInput"]["command"]
        except (ValueError, KeyError, TypeError):
            got = None
        own = os.getpriority(os.PRIO_PROCESS, 0)
        want = build_nice.rewrite(command, 10 - own)
        check(p.returncode == 0 and want is not None and got == want,
              f"the chain rewrites {command[:48]!r}...",
              f"exit={p.returncode} got={got!r} want={want!r} err={p.stderr[-200:]!r}")


def main():
    tmp = tempfile.mkdtemp(prefix="build_nice_test_")
    try:
        wired()
        table()
        executed(tmp)
        chain_still_denies(tmp)
        chain_rewrites_quoted_values()
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    for f in failures:
        print(f)
    print(f"build_nice: {count - len(failures)}/{count} passed")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
