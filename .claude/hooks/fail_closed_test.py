"""Every PreToolUse guard must DENY when it crashes, whichever interpreter runs it.

Claude Code blocks a PreToolUse call only on exit 2 or a deny decision, so a
guard that exits 1 on a crash lets the command run. These cases lock three
things: settings.json routes every Python guard through `fail_closed.py` with a
`|| exit 2` backstop; the wrapper turns every non-verdict outcome into exit 2;
and each REAL guard, crashed at import and at run time, now denies.
"""

import json
import os
import random
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
SETTINGS = REPO / ".claude" / "settings.json"
RUNNER = HERE / "fail_closed.py"

GUARDS = [
    "board_write_guard.py",
    "secret_guard.py",
    "lane_mint_guard.py",
    "subagent_gate.py",
    "commit_fmt_guard.py",
    "rg_replace_guard.py",
    "cargo_target_guard.py",
]
# A PreToolUse hook that records rather than refuses. Failing it closed would
# block every tool call on a logging fault, so it is named here, not wrapped.
RECORDERS = {'"$CLAUDE_PROJECT_DIR/.claude/hooks/agent_record.sh"'}


def wrapped(guard):
    return 'python3 -B "$CLAUDE_PROJECT_DIR/.claude/hooks/fail_closed.py" %s || exit 2' % guard


def bash_payload(command):
    return json.dumps({"hook_event_name": "PreToolUse", "tool_name": "Bash",
                       "tool_input": {"command": command}, "cwd": str(REPO)})


def board_payload(tool, tool_input):
    return json.dumps({"hook_event_name": "PreToolUse", "tool_name": "mcp__hylla_board__" + tool,
                       "tool_input": tool_input, "cwd": str(REPO)})


BENIGN = bash_payload("ls")
# Valid JSON that is not an object: every guard that calls `.get` on it raises.
CRASHING = "[1]"

# Calls agents really make, which every guard allows. Each must come back exit 0
# with no deny decision under EVERY interpreter `python3` can resolve to: a guard
# that cannot start under the interpreter on PATH refuses the call for no reason
# the command gave.
BASH_GUARDS = GUARDS
HONEST = [
    ("bash ls", bash_payload("ls"), BASH_GUARDS),
    ("bash git status", bash_payload("git status --short"), BASH_GUARDS),
    ("bash git log", bash_payload("git log --oneline -1"), BASH_GUARDS),
    ("bash rg a ruling", bash_payload("rg '^## DL-455' -A 20 docs/MVP_DECISIONS_LOG.md"),
     BASH_GUARDS),
    ("bash run a hook test", bash_payload("python3 -B .claude/hooks/fail_closed_test.py"),
     BASH_GUARDS),
    ("board card get", board_payload("hylla_card_get", {"card_id": "c1"}),
     ["board_write_guard.py"]),
    ("board get", board_payload("hylla_board_get", {}), ["board_write_guard.py"]),
]


def agent(payload):
    event = json.loads(payload)
    event["agent_id"] = "a1"
    return json.dumps(event)


# Calls each guard refuses on its own judgement. Under every interpreter the
# refusal must be the guard's verdict, never the runner's crash deny: a runner
# that picks a different interpreter must not lose a real verdict either way.
REFUSED = [
    ("cargo build with no target dir", bash_payload("cargo build"), "cargo_target_guard.py"),
    ("git worktree add", bash_payload("git worktree add ../lanes/wt-x -b work/x HEAD"),
     "lane_mint_guard.py"),
    ("agent board.py comment",
     agent(bash_payload("python3 -B .claude/tools/board.py comment c1 hi")),
     "board_write_guard.py"),
    ("agent board card create", agent(board_payload("hylla_card_create", {"title": "x"})),
     "board_write_guard.py"),
    ("openrouter key in argv",
     bash_payload("curl -d sk-or-v1-" + "".join(random.choice("0123456789abcdef")
                                                  for _ in range(64))),
     "secret_guard.py"),
]

# The oldest Python every guard imports under: tomllib and possessive quantifiers.
GUARD_PYTHON = (3, 11)

failures = []
count = 0


def check(ok, label, detail=""):
    global count
    count += 1
    print("%s  %s" % ("ok  " if ok else "FAIL", label))
    if not ok:
        failures.append("%s: %s" % (label, detail))


