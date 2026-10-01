#!/usr/bin/env python3
"""Deny `git commit` while the tree is rustfmt-dirty or a changed frontend file is biome-dirty.

WHY: the wave gate's fmt step runs once, at the end, on the accumulated tree.
A builder's output lands fmt-dirty, the orchestrator commits it, and the miss
surfaces hours later attributed to whichever commit happens to be under review.
Binding the check to the commit puts the failure next to its cause.

TWO ARMS. Rust: `cargo fmt --all -- --check` over the whole tree. Frontend:
the same check CI's `frontend-static` runs — `biome format`, run from the
directory that declares the biome config, with that directory's own pinned
binary — but over every changed (staged, unstaged or untracked) file rather
than `.`. Every changed file is handed over, whatever its suffix: biome
intersects the paths with the config's `files.includes` and skips types it does
not format, so the guard judges exactly the files `biome format .` would judge,
and cannot pass a file CI would fail. The working-tree bytes are what is read,
because `git add x && git commit` stages nothing until after this hook has run.
A directory with no biome config declares no format to check against, so its
files are named as unchecked, never judged against biome's defaults.

DENIES only on PARSED diffs — rustfmt's `Diff in`, biome's `<path> format`
diagnostic. Every other outcome — no manifest, absent rustfmt component, no
biome binary, a file biome cannot parse, a broken toolchain, an unreadable
payload — ALLOWS and prints the real error, because this guard is a convenience
and not a capability boundary; `subagent_gate.py` is the boundary and fails
closed. Denying on an unrecognised failure would hard-stop the only actor
permitted to commit, and would report a cause that is not the real one.

BEST-EFFORT BY CONSTRUCTION: it inspects a command string, so a shell alias or
function that wraps git is invisible to it. The wave gate's fmt step remains the
authority; this only moves the common case earlier.
"""

from __future__ import annotations

import json
import os
import re
import shlex
import subprocess
import sys
from pathlib import Path

ERROR_LOG = Path(__file__).with_name("commit_fmt_guard_errors.log")
ALLOW, DENY = 0, 2

ENV_ASSIGN = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")

# git's own flags that consume the FOLLOWING token, which would otherwise be
# mistaken for the subcommand. The `--flag=value` forms need no entry.
VALUE_FLAGS = frozenset(
    {"-C", "-c", "--git-dir", "--work-tree", "--namespace", "--exec-path", "--super-prefix"}
)

# Wrappers that precede the real command. Without these, `env VAR=v git commit`
# and `xargs git commit` are missed and unformatted bytes land.
WRAPPERS = frozenset({"env", "command", "nohup", "time", "xargs", "exec", "builtin"})

# shlex with punctuation_chars emits these as standalone tokens and, crucially,
# leaves quoted text intact — so `rg 'git status; git commit'` is ONE token and
# cannot be mistaken for a command boundary.
OPERATORS = frozenset({";", "&&", "||", "|", "&", "(", ")", "{", "}", "$(", "`"})


def _log(message: str) -> None:
    try:
        with ERROR_LOG.open("a", encoding="utf-8") as handle:
            handle.write(f"{message}\n")
    except OSError:
        pass


# shlex's default punctuation plus the newline, so an unquoted newline ends a
# command the way it does in a shell while a quoted one stays inside its word.
_PUNCTUATION = "();<>|&\n"
_SEPARATING = frozenset(";&|()\n")
# A line that cannot be lexed alone and still reads as a commit. Treating it as
# one only runs the format check, which denies nothing on a clean tree.
_RAW_COMMIT = re.compile(r"\bgit\b.*\bcommit\b")


def _lex(text: str, newline_separates: bool) -> list[str]:
    """Shell words and operators; raises ValueError on unbalanced quoting."""
    lexer = shlex.shlex(
        text, posix=True, punctuation_chars=_PUNCTUATION if newline_separates else True
    )
    lexer.whitespace_split = True
    if newline_separates:
        lexer.whitespace = " \t\r"
        # shlex ends a comment by discarding the rest of the line, newline
        # included, and starts one at a `#` in mid-word. Both hide the command
        # on the next line, so this pass is handed text with its comments
        # already removed and reads every remaining `#` as the shell does.
        lexer.commenters = ""
    return list(lexer)


