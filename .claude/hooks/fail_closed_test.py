"""Every PreToolUse guard must DENY when it crashes, whichever interpreter runs it.

Claude Code blocks a PreToolUse call only on exit 2 or a deny decision, so a
guard that exits 1 on a crash lets the command run. These cases lock three
things: settings.json routes every Python guard through `fail_closed.py` with a
`|| exit 2` backstop; the wrapper turns every non-verdict outcome into exit 2;
and each REAL guard, crashed at import and at run time, now denies.
"""

import json
import os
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


BENIGN = json.dumps({"hook_event_name": "PreToolUse", "tool_name": "Bash",
                     "tool_input": {"command": "ls"}, "cwd": str(REPO)})
# Valid JSON that is not an object: every guard that calls `.get` on it raises.
CRASHING = "[1]"

failures = []
count = 0


def check(ok, label, detail=""):
    global count
    count += 1
    print("%s  %s" % ("ok  " if ok else "FAIL", label))
    if not ok:
        failures.append("%s: %s" % (label, detail))


def run_runner(guard_path, payload, python=sys.executable):
    r = subprocess.run([python, "-B", str(RUNNER), str(guard_path)], input=payload,
                       capture_output=True, text=True, timeout=120)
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


def real_guards_forced(tmp):
    """A copy of each real guard, crashed two ways, run through the real runner."""
    for guard in GUARDS:
        source = (HERE / guard).read_text(encoding="utf-8")
        for kind, mutate, marker in (
            ("import error", _inject_import_error, "_hylla_forced_missing_module"),
            ("runtime error", _inject_runtime_error, "forced crash in main"),
        ):
            copy = tmp / guard
            copy.write_text(mutate(source), encoding="utf-8")
            code, _, err = run_runner(copy, BENIGN)
            check(code == 2 and marker in err and guard in err,
                  "%s: forced %s DENIES" % (guard, kind),
                  "exit=%s stderr=%r" % (code, err[-400:]))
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


def settings_commands_under(python, tmp):
    """The literal settings lines, run by a shell whose PATH finds `python3` = python."""
    bindir = tmp / "bin"
    shutil.rmtree(bindir, ignore_errors=True)
    bindir.mkdir()
    (bindir / "python3").symlink_to(python)
    env = dict(os.environ, CLAUDE_PROJECT_DIR=str(REPO),
               PATH="%s:/usr/bin:/bin" % bindir)
    version = subprocess.run([python, "--version"], capture_output=True,
                             text=True).stdout.strip()
    for guard in GUARDS:
        # Benign: a verdict either way, never a non-blocking error. Crashing: a
        # block, by exit 2 or by the guard's own deny decision.
        line = settings_line(guard)
        r = subprocess.run(["/bin/sh", "-c", line], input=BENIGN,
                           capture_output=True, text=True, env=env, timeout=120)
        check(r.returncode in (0, 2),
              "%s under %s (%s), benign payload: exit %s" % (
                  guard, python, version, r.returncode),
              "stderr=%r" % r.stderr[-400:])
        r = subprocess.run(["/bin/sh", "-c", line], input=CRASHING,
                           capture_output=True, text=True, env=env, timeout=120)
        blocked = r.returncode == 2 or (r.returncode == 0 and '"deny"' in r.stdout)
        check(blocked, "%s under %s (%s), crashing payload: blocked (exit %s)" % (
                  guard, python, version, r.returncode),
              "stdout=%r stderr=%r" % (r.stdout[-200:], r.stderr[-400:]))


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
        real_guards_forced(tmp)
        for python in interpreters():
            settings_commands_under(python, tmp)
        interpreter_missing(tmp)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    for line in failures:
        print(line)
    print("fail_closed: %d/%d passed" % (count - len(failures), count))
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
