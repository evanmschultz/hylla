"""Every spelling of `git worktree add` aimed at the Hylla repository, or at a repository the
guard cannot name, is refused; one aimed at another repository passes; everything else passes."""

import json
import subprocess
import sys
import tempfile
from pathlib import Path

GUARD = Path(__file__).with_name("lane_mint_guard.py")
# The worktree this test file sits in: a Hylla worktree, whichever lane or main it is.
HYLLA_WORKTREE = Path(__file__).resolve().parents[2]


def decide(command: str, tool: str = "Bash", cwd: str | None = None) -> str:
    event = {"tool_name": tool, "tool_input": {"command": command}}
    if cwd is not None:
        event["cwd"] = cwd
    out = subprocess.run(
        [sys.executable, "-B", str(GUARD)],
        input=json.dumps(event),
        capture_output=True,
        text=True,
        check=True,
    ).stdout
    return "deny" if '"deny"' in out else "allow"


def git(*args: str) -> str:
    return subprocess.run(
        ["git", "-c", "user.name=t", "-c", "user.email=t@t", *args],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()


def repo_target_failures() -> list[str]:
    """Which repository `worktree add` reaches decides: another repo (bage has no lanes.py) is
    allowed, the Hylla repo however it is reached is refused, and an unnamed target is refused."""
    hylla_common = git(
        "-C", str(HYLLA_WORKTREE), "rev-parse", "--path-format=absolute", "--git-common-dir"
    )
    with tempfile.TemporaryDirectory() as tmp:
        other = Path(tmp, "other").resolve()
        other.mkdir()
        git("-C", str(other), "init", "-q", "-b", "main")
        git("-C", str(other), "commit", "-q", "--allow-empty", "-m", "x")
        # A second copy of Hylla elsewhere: a different git dir, still a repo lanes.py serves.
        copy = Path(tmp, "copy").resolve()
        (copy / ".claude" / "tools").mkdir(parents=True)
        (copy / ".claude" / "tools" / "lanes.py").write_text("")
        git("-C", str(copy), "init", "-q", "-b", "main")
        git("-C", str(copy), "add", ".")
        git("-C", str(copy), "commit", "-q", "-m", "x")
        lane = f"{tmp}/lanes/lsp-pipeline"
        bage_style = f"git worktree add -q -b perf/lsp-pipeline {lane} main"
        allowed = [
            (f"cd {other} && {bage_style}", None),
            (f"git -C {other} worktree add -q -b perf/x {lane} main", None),
            (bage_style, str(other)),
            (f"git --git-dir={other}/.git worktree add -q -b perf/x {lane} main", None),
            # The shapes an orchestrator writes: stderr folded in, output trimmed by a reader.
            (f"cd {other} && {bage_style} 2>&1 | tail -1", None),
            (f"git -C {other} worktree add -q -b perf/x {lane} main 2>&1 | tail -1", None),
            (
                f"cd {other} && git fetch -q origin && git worktree add -b x lanes/x main 2>&1 "
                "| tail -1 && git -C lanes/x log --oneline -1",
                str(HYLLA_WORKTREE),
            ),
            (f"cd {other} && {bage_style} > {tmp}/mint.log 2>&1", None),
        ]
        denied = [
            (bage_style, str(HYLLA_WORKTREE)),
            (f"cd {HYLLA_WORKTREE} && {bage_style}", None),
            (f"git -C {HYLLA_WORKTREE} worktree add -q -b x {lane} main", None),
            (f"cd {other} && git -C {HYLLA_WORKTREE} worktree add -q -b x {lane} main", None),
            (f"cd {hylla_common} && {bage_style}", None),
            (f"git --git-dir={hylla_common} worktree add -q -b x {lane} main", None),
            (f"cd {copy} && {bage_style}", None),
            # Unresolvable targets fail closed.
            (bage_style, None),
            (f"cd $REPO && {bage_style}", str(other)),
            (f"git -C $REPO worktree add {lane}", str(other)),
            (f"cd ~/x && {bage_style}", str(other)),
            (f"cd {tmp}/missing && {bage_style}", None),
            (f"cd {other} || {bage_style}", None),
            (f"cd {other}; {bage_style}", None),
            (f"(cd {other}) && {bage_style}", str(HYLLA_WORKTREE)),
            (f"cd {other} && echo $(git worktree add {lane})", None),
            (f"cd {other} && bash -c '{bage_style}'", None),
            (f"cd {other} && GIT_DIR={hylla_common} {bage_style}", None),
            (f"cd {other} && env GIT_DIR={hylla_common} {bage_style}", None),
            (f"cd {other} && git -c core.worktree=/x worktree add {lane}", None),
            (f"cd {other} && pushd {HYLLA_WORKTREE} && {bage_style}", None),
            (f"cd {other} && {bage_style} && git -C {HYLLA_WORKTREE} worktree add {lane}2", None),
            (f"cd {other} && cd .. && cd {HYLLA_WORKTREE} && {bage_style}", None),
            # A pipe or a redirection never makes a Hylla target, or an unnamed one, pass.
            (f"cd {HYLLA_WORKTREE} && {bage_style} 2>&1 | tail -1", None),
            (f"git -C {HYLLA_WORKTREE} worktree add -q -b x {lane} main 2>&1 | tail -1", None),
            (f"{bage_style} 2>&1 | tail -1", None),
            # A `cd` inside a pipeline runs in a subshell and moves nothing after it.
            (f"cd {other} | tail -1 && {bage_style}", str(HYLLA_WORKTREE)),
            # Only a reader may take the output: one that runs it, or writes it, is not followed.
            (f"cd {other} && {bage_style} | sh", None),
            (f"cd {other} && {bage_style} | tail -1 | sh", None),
            (f"cd {other} && {bage_style} | tee {tmp}/x", None),
            (f"cd {other} && {bage_style} 2>&1 | xargs git -C {HYLLA_WORKTREE}", None),
            (f"cd {other} && {bage_style} > \"$(git -C {HYLLA_WORKTREE} worktree add x)\"", None),
            (f"cd {other} && {bage_style} |& tail -1", None),
        ]
        out = [f"should ALLOW (cwd={c}): {cmd}" for cmd, c in allowed if decide(cmd, cwd=c) != "allow"]
        out += [f"should DENY (cwd={c}): {cmd}" for cmd, c in denied if decide(cmd, cwd=c) != "deny"]
    return out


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
    "/Volumes/BuildScratch/hylla-lanetest-x/rg --allow-stale-seed",
    "/Volumes/BuildScratch/hylla-lanetest-x/rg .claude/tools/lanes.py new x --allow-stale-seed",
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
    "rg -c -- --allow-stale-seed docs/ > /Volumes/BuildScratch/x/hits.txt 2>&1",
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
    # The same spellings from inside a Hylla worktree, as the hook sees them in a session here.
    failures += [
        f"should DENY (cwd=hylla): {c}"
        for c in DENIED
        if decide(c, cwd=str(HYLLA_WORKTREE)) != "deny"
    ]
    failures += [f"should ALLOW: {c}" for c in ALLOWED if decide(c) != "allow"]
    failures += repo_target_failures()
    if decide("git worktree add x", tool="Read") != "allow":
        failures.append("should ALLOW: non-Bash tool")
    for line in failures:
        print(line)
    print(f"lane_mint_guard: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
