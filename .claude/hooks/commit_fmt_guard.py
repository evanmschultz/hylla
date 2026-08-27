#!/usr/bin/env python3
"""Deny `git commit` while the tree is rustfmt-dirty.

WHY: the wave gate's fmt step runs once, at the end, on the accumulated tree.
A builder's output lands fmt-dirty, the orchestrator commits it, and the miss
surfaces hours later attributed to whichever commit happens to be under review.
Binding the check to the commit puts the failure next to its cause.

FAILS OPEN on any internal error, and that is deliberate: this guard is a
convenience, not a capability boundary. `.claude/hooks/subagent_gate.py` is the
boundary and fails closed. A bug here that blocked every commit would cost more
than the fmt-dirty commit the wave gate still catches.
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


def _log(message: str) -> None:
    try:
        with ERROR_LOG.open("a", encoding="utf-8") as handle:
            handle.write(f"{message}\n")
    except OSError:
        pass


def _segment_is_commit(tokens: list[str]) -> bool:
    # Structural, never a substring search: `echo "git commit"` must not match,
    # and after shlex.split its payload is ONE token, so position is what
    # distinguishes a real invocation from text that merely says one.
    index = 0
    while index < len(tokens) and ENV_ASSIGN.match(tokens[index]):
        index += 1
    if index >= len(tokens):
        return False
    if Path(tokens[index]).name != "git":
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
    try:
        segments = re.split(r"(?:&&|\|\||;|\|)", command)
    except (TypeError, re.error):
        return False
    for segment in segments:
        try:
            tokens = shlex.split(segment)
        except ValueError:
            # Unbalanced quotes: fall back to a raw split rather than silently
            # skipping what may be a real commit.
            tokens = segment.split()
        if tokens and _segment_is_commit(tokens):
            return True
    return False


def main() -> int:
    try:
        payload = json.load(sys.stdin)
    except (json.JSONDecodeError, ValueError) as exc:
        _log(f"unparseable payload: {exc}")
        return ALLOW

    tool = payload.get("tool_name") or payload.get("tool")
    if tool != "Bash":
        return ALLOW

    command = (payload.get("tool_input") or {}).get("command") or ""
    if not isinstance(command, str) or not _is_commit(command):
        return ALLOW

    project = payload.get("cwd") or os.environ.get("CLAUDE_PROJECT_DIR") or "."
    try:
        result = subprocess.run(
            ["cargo", "fmt", "--all", "--", "--check"],
            cwd=project,
            capture_output=True,
            text=True,
            timeout=120,
        )
    except (OSError, subprocess.SubprocessError) as exc:
        _log(f"cargo fmt did not run: {exc}")
        return ALLOW

    if result.returncode == 0:
        return ALLOW

    files = sorted({
        line.split("Diff in ", 1)[1].rsplit(":", 1)[0]
        for line in result.stdout.splitlines()
        if line.startswith("Diff in ")
    })
    listed = "\n".join(f"  {name}" for name in files) or "  (see cargo fmt output)"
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