def skip(label, why):
    print("SKIP  %s: %s" % (label, why))


def run_runner(guard_path, payload, python=sys.executable, env=None):
    r = subprocess.run([python, "-B", str(RUNNER), str(guard_path)], input=payload,
                       capture_output=True, text=True, timeout=120, env=env)
    return r.returncode, r.stdout, r.stderr


def settings_commands():
    hooks = json.loads(SETTINGS.read_text(encoding="utf-8"))["hooks"]["PreToolUse"]
    return [h["command"] for group in hooks for h in group["hooks"]]


def settings_line(guard):
    """The first settings line that runs this guard, exactly as a hook runner gets it."""
    return next(c for c in settings_commands() if " %s" % guard in c or "/%s" % guard in c)


def settings_wiring():
    commands = settings_commands()
    seen = set()
    for command in commands:
        if command in RECORDERS:
            continue
        guard = next((g for g in GUARDS if command == wrapped(g)), None)
        check(guard is not None, "PreToolUse hook is fail-closed: %s" % command,
              "every PreToolUse guard must be exactly %r" % wrapped("<guard>.py"))
        if guard:
            seen.add(guard)
    check(seen == set(GUARDS), "every guard in GUARDS is wired",
          "wired %s, expected %s" % (sorted(seen), sorted(GUARDS)))
    for guard in GUARDS:
        check((HERE / guard).is_file(), "guard file exists: %s" % guard)


SYNTHETIC = {
    # name: (source, expected exit, text stdout must hold, text stderr must hold)
    "allow passes through": ("import sys; sys.stdin.read()", 0, "", ""),
    "a deny decision on stdout passes through": (
        "import sys; sys.stdin.read(); print('{\"permissionDecision\": \"deny\"}')",
        0, '"deny"', ""),
    "exit 2 passes through with its reason": (
        "import sys; sys.stderr.write('own reason'); sys.exit(2)", 2, "", "own reason"),
    "an import error denies": ("import _hylla_no_such_module", 2, "",
                               "ModuleNotFoundError"),
    "a syntax error denies": ("def (:", 2, "", "SyntaxError"),
    "a runtime error denies": ("raise RuntimeError('boom')", 2, "", "RuntimeError: boom"),
    "exit 1 denies": ("import sys; sys.exit(1)", 2, "", "exited 1"),
    "exit 3 denies": ("import sys; sys.exit(3)", 2, "", "exited 3"),
    "a signal denies": ("import os, signal; os.kill(os.getpid(), signal.SIGKILL)", 2, "",
                        "signal 9"),
}


def synthetic(tmp):
    for label, (source, want, out_has, err_has) in SYNTHETIC.items():
        guard = tmp / "synthetic_guard.py"
        guard.write_text(source + "\n", encoding="utf-8")
        code, out, err = run_runner(guard, BENIGN)
        ok = code == want and out_has in out and err_has in err
        if want == 2 and err_has != "own reason":
            ok = ok and "synthetic_guard.py" in err and "DENIED" in err
        check(ok, "runner: " + label, "exit=%s stdout=%r stderr=%r" % (code, out, err[-400:]))
    code, _, err = run_runner(tmp / "absent_guard.py", BENIGN)
    check(code == 2, "runner: a missing guard file denies", "exit=%s %r" % (code, err[-200:]))
    r = subprocess.run([sys.executable, "-B", str(RUNNER)], input=BENIGN,
                       capture_output=True, text=True, timeout=60)
    check(r.returncode == 2 and "usage" in r.stderr, "runner: no guard named denies",
          "exit=%s %r" % (r.returncode, r.stderr))


def _inject_import_error(source):
    lines = source.splitlines(True)
    at = next(i for i, line in enumerate(lines)
              if line.startswith("import ") or (line.startswith("from ")
                                                and "__future__" not in line))
    lines.insert(at, "import _hylla_forced_missing_module\n")
    return "".join(lines)


def _inject_runtime_error(source):
    lines = source.splitlines(True)
    at = next(i for i, line in enumerate(lines) if line.startswith("def main("))
    lines.insert(at + 1, "    raise RuntimeError('forced crash in main')\n")
    return "".join(lines)


