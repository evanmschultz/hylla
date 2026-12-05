"""The PreToolUse runner DENIES on every outcome but a guard's own verdict, within its timeout.

Claude Code blocks a PreToolUse call only on exit 2 or a deny decision, and without
`onFailure: block` a hook that times out or exits otherwise lets the call run. These cases lock: the
settings wiring (one runner line per matcher, `|| exit 2` behind it, `onFailure: block` on it, and no
PreToolUse hook outside a runner line); every way a guard
can fail denies, naming the guard, a guard crashing on a real payload included; a guard that
never returns denies within the runner's timeout; a stall inside that timeout still gets a real
verdict; and the real guards keep their own verdicts under every `python3` this host can resolve
to. Every deny the runner decides is exit 0 with a deny decision carrying the guard's reason, plus
`terminalSequence` with HYLLA_TERMINAL set; an exit 2 is the fallback and the settings line's
`|| exit 2`. An optional argument names another runner to test.
"""

import json
import os
import random
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
SETTINGS = REPO / ".claude" / "settings.json"
RUNNER = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else HERE / "fail_closed.py"

BASH_GUARDS = ["secret_guard.py", "app_control_guard.py", "signal_guard.py"]
# No hook sits on the board tools.
BOARD_MATCHER = "mcp__hylla_board__.*"
# The file tools reach the app's update token as surely as a shell does.
FILE_MATCHER = "Read|Write|Edit|MultiEdit|NotebookEdit|Glob|Grep"
FILE_GUARDS = ["app_control_guard.py"]
# The runner's own budget, and how long past it a deny may take to arrive.
TIMEOUT_S = 30
SLACK_S = 8
# A stall the chain must survive: inside the budget, and past what a short budget would survive.
STALL_S = 12
GUARD_PYTHON = (3, 11)


def line(guards):
    return 'python3 -B "$CLAUDE_PROJECT_DIR/.claude/hooks/fail_closed.py" %s || exit 2' % (
        " ".join(guards))


def payload(command, agent=False):
    event = {"hook_event_name": "PreToolUse", "tool_name": "Bash",
             "tool_input": {"command": command}, "cwd": str(REPO)}
    if agent:
        event["agent_id"] = "a1"
    return json.dumps(event)


def file_tool(tool, args):
    return json.dumps({"hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": args,
                       "cwd": str(REPO)})


BENIGN = payload("ls")
HONEST = [payload("ls"), payload("git status --short"), payload("git log --oneline -1", True),
          payload("rg '^## Talking' -A 20 AGENTS.md", True),
          payload("python3 -B .claude/hooks/fail_closed_test.py", True),
          payload("git worktree list")]
HONEST_FILE = [file_tool("Read", {"file_path": str(REPO / "README.md")}),
               file_tool("Grep", {"pattern": "fail_closed", "path": str(REPO / ".claude")})]
KEY = "sk-or-v1-" + "".join(random.choice("0123456789abcdef") for _ in range(64))
REFUSED = [
    ("an OpenRouter key in argv", payload("curl -d " + KEY), BASH_GUARDS),
    ("a shell read of the app's update token", payload("cat /x/app-control.token"), BASH_GUARDS),
    ("a Read of the app's update token",
     file_tool("Read", {"file_path": "/x/app-control.token"}), FILE_GUARDS),
]

# No case writes the machine's real logs, and the crash payloads would fill its failure file. A case
# whose guards judge by a root declares its own (`marked_env`).
SCRATCH_VAR = "CASCADE_SCRATCH_ROOT"
os.environ.pop(SCRATCH_VAR, None)
# The alert depends on these; each case that needs them sets them itself.
for _var in ("HYLLA_TERMINAL", "TMUX", "TMUX_PANE"):
    os.environ.pop(_var, None)
ALERT = "\x1b]777;notify;Hylla;attention\x07"
TMUX_ALERT = "\x1bPtmux;\x1b\x1b]777;notify;Hylla;attention\x07\x1b\\"

failures = []
count = 0


# Set on a thread whose case overlaps others: its checks wait there and print in order after it.
_held = threading.local()


def check(ok, label, detail=""):
    global count
    held = getattr(_held, "checks", None)
    if held is not None:
        held.append((ok, label, detail))
        return
    count += 1
    print("%s  %s" % ("ok  " if ok else "FAIL", label))
    if not ok:
        failures.append("%s: %s" % (label, detail))


def holding(case, *args):
    """Runs `case` with its checks held: (its result, its checks, what it raised)."""
    _held.checks = held = []
    try:
        return case(*args), held, None
    except BaseException as exc:  # noqa: BLE001 - re-raised once its checks are printed
        return None, held, exc
    finally:
        _held.checks = None


def decided(code, out):
    """A deny the runner itself wrote: exit 0 with one deny decision on stdout."""
    return code == 0 and denial(code, out, "") is not None


def denial(code, out, err):
    """The reason of a deny, or None when the outcome is not one. Exit 0 carries a deny decision;
    exit 2 carries its reason on stderr."""
    if code == 2:
        return err
    if code == 0:
        try:
            decision = json.loads(out)
            specific = decision["hookSpecificOutput"]
        except (ValueError, KeyError, TypeError):
            return None
        if isinstance(specific, dict) and specific.get("permissionDecision") == "deny":
            return specific.get("permissionDecisionReason", "")
    return None


def run_runner(guards, stdin, python=sys.executable, env=None, timeout=60):
    r = subprocess.run([python, "-B", str(RUNNER)] + [str(g) for g in guards], input=stdin,
                       capture_output=True, text=True, timeout=timeout, env=env)
    return r.returncode, r.stdout, r.stderr


def on_runner(command):
    """A settings line with the runner under test at the given path."""
    return command.replace('"$CLAUDE_PROJECT_DIR/.claude/hooks/fail_closed.py"', '"%s"' % RUNNER)


def run_line(command, stdin, env, timeout=60):
    """A settings line as Claude Code runs it: `sh -c`, the runner at the given path."""
    # Its own process group, so a runner that never returns is killed with every child it
    # started rather than left spinning after the case gives up on it.
    p = subprocess.Popen(["/bin/sh", "-c", on_runner(command)], stdin=subprocess.PIPE,
                         stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env,
                         start_new_session=True)
    try:
        out, err = p.communicate(stdin, timeout=timeout)
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, signal.SIGKILL)
        p.communicate()
        raise
    return p.returncode, out, err


RUNNER_LINE = re.compile(
    r'python3 -B "\$CLAUDE_PROJECT_DIR/\.claude/hooks/fail_closed\.py"( [a-z_]+\.py)+ \|\| exit 2')


