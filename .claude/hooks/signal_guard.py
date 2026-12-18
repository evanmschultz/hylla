"""Refuse Bash commands that signal a Hylla app or its terminal-session daemon.

THIS IS A SAFETY LAYER FOR AGENTS, NEVER A BOUNDARY. It catches the slip an agent makes, and the
spellings an agent reaches for when a plain command was refused; it does not stop a determined
program. Its known limits are below, under KNOWN OPEN.

The daemon holds every terminal the developer has open. Ending it ends them all, and a daemon
that looked like a stuck app was once ended that way. The app keeps the daemon running across a
quit and an update by design, so no agent ever needs to signal either. Updating an installed
Hylla is the developer's to start; a test app is started and ended by the test harness that
owns it, which signals from Rust, never through a Bash command.

WHAT IS PROTECTED, by name and by live pid:
- a process whose program is `Hylla`, `Hylla Dev`, `Hylla Test <job>`, `hylla-app` (and its
  `hylla-app-*` builds), `hylla` (the CLI, and the board's `hylla serve`), `hylla-sessions`, or
  `hylla-core` (the name the daemon takes when it becomes the core);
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
- `osascript` telling a Hylla app to quit;
- while any Hylla process runs, ANY command that hands text to another shell or launcher, when
  the text, read as below, holds `kill`, `pkill`, `killall`, `launchctl` or `osascript`: a shell
  (`bash`, `sh`, `zsh` and the rest, with `-c` in any option order or after `--`, `-s`, a pipe or
  here-string into it), `eval`, `trap`, `coproc`, `repeat`, `env -S`, `watch`, `parallel`,
  `script`, `xargs`, `find -exec`, and `source` or `.` (of `<(...)`, `/dev/stdin` or any file).
  What such text runs is not read word by word; it is refused whole;
- while any Hylla process runs, ANY command whose program word the shell builds at run time, with
  or without a signalling word on the line: a variable (`$X`, `${X}`, `$@`), a substitution
  (`$(...)`, backticks), a brace list (`{kill,}`) or a glob (`/bin/k?ll`, and zsh's `( ) ^ # <`
  forms: `/bin/kil(l)`, `/bin/kill(N)`). The same holds for the program words of text handed to
  a shell's `-c`, `eval`, or a here-string or here-document fed to a shell or `source`, save one
  case: an `eval` argument or `-c` script that is ONE substitution or ONE variable and nothing
  else (`eval "$(ssh-agent -s)"`, `bash -c "$CMD"`) passes on a line that names no signalling
  word, and is refused on a line that names one anywhere. The test
  builtin's `[` and `[[` are words, a word opening with `#` opens a comment, and a lone glob
  closed by `)` on a line with `case` is read as a case pattern. A here-document's body counts
  only where it runs: fed to a shell or `source`, and the substitutions of an unquoted one.

Each is found where the shell runs it: in command position, behind launchers (`env`, `command`,
`exec`, `nohup`, `nice`, `time`, `timeout`, `xargs`, `sudo`), inside a subshell's parentheses,
`sh -c`, `eval`, `$(...)`, backticks and `find -exec`. Words are read as the shell reads them:
quotes and backslashes removed and `$'...'` decoded, so `ki''ll`, `k\\ill` and `$'\\x6bill'` are
all `kill`, and zsh's `=kill`, which runs kill by its path, is `kill`.

Input this cannot read, and any failure of its own, refuse: a hook that crashes or exits other
than with a decision lets the call run.

IT TARGETS ACCIDENTAL SIGNALS, NOT ADVERSARIES: an agent that signals a Hylla process by mistake,
as when the daemon was ended for a stuck app. A program written to get past it will.

KNOWN OPEN, looked for and never a proof there are no others:
- a signal sent from an inline interpreter (`python3 -c 'os.kill(...)'`, `perl -e kill`,
  `node -e`, `ruby -e`), whose code is not read;
- a signal sent from a script file (`bash x.sh`, `python3 x.py`, `source x.sh`, `make`): its
  contents are not on the line. `source` and `.` are refused only on a line holding a
  signalling word while a Hylla process runs;
- a program that signals under another name: a multi-call binary (`busybox kill`, `toybox
  kill`), a copy or link of `kill` named otherwise, or any launcher this does not model;
- text built at run time and handed to a shell with no signalling word and no built program word
  on the line (`echo a2lsbA== | base64 -d | bash`, `rev <<< 'llik' | sh`,
  `printf '\\153ill 1' | bash`): what the shell runs is not on the line;
- a single substitution or variable handed to `eval` or a shell's `-c` (`eval "$(ssh-agent -s)"`,
  `eval "$X"`, `bash -c "$CMD"`) on a line with no signalling word: the text it produces is not
  read. The commands inside the substitution still are;
- a program word built at run time when no Hylla process runs, so none can be its target;
- a lone glob closed by `)` on a line holding `case`, read as a case pattern even where it is a
  subshell's program;
- a pid file whose contents change after the check.
"""

