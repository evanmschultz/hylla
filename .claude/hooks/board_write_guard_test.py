"""Agents read the board and never write it; the orchestrator is untouched; unreadable input
is refused. An optional argument names another copy of the guard to run the cases against."""

import json
import subprocess
import sys
from pathlib import Path

GUARD = Path(sys.argv[1]) if len(sys.argv) > 1 else Path(__file__).with_name("board_write_guard.py")


def run(stdin: str) -> str:
    out = subprocess.run(
        [sys.executable, "-B", str(GUARD)],
        input=stdin,
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    return "deny" if '"deny"' in out else "allow"


def decide(tool: str, agent: bool = True) -> str:
    event = {"hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": {}}
    if agent:
        event["agent_id"] = "a1"
    return run(json.dumps(event))


def main() -> int:
    failures = []
    for tool in ["hylla_card_comment", "hylla_card_ask", "hylla_card_create", "hylla_card_move",
                 "hylla_card_archive", "hylla_card_outcome", "hylla_gdd_commit", "hylla_ingest",
                 "hylla_admin_workflow_upsert", "hylla_some_future_tool"]:
        if decide("mcp__hylla_board__" + tool) != "deny":
            failures.append(f"agent should be DENIED: {tool}")
    for tool in ["hylla_card_get", "hylla_board_get"]:
        if decide("mcp__hylla_board__" + tool) != "allow":
            failures.append(f"agent should be ALLOWED: {tool}")
    if decide("mcp__hylla_researcher__hylla_search") != "allow":
        failures.append("other MCP servers are not this guard's business")
    if decide("mcp__hylla_board__hylla_card_comment", agent=False) != "allow":
        failures.append("orchestrator should be ALLOWED the MCP write")
    for label, stdin in [("empty input", ""), ("not JSON", "{oops"), ("a JSON list", "[1]"),
                         ("a JSON string", '"x"')]:
        if run(stdin) != "deny":
            failures.append(f"unreadable input should be DENIED: {label}")
    for line in failures:
        print(line)
    print(f"board_write_guard: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