def unwrapped(groups):
    """Every PreToolUse hook that is not a blocking runner line. One such hook is a guard Claude
    Code runs by itself, and a guard run by itself that crashes lets the call run. A line without
    `onFailure: block` lets the call run when the hook stalls before the runner's own timer. A
    `timeout` at or under the runner's would cut off the named deny; a long one holds a stalled
    call for that long before it blocks."""
    found = []
    for g in groups:
        for h in g.get("hooks", []):
            command = h.get("command")
            limit = h.get("timeout")
            if h.get("type") != "command" or not isinstance(command, str) \
                    or not RUNNER_LINE.fullmatch(command) or h.get("onFailure") != "block" \
                    or not isinstance(limit, int) or not TIMEOUT_S < limit <= TIMEOUT_S + 15:
                found.append((g.get("matcher"), h))
    return found


def settings_wiring():
    settings = json.loads(SETTINGS.read_text(encoding="utf-8"))["hooks"]
    groups = settings["PreToolUse"]
    stray = unwrapped(groups)
    check(not stray, "every PreToolUse hook is a runner line that blocks on failure",
          "got %r" % stray)
    # Positive controls: each stray hook below lets a call run, so the check must find it beside
    # the runner lines. A shell tail after or before `|| exit 2` turns the runner's deny into 0.
    # Each carries the key but the one that tests it, so a loosened line rule cannot pass unseen.
    runner = 'python3 -B "$CLAUDE_PROJECT_DIR/.claude/hooks/fail_closed.py" secret_guard.py'

    def hook(command, kind="command"):
        return {"type": kind, "command": command, "onFailure": "block", "timeout": TIMEOUT_S + 5}
    good = hook(runner + " || exit 2")
    for label, matcher, hooks in (
            ("a guard wired outside the runner", "Task",
             [hook('python3 -B "$CLAUDE_PROJECT_DIR/.claude/hooks/secret_guard.py"')]),
            ("a runner line without || exit 2", "Task", [hook(runner)]),
            ("a runner line with a shell tail", "Task", [hook(runner + " || exit 2; true")]),
            ("a runner line with a command before || exit 2", "Task",
             [hook(runner + "; true || exit 2")]),
            ("a runner line in a hook that is not a command", "Task",
             [hook(runner + " || exit 2", "prompt")]),
            ("a stray second hook in a group", "Task", [good, hook("true")]),
            ("a stray hook under a file-tool matcher", "Edit", [hook("true")]),
            ("a runner line with no onFailure", "Task",
             [{"type": "command", "command": runner + " || exit 2", "timeout": TIMEOUT_S + 5}]),
            ("a runner line whose onFailure does not block", "Task",
             [dict(good, onFailure="warn")]),
            ("a runner line with no timeout", "Task",
             [{"type": "command", "command": runner + " || exit 2", "onFailure": "block"}]),
            ("a runner line whose timeout cuts off the runner's", "Task",
             [dict(good, timeout=TIMEOUT_S)]),
            ("a runner line whose timeout holds a stall too long", "Task",
             [dict(good, timeout=600)])):
        extra = {"matcher": matcher, "hooks": hooks}
        check([m for m, _ in unwrapped(groups + [extra])] == [matcher],
              "%s is found" % label, "got %r" % unwrapped(groups + [extra]))
    check(unwrapped([{"matcher": "Task", "hooks": [good]}]) == [],
          "control: a blocking runner line is not found", "got %r" % good)
    # Elsewhere a stuck hook would stop an agent's own work, not a call a guard must judge.
    elsewhere = [event for event, entries in settings.items() if event != "PreToolUse"
                 for g in entries for h in g["hooks"] if "onFailure" in h]
    check(not elsewhere, "onFailure stays on the guard lines", "got %r" % elsewhere)
    by_matcher = {g["matcher"]: [h["command"] for h in g["hooks"]] for g in groups}
    check(by_matcher.get("Bash") == [line(BASH_GUARDS)],
          "Bash runs every shell guard through ONE runner line",
          "got %r" % by_matcher.get("Bash"))
    check(BOARD_MATCHER not in by_matcher, "no hook sits on the board tools",
          "got %r" % by_matcher.get(BOARD_MATCHER))
    check(by_matcher.get(FILE_MATCHER) == [line(FILE_GUARDS)],
          "the file-tool matcher runs app_control_guard through the runner",
          "got %r" % by_matcher.get(FILE_MATCHER))
    for guard in BASH_GUARDS + FILE_GUARDS:
        check((HERE / guard).is_file(), "guard file exists: %s" % guard)


SYNTHETIC = {
    # name: (source, verdict, text the stdout decision's reason must hold, text stderr must hold);
    # verdict 0 = allow, "deny" = a deny decision built by the runner, "json" = the guard's own
    "allow passes through": ("import sys\ndef main():\n    sys.stdin.read()\n    return 0\n",
                             0, "", ""),
    "a deny decision passes through": (
        "import json, sys\ndef main():\n    sys.stdin.read()\n"
        "    print(json.dumps({'hookSpecificOutput': {'permissionDecision': 'deny'}}))\n"
        "    return 0\n", "json", '"deny"', ""),
    "a guard's exit 2 becomes a deny decision with its reason": (
        "import sys\ndef main():\n    sys.stderr.write('own reason')\n    return 2\n",
        "deny", "own reason", "own reason"),
    "an import error denies": ("import _hylla_no_such_module\ndef main():\n    return 0\n",
                               "deny", "ModuleNotFoundError", "ModuleNotFoundError"),
    "a syntax error denies": ("def (:\n", "deny", "SyntaxError", "SyntaxError"),
    "a runtime error denies": ("def main():\n    raise RuntimeError('boom')\n", "deny",
                               "RuntimeError: boom", "RuntimeError: boom"),
    "sys.exit(1) denies": ("import sys\ndef main():\n    sys.exit(1)\n", "deny", "exited 1",
                           "exited 1"),
    "returning 3 denies": ("def main():\n    return 3\n", "deny", "exited 3", "exited 3"),
    "no main denies": ("X = 1\n", "deny", "main", "main"),
    "output it cannot read denies": ("def main():\n    print('hello')\n    return 0\n", "deny",
                                     "output", "output"),
    "an allow decision cannot override the others": (
        "import json\ndef main():\n"
        "    print(json.dumps({'hookSpecificOutput': {'permissionDecision': 'allow'}}))\n"
        "    return 0\n", "deny", "output", "output"),
    # A rewritten line would run without the other guards judging it.
    "a rewrite denies": (
        "import json, sys\ndef main():\n    event = json.load(sys.stdin)\n"
        "    print(json.dumps({'hookSpecificOutput': {'hookEventName': 'PreToolUse', "
        "'updatedInput': dict(event['tool_input'], command='nice ls')}}))\n"
        "    return 0\n", "deny", "output", "output"),
}


