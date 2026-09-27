"""Only the orchestrator writes to the board; agents may only read a card.

The board is the developer's channel to the orchestrator, and every write can
reach his phone. Workflow agents inherit the session's MCP servers, so without
this they could create, comment, ask, move or archive cards.

The rule is an allowlist, so an unrecognised spelling refuses: for a subagent,
any board MCP tool other than the two reads is denied, and any shell command
naming board.py is denied unless it is exactly one `get` or `list` call.
This is a convenience, not a boundary; the effect-level compare after each
dispatch is the boundary.
"""

import json
import re
import shlex
import sys

MCP_PREFIX = "mcp__hylla_board__"
MCP_READS = {"hylla_card_get", "hylla_board_get"}
CLI_READS = {"get", "list"}
# Flags of board.py that take a value, so the value is not mistaken for the verb.
VALUED_FLAGS = {"--data-dir", "--as"}
# Any of these means more than one command, or a substitution the hook cannot see through.
SHELL_META = re.compile(r"[;&|`$<>\n\\]|\(")
ENV_ASSIGN = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=\S*$")


def cli_is_read(command: str) -> bool:
    if SHELL_META.search(command):
        return False
    try:
        tokens = shlex.split(command)
    except ValueError:
        return False
    while tokens and ENV_ASSIGN.match(tokens[0]):
        tokens = tokens[1:]
    board_at = [i for i, t in enumerate(tokens) if t.endswith("board.py")]
    if len(board_at) != 1:
        return False
    head = tokens[: board_at[0]]
    if not head or not re.fullmatch(r"(.*/)?python3?(\.\d+)?", head[0]):
        return False
    if any(t != "-B" for t in head[1:]):
        return False
    rest = tokens[board_at[0] + 1 :]
    i = 0
    while i < len(rest):
        token = rest[i]
        if token in VALUED_FLAGS:
            i += 2
            continue
        if token == "--json":
            i += 1
            continue
        return token in CLI_READS
    return False


def decision(event: dict) -> str | None:
    if not (event.get("agent_id") or event.get("agent_type")):
        return None
    tool = event.get("tool_name") or ""
    if tool.startswith(MCP_PREFIX):
        if tool[len(MCP_PREFIX) :] in MCP_READS:
            return None
        return (
            f"`{tool}` is refused for agents: only the orchestrator writes to the board. "
            "Agents may read a card with hylla_card_get or hylla_board_get."
        )
    if tool == "Bash":
        command = (event.get("tool_input") or {}).get("command", "")
        if "board.py" in command and not cli_is_read(command):
            return (
                "Agents may only READ the board: one plain `python3 -B .claude/tools/board.py "
                "[--data-dir D] [--as A] get|list ...` call, nothing chained. "
                "Only the orchestrator writes to the board."
            )
    return None


def main() -> int:
    try:
        event = json.load(sys.stdin)
    except Exception:
        return 0
    reason = decision(event)
    if reason is None:
        return 0
    print(
        json.dumps(
            {
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": reason,
                }
            }
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