def _strip_comments(text: str) -> str:
    """Drop each shell comment and keep the newline that ends it.

    A `#` starts a comment only unquoted and at the start of a word. Removing
    just the comment's own text means a quote character inside it cannot pair
    with one in a later command, and `ls # x; git commit` stays one command.
    """
    out: list[str] = []
    quote = ""
    i = 0
    while i < len(text):
        ch = text[i]
        if quote:
            if ch == "\\" and quote == '"' and i + 1 < len(text):
                out.append(text[i:i + 2])
                i += 2
                continue
            if ch == quote:
                quote = ""
        elif ch == "\\" and i + 1 < len(text):
            out.append(text[i:i + 2])
            i += 2
            continue
        elif ch in "'\"":
            quote = ch
        elif ch == "#" and (i == 0 or text[i - 1] in " \t\r\n;&|()"):
            end = text.find("\n", i)
            i = len(text) if end < 0 else end
            continue
        out.append(ch)
        i += 1
    return "".join(out)


def _is_operator(token: str) -> bool:
    # Adjacent punctuation lexes as one token (`;\n`, `&&\n`), so a run made
    # only of punctuation that holds a separator is a command boundary.
    return token in OPERATORS or (
        set(token) <= set(_PUNCTUATION) and bool(set(token) & _SEPARATING)
    )


def _split(tokens: list[str]) -> list[list[str]]:
    out: list[list[str]] = []
    current: list[str] = []
    for token in tokens:
        if _is_operator(token):
            if current:
                out.append(current)
            current = []
            continue
        current.append(token)
    if current:
        out.append(current)
    return out


def _segments(command: str) -> tuple[list[list[str]], list[str]]:
    """Command text -> (token lists one per shell command, lines no lexer read).

    Two passes, and a commit either one finds counts. The WHOLE text is lexed
    with newline as a separator, which is how a shell reads it: a quoted
    multi-line message (`-m "subject<newline>body"`, `"$(cat <<'EOF' ...)"`)
    stays one word and the `git commit` before it is seen. Each LINE is also
    lexed alone, because one unbalanced quote anywhere (an apostrophe in a
    heredoc body) makes the whole text unlexable, and the lines around it must
    still be read.
    """
    # A backslash-newline is a line continuation: the shell deletes both.
    text = command.replace("\\\n", "")
    out: list[list[str]] = []
    whole_lexed = True
    try:
        out += _split(_lex(_strip_comments(text), newline_separates=True))
    except ValueError:
        whole_lexed = False
    unread: list[str] = []
    for line in text.splitlines():
        if not line.strip():
            continue
        try:
            out += _split(_lex(line, newline_separates=False))
        except ValueError:
            _log(f"unlexable segment: {line!r}")
            if not whole_lexed:
                unread.append(line)
    return out, unread


def _segment_is_commit(tokens: list[str]) -> bool:
    index = 0
    while index < len(tokens):
        token = tokens[index]
        if ENV_ASSIGN.match(token) or Path(token).name in WRAPPERS:
            index += 1
            continue
        break
    if index >= len(tokens) or Path(tokens[index]).name != "git":
        return False

    index += 1
    while index < len(tokens):
        token = tokens[index]
        if token in VALUE_FLAGS:
            index += 2  # the flag's value is not the subcommand slot
            continue
        if token.startswith("-"):
            index += 1  # git's own flags precede the subcommand
            continue
        return token == "commit"
    return False


def _is_commit(command: str) -> bool:
    segments, unread = _segments(command)
    return any(_segment_is_commit(tokens) for tokens in segments) or any(
        _RAW_COMMIT.search(line) for line in unread
    )


def _rustfmt_diffs(stdout: str) -> list[str]:
    return sorted({
        line.split("Diff in ", 1)[1].rsplit(":", 1)[0]
        for line in stdout.splitlines()
        if line.startswith("Diff in ")
    })


