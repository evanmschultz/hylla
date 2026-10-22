"""Only the orchestrator writes to the board; agents may only read it.

The board is the developer's channel to the orchestrator, and every write can
reach his phone. Workflow agents inherit the session's MCP servers, so without
this they could create, comment, ask, move or archive cards.

The rule is an allowlist, so a tool added to the server later is refused: for a
subagent, any board MCP tool other than the reads is denied. A board search is a
read only in keyword mode: vector and mixed first embed card text, which writes
work.db and sends that text to a model, so an agent gets keyword alone and any
mode this guard cannot read as keyword is refused. Input that does not parse as
a hook event is denied too, since it cannot be shown to be the orchestrator's.
This is a convenience, not a boundary; the effect-level compare after each
dispatch is the boundary.
"""

import json
import sys

MCP_PREFIX = "mcp__hylla_board__"
MCP_READS = {"hylla_card_get", "hylla_board_get", "hylla_board_entry_get",
             "hylla_card_children", "hylla_board_columns"}
SEARCH = "hylla_board_search"


def keyword_search(tool_input) -> bool:
    if not isinstance(tool_input, dict):
        return False
    mode = tool_input.get("mode")
    return mode is None or mode == "keyword"


def decision(event: dict) -> str | None:
    if not (event.get("agent_id") or event.get("agent_type")):
        return None
    tool = event.get("tool_name") or ""
    if not tool.startswith(MCP_PREFIX):
        return None
    name = tool[len(MCP_PREFIX) :]
    if name in MCP_READS:
        return None
    if name == SEARCH:
        if keyword_search(event.get("tool_input")):
            return None
        return (
            f"`{tool}` is allowed for agents only in keyword mode (omit `mode` or pass "
            "\"keyword\"): vector and mixed embed card text first, which writes the board's "
            "store and sends that text to a model."
        )
    return (
        f"`{tool}` is refused for agents: only the orchestrator writes to the board. "
        "Agents may read with hylla_card_get, hylla_board_get or a keyword hylla_board_search."
    )


def main() -> int:
    try:
        event = json.load(sys.stdin)
    except ValueError as e:
        reason = f"board_write_guard could not read the hook input ({e}); refusing."
    else:
        if isinstance(event, dict):
            reason = decision(event)
        else:
            reason = "board_write_guard got hook input that is not a JSON object; refusing."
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
