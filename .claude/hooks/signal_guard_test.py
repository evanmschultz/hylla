"""The guard must refuse every signal aimed at a Hylla app or its session daemon, by name and by a
live pid, however the command is spelled, and stay out of the way of signals to anything else.

Most cases judge a made-up process table, so nothing here depends on what this machine runs. The
live cases start a stand-in of their own, a copy of `sleep` named `hylla-sessions`, run the real
hook on its pid, and end it from Python; nothing of the developer's is signalled or read.
"""

from __future__ import annotations

import json
import os
import re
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
CORE = 4107
OTHER = 5001

ROWS = [
    (DAEMON, "/Applications/Hylla.app/Contents/MacOS/hylla-sessions",
     "/Applications/Hylla.app/Contents/MacOS/hylla-sessions serve --socket /x/sessions.sock"),
    (APP, "/Applications/Hylla.app/Contents/MacOS/Hylla",
     "/Applications/Hylla.app/Contents/MacOS/Hylla"),
    (DEV, "/Applications/Hylla Dev.app/Contents/MacOS/Hylla Dev", "Hylla Dev"),
    (TEST_APP, "/Volumes/B/hylla-lanetest-x/Hylla Test x.app/Contents/MacOS/Hylla Test x",
     "Hylla Test x"),
    (OLD_DAEMON, "/Volumes/B/old/Contents/MacOS/hylla-app",
     "/Volumes/B/old/Contents/MacOS/hylla-app sessions-daemon serve --socket /x/s.sock"),
    (BOARD, "/usr/local/bin/hylla", "/usr/local/bin/hylla serve"),
    (CORE, "/Applications/Hylla.app/Contents/MacOS/hylla-core",
     "/Applications/Hylla.app/Contents/MacOS/hylla-core serve --socket /x/core.sock"),
    (OTHER, "/opt/homebrew/bin/node", "node server.js"),
    (5002, "/usr/bin/sleep", "sleep 100"),
]

