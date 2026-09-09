#!/usr/bin/env python3
"""Deny `git commit` while the tree is rustfmt-dirty.

WHY: the wave gate's fmt step runs once, at the end, on the accumulated tree.
A builder's output lands fmt-dirty, the orchestrator commits it, and the miss
surfaces hours later attributed to whichever commit happens to be under review.
Binding the check to the commit puts the failure next to its cause.

DENIES only on PARSED rustfmt diffs. Every other outcome — no manifest, absent
rustfmt component, a broken toolchain, an unreadable payload — ALLOWS and logs
the real error, because this guard is a convenience and not a capability
boundary; `subagent_gate.py` is the boundary and fails closed. Denying on an
unrecognised cargo failure would hard-stop the only actor permitted to commit,
and would report a cause that is not the real one.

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


def _segments(command: str) -> list[list[str]]:
    """Command text -> token lists, one per shell command.

    Newlines separate commands in a shell script, so each line is lexed on its
    own; a lexer treating them as whitespace would fuse `git status` and a
    following `git commit` into one segment and miss the commit.
    """
    out: list[list[str]] = []
    for line in command.splitlines():
        if not line.strip():
            continue
        try:
            lexer = shlex.shlex(line, posix=True, punctuation_chars=True)
            lexer.whitespace_split = True
            tokens = list(lexer)
        except ValueError:
            # Unbalanced quotes. A raw split would turn quoted MENTIONS of a
            # commit into matches, so skip the line and log rather than guess.
            _log(f"unlexable segment, not inspected: {line!r}")
            continue
        current: list[str] = []
        for token in tokens:
            if token in OPERATORS:
                if current:
                    out.append(current)
                current = []
                continue
            current.append(token)
        if current:
            out.append(current)
    return out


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
    return any(_segment_is_commit(tokens) for tokens in _segments(command))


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
    try:
        result = subprocess.run(
            ["cargo", "fmt", "--all", "--", "--check"],
            cwd=project,
            capture_output=True,
            text=True,
            timeout=120,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        _log(f"cargo fmt did not run in {project}: {exc}")
        return ALLOW

    if result.returncode == 0:
        return ALLOW

    diffs = _rustfmt_diffs(result.stdout)
    if not diffs:
        # Nonzero WITHOUT parsed diffs is not dirt: no manifest (the bare
        # orchestration root has none), a missing rustfmt component, a broken
        # toolchain. Surface the real error and let the commit through.
        detail = (result.stderr or result.stdout).strip().splitlines()
        _log(f"cargo fmt failed in {project} for a non-dirt reason: {detail[:2]}")
        print(
            "commit-fmt-guard: could not determine formatting state; allowing the commit.\n"
            + "\n".join(f"  {line}" for line in detail[:3]),
            file=sys.stderr,
        )
        return ALLOW

    listed = "\n".join(f"  {name}" for name in diffs)
    print(
        "DENIED: the tree is rustfmt-dirty, so this commit would carry "
        "unformatted bytes into history.\n"
        f"{listed}\n"
        "Run `cargo fmt --all`, re-run the affected tests, then commit.",
        file=sys.stderr,
    )
    return DENY


if __name__ == "__main__":
    sys.exit(main())