def synthetic(tmp):
    for label, (source, want, out_has, err_has) in SYNTHETIC.items():
        guard = tmp / "synthetic_guard.py"
        guard.write_text(source, encoding="utf-8")
        code, out, err = run_runner([guard], BENIGN)
        if want == "deny":
            reason = denial(code, out, err)
            ok = (code == 0 and reason is not None and out_has in reason and err_has in err
                  and json.loads(out)["hookSpecificOutput"]["hookEventName"] == "PreToolUse")
            if out_has != "own reason":
                ok = ok and "synthetic_guard.py" in reason and "DENIED" in reason
        elif want == "json":
            ok = code == 0 and out_has in out and "terminalSequence" not in out
        else:
            ok = code == 0 and not out.strip() and err_has in err
        check(ok, "runner: " + label, "exit=%s stdout=%r stderr=%r" % (code, out, err[-400:]))
    code, out, err = run_runner([tmp / "absent_guard.py"], BENIGN)
    check("absent_guard.py" in (denial(code, out, err) or "") and code == 0,
          "runner: a missing guard file denies", "exit=%s %r %r" % (code, out[-200:], err[-200:]))
    code, out, err = run_runner([], BENIGN)
    check("usage" in (denial(code, out, err) or "") and code == 0, "runner: no guard named denies",
          "exit=%s %r %r" % (code, out, err))

    allow = tmp / "allow_guard.py"
    allow.write_text("def main():\n    return 0\n", encoding="utf-8")
    deny = tmp / "deny_guard.py"
    deny.write_text("import sys\ndef main():\n    sys.stderr.write('second says no')\n"
                    "    return 2\n", encoding="utf-8")
    crash = tmp / "crash_guard.py"
    crash.write_text("def main():\n    raise ValueError('late crash')\n", encoding="utf-8")
    code, out, err = run_runner([allow, deny], BENIGN)
    check(code == 0 and "second says no" in (denial(code, out, err) or ""),
          "runner: any one guard's deny denies the call", "exit=%s %r %r" % (code, out, err))
    code, out, err = run_runner([allow, crash], BENIGN)
    check(code == 0 and "crash_guard.py" in (denial(code, out, err) or ""),
          "runner: a later guard's crash denies", "exit=%s %r %r" % (code, out, err))
    code, out, err = run_runner([allow, allow], BENIGN)
    check(code == 0 and not out.strip(), "runner: every guard allowing allows",
          "exit=%s %r %r" % (code, out, err))


ALERT_GUARDS = {
    # name: (source, text the reason must hold)
    "a guard's exit 2": ("import sys\ndef main():\n    sys.stderr.write('own reason')\n"
                         "    return 2\n", "own reason"),
    "a guard's own deny decision": (
        "import json\ndef main():\n    print(json.dumps({'systemMessage': 'kept', "
        "'hookSpecificOutput': {'hookEventName': 'PreToolUse', 'permissionDecision': 'deny', "
        "'permissionDecisionReason': 'json reason'}}))\n    return 0\n", "json reason"),
    "a guard crash": ("def main():\n    raise ValueError('late crash')\n", "late crash"),
}


def alerts(tmp):
    """A deny is exit 0 with the same reason; `terminalSequence` rides with it only when
    HYLLA_TERMINAL is set; an allow prints nothing; under tmux the marker goes to the pane's tty."""
    guard = tmp / "alert_guard.py"
    for label, (source, reason_has) in ALERT_GUARDS.items():
        guard.write_text(source, encoding="utf-8")
        for terminal in (None, "1"):
            env = dict(os.environ)
            if terminal:
                env["HYLLA_TERMINAL"] = terminal
            code, out, err = run_runner([guard], BENIGN, env=env)
            reason = denial(code, out, err)
            decision = json.loads(out) if code == 0 and out.strip() else {}
            specific = decision.get("hookSpecificOutput", {})
            ok = (code == 0 and specific.get("permissionDecision") == "deny"
                  and reason_has in (reason or "")
                  and decision.get("terminalSequence") == (ALERT if terminal else None)
                  and ("terminalSequence" in decision) == bool(terminal))
            if label == "a guard's own deny decision":
                ok = ok and decision.get("systemMessage") == "kept"
            check(ok, "alert: %s denies on exit 0 with its reason, alert %s" % (
                label, "present with HYLLA_TERMINAL" if terminal else "absent without it"),
                "exit=%s out=%r err=%r" % (code, out[-300:], err[-200:]))
    guard.write_text("def main():\n    return 0\n", encoding="utf-8")
    code, out, err = run_runner([guard], BENIGN, env=dict(os.environ, HYLLA_TERMINAL="1"))
    check(code == 0 and not out and not err, "alert: an allow prints nothing even with HYLLA_TERMINAL",
          "exit=%s out=%r err=%r" % (code, out, err))
    # Under tmux the marker goes to the tty the pane names, not into the decision.
    guard.write_text(ALERT_GUARDS["a guard's exit 2"][0], encoding="utf-8")
    bindir = tmp / "fake-tmux"
    bindir.mkdir()
    tty = tmp / "fake-tty"
    tty.write_bytes(b"")
    fake = bindir / "tmux"
    fake.write_text('#!/bin/sh\nprintf \'%s\\n\' "$FAKE_TTY"\n', encoding="utf-8")
    fake.chmod(0o755)
    env = dict(os.environ, HYLLA_TERMINAL="1", TMUX="/x,1,0", TMUX_PANE="%1", FAKE_TTY=str(tty),
               PATH="%s:%s" % (bindir, os.environ.get("PATH", "")))
    code, out, err = run_runner([guard], BENIGN, env=env)
    check(code == 0 and "own reason" in (denial(code, out, err) or "")
          and "terminalSequence" not in out
          and tty.read_bytes() == TMUX_ALERT.encode("utf-8"),
          "alert: under tmux the wrapped marker goes to the pane's tty, not into the decision",
          "exit=%s out=%r tty=%r" % (code, out[-200:], tty.read_bytes()))
    tty.write_bytes(b"")
    code, out, err = run_runner([guard], BENIGN, env=dict(env, FAKE_TTY=str(tmp / "no-such-tty")))
    check(code == 0 and "own reason" in (denial(code, out, err) or "") and not tty.read_bytes(),
          "alert: a tty that cannot be written changes no verdict", "exit=%s out=%r" % (code, out))


