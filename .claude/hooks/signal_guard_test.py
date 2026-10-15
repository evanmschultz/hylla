"""The guard must refuse every signal aimed at a Hylla app or its session daemon, by name and by a
live pid, however the command is spelled, and stay out of the way of signals to anything else.

Most cases judge a made-up process table, so nothing here depends on what this machine runs. The
live cases start a stand-in of their own, a copy of `sleep` named `hylla-sessions`, run the real
hook on its pid, and end it from Python; nothing of the developer's is signalled or read.
"""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import time
from pathlib import Path

HERE = Path(__file__).parent
GUARD = HERE / "signal_guard.py"
sys.path.insert(0, str(HERE))

import signal_guard  # noqa: E402

DAEMON = 4101
APP = 4102
DEV = 4103
TEST_APP = 4104
OLD_DAEMON = 4105
BOARD = 4106
OTHER = 5001

ROWS = [
    (DAEMON, "/Applications/Hylla.app/Contents/MacOS/hylla-sessions",
     "/Applications/Hylla.app/Contents/MacOS/hylla-sessions serve --socket /x/sessions.sock"),
    (APP, "/Applications/Hylla.app/Contents/MacOS/Hylla", "/Applications/Hylla.app/Contents/MacOS/Hylla"),
    (DEV, "/Applications/Hylla Dev.app/Contents/MacOS/Hylla Dev", "Hylla Dev"),
    (TEST_APP, "/Volumes/B/hylla-lanetest-x/Hylla Test x.app/Contents/MacOS/Hylla Test x",
     "Hylla Test x"),
    (OLD_DAEMON, "/Volumes/B/old/Contents/MacOS/hylla-app",
     "/Volumes/B/old/Contents/MacOS/hylla-app sessions-daemon serve --socket /x/s.sock"),
    (BOARD, "/usr/local/bin/hylla", "/usr/local/bin/hylla serve"),
    (OTHER, "/opt/homebrew/bin/node", "node server.js"),
    (5002, "/usr/bin/sleep", "sleep 100"),
]

DENIED = [
    f"kill {DAEMON}",
    f"kill -9 {DAEMON}",
    f"kill -TERM {APP}",
    f"kill -s KILL {DEV}",
    f"kill -- {TEST_APP}",
    f"kill {OLD_DAEMON}",
    f"kill {BOARD}",
    f"kill {OTHER} {DAEMON}",
    f"/bin/kill {DAEMON}",
    f"command kill {DAEMON}",
    f"env FOO=1 kill {DAEMON}",
    f"nohup kill {DAEMON}",
    f"timeout 5 kill {DAEMON}",
    f"sudo kill {DAEMON}",
    f"sh -c 'kill {DAEMON}'",
    f"bash -lc \"sleep 1; kill -9 {DAEMON}\"",
    f"eval kill {DAEMON}",
    f"echo hi && kill {DAEMON}",
    f"true; kill {DAEMON}",
    f"echo $(kill {DAEMON})",
    f"find /tmp -name x -exec kill {DAEMON} \\;",
    "kill -9 -1",
    "kill 0",
    "kill -- -4100",
    "pkill Hylla",
    "pkill -9 hylla",
    "pkill -f sessions-daemon",
    "pkill -f hylla-sessions",
    "pkill -f sess",
    "pkill -if HYLLA",
    "pkill -f .",
    "pkill -x 'Hylla Dev'",
    "pkill -v node",
    "pkill -f \"$X\"",
    "killall Hylla",
    "killall 'Hylla Dev'",
    "killall -9 hylla-sessions",
    "killall 'Hylla Test x'",
    "killall -m 'hyl.*'",
    "killall -c Hylla -9",
    "pgrep -f hylla-sessions | xargs kill",
    "pgrep Hylla | xargs -n1 kill -9",
    "kill $(pgrep -f sessions-daemon)",
    "kill `pgrep Hylla`",
    "kill $(pgrep -f sess)",
    "PID=$(cat /x/hylla.pid); kill $PID",
    "launchctl kill SIGTERM gui/501/app.hylla",
    "launchctl stop app.hylla.sessions",
    "launchctl bootout gui/501/io.hylla.app",
    "osascript -e 'quit app \"Hylla\"'",
    "osascript -e 'tell application \"Hylla Dev\" to quit'",
]

