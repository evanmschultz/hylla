"""Agents read the board and never write it; the orchestrator is untouched."""

import json
import subprocess
import sys
from pathlib import Path

GUARD = Path(__file__).with_name("board_write_guard.py")
DATA = '--data-dir "$HOME/Library/Application Support/io.hylla.app"'


def decide(tool: str, command: str = "", agent: bool = True) -> str:
    event = {"tool_name": tool, "tool_input": {"command": command} if command else {}}
    if agent:
        event["agent_id"] = "a1"
    out = subprocess.run(
        [sys.executable, "-B", str(GUARD)],
        input=json.dumps(event),
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    return "deny" if '"deny"' in out else "allow"


READ = "python3 -B .claude/tools/board.py --data-dir /x --as orchestrator get 4eb59a33"

AGENT_DENIED_BASH = [
    "python3 -B .claude/tools/board.py --as orchestrator comment abc --body hi",
    "python3 -B .claude/tools/board.py ask --card abc --title t --body b",
    "python3 -B .claude/tools/board.py create --title t",
    "python3 -B .claude/tools/board.py move abc done",
    "python3 -B .claude/tools/board.py archive abc",
    READ + " && python3 -B .claude/tools/board.py move abc done",
    READ + "; python3 -B .claude/tools/board.py move abc done",
    READ + " | tee out",
    "python3 -B .claude/tools/board.py $(echo move) abc done",
    "python3 -B .claude/tools/board.py --as orchestrator",
    "bash -c 'python3 -B .claude/tools/board.py move abc done'",
    "python3 -B .claude/tools/board.py --data-dir get move abc done",
    "python3 .claude/tools/board.py move abc done",
    "python3 -c 'import runpy' .claude/tools/board.py move",
]

AGENT_ALLOWED_BASH = [
    READ,
    f"NTFY_TOKEN= python3 -B .claude/tools/board.py --as orchestrator list",
    "python3 -B .claude/tools/board.py --json list",
    "cargo nextest run -p hylla-work",
    "rg -n board_py src",
]


def main() -> int:
    failures = []
    for command in AGENT_DENIED_BASH:
        if decide("Bash", command) != "deny":
            failures.append(f"agent should be DENIED: {command}")
    for command in AGENT_ALLOWED_BASH:
        if decide("Bash", command) != "allow":
            failures.append(f"agent should be ALLOWED: {command}")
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
    if decide("Bash", "python3 -B .claude/tools/board.py move abc done", agent=False) != "allow":
        failures.append("orchestrator should be ALLOWED to write")
    if decide("mcp__hylla_board__hylla_card_comment", agent=False) != "allow":
        failures.append("orchestrator should be ALLOWED the MCP write")
    for line in failures:
        print(line)
    print(f"board_write_guard: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
