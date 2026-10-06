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

# The resolver every Bash hook shares: `R=rg; $R -rn x` runs rg, and the
# subagent gate allows a command word spelled that way. The segment splitter is
# shared for the same reason: every hook must cut a line where the shell does.
from subagent_gate import _segment_tokens, bound_expansion, split_segments

# A cluster whose FIRST letter is r consumes the rest as the replacement text.
# `-r n` (separate argument) is a deliberate replace and is allowed through.
CLUSTER = re.compile(r"^-r.+$")


def offending(command: str) -> list[str]:
    expanded = bound_expansion(command)
    return _offending(command) + (_offending(expanded) if expanded else [])


def _offending(command: str) -> list[str]:
    """Clusters that reach rg itself. Only words after `rg` in the SAME simple
    command are its argv; `rg x .; rm -rf y` hands `-rf` to rm, not to rg, so
    the line is cut at every separator the shell acts on (`; & | && ||`,
    newline, a glued one too) and at unquoted parens before any word is judged.
    """
    hits = []
    for segment in split_segments(command):
        tokens = _segment_tokens(segment)
        if tokens is None:
            continue
        rg = False
        for token in tokens:
            if token in {"rg", "/opt/homebrew/bin/rg", "/usr/local/bin/rg"}:
                rg = True
                continue
            if token in {"(", ")"}:
                rg = False
                continue
            if rg and CLUSTER.match(token):
                hits.append(token)
    return hits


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