ALLOWED = [
    f"kill {OTHER}",
    f"kill -9 {OTHER} 5002",
    "kill %1",
    "kill -l",
    "kill $PID",
    "pkill node",
    "pkill -f 'cargo nextest'",
    "pkill -x sleep",
    "killall node",
    "killall -m '^cargo$'",
    "pgrep -f hylla-sessions",
    "ps -axo pid,comm | rg hylla-sessions",
    "rg -n 'pkill hylla' .claude",
    "rg -n kill crates/hylla-sessions",
    "git commit -m 'never kill hylla'",
    "echo kill 4101",
    "launchctl list | rg hylla",
    "launchctl kill SIGTERM gui/501/com.apple.Finder",
    "osascript -e 'quit app \"Notes\"'",
    "cargo nextest run -p hylla-sessions -E 'test(kill)'",
    "python3 -B .claude/tools/lanes.py release sessiond",
]


def judge(command: str) -> str:
    return "deny" if signal_guard.refusal(command, ROWS) else "allow"


def run_hook(command: str, tool: str = "Bash") -> str:
    """The real hook as Claude Code runs it, on this machine's real process table."""
    event = {"tool_name": tool, "tool_input": {"command": command}}
    run = subprocess.run([sys.executable, "-B", str(GUARD)], input=json.dumps(event),
                         capture_output=True, text=True, timeout=60)
    if run.returncode != 0:
        return f"error (exit {run.returncode}: {run.stderr.strip()[-200:]})"
    if not run.stdout.strip():
        return "allow"
    decision = json.loads(run.stdout)["hookSpecificOutput"]
    if decision.get("permissionDecision") != "deny" or not decision.get("permissionDecisionReason"):
        return f"error (not a deny with a reason: {run.stdout.strip()[:200]})"
    return "deny"


def stand_in(dir_: Path, name: str) -> subprocess.Popen:
    """A process of the test's own, listed under `name`: a program compiled here, since macOS
    kills a copy of a system binary and lists a script under its interpreter."""
    source = dir_ / "wait.c"
    source.write_text("#include <unistd.h>\nint main(void) { for (;;) pause(); }\n")
    exe = dir_ / name
    if not exe.exists():
        subprocess.run(["cc", "-o", str(exe), str(source)], check=True, timeout=120)
    proc = subprocess.Popen([str(exe)])
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        comm = subprocess.run(["ps", "-o", "comm=", "-p", str(proc.pid)], capture_output=True,
                              text=True).stdout.strip()
        # macOS lists the program's path, Linux its bare name.
        if comm == name or comm.endswith("/" + name):
            return proc
        time.sleep(0.05)
    proc.kill()
    raise RuntimeError(f"the stand-in {name} never showed in ps")


def live_cases(failures: list[str]) -> int:
    with tempfile.TemporaryDirectory(prefix="sg") as tmp:
        daemon = stand_in(Path(tmp), "hylla-sessions")
        plain = stand_in(Path(tmp), "plain-sleeper")
        try:
            cases = [
                (f"kill {daemon.pid}", "deny"),
                (f"kill -9 {daemon.pid}", "deny"),
                (f"sh -c 'kill {daemon.pid}'", "deny"),
                (f"kill {plain.pid}", "allow"),
                ("ls -la", "allow"),
            ]
            for command, want in cases:
                got = run_hook(command)
                if got != want:
                    failures.append(f"live: {command!r} should {want.upper()} -> {got}")
            # Another tool's call is not this guard's.
            got = run_hook(f"kill {daemon.pid}", tool="Read")
            if got != "allow":
                failures.append(f"live: a non-Bash call should pass -> {got}")
            if daemon.poll() is not None:
                failures.append("live: the protected stand-in died during the checks")
        finally:
            for proc in (daemon, plain):
                proc.kill()
                proc.wait()
    return 7


def main() -> int:
    failures: list[str] = []
    for command in DENIED:
        if judge(command) != "deny":
            failures.append(f"should DENY: {command!r}")
    for command in ALLOWED:
        if judge(command) != "allow":
            failures.append(f"should ALLOW: {command!r} ({signal_guard.refusal(command, ROWS)})")
    said = signal_guard.refusal(f"kill {DAEMON}", ROWS) or ""
    if "stable_install.py" not in said or "lanes.py" not in said:
        failures.append(f"the refusal should name what to do instead: {said!r}")
    live = live_cases(failures)
    for line in failures:
        print(line)
    print(f"signal_guard: {len(DENIED) + len(ALLOWED) + live} cases, {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
