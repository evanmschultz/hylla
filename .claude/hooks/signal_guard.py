"""Refuse Bash commands that signal a Hylla app or its terminal-session daemon.

The daemon holds every terminal the developer has open. Ending it ends them all, and a daemon
that looked like a stuck app was once ended that way. The app keeps the daemon running across a
quit and an update by design, so no agent ever needs to signal either. To update an installed
Hylla, `.claude/tools/stable_install.py` asks the app to quit and leaves the daemon alone; a
lane's own test app is started and ended through `lanes.py` and the test harness, which signal
from Python and Rust, never through a Bash command.

WHAT IS PROTECTED, by name and by live pid:
- a process whose program is `Hylla`, `Hylla Dev`, `Hylla Test <job>`, `hylla-app` (and its
  `hylla-app-*` builds), `hylla` (the CLI, and the board's `hylla serve`), or `hylla-sessions`;
- any program inside a `Hylla*.app` bundle, and any process run with `sessions-daemon` (an
  older build's daemon, which ran the app's own executable).

WHAT IS REFUSED:
- `kill` of a pid that is one of those now, or of a process group or every process (`0`, `-1`, a
  negative pid);
- `kill` of a pid this cannot read as a number (`$PID`, `$(...)`, a loop variable, input from
  `xargs`), and any command whose program this cannot read on a line that signals, whenever a
  Hylla process runs or the line names Hylla: the target cannot be shown not to be one. The
  refusal says to write the pid out, checked first;
- `pkill`, and `pgrep` feeding a kill, with a pattern that matches one of those names or command
  lines, live or as they are spelled in an install (`-f`, `-i`, `-x` and `-v` honoured), or a
  pattern this cannot read;
- `killall` of one of those names (`-m` as a regex);
- `launchctl kill|stop|bootout|remove|unload|disable|kickstart` naming Hylla;
- `osascript` telling a Hylla app to quit.

Each is found where the shell runs it: in command position, behind launchers (`env`, `command`,
`exec`, `nohup`, `nice`, `time`, `timeout`, `xargs`, `sudo`), inside a subshell's parentheses,
`sh -c`, `eval`, `$(...)`, backticks and `find -exec`.

Input this cannot read, and any failure of its own, refuse: a hook that crashes or exits other
than with a decision lets the call run.

KNOWN OPEN, looked for and never a proof there are no others: a signal sent from inline code
(`python3 -c 'os.kill(...)'`, `perl -e kill`), from a script file, or by a program this does not
model; a pid file whose contents change after the check.
"""

from __future__ import annotations

import json
import os
import re
import shlex
import subprocess
import sys

from shell_words import (SUBST, _has_unquoted_paren, _mask_substitutions, _prerender,
                         _redirection_span, _word_break, split_segments, split_tokens)

# Program names that are Hylla's own.
PROTECTED_NAME = re.compile(
    r"^(?:hylla(?: dev| test .+)?|hylla-app(?:-.+)?|hylla-sessions)$", re.I)
# Words on a line that point a signal at Hylla when its target cannot be read.
HYLLA_WORD = re.compile(r"hylla|sessions-daemon|sessions\.sock", re.I)
# How an install spells the protected processes, for a pattern matched before any run.
SPELLINGS = (
    "Hylla",
    "Hylla Dev",
    "Hylla Test job",
    "hylla-app",
    "hylla",
    "hylla-sessions",
    "/Applications/Hylla.app/Contents/MacOS/Hylla",
    "/Applications/Hylla Dev.app/Contents/MacOS/Hylla Dev",
    "/Applications/Hylla.app/Contents/MacOS/hylla-sessions serve --socket "
    "/Users/someone/Library/Application Support/app.hylla/sessions.sock",
    "/Applications/Hylla.app/Contents/MacOS/Hylla sessions-daemon serve --socket "
    "/Users/someone/Library/Application Support/app.hylla/sessions.sock",
    "/usr/local/bin/hylla serve",
)

