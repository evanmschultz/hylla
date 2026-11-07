"""Deny `rg` short-flag clusters that silently rewrite matches.

ripgrep's `-r` takes an ARGUMENT, so `-rn` parses as `--replace n`: every match
becomes the literal `n`, line numbers are never enabled, and the output is
byte-shaped like a corrupted tool. grep's `-rn` means recursive+line-numbers, so
the muscle memory is wrong here and the failure is silent — it produced three
false readings in one session, including a fabricated absence claim.

Recursion is ripgrep's default; `-n` alone is the whole flag.
"""

import json
import re
import sys

# The resolver every Bash hook shares: `R=rg; $R -rn x` runs rg. The segment
# splitter is shared for the same reason: every hook must cut a line where the
# shell does.
from shell_words import _segment_tokens, bound_expansion, split_segments

# A cluster whose FIRST letter is r consumes the rest as the replacement text.
# `-r n` (separate argument) is a deliberate replace and is allowed through.
CLUSTER = re.compile(r"^-r.+$")
# `-e`/`--regexp` takes its pattern as the next word, so that word is a
# PATTERN, never a flag — the muscle-memory shape `-realapp` is one.
REGEXP_LONG = re.compile(r"^--regexp(?:=(?P<glued>.+))?$")
REGEXP_SHORT = re.compile(r"^-e(?P<glued>.+)?$")


def _pattern_span(tokens: list[str], i: int) -> int | None:
    """Index past the `-e`/`--regexp` at `i` and the pattern it takes, or None
    when no such word stands there. ONE match decides both, so a word the loop
    recognises can never fail to advance: this is a PreToolUse hook, and a loop
    that cannot move stalls every Bash call until the runner times it out."""
    m = REGEXP_LONG.match(tokens[i]) or REGEXP_SHORT.match(tokens[i])
    if m is None:
        return None
    if m.group("glued") is not None or i + 1 >= len(tokens):
        return i + 1
    return i + 2


def _offending(command: str) -> list[str]:
    """Clusters that reach rg itself. Only words after `rg` in the SAME simple
    command are its argv; `rg x .; rm -rf y` hands `-rf` to rm, not to rg, so
    the line is cut at every separator the shell acts on (`; & | && ||`,
    newline, a glued one too) and at unquoted parens before any word is judged.

    A word after `-e`/`--regexp` is the pattern it takes, never a flag, so it is
    skipped before a cluster is looked for; `--` ends the flags, so every word
    after it (the first one is the pattern) is data too. Other value-taking
    flags (`-g`, `-t`, `-f`) are not modelled: a value after one can still be
    refused wrongly.
    """
    hits = []
    for segment in split_segments(command):
        tokens = _segment_tokens(segment)
        if tokens is None:
            continue
        rg = False
        i = 0
        while i < len(tokens):
            token = tokens[i]
            if token in {"rg", "/opt/homebrew/bin/rg", "/usr/local/bin/rg"}:
                rg = True
                i += 1
                continue
            if token in {"(", ")"}:
                rg = False
                i += 1
                continue
            if rg:
                if token == "--":
                    rg = False
                    i += 1
                    continue
                past = _pattern_span(tokens, i)
                if past is not None:
                    i = past
                    continue
                if CLUSTER.match(token):
                    hits.append(token)
            i += 1
    return hits


def offending(command: str) -> list[str]:
    """The clusters this command hands to rg — and the same command with every
    name it binds to a literal, expanded."""
    expanded = bound_expansion(command)
    return _offending(command) + (_offending(expanded) if expanded else [])


def main() -> int:
    try:
        event = json.load(sys.stdin)
    except Exception:
        return 0
    if event.get("tool_name") != "Bash":
        return 0
    command = (event.get("tool_input") or {}).get("command", "")
    hits = offending(command)
    if not hits:
        return 0
    flag = hits[0]
    print(
        json.dumps(
            {
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": (
                        f"`{flag}` is ripgrep's --replace: every match becomes "
                        f"`{flag[2:]}` and no line numbers appear. That is grep's "
                        "spelling, not ripgrep's. Recursion is already the default "
                        "— use `rg -n`. For a real replacement pass it separately: "
                        "`rg -r <text>`."
                    ),
                }
            }
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