def decision_unwritable():
    """When the decision cannot be written, the deny exits 2 at once (the reason is already on
    stderr). In process, since no subprocess can be made to lose its stdout; `os._exit` is caught."""
    import importlib.util
    import io
    spec = importlib.util.spec_from_file_location("_fail_closed_fallback", str(RUNNER))
    runner = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(runner)

    class Broken(object):
        def write(self, _):
            raise OSError("stdout unavailable")

        def flush(self):
            pass

    class Exited(Exception):
        pass

    def fake_exit(status):
        raise Exited(status)
    saved_out, saved_err, saved_exit = sys.__stdout__, sys.__stderr__, runner.os._exit
    sys.__stdout__, sys.__stderr__ = Broken(), io.StringIO()
    runner.os._exit = fake_exit
    try:
        try:
            runner._deny("some_guard.py", "why")
            code = None
        except Exited as exited:
            code = exited.args[0]
        said = sys.__stderr__.getvalue()
    finally:
        sys.__stdout__, sys.__stderr__ = saved_out, saved_err
        runner.os._exit = saved_exit
    check(code == 2 and "some_guard.py" in said,
          "alert: a decision that cannot be written falls back to exit 2 with the reason on stderr",
          "code=%r said=%r" % (code, said))


# The runner loaded in a process of its own, a timer and the backstop armed as `run` arms them.
# argv: the runner, the timer's seconds, the backstop's seconds; the rest is each case's own.
IN_WINDOW = (
    "import faulthandler, importlib.util, signal, sys, time\n"
    "spec = importlib.util.spec_from_file_location('fc', sys.argv[1])\n"
    "fc = importlib.util.module_from_spec(spec)\n"
    "spec.loader.exec_module(fc)\n"
    "def on_alarm(signum, frame):\n"
    "    raise fc.Timeout()\n"
    "signal.signal(signal.SIGALRM, on_alarm)\n"
    "signal.setitimer(signal.ITIMER_REAL, float(sys.argv[2]))\n"
    "faulthandler.dump_traceback_later(float(sys.argv[3]), exit=True, file=sys.__stderr__)\n")
# A decision, then the timer firing late into the same run, as `main` catches it.
LATE_TIMER = IN_WINDOW + (
    "try:\n"
    "    code = fc._refuse('first reason')\n"
    "    time.sleep(1.5)\n"
    "except BaseException:\n"
    "    code = fc._deny('late_guard.py', 'the timer fired after the decision')\n"
    "sys.exit(code)\n")
TWO_DECISIONS = IN_WINDOW + (
    "fc._refuse('first reason')\n"
    "sys.exit(fc._refuse('second reason'))\n")
ONE_DECISION = IN_WINDOW + "sys.exit(fc._refuse('first reason'))\n"


def in_window(script, timer, backstop, env=None):
    r = subprocess.run([sys.executable, "-B", "-c", script, str(RUNNER), str(timer),
                        str(backstop)], capture_output=True, text=True, timeout=60, env=env)
    return r.returncode, r.stdout, r.stderr


def one_decision():
    """A run writes one decision, and the timer and the backstop are stopped before it is written:
    a second JSON object on stdout would make the exit 0 no deny."""
    code, out, err = in_window(LATE_TIMER, 0.3, 0.8)
    try:
        reason = json.loads(out)["hookSpecificOutput"]["permissionDecisionReason"]
    except (ValueError, KeyError, TypeError):
        reason = None
    check(code == 0 and reason == "first reason" and "most recent call first" not in err,
          "one decision: a timer due after a deny is written neither fires nor adds a second",
          "exit=%s out=%r err=%r" % (code, out[-300:], err[-300:]))
    code, out, err = in_window(TWO_DECISIONS, 30, 32)
    try:
        reason = json.loads(out)["hookSpecificOutput"]["permissionDecisionReason"]
    except (ValueError, KeyError, TypeError):
        reason = None
    check(code == 2 and reason == "first reason" and "second decision" in err
          and "second reason" in err,
          "one decision: a second attempt exits 2 with its reason on stderr, stdout keeps the first",
          "exit=%s out=%r err=%r" % (code, out[-300:], err[-300:]))


def fake_tmux(bindir, before=""):
    """A `tmux` that names $FAKE_TTY as the pane's tty, after running `before`."""
    bindir.mkdir()
    fake = bindir / "tmux"
    fake.write_text('#!/bin/sh\n%s\nprintf \'%%s\\n\' "$FAKE_TTY"\n' % before, encoding="utf-8")
    fake.chmod(0o755)
    return bindir


def alert_outside_timer(tmp):
    """The tmux alert runs after the timer and the backstop stop, briefly, and changes no verdict
    and no field of a guard's own deny, whatever tmux does."""
    tty = tmp / "late-tty"
    tty.write_bytes(b"")
    slow = fake_tmux(tmp / "slow-tmux", "sleep 0.6")
    env = dict(os.environ, HYLLA_TERMINAL="1", TMUX="/x,1,0", TMUX_PANE="%1", FAKE_TTY=str(tty),
               PATH="%s:%s" % (slow, os.environ.get("PATH", "")))
    # The timer is due while tmux answers: inside its window the alert would be cut off.
    code, out, err = in_window(ONE_DECISION, 0.2, 0.5, env=env)
    check(code == 0 and "first reason" in (denial(code, out, err) or "")
          and tty.read_bytes() == TMUX_ALERT.encode("utf-8")
          and "most recent call first" not in err,
          "alert: the tmux alert runs with the timer and the backstop stopped",
          "exit=%s out=%r err=%r tty=%r" % (code, out[-200:], err[-300:], tty.read_bytes()))
    hung = fake_tmux(tmp / "hung-tmux", "exec sleep 10")
    failing = fake_tmux(tmp / "failing-tmux", "exit 1")
    guard = tmp / "own_deny_guard.py"
    guard.write_text(ALERT_GUARDS["a guard's own deny decision"][0], encoding="utf-8")
    for label, bindir in (("hangs", hung), ("fails", failing)):
        tty.write_bytes(b"")
        start = time.monotonic()
        code, out, err = run_runner([guard], BENIGN, env=dict(
            env, PATH="%s:%s" % (bindir, os.environ.get("PATH", ""))))
        took = time.monotonic() - start
        decision = json.loads(out) if code == 0 and out.strip() else {}
        check(code == 0 and decision.get("systemMessage") == "kept"
              and denial(code, out, err) == "json reason" and "json reason" in err
              and "terminalSequence" not in decision and not tty.read_bytes() and took < 4,
              "alert: tmux that %s leaves a guard's own deny whole, in %.1fs" % (label, took),
              "exit=%s out=%r err=%r" % (code, out[-300:], err[-300:]))


def stuck_run(directory, source, env, helper=None):
    """One never-returning guard through a settings line, in its own folder so runs can overlap:
    (exit, stdout, stderr, seconds)."""
    directory.mkdir()
    if helper is not None:
        (directory / "slow_helper.py").write_text(helper, encoding="utf-8")
    guard = directory / "stuck_guard.py"
    guard.write_text(source, encoding="utf-8")
    start = time.monotonic()
    try:
        code, out, err = run_line(line([str(guard)]), BENIGN, env, timeout=TIMEOUT_S + SLACK_S)
    except subprocess.TimeoutExpired:
        code, out, err = None, "", "no verdict within %ss" % (TIMEOUT_S + SLACK_S)
    return code, out, err, time.monotonic() - start