_GIT_C = re.compile(r"\bgit\s+-C\s+(?P<p>(?:'[^']*'|\"[^\"]*\"|[^\s;&|]+))")
_CD = re.compile(r"(?:^|[;&|]|\bthen\b|\bdo\b)\s*cd\s+(?P<p>(?:'[^']*'|\"[^\"]*\"|[^\s;&|]+))")


def _commit_repo(command: str) -> str | None:
    """The repo this commit targets, when the command names one.

    Worktree lanes made the session cwd the wrong answer: a commit into a lane, or into a sibling
    repo, was being format-checked against the primary checkout, so one builder's in-flight file
    blocked every unrelated commit everywhere. Reading the directory the command itself names fixes
    the common shapes without guessing.

    A directory is honoured only when it EXISTS — a mistyped or interpolated path falls back to the
    old behaviour rather than silently checking nothing, because a guard that checks the wrong tree
    is recoverable and a guard that checks no tree is a fail-open.
    """
    for pattern in (_GIT_C, _CD):
        found = [m.group("p") for m in pattern.finditer(command)]
        if not found:
            continue
        # Last wins: a later `cd` is the directory the commit actually runs in.
        candidate = found[-1].strip("'\"")
        if os.path.isdir(candidate):
            return candidate
    return None


def _unknown(what: str, where: str, detail: list[str]) -> None:
    """Surface a non-dirt failure: the commit goes through and the reader sees why."""
    _log(f"{what} failed in {where} for a non-dirt reason: {detail[:2]}")
    print(
        f"commit-fmt-guard: could not determine {what} state in {where}; allowing the commit.\n"
        + "\n".join(f"  {line}" for line in detail[:3]),
        file=sys.stderr,
    )


