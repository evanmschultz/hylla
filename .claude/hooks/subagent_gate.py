#!/usr/bin/env python3
"""subagent_gate.py — PreToolUse gate: subagents get READ-ONLY git.

CLAUDE.md HARD RULE: the orchestrator (main session) is the SOLE actor that
may mutate git or the remote. Every subagent (Agent/Workflow-spawned — the
detection signal is top-level `agent_id`/`agent_type` in the hook stdin,
present only for subagent tool calls) is limited to read-only git.

Design: ALLOW-LIST, fail-closed for git. A Bash command is split on shell
separators (;, &&, ||, |, newline); any segment invoking `git` with a
subcommand outside the read-only set, or a mutating `gh` invocation, is
denied via permissionDecision=deny with a reason the agent can act on
(report BLOCKED to the orchestrator — never work around).

Non-git/gh commands pass through untouched (cargo/pnpm/etc. stay usable).
Main-session calls (no agent_id) pass through untouched.

Fail-safe: unexpected exceptions log to .claude/hooks/subagent_gate_errors.log
and exit 0 (no decision) — the gate never bricks the session. Malformed
GIT segments (unparseable) are DENIED, not allowed.

Wired in .claude/settings.json: PreToolUse, matcher "Bash".
"""

from __future__ import annotations

import json
import os
import re
import sys
import traceback
from pathlib import Path

# Read-only git subcommands subagents may run.
GIT_READONLY = frozenset({
    "diff", "status", "log", "show", "blame", "grep", "shortlog",
    "describe", "rev-parse", "rev-list", "ls-files", "ls-tree", "ls-remote",
    "cat-file", "count-objects", "reflog", "name-rev", "merge-base",
    "cherry", "whatchanged", "show-ref", "for-each-ref", "var", "version",
    "help", "check-ignore", "diff-tree", "diff-index",
})
# Subcommands allowed only with read-only forms.
GIT_CONDITIONAL = {
    "branch": re.compile(r"^(?:\s*(?:-[avr]+|--list|--show-current|"
                         r"--contains\s+\S+|--merged(?:\s+\S+)?|"
                         r"--no-merged(?:\s+\S+)?))*\s*$"),
    "worktree": re.compile(r"^\s*list\b"),
    "remote": re.compile(r"^\s*(?:-v|show\b.*)?\s*$"),
    "stash": re.compile(r"^\s*(?:list|show\b.*)\s*$"),
    "config": re.compile(r"^\s*(?:--get\S*|--list|-l)\b"),
    "tag": re.compile(r"^\s*(?:-l\b.*|--list\b.*|-n\d*\s*)?$"),
}

GH_MUTATING = re.compile(
    r"^\s*(?:pr\s+(?:create|merge|close|reopen|edit|ready|comment|review|"
    r"lock|unlock)|release\s+(?:create|delete|edit|upload)|"
    r"repo\s+(?:create|delete|edit|rename|archive|fork|sync)|"
    r"issue\s+(?:create|close|reopen|edit|comment|delete|lock|unlock)|"
    r"api\s+(?=.*(?:-X|--method)\s*(?:POST|PUT|PATCH|DELETE))|"
    r"workflow\s+(?:run|enable|disable)|secret\s|variable\s+(?:set|delete)|"
    r"label\s+(?:create|delete|edit)|cache\s+delete|auth\s)")

SEPARATORS = re.compile(r"(?:\|\||&&|;|\||\n)")
ENV_ASSIGN = re.compile(r"^\w+=(?:'[^']*'|\"[^\"]*\"|\S*)$")
# git global flags that take a value as the NEXT token
GIT_FLAG_WITH_ARG = frozenset({"-C", "-c", "--git-dir", "--work-tree",
                               "--namespace", "--exec-path"})


def deny(reason: str) -> int:
    print(json.dumps({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }}))
    return 0


def split_tokens(segment: str):
    # shlex-lite: good enough to find the command word + subcommand.
    try:
        import shlex
        return shlex.split(segment, posix=True)
    except ValueError:
        return None  # unparseable → caller denies if it mentions git


def git_segment_verdict(tokens) -> str | None:
    """Return a deny reason for one command segment, or None if allowed."""
    i = 0
    while i < len(tokens) and ENV_ASSIGN.match(tokens[i]):
        i += 1
    if i >= len(tokens):
        return None
    cmd = os.path.basename(tokens[i])
    if cmd == "gh":
        rest = " ".join(tokens[i + 1:])
        if GH_MUTATING.match(rest):
            first = rest.split()[0] if rest.split() else ""
            return (f"subagents may not mutate GitHub state (gh {first}). "
                    "Read-only gh only. Report BLOCKED to the orchestrator.")
        return None
    if cmd != "git":
        return None
    # skip git global flags
    j = i + 1
    while j < len(tokens):
        t = tokens[j]
        if t in GIT_FLAG_WITH_ARG:
            j += 2
            continue
        if t.startswith("--") and "=" in t:
            j += 1
            continue
        if t.startswith("-") and t not in ("--",):
            j += 1
            continue
        break
    if j >= len(tokens):
        return None  # bare `git` — harmless
    sub = tokens[j]
    rest = " ".join(tokens[j + 1:])
    if sub in GIT_READONLY:
        return None
    cond = GIT_CONDITIONAL.get(sub)
    if cond and cond.match(rest):
        return None
    return (f"read-only git for subagents: `git {sub}` is orchestrator-only "
            "(CLAUDE.md hard rule). Allowed: diff/status/log/show/blame/"
            "grep/rev-parse/ls-files/branch --list/worktree list/stash list/"
            "config --get. Do NOT work around; report BLOCKED to the "
            "orchestrator with what you needed.")


def main() -> int:
    cwd = os.getcwd()
    try:
        raw = sys.stdin.read()
        if not raw.strip():
            return 0
        hook_input = json.loads(raw)
        cwd = hook_input.get("cwd") or cwd
        if hook_input.get("hook_event_name") != "PreToolUse":
            return 0
        if hook_input.get("tool_name") != "Bash":
            return 0
        # Subagent detection: agent_id/agent_type present ONLY for subagents.
        if not (hook_input.get("agent_id") or hook_input.get("agent_type")):
            return 0  # main session (orchestrator) — unrestricted
        command = str((hook_input.get("tool_input") or {}).get("command", ""))
        if not command:
            return 0
        mentions_git = re.search(r"\b(git|gh)\b", command)
        if not mentions_git:
            return 0
        for segment in SEPARATORS.split(command):
            segment = segment.strip()
            if not segment:
                continue
            tokens = split_tokens(segment)
            if tokens is None:
                if re.search(r"\b(git|gh)\b", segment):
                    return deny("unparseable shell segment mentioning "
                                "git/gh — denied (read-only git for "
                                "subagents). Simplify the command.")
                continue
            reason = git_segment_verdict(tokens)
            if reason:
                return deny(reason)
        return 0
    except Exception:
        try:
            lp = Path(cwd) / ".claude" / "hooks" / "subagent_gate_errors.log"
            lp.parent.mkdir(parents=True, exist_ok=True)
            with lp.open("a", encoding="utf-8") as f:
                f.write(traceback.format_exc() + "\n")
        except Exception:
            pass
        return 0


if __name__ == "__main__":
    sys.exit(main())
