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
    "python3 -B .claude/tools/lanes.py new x --allow-stale-seed",
    "CASCADE_MIN_FREE_GIB=8 python3 -B .claude/tools/lanes.py new x --allow-stale-seed > log 2>&1",
    "for j in a b; do python3 -B lanes.py new $j --allow-stale-seed; done",
    "bash -c 'python3 -B lanes.py new x --allow-stale-seed'",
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
    "python3 -B .claude/tools/lanes.py seed refresh",
    "rg -n 'allow.stale' .claude/tools/lanes.py",
    "board.py comment abc --body \"never pass --allow-stale-seed\"",
    "git commit -m 'refuse --allow-stale-seed'",
]


PRE_COMMIT = Path(__file__).resolve().parents[2] / ".githooks" / "pre-commit"


def pre_commit_advice_failures() -> list[str]:
    """The pre-commit refusal tells the reader how to start a lane. Advice this guard refuses sends
    them from one denial straight into another, so every command it prints must pass here."""
    lines = PRE_COMMIT.read_text(encoding="utf-8").splitlines()
    try:
        start = next(i for i, l in enumerate(lines) if "<<EOF" in l) + 1
        end = lines.index("EOF", start)
    except (StopIteration, ValueError):
        return [f"no <<EOF advice block found in {PRE_COMMIT}"]
    advice = [l.strip() for l in lines[start:end] if l.strip() and not l.strip().startswith("#")]
    out = [f"pre-commit advice is refused by the guard: {l}" for l in advice if decide(l) != "allow"]
    if not any("lanes.py new" in l for l in advice):
        out.append("pre-commit advice no longer names `lanes.py new`, the only way to mint a lane")
    return out


def main() -> int:
    failures = pre_commit_advice_failures()
    failures += [f"should DENY: {c}" for c in DENIED if decide(c) != "deny"]
    failures += [f"should ALLOW: {c}" for c in ALLOWED if decide(c) != "allow"]
    if decide("git worktree add x", tool="Read") != "allow":
        failures.append("should ALLOW: non-Bash tool")
    for line in failures:
        print(line)
    print(f"lane_mint_guard: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
