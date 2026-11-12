"""Only the orchestrator writes to the board; agents may only read it.

The board is the developer's channel to the orchestrator, and every write can
reach his phone. Workflow agents inherit the session's MCP servers, so without
this they could create, comment, ask, move or archive cards.

Every board tool is declared once in BOARD_TOOLS as a read or a write, and an
agent gets the reads alone. A tool the table does not name is refused, so a tool
added to the server later stays refused until it is declared here. A board
search is a read only in keyword mode: vector and mixed first embed card text,
which writes work.db and sends that text to a model, so an agent gets keyword
alone and any mode this guard cannot read as keyword is refused. Input that does
not parse as a hook event is denied too, since it cannot be shown to be the
orchestrator's. This is a convenience, not a boundary; the effect-level compare
after each dispatch is the boundary.

board_write_guard_test.py checks the table against the MCP registry's own
`mutating` flag for every board tool it declares.
"""

import json
import sys

MCP_PREFIX = "mcp__hylla_board__"
READ, WRITE, KEYWORD_READ = "read", "write", "keyword read"
BOARD_TOOLS = {
    "hylla_card_get": READ,
    "hylla_card_children": READ,
    "hylla_card_history": READ,
    "hylla_card_outline": READ,
    "hylla_board_get": READ,
    "hylla_board_entry_get": READ,
    "hylla_board_columns": READ,
    "hylla_board_pending": READ,
    "hylla_settings_board_delivery_get": READ,
    "hylla_settings_board_catchup_get": READ,
    "hylla_board_next": READ,
    "hylla_board_holes": READ,
    "hylla_board_queue": READ,
    "hylla_card_assignments": READ,
    "hylla_settings_board_search_get": READ,
    "hylla_settings_board_sync_get": READ,
    "hylla_settings_board_sessions_get": READ,
    "hylla_settings_board_queue_get": READ,
    "hylla_board_search": KEYWORD_READ,
    "hylla_card_create": WRITE,
    "hylla_card_comment": WRITE,
    "hylla_card_ask": WRITE,
    "hylla_card_outcome": WRITE,
    "hylla_card_ack": WRITE,
    "hylla_card_ack_batch": WRITE,
    "hylla_card_batch": WRITE,
    "hylla_card_move": WRITE,
    "hylla_card_pin": WRITE,
    "hylla_card_edit": WRITE,
    "hylla_card_patch": WRITE,
    "hylla_assignment_set": WRITE,
    "hylla_assignment_report": WRITE,
    "hylla_board_available": WRITE,
    "hylla_card_style": WRITE,
    "hylla_card_reparent": WRITE,
    "hylla_card_archive": WRITE,
    "hylla_card_unarchive": WRITE,
    "hylla_card_attach": WRITE,
    "hylla_card_delete": WRITE,
    "hylla_board_purge_archived": WRITE,
    "hylla_board_batch": WRITE,
    "hylla_board_column_change": WRITE,
    "hylla_question_ask": WRITE,
    "hylla_question_answer": WRITE,
    "hylla_settings_board_delivery_set": WRITE,
    "hylla_settings_board_catchup_set": WRITE,
    "hylla_settings_board_search_set": WRITE,
    "hylla_settings_board_sync_set": WRITE,
    "hylla_settings_board_sessions_set": WRITE,
    "hylla_settings_board_queue_set": WRITE,
}


def keyword_search(tool_input) -> bool:
    if not isinstance(tool_input, dict):
        return False
    mode = tool_input.get("mode")
    return mode is None or mode == "keyword"


def reads() -> str:
    return ", ".join(sorted(n for n, kind in BOARD_TOOLS.items() if kind == READ))


def decision(event: dict) -> str | None:
    if not (event.get("agent_id") or event.get("agent_type")):
        return None
    tool = event.get("tool_name") or ""
    if not tool.startswith(MCP_PREFIX):
        return None
    name = tool[len(MCP_PREFIX) :]
    kind = BOARD_TOOLS.get(name)
    if kind == READ:
        return None
    if kind == KEYWORD_READ:
        if keyword_search(event.get("tool_input")):
            return None
        return (
            f"`{tool}` is allowed for agents only in keyword mode (omit `mode` or pass "
            "\"keyword\"): vector and mixed embed card text first, which writes the board's "
            "store and sends that text to a model."
        )
    if kind == WRITE:
        return (
            f"`{tool}` is refused for agents: only the orchestrator writes to the board. "
            f"Agents may read with {reads()}, or a keyword hylla_board_search."
        )
    return (
        f"`{tool}` is refused for agents: board_write_guard.py's BOARD_TOOLS does not declare "
        f"it a read or a write, and an undeclared tool is refused. Agents may read with "
        f"{reads()}, or a keyword hylla_board_search."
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
