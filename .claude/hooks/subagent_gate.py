"""subagent_gate.py — PreToolUse, Bash: a subagent may not run a git or gh WRITE verb.

The orchestrator is the only actor that changes git history or the remote (HYLLA §6). A subagent's
tool call carries `agent_id` (or `agent_type`) in the hook input; for one, a command that runs a
listed write verb is denied and every other command passes. The main session is never judged.

A convenience, not a boundary (DL-288, DL-543): it reads a command string, so a git alias, a
script file or a program that runs git itself is invisible to it. The boundary is the effect-level
compare after each dispatch (HYLLA §6).

Every `git` or `gh` word in a segment is judged, not only the command word, so a launcher
(`xargs`, `sudo`, `timeout`, `find -exec`) does not hide one. Payloads handed to another shell
(`sh -c`, `eval`) and command substitutions are judged the same way. Input that does not parse, and
any error inside the gate for a subagent, denies.
"""

from __future__ import annotations

import json
import os
import re
import sys

from shell_words import (
    _mask_substitutions,
    _prerender,
    _segment_tokens,
    bound_expansion,
    split_segments,
)

SHELLS = frozenset({"sh", "bash", "zsh", "dash", "ksh", "fish"})
# git's own options that take the next word as their value when not glued with `=`.
GIT_VALUED = frozenset({"-C", "-c", "--git-dir", "--work-tree", "--namespace", "--config-env",
                        "--super-prefix", "--exec-path"})
GH_VALUED = frozenset({"-R", "--repo", "--hostname"})
# Nesting past this is refused rather than followed.
MAX_DEPTH = 4
# Last resort for text no tokenizer reads: whether git or gh could be in it at all.
NAMES_GIT = re.compile(r"(?<![\w.-])(git|gh)(?![\w.-])")


def _short_cluster(args, letters) -> bool:
    """True if a short-option word (`-b`, `-qb`, `-bname`) carries one of `letters`. A glued
    value can hold one too; that over-reads, and over-reading only refuses more."""
    return any(a.startswith("-") and not a.startswith("--") and set(a[1:]) & set(letters)
               for a in args)


def _git_verb(args):
    """(subcommand, its arguments) after git's own options, or (None, [])."""
    i = 0
    while i < len(args):
        a = args[i]
        if a in GIT_VALUED:
            i += 2
        elif a.startswith("-"):
            i += 1
        else:
            return a, args[i + 1:]
    return None, []


def _first_positional(args):
    return next((a for a in args if not a.startswith("-")), None)


def git_write(args) -> str | None:
    """The write a git argv (after `git`) performs, or None."""
    verb, rest = _git_verb(args)
    if verb in ("commit", "merge", "rebase", "reset", "push"):
        return f"git {verb}"
    if verb == "tag":
        # No name, or a list-mode option, is a listing; a name otherwise is a tag to create.
        listing = (_first_positional(rest) is None or any(a in ("-l", "--list") or a.startswith(
            ("--contains", "--no-contains", "--merged", "--no-merged", "--points-at"))
            for a in rest))
        if not listing or any(a in ("-d", "--delete") for a in rest):
            return "git tag (create or delete)"
    if verb == "checkout" and (_short_cluster(rest, "bB") or "--orphan" in rest):
        return "git checkout -b"
    if verb == "switch" and (_short_cluster(rest, "cC")
                             or any(a in ("--create", "--force-create") for a in rest)):
        return "git switch -c"
    if verb == "branch" and (_short_cluster(rest, "dDmM")
                             or any(a in ("--delete", "--move") for a in rest)):
        return "git branch -d/-D/-m"
    if verb == "stash":
        sub = _first_positional(rest)
        # A bare `git stash` (options or not) is `git stash push`.
        if sub in (None, "push", "save", "pop", "drop", "clear"):
            return f"git stash {sub or 'push'}"
    if verb == "worktree" and _first_positional(rest) in ("add", "remove"):
        return f"git worktree {_first_positional(rest)}"
    return None


def gh_write(args) -> str | None:
    """The write a gh argv (after `gh`) performs, or None."""
    words, i = [], 0
    while i < len(args):
        a = args[i]
        if a in GH_VALUED:
            i += 2
            continue
        if not a.startswith("-"):
            words.append(a)
        i += 1
    topic, verb = (words + [None, None])[:2]
    if topic == "pr" and verb in ("merge", "create"):
        return f"gh pr {verb}"
    if topic == "release" and verb not in ("view", "list", "download"):
        return f"gh release {verb or ''}".strip()
    if topic == "repo" and verb not in ("view", "list"):
        return f"gh repo {verb or ''}".strip()
    return None


def _shell_payload(args):
    """The command string a shell is handed with `-c`, or None."""
    for k, a in enumerate(args):
        if a.startswith("-") and not a.startswith("--") and "c" in a[1:]:
            return args[k + 1] if k + 1 < len(args) else None
    return None


def verdict(command: str, depth: int = 0) -> str | None:
    """The git or gh write `command` runs, or None."""
    if depth > MAX_DEPTH:
        return f"commands nested past depth {MAX_DEPTH}"
    text, bodies = _mask_substitutions(_prerender(command))
    for body in bodies:
        found = verdict(body, depth + 1)
        if found:
            return found
    expanded = bound_expansion(command) if depth == 0 else None
    for source in (text, expanded):
        if not source:
            continue
        for segment in split_segments(source):
            tokens = _segment_tokens(segment.strip())
            if tokens is None:
                if NAMES_GIT.search(segment):
                    return "a segment naming git or gh that does not parse"
                continue
            for j, token in enumerate(tokens):
                name, rest = os.path.basename(token), tokens[j + 1:]
                if name == "git":
                    found = git_write(rest)
                elif name == "gh":
                    found = gh_write(rest)
                elif name in SHELLS and _shell_payload(rest):
                    found = verdict(_shell_payload(rest), depth + 1)
                elif name == "eval":
                    found = verdict(" ".join(rest), depth + 1)
                else:
                    found = None
                if found:
                    return found
    return None


def deny(reason: str) -> int:
    print(json.dumps({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }}))
    return 0


def main() -> int:
    try:
        event = json.load(sys.stdin)
        if not isinstance(event, dict):
            raise ValueError("the hook input is not a JSON object")
    except ValueError as e:
        return deny(f"subagent_gate could not read the hook input ({e}); refusing.")
    if not (event.get("agent_id") or event.get("agent_type")):
        return 0
    if event.get("tool_name") != "Bash":
        return 0
    try:
        command = str((event.get("tool_input") or {}).get("command") or "")
        found = verdict(command)
    except Exception as e:  # noqa: BLE001 - a crash is not evidence the command is a read
        return deny(f"subagent_gate failed ({type(e).__name__}: {e}); refusing. Report BLOCKED "
                    "to the orchestrator.")
    if not found:
        return 0
    return deny(f"`{found}` is refused for subagents: only the orchestrator changes git history "
                "or the remote (HYLLA §6). Report what you need committed, merged or pushed to "
                "the orchestrator; do not re-spell the command to get past this.")


if __name__ == "__main__":
    sys.exit(main())