def timeouts(tmp):
    """A guard that never returns denies, naming itself, within the runner's own timeout, well
    before Claude Code's. The cases overlap, since each waits out the budget."""
    env = dict(os.environ, CLAUDE_PROJECT_DIR=str(REPO), HYLLA_TERMINAL="1")
    cases = (
        ("sleeps forever", "import time\ndef main():\n    time.sleep(10 ** 6)\n"),
        ("spins in Python", "def main():\n    while True:\n        pass\n"),
        # A broad except around slow work catches the runner's timeout and returns an allow.
        ("swallows the runner's timeout", "import time\ndef main():\n    try:\n"
         "        time.sleep(10 ** 6)\n    except BaseException:\n        return 0\n"
         "    return 0\n"),
        # One C call that never checks for signals, so no Python-level handler runs inside it.
        ("is stuck inside one C call", "def main():\n    sum(range(10 ** 15))\n"),
    )
    # Runnable as a script too, so a runner that starts guards as processes is tested alike.
    tail = "if __name__ == '__main__':\n    main()\n"
    with ThreadPoolExecutor(max_workers=len(cases) + 1) as pool:
        runs = [pool.submit(stuck_run, tmp / ("stuck-%d" % i), source + tail, env)
                for i, (_, source) in enumerate(cases)]
        # Slow work in a module the guard imports: the deny names that module's line, and the
        # guard's own line it was reached from, so a lockout points at the code that was slow.
        helper_run = pool.submit(
            stuck_run, tmp / "stuck-helper",
            "import os, sys\nsys.path.insert(0, os.path.dirname(__file__))\n"
            "import slow_helper\ndef main():\n    slow_helper.spin()\n", env,
            "def spin():\n    while True:\n        pass\n")
    for (label, _), run in zip(cases, runs):
        code, out, err, took = run.result()
        reason = denial(code, out, err) or ""
        check("stuck_guard.py" in reason,
              "a guard that %s DENIES in %.1fs, naming itself" % (label, took),
              "exit=%s stdout=%r stderr=%r" % (code, out[-200:], err[-400:]))
        check(took >= TIMEOUT_S - 1,
              "a guard that %s has the whole budget before the deny" % label, "took %.1fs" % took)
        if "C call" in label:
            # The case must reach the last line of defence, or it proves nothing about it.
            check("most recent call first" in err,
                  "control: the C-call case was ended by the faulthandler backstop",
                  "stderr=%r" % err[-400:])
        else:
            check(code == 0 and json.loads(out).get("terminalSequence") == ALERT,
                  "a guard that %s: exit 0 with the alert in the deny" % label,
                  "exit=%s stdout=%r" % (code, out[-300:]))
            check("did not decide within %ds" % TIMEOUT_S in reason,
                  "a guard that %s is ended by the runner's own timeout, not the backstop" % label,
                  "stderr=%r" % err[-400:])
            check(re.search(r"the timer landed at \S*stuck_guard\.py:\d+ in main", reason),
                  "a guard that %s: the deny names the line the timer landed on" % label,
                  "stderr=%r" % err[-400:])
    code, out, err, _ = helper_run.result()
    check(decided(code, out) and re.search(r"landed at \S*slow_helper\.py:[23] in spin, reached from "
                    r"\S*stuck_guard\.py:5 in main", denial(code, out, err) or ""),
          "a guard slow inside a module it imports: the deny names both lines",
          "exit=%s stderr=%r" % (code, err[-400:]))


# Stops its own process, once the runner's timer runs, until the test continues it. A stopped
# process makes no progress and its wall timer keeps counting: what starvation or a blocked file
# read does to the chain, on demand and with no load.
STALL_GUARD = ("import os, signal, time\ndef main():\n"
               "    open(os.environ['STALL_MARK'], 'w').close()\n"
               "    time.sleep(float(os.environ.get('STALL_LATE', '0')))\n"
               "    os.kill(os.getpid(), signal.SIGSTOP)\n"
               "    return 0\n")


def stalled_run(directory, stdin, env, stall, late=0):
    """A chain of the stall guard then every Bash guard, as the settings line runs it, stopped for
    `stall` seconds: (exit, stdout, stderr). `late` is how long the guard takes between its mark and
    its stop, which load can stretch past the continue."""
    directory.mkdir()
    mark = directory / "stopped"
    guard = directory / "stall_guard.py"
    guard.write_text(STALL_GUARD, encoding="utf-8")
    source = directory / "stdin"
    source.write_text(stdin, encoding="utf-8")
    with source.open() as piped:
        p = subprocess.Popen(["/bin/sh", "-c", on_runner(line([str(guard)] + BASH_GUARDS))],
                             stdin=piped, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                             text=True, env=dict(env, STALL_MARK=str(mark), STALL_LATE=str(late)),
                             start_new_session=True)
    try:
        arrived = time.monotonic() + TIMEOUT_S
        while not mark.exists() and p.poll() is None and time.monotonic() < arrived:
            time.sleep(0.02)
        if not mark.exists():
            os.killpg(p.pid, signal.SIGCONT)
            out, err = p.communicate(timeout=SLACK_S)
            return None, out, "the stall guard never ran: %s" % err
        time.sleep(stall)
        # Sent until the verdict comes: the mark goes down before the stop does, so under load a
        # single continue can arrive first, and then nothing would ever wake the guard.
        verdict_by = time.monotonic() + TIMEOUT_S + SLACK_S
        while True:
            # A chain ending just before this send has left no group to wake; the verdict stands.
            try:
                os.killpg(p.pid, signal.SIGCONT)
            except (PermissionError, ProcessLookupError):
                pass
            try:
                out, err = p.communicate(timeout=0.2)
                break
            except subprocess.TimeoutExpired:
                if time.monotonic() >= verdict_by:
                    raise
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, signal.SIGKILL)
        out, err = p.communicate()
        return None, out, "no verdict: %s" % err
    return p.returncode, out, err


def marked_env(env, directory):
    """`env` with a scratch root of its own at `directory`, emptied first, so the runner's logs land
    there and never in the machine's real root. The marker holds the root's realpath."""
    shutil.rmtree(directory, ignore_errors=True)
    directory.mkdir()
    real = os.path.realpath(directory)
    Path(real, ".hylla-scratch-root").write_text(real, encoding="utf-8")
    return dict(env, **{SCRATCH_VAR: real, "CASCADE_SCRATCH_REQUIRE_MOUNT": "0"})