DENIED = [
    '[[ a ]] || "$x"',
    f'[[ -z "$(kill {DAEMON})" ]]',
    f"kill {DAEMON}",
    f"kill -9 {DAEMON}",
    f"kill -TERM {APP}",
    f"kill -s KILL {DEV}",
    f"kill -- {TEST_APP}",
    f"kill {OLD_DAEMON}",
    f"kill {BOARD}",
    f"kill {CORE}",
    f"kill -9 {CORE}",
    "pkill -f hylla-core",
    "pkill -f core.sock",
    "killall -9 hylla-core",
    "pgrep -f hylla-core | xargs kill",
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
    # A subshell's parentheses, with and without spaces.
    f"(kill {DAEMON})",
    f"( kill -9 {DAEMON} )",
    f"echo a; (kill {APP}); echo b",
    f"f() {{ kill {DAEMON}; }}; f",
    # A pid this cannot read while a Hylla process runs: it may be one.
    "kill $PID",
    f"echo {DAEMON} | xargs kill",
    f"P={DAEMON}; kill $P",
    f"for p in {DAEMON}; do kill $p; done",
    f"kill $(echo {DAEMON})",
    f"kill `echo {DAEMON}`",
    f"kill \"${{P}}\"",
    "K=kill; $K 4101",
    "$(echo kill) 4101",
    "launchctl kill SIGTERM gui/501/app.hylla",
    "launchctl stop app.hylla.sessions",
    "launchctl bootout gui/501/io.hylla.app",
    "osascript -e 'quit app \"Hylla\"'",
    "osascript -e 'tell application \"Hylla Dev\" to quit'",
    # Quoting and escapes the shell removes before it runs the word.
    f"ki''ll {DAEMON}",
    f"ki\"\"ll {DAEMON}",
    f"k\\ill {DAEMON}",
    f"$'\\x6bill' {DAEMON}",
    f"$'\\153ill' {DAEMON}",
    f"$'\\u006bill' {DAEMON}",
    "pk''ill Hylla",
    "p\\kill -f sessions-daemon",
    "kill''all Hylla",
    f"/bin/ki''ll -9 {DAEMON}",
    # Text handed to another shell or launcher while a Hylla process runs.
    f"bash -c -- 'kill {DAEMON}'",
    f"bash --norc -c 'kill {DAEMON}'",
    f"bash -x -c 'kill {DAEMON}'",
    f"bash -o pipefail -c 'kill {DAEMON}'",
    f"zsh -fc 'kill {DAEMON}'",
    f"bash -c 'k\"\"ill {DAEMON}'",
    f"sh -c \"$'\\x6bill' {DAEMON}\"",
    f"bash -s <<< 'kill {DAEMON}'",
    f"bash <<< 'kill {DAEMON}'",
    f"echo 'kill {DAEMON}' | bash",
    f"echo 'kill {DAEMON}' | sh -s",
    f"printf 'kill %s' {DAEMON} | zsh",
    f"echo 'kill {DAEMON}' | /bin/sh",
    f"echo 'kill {DAEMON}' | env bash",
    f"bash -c 'kill {OTHER}'",
    f"eval 'ki''ll {DAEMON}'",
    f"eval \"kill 41\"\"01\"",
    f"trap 'kill {DAEMON}' EXIT",
    f"coproc kill {DAEMON}",
    f"coproc X {{ kill {DAEMON}; }}",
    f"repeat 1 kill {DAEMON}",
    f"env -S 'kill {DAEMON}'",
    f"env --split-string='kill {DAEMON}'",
    f"env -iS 'kill {DAEMON}'",
    f"watch -n1 kill {DAEMON}",
    f"watch 'kill {DAEMON}'",
    f"parallel kill ::: {DAEMON}",
    f"script -q /dev/null kill {DAEMON}",
    f"xargs -I{{}} sh -c 'kill {{}}' <<< {DAEMON}",
    f"find . -exec sh -c 'kill {DAEMON}' \\;",
    f"nohup bash -c 'kill {DAEMON}'",
    f"echo $(bash -c 'kill {DAEMON}')",
    f"(sh -c 'kill {DAEMON}')",
    f"(sh -c '(kill {DAEMON})')",
    # A quote inside a comment opens nothing: the shell runs the lines after it.
    f"# don't wait\nkill {DAEMON}\necho 'done'",
    f"ls # it's here\nkill {DAEMON} # that's it",
    f"# don't\nbash <<E\nkill {DAEMON}\nE\n# it's",
    f"# don't\ncat <<E\n$(kill {DAEMON})\nE\n# it's",
    # zsh runs the body of `=(...)`, as bash runs the body of `<(...)`.
    f"echo =(kill {DAEMON})",
    f"(: #'\n(kill {DAEMON})\n#'\n)",
    f"echo a; # \"x\nkill -9 {DAEMON}\necho \"b\"",
    f"echo \"$(ls # don't\nkill {DAEMON})\" 'x'",
    f"(sh -c '(cd /x && kill {DAEMON})')",
    # A quoted paren, or a byte decoded from `$'...'`, ends no subshell.
    f"(kill ')' {DAEMON})",
    f"(kill '(' {DAEMON})",
    f"(kill \\) {DAEMON})",
    f"(kill $'\\x03' {DAEMON})",
    f"(kill $'\\x04' {DAEMON})",
    f"(kill -9 $'\\004' {DAEMON})",
    f"(kill \x04 {DAEMON})",
    f"(: case; /bin/k?ll ')' {DAEMON})",
    f"(: case; /bin/k?ll $'\\x04' {DAEMON})",
    f"(find . \\( -name x \\) -exec kill {DAEMON} \\;)",
    "bash -c 'launchctl list'",
    "sh -c \"osascript -e 'beep'\"",
    # A program word built at run time while a Hylla process runs, signalling word or not.
    f"k${{X}}ill {DAEMON}",
    f"k$@ill {DAEMON}",
    f"$(printf k)ill {DAEMON}",
    f"`printf k`ill {DAEMON}",
    f"{{kill,{DAEMON}}}",
    f"{{kill,}} {DAEMON}",
    f"/bin/k?ll {DAEMON}",
    f"/bin/k[i]ll {DAEMON}",
    f"$X {DAEMON}",
    f"env FOO=1 k${{X}}ill {DAEMON}",
    f"(k${{X}}ill {DAEMON})",
    f"echo $(k${{X}}ill {DAEMON})",
    f"echo a && {{kill,}} {DAEMON}",
    f"bash <<EOF\nk${{X}}ill {DAEMON}\nEOF",
    f"bash <<'EOF'\n$X {DAEMON}\nEOF",
    f"cat <<EOF\n$(k${{X}}ill {DAEMON})\nEOF",
    f"source /dev/stdin <<EOF\n{{kill,}} {DAEMON}\nEOF",
    # A script read by `source` or `.`.
    f"source <(echo kill {DAEMON})",
    f". <(echo kill {DAEMON})",
    f"source /dev/stdin <<< 'kill {DAEMON}'",
    f". /dev/stdin <<< 'kill {DAEMON}'",
    f"echo 'kill {DAEMON}' | source /dev/stdin",
    # zsh: `=kill` runs kill by its path, and its glob qualifiers build a word.
    f"=kill {DAEMON}",
    f"=env kill {DAEMON}",
    f"command =kill -9 {DAEMON}",
    f"/bin/kil(l) {DAEMON}",
    f"/bin/kill(N) {DAEMON}",
    f"/bin/kil#l {DAEMON}",
    f"/bin/k^xll {DAEMON}",
    f"/bin/kill<-> {DAEMON}",
    # A built program word inside text handed to a shell, eval or source.
    f"bash -c '$X {DAEMON}'",
    f"sh -c 'k${{X}}ill {DAEMON}'",
    f"zsh -fc '/bin/k?ll {DAEMON}'",
    f"bash -c 'echo a; {{kill,}} {DAEMON}'",
    f"eval '$X {DAEMON}'",
    f"eval 'k${{X}}ill {DAEMON}'",
    f"bash <<< '$X {DAEMON}'",
    f"bash -s <<<'k${{X}}ill {DAEMON}'",
    f"source /dev/stdin <<< '{{kill,}} {DAEMON}'",
    f"=bash -c '$X {DAEMON}'",
    # One substitution or variable handed to eval or a shell stays refused when the line signals.
    f"eval \"$(echo kill {DAEMON})\"",
    "bash -c \"$CMD kill\"",
    "eval \"$X\" && kill 5001",
    "eval \"$(ssh-agent -s)\"; pkill node",
    "bash -c \"$CMD\" && killall node",
    # More than a lone substitution or variable is a built program word, signalling word or not.
    "eval \"$(printf %s ki ll) 4101\"",
    "eval \"$X\" \"$Y\"",
    "eval \"$X$Y\"",
    "eval \"$(ssh-agent -s)$X\"",
    "bash -c \"$CMD $ARG\"",
    "eval \"$($X)\"",
    # A here-string is not exempt: only an eval argument or a `-c` script is.
    "bash <<< \"$CMD\"",
]

