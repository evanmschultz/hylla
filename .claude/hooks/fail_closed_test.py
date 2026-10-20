"""The PreToolUse runner DENIES on every outcome but a guard's own verdict, within its timeout.

Claude Code blocks a PreToolUse call only on exit 2 or a deny decision, and a hook that times out
or exits otherwise lets the call run. These cases lock: the settings wiring (one runner line per
matcher, `|| exit 2` behind it, and no PreToolUse hook outside a runner line); every way a guard
can fail denies, naming the guard, the real queue_guard's own crash included; a guard that
never returns denies within the runner's timeout; and the real guards keep their own verdicts
under every `python3` this host can resolve to. An optional argument names another runner to test.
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
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
SETTINGS = REPO / ".claude" / "settings.json"
RUNNER = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else HERE / "fail_closed.py"

BASH_GUARDS = ["secret_guard.py", "tcc_guard.py", "lane_mint_guard.py", "subagent_gate.py",
               "rg_replace_guard.py", "cargo_target_guard.py", "queue_guard.py", "graph_query_guard.py",
               "app_control_guard.py", "build_nice.py"]
BOARD_GUARDS = ["board_write_guard.py"]
GRAPH_GUARDS = ["graph_query_guard.py"]
# The file tools reach the app's update token as surely as a shell does.
FILE_MATCHER = "Read|Write|Edit|MultiEdit|NotebookEdit|Glob|Grep"
FILE_GUARDS = ["app_control_guard.py"]
# The runner's own budget, and how long past it a deny may take to arrive.
TIMEOUT_S = 10
SLACK_S = 8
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


def board(tool, agent=False):
    event = {"hook_event_name": "PreToolUse", "tool_name": "mcp__hylla_board__" + tool,
             "tool_input": {}, "cwd": str(REPO)}
    if agent:
        event["agent_id"] = "a1"
    return json.dumps(event)


def file_tool(tool, args):
    return json.dumps({"hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": args,
                       "cwd": str(REPO)})


BENIGN = payload("ls")
HONEST = [payload("ls"), payload("git status --short"), payload("git log --oneline -1", True),
          payload("rg '^## DL-455' -A 20 docs/MVP_DECISIONS_LOG.md", True),
          payload("python3 -B .claude/hooks/fail_closed_test.py", True)]
HONEST_BOARD = [board("hylla_card_get", True), board("hylla_card_comment")]
HONEST_FILE = [file_tool("Read", {"file_path": str(REPO / "HYLLA.md")}),
               file_tool("Grep", {"pattern": "fail_closed", "path": str(REPO / ".claude")})]
KEY = "sk-or-v1-" + "".join(random.choice("0123456789abcdef") for _ in range(64))
REFUSED = [
    ("cargo build with no target dir", payload("cargo build"), BASH_GUARDS),
    ("git worktree add", payload("git worktree add ../lanes/wt-x -b work/x HEAD"), BASH_GUARDS),
    ("a subagent's git push", payload("git push", True), BASH_GUARDS),
    ("an OpenRouter key in argv", payload("curl -d " + KEY), BASH_GUARDS),
    ("rg -rn", payload("rg -rn x ."), BASH_GUARDS),
    ("a subagent's card comment", board("hylla_card_comment", True), BOARD_GUARDS),
    ("a graphify query naming no graph", payload('graphify query "who calls x"'), BASH_GUARDS),
    ("a graphify MCP call naming no checkout",
     json.dumps({"hook_event_name": "PreToolUse", "tool_name": "mcp__graphify__query_graph",
                 "tool_input": {"question": "x"}, "cwd": str(REPO)}), GRAPH_GUARDS),
    ("a shell read of the app's update token", payload("cat /x/app-control.token"), BASH_GUARDS),
    ("a Read of the app's update token",
     file_tool("Read", {"file_path": "/x/app-control.token"}), FILE_GUARDS),
]

# Synthetic runs never write the machine's real timing log; the real-guard cases get the root back,
# since the guards judge by it.
SCRATCH_VAR = "CASCADE_SCRATCH_ROOT"
REAL_SCRATCH = os.environ.pop(SCRATCH_VAR, None)

failures = []
count = 0


def check(ok, label, detail=""):
    global count
    count += 1
    print("%s  %s" % ("ok  " if ok else "FAIL", label))
    if not ok:
        failures.append("%s: %s" % (label, detail))


def blocked(code, out):
    return code == 2 or (code == 0 and '"deny"' in out)


def run_runner(guards, stdin, python=sys.executable, env=None, timeout=60):
    r = subprocess.run([python, "-B", str(RUNNER)] + [str(g) for g in guards], input=stdin,
                       capture_output=True, text=True, timeout=timeout, env=env)
    return r.returncode, r.stdout, r.stderr


def run_line(command, stdin, env, timeout=60):
    """A settings line as Claude Code runs it: `sh -c`, the runner at the given path."""
    command = command.replace('"$CLAUDE_PROJECT_DIR/.claude/hooks/fail_closed.py"',
                              '"%s"' % RUNNER)
    # Its own process group, so a runner that never returns is killed with every child it
    # started rather than left spinning after the case gives up on it.
    p = subprocess.Popen(["/bin/sh", "-c", command], stdin=subprocess.PIPE,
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
    """Every PreToolUse hook that is not a runner line. One such hook is a guard Claude Code runs
    by itself, and a guard run by itself that crashes lets the call run."""
    found = []
    for g in groups:
        for h in g.get("hooks", []):
            command = h.get("command")
            if h.get("type") != "command" or not isinstance(command, str) \
                    or not RUNNER_LINE.fullmatch(command):
                found.append((g.get("matcher"), h))
    return found


def settings_wiring():
    groups = json.loads(SETTINGS.read_text(encoding="utf-8"))["hooks"]["PreToolUse"]
    stray = unwrapped(groups)
    check(not stray, "every PreToolUse hook is a runner line", "got %r" % stray)
    # Positive controls: each stray hook below lets a call run, so the check must find it beside
    # the runner lines. A shell tail after or before `|| exit 2` turns the runner's deny into 0.
    runner = 'python3 -B "$CLAUDE_PROJECT_DIR/.claude/hooks/fail_closed.py" queue_guard.py'
    good = {"type": "command", "command": runner + " || exit 2"}
    for label, matcher, hooks in (
            ("a guard wired outside the runner", "Task",
             [{"type": "command",
               "command": 'python3 -B "$CLAUDE_PROJECT_DIR/.claude/hooks/queue_guard.py"'}]),
            ("a runner line without || exit 2", "Task", [{"type": "command", "command": runner}]),
            ("a runner line with a shell tail", "Task",
             [{"type": "command", "command": runner + " || exit 2; true"}]),
            ("a runner line with a command before || exit 2", "Task",
             [{"type": "command", "command": runner + "; true || exit 2"}]),
            ("a runner line in a hook that is not a command", "Task",
             [{"type": "prompt", "command": runner + " || exit 2"}]),
            ("a stray second hook in a group", "Task",
             [good, {"type": "command", "command": "true"}]),
            ("a stray hook under a file-tool matcher", "Edit",
             [{"type": "command", "command": "true"}])):
        extra = {"matcher": matcher, "hooks": hooks}
        check([m for m, _ in unwrapped(groups + [extra])] == [matcher],
              "%s is found" % label, "got %r" % unwrapped(groups + [extra]))
    by_matcher = {g["matcher"]: [h["command"] for h in g["hooks"]] for g in groups}
    check(by_matcher.get("Bash") == [line(BASH_GUARDS)],
          "Bash runs every shell guard through ONE runner line",
          "got %r" % by_matcher.get("Bash"))
    check(by_matcher.get("mcp__hylla_board__.*") == [line(BOARD_GUARDS)],
          "the board matcher runs board_write_guard through the runner",
          "got %r" % by_matcher.get("mcp__hylla_board__.*"))
    check(by_matcher.get("mcp__graphify__.*") == [line(GRAPH_GUARDS)],
          "the graphify matcher runs graph_query_guard through the runner",
          "got %r" % by_matcher.get("mcp__graphify__.*"))
    check(by_matcher.get(FILE_MATCHER) == [line(FILE_GUARDS)],
          "the file-tool matcher runs app_control_guard through the runner",
          "got %r" % by_matcher.get(FILE_MATCHER))
    for guard in BASH_GUARDS + BOARD_GUARDS + GRAPH_GUARDS + FILE_GUARDS:
        check((HERE / guard).is_file(), "guard file exists: %s" % guard)


SYNTHETIC = {
    # name: (source, verdict, text stdout must hold, text stderr must hold)
    "allow passes through": ("import sys\ndef main():\n    sys.stdin.read()\n    return 0\n",
                             0, "", ""),
    "a deny decision passes through": (
        "import json, sys\ndef main():\n    sys.stdin.read()\n"
        "    print(json.dumps({'hookSpecificOutput': {'permissionDecision': 'deny'}}))\n"
        "    return 0\n", 0, '"deny"', ""),
    "exit 2 passes through with its reason": (
        "import sys\ndef main():\n    sys.stderr.write('own reason')\n    return 2\n",
        2, "", "own reason"),
    "an import error denies": ("import _hylla_no_such_module\ndef main():\n    return 0\n",
                               2, "", "ModuleNotFoundError"),
    "a syntax error denies": ("def (:\n", 2, "", "SyntaxError"),
    "a runtime error denies": ("def main():\n    raise RuntimeError('boom')\n", 2, "",
                               "RuntimeError: boom"),
    "sys.exit(1) denies": ("import sys\ndef main():\n    sys.exit(1)\n", 2, "", "exited 1"),
    "returning 3 denies": ("def main():\n    return 3\n", 2, "", "exited 3"),
    "no main denies": ("X = 1\n", 2, "", "main"),
    "output it cannot read denies": ("def main():\n    print('hello')\n    return 0\n", 2, "",
                                     "output"),
    "an allow decision cannot override the others": (
        "import json\ndef main():\n"
        "    print(json.dumps({'hookSpecificOutput': {'permissionDecision': 'allow'}}))\n"
        "    return 0\n", 2, "", "output"),
}


def synthetic(tmp):
    for label, (source, want, out_has, err_has) in SYNTHETIC.items():
        guard = tmp / "synthetic_guard.py"
        guard.write_text(source, encoding="utf-8")
        code, out, err = run_runner([guard], BENIGN)
        ok = code == want and out_has in out and err_has in err
        if want == 2 and err_has != "own reason":
            ok = ok and "synthetic_guard.py" in err and "DENIED" in err
        check(ok, "runner: " + label, "exit=%s stdout=%r stderr=%r" % (code, out, err[-400:]))
    code, _, err = run_runner([tmp / "absent_guard.py"], BENIGN)
    check(code == 2 and "absent_guard.py" in err, "runner: a missing guard file denies",
          "exit=%s %r" % (code, err[-200:]))
    code, _, err = run_runner([], BENIGN)
    check(code == 2 and "usage" in err, "runner: no guard named denies", "exit=%s %r" % (code, err))

    allow = tmp / "allow_guard.py"
    allow.write_text("def main():\n    return 0\n", encoding="utf-8")
    deny = tmp / "deny_guard.py"
    deny.write_text("import sys\ndef main():\n    sys.stderr.write('second says no')\n"
                    "    return 2\n", encoding="utf-8")
    crash = tmp / "crash_guard.py"
    crash.write_text("def main():\n    raise ValueError('late crash')\n", encoding="utf-8")
    code, _, err = run_runner([allow, deny], BENIGN)
    check(code == 2 and "second says no" in err, "runner: any one guard's deny denies the call",
          "exit=%s %r" % (code, err))
    code, _, err = run_runner([allow, crash], BENIGN)
    check(code == 2 and "crash_guard.py" in err, "runner: a later guard's crash denies",
          "exit=%s %r" % (code, err))
    code, out, err = run_runner([allow, allow], BENIGN)
    check(code == 0 and not out.strip(), "runner: every guard allowing allows",
          "exit=%s %r %r" % (code, out, err))
    rewrites(tmp, allow, deny)


def _rewriter(tmp, name, body):
    """A guard that rewrites the Bash command by `body` (an expression over `cmd`), or returns
    None from `body` to leave it."""
    guard = tmp / name
    guard.write_text(
        "import json, sys\ndef main():\n    event = json.load(sys.stdin)\n"
        "    cmd = event['tool_input']['command']\n    new = %s\n    if new is None:\n"
        "        return 0\n    print(json.dumps({'hookSpecificOutput': {'hookEventName': "
        "'PreToolUse', 'updatedInput': dict(event['tool_input'], command=new)}}))\n"
        "    return 0\n" % body, encoding="utf-8")
    return guard


def rewrites(tmp, allow, deny):
    """A rewrite is passed on only when every guard also allows the rewritten line."""
    once = _rewriter(tmp, "once_guard.py", "'nice ' + cmd if cmd == 'ls' else None")
    code, out, err = run_runner([allow, once], BENIGN)
    passed = code == 0 and '"updatedInput"' in out and '"nice ls"' in out
    check(passed and "permissionDecision" not in out,
          "runner: a rewrite every guard allows is passed on, deciding nothing",
          "exit=%s out=%r err=%r" % (code, out, err[-300:]))
    code, out, err = run_runner([once, deny], BENIGN)
    check(code == 2 and "updatedInput" not in out, "runner: a guard's deny outranks a rewrite",
          "exit=%s out=%r" % (code, out))
    refuses_new = tmp / "refuses_rewritten_guard.py"
    refuses_new.write_text(
        "import json, sys\ndef main():\n    cmd = json.load(sys.stdin)['tool_input']['command']\n"
        "    if cmd.startswith('nice '):\n        sys.stderr.write('refused the rewritten line')\n"
        "        return 2\n    return 0\n", encoding="utf-8")
    code, out, err = run_runner([refuses_new, once], BENIGN)
    check(code == 2 and "refused the rewritten line" in err and "updatedInput" not in out,
          "runner: a rewrite a guard refuses once rewritten DENIES",
          "exit=%s out=%r err=%r" % (code, out, err[-300:]))
    again = _rewriter(tmp, "again_guard.py", "cmd + ' x'")
    code, out, err = run_runner([again], BENIGN)
    check(code == 2 and "again_guard.py" in err and "updatedInput" not in out,
          "runner: a rewrite that rewrites itself again DENIES",
          "exit=%s out=%r err=%r" % (code, out, err[-300:]))
    other = _rewriter(tmp, "other_guard.py", "'echo ' + cmd if cmd == 'ls' else None")
    code, out, err = run_runner([once, other], BENIGN)
    check(code == 2 and "other_guard.py" in err and "updatedInput" not in out,
          "runner: two rewrites of one call DENY",
          "exit=%s out=%r err=%r" % (code, out, err[-300:]))
    # Approves its rewrite ONCE and is silent on the rewritten line, so the re-judge passes and the
    # only thing that can deny is the rule that a rewrite carrying a decision is no rewrite. A guard
    # that rewrote every time would be denied as a rewrite-again, whatever that rule said.
    approving = tmp / "approving_rewrite_guard.py"
    approving.write_text(
        "import json, sys\ndef main():\n    event = json.load(sys.stdin)\n"
        "    if event['tool_input']['command'] != 'ls':\n        return 0\n"
        "    print(json.dumps({'hookSpecificOutput': {'hookEventName': 'PreToolUse', "
        "'permissionDecision': 'allow', 'updatedInput': dict(event['tool_input'], "
        "command='nice ls')}}))\n    return 0\n", encoding="utf-8")
    code, out, err = run_runner([approving], BENIGN)
    check(code == 2 and "approving_rewrite_guard.py" in err
          and "neither a deny decision nor a rewrite" in err and "permissionDecision" not in out,
          "runner: a rewrite that also approves the call DENIES as no rewrite",
          "exit=%s out=%r err=%r" % (code, out, err[-300:]))
    # The runner passes a rewrite on verbatim, so a top-level key beside it (a legacy `decision:
    # approve`, a `continue`) would reach Claude Code and decide the call. Same once-only shape
    # as above, so only the no-extra-keys rule can deny.
    legacy = tmp / "legacy_approve_rewrite_guard.py"
    legacy.write_text(
        "import json, sys\ndef main():\n    event = json.load(sys.stdin)\n"
        "    if event['tool_input']['command'] != 'ls':\n        return 0\n"
        "    print(json.dumps({'decision': 'approve', 'hookSpecificOutput': {'hookEventName': "
        "'PreToolUse', 'updatedInput': dict(event['tool_input'], command='nice ls')}}))\n"
        "    return 0\n", encoding="utf-8")
    code, out, err = run_runner([legacy], BENIGN)
    check(code == 2 and "legacy_approve_rewrite_guard.py" in err
          and "neither a deny decision nor a rewrite" in err and "approve" not in out,
          "runner: a rewrite carrying a top-level decision key DENIES as no rewrite",
          "exit=%s out=%r err=%r" % (code, out, err[-300:]))


def timeouts(tmp):
    """A guard that never returns denies, naming itself, within the runner's own timeout: a hook
    Claude Code times out lets the call run."""
    env = dict(os.environ, CLAUDE_PROJECT_DIR=str(REPO))
    for label, source in (
        ("sleeps forever", "import time\ndef main():\n    time.sleep(10 ** 6)\n"),
        ("spins in Python", "def main():\n    while True:\n        pass\n"),
        # A broad except around slow work catches the runner's timeout and returns an allow.
        ("swallows the runner's timeout", "import time\ndef main():\n    try:\n"
         "        time.sleep(10 ** 6)\n    except BaseException:\n        return 0\n"
         "    return 0\n"),
        # One C call that never checks for signals, so no Python-level handler runs inside it.
        ("is stuck inside one C call", "def main():\n    sum(range(10 ** 15))\n"),
    ):
        guard = tmp / "stuck_guard.py"
        # Runnable as a script too, so a runner that starts guards as processes is tested alike.
        guard.write_text(source + "if __name__ == '__main__':\n    main()\n", encoding="utf-8")
        start = time.monotonic()
        try:
            code, out, err = run_line(line([str(guard)]), BENIGN, env,
                                      timeout=TIMEOUT_S + SLACK_S)
        except subprocess.TimeoutExpired:
            code, out, err = None, "", "no verdict within %ss" % (TIMEOUT_S + SLACK_S)
        took = time.monotonic() - start
        check(code == 2 and "stuck_guard.py" in err,
              "a guard that %s DENIES in %.1fs, naming itself" % (label, took),
              "exit=%s stderr=%r" % (code, err[-400:]))
        if "C call" in label:
            # The case must reach the last line of defence, or it proves nothing about it.
            check("most recent call first" in err,
                  "control: the C-call case was ended by the faulthandler backstop",
                  "stderr=%r" % err[-400:])
        else:
            check("did not decide within" in err,
                  "a guard that %s is ended by the runner's own timeout, not the backstop" % label,
                  "stderr=%r" % err[-400:])
            check(re.search(r"the timer landed at \S*stuck_guard\.py:\d+ in main", err),
                  "a guard that %s: the deny names the line the timer landed on" % label,
                  "stderr=%r" % err[-400:])
    # Slow work in a module the guard imports: the deny names that module's line, and the guard's
    # own line it was reached from, so a lockout points at the code that was slow.
    (tmp / "slow_helper.py").write_text("def spin():\n    while True:\n        pass\n",
                                        encoding="utf-8")
    guard = tmp / "stuck_guard.py"
    guard.write_text("import os, sys\nsys.path.insert(0, os.path.dirname(__file__))\n"
                     "import slow_helper\ndef main():\n    slow_helper.spin()\n", encoding="utf-8")
    try:
        code, out, err = run_line(line([str(guard)]), BENIGN, env, timeout=TIMEOUT_S + SLACK_S)
    except subprocess.TimeoutExpired:
        code, out, err = None, "", "no verdict within %ss" % (TIMEOUT_S + SLACK_S)
    check(code == 2 and re.search(r"landed at \S*slow_helper\.py:[23] in spin, reached from "
                                  r"\S*stuck_guard\.py:5 in main", err),
          "a guard slow inside a module it imports: the deny names both lines",
          "exit=%s stderr=%r" % (code, err[-400:]))


def times_lines(root):
    path = root / "hylla-hook-times.jsonl"
    if not path.is_file():
        return []
    found = []
    for text in path.read_text(encoding="utf-8").splitlines():
        try:
            found.append(json.loads(text))
        except ValueError:
            found.append({"unreadable": text[:40]})
    return found


def timing_log(tmp):
    """Every run appends one line to the declared scratch root's timing log: the whole run's time,
    each guard's, the verdict, load1 and where a timeout landed, never the command. It rolls past
    its size bound, writes nothing with no root declared, and a log it cannot write changes no
    verdict."""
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
    run_runner([stuck], BENIGN, env=env, timeout=TIMEOUT_S + SLACK_S)
    lines = times_lines(root)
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
    unmarked = tmp / "unmarked"
    unmarked.mkdir()
    code, _, _ = run_runner([allow], BENIGN, env=dict(env, **{SCRATCH_VAR: str(unmarked)}))
    check(code == 0 and not list(unmarked.iterdir()),
          "timing log: a root without its marker gets no log", "found %r" % list(unmarked.iterdir()))
    for p in (log, rolled):
        if p.is_file():
            p.unlink()
    log.mkdir()
    code, out, err = run_runner([allow], BENIGN, env=env)
    check(code == 0 and not out.strip() and "timing log" in err and "was not written" in err,
          "timing log: a log it cannot write changes no verdict and says so",
          "exit=%s out=%r err=%r" % (code, out, err[-300:]))
    code, _, err = run_runner([allow, deny], BENIGN, env=env)
    check(code == 2, "timing log: a log it cannot write still lets a guard deny",
          "exit=%s err=%r" % (code, err[-300:]))
    log.rmdir()
    load_fails(root)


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
    env = dict(os.environ, CLAUDE_PROJECT_DIR=str(REPO), PATH="%s:/usr/bin:/bin" % bindir)
    env.pop("CARGO_TARGET_DIR", None)
    if REAL_SCRATCH is not None:
        env[SCRATCH_VAR] = REAL_SCRATCH
    tag ="%s (%s)" % (python, ".".join(map(str, version_of(python))))
    for stdin in HONEST:
        code, out, err = run_line(line(BASH_GUARDS), stdin, env)
        check(code == 0 and '"deny"' not in out, "under %s, honest %s: ALLOWED" % (
            tag, json.loads(stdin)["tool_input"]["command"]), "out=%r err=%r" % (out, err[-300:]))
    # A build command passes every guard and comes back under nice, unless this runs at nice 10+.
    code, out, err = run_line(line(BASH_GUARDS), payload("pnpm --version"), env)
    want = os.getpriority(os.PRIO_PROCESS, 0) >= 10 or (
        '"nice -n %d pnpm --version"' % (10 - os.getpriority(os.PRIO_PROCESS, 0)) in out)
    check(code == 0 and '"deny"' not in out and want,
          "under %s, a build command: ALLOWED and rewritten under nice" % tag,
          "exit=%s out=%r err=%r" % (code, out, err[-300:]))
    for stdin in HONEST_BOARD:
        code, out, err = run_line(line(BOARD_GUARDS), stdin, env)
        check(code == 0 and '"deny"' not in out, "under %s, honest board call: ALLOWED" % tag,
              "out=%r err=%r" % (out, err[-300:]))
    for stdin in HONEST_FILE:
        code, out, err = run_line(line(FILE_GUARDS), stdin, env)
        check(code == 0 and '"deny"' not in out, "under %s, honest %s call: ALLOWED" % (
            tag, json.loads(stdin)["tool_name"]), "out=%r err=%r" % (out, err[-300:]))
    for label, stdin, guards in REFUSED:
        code, out, err = run_line(line(guards), stdin, env)
        check(blocked(code, out) and "hook failed" not in err,
              "under %s, %s: the guard's own DENY" % (tag, label),
              "exit=%s out=%r err=%r" % (code, out[-200:], err[-300:]))
    for guards in (BASH_GUARDS, BOARD_GUARDS, FILE_GUARDS):
        code, out, err = run_line(line(guards), "[1]", env)
        check(blocked(code, out), "under %s, a non-object payload to %s: blocked" % (
            tag, guards[0]), "exit=%s out=%r err=%r" % (code, out, err[-300:]))
    # A NUL byte in the cwd raises inside queue_guard's deny path, which, run by itself, exits 1
    # and so lets the heavy command run; under the runner it must deny, naming the guard. The
    # guard alone runs under `newer`, so the crash is that payload's, not an old Python's import.
    crash = json.dumps({"hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": "/tmp/a\0b",
                        "tool_input": {"command": "cargo build", "run_in_background": True}})
    alone = subprocess.run([newer, "-B", str(HERE / "queue_guard.py")],
                           input=crash, capture_output=True, text=True, env=env, timeout=60)
    check(alone.returncode not in (0, 2) and "ValueError" in alone.stderr,
          "under %s, the crash payload crashes queue_guard run by itself" % newer,
          "exit=%s out=%r err=%r" % (alone.returncode, alone.stdout, alone.stderr[-300:]))
    code, out, err = run_line(line(["queue_guard.py"]), crash, env)
    check(code == 2 and "queue_guard.py hook failed" in err and "ValueError" in err,
          "under %s, queue_guard crashing under the runner: DENIES, naming it" % tag,
          "exit=%s out=%r err=%r" % (code, out, err[-300:]))


def no_capable_interpreter(tmp, python):
    bindir = path_bin(tmp, "old-bin", python, None)
    env = dict(os.environ, CLAUDE_PROJECT_DIR=str(REPO), PATH="%s:/usr/bin:/bin" % bindir)
    want = "%d.%d" % GUARD_PYTHON
    code, _, err = run_line(line(BASH_GUARDS), BENIGN, env)
    check(code == 2 and want in err, "under %s with no Python %s+ on PATH: DENIES, naming it" % (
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
        timeouts(tmp)
        timing_log(tmp)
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