def _half_written(source):
    """The guard as a writer killed mid-save leaves it, cut inside a statement.

    A cut that lands between two definitions parses and simply never calls main,
    which is not a crash and no runner can tell from an allow; this case is the
    cut that crashes.
    """
    at = source.index("def main(") + len("def main(")
    return source[:at]


def _syntax_error(source):
    return source + "\ndef (:\n"


def path_bin(tmp, name, python, newer):
    """A PATH dir where `python3` is python and, when given, python3.N is newer."""
    bindir = tmp / name
    shutil.rmtree(bindir, ignore_errors=True)
    bindir.mkdir()
    (bindir / "python3").symlink_to(python)
    if newer:
        (bindir / ("python3.%d" % version_of(newer)[1])).symlink_to(newer)
    return bindir


def real_guards_forced(tmp, python, newer):
    """A copy of each real guard, crashed four ways, run through the real runner.

    Every copy sits beside unmutated copies of the other guards, because a guard
    may import a sibling (the shared binding resolver), and a crash in the
    sibling would be read as the guard's own. The runner runs under each
    interpreter `python3` can be, with a capable interpreter on PATH beside it:
    choosing a capable interpreter must never turn a real crash into an allow.
    """
    bindir = path_bin(tmp, "forced-bin", python, newer)
    env = dict(os.environ, PATH="%s:/usr/bin:/bin" % bindir)
    tag = "%s (%s)" % (python, ".".join(map(str, version_of(python))))
    work = tmp / "forced"
    work.mkdir(exist_ok=True)
    for guard in GUARDS:
        for sibling in GUARDS:
            shutil.copyfile(HERE / sibling, work / sibling)
        source = (HERE / guard).read_text(encoding="utf-8")
        for kind, mutate, marker in (
            ("import error", _inject_import_error, "_hylla_forced_missing_module"),
            ("runtime error", _inject_runtime_error, "forced crash in main"),
            ("half-written file", _half_written, ""),
            ("syntax error", _syntax_error, "SyntaxError"),
        ):
            copy = work / guard
            copy.write_text(mutate(source), encoding="utf-8")
            code, out, err = run_runner(copy, BENIGN, python=python, env=env)
            check(code == 2 and marker in err and guard in err and '"allow"' not in out,
                  "%s: forced %s DENIES under %s" % (guard, kind, tag),
                  "exit=%s stderr=%r" % (code, err[-400:]))
            if python != sys.executable or kind not in ("import error", "runtime error"):
                continue
            # The same mutation, run bare as settings used to: the exit a hook
            # runner treats as a non-blocking error, so the call would run.
            bare = subprocess.run([sys.executable, "-B", str(copy)], input=BENIGN,
                                  capture_output=True, text=True, timeout=120)
            check(bare.returncode not in (0, 2),
                  "%s: forced %s, run bare, is NOT a block (control)" % (guard, kind),
                  "bare exit=%s" % bare.returncode)


def interpreters():
    """Each distinct Python 3 this host can put first on PATH."""
    found = []
    for candidate in (sys.executable, "/usr/bin/python3", shutil.which("python3"),
                      "/opt/homebrew/bin/python3", "/usr/local/bin/python3"):
        if candidate and os.path.isfile(candidate):
            real = os.path.realpath(candidate)
            if real not in [os.path.realpath(p) for p in found]:
                found.append(candidate)
    return found


_VERSIONS = {}


def version_of(python):
    if python not in _VERSIONS:
        out = subprocess.run([python, "-c", "import sys; print(*sys.version_info[:3])"],
                             capture_output=True, text=True, timeout=60).stdout.split()
        _VERSIONS[python] = tuple(int(x) for x in out)
    return _VERSIONS[python]


def capable(found):
    return next((p for p in found if version_of(p)[:2] >= GUARD_PYTHON), None)