WATCH_TEST = '[[ -z "$id" || "$seen" == *" $id "* ]]'
COMPARISONS = [
    '[[ $x == y ]]', '[[ $n -lt 5 ]]', '[[ -s "$f" && ! -L "$f" ]]', '[[ $x =~ ^a ]]',
    '[[ -n "$1" ]]', '[[ -z "${VAR:-}" ]]', '[[ -n "$(git status --porcelain)" ]]',
    '[[ -s file ]]', '[[ $# -gt 0 ]]', '[[ "$a" =~ ^foo ]]', '[[ -f x ]] # comment',
]
ALLOWED = [
    *COMPARISONS, WATCH_TEST, '! ' + WATCH_TEST, 'time ' + WATCH_TEST,
    '{ ' + WATCH_TEST + '; }', '(' + WATCH_TEST + ')',
    f"kill {OTHER}",
    f"kill -9 {OTHER} 5002",
    "kill %1",
    "kill -l",
    f"(kill {OTHER})",
    "echo '(kill 4101)'",
    # A quoted paren opens no command, also inside a subshell.
    "(cd /x && cargo mutants --list -F '(can_record| in gap_files$)')",
    "(cd /x && rg '(kill 4101)' .)",
    "# don't wait, it's slow: `rg`\nls -la",
    "echo 'a # b' && rg '#kill 4101' .",
    "a=(kill 4101)",
    "a+=(four five)",
    "cat > f <<'EOF'\n# don't\necho hi\nEOF\nls",
    "pkill node",
    "pkill -f 'cargo nextest'",
    "pkill -x sleep",
    "killall node",
    "killall -m '^cargo$'",
    "pgrep -f hylla-sessions",
    "pgrep -f hylla-core",
    "cargo build -p hylla-core",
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
    f"ki''ll {OTHER}",
    f"$'\\x6bill' {OTHER}",
    # A shell handed text with no signalling word in it.
    "bash -c 'echo hi'",
    "echo ls | bash",
    "find . -name '*.rs' -exec rg -l unsafe {} +",
    "xargs -n1 echo <<< 'a b'",
    "watch -n1 ls",
    # A signalling word on a line that hands nothing to another shell.
    f"echo 'kill' && kill {OTHER}",
    "rg -n 'bash -c kill' .claude",
    # Commands whose program word is written out pass, whatever their arguments expand to.
    "ls -la",
    "cargo build -p hylla-sessions",
    "echo ${HOME} {a,b} *.rs $(pwd)",
    "[ -f x ] && echo y",
    "[[ -f x ]] && echo y",
    "for f in *.rs; do echo $f; done",
    "case $x in a|b) echo hi;; *) echo no;; esac",
    "f() { echo hi; }; f",
    "{ echo a; echo b; }",
    "X=$(pwd) cargo build",
    "cd \"$SCRATCHPAD\" && ls",
    "source ~/.cargo/env && cargo build",
    ". ./venv/bin/activate",
    # A here-document's body is input, not commands, unless a shell or `source` reads it.
    "git commit -m \"$(cat <<'EOF'\nfix: x\n\n* item one\n$HOME stuff\nEOF\n)\"",
    "cat <<EOF > f\n* a\n$X\nEOF",
    "python3 - <<'PY'\nprint(*[1])\nPY",
    "cat <<'EOF'\n$(k${X}ill 4101)\nEOF",
    # zsh's `=` names a program by path; written out, it is read like any other.
    "=ls -la",
    f"=kill {OTHER}",
    # A comment is not a program; a glob qualifier in an argument builds nothing that runs.
    "# list the files\nls",
    "ls # the files",
    "ls *.rs(N)",
    "ls x <-> a^b x#",
    # Text handed to a shell, eval or source whose programs are written out.
    "bash -c 'echo $HOME *.rs'",
    "bash -c 'for f in *.rs; do echo $f; done'",
    "eval 'echo $X'",
    "bash <<< 'ls *.rs'",
    "cat <<< '$X {a,b}'",
    "rg -n '$X kill' .claude",
    # ONE substitution or ONE variable handed to eval or a shell's `-c`, on a line that names no
    # signalling word: the shell-setup idioms an agent runs every day.
    "eval \"$(ssh-agent -s)\"",
    "eval \"$(brew shellenv)\"",
    "eval \"$(direnv export bash)\"",
    "eval $(ssh-agent)",
    "eval \"$X\"",
    "bash -c \"$CMD\"",
    "eval `ssh-agent -s`",
    "eval \"${X}\"",
    "sh -c '$CMD'",
    "bash -c \"$(printf ls)\"",
    "eval \"$(ssh-agent -s)\" && ssh-add -l",
]