SIGNALLERS = frozenset({"kill", "pkill", "killall", "launchctl", "osascript"})
LAUNCHCTL_ENDS = frozenset({"kill", "stop", "bootout", "remove", "unload", "disable",
                            "kickstart"})
SHELLS = frozenset({"sh", "bash", "zsh", "dash", "ksh", "fish"})
# Launchers that run the rest of their words as a command, with the options each takes a value
# for. An option this does not know is read as taking none, so the next word may be read as the
# command: that can only find MORE commands, never fewer.
LAUNCHERS = {
    "env": {"-u", "-C", "-S", "--unset", "--chdir", "--split-string"},
    "command": set(), "builtin": set(), "exec": {"-a"}, "nohup": set(), "noglob": set(),
    "time": set(), "nice": {"-n", "--adjustment"}, "stdbuf": {"-i", "-o", "-e"},
    "setsid": set(), "caffeinate": {"-t", "-w"}, "sudo": {"-u", "-g", "-C", "-h", "-p"},
    "doas": {"-u"}, "timeout": {"-s", "-k", "--signal", "--kill-after"},
    "xargs": {"-I", "-L", "-n", "-P", "-s", "-E", "-d", "-a", "--max-args", "--max-procs",
              "--arg-file", "--delimiter", "--replace", "--eof", "--max-chars", "--max-lines"},
}
KEYWORDS = frozenset({"!", "{", "(", "do", "then", "else", "elif", "if", "while", "until"})
MAX_DEPTH = 6

PKILL_VALUE_OPTS = frozenset({"-F", "-G", "-g", "-P", "-t", "-U", "-u", "-s", "-c", "-J"})
KILLALL_VALUE_OPTS = frozenset({"-c", "-t", "-u"})


class Refused(Exception):
    """Carries the reason the denial prints."""


def _unread(what: str, line: str, live: "Live") -> None:
    """Refuses a target this cannot read when it could be Hylla's: a Hylla process runs, or the
    line names Hylla."""
    if live.pids or HYLLA_WORD.search(line):
        raise Refused(_UNREAD.format(what=what, running=live.summary()))


def _running() -> list[tuple[int, str, str]]:
    """Every process as (pid, program path, command line)."""
    # `-A -ww` reads the same on macOS and on Linux's procps.
    out = subprocess.run(["ps", "-A", "-ww", "-o", "pid=,comm="], capture_output=True, text=True,
                         timeout=10, check=True).stdout
    args = subprocess.run(["ps", "-A", "-ww", "-o", "pid=,args="], capture_output=True,
                          text=True, timeout=10, check=True).stdout

    def table(text):
        rows = {}
        for line in text.splitlines():
            pid, _, rest = line.strip().partition(" ")
            if pid.isdigit():
                rows[int(pid)] = rest.strip()
        return rows

    comms, lines = table(out), table(args)
    return [(pid, comm, lines.get(pid, "")) for pid, comm in comms.items()]


def is_protected(comm: str, args: str) -> bool:
    """Whether a process running `comm` with command line `args` is Hylla's."""
    name = os.path.basename(comm)
    if PROTECTED_NAME.match(name):
        return True
    if re.search(r"/hylla[^/]*\.app/contents/", comm, re.I):
        return True
    return "sessions-daemon" in args


class Live:
    """The protected processes running now, read once per command."""

    def __init__(self, rows):
        self.rows = [(pid, comm, args) for pid, comm, args in rows if is_protected(comm, args)]
        self.pids = {pid for pid, _, _ in self.rows}

    def name_of(self, pid: int) -> str:
        for p, comm, _ in self.rows:
            if p == pid:
                return comm
        return "?"

    def summary(self) -> str:
        if not self.rows:
            return "none runs now, but the line names Hylla"
        return ", ".join(f"pid {p} ({os.path.basename(c)})" for p, c, _ in self.rows[:5]) + (
            f" and {len(self.rows) - 5} more" if len(self.rows) > 5 else "")