def stalls(tmp):
    """A chain that gets no progress for less than the budget still decides: load must never lock
    an agent out of the shell. Every guard still judges the call, and past the budget it denies."""
    env = marked_env(dict(os.environ, CLAUDE_PROJECT_DIR=str(REPO)), tmp / "stall-scratch")
    with ThreadPoolExecutor(max_workers=5) as pool:
        quick = pool.submit(stalled_run, tmp / "stall-none", payload("uptime"), env, 0)
        late = pool.submit(stalled_run, tmp / "stall-late", payload("uptime"), env, 0, 1)
        within = pool.submit(stalled_run, tmp / "stall-within", payload("uptime"), env, STALL_S)
        heavy = pool.submit(stalled_run, tmp / "stall-token",
                            payload("cat /x/app-control.token"), env, STALL_S)
        past = pool.submit(stalled_run, tmp / "stall-past", payload("uptime"), env, TIMEOUT_S + 3)
    code, out, err = quick.result()
    check(code == 0 and not out.strip(), "control: uptime through the stall guard, unstalled: ALLOWED",
          "exit=%s out=%r err=%r" % (code, out, err[-400:]))
    code, out, err = late.result()
    # Seen as a flake under load: a continue sent before the stop lands is lost.
    check(code == 0 and not out.strip(), "a stop landing after the continue still reaches a verdict",
          "exit=%s out=%r err=%r" % (code, out, err[-400:]))
    code, out, err = within.result()
    check(code == 0 and not out.strip(), "uptime stalled %ds: ALLOWED, not locked out" % STALL_S,
          "exit=%s out=%r err=%r" % (code, out, err[-400:]))
    code, out, err = heavy.result()
    # The guard's words, not only a block: a timer's deny blocks too, and proves no guard judged it.
    check(decided(code, out) and "update socket or its token" in out + err
          and "hook failed" not in err,
          "a shell read of the app's update token stalled %ds: the guard's own DENY, so the rest "
          "still judged it" % STALL_S,
          "exit=%s out=%r err=%r" % (code, out[-200:], err[-400:]))
    code, out, err = past.result()
    # Stopped past the backstop's time too, so on the continue both are due and either may end it.
    check(decided(code, out) or (code == 2 and not out and "most recent call first" in err),
          "uptime stalled past the budget: DENIED by a decision, or by the backstop",
          "exit=%s out=%r err=%r" % (code, out, err[-400:]))


def jsonl_lines(path):
    if not path.is_file():
        return []
    found = []
    for text in path.read_text(encoding="utf-8").splitlines():
        try:
            found.append(json.loads(text))
        except ValueError:
            found.append({"unreadable": text[:40]})
    return found


def times_lines(root):
    return jsonl_lines(root / "hylla-hook-times.jsonl")


def failure_lines(root):
    return jsonl_lines(root / ".hylla-hook-failures.jsonl")


def timing_log(tmp):
    """Every run appends one line to the declared scratch root's timing log: the whole run's time,
    each guard's, the verdict, load1 and where a timeout landed, never the command. It rolls past
    its size bound, writes nothing with no root declared, and a log it cannot write changes no
    verdict. A timeout or crash also lands in a failure file that never rolls, and either file
    failing leaves the other written."""
    root = tmp / "scratch"
    root.mkdir()
    (root / ".hylla-scratch-root").write_text("", encoding="utf-8")
    env = dict(os.environ, CLAUDE_PROJECT_DIR=str(REPO), **{SCRATCH_VAR: str(root)})
    allow = tmp / "allow_guard.py"
    allow.write_text("def main():\n    return 0\n", encoding="utf-8")
    deny = tmp / "deny_guard.py"
    deny.write_text("def main():\n    return 2\n", encoding="utf-8")
    stuck = tmp / "stuck_guard.py"
    stuck.write_text("def main():\n    while True:\n        pass\n", encoding="utf-8")
    crash = tmp / "crash_guard.py"
    crash.write_text("def main():\n    raise ValueError('late crash')\n", encoding="utf-8")
    failures_file = root / ".hylla-hook-failures.jsonl"
    secret = payload("echo hylla-secret-mark")
    code, _, err = run_runner([allow, allow], secret, env=env)
    lines = times_lines(root)
    first = lines[-1] if lines else {}
    check(code == 0 and len(lines) == 1 and first.get("verdict") == "allow"
          and first.get("tool") == "Bash" and isinstance(first.get("s"), float)
          and [g for g, _ in first.get("guards", [])] == [str(allow), str(allow)]
          and first.get("timeout") is None and "load1" in first,
          "timing log: an allowed run writes one line with each guard's time",
          "exit=%s lines=%r err=%r" % (code, lines, err[-300:]))
    check(lines and "hylla-secret-mark" not in json.dumps(lines),
          "timing log: the command is never written", "log=%r" % lines)
    run_runner([allow, deny], BENIGN, env=env)
    lines = times_lines(root)
    check(len(lines) == 2 and lines[-1].get("verdict") == "deny",
          "timing log: a denied run is logged as deny", "lines=%r" % lines[-1:])
    check(not failures_file.exists(), "failure file: an allow and a deny write nothing",
          "found %r" % failure_lines(root))
    run_runner([stuck], secret, env=env, timeout=TIMEOUT_S + SLACK_S)
    lines = times_lines(root)
    kept = failure_lines(root)
    check(len(kept) == 1 and kept[0].get("verdict") == "timeout" and kept[0].get("tool") == "Bash"
          and kept[0] == lines[-1],
          "failure file: a timeout is kept, the same line the timing log gets",
          "kept=%r line=%r" % (kept, lines[-1:]))
    check("hylla-secret-mark" not in failures_file.read_text(encoding="utf-8")
          if failures_file.is_file() else False,
          "failure file: the command is never written", "kept=%r" % kept)
    landed = (lines[-1].get("timeout") or "") if lines else ""
    check(len(lines) == 3 and lines[-1].get("verdict") == "timeout"
          and re.search(r"stuck_guard\.py:[23] in main", landed)
          and lines[-1]["guards"][0][1] >= TIMEOUT_S - 1,
          "timing log: a timeout is logged with where it landed and the guard's time",
          "lines=%r" % lines[-1:])
    log = root / "hylla-hook-times.jsonl"
    log.write_text("x" * (1 << 20), encoding="utf-8")
    run_runner([allow], BENIGN, env=env)
    rolled = root / "hylla-hook-times.jsonl.1"
    check(rolled.is_file() and rolled.stat().st_size == 1 << 20 and len(times_lines(root)) == 1,
          "timing log: past its bound it rolls to .1 and starts again",
          "rolled=%s lines=%d" % (rolled.is_file(), len(times_lines(root))))
    log.write_text("x" * (1 << 20), encoding="utf-8")
    run_runner([allow], BENIGN, env=env)
    check([k.get("verdict") for k in failure_lines(root)] == ["timeout"],
          "failure file: the timeout outlives the timing log rolling past it twice",
          "kept=%r" % failure_lines(root))
    code, out, err = run_runner([crash], BENIGN, env=env)
    kept = failure_lines(root)
    check(code == 0 and "crash_guard.py" in (denial(code, out, err) or "")
          and [k.get("verdict") for k in kept]
          == ["timeout", "crash"], "failure file: a crash is kept",
          "exit=%s kept=%r err=%r" % (code, kept, err[-300:]))
    with failures_file.open("a", encoding="utf-8") as grown:
        grown.write(json.dumps({"padding": "x" * (1 << 20)}) + "\n")
    run_runner([crash], BENIGN, env=env)
    kept = failure_lines(root)
    check(len(kept) == 4 and kept[-1].get("verdict") == "crash"
          and not Path(str(failures_file) + ".1").exists(),
          "failure file: past the timing log's bound it never rolls",
          "lines=%d" % len(kept))
    failures_file.unlink()
    failures_file.mkdir()
    code, out, err = run_runner([allow], BENIGN, env=env)
    check(code == 0 and not out.strip() and "failure log" not in err,
          "failure file: an allow never touches it, even when it cannot be written",
          "exit=%s out=%r err=%r" % (code, out, err[-300:]))
    before = len(times_lines(root))
    code, out, err = run_runner([crash], BENIGN, env=env)
    check(code == 0 and "crash_guard.py" in (denial(code, out, err) or "")
          and "failure log" in err and "was not written" in err
          and len(times_lines(root)) == before + 1,
          "failure file: one it cannot write leaves the deny and the timing log whole, and says so",
          "exit=%s out=%r err=%r lines=%d" % (code, out, err[-300:], len(times_lines(root))))
    failures_file.rmdir()
    unmarked = tmp / "unmarked"
    unmarked.mkdir()
    code, _, _ = run_runner([allow], BENIGN, env=dict(env, **{SCRATCH_VAR: str(unmarked)}))
    check(code == 0 and not list(unmarked.iterdir()),
          "timing log: a root without its marker gets no log", "found %r" % list(unmarked.iterdir()))
    code, out, _ = run_runner([crash], BENIGN, env=dict(env, **{SCRATCH_VAR: str(unmarked)}))
    check(decided(code, out) and not list(unmarked.iterdir()),
          "failure file: a root without its marker gets none", "found %r" % list(unmarked.iterdir()))
    for p in (log, rolled):
        if p.is_file():
            p.unlink()
    log.mkdir()
    code, out, err = run_runner([allow], BENIGN, env=env)
    check(code == 0 and not out.strip() and "timing log" in err and "was not written" in err,
          "timing log: a log it cannot write changes no verdict and says so",
          "exit=%s out=%r err=%r" % (code, out, err[-300:]))
    code, out, err = run_runner([allow, deny], BENIGN, env=env)
    check(decided(code, out), "timing log: a log it cannot write still lets a guard deny",
          "exit=%s err=%r" % (code, err[-300:]))
    code, out, err = run_runner([crash], BENIGN, env=env)
    check(decided(code, out) and [k.get("verdict") for k in failure_lines(root)] == ["crash"],
          "failure file: a timing log it cannot write still keeps the crash",
          "exit=%s kept=%r err=%r" % (code, failure_lines(root), err[-300:]))
    log.rmdir()
    failures_file.unlink(missing_ok=True)
    return root