def settings_commands_under(python, newer, tmp):
    """The literal settings lines, run by a shell whose PATH finds `python3` = python.

    A capable python3.N sits on PATH beside it, as Homebrew or python.org put one.
    """
    bindir = path_bin(tmp, "bin", python, newer)
    env = dict(os.environ, CLAUDE_PROJECT_DIR=str(REPO),
               PATH="%s:/usr/bin:/bin" % bindir)
    tag = "%s (%s)" % (python, ".".join(map(str, version_of(python))))
    for label, payload, guards in HONEST:
        for guard in guards:
            r = subprocess.run(["/bin/sh", "-c", settings_line(guard)], input=payload,
                               capture_output=True, text=True, env=env, timeout=120)
            check(r.returncode == 0 and '"deny"' not in r.stdout,
                  "%s under %s, honest %s: ALLOWED (exit %s)" % (
                      guard, tag, label, r.returncode),
                  "stdout=%r stderr=%r" % (r.stdout[-200:], r.stderr[-400:]))
    verdict_env = {k: v for k, v in env.items() if k != "CARGO_TARGET_DIR"}
    for label, payload, guard in REFUSED:
        r = subprocess.run(["/bin/sh", "-c", settings_line(guard)], input=payload,
                           capture_output=True, text=True, env=verdict_env, timeout=120)
        blocked = r.returncode == 2 or (r.returncode == 0 and '"deny"' in r.stdout)
        check(blocked and "hook failed" not in r.stderr,
              "%s under %s, %s: the guard's own DENY (exit %s)" % (
                  guard, tag, label, r.returncode),
              "stdout=%r stderr=%r" % (r.stdout[-200:], r.stderr[-400:]))
    for guard in GUARDS:
        r = subprocess.run(["/bin/sh", "-c", settings_line(guard)], input=CRASHING,
                           capture_output=True, text=True, env=env, timeout=120)
        blocked = r.returncode == 2 or (r.returncode == 0 and '"deny"' in r.stdout)
        check(blocked, "%s under %s, crashing payload: blocked (exit %s)" % (
                  guard, tag, r.returncode),
              "stdout=%r stderr=%r" % (r.stdout[-200:], r.stderr[-400:]))


def no_capable_interpreter(python, tmp):
    """`python3` too old and nothing newer on PATH: the guard cannot run, so it denies,
    and the reason names the version it needs rather than a traceback."""
    bindir = path_bin(tmp, "old-bin", python, None)
    env = dict(os.environ, CLAUDE_PROJECT_DIR=str(REPO),
               PATH="%s:/usr/bin:/bin" % bindir)
    want = "%d.%d" % GUARD_PYTHON
    for guard in GUARDS:
        r = subprocess.run(["/bin/sh", "-c", settings_line(guard)], input=BENIGN,
                           capture_output=True, text=True, env=env, timeout=120)
        check(r.returncode == 2 and want in r.stderr and guard in r.stderr,
              "%s under %s with no Python %s+ on PATH DENIES and names it" % (
                  guard, python, want),
              "exit=%s stderr=%r" % (r.returncode, r.stderr[-400:]))


def interpreter_missing(tmp):
    empty = tmp / "empty-bin"
    empty.mkdir(exist_ok=True)
    env = dict(os.environ, CLAUDE_PROJECT_DIR=str(REPO), PATH=str(empty))
    for guard in GUARDS:
        r = subprocess.run(["/bin/sh", "-c", settings_line(guard)], input=BENIGN,
                           capture_output=True, text=True, env=env, timeout=60)
        check(r.returncode == 2, "%s: no python3 on PATH DENIES" % guard,
              "exit=%s stderr=%r" % (r.returncode, r.stderr))


def main():
    tmp = Path(tempfile.mkdtemp(prefix="fail_closed_test_"))
    try:
        settings_wiring()
        synthetic(tmp)
        found = interpreters()
        newer = capable(found)
        if newer is None:
            skip("every interpreter case", "no Python %d.%d+ on this host" % GUARD_PYTHON)
        else:
            for python in found:
                real_guards_forced(tmp, python, newer)
                settings_commands_under(python, newer, tmp)
                if version_of(python)[:2] < GUARD_PYTHON:
                    no_capable_interpreter(python, tmp)
            if all(version_of(p)[:2] >= GUARD_PYTHON for p in found):
                skip("old python3 on PATH", "no interpreter older than %d.%d here"
                     % GUARD_PYTHON)
        interpreter_missing(tmp)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    for line in failures:
        print(line)
    print("fail_closed: %d/%d passed" % (count - len(failures), count))
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