def _opaque(word: str) -> bool:
    return any(c in word for c in "$`*?[{\x01")


def _pattern_hits(pattern: str, full: bool, ignore_case: bool, exact: bool, negate: bool,
                  live: Live) -> str | None:
    """What a pgrep/pkill pattern would match among the protected processes, or None."""
    if negate:
        return "every process not matching it, Hylla's among them"
    try:
        rx = re.compile(pattern, re.I if ignore_case else 0)
    except re.error:
        return f"a pattern this cannot read ({pattern!r})"
    match = rx.fullmatch if exact else rx.search
    texts = list(SPELLINGS)
    for _, comm, args in live.rows:
        texts += [args if full else os.path.basename(comm), os.path.basename(comm)]
    if not full:
        texts = [t for t in texts if "/" not in t and " serve" not in t]
    for text in texts:
        if match(text):
            return text
    return None


def _pgrep_like(name: str, args: list[str], live: Live) -> str | None:
    """Why `pkill`/`pgrep` with `args` would reach a protected process, or None."""
    full = ignore = exact = negate = False
    operands, i = [], 0
    while i < len(args):
        a = args[i]
        if a == "--":
            operands += args[i + 1:]
            break
        if a.startswith("-") and len(a) > 1:
            if a in PKILL_VALUE_OPTS:
                if a == "-F" and i + 1 < len(args):
                    return _pidfile_hit(args[i + 1], live)
                i += 2
                continue
            if re.fullmatch(r"-\d+|-[A-Z]+[0-9]*|-SIG[A-Z0-9]+", a):
                i += 1
                continue
            for ch in a[1:]:
                full |= ch == "f"
                ignore |= ch == "i"
                exact |= ch == "x"
                negate |= ch == "v"
            i += 1
            continue
        operands.append(a)
        i += 1
    if not operands:
        return None
    for pattern in operands:
        if _opaque(pattern):
            return f"the pattern {pattern!r}, which this cannot read"
        hit = _pattern_hits(pattern, full, ignore, exact, negate, live)
        if hit:
            return f"{name} pattern {pattern!r} matches {hit!r}"
    return None


def _pidfile_hit(path: str, live: Live) -> str | None:
    try:
        with open(path, encoding="utf-8") as fh:
            text = fh.read()
    except OSError:
        return f"the pid file {path}, which this cannot read"
    for word in text.split():
        if word.isdigit() and int(word) in live.pids:
            return f"pid {word} from {path}, which is {live.name_of(int(word))}"
    return None


def _kill_hit(args: list[str], fed: bool, line: str, live: Live) -> str | None:
    if any(a in ("-l", "-L") for a in args[:1]):
        return None
    # One signal may be named; after it, `-1` is a pid (every process), not a signal.
    operands, i, signal_named = [], 0, False
    while i < len(args):
        a = args[i]
        if a == "--":
            operands += args[i + 1:]
            break
        if not signal_named and a in ("-s", "-n"):
            signal_named = True
            i += 2
            continue
        if not signal_named and re.fullmatch(r"-(?:\d+|[A-Za-z][A-Za-z0-9]*)", a):
            signal_named = True
            i += 1
            continue
        operands.append(a)
        i += 1
    unread = ["pids `xargs` reads from its input"] if fed else []
    for op in operands:
        if op.startswith("%"):
            continue
        if re.fullmatch(r"-?\d+", op):
            pid = int(op)
            if pid <= 0:
                return f"`kill {op}`, which signals a whole process group or every process"
            if pid in live.pids:
                return f"pid {pid}, which is {live.name_of(pid)}"
            continue
        unread.append(f"`{op.replace(SUBST, '$(...)')}`")
    if unread:
        _unread(f"kill of {', '.join(unread)}", line, live)
    return None