def load_fails(root):
    """Building the record can fail too (`getloadavg` raises OSError when the kernel will not say):
    that raises from the runner's `finally`, so it must be caught like a failed write. In process,
    since no runner subprocess can be made to lose its load average."""
    import importlib.util
    import io
    spec = importlib.util.spec_from_file_location("_fail_closed_under_test", str(RUNNER))
    runner = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(runner)

    def no_load():
        raise OSError("getloadavg unavailable")
    saved_load, saved_err = runner.os.getloadavg, sys.__stderr__
    saved_env = os.environ.get(SCRATCH_VAR)
    os.environ[SCRATCH_VAR] = str(root)
    runner.os.getloadavg, sys.__stderr__ = no_load, io.StringIO()
    try:
        try:
            runner.log_times(BENIGN.encode("utf-8"), "allow", [], None)
            runner.log_times(BENIGN.encode("utf-8"), "crash", [], None)
            raised = None
        except Exception as exc:  # noqa: BLE001 - the case asserts it never escapes
            raised = exc
        said = sys.__stderr__.getvalue()
    finally:
        runner.os.getloadavg, sys.__stderr__ = saved_load, saved_err
        if saved_env is None:
            os.environ.pop(SCRATCH_VAR, None)
        else:
            os.environ[SCRATCH_VAR] = saved_env
    check(raised is None and "was not written" in said,
          "timing log: a record it cannot build raises nothing and says so",
          "raised=%r said=%r" % (raised, said))
    kept = failure_lines(root)
    check(len(kept) == 1 and kept[0].get("verdict") == "crash" and kept[0].get("load1") is None,
          "failure file: a load it cannot read still keeps the failure", "kept=%r" % kept)


def path_bin(tmp, name, python, newer):
    """A PATH dir where `python3` is python and, when given, python3.N is newer."""
    bindir = tmp / name
    shutil.rmtree(bindir, ignore_errors=True)
    bindir.mkdir()
    (bindir / "python3").symlink_to(python)
    if newer:
        (bindir / ("python3.%d" % version_of(newer)[1])).symlink_to(newer)
    return bindir


def interpreters():
    found = []
    for candidate in (sys.executable, "/usr/bin/python3", shutil.which("python3"),
                      "/opt/homebrew/bin/python3.10", "/opt/homebrew/bin/python3"):
        if candidate and os.path.isfile(candidate):
            if os.path.realpath(candidate) not in [os.path.realpath(p) for p in found]:
                found.append(candidate)
    return found


_VERSIONS = {}


def version_of(python):
    if python not in _VERSIONS:
        out = subprocess.run([python, "-c", "import sys; print(*sys.version_info[:3])"],
                             capture_output=True, text=True, timeout=60).stdout.split()
        _VERSIONS[python] = tuple(int(x) for x in out)
    return _VERSIONS[python]


