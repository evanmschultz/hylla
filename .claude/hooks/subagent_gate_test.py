"""subagent_gate: a subagent's git and gh write verbs are denied; reads, every other command and
the main session pass; unreadable input and a crash deny.

The verdict table runs in-process; the hook itself runs as a real process for the input cases.
"""

import contextlib
import io
import json
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import subagent_gate  # noqa: E402

DENIED = [
    "git commit -m x",
    "git -C /tmp/x commit -m x",
    "git -c user.name=x commit -m x",
    "/usr/bin/git commit -m x",
    "cd /tmp && git push",
    "git status; git push --no-verify",
    "git status\ngit push",
    "git merge main",
    "git rebase main",
    "git reset --hard HEAD~1",
    "git reset HEAD file",
    "git tag v1",
    "git tag -a v1 -m msg",
    "git tag -d v1",
    "git tag -l -d v1",
    "git checkout -b work",
    "git checkout -B work",
    "git checkout -qb work",
    "git switch -c work",
    "git branch -d work",
    "git branch -D work",
    "git branch -m a b",
    "git branch -M a b",
    "git branch --delete work",
    "git stash",
    "git stash -p",
    "git stash push -m x",
    "git stash save x",
    "git stash pop",
    "git stash drop",
    "git worktree add ../x -b work/x HEAD",
    "git worktree remove ../x",
    "gh pr merge 12",
    "gh pr create --fill",
    "gh pr merge 12 -R owner/repo --squash",
    "gh release create v1",
    "gh release delete v1",
    "gh release upload v1 file",
    "gh repo create x",
    "gh repo delete x",
    "gh repo edit --visibility public",
    # Launchers, prefixes and carriers do not hide the verb.
    "FOO=1 git commit -m x",
    "env GIT_PAGER=cat git commit -m x",
    "timeout 5 git push",
    "nohup git push &",
    "echo work | xargs git checkout -b",
    "sudo git push",
    "find . -name x -exec git commit -m x \\;",
    "bash -c 'git push'",
    "sh -lc \"git commit -m x\"",
    "zsh -c 'cd x && git merge y'",
    "eval git push",
    "echo $(git commit -m x)",
    "echo `git push`",
    "cat <(git stash pop)",
    "G=git; $G push",
    "$'git' push",
    "(git push)",
    "if true; then git push; fi",
    "git commit -m \"unterminated",
]

ALLOWED = [
    "git status --short",
    "git log --oneline -20",
    "git diff HEAD~1",
    "git show HEAD:HYLLA.md",
    "git blame HYLLA.md",
    "git branch",
    "git branch -a",
    "git branch -vv --list",
    "git branch --merged main",
    "git tag",
    "git tag -l 'v*'",
    "git tag --list",
    "git tag -n",
    "git tag --contains abc123",
    "git stash list",
    "git stash show -p",
    "git worktree list",
    "git checkout main",
    "git merge-base main HEAD",
    "git rev-parse HEAD",
    "git fetch origin",
    "gh pr view 12",
    "gh pr list",
    "gh pr checks 12",
    "gh run list",
    "gh run watch 123",
    "gh release view v1",
    "gh release list",
    "gh repo view",
    "cargo test -p xtask",
    "rg -n 'git push' HYLLA.md",
    "rg -n \"git commit\" docs",
    "echo 'git push'",
    "ls -la",
    "python3 -B .claude/hooks/subagent_gate_test.py",
    "rm -rf /tmp/x",
    "echo hi > /tmp/x",
    "for name in git gh; do echo $name; done",
    "bash -c 'git status'",
]

failures = []
count = 0


def check(ok, label):
    global count
    count += 1
    if not ok:
        failures.append(label)


def run_hook(stdin: str):
    p = subprocess.run([sys.executable, "-B", str(HERE / "subagent_gate.py")], input=stdin,
                       capture_output=True, text=True, timeout=60)
    return p.returncode, '"deny"' in p.stdout


def event(command, agent=True, tool="Bash"):
    e = {"hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": {"command": command}}
    if agent:
        e["agent_id"] = "a1"
        e["agent_type"] = "general-purpose"
    return json.dumps(e)


def main() -> int:
    for command in DENIED:
        check(subagent_gate.verdict(command) is not None, f"should DENY: {command!r}")
    for command in ALLOWED:
        found = subagent_gate.verdict(command)
        check(found is None, f"should ALLOW: {command!r} (read as {found!r})")

    # The hook itself, as Claude Code runs it.
    check(run_hook(event("git push")) == (0, True), "a subagent's git push is denied by the hook")
    check(run_hook(event("git status")) == (0, False), "a subagent's git status passes the hook")
    check(run_hook(event("git push", agent=False)) == (0, False),
          "the main session is never judged")
    check(run_hook(event("git push", tool="Read")) == (0, False), "only Bash is judged")
    for label, stdin in [("empty input", ""), ("not JSON", "{oops"), ("a JSON list", "[1]")]:
        check(run_hook(stdin) == (0, True), f"unreadable input denies: {label}")

    # A crash inside the verdict denies a subagent and leaves the main session alone.
    saved = subagent_gate.verdict
    subagent_gate.verdict = lambda command: 1 / 0
    try:
        for agent, want in ((True, True), (False, False)):
            out = io.StringIO()
            sys.stdin = io.StringIO(event("git status", agent=agent))
            with contextlib.redirect_stdout(out):
                code = subagent_gate.main()
            check(code == 0 and ('"deny"' in out.getvalue()) == want,
                  f"a crash in the verdict: subagent={agent}, deny expected={want}")
    finally:
        subagent_gate.verdict = saved
        sys.stdin = sys.__stdin__

    for line in failures:
        print(line)
    print(f"subagent_gate: {count - len(failures)}/{count} passed")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