def _killall_hit(args: list[str], live: Live) -> str | None:
    regex, names, i = False, [], 0
    while i < len(args):
        a = args[i]
        if a in KILLALL_VALUE_OPTS:
            if a == "-c" and i + 1 < len(args):
                names.append(args[i + 1])
            i += 2
            continue
        if a == "-m":
            regex = True
        elif a.startswith("-") and len(a) > 1:
            pass
        else:
            names.append(a)
        i += 1
    for name in names:
        if _opaque(name) and not regex:
            return f"the name {name!r}, which this cannot read"
        if regex:
            hit = _pattern_hits(name, False, True, False, False, live)
            if hit:
                return f"killall -m {name!r} matches {hit!r}"
        elif PROTECTED_NAME.match(name) or any(
                os.path.basename(comm).casefold() == name.casefold() for _, comm, _ in live.rows):
            return f"killall {name!r}"
    return None


def _command(tokens: list[str], start: int):
    """(index of the command word from `start`, whether xargs feeds it), skipping assignments,
    redirections, keywords and launchers; None when no word is left."""
    i, fed = start, False
    while i < len(tokens):
        t = tokens[i]
        if re.match(r"^[A-Za-z_][A-Za-z0-9_]*=", t) or t in KEYWORDS:
            i += 1
            continue
        span = _redirection_span(tokens, i)
        if span is not None:
            i = span
            continue
        name = os.path.basename(t)
        if name in LAUNCHERS:
            fed |= name == "xargs"
            values = LAUNCHERS[name]
            i += 1
            while i < len(tokens) and tokens[i].startswith("-") and tokens[i] != "-":
                if tokens[i] == "--":
                    i += 1
                    break
                i += 2 if tokens[i] in values else 1
            if name == "timeout" and i < len(tokens):
                i += 1
            continue
        return i, fed
    return None, fed


def _segment(tokens: list[str], line: str, live: Live, depth: int):
    k, fed = _command(tokens, 0)
    if k is None:
        return
    if "$" in tokens[k] or SUBST in tokens[k]:
        # The shell runs a program this cannot name, on a line that signals.
        _unread(f"the program `{tokens[k].replace(SUBST, '$(...)')}`", line, live)
        return
    name = os.path.basename(tokens[k])
    args = tokens[k + 1:]
    if name in SHELLS:
        for j, a in enumerate(args):
            if a.startswith("-") and "c" in a[1:] and j + 1 < len(args):
                _analyze(args[j + 1], line, live, depth + 1)
                break
    elif name == "eval":
        _analyze(" ".join(args), line, live, depth + 1)
    elif name in ("find", "gfind", "bfs"):
        for j, a in enumerate(args):
            if a in ("-exec", "-execdir", "-ok", "-okdir"):
                sub = args[j + 1:]
                end = next((m for m, x in enumerate(sub) if x in (";", "+")), len(sub))
                _analyze(shlex.join(sub[:end]), line, live, depth + 1)
    if name not in SIGNALLERS:
        return
    hit = None
    if name == "kill":
        hit = _kill_hit(args, fed, line, live)
    elif name == "pkill":
        hit = _pgrep_like(name, args, live)
    elif name == "killall":
        hit = _killall_hit(args, live)
    elif name == "launchctl":
        if args and args[0] in LAUNCHCTL_ENDS and any(HYLLA_WORD.search(a) for a in args[1:]):
            hit = f"launchctl {args[0]} of a Hylla service"
    elif name == "osascript":
        text = " ".join(args)
        if re.search(r"\bquit\b", text, re.I) and HYLLA_WORD.search(text):
            hit = "osascript quitting Hylla"
    if hit:
        raise Refused(_REFUSED.format(what=hit))


