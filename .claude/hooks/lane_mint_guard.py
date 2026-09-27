"""Lanes are minted by lanes.py, never by a bare `git worktree add`.

A bare worktree gets no warm build dir, so its first cargo build compiles every
dependency from scratch. Six such lanes at once drove this 12-core host to a
load of 72 and timed out the developer's phone. `lanes.py new <job>` clones a
prebuilt seed instead, so a lane compiles only our own crates.

Any command whose git invocation reaches `worktree add` is refused, however it
is spelled; lanes.py runs git itself, as a subprocess this hook never sees.
"""

import json
import re
import shlex
import sys

# git options that take a separate value, so the value is not read as the subcommand.
VALUED = {"-C", "-c", "--git-dir", "--work-tree", "--namespace", "--exec-path"}
OPERATOR = re.compile(r"^[;&|()<>]+$")


def adds_worktree(command: str) -> bool:
    # Quoted text stays one token, so a message that merely names the command passes;
    # every bare `git` token is checked wherever it sits, so a newline or operator
    # cannot hide one.
    lexer = shlex.shlex(command, posix=True, punctuation_chars=True)
    lexer.whitespace_split = True
    try:
        tokens = list(lexer)
    except ValueError:
        return "worktree" in command and "add" in command
    for i, token in enumerate(tokens):
        # A shell's `-c` argument is a command line of its own.
        if i > 0 and tokens[i - 1] == "-c" and adds_worktree(token):
            return True
        if token != "git" and not token.endswith("/git"):
            continue
        rest = []
        for t in tokens[i + 1 :]:
            if OPERATOR.match(t):
                break
            rest.append(t)
        j = 0
        while j < len(rest) and rest[j].startswith("-"):
            j += 2 if rest[j] in VALUED else 1
        if rest[j : j + 2] == ["worktree", "add"]:
            return True
    return False


def main() -> int:
    try:
        event = json.load(sys.stdin)
    except Exception:
        return 0
    if event.get("tool_name") != "Bash":
        return 0
    command = (event.get("tool_input") or {}).get("command", "")
    if not adds_worktree(command):
        return 0
    print(
        json.dumps(
            {
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": (
                        "Mint lanes with `python3 -B .claude/tools/lanes.py new <job>`: it clones "
                        "prebuilt seeds so the lane compiles only our crates. A bare worktree "
                        "builds every dependency cold and overloads the machine. If a seed is "
                        "missing, run `lanes.py seed refresh --set <set>` first."
                    ),
                }
            }
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