# With no Hylla process running and none named, a pid this cannot read can be no Hylla process.
NOBODY = [row for row in ROWS if row[0] in (OTHER, 5002)]
ALLOWED_WITH_NO_HYLLA = [
    "kill $PID",
    "echo 5001 | xargs kill",
    "for p in 5001; do kill $p; done",
    "kill $(pgrep node)",
    # No Hylla process runs: text handed to a shell can signal none of them.
    "bash -c 'kill 5001'",
    "echo 'kill 5001' | bash",
    "ki''ll 5001",
    "k${X}ill 5001",
    "{kill,} 5001",
    "source <(echo kill 5001)",
]
# ...but one that names Hylla is still refused.
DENIED_WITH_NO_HYLLA = [
    "kill $(cat /x/hylla.pid)",
    "pgrep -f hylla-sessions | xargs kill",
    "pk''ill -f sessions-daemon",
    "bash -c -- 'pkill -f hylla-sessions'",
]

FAIL_CLOSED = HERE / "fail_closed.py"
SETTINGS = HERE.parent / "settings.json"
ALERT_VARS = ("HYLLA_TERMINAL", "TMUX", "TMUX_PANE")


def judge(command: str, rows=ROWS) -> str:
    return "deny" if signal_guard.refusal(command, rows) else "allow"


