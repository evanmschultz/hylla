"""subagent_gate: subagents must use dedicated file tools and read-only git/gh verbs.

The main session passes; unreadable input and a crash deny.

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
    # Stash: a message value is not the subcommand.
    "git stash -m wip",
    "git stash -m list",
    "git stash --keep-index -m wip",
    "git stash --message list",
    "git stash store abc",
    # A verb word that is not a plain literal: its value is unknown, so it is refused.
    "export V=push && git $V",
    "git $(printf commit) -m x",
    "git `echo push`",
    "read V <<< push; git $V",
    "git ${V:-push}",
    "git pu*",
    "f() { git \"$@\"; }; f push",
    "sh -c 'git \"$0\"' push",
    "gh $(echo pr) merge 5",
    "gh pr $V 5",
    # Arguments supplied by xargs.
    "echo push | xargs git",
    "echo log | xargs git",
    "echo 'pr merge 5' | xargs gh",
    # A shell fed its commands on stdin.
    "echo 'git push' | sh",
    "printf 'git push' | zsh",
    "bash <<< 'git push'",
    "bash < /tmp/cmds",
    "bash -s < /tmp/cmds",
    "cat cmds | bash -s",
    "bash <(echo git push)",
    "sh -c \"$(cat)\"",
    "eval \"$(cat)\"",
    "echo 'git push' | xargs sh -c",
    # env -S splits a string into a command line.
    "env -S 'git push'",
    "env -iS 'git push'",
    "env -S'git push'",
    "env --split-string='git push'",
    # Aliases and config from the command line or the environment.
    "git -c alias.x=commit x -m y",
    "git -c alias.p=push p",
    "git -c Alias.p=push p",
    "git --config-env=alias.p=V p",
    "git --config-env alias.p=V p",
    "git -c include.path=/tmp/x x",
    "git -c \"$C\" x",
    "git config alias.p push",
    "GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=alias.x GIT_CONFIG_VALUE_0=push git x",
    "env GIT_CONFIG_PARAMETERS=\"'alias.x=push'\" git x",
    "export GIT_CONFIG_GLOBAL=/tmp/c; git x",
    # Writes beyond commit, push and merge.
    "git pull",
    "git pull --rebase origin main",
    "git cherry-pick abc",
    "git revert HEAD",
    "git am x.patch",
    "git update-ref refs/heads/main HEAD~3",
    "git branch -f main HEAD~3",
    "git branch --force main HEAD~3",
    "git switch --orphan x",
    "gh api -X PUT repos/o/r/pulls/5/merge",
    "gh api -XPATCH repos/o/r",
    "gh api --method=DELETE repos/o/r/git/refs/heads/x",
    "gh api --method POST repos/o/r/issues",
    "gh api -X \"$M\" repos/o/r",
    "gh api repos/o/r/git/refs -f ref=refs/heads/x -f sha=abc",
    "gh api graphql -F query=@q.graphql",
    "gh api repos/o/r/issues --input body.json",
    "gh api repos/o/r/issues --input=body.json",
    "gh api repos/o/r/issues --raw-field title=x",
    "gh api repos/o/r/issues --field=title=x",
    "gh api --method PATCH 'repos/o/r?x=1'",
    "gh api -X POST 'repos/o/r/issues?per_page=1'",
    "gh api 'repos/o/r/issues?a=1&b=2' -f title=x",
    "gh api -iXPOST repos/o/r/issues",
    "gh api -iX POST repos/o/r/issues",
    "gh api -if title=x repos/o/r/issues",
    # An api word that can expand into an option.
    "gh api $ARGS repos/o/r",
    "gh api repos/o/r$Q",
    "gh api \"repos/o/r/$(echo x)\"",
    "gh api * repos/o/r",
    "gh api ?XPOST repos/o/r",
    "gh api '[-]XPOST' repos/o/r",
    "gh api {-XPOST,x} repos/o/r",
    # A read flag's value that the shell can split into more words, or a write beside a jq filter.
    "gh api repos/o/r --jq $J",
    "gh api repos/o/r --jq .x$J",
    "gh api repos/o/r -q {-XPOST,x}",
    "gh api repos/o/r --jq '{a: .a}' -X POST",
    "gh api repos/o/r --jq '[.[] | .n]' -f title=x",
    "gh api repos/o/r -q '{a: .a}' --input body.json",
    "gh api repos/o/r --jq \"$(gh api -X POST repos/o/r/issues)\"",
    "gh api repos/o/r -iX'{a}' POST",
    # A read flag that is itself another read flag's value leaves the next word free: gh reads
    # `-H --jq` as a header named `--jq`, so `"$F"` can expand into `-XPOST`.
    "gh api repos/o/r -H --jq \"$F\"",
    "gh api repos/o/r -p --jq \"$F\"",
    "gh api repos/o/r -H -q \"$F\"",
    "gh api repos/o/r --header --template \"$F\"",
    "gh api repos/o/r -H --jq='.x' \"$F\"",
    "gh api repos/o/r -X \"$M\"",
    "gh alias set mm 'pr merge'",
    "gh alias set mm 'pr merge' && gh mm 5",
    # A literal loop resolves its variable, and every write beside it is still read.
    *(f"for id in 24393526 23726347; do gh api repos/evanmschultz/hylla/rulesets/$id {w} "
      "--jq '{name,enforcement}'; done"
      for w in ("-X PATCH", "--method PUT", "-f name=x", "-F name=x", "--input body.json",
                "-XPOST", "--method=DELETE")),
    # A loop value that is itself an option.
    "for m in -XPOST; do gh api repos/o/r $m; done",
    # Anything that could give the loop variable another value resolves nothing.
    "for id in 1 2; do id='x -X POST'; gh api repos/o/r/$id; done",
    "for id in 1 2; do read id; gh api repos/o/r/$id; done",
    "for id in 1 2; do :; done; for id in 3; do gh api repos/o/r/$id; done",
    "for id in 1 $X; do gh api repos/o/r/$id; done",
    "for id in 1 'a b'; do gh api repos/o/r/$id; done",
    "for id in 1 *; do gh api repos/o/r/$id; done",
    "for id in $(cat ids); do gh api repos/o/r/$id; done",
    "for id; do gh api repos/o/r/$id; done",
    "IFS=-; for id in 1 2; do gh api repos/o/r/$id; done",
    # A use before the loop reads the value it held before, which is unknown.
    "gh api repos/o/r/$id; for id in 1 2; do :; done",
    # The loop variable is resolved; another variable in the same word is not.
    "for id in 1 2; do gh api repos/o/r/$id$Q; done",
    "for id in 1 2; do git push origin $id; done",
    # git's dashed programs.
    "/Library/Developer/CommandLineTools/usr/libexec/git-core/git-push",
    "\"$(git --exec-path)/git-commit\" -m x",
    # find runs each file it finds as the program, so `-name git` makes it git.
    "find /usr/bin -name git -exec {} push \\;",
    "find . -execdir {} push +",
    "find . -ok {} push \\;",
    "find . -okdir ./{} push \\;",
    # A name the gate cannot read, exported or declared, can be GIT_CONFIG_GLOBAL.
    "X=GIT_CONFIG_GLOBAL; export $X=/tmp/c; git x",
    "export ${X}=/tmp/c; git x",
    "declare -x \"$X\"=/tmp/c; git x",
    "typeset -x $X=/tmp/c; git x",
    "export $A; git x",
    # A program another command hands to a shell is judged as one.
    "tar -I 'git push' -cf /tmp/a.tar src",
    "tar --use-compress-program='git push' -cf /tmp/a.tar src",
    "tar --use-compress-program 'git push' -cf /tmp/a.tar src",
    "tar -I \"$P\" -cf /tmp/a.tar src",
    "rsync -e 'git push' a b",
    "rsync -avze 'git push' a b",
    "rsync --rsh='git push' a b",
    "rsync --rsh 'git push' a b",
    # HOME and XDG_CONFIG_HOME pick the config file git reads its aliases from.
    "HOME=/tmp/e git x",
    "XDG_CONFIG_HOME=/tmp/e git status",
    "export HOME=/tmp/e; git x",
    "env HOME=/tmp/e git x",
    "declare -x XDG_CONFIG_HOME=/tmp/e && git x",
    "sh -c 'HOME=/tmp/e git x'",
    "HOME=/tmp/e /usr/bin/git x",
    # GH_CONFIG_DIR and XDG_CONFIG_HOME pick the config file gh reads its aliases from.
    "GH_CONFIG_DIR=/tmp/e gh mm 5",
    "XDG_CONFIG_HOME=/tmp/e gh mm 5",
    "export GH_CONFIG_DIR=/tmp/e; gh mm 5",
    "env GH_CONFIG_DIR=/tmp/e gh mm 5",
    "declare -x GH_CONFIG_DIR=/tmp/e && gh mm 5",
    "sh -c 'GH_CONFIG_DIR=/tmp/e gh mm 5'",
    # With neither set, gh reads `$HOME/.config/gh` (`gh help environment`).
    "HOME=/tmp/e gh mm 5",
]

ALLOWED = [
    "git status --short",
    "git log --oneline -20",
    "git diff HEAD~1",
    "git show HEAD:README.md",
    "git blame README.md",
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
    "rg -n 'git push' README.md",
    "rg -n \"git commit\" docs",
    "echo 'git push'",
    "ls -la",
    "python3 -B .claude/hooks/subagent_gate_test.py",
    "rm -rf /tmp/x",
    "echo hi > /tmp/x",
    "for name in git gh; do echo $name; done",
    "bash -c 'git status'",
    "bash -c 'echo $HOME'",
    "git -C \"$LANE\" status --short",
    "git log \"$(git merge-base main HEAD)\"..HEAD",
    "git -c core.pager=cat log -1",
    "GIT_PAGER=cat git log -1",
    "git config --get user.name",
    "git stash show -p stash@{0}",
    "git branch --format='%(refname)'",
    "gh api repos/o/r/pulls/5",
    "gh api -X GET repos/o/r/pulls",
    "gh api --method GET repos/o/r/pulls -f per_page=100",
    # Read-only api calls with query strings, quoted and not (refused before the endpoint was
    # judged as an api word rather than a command word).
    "gh api 'repos/<owner>/<repo>/releases?per_page=12'",
    "gh api 'repos/hylla-io/hylla/commits?since=2026-04-01'",
    "gh api repos/hylla-io/hylla-fixture-rust/contents",
    "gh api repos/o/r/contents?ref=main",
    "gh api \"repos/o/r/commits?since=2026-04-01&per_page=100\"",
    "gh api 'repos/o/r/commits?a=1&b=2' --paginate",
    "gh api -X GET 'repos/o/r/releases?per_page=12'",
    "gh api --jq '.[].name' repos/hylla-io/hylla-fixture-rust/contents",
    "gh api 'repos/o/r/releases?per_page=12' --jq '.[] | .tag_name'",
    "gh api -H 'Accept: application/vnd.github+json' 'repos/o/r/pulls?state=all'",
    # A quoted read-flag value is one word gh consumes, whatever jq syntax is inside it.
    "gh api repos/hylla-io/hylla --jq '{name: .name, branch: .default_branch}'",
    "gh api repos/o/r --jq '[.[] | .name] | join(\",\")'",
    "gh api repos/o/r/pulls --jq '.[] | select(.user.login == $ENV.ME) | .number'",
    "gh api repos/o/r -q '{a: .a, b: .b}'",
    "gh api repos/o/r --jq='{a: .a}'",
    "gh api repos/o/r -q'{a: .a, f: .f}'",
    "gh api repos/o/r --jq \"$FILTER\"",
    "gh api repos/o/r/pulls --paginate --jq '.[] | {n: .number}' -H 'Accept: application/json'",
    "gh api repos/o/r --template '{{range .}}{{.name}}{{end}}'",
    "gh alias list",
    # A loop over literal words binds its variable to those words alone.
    "for id in 24393526 23726347; do gh api repos/evanmschultz/hylla/rulesets/$id --jq "
    "'{name,enforcement,bypass_actors,current_user_can_bypass,conditions}'; done",
    "for id in 1 2; do gh api \"repos/o/r/rulesets/${id}\" -X GET; done",
    "for a in o p; do for b in 1 2; do gh api repos/$a/r/pulls/$b; done; done",
    "echo bash",
    "which bash",
    "python3 -B x.py < input.json",
    "rg -l x | xargs rg -n y",
    "env -i PATH=/usr/bin ls",
    "env -u FOO ls -S",
    "find . -name '*.rs' -exec grep -n foo {} +",
    "find . -exec echo {} \\;",
    "find /tmp/x -exec rm {} \\;",
    "export PAGER=cat",
    "export FOO=\"$HOME/x\" BAR",
    "declare -x LANG=C",
    "tar -czf /tmp/a.tgz src",
    "tar -I zstd -cf /tmp/a.tar src",
    "tar --use-compress-program='zstd -19' -cf /tmp/a.tar src",
    "rsync -e 'ssh -p 22' a b",
    "rsync -avze ssh a b",
    "rsync -av a/ b/",
    "HOME=/tmp/e cargo test -p xtask",
    "export XDG_CONFIG_HOME=/tmp/x; ls",
    "echo $HOME; git status",
    "git -C \"$HOME/x\" status",
    "echo $HOME=x; git status",
    "echo export $PATH",
    "GH_CONFIG_DIR=/tmp/e ls",
    "GH_CONFIG_DIR=/tmp/e git status",
    "echo $GH_CONFIG_DIR=x; gh pr list",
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


FILE_IO_DENIED = [
    ("cat README.md", ("Read",)),
    ("cat x | python3 -B y.py", ("Read",)),
    ("/bin/cat -n README.md", ("Read",)),
    ("env LC_ALL=C /bin/head -n 20 README.md", ("Read",)),
    ("head -n 20 README.md", ("Read",)),
    ("tail -n 20 README.md", ("Read",)),
    ("sed -n '1,20p' README.md", ("Read",)),
    ("awk 'NR <= 20 {print}' README.md", ("Read",)),
    ("less README.md", ("Read",)),
    ("more README.md", ("Read",)),
    ("nl README.md", ("Read",)),
    ("rg -n guard .claude/hooks | head -n 20", ("Read",)),
    ("git show HEAD:README.md | tail -n 20", ("Read",)),
    ("cat > output.txt <<'EOF'\ntext\nEOF", ("Read", "Edit", "Write")),
    ("cat <<'EOF' > output.txt\ntext\nEOF", ("Read", "Edit", "Write")),
    ("python3 - <<'PY' > output.txt\nprint('x')\nPY", ("Read", "Edit", "Write")),
]

FILE_IO_ALLOWED = [
    "rg -n guard .claude/hooks",
    "rg -n 'cat|head|tail|sed|awk' README.md",
    "git show HEAD:README.md",
    "ls -la .claude/hooks",
    "cargo build --locked",
    "pnpm build",
    "python3 -B .claude/hooks/subagent_gate_test.py",
    "python3 -c 'print(1)'",
    "echo cat head tail sed awk",
    "command -v cat",
    "command -v cat head",
    "command -V cat head",
    "command -pv cat head",
    "env LC_ALL=C command -v cat head",
    "python3 -c 'print(1)' <<< data > output.txt",
    "python3 -c 'print(1)' <<<data >output.txt",
    "python3 -c 'print(1)' > output.txt <<< data",
    "python3 -c 'print(1)' <<< '<<EOF' > output.txt",
    "rg -n '<<EOF|write_text' README.md",
    "git show HEAD:cat",
    "python3 -c \"print('open write_text write_bytes')\"",
    "python3 -c \"open('input.txt', 'r').read()\"",
    "python3 script.py -c \"open('output.txt', 'w')\"",
    "python3 -W ignore -c 'print(1)'",
    "python3 -X dev -c 'print(1)'",
    "(python3 -c 'print(1)')",
    "python3 -c \"import gzip; gzip.open('data.gz', 'rb')\"",
    "bash script.sh -c 'cat example'",
    "bash -o posix script.sh -c 'cat example'",
    "bash -- script.sh -c 'cat example'",
    "sh -c 'tail -n 20 README.md'",
    "bash -o posix -c 'cat README.md'",
    "echo $(cat README.md)",
    "(cat README.md)",
    "< README.md cat",
    "python3 -c \"open('output.txt', 'w').write('x')\"",
    "python3 -Bc \"open('output.txt', mode='a').write('x')\"",
    "python3 -c \"from pathlib import Path; Path('output.txt').write_text('x')\"",
    "python3 - <<'PY'\nfrom pathlib import Path\nPath('output.txt').write_text('x')\nPY",
    "cat",
    "cat -",
    "head -n 20",
    "sed -n '1,20p'",
    "awk '{print}'",
    "printf '%s' '(' cat README.md",
    "printf '%s' '{' cat README.md",
    "printf '%s' '>' '<<EOF'",
    "printf '%s' 'cat README.md'",
    "rg -n '<<EOF' README.md > output.txt",
    "python3 - <<'PY'\nprint('cat README.md')\nPY",
    "printf '%s' 'unterminated",
]


def file_io_process_cases():
    # These commands are hook data, never programs the test launches.
    identities = (("agent_id", {"agent_id": "a1"}),
                  ("agent_type", {"agent_type": "general-purpose"}),
                  ("main", {}))
    for command, tools in FILE_IO_DENIED:
        for identity, fields in identities:
            payload = json.loads(event(command, agent=False))
            payload.update(fields)
            result = subprocess.run(
                [sys.executable, "-B", str(HERE / "subagent_gate.py")],
                input=json.dumps(payload), capture_output=True, text=True, timeout=60)
            label = f"file I/O {identity}: {command!r}"
            check(result.returncode == 0, f"{label}: hook exits 0, got {result.returncode}")
            if not fields:
                check(not result.stdout.strip(), f"{label}: main session is not judged")
                continue
            try:
                decision = json.loads(result.stdout).get("hookSpecificOutput", {})
            except (ValueError, AttributeError):
                decision = {}
            check(decision.get("hookEventName") == "PreToolUse"
                  and decision.get("permissionDecision") == "deny",
                  f"{label}: expected structured PreToolUse deny, got {result.stdout!r}")
            reason = decision.get("permissionDecisionReason", "")
            check(isinstance(reason, str) and all(tool in reason for tool in tools),
                  f"{label}: refusal must name {tools!r}, got {reason!r}")
    for command in FILE_IO_ALLOWED:
        for identity, fields in identities:
            payload = json.loads(event(command, agent=False))
            payload.update(fields)
            check(run_hook(json.dumps(payload)) == (0, False),
                  f"file I/O allowed control {identity}: {command!r}")
    for command, _ in FILE_IO_DENIED:
        check(run_hook(event(command, tool="Read")) == (0, False),
              f"file I/O non-Bash control: {command!r}")


def main() -> int:
    file_io_process_cases()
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
