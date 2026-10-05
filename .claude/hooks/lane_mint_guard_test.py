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
    "git worktree add ../x",
    "sh -c 'git worktree add ../x'",
    "bash -lc 'git worktree add ../x'",
    "env FOO=1 sh -c 'git worktree add ../x'",
    "/bin/zsh -c 'git -C . worktree add ../x'",
    "python3 -B /abs/.claude/tools/lanes.py new x --allow-stale-seed",
    "env X=1 python3 -B .claude/tools/lanes.py new x --allow-stale-seed",
    "sh -c 'python3 -B .claude/tools/lanes.py new x --allow-stale-seed'",
    "cd /r && python3 -B .claude/tools/lanes.py new x --allow-stale-seed",
    "./lanes.py new x --allow-stale-seed",
    "python3 -B lanes.py new x $(echo --allow-stale-seed)",
    "echo --allow-stale-seed | xargs python3 -B lanes.py new x",
    "F=--allow-stale-seed; python3 -B lanes.py new x $F",
    "L=.claude/tools/lanes.py; python3 -B $L new x --allow-stale-seed",
    "python3 -B lanes.py new x \"--allow-stale-seed\"",
    # The script can be named without the word lanes.py.
    "cd .claude/tools && python3 -B -m lanes new x --allow-stale-seed",
    "python3 -B .claude/tools/lane?.py new x --allow-stale-seed",
    "python3 -B .claude/tools/lane[s].py new x --allow-stale-seed",
    "python3 -B .claude/tools/*anes.py new x --allow-stale-seed",
    "python3 -B .claude/tools/lanes.p? new x --allow-stale-seed",
    "python3 -B .claude/tools/lanes.py new x --allow-stale-seed=1",
    "python3 -B .claude/tools/lanes.py new x `echo --allow-stale-seed`",
    # A reader's output can be carried into a program by a pipe or a substitution.
    "rg -o -- --allow-stale-seed f | xargs python3 -B -m lanes new x",
    "rg -n -- --allow-stale-seed docs/; python3 -B -m lanes new x --allow-stale-seed",
    "python3 -B -m lanes new x $(rg -o -- --allow-stale-seed f)",
    "rg -c x docs/ `python3 -B -m lanes new x --allow-stale-seed`",
    # A reader that can run a helper is no reader.
    "git -c core.pager='python3 -m lanes new x --allow-stale-seed' log",
    "git grep -O'python3 -m lanes new x --allow-stale-seed' foo",
    "R=rg; $R -- --allow-stale-seed f; python3 -m lanes new x",
    # Any shell, and any program handed a command line.
    "fish -c 'git worktree add ../x'",
    "fish -c'git worktree add ../x'",
    "fish --command='git worktree add ../x'",
    "tcsh -c 'git worktree add ../x'",
    "bash -c -- 'git worktree add ../x'",
    "eval 'git worktree add ../x'",
    "fish -c 'python3 -m lanes new x --allow-stale-seed'",
    "rg -c 'z' sh -c 'git worktree add ../x'",
    "x=`git worktree add ../x`",
    "echo `git worktree add ../x`",
    # A newline ends a command, so the next line is a program of its own.
    "rg -n x docs/\npython3 -B .claude/tools/lanes.py new x --allow-stale-seed",
    "rg -c z docs/\nfish -c'git worktree add ../x'",
    "rg -c z docs/\neval 'git worktree add ../x'",
    "rg -c z docs/\r\ngit worktree add ../x",
    # A `#` inside a word is no comment, so the rest of the line still runs.
    "rg x#y; python3 -B -m lanes new x --allow-stale-seed",
    # A substitution runs even inside double quotes, and even in a redirect target.
    "rg -c \"$(git worktree add ../x)\" docs/",
    "rg -c \"$(python3 -B .claude/tools/lanes.py new x --allow-stale-seed)\" docs/",
    "rg -n -- \"$(python3 -B -m lanes new x --allow-stale-seed)\" docs/",
    "grep -c x \"$(git worktree add ../x)\"",
    "rg -c \"`git worktree add ../x`\" docs/",
    "rg -c -- --allow-stale-seed docs/ > \"$(python3 -B -m lanes new x --allow-stale-seed)\"",
    "rg -c x docs/ <<< \"$(python3 -B -m lanes new x --allow-stale-seed)\"",
    "rg -c x \"$(echo \"$(git worktree add ../x)\")\" docs/",
    # git takes any unambiguous shortening of a long option.
    "git grep --open-files='python3 -B -m lanes new x --allow-stale-seed' -e x",
    "git grep --open='git worktree add ../x' -e x",
    "git grep --open-f 'python3 -B -m lanes new x --allow-stale-seed' -e x",
    # rg runs the program named by --hostname-bin.
    "rg --hostname-bin='python3 -B -m lanes new x --allow-stale-seed' x docs/",
    # A reader's output handed to a program that runs it.
    "rg -oN --no-filename 'git worktree add \\.\\./x' docs/ | sh",
    "rg -o 'worktree add ../x' f | xargs git",
    # A reader is a bare name found through PATH. A path runs whatever file sits there, so a
    # basename of rg, wc or git proves nothing about what it does with the flag.
    "/Volumes/HyllaBuild/hylla-lanetest-x/rg --allow-stale-seed",
    "/Volumes/HyllaBuild/hylla-lanetest-x/rg .claude/tools/lanes.py new x --allow-stale-seed",
    "./rg --allow-stale-seed",
    "./wc -- --allow-stale-seed",
    ".//rg --allow-stale-seed",
    "/usr/bin/grep -- --allow-stale-seed f",
    "/tmp/x/git grep -n -- --allow-stale-seed",
    "./git grep -n -- --allow-stale-seed",
    "/tmp/x/rg --allow-stale-seed; rg -n x docs/",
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
    # Searching for the guarded words reads files; nothing is minted.
    "rg -n -- --allow-stale-seed .claude/tools/lanes.py",
    "rg -n -e --allow-stale-seed .claude/hooks",
    "rg -c 'git worktree add' docs/",
    "rg -c \"git worktree add\" docs/ .claude/",
    "grep -c 'git worktree add' HYLLA.md",
    "rg -n -- --allow-stale-seed .claude/ && rg -c 'git worktree add' docs/",
    "rg -n --fixed-strings -- --allow-stale-seed docs/ HYLLA.md",
    "grep -rn -- --allow-stale-seed .claude/tools",
    "git grep -n -- --allow-stale-seed",
    "git -C . grep -n -- --allow-stale-seed",
    "git log -S'--allow-stale-seed' --oneline",
    "rg -n -- '--allow-stale-seed' .claude/tools/lanes.py | head -5",
    "rg -c -- --allow-stale-seed docs/ > /Volumes/HyllaBuild/x/hits.txt 2>&1",
    "rg -c 'git -C . worktree add' .claude/",
    "rg -n --hidden -- --allow-stale-seed .claude/",
    "rg -c 'git worktree add' docs/ | head -3",
    "rg -l -- --allow-stale-seed . | wc -l",
    "git log --oneline -S'git worktree add' -- .claude/hooks",
    "git show HEAD:.claude/tools/lanes.py | rg -n -- --allow-stale-seed",
    "tail -n 20 .claude/tools/lanes.py | rg -- --allow-stale-seed",
    "egrep -c 'git (-C [^ ]+ )?worktree add' .claude/tools/lanes.py",
    "rg -n x docs/\nrg -c 'git worktree add' docs/",
    "rg -c -- --allow-stale-seed docs/\nrg -c 'git worktree add' .claude/",
    "git grep -n --or -e 'worktree add' -e --allow-stale-seed",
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