def raw_hook(stdin: str, env: dict | None = None) -> str:
    """The real hook given `stdin` as is: its verdict, or how it failed to give one."""
    run = subprocess.run([sys.executable, "-B", str(GUARD)], input=stdin, capture_output=True,
                         text=True, timeout=60, env=env)
    if run.returncode != 0:
        return f"error (exit {run.returncode}: {run.stderr.strip()[-200:]})"
    if not run.stdout.strip():
        return "allow"
    decision = json.loads(run.stdout)["hookSpecificOutput"]
    return "deny" if decision.get("permissionDecision") == "deny" else f"other: {decision}"


def through_fail_closed(command: str, guards: list[str]) -> str:
    """The verdict `guards` give under fail_closed.py, as the settings line runs them."""
    event = json.dumps({"tool_name": "Bash", "tool_input": {"command": command}})
    # Without these the runner would send a real attention alert to the terminal running the suite.
    env = {k: v for k, v in os.environ.items() if k not in ALERT_VARS}
    run = subprocess.run([sys.executable, "-B", str(FAIL_CLOSED), *guards], input=event,
                         capture_output=True, text=True, timeout=60, env=env)
    if run.returncode == 2:
        return f"deny (exit 2: {run.stderr.strip()[-200:]})"
    if run.returncode == 0 and '"deny"' in run.stdout:
        return "deny"
    if run.returncode == 0 and not run.stdout.strip():
        return "allow"
    return f"other ({run.returncode}: {run.stdout.strip()[:200]} {run.stderr.strip()[-200:]})"


def settings_guards() -> list[str] | None:
    """The guards the settings line runs for Bash, or None when no line does."""
    if not SETTINGS.exists():
        return None
    settings = json.loads(SETTINGS.read_text())
    for entry in settings.get("hooks", {}).get("PreToolUse", []):
        if entry.get("matcher") == "Bash":
            line = entry["hooks"][0]["command"]
            if "fail_closed.py" in line:
                return re.findall(r"\b(\w+\.py)\b", line.split("fail_closed.py", 1)[1])
    return None


def fail_closed_cases(failures: list[str]) -> int:
    """A call the guard cannot judge is refused, alone and through the wired chain."""
    cases = 0
    for stdin, what in (("not json", "unparsable input"), ("[1]", "input that is no object"),
                        (json.dumps({"tool_name": "Bash", "tool_input": {"command": 7}}),
                         "a command that is not text")):
        cases += 1
        got = raw_hook(stdin)
        if got != "deny":
            failures.append(f"alone: {what} should DENY -> {got}")
    # A process table it cannot read: no `ps` on PATH.
    cases += 1
    env = {k: v for k, v in os.environ.items() if k != "PATH"}
    env["PATH"] = "/nonexistent"
    event = json.dumps({"tool_name": "Bash", "tool_input": {"command": "kill 5001"}})
    got = raw_hook(event, env=env)
    if got != "deny":
        failures.append(f"alone: an unreadable process table should DENY -> {got}")
    return cases


