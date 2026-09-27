"""Every spelling of `git worktree add` is refused; everything else passes."""

import json
import subprocess
import sys
from pathlib import Path

GUARD = Path(__file__).with_name("lane_mint_guard.py")


def decide(command: str, tool: str = "Bash") -> str:
    out = subprocess.run(
        [sys.executable, "-B", str(GUARD)],
        input=json.dumps({"tool_name": tool, "tool_input": {"command": command}}),
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    return "deny" if '"deny"' in out else "allow"


DENIED = [
    "git worktree add ../lanes/wt-x -b work/x HEAD",
    "git -C /repo worktree add ../lanes/wt-x",
    "git -c core.x=y worktree add ../lanes/wt-x",
    "cd /repo && git worktree add -q ../lanes/wt-x -b work/x HEAD && echo ok",
    "echo hi; git worktree add x",
    "/usr/bin/git worktree add x",
    "git --no-pager worktree add x",
    "echo hi\ngit worktree add x",
    "(git worktree add x)",
    "true&&git worktree add x",
    "bash -c 'git worktree add x'",
    "sh -c \"cd /r && git -C . worktree add x\"",
]

ALLOWED = [
    "python3 -B .claude/tools/lanes.py new boardproto",
    "git worktree list",
    "git worktree remove ../lanes/wt-x",
    "git -C ../lanes/wt-x status --short",
    "rg -n 'worktree add' .claude/tools",
    "git log --oneline -1",
    "board.py comment abc --body \"lanes made with a bare 'git worktree add' built cold\"",
    "git commit -m 'refuse git worktree add'",
]


def main() -> int:
    failures = [f"should DENY: {c}" for c in DENIED if decide(c) != "deny"]
    failures += [f"should ALLOW: {c}" for c in ALLOWED if decide(c) != "allow"]
    if decide("git worktree add x", tool="Read") != "allow":
        failures.append("should ALLOW: non-Bash tool")
    for line in failures:
        print(line)
    print(f"lane_mint_guard: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