def _rust_dirt(project: str) -> list[str]:
    try:
        result = subprocess.run(
            ["cargo", "fmt", "--all", "--", "--check"],
            cwd=project,
            capture_output=True,
            text=True,
            timeout=120,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        _unknown("rustfmt", project, [str(exc)])
        return []
    if result.returncode == 0:
        return []
    diffs = _rustfmt_diffs(result.stdout)
    if not diffs:
        # Nonzero WITHOUT parsed diffs is not dirt: no manifest (the bare
        # orchestration root has none), a missing rustfmt component, a broken
        # toolchain.
        _unknown("rustfmt", project, (result.stderr or result.stdout).strip().splitlines())
    return diffs


# The directories a biome config may govern. A config is what makes a
# directory's format a declaration; this list only says where to look for one.
FORMAT_ROOTS = ("app", "mobile")
BIOME_CONFIGS = ("biome.json", "biome.jsonc")
# biome's default reporter heads each formatter diagnostic `<path> format ━━━`;
# its run summary is headed `format ━━━` with no path, which this cannot match.
_BIOME_DIFF = re.compile(r"^(?P<p>\S.*?) format ━")
# A file biome cannot parse ALSO gets a `<path> format` header ("formatting
# aborted"), headed first by `<path>:<line>:<col> parse`. That is not dirt a
# `--write` can fix, so it is reported as unknown rather than denied.
_BIOME_PARSE = re.compile(r"^(?P<p>\S.*?):\d+:\d+ parse ━")


def _biome_diffs(output: str) -> tuple[list[str], list[str]]:
    """(format-dirty paths, unparseable paths) from biome's diagnostics."""
    lines = output.splitlines()
    unparseable = {m.group("p") for m in map(_BIOME_PARSE.match, lines) if m}
    dirty = {m.group("p") for m in map(_BIOME_DIFF.match, lines) if m} - unparseable
    return sorted(dirty), sorted(unparseable)


def _changed_paths(top: str) -> list[str] | None:
    """Every path git reports changed, staged or not, untracked included."""
    try:
        out = subprocess.run(
            ["git", "-C", top, "status", "--porcelain=v1", "-z", "--untracked-files=all"],
            capture_output=True,
            text=True,
            timeout=60,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        _unknown("biome format", top, [str(exc)])
        return None
    if out.returncode:
        _unknown("biome format", top, out.stderr.strip().splitlines())
        return None
    paths, fields = [], out.stdout.split("\0")
    i = 0
    while i < len(fields):
        entry = fields[i]
        i += 1
        if len(entry) < 4:
            continue
        paths.append(entry[3:])
        if entry[0] in "RC":
            i += 1  # a rename or copy carries its source as the next field
    return paths


def _biome_dirt(project: str) -> list[str]:
    try:
        top = subprocess.run(
            ["git", "-C", project, "rev-parse", "--show-toplevel"],
            capture_output=True,
            text=True,
            timeout=60,
        ).stdout.strip()
    except (OSError, subprocess.SubprocessError) as exc:
        _unknown("biome format", project, [str(exc)])
        return []
    if not top:
        return []
    changed = _changed_paths(top)
    if not changed:
        return []
    dirt: list[str] = []
    for root in FORMAT_ROOTS:
        base = Path(top) / root
        # A deleted path is changed but has no bytes to format.
        files = [
            p[len(root) + 1:] for p in changed
            if p.startswith(root + "/") and (Path(top) / p).is_file()
        ]
        if not files:
            continue
        if not any((base / c).is_file() for c in BIOME_CONFIGS):
            print(
                f"commit-fmt-guard: {len(files)} changed file(s) under {root}/ not "
                f"format-checked: {root}/ declares no biome config.",
                file=sys.stderr,
            )
            continue
        biome = base / "node_modules" / ".bin" / "biome"
        try:
            result = subprocess.run(
                # `--files-ignore-unknown` skips what biome does not format, and
                # `--no-errors-on-unmatched` accepts a list the config's includes
                # empty entirely: both are what `.` does implicitly.
                [str(biome), "format", "--files-ignore-unknown=true",
                 "--no-errors-on-unmatched", *files],
                cwd=base,
                capture_output=True,
                text=True,
                timeout=120,
            )
        except (OSError, subprocess.SubprocessError) as exc:
            _unknown("biome format", str(base), [str(exc)])
            continue
        if result.returncode == 0:
            continue
        # biome prints the run summary to stdout and each diagnostic to stderr,
        # so a stdout-only parse finds no diff and the arm never denies.
        diffs, unparseable = _biome_diffs(result.stdout + "\n" + result.stderr)
        if unparseable:
            _unknown("biome format", str(base),
                     [f"cannot parse {root}/{p}" for p in unparseable])
        elif not diffs:
            # A config error, an unusable binary.
            _unknown("biome format", str(base),
                     (result.stderr or result.stdout).strip().splitlines())
        dirt += [f"{root}/{d}" for d in diffs]
    return dirt


def main() -> int:
    try:
        payload = json.load(sys.stdin)
    except (json.JSONDecodeError, ValueError) as exc:
        _log(f"unparseable payload: {exc}")
        return ALLOW

    if (payload.get("tool_name") or payload.get("tool")) != "Bash":
        return ALLOW

    command = (payload.get("tool_input") or {}).get("command") or ""
    if not isinstance(command, str) or not _is_commit(command):
        return ALLOW

    project = _commit_repo(command) or payload.get("cwd") \
        or os.environ.get("CLAUDE_PROJECT_DIR") or "."
    rust, biome = _rust_dirt(project), _biome_dirt(project)
    if not rust and not biome:
        return ALLOW

    lines = ["DENIED: this commit would carry unformatted bytes into history."]
    if rust:
        lines += ["rustfmt-dirty:"] + [f"  {name}" for name in rust]
        lines.append("Run `cargo fmt --all`, re-run the affected tests.")
    if biome:
        lines += ["biome-dirty (changed files):"] + [f"  {name}" for name in biome]
        lines.append("Run `biome format --write <file>` from the file's app dir.")
    lines.append("Then commit.")
    print("\n".join(lines), file=sys.stderr)
    return DENY


if __name__ == "__main__":
    sys.exit(main())
