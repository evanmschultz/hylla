"""Deny a shell pipe into `head` or `tail`: `rg x | head`, `git log | tail -5`.

`head` and `tail` CUT a tool's result, and a cut result hides how much was cut: what
reads as "nothing more" is then a claim from absence. No pipe is needed — an oversized
tool result is saved to a file whole, and a bounded pass says what it dropped.

A HOOK CANNOT COMPLETE THAT RULE. It reads one command string, so a payload handed to
another shell (`sh -c 'rg x | head'`), a saved script (`bash gate.sh` — one opaque
token), a command word no reader can name (built by an expansion, or behind `sudo`),
and a `>(...)` body behind a segment that will not tokenize (an unclosed quote before
it — a line no shell runs) are not judged. A here-document's body is its command's
DATA, cut out before this reads the line, so text that only mentions a pipe never
runs as one. A segment that will not tokenize is a miss, never a wrong refusal.
"""

import json
import os
import re
import sys

from shell_words import (SUBST, _mask_substitutions, _prerender, _segment_tokens,
                         _segments_with_separators, bound_expansion,
                         command_word_indices)
from tcc_guard import _cut_heredocs

MAX_DEPTH = 8
# The words a pipe must not feed. Launchers around them are resolved by
# command_word_indices, so `env head` and `nice -n 5 head` are head.
CUTTERS = frozenset({"head", "tail"})


def _first_command_word(tokens):
    """The word the shell runs as this segment's command, or None when no reader can
    name it."""
    for k in command_word_indices(tokens):
        if k is None:
            return None
        return os.path.basename(tokens[k])
    return None


# A redirection operator word, with or without its fd prefix: `>`, `>>`, `2>`,
# `>|`, and bash's both-streams `&>` and `&>>` — all of them feed the target
# word that follows. The target word may stand beside it (`> >(...)`) or be
# glued by shlex when written unspaced (`>>(...)`).
_REDIR_OP = re.compile(r"^(?:\d*(?:>>|>\||>)|&>>|&>)$")
_REDIR_OP_GLUED = re.compile(r"^(?:\d*(?:>>|>\||>)|&>>|&>)\x01SUBST\x01$")


def _subst_fed(masked, bodies):
    """The raw body of every `>(...)` a redirection on this line feeds, in the
    order the SUBSTs stand in `masked` — the same left-to-right order
    `_mask_substitutions` appended them to `bodies`. A process substitution
    written with no redirection before it (`echo >(head)`) and one opened for
    reading (`diff <(sort a) b`) mask with no operator word, so neither is fed
    and both are left alone."""
    fed, ordinal = [], 0
    for segment, _ in _segments_with_separators(masked):
        tokens = _segment_tokens(segment)
        if tokens is None:
            ordinal += segment.count(SUBST)
            continue
        for i, t in enumerate(tokens):
            hits = t.count(SUBST)
            if not hits:
                continue
            if _REDIR_OP_GLUED.match(t) or (
                    t == SUBST and i and _REDIR_OP.match(tokens[i - 1])):
                if ordinal < len(bodies):
                    fed.append(bodies[ordinal])
            ordinal += hits
    return fed


def _scan(masked):
    """The `head` or `tail` a pipe on this line feeds, or None. Only a segment
    ended by `|` hands the next command its stdin — `&&` and `||` end nothing,
    and `|&` yields `|` then an empty segment, so the next NON-EMPTY segment is
    read."""
    parts = _segments_with_separators(masked)
    for k in range(len(parts)):
        if parts[k][1] != "|":
            continue
        nxt = k + 1
        while nxt < len(parts) and not parts[nxt][0].strip():
            nxt += 1
        if nxt >= len(parts):
            continue
        tokens = _segment_tokens(parts[nxt][0])
        if tokens is None:
            continue
        word = _first_command_word(tokens)
        if word in CUTTERS:
            return word
    return None


def _judge(command, depth=0):
    """The `head` or `tail` a pipe this text holds feeds, or None. A command
    substitution RUNS its body, so each body is judged as a line of its own —
    which also reaches a pipe inside a `>(...)` body. A redirection into a
    `>(...)` body feeds it the stream a pipe would, so the body's own first
    command word is read as the fed one."""
    if depth > MAX_DEPTH:
        return None
    masked, bodies = _mask_substitutions(_prerender(_cut_heredocs(command, {})))
    for body in bodies:
        found = _judge(body, depth + 1)
        if found:
            return found
    for fed in _subst_fed(masked, bodies):
        tokens = _segment_tokens(fed)
        if tokens is None:
            continue
        word = _first_command_word(tokens)
        if word in CUTTERS:
            return word
    return _scan(masked)


def offending(command):
    """The `head` or `tail` this command — or a name it binds to a literal, expanded —
    pipes into, or None."""
    found = _judge(command)
    if not found:
        expanded = bound_expansion(command)
        if expanded:
            found = _judge(expanded)
    return found


def main():
    try:
        event = json.load(sys.stdin)
    except Exception:
        return 0
    if event.get("tool_name") != "Bash":
        return 0
    command = (event.get("tool_input") or {}).get("command", "")
    found = offending(command)
    if not found:
        return 0
    print(json.dumps({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": (
            f"this pipes into `{found}`, which cuts the result and hides how much was "
            "cut. Count first (`rg -c`, `rg -l`), narrow the path or pattern; use "
            "`git log -n`; read a saved big result with `jq` or Read in parts. If a "
            "cut is still made, the report says \"N of M shown\"."),
    }}))
    return 0


if __name__ == "__main__":
    sys.exit(main())