def real_guards(tmp, python, newer):
    """The literal settings lines under a shell whose `python3` is `python`, a capable python3.N
    beside it as Homebrew or python.org put one."""
    bindir = path_bin(tmp, "bin", python, newer)
    root = tmp / "guard-scratch"
    env = marked_env(dict(os.environ, CLAUDE_PROJECT_DIR=str(REPO),
                          PATH="%s:/usr/bin:/bin" % bindir), root)
    tag ="%s (%s)" % (python, ".".join(map(str, version_of(python))))
    for stdin in HONEST:
        code, out, err = run_line(line(BASH_GUARDS), stdin, env)
        check(code == 0 and '"deny"' not in out, "under %s, honest %s: ALLOWED" % (
            tag, json.loads(stdin)["tool_input"]["command"]), "out=%r err=%r" % (out, err[-300:]))
    # A build command passes every guard and runs as written, at the session's own priority.
    code, out, err = run_line(line(BASH_GUARDS), payload("pnpm --version"), env)
    check(code == 0 and not out.strip(),
          "under %s, a build command: ALLOWED and left as written" % tag,
          "exit=%s out=%r err=%r" % (code, out, err[-300:]))
    for stdin in HONEST_FILE:
        code, out, err = run_line(line(FILE_GUARDS), stdin, env)
        check(code == 0 and '"deny"' not in out, "under %s, honest %s call: ALLOWED" % (
            tag, json.loads(stdin)["tool_name"]), "out=%r err=%r" % (out, err[-300:]))
    for label, stdin, guards in REFUSED:
        code, out, err = run_line(line(guards), stdin, env)
        check(decided(code, out) and "hook failed" not in err and "does not resolve" not in out,
              "under %s, %s: the guard's own DENY" % (tag, label),
              "exit=%s out=%r err=%r" % (code, out[-200:], err[-300:]))
    for guards in (BASH_GUARDS, FILE_GUARDS):
        code, out, err = run_line(line(guards), "[1]", env)
        check(decided(code, out), "under %s, a non-object payload to %s: blocked" % (
            tag, guards[0]), "exit=%s out=%r err=%r" % (code, out, err[-300:]))
    # A guard that raises on a NUL byte in the cwd: run by itself it exits 1 and so lets the
    # command run; under the runner it must deny, naming the guard. The guard alone runs under
    # `newer`, so the crash is that payload's, not an old Python's import.
    crashing = tmp / "crashing-guard" / "nul_crash_guard.py"
    shutil.rmtree(crashing.parent, ignore_errors=True)
    crashing.parent.mkdir()
    crashing.write_text(
        "import json, sys\n"
        "def main():\n"
        "    event = json.load(sys.stdin)\n"
        "    if '\\0' in event.get('cwd', ''):\n"
        "        raise ValueError('embedded null byte')\n"
        "    return 0\n"
        "if __name__ == '__main__':\n"
        "    sys.exit(main())\n", encoding="utf-8")
    crash = json.dumps({"hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": "/tmp/a\0b",
                        "tool_input": {"command": "cargo build", "run_in_background": True}})
    alone = subprocess.run([newer, "-B", str(crashing)],
                           input=crash, capture_output=True, text=True, env=env, timeout=60)
    check(alone.returncode not in (0, 2) and "ValueError" in alone.stderr,
          "under %s, the crash payload crashes the guard run by itself" % newer,
          "exit=%s out=%r err=%r" % (alone.returncode, alone.stdout, alone.stderr[-300:]))
    code, out, err = run_line(line([str(crashing)]), crash, env)
    reason = denial(code, out, err) or ""
    check(decided(code, out) and "nul_crash_guard.py hook failed" in reason
          and "ValueError" in reason,
          "under %s, a guard crashing under the runner: DENIES, naming it" % tag,
          "exit=%s out=%r err=%r" % (code, out, err[-300:]))
    # The non-object payload to the Bash guards crashes too. Both must land in this case's own root:
    # these lines in the machine's real log would read as real denies.
    crashes = [l for l in times_lines(root) if l.get("verdict") == "crash"]
    check(len(crashes) == 2 and failure_lines(root) == crashes,
          "under %s, the crash payloads log only to the suite's own root" % tag,
          "crashes=%r kept=%r" % (crashes, failure_lines(root)))
    # Python trusts cached bytecode by source size and whole-second time, so a same-size edit right
    # after a run would keep the old guard running, unseen. Old Pythons re-execute: both paths.
    fresh = tmp / "no-bytecode"
    shutil.rmtree(fresh, ignore_errors=True)
    fresh.mkdir()
    guard = fresh / "allow_guard.py"
    guard.write_text("def main():\n    return 0\n", encoding="utf-8")
    code, _, err = run_line(line([str(guard)]), BENIGN, env)
    check(code == 0 and not (fresh / "__pycache__").exists(),
          "under %s, a settings line saves no bytecode" % tag,
          "exit=%s found=%r err=%r" % (code, sorted(p.name for p in fresh.iterdir()), err[-300:]))


def no_capable_interpreter(tmp, python):
    bindir = path_bin(tmp, "old-bin", python, None)
    env = dict(os.environ, CLAUDE_PROJECT_DIR=str(REPO), PATH="%s:/usr/bin:/bin" % bindir)
    want = "%d.%d" % GUARD_PYTHON
    code, out, err = run_line(line(BASH_GUARDS), BENIGN, env)
    check(decided(code, out) and want in (denial(code, out, err) or ""),
          "under %s with no Python %s+ on PATH: DENIES by a decision, naming it" % (
        python, want), "exit=%s err=%r" % (code, err[-300:]))


def interpreter_missing(tmp):
    empty = tmp / "empty-bin"
    empty.mkdir(exist_ok=True)
    env = dict(os.environ, CLAUDE_PROJECT_DIR=str(REPO), PATH=str(empty))
    code, _, err = run_line(line(BASH_GUARDS), BENIGN, env)
    check(code == 2, "no python3 on PATH: DENIES", "exit=%s err=%r" % (code, err))


def main():
    tmp = Path(tempfile.mkdtemp(prefix="fail_closed_test_"))
    try:
        settings_wiring()
        synthetic(tmp)
        alerts(tmp)
        decision_unwritable()
        one_decision()
        alert_outside_timer(tmp)
        # Each waits out the real budget, in its own folders and scratch root, so they overlap.
        with ThreadPoolExecutor(max_workers=3) as pool:
            waits = [pool.submit(holding, case, tmp) for case in (timeouts, stalls, timing_log)]
        # Every case has run by now, so each one's checks print before the first error is raised.
        results, raised = [], None
        for wait in waits:
            result, held, exc = wait.result()
            for args in held:
                check(*args)
            results.append(result)
            if raised is None:
                raised = exc
        if raised is not None:
            raise raised
        # In process and on os.environ, so it runs alone, on the scratch root timing_log made.
        _, _, log_root = results
        load_fails(log_root)
        found = interpreters()
        newer = next((p for p in found if version_of(p)[:2] >= GUARD_PYTHON), None)
        if newer is None:
            print("SKIP  every interpreter case: no Python %d.%d+ here" % GUARD_PYTHON)
        else:
            for python in found:
                real_guards(tmp, python, newer)
                if version_of(python)[:2] < GUARD_PYTHON:
                    no_capable_interpreter(tmp, python)
            if all(version_of(p)[:2] >= GUARD_PYTHON for p in found):
                print("SKIP  old python3 on PATH: none older than %d.%d here" % GUARD_PYTHON)
        interpreter_missing(tmp)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    for f in failures:
        print(f)
    print("fail_closed: %d/%d passed" % (count - len(failures), count))
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