def _pgrep_feeds_kill(line: str, live: Live) -> str | None:
    """A `pgrep` whose pids reach a kill: piped to one, or inside its `$(...)`."""
    if not re.search(r"(?<![\w-])(?:kill|xargs)(?![\w-])", line):
        return None
    masked, bodies = _mask_substitutions(_prerender(line))
    for text in [masked, *bodies]:
        for seg in split_segments(text):
            tokens = split_tokens(seg.strip()) or []
            k, _ = _command(tokens, 0)
            if k is not None and os.path.basename(tokens[k]) in ("pgrep", "pidof"):
                hit = _pgrep_like("pgrep", tokens[k + 1:], live)
                if hit:
                    return hit
    return None


def _analyze(command: str, line: str, live: Live, depth: int):
    if depth > MAX_DEPTH:
        raise Refused(f"Refused: commands nested deeper than {MAX_DEPTH} levels cannot be read.")
    masked, bodies = _mask_substitutions(_prerender(command))
    for body in bodies:
        _analyze(body, line, live, depth + 1)
    for seg in split_segments(masked):
        tokens = split_tokens(seg.strip())
        if tokens is None:
            if re.search(r"(?<![\w-])(?:kill|pkill|killall)(?![\w-])", seg):
                _unread("a command this cannot split into words", line, live)
            continue
        # A subshell's parentheses open a command of their own: `(kill 4101)` runs kill.
        groups = [tokens]
        if _has_unquoted_paren(seg):
            groups, current = [], []
            for t in _word_break(tokens):
                if t in ("(", ")"):
                    groups.append(current)
                    current = []
                else:
                    current.append(t)
            groups.append(current)
        for group in groups:
            if group:
                _segment(group, line, live, depth)


def refusal(command: str, rows=None) -> str | None:
    """Why `command` is refused, or None. `rows` stands in for the process table."""
    if not re.search(r"(?<![\w-])(?:kill|pkill|killall|launchctl|osascript)(?![\w-])", command):
        return None
    live = Live(_running() if rows is None else rows)
    try:
        _analyze(command, command, live, 0)
        hit = _pgrep_feeds_kill(command, live)
        if hit:
            raise Refused(_REFUSED.format(what=hit))
    except Refused as r:
        return str(r)
    return None


_REFUSED = ("Refused: this would signal a Hylla app or its terminal-session daemon ({what}). "
            "The daemon holds every open terminal, and ending it ends them all. Never signal "
            "a Hylla process. To update an installed Hylla, run "
            "`python3 -B .claude/tools/stable_install.py`; a lane's own test app is started and "
            "stopped with `lanes.py`.")

_UNREAD = ("Refused: this signals a target this guard cannot read ({what}), and Hylla processes "
           "are running ({running}), so it cannot be shown not to be one of them. Signalling the "
           "terminal-session daemon ends every open terminal. To signal a process of your own, "
           "look it up first (`ps -o pid,comm -p <pid>`) and write its pid out as a number: "
           "`kill <pid>`. To update an installed Hylla, run "
           "`python3 -B .claude/tools/stable_install.py`; a lane's own test app is started and "
           "stopped with `lanes.py`.")


def _deny(reason: str) -> None:
    print(json.dumps({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }}))


def main() -> int:
    # Every way this cannot judge a call denies it: Claude Code runs a call whose hook crashes or
    # exits with anything but a decision.
    try:
        event = json.load(sys.stdin)
        if not isinstance(event, dict):
            raise ValueError("the hook input is not a JSON object")
        if event.get("tool_name") != "Bash":
            return 0
        command = (event.get("tool_input") or {}).get("command", "")
        if not isinstance(command, str):
            raise ValueError("the command is not text")
        if not command:
            return 0
        reason = refusal(command)
    except Exception as e:  # noqa: BLE001 - any failure to judge refuses
        _deny(f"Refused: the signal guard could not judge this call ({type(e).__name__}: {e}), "
              "so it cannot be shown not to signal a Hylla process. Report the exact command.")
        return 0
    if reason is not None:
        _deny(reason)
    return 0


if __name__ == "__main__":
    sys.exit(main())