from __future__ import annotations

import json
import os
import re
import shlex
import subprocess
import sys

from shell_words import (SUBST, _has_unquoted_paren, _mask_substitutions, _prerender,
                         _redirection_span, paren_tokens, Paren, readings, shell_script,
                         split_segments, split_tokens)
# A here-document's body is input, not commands.
from shell_words import HEREDOC_MARK, _body_substitutions, _cut_heredocs

# Program names that are Hylla's own.
PROTECTED_NAME = re.compile(
    r"^(?:hylla(?: dev| test .+)?|hylla-app(?:-.+)?|hylla-sessions|hylla-core)$", re.I)
# Words on a line that point a signal at Hylla when its target cannot be read.
HYLLA_WORD = re.compile(r"hylla|sessions-daemon|sessions\.sock|core\.sock", re.I)
# How an install spells the protected processes, for a pattern matched before any run.
SPELLINGS = (
    "Hylla",
    "Hylla Dev",
    "Hylla Test job",
    "hylla-app",
    "hylla",
    "hylla-sessions",
    "hylla-core",
    "/Applications/Hylla.app/Contents/MacOS/hylla-core serve --socket "
    "/Users/someone/Library/Application Support/app.hylla/core.sock",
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
SHELLS = frozenset({"sh", "bash", "zsh", "dash", "ksh", "fish", "csh", "tcsh", "mksh", "yash"})
SIGNAL_WORD = re.compile(r"(?<![\w-])(?:kill|pkill|killall|launchctl|osascript)(?![\w-])")
# Programs and builtins that run text they are handed as a command of their own.
HANDS_OFF = frozenset({"eval", "trap", "coproc", "repeat", "watch", "parallel", "script",
                       "xargs", "source", "."})
# What the shell expands in a command word before it runs it: a variable, a substitution, a
# brace list or a glob, zsh's glob operators and qualifiers (`( ) ^ # <`) among them. The test
# builtin's `[` and `[[` are words, not globs.
BUILT_WORD = re.compile(r"\$|\{[^{}]*(?:,|\.\.)[^{}]*\}|[*?()^#<]|\[.*\]")
TEST_WORDS = frozenset({"[", "[["})
CASE_WORD = re.compile(r"(?<![\w-])case(?![\w-])")
# Text that is one substitution or one named variable and nothing else: the shell-setup idioms
# (`eval "$(ssh-agent -s)"`, `bash -c "$CMD"`) hand exactly this to eval or a shell.
LONE_WORD = re.compile(re.escape(SUBST) + r"|\$(?:[A-Za-z_]\w*|\{[A-Za-z_]\w*\})")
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


def _program(word: str) -> str:
    """The program a command word names: its file name, read past zsh's `=`, which runs a
    program by its path, so `=kill` is `kill`."""
    return os.path.basename(word[1:] if word.startswith("=") and len(word) > 1 else word)


def _command(tokens: list[str], start: int):
    """(index of the command word from `start`, whether xargs feeds it), skipping assignments,
    redirections, keywords and launchers; None when no word is left."""
    i, fed = start, False
    while i < len(tokens):
        t = tokens[i]
        if re.match(r"^[A-Za-z_][A-Za-z0-9_]*\+?=", t) or t in KEYWORDS:
            i += 1
            continue
        span = _redirection_span(tokens, i)
        if span is not None:
            i = span
            continue
        name = _program(t)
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


def normalise(text: str) -> str:
    """`text` with quotes and backslashes removed and `$'...'` decoded, as the shell reads its
    words: `ki''ll`, `k\\ill` and `$'\\x6bill'` all read `kill`. Double quotes go first, so a
    `$'...'` inside them, which a shell handed that text decodes, is decoded too."""
    return re.sub(r"[\\']", "", _prerender(text.replace('"', "")))


def _hands_off(tokens: list[str]) -> str | None:
    """The shell or launcher this segment hands text to, or None. Launchers that only run the
    next word as a command are looked through to the program they run."""
    i = 0
    while i < len(tokens):
        t = tokens[i]
        if re.match(r"^[A-Za-z_][A-Za-z0-9_]*\+?=", t) or t in KEYWORDS:
            i += 1
            continue
        span = _redirection_span(tokens, i)
        if span is not None:
            i = span
            continue
        name = _program(t)
        args = tokens[i + 1:]
        if name in SHELLS or name in HANDS_OFF:
            return name
        if name in ("find", "gfind", "bfs") and any(
                a in ("-exec", "-execdir", "-ok", "-okdir") for a in args):
            return f"{name} -exec"
        if name == "env" and any(
                a.startswith("--split-string") or (a[:1] == "-" and a[1:2] != "-" and "S" in a)
                for a in args):
            return "env -S"
        if name in LAUNCHERS:
            i += 1
            values = LAUNCHERS[name]
            while i < len(tokens) and tokens[i].startswith("-") and tokens[i] != "-":
                if tokens[i] == "--":
                    i += 1
                    break
                i += 2 if tokens[i] in values else 1
            if name == "timeout" and i < len(tokens):
                i += 1
            continue
        return None
    return None


def _handed_off(command: str, depth: int = 0) -> str | None:
    """The first shell or launcher anywhere in `command`, substitutions and subshells included,
    that is handed text to run; None when there is none."""
    if depth > MAX_DEPTH:
        return "commands nested too deep to read"
    masked, bodies = _mask_substitutions(_prerender(command))
    for body in bodies:
        found = _handed_off(body, depth + 1)
        if found:
            return found
    for seg in split_segments(masked):
        tokens = split_tokens(seg.strip())
        if tokens is None:
            return "a command this cannot split into words"
        groups = [tokens]
        if _has_unquoted_paren(seg):
            groups, current = [], []
            for t in paren_tokens(seg.strip()) or tokens:
                if isinstance(t, Paren):
                    groups.append(current)
                    current = []
                else:
                    current.append(t)
            groups.append(current)
        for group in groups:
            found = group and _hands_off(group)
            if found:
                return found
    return None


def _handed_text(group: list[str], k: int | None, reader: str | None,
                 lone_ok: bool = False) -> list[str]:
    """The text a segment hands to a shell, `eval` or `source` to run as commands: a shell's
    `-c` script, `eval`'s words, and a here-string fed to a shell or `source`. With `lone_ok`, an
    `eval` argument or `-c` script that is one substitution or one variable is left out, so
    `eval "$(ssh-agent -s)"` and `bash -c "$CMD"` pass on a line that names no signal."""
    if k is None:
        return []
    args = group[k + 1:]
    texts = []
    if reader in SHELLS:
        script = shell_script(args)
        if script is not None and not (lone_ok and LONE_WORD.fullmatch(script)):
            texts.append(script)
    elif reader == "eval":
        text = " ".join(args)
        if not (lone_ok and LONE_WORD.fullmatch(text)):
            texts.append(text)
    if reader in SHELLS or reader in ("source", "."):
        for i, t in enumerate(group):
            op = t.lstrip("0123456789")
            if op.startswith("<<<"):
                operand = op[3:] or (group[i + 1] if i + 1 < len(group) else "")
                texts.append(operand)
    return texts


# Recognize only simple string and file tests. In particular, do not interpret
# arithmetic, array subscripts or shell-specific pattern syntax as plain data.
_TEST_WORD = r'''(?:[a-zA-Z0-9_./:*?-]|"(?:[ a-zA-Z0-9_./:*?-]|\$[a-zA-Z_][a-zA-Z0-9_]*+)*")+'''
_TEST_ATOM = rf'(?:!?[ \t]*(?:(?:-[nzefd])[ \t]+{_TEST_WORD}|{_TEST_WORD}(?:[ \t]+(?:==|!=|=)[ \t]+{_TEST_WORD})?))'
_TEST_CLAUSE = re.compile(rf'\[\[[ \t]+{_TEST_ATOM}(?:[ \t]+(?:\|\||&&)[ \t]+{_TEST_ATOM})*[ \t]+\]\](?=[ \t]*(?:$|[;|&)\n]))')


def _simple_tests(command: str) -> str | None:
    """Replace only complete, understood tests at the start of a shell segment."""
    from shell_words import _segments_with_separators
    start = copied = 0
    pieces = []
    for segment, sep in _segments_with_separators(command):
        stop = start + len(segment) + len(sep)
        if start >= copied and (opening := re.match(r'[ \t]*(?:(?:if|while|until|elif|then|do|!|time|\{)[ \t]+|\([ \t]*)?(?=\[\[(?:[ \t]|$))', segment)):
            pos = start + opening.end()
            match = _TEST_CLAUSE.match(command, pos)
            if match is None:
                return None
            pieces.extend((command[copied:pos], ':'))
            copied = match.end()
        start = stop
    return ''.join(pieces) + command[copied:]


def _built_program(command: str, depth: int = 0, heredocs: dict | None = None,
                   lone_ok: bool = False) -> str | None:
    """The first command word anywhere in `command`, substitutions and subshells included, that
    the shell builds at run time, so the program it runs cannot be read here; None when every
    program is written out. A lone glob word closed by `)` on a line with `case` is read as a case
    pattern, not a program. A here-document's body is read as commands only where they run: fed to
    a shell or `source`, and the substitutions of an unquoted one. `lone_ok`, given when the line
    names no signalling word, lets one substitution or variable through as an `eval` argument or a
    `-c` script; what that substitution runs is still read."""
    if depth > MAX_DEPTH:
        return "commands nested too deep to read"
    heredocs = {} if heredocs is None else heredocs
    masked, bodies = _mask_substitutions(_prerender(_cut_heredocs(command, heredocs)))
    for body in bodies:
        found = _built_program(body, depth + 1, heredocs, lone_ok)
        if found:
            return found
    if "[[" in masked:
        comparison = _simple_tests(masked)
        if comparison is not None:
            masked = comparison
    in_case = bool(CASE_WORD.search(masked))
    for seg in split_segments(masked):
        tokens = split_tokens(seg.strip())
        if tokens is None:
            continue
        # (words, whether a `)` closes them)
        groups = [(tokens, False)]
        if _has_unquoted_paren(seg):
            groups, current = [], []
            for t in paren_tokens(seg.strip()) or tokens:
                if isinstance(t, Paren):
                    groups.append((current, t == ")"))
                    current = []
                else:
                    current.append(t)
            groups.append((current, False))
        for group, closed in groups:
            if not group:
                continue
            k, _ = _command(group, 0)
            reader = _program(group[k]) if k is not None else None
            for text in _handed_text(group, k, reader, lone_ok):
                found = _built_program(text, depth + 1, heredocs, lone_ok)
                if found:
                    return found
            for t in group:
                for mark in HEREDOC_MARK.finditer(t):
                    quoted, body = heredocs.get(int(mark.group(1)), (True, ""))
                    texts = [] if quoted else _body_substitutions(body)
                    if reader in SHELLS or reader in ("source", "."):
                        texts.append(body)
                    for text in texts:
                        found = _built_program(text, depth + 1, heredocs, lone_ok)
                        if found:
                            return found
            # A word opening with `#` in command position opens a comment.
            if k is None or group[k] in TEST_WORDS or group[k].startswith("#"):
                continue
            word = group[k]
            if SUBST not in word and not BUILT_WORD.search(word):
                continue
            if in_case and closed and len(group) == 1 and "$" not in word and SUBST not in word:
                continue
            return word.replace(SUBST, "$(...)")
    return None


def _segment(tokens: list[str], line: str, live: Live, depth: int):
    k, fed = _command(tokens, 0)
    if k is None:
        return
    if "$" in tokens[k] or SUBST in tokens[k]:
        # The shell runs a program this cannot name, on a line that signals.
        _unread(f"the program `{tokens[k].replace(SUBST, '$(...)')}`", line, live)
        return
    name = _program(tokens[k])
    args = tokens[k + 1:]
    if name in SHELLS:
        script = shell_script(args)
        if script is not None:
            _analyze(script, line, live, depth + 1)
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
    if not re.search(r"(?<![\w-])(?:kill|xargs)(?![\w-])", normalise(line)):
        return None
    masked, bodies = _mask_substitutions(_prerender(line))
    for text in [masked, *bodies]:
        for seg in split_segments(text):
            tokens = split_tokens(seg.strip()) or []
            k, _ = _command(tokens, 0)
            if k is not None and _program(tokens[k]) in ("pgrep", "pidof"):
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
            for t in paren_tokens(seg.strip()) or tokens:
                if isinstance(t, Paren):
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
    return next(filter(None, (_judge(text, rows) for text in readings(command))), None)


def _judge(command: str, rows) -> str | None:
    said = SIGNAL_WORD.search(normalise(command))
    # Read before the process table, so a line with neither costs no `ps`.
    built = _built_program(command, lone_ok=not said)
    if not said and not built:
        return None
    live = Live(_running() if rows is None else rows)
    try:
        if live.pids and built:
            raise Refused(_BUILT.format(word=built, running=live.summary()))
        if not said:
            return None
        if live.pids:
            launcher = _handed_off(command)
            if launcher:
                raise Refused(_HANDED.format(launcher=launcher, word=said.group(0),
                                             running=live.summary()))
        _analyze(command, command, live, 0)
        hit = _pgrep_feeds_kill(command, live)
        if hit:
            raise Refused(_REFUSED.format(what=hit))
    except Refused as r:
        return str(r)
    return None


_LAYER = ("This guard is a safety layer for agents with known limits (inline interpreters, script "
          "files, multi-call binaries such as busybox), never a boundary: never look for a way "
          "past it.")

_REFUSED = ("Refused: this would signal a Hylla app or its terminal-session daemon ({what}). "
            "The daemon holds every open terminal, and ending it ends them all. Never signal "
            "a Hylla process. Updating an installed Hylla is the developer's to start; a "
            "test app is started and stopped by the test harness that owns it. " + _LAYER)

_HANDED = ("Refused: this hands text to another shell or launcher (`{launcher}`), the text holds "
           "`{word}`, and Hylla processes are running ({running}). Text handed to another shell "
           "is not read word by word, so it cannot be shown not to signal one of them; signalling "
           "the terminal-session daemon ends every open terminal. To signal a process of your "
           "own, run `kill <pid>` as a plain command of its own, with the pid written out and "
           "looked up first (`ps -o pid,comm -p <pid>`). " + _LAYER)

_BUILT = ("Refused: the program `{word}` is built at run time (a variable, a substitution, a "
          "brace list or a glob), and Hylla processes are running ({running}). This guard cannot "
          "read which program that runs, so it cannot be shown not to signal one of them; "
          "signalling the terminal-session daemon ends every open terminal. Write the program "
          "name out. " + _LAYER)

_UNREAD = ("Refused: this signals a target this guard cannot read ({what}), and Hylla processes "
           "are running ({running}), so it cannot be shown not to be one of them. Signalling the "
           "terminal-session daemon ends every open terminal. To signal a process of your own, "
           "look it up first (`ps -o pid,comm -p <pid>`) and write its pid out as a number: "
           "`kill <pid>`. Updating an installed Hylla is the developer's to start; a test app "
           "is started and stopped by the test harness that owns it. " + _LAYER)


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