def chain_cases(failures: list[str], protected_pid: int, plain_pid: int) -> int:
    """The guard under fail_closed.py, as it runs once wired; and through the settings line too,
    when that line runs it."""
    chains = [["signal_guard.py"]]
    wired = settings_guards()
    if wired is not None and "signal_guard.py" in wired:
        chains.append(wired)
    else:
        print("signal_guard: NOTE settings.json does not run signal_guard.py yet; the chain is "
              "checked as fail_closed.py runs it alone")
    cases = 0
    for guards in chains:
        for command, want in ((f"kill {protected_pid}", "deny"),
                              (f"(kill {protected_pid})", "deny"),
                              (f"echo {protected_pid} | xargs kill", "deny"),
                              (f"kill {plain_pid}", "allow")):
            cases += 1
            got = through_fail_closed(command, guards)
            if not got.startswith(want):
                failures.append(f"chain {guards}: {command!r} should {want.upper()} -> {got}")
    return cases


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
            chained = chain_cases(failures, daemon.pid, plain.pid)
            if daemon.poll() is not None:
                failures.append("live: the protected stand-in died during the checks")
        finally:
            for proc in (daemon, plain):
                proc.kill()
                proc.wait()
    return 7 + chained


def main() -> int:
    failures: list[str] = []
    started = time.monotonic()
    judge('[[ "$' + 'a' * 30_000)
    if time.monotonic() - started >= 1:
        failures.append("unclosed conditional took at least one second")
    for command in DENIED:
        if judge(command) != "deny":
            failures.append(f"should DENY: {command!r}")
    for command in ALLOWED:
        if judge(command) != "allow":
            failures.append(f"should ALLOW: {command!r} ({signal_guard.refusal(command, ROWS)})")
    for command in ALLOWED_WITH_NO_HYLLA:
        if judge(command, NOBODY) != "allow":
            failures.append(f"should ALLOW with no Hylla running: {command!r} "
                            f"({signal_guard.refusal(command, NOBODY)})")
    for command in DENIED_WITH_NO_HYLLA:
        if judge(command, NOBODY) != "deny":
            failures.append(f"should DENY with no Hylla running: {command!r}")
    said = signal_guard.refusal(f"kill {DAEMON}", ROWS) or ""
    if "developer's to start" not in said or "test harness" not in said:
        failures.append(f"the refusal should name what to do instead: {said!r}")
    said = signal_guard.refusal("kill $PID", ROWS) or ""
    if "`kill <pid>`" not in said or "ps -o pid,comm -p" not in said or f"pid {DAEMON}" not in said:
        failures.append(f"an unread target's refusal should name the safe way and what runs: "
                        f"{said!r}")
    for command in (f"kill {DAEMON}", "kill $PID", f"echo 'kill {DAEMON}' | bash"):
        said = signal_guard.refusal(command, ROWS) or ""
        if "safety layer" not in said or "never a boundary" not in said:
            failures.append(f"the refusal should say the guard is a layer, never a boundary: "
                            f"{command!r} -> {said!r}")
    said = signal_guard.refusal(f"echo 'kill {DAEMON}' | bash", ROWS) or ""
    if "`bash`" not in said or "`kill <pid>`" not in said:
        failures.append(f"a hand-off's refusal should name the shell and the safe way: {said!r}")
    said = signal_guard.refusal(f"k${{X}}ill {DAEMON}", ROWS) or ""
    if ("k${X}ill" not in said or "write the program name out" not in said.lower()
            or "never a boundary" not in said):
        failures.append(f"a built program's refusal should name the word and the fix: {said!r}")
    # The lone-word exemption is given only when the line names no signal; a hand-off on a line
    # that does is refused first, so read the strict reading directly.
    for command, word in (("eval \"$X\" && kill 5001", "$X"),
                          ("bash -c \"$(printf ls)\"; kill 5001", "$(...)")):
        if signal_guard._built_program(command) != word:
            failures.append(f"without the exemption the lone word should read as built: "
                            f"{command!r} -> {signal_guard._built_program(command)!r}")
        if signal_guard._built_program(command, lone_ok=True) is not None:
            failures.append(f"with the exemption the lone word should pass: {command!r}")
    if "never a boundary" not in (signal_guard.__doc__ or "").lower():
        failures.append("the guard's docstring should say it is a layer, never a boundary")
    cases = (len(DENIED) + len(ALLOWED) + len(ALLOWED_WITH_NO_HYLLA) + len(DENIED_WITH_NO_HYLLA)
             + fail_closed_cases(failures) + live_cases(failures))
    for line in failures:
        print(line)
    print(f"signal_guard: {cases} cases, {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
