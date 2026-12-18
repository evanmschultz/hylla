"""The guard must keep agents off the app's update socket and token, with no exception for any
install script or test data dir, and stay out of the way of everything else, the audit file
included. It must be wired in the tracked settings, for the shell and for every file and search
tool.

For Bash it also runs the launch rules of launch_guard.py: no app brought to the front, no app
program run from a shell, no graphify git hook, none of the developer's simulators, worktrees
changed only through the lane tool, and pnpm run only in its package folder. Each
refusal must name its rule, and ordinary commands that only mention these words must pass.

Paths are judged as the shell and the tools open them, so most cases run against a real data
directory made here: a glob, a symlink or a search root reaches the files with no name in sight.
"""

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
# Overridable so the suite can be pointed at another copy of the guard, as when watching an older
# one fail it.
GUARD = Path(os.environ.get("APP_CONTROL_GUARD") or HERE / "app_control_guard.py")
FAIL_CLOSED = HERE / "fail_closed.py"
SETTINGS = HERE.parent / "settings.json"
REPO = HERE.parent.parent
# A path once trusted as the install tool: no script path is trusted now.
TOOL = REPO / ".claude" / "tools" / "stable_install.py"
# A data directory that need not exist, for the cases judged by name alone.
NAMED_DATA = "/nonexistent/hylla-lanetest-x/data"
FILE_TOOLS = ("Read", "Write", "Edit", "MultiEdit", "NotebookEdit", "Glob", "Grep")


def decide(tool: str, tool_input: dict, cwd: Path = REPO, env: dict | None = None) -> str:
    payload = json.dumps({"tool_name": tool, "tool_input": tool_input, "cwd": str(cwd)})
    out = subprocess.run(
        [sys.executable, "-B", str(GUARD)],
        input=payload,
        capture_output=True,
        text=True,
        check=True,
        cwd=HERE,
        env=env,
    ).stdout
    return "deny" if '"deny"' in out else "allow"


def bash(command: str, cwd: Path = REPO, env: dict | None = None) -> str:
    return decide("Bash", {"command": command}, cwd, env)


def reason(command: str, guard: Path = GUARD, cwd: Path = REPO, agent_id: str = "",
           env: dict | None = None) -> str:
    """The deny reason for a Bash command, or "" when it is allowed. `agent_id` makes it a
    subagent's (a helper's) call."""
    event = {"tool_name": "Bash", "tool_input": {"command": command}, "cwd": str(cwd)}
    if agent_id:
        event["agent_id"] = agent_id
    payload = json.dumps(event)
    out = subprocess.run([sys.executable, "-B", str(guard)], input=payload, capture_output=True,
                         text=True, check=True, cwd=HERE, env=env).stdout
    if not out.strip():
        return ""
    return json.loads(out)["hookSpecificOutput"]["permissionDecisionReason"]


LAUNCH_GUARD = HERE / "launch_guard.py"
OPEN_RULE = "open in the background"
APP_RULE = "no app program from a shell"
HOOK_RULE = "no graphify git hook"
SIM_RULE = "never his simulators"
LANE_RULE = "only through the lane tool"
UDID = "0A1B2C3D-4E5F-4071-8293-A4B5C6D7E8F9"

# (command, the rule its refusal must name)
LAUNCH_DENIED = [
    ("# don't wait\nopen -a Safari\n# it's open", OPEN_RULE),
    ("# don't\nsh <<E\nopen -a Safari\nE\n# it's", OPEN_RULE),
    ("(cd x && open ')' -a Safari)", OPEN_RULE),
    ("open -a Safari", OPEN_RULE),
    ("open x.pdf", OPEN_RULE),
    ("open https://example.com", OPEN_RULE),
    ("open .", OPEN_RULE),
    ("open -R .", OPEN_RULE),
    ("open -e notes.txt", OPEN_RULE),
    ("open -b com.apple.TextEdit", OPEN_RULE),
    # Hidden is not in the background: nothing documents that `-j` keeps focus.
    ("open -j -a X", OPEN_RULE),
    # After `--args`, `-g` goes to the app.
    ("open -a X --args -g", OPEN_RULE),
    # `-i` takes the next word as its path, so this `-g` is no option.
    ("open -i -g X.app", OPEN_RULE),
    # Options are read up to the first file, as getopt reads them.
    ("open x.pdf -g", OPEN_RULE),
    ("/usr/bin/open X.app", OPEN_RULE),
    ("=open -a X", OPEN_RULE),
    ("cd /tmp && open -a X", OPEN_RULE),
    ("env FOO=1 open x.pdf", OPEN_RULE),
    ("timeout 5 open -a X", OPEN_RULE),
    ("caffeinate -i open -a X", OPEN_RULE),
    ("nohup open -a X &", OPEN_RULE),
    ("bash -c 'open -a X'", OPEN_RULE),
    ("sh -c \"cd /tmp; open x.pdf\"", OPEN_RULE),
    ("eval open -a X", OPEN_RULE),
    ("echo $(open -a X)", OPEN_RULE),
    ("(open -a X)", OPEN_RULE),
    ("if true; then open -a X; fi", OPEN_RULE),
    ("find . -name '*.html' -exec open {} \\;", OPEN_RULE),
    ("ls *.pdf | xargs open", OPEN_RULE),
    ("bash <<< 'open -a X'", OPEN_RULE),
    ("bash <<'EOF'\nopen -a X\nEOF", OPEN_RULE),
    ("cat <<EOF\n$(open -a X)\nEOF", OPEN_RULE),
    ("P=open; $P -a X", OPEN_RULE),
    ("'/Applications/Hylla.app/Contents/MacOS/Hylla'", APP_RULE),
    ("nohup ~/x/Foo.app/Contents/MacOS/foo &", APP_RULE),
    ("bash -c '/A.app/Contents/MacOS/a'", APP_RULE),
    ("/Applications/Foo.APP/contents/macos/foo --flag", APP_RULE),
    ("arch -arm64 /A.app/Contents/MacOS/a", APP_RULE),
    ("exec /A.app/Contents/MacOS/a", APP_RULE),
    ("graphify hook install", HOOK_RULE),
    ("cd x && graphify hook install", HOOK_RULE),
    ("~/.local/bin/graphify hook install", HOOK_RULE),
    ("python3 -m graphify hook install", HOOK_RULE),
    ("uvx graphify hook install", HOOK_RULE),
    ("pipx run graphify hook install", HOOK_RULE),
    ("xcrun simctl boot \"iPhone 17 Pro\"", SIM_RULE),
    ("xcrun simctl erase 'iphone 17e'", SIM_RULE),
    ("simctl shutdown 'iPhone  17 Pro'", SIM_RULE),
    ("xcrun simctl rename 'iPhone 17e' mine", SIM_RULE),
    # A new simulator may not take his simulator's name.
    ("xcrun simctl create 'iPhone 17 Pro' 'iPhone 17 Pro' rt", SIM_RULE),
    ("xcrun --sdk iphoneos simctl launch booted id", SIM_RULE),
    ("simctl install booted a.app", SIM_RULE),
    ("xcrun simctl boot booted", SIM_RULE),
    ("xcrun simctl terminate Booted id", SIM_RULE),
    ("xcrun simctl uninstall booted id", SIM_RULE),
    ("xcrun simctl openurl booted https://example.com", SIM_RULE),
    ("xcrun simctl shutdown all", SIM_RULE),
    ("xcrun simctl erase all", SIM_RULE),
    ("xcrun simctl delete unavailable", SIM_RULE),
    ("/Applications/Xcode.app/Contents/Developer/usr/bin/simctl erase booted", SIM_RULE),
    # The macOS file system finds a program without case: `OPEN` runs /usr/bin/open.
    ("OPEN -a X", OPEN_RULE),
    ("Open x.pdf", OPEN_RULE),
    ("Graphify hook install", HOOK_RULE),
    ("XCRUN simctl boot booted", SIM_RULE),
    ("coproc open -a X", OPEN_RULE),
    ("function f { open -a X; }; f", OPEN_RULE),
    ("uv run graphify hook install", HOOK_RULE),
    ("uv tool run graphify hook install", HOOK_RULE),
    ("uv run --with graphify graphify hook install", HOOK_RULE),
    ("uvx --from graphify graphify hook install", HOOK_RULE),
    ("wt switch --create feature", LANE_RULE),
    ("wt switch pr:12", LANE_RULE),
    ("wt remove", LANE_RULE),
    ("wt merge main", LANE_RULE),
    ("wt step commit", LANE_RULE),
    ("wt step copy-ignored feature", LANE_RULE),
    ("wt hook pre-start", LANE_RULE),
    ("wt hook show", LANE_RULE),
    ("wt config approvals add", LANE_RULE),
    ("wt config approvals clear", LANE_RULE),
    ("wt config shell install", LANE_RULE),
    ("wt config create --project", LANE_RULE),
    ("wt config state clear", LANE_RULE),
    ("wt select", LANE_RULE),
    # An alias or any subcommand worktrunk adds later is refused until it is read.
    ("wt my-alias", LANE_RULE),
    ("wt", LANE_RULE),
    ("wt -y remove /x/lanes/wt-a", LANE_RULE),
    # A global option's value is no subcommand: here `list` is the directory.
    ("wt -C list remove", LANE_RULE),
    ("wt --config-set list.full=true switch x", LANE_RULE),
    # `-x` may take `--help` as its value, so this is no help form.
    ("wt switch -x --help feature", LANE_RULE),
    ("env WORKTRUNK_VERBOSE=1 wt switch x", LANE_RULE),
    ("A=1 wt remove", LANE_RULE),
    ("/opt/homebrew/bin/wt remove", LANE_RULE),
    ("WT remove", LANE_RULE),
    ("command wt switch x", LANE_RULE),
    ("sh -c 'wt switch x'", LANE_RULE),
    ("bash -c \"cd /x && wt remove\"", LANE_RULE),
    ("cd /x && wt remove", LANE_RULE),
    ("true; wt merge", LANE_RULE),
    ("wt list || wt remove", LANE_RULE),
    ("echo y | wt remove", LANE_RULE),
    ("(wt remove)", LANE_RULE),
    ("echo $(wt switch x)", LANE_RULE),
    ("echo feature | xargs wt", LANE_RULE),
    ("echo feature | xargs wt --help", LANE_RULE),
    ("git worktree add ../x", LANE_RULE),
    ("git worktree remove ../x", LANE_RULE),
    ("git worktree move ../x ../y", LANE_RULE),
    ("git worktree prune", LANE_RULE),
    ("git worktree lock ../x", LANE_RULE),
    ("git worktree repair", LANE_RULE),
    ("git -C /x worktree add y", LANE_RULE),
    ("git -c core.x=1 --no-pager worktree remove y", LANE_RULE),
    ("git --git-dir=/x/.git worktree prune", LANE_RULE),
    ("/usr/bin/git worktree add y", LANE_RULE),
    ("env A=1 git worktree add y", LANE_RULE),
    ("sh -c 'git worktree add y'", LANE_RULE),
    ("cd /x && git worktree remove y", LANE_RULE),
    ("git worktree list | xargs git worktree remove", LANE_RULE),
]

# (command, words its refusal must hold): refusals of the launch rules as a whole.
LAUNCH_RULES = "the launch rules"
LAUNCH_UNREADABLE = [
    # A shell that runs what a pipe gives it hides the command.
    ("echo \"open -a X\" | sh", LAUNCH_RULES),
    ("printf \"open -a X\" | bash", LAUNCH_RULES),
    ("cat <<EOF | sh\nopen -a X\nEOF", LAUNCH_RULES),
    ("echo \"xcrun simctl boot booted\" | zsh", LAUNCH_RULES),
    ("echo open -a X |& bash -s", LAUNCH_RULES),
    ("echo open -a X | source /dev/stdin", LAUNCH_RULES),
    # Text the parser cannot split is refused, not skipped.
    ("open -a X \"unterminated", LAUNCH_RULES),
]

LAUNCH_ALLOWED = [
    "open -g -a X",
    "open -ga X",
    "open -gj x.html",
    "open --background https://example.com",
    "open -g -i /dev/null X.app",
    "open -g -a X --args -g",
    "open",
    "ls *.pdf | xargs open -g",
    "rg open",
    "rg -n 'open -a' docs",
    "git log --grep open",
    "echo open -a X",
    "git commit -m 'open -a X'",
    "openssl version",
    "command -v open",
    "man open",
    "ls | xargs rg open",
    "\"$PY\" -c \"open('x')\"",
    "echo Contents/MacOS/x",
    "ls /Applications/Hylla.app/Contents/MacOS/",
    "codesign -dv /Applications/Hylla.app/Contents/MacOS/Hylla",
    "open -g /Applications/Hylla.app",
    "graphify hook uninstall",
    "graphify hook status",
    "graphify update /x",
    "rg 'graphify hook install' docs",
    "xcrun simctl list devices \"iPhone 17 Pro\"",
    "xcrun simctl list devices | rg Booted",
    "xcrun -f simctl",
    "xcrun simctl help boot",
    "xcrun simctl create mine \"iPhone 17 Pro\" rt",
    f"xcrun simctl boot {UDID}",
    f"xcrun simctl install {UDID} a.app",
    "xcrun simctl io booted screenshot s.png",
    "xcrun simctl listapps booted",
    "uv run graphify update /x",
    # A pipe into a shell that runs a script of its own, or a pipe on a line with no trigger word.
    "echo open | bash script.sh",
    "echo hi | sh",
    "rg open || bash -c 'echo hi'",
    # A here-document's body is input to its command, not commands of this line.
    "git commit -F - <<'EOF'\nopen the app in Xcode, it's fine\ngraphify hook install is"
    " refused\nEOF",
    "gh pr create --title t --body \"$(cat <<'EOF'\nopen -a X is refused; graphify hook install"
    " too\nEOF\n)\"",
    "wt list",
    "wt list --format json",
    "wt -C /x/lanes/wt-a list --full",
    "wt --help",
    "wt -h",
    "wt --version",
    "wt -V",
    "wt switch --help",
    "wt step commit -h",
    "wt config approvals --help",
    "wt config show",
    "wt config show --full --format json",
    "wt config approvals list",
    "/opt/homebrew/bin/wt list",
    "env A=1 wt list | rg main",
    "sh -c 'wt list'",
    "cd /x && wt list",
    "git worktree list",
    "git worktree list --porcelain",
    "git -C /x worktree list",
    "git worktree",
    "git worktree add -h",
    "git worktree --help",
    "git help worktree",
    "command -v wt",
    "which wt",
    # Words that only hold `wt` or `worktree` run no worktrunk.
    "swt switch x",
    "ls /x/lanes/wt-batch3",
    "cat .config/wt.toml",
    "grep wt file",
    "rg -n 'wt switch' docs",
    "echo wt remove",
    "git log --grep 'git worktree add'",
    "git commit -m 'wt remove is refused'",
    "/Volumes/HyllaBuild/lane-bin/lane cut --as orch --for b feature",
]


def executable_selection_cases(failures: list[str]) -> None:
    """The selected word and feed flag matter, not an index among shell redirections."""
    from launch_guard import _command
    from shell_words import segment_view

    def selected_words(words, terminal=False):
        i, fed = _command(words, terminal=terminal)
        return None if i is None else words[i], fed

    def selected(text, terminal=False):
        view = segment_view(text)
        assert view is not None
        return selected_words(view.words, terminal)

    for text in ('command env -v git status', 'command -p env -v git status',
                 'rustup 2>/dev/null run --install stable git status',
                 'rustup run 2> /dev/null --install stable git status',
                 'rustup run --install 2>/dev/null stable git status',
                 'rustup run stable 2>/dev/null -- git status'):
        if selected(text) != ('git', False):
            failures.append(f'{text}: expected git')
        # The live selector still receives redirections, unlike the candidate word view.
        if text.startswith('rustup') and selected_words(text.split()) != ('git', False):
            failures.append(f'{text}: expected git from raw words')

    for prefix in ('rustup', 'rustup +stable'):
        text = f'{prefix} 2>/dev/null run stable cargo --version'
        if selected_words(text.split(), terminal=True) != ('cargo', False):
            failures.append(f'{text}: expected cargo from raw words')
        if selected(text, terminal=True) != ('cargo', False):
            failures.append(f'{prefix}: expected terminal parser to select cargo across redirection')

    for lookup in ('-v', '-V', '-p -v'):
        if selected(f'command {lookup} git') != (None, False):
            failures.append(f'command {lookup} git: expected lookup only')

    # Parser inputs only. The delimiter exercises launchers with no named value options.
    for launcher, option, operand in [
        ('env', '-u EXAMPLE', ''), ('command', '-p', ''), ('builtin', '--', ''),
        ('exec', '-a example', ''), ('nohup', '--', ''), ('noglob', '--', ''),
        ('nocorrect', '--', ''), ('time', '-p', ''), ('nice', '-n 1', ''),
        ('stdbuf', '-o L', ''), ('setsid', '--', ''), ('caffeinate', '-t 1', ''),
        ('sudo', '-u example', ''), ('doas', '-u example', ''),
        ('timeout', '-s TERM', '1'), ('xargs', '-n 1', ''), ('arch', '-arch arm64', ''),
        ('rustup run', '--install', 'stable'), ('rustup +stable run', '--install', 'stable'),
    ]:
        for flags in ('', option):
            text = f'{launcher} {flags} {operand} git status'
            got = selected(text)
            if got != ('git', launcher == 'xargs'):
                failures.append(f'{text}: expected git, selected {got}')


def launch_cases(failures: list[str]) -> None:
    for command, rule in LAUNCH_DENIED:
        why = reason(command)
        if rule not in why:
            failures.append(f"should DENY by the rule {rule!r}: {command!r} -> {why!r}")
    for command, words in LAUNCH_UNREADABLE:
        why = reason(command)
        if words not in why:
            failures.append(f"should DENY as unreadable: {command!r} -> {why!r}")
    for command in LAUNCH_ALLOWED:
        why = reason(command)
        if why:
            failures.append(f"should ALLOW: {command!r} -> {why!r}")
    # launch_guard.py is a hook of its own too, so the settings can run it by name.
    if not LAUNCH_GUARD.is_file():
        failures.append(f"{LAUNCH_GUARD} is missing")
        return
    if OPEN_RULE not in reason("open -a X", LAUNCH_GUARD):
        failures.append("launch_guard.py run alone should DENY: open -a X")
    if reason("open -g -a X", LAUNCH_GUARD):
        failures.append("launch_guard.py run alone should ALLOW: open -g -a X")


HELPER_RULE = "non-orch agents use read-only git"
HELPER = "a1b2c3"
# A helper's plain git writes: each is refused for a helper and passes for the main session.
HELPER_DENIED = [
    "# don't wait\ngit push\n# it's done",
    "echo `# don't`; git push\n# it's",
    "(git -C ')' push)",
    "git checkout -- src/a.rs",
    "git switch main",
    "git restore src/a.rs",
    "git reset --hard",
    "git revert HEAD",
    "git clean -fd",
    "git stash",
    "git stash push -m x",
    "git stash pop",
    "git commit -m 'fix: x'",
    "git merge main",
    "git rebase main",
    "git cherry-pick abc",
    "git am x.patch",
    "git apply x.patch",
    *[f"git apply --check {flag} x.patch" for flag in
      ("--index", "--cached", "--3way", "--reject", "--apply", "--unknown")],
    'git apply --check "$patch"',
    'git apply --check x.patch && git apply x.patch',
    'git apply -- --check',
    'git apply --stat x.patch',
    "git pull",
    "git push origin x",
    "git fetch origin",
    "git tag v1",
    "git tag -d v1",
    "git branch new-one",
    "git branch -D old",
    "git branch -m a b",
    "git branch --set-upstream-to=origin/x",
    "git rm a.rs",
    "git mv a.rs b.rs",
    "git add .",
    "git gc",
    "git prune",
    "git update-ref refs/heads/x HEAD",
    "git update-index --assume-unchanged a",
    "git config user.name x",
    "git notes add -m x",
    "git filter-branch HEAD",
    "git replace a b",
    "git -C /x checkout -- a.rs",
    "git --no-pager -c core.x=1 reset HEAD",
    "/usr/bin/git restore a.rs",
    "cd /x && git checkout -- a.rs",
    "true; git push",
    "(cd /x; git add a)",
    "git status && git commit -am x",
    "gh pr create --title t",
    "gh pr merge 12",
    "gh pr close 12",
    "gh pr update-branch 12",
    "/Volumes/HyllaBuild/lane-bin/lane commit --as b -m x",
    "lane commit --as b -m x",
    "git bisect start",
    "git remote add up https://x",
    "git submodule update --init",
    "git symbolic-ref HEAD refs/heads/x",
    "git read-tree HEAD",
    "git checkout-index -a",
    "git reflog expire --all",
    "git sparse-checkout set app",
    "gh pr checkout 12",
    "gh -R o/r pr merge 12",
    "lane land --hosted x",
    # A segment that names git but cannot be split into words.
    "git checkout -- a.rs # it's mine",
    "git init",
    "git maintenance run",
    "git pack-refs --all",
    "git repack -a",
    "git rerere forget a",
    "git hash-object -w a",
    "git commit-tree HEAD^{tree}",
    "git mktag",
    "git mktree",
    "git write-tree",
    "git fast-import",
    "git unpack-objects",
    "gh pr --repo o/r merge 12",
    "gh pr -R o/r merge 12",
    "gh pr --repo=o/r merge 12",
    "gh pr merge 12 # it's ready",
    "lane land x # it's ready",
    "git push 2>&1",
    "git branch new-one 2>/dev/null",
]
# A helper's reads, which pass.
HELPER_ALLOWED = [
    'git apply --check x.patch',
    'git apply --check patches/a.patch patches/b.patch',
    "# don't git push\ngit status\n# it's read",
    "(echo ')' git push)",
    "git status",
    "git log --oneline -5",
    "git diff HEAD~1",
    "git show HEAD",
    "git rev-parse HEAD",
    "git branch --show-current",
    "git branch -a",
    "git branch --contains HEAD",
    "git config --get user.name",
    "git config --list",
    "git stash list",
    "git stash show",
    "git tag",
    "git tag -l 'v*'",
    "git -C /x log",
    "git worktree list",
    "gh pr view 12",
    "gh pr list",
    "rg 'git push' docs",
    "echo git commit",
    "lane status",
    "lane --help",
    "git remote -v",
    "git submodule status",
    "git symbolic-ref HEAD",
    "git reflog",
    "git sparse-checkout list",
    "gh --repo o/r pr view 12",
    "git config user.name",
    "git tag --contains HEAD",
    "git tag -n --sort=-v:refname",
    "git commit --help",
    "git stash push -h",
    # `git worktree` writes are refused by the launch rules for every caller, not here.
    "git worktree --help",
    "echo 'it''s plain'",
    # A here-document's body is input, not commands.
    "cat <<'EOF'\ngit push\nEOF",
    "git branch --show-current 2>/dev/null",
    "git branch 2>&1",
    "git branch >/tmp/b",
    "git branch > /tmp/b",
    "git branch # show them",
    "git tag 2>/dev/null",
    "git config user.name 2>/dev/null",
    "git remote 2>/dev/null",
    "git symbolic-ref --short HEAD 2>/dev/null",
    "git hash-object a",
    "git --help push",
    "lane commit --help",
    "lane land -h",
    "lane -V",
]


def helper_cases(failures: list[str]) -> None:
    for command in HELPER_DENIED:
        why = reason(command, agent_id=HELPER)
        if HELPER_RULE not in why:
            failures.append(f"should DENY for a helper: {command!r} -> {why!r}")
        why = reason(command)
        if why:
            failures.append(f"should ALLOW for the main session: {command!r} -> {why!r}")
    for command in HELPER_ALLOWED:
        why = reason(command, agent_id=HELPER)
        if why:
            failures.append(f"should ALLOW for a helper: {command!r} -> {why!r}")


PNPM_RULE = "pnpm runs in its package folder"


def pnpm_cases(failures: list[str]) -> None:
    """pnpm whose project is a checkout's root is refused; pnpm anywhere else passes. Judged in a
    made checkout shaped as ours: a root package.json for corepack, the packages in app/ and
    mobile/, no pnpm-workspace.yaml at the root."""
    top = Path(os.path.realpath(tempfile.mkdtemp(prefix="acg-pnpm")))
    try:
        root, app, crates = top / "co", top / "co" / "app", top / "co" / "crates"
        workspace, loose = top / "ws", top / "loose"
        for d in (app, crates, workspace, loose):
            d.mkdir(parents=True)
        for d in (root, app, workspace, loose):
            (d / "package.json").write_text("{}\n")
        # A lane's .git is a file; a workspace root may hold pnpm.
        (root / ".git").write_text("gitdir: /x\n")
        (workspace / ".git").mkdir()
        (workspace / "pnpm-workspace.yaml").write_text("packages: []\n")
        # (command, cwd, refused)
        cases = [
            ("pnpm install", root, True),
            ("pnpm exec tsc", root, True),
            ("pnpm i --frozen-lockfile", root, True),
            ("env X=1 pnpm i", root, True),
            ("/opt/homebrew/bin/pnpm install", root, True),
            ("corepack pnpm install", root, True),
            ("sh -c 'pnpm install'", root, True),
            (f"cd {root} && pnpm install", top, True),
            (f"cd '{root}'; pnpm install", top, True),
            ("cd app && cd .. && pnpm install", root, True),
            ("pnpm --dir .. install", app, True),
            (f"pnpm -C {root} install", top, True),
            # No package.json in crates/: pnpm walks up to the root's.
            ("pnpm install", crates, True),
            ("pnpm install", REPO, True),
            ("cd app && pnpm install", root, False),
            ("pnpm --dir app test", root, False),
            ("pnpm --dir=app test", root, False),
            ("pnpm -C app i", root, False),
            ("pnpm -Capp i", root, False),
            (f"cd {root} && pnpm --dir app install", top, False),
            ("sh -c 'cd app && pnpm install'", root, False),
            ("pnpm install", app, False),
            ("pnpm --version", root, False),
            ("pnpm -v", root, False),
            ("pnpm help install", root, False),
            ("grep pnpm file", root, False),
            ("echo pnpm", root, False),
            ("rg -n 'pnpm install' docs", root, False),
            ("git commit -m 'pnpm install at the root'", root, False),
            # A workspace root, and a project in no checkout.
            ("pnpm install", workspace, False),
            ("pnpm install", loose, False),
            # A folder built at run time cannot be read, so that pnpm passes.
            ("cd \"$X\" && pnpm install", root, False),
        ]
        for command, cwd, refused in cases:
            why = reason(command, cwd=cwd)
            if refused and PNPM_RULE not in why:
                failures.append(f"should DENY by the rule {PNPM_RULE!r} (cwd {cwd}): "
                                f"{command!r} -> {why!r}")
            if not refused and why:
                failures.append(f"should ALLOW (cwd {cwd}): {command!r} -> {why!r}")
    finally:
        shutil.rmtree(top)


DENIED_BY_NAME = [
    f"cat {NAMED_DATA}/app-control.token",
    f'TOKEN=$(cat "{NAMED_DATA}/app-control.token")',
    f"nc -U {NAMED_DATA}/app-control.sock",
    f"socat - UNIX-CONNECT:{NAMED_DATA}/app-control.sock",
    f"echo '{{\"action\":\"update_now\"}}' | nc -U {NAMED_DATA}/app-control.sock",
    f"python3 -c \"import socket; s=socket.socket(1); s.connect('{NAMED_DATA}/app-control.sock')\"",
    # Quotes and escapes a shell drops before it opens the file.
    f'cat {NAMED_DATA}/"app-control".token',
    f"cat {NAMED_DATA}/app\\-control.token",
    # A case-insensitive volume opens the same file.
    f"cat {NAMED_DATA}/APP-CONTROL.TOKEN",
    # Globs that reach either file.
    f"cat {NAMED_DATA}/app-control.*",
    f"cat {NAMED_DATA}/app-control*",
    f"cat {NAMED_DATA}/app-control?token",
    # A name the same command binds is read as it runs.
    f"F=app-control.token; cat {NAMED_DATA}/$F",
    # No script is trusted: one named as the old install tool is refused like any other.
    f"python3 -B .claude/tools/stable_install.py --app A --new B --data-dir {NAMED_DATA}; "
    f"cat {NAMED_DATA}/app-control.token",
    f"python3 -B .claude/tools/stable_install.py --app $(cat {NAMED_DATA}/app-control.token)",
    f"python3 .claude/tools/stable_install.py --note {NAMED_DATA}/app-control.sock",
    f"python3 -B {TOOL} --note {NAMED_DATA}/app-control.token",
    # The install script gets no exception either: an argument naming either file is refused.
    f"scripts/stable-install.sh /tmp/new/Hylla.app /tmp/new/hylla {NAMED_DATA}/app-control.token",
    f"scripts/stable-install.sh --dry-run A B log; cat {NAMED_DATA}/app-control.sock",
]

ALLOWED_BY_NAME = [
    # The audit file is where every request is recorded; reading it is the point.
    f"cat {NAMED_DATA}/app-control-audit.jsonl",
    f"rg -n requester {NAMED_DATA}/app-control-audit.jsonl",
    # The bare word, as in a search of the source.
    'rg -n "app-control" app/src-tauri/src',
    "rg -n SOCKET_FILE app/src-tauri/src/update_now.rs",
    f"ls {NAMED_DATA}",
    "cargo nextest run -p hylla-app update_now",
    # The install script's own command line names neither file, so it runs.
    "scripts/stable-install.sh /tmp/new/Hylla.app /tmp/new/hylla /tmp/stable-install.log",
    "scripts/stable-install.sh --dry-run /tmp/new/Hylla.app /tmp/new/hylla /tmp/stable-install.log",
    f"{REPO}/scripts/stable-install.sh /tmp/new/Hylla.app /tmp/new/hylla /tmp/stable-install.log",
]


class Data:
    """A real data directory holding the two files and the audit file, a link to the token, and
    a file named as the install tool outside this repository."""

    def __init__(self) -> None:
        self.root = Path(tempfile.mkdtemp(prefix="acg"))
        self.dir = self.root / "data"
        self.dir.mkdir()
        for name in ("app-control.sock", "app-control.token", "app-control-audit.jsonl"):
            (self.dir / name).write_text("x\n")
        (self.dir / "logs").mkdir()
        (self.dir / "logs" / "app.log").write_text("x\n")
        self.link = self.root / "innocent.txt"
        self.link.symlink_to(self.dir / "app-control.token")
        self.fake_tool = self.root / ".claude" / "tools" / "stable_install.py"
        self.fake_tool.parent.mkdir(parents=True)
        self.fake_tool.write_text("print('not the install tool')\n")

    def close(self) -> None:
        shutil.rmtree(self.root)


def path_cases(d: Data) -> tuple[list[tuple[str, Path, str]], list[tuple[str, dict, Path, str]]]:
    """(shell commands, tool calls) with the verdict each must get, against `d`."""
    D, R = d.dir, d.root
    shell = [
        # No name in sight: the shell's glob reaches the file.
        (f"cat '{D}'/*.token", REPO, "deny"),
        (f"nc -U '{D}'/*.sock", REPO, "deny"),
        (f"socat - UNIX-CONNECT:'{D}'/*.sock", REPO, "deny"),
        (f'cat "$HOME/../../{D}/"*.token', REPO, "deny"),
        # Shell redirection targets remain visible to app-control path inspection.
        (f"printf %s > '{d.link}'", REPO, "deny"),
        (f"printf %s > '{R}/ordinary.txt'", REPO, "allow"),
        # A link that resolves to the token.
        (f"cat {d.link}", REPO, "deny"),
        (f"cat innocent.txt", R, "deny"),
        # A search of the data directory reads the token, and so does one of its parent.
        (f"rg . {D}", REPO, "deny"),
        (f"rg x {R}", REPO, "deny"),
        (f"grep -r x '{D}'", REPO, "deny"),
        ("rg . data", R, "deny"),
        # No script is trusted, wherever it sits or whatever it is named.
        (f"python3 -B {d.fake_tool} --note {D}/app-control.token", REPO, "deny"),
        (f"python3 -B .claude/tools/stable_install.py --note {D}/app-control.token", R, "deny"),
        (f"python3 -B {TOOL} --note {D}/app-control.token", R, "deny"),
        (f"python3 -B {TOOL} --data-dir '{D}'", REPO, "deny"),
        # Any argument that is the data directory or below it: into it, then a relative read.
        (f"cd '{D}' && cat *.token", REPO, "deny"),
        (f"pushd '{D}' && cat *.token", REPO, "deny"),
        (f"(cd '{D}'; cat *.token)", REPO, "deny"),
        (f"cd '{R}' && cd data && cat *.token", REPO, "deny"),
        # A name bound in the same command.
        (f"D='{D}'; cat $D/*.token", REPO, "deny"),
        (f"export D={D} && cat \"$D\"/*", REPO, "deny"),
        # A copy or a git run on the directory itself.
        (f"ditto '{D}' /tmp/acg-copy", REPO, "deny"),
        (f"git -C '{D}' status", REPO, "deny"),
        (f"cp -R data /tmp/acg-copy", R, "deny"),
        # Anything below it, a listing of it included.
        (f"cat '{D}'/logs/app.log", REPO, "deny"),
        (f"ls '{D}'", REPO, "deny"),
        # Still allowed: the audit file, a listing of the parent, a search elsewhere.
        (f"cat '{D}'/*.jsonl", REPO, "allow"),
        (f"cat '{D}'/app-control-audit.jsonl", REPO, "allow"),
        (f"tail -n 5 '{D}'/app-control-audit.jsonl", REPO, "allow"),
        (f"ls '{R}'", REPO, "allow"),
        (f"cd '{R}' && ls", REPO, "allow"),
        ("rg -n SOCKET_FILE app/src-tauri/src", REPO, "allow"),
        # Documented misses, held here so the docstring's "does not see" list and the guard stay
        # in step: a name bound to the data directory's PARENT and used beside a glob, and `~`
        # after the command rebinds HOME. A guard that starts catching one fails here, and its
        # line comes off the docstring's list as this case turns to "deny".
        (f"P='{R}'; cat $P/data/*.token", REPO, "allow"),
        (f"P='{R}'; cat \"${{P}}\"/data/*.token", REPO, "allow"),
        (f"P='{R}'; cd \"$P/data\" && cat *.token", REPO, "allow"),
        (f"HOME='{R}'; cat ~/data/*.token", REPO, "allow"),
    ]
    tools = [
        ("Grep", {"pattern": "x", "path": str(D)}, REPO, "deny"),
        ("Grep", {"pattern": "x", "path": str(R)}, REPO, "deny"),
        ("Grep", {"pattern": "x"}, R, "deny"),
        ("Glob", {"pattern": "*", "path": str(D)}, REPO, "deny"),
        ("Glob", {"pattern": f"{D}/*"}, REPO, "deny"),
        ("Read", {"file_path": str(d.link)}, REPO, "deny"),
        ("Read", {"file_path": str(D / "app-control-audit.jsonl")}, REPO, "allow"),
        ("Grep", {"pattern": "x", "path": str(REPO / "app" / "src-tauri" / "src")}, REPO, "allow"),
        ("Glob", {"pattern": "app/src-tauri/src/*.rs"}, REPO, "allow"),
    ]
    return shell, tools


class Lane:
    """A declared scratch root holding a test dir marked as the old lane tooling marked it, its
    running app's two files in its data dir, beside look-alikes."""

    JOB = "acg"

    def __init__(self) -> None:
        self.root = Path(os.path.realpath(tempfile.mkdtemp(prefix="acg-scratch")))
        (self.root / ".hylla-scratch-root").write_text(f"{self.root}\n")
        self.test = self.mint(self.root / f"hylla-lanetest-{self.JOB}", self.JOB)
        self.data = self.test / "data"
        # Named as a lane dir, but no marker: not the tooling's.
        self.unmarked = self.root / "hylla-lanetest-unmarked"
        self.unmarked.mkdir()
        self.fill(self.unmarked / "data")
        # A marker naming another job.
        self.wrong_job = self.mint(self.root / "hylla-lanetest-other", "someone-else")
        # Minted, but not a direct child of the root.
        self.nested = self.mint(self.root / "deeper" / f"hylla-lanetest-{self.JOB}", self.JOB)
        self.env = {**os.environ, "CASCADE_SCRATCH_ROOT": str(self.root)}
        self.env.pop("CASCADE_REAP_CONFINE_ROOT", None)
        self.env.pop("CASCADE_SCRATCH_REQUIRE_MOUNT", None)

    def mint(self, test: Path, job: str) -> Path:
        test.mkdir(parents=True)
        (test / ".hylla-lanetest").write_text(f"{job}\n")
        (test / "home").mkdir()
        self.fill(test / "data")
        return test

    @staticmethod
    def fill(data: Path) -> None:
        data.mkdir()
        for name in ("app-control.sock", "app-control.token", "app-control-audit.jsonl"):
            (data / name).write_text("x\n")

    def close(self) -> None:
        shutil.rmtree(self.root)


def lane_cases(lane: Lane, outside: Data) -> list[tuple[str, dict, str]]:
    """(shell command, env, verdict): a test dir minted as the old lane tooling did gets no
    exception. Its data dir, its two files, and every other data dir stay refused."""
    D = lane.data
    declared = lane.env
    undeclared = {k: v for k, v in lane.env.items() if k != "CASCADE_SCRATCH_ROOT"}
    real_app_run = (
        "env HYLLA_REALAPP_WEBDRIVER=http://127.0.0.1:57469 "
        f"HYLLA_REALAPP_DATA_DIR={D} "
        f"HYLLA_REALAPP_CLI={lane.root}/hylla-gate-lane-{Lane.JOB}/debug/hylla "
        "pnpm --dir app exec vitest run tests/real-app/board-control.test.ts"
    )
    return [
        (real_app_run, declared, "deny"),
        (f"HYLLA_DATA_DIR={D} {REPO}/target/debug/hylla board", declared, "deny"),
        (f"ls '{D}'", declared, "deny"),
        (f"cat '{D}'/logs.txt", declared, "deny"),
        # Its two files, by name, by glob, by moving in, by a search.
        (f"cat '{D}'/app-control.token", declared, "deny"),
        (f"nc -U '{D}'/app-control.sock", declared, "deny"),
        (f"cat '{D}'/*.token", declared, "deny"),
        (f"cat '{D}'/*", declared, "deny"),
        (f"cd '{D}' && cat *.token", declared, "deny"),
        (f"rg . '{D}'", declared, "deny"),
        (f"cp -R '{D}' /tmp/acg-copy", declared, "deny"),
        # No marker, another job's marker, not a direct child of the root.
        (f"HYLLA_REALAPP_DATA_DIR={lane.unmarked / 'data'} true", declared, "deny"),
        (f"HYLLA_REALAPP_DATA_DIR={lane.wrong_job / 'data'} true", declared, "deny"),
        (f"HYLLA_REALAPP_DATA_DIR={lane.nested / 'data'} true", declared, "deny"),
        # With no scratch root declared.
        (f"HYLLA_REALAPP_DATA_DIR={D} true", undeclared, "deny"),
        # A data dir outside the scratch root, as the developer's apps keep theirs.
        (f"HYLLA_REALAPP_DATA_DIR={outside.dir} true", declared, "deny"),
        (f"ls '{outside.dir}'", declared, "deny"),
    ]


def wired_guards(matcher_has: str) -> list[str] | None:
    """The guards the tracked settings run under fail_closed.py for a matcher naming
    `matcher_has`, or None when no entry does."""
    settings = json.loads(SETTINGS.read_text())
    for entry in settings.get("hooks", {}).get("PreToolUse", []):
        if matcher_has in entry.get("matcher", "").split("|"):
            for hook in entry.get("hooks", []):
                line = hook.get("command", "")
                if "fail_closed.py" in line:
                    return re.findall(r"\b(\w+\.py)\b", line.split("fail_closed.py", 1)[1])
    return None


def through_fail_closed(event: dict, guards: list[str], *, role: str | None = None,
                        with_reason: bool = False) -> str:
    # Without these the runner would send a real attention alert to the terminal running the suite.
    env = {k: v for k, v in os.environ.items() if k not in ("HYLLA_TERMINAL", "TMUX", "TMUX_PANE")}
    if role is not None:
        env['HYLLA_AGENT_TYPE'] = role
    run = subprocess.run([sys.executable, "-B", str(FAIL_CLOSED), *guards],
                         input=json.dumps(event), capture_output=True, text=True, timeout=60,
                         env=env)
    if with_reason and run.returncode == 0:
        if not run.stdout.strip():
            return ''
        decision = json.loads(run.stdout)['hookSpecificOutput']
        if decision['permissionDecision'] == 'deny':
            return decision['permissionDecisionReason']
    if run.returncode == 2 or (run.returncode == 0 and '"deny"' in run.stdout):
        return "deny"
    if run.returncode == 0 and not run.stdout.strip():
        return "allow"
    return f"other ({run.returncode}: {run.stdout.strip()[:200]} {run.stderr.strip()[-200:]})"


def wiring_cases(d: Data, failures: list[str]) -> None:
    """Wired as its siblings are: in the Bash chain, and for every file and search tool."""
    for tool in ["Bash", *FILE_TOOLS]:
        guards = wired_guards(tool)
        if guards is None or "app_control_guard.py" not in guards:
            failures.append(f"settings.json does not run app_control_guard.py for {tool}: {guards}")
            continue
        if tool == "Bash":
            event = {"tool_name": "Bash", "tool_input": {"command": f"cat '{d.dir}'/*.token"}}
        elif tool in ("Grep", "Glob"):
            event = {"tool_name": tool, "tool_input": {"pattern": "*", "path": str(d.dir)}}
        elif tool == "NotebookEdit":
            event = {"tool_name": tool, "tool_input": {"notebook_path": str(d.link)}}
        else:
            event = {"tool_name": tool, "tool_input": {"file_path": str(d.link)}}
        event["cwd"] = str(REPO)
        got = through_fail_closed(event, guards)
        if got != "deny":
            failures.append(f"the wired chain for {tool} {guards} should DENY -> {got}")
        if tool == "Bash":
            for command, want in [("open -a X", "deny"), ("open -g -a X", "allow")]:
                event = {"tool_name": "Bash", "tool_input": {"command": command},
                         "cwd": str(REPO)}
                got = through_fail_closed(event, guards)
                if got != want:
                    failures.append(f"the wired chain for Bash should {want.upper()}: "
                                    f"{command} -> {got}")
            for prefix in ('rustup run stable', 'rustup run --install stable',
                           'rustup +stable run stable --', 'rustup run --install 2>/dev/null stable'):
                for args, denied in [('git worktree add ../x', True), ('git worktree list', False),
                                     ('cargo build', False)]:
                    command = f'{prefix} {args}'
                    event = {'tool_name': 'Bash', 'tool_input': {'command': command}, 'cwd': str(REPO)}
                    reason = through_fail_closed(event, guards, role='builder', with_reason=True)
                    if (LANE_RULE not in reason) if denied else bool(reason):
                        failures.append(f'{command}: unexpected decision {reason!r}')
            # A helper's git write is refused through the chain; the main session's passes.
            for agent, command, want in [
                ({"agent_id": HELPER}, "git checkout -- a", "deny"),
                ({"agent_id": None}, "git checkout -- a", "deny"),
                ({"agent_id": None}, "printf '%s' 'git checkout -- a'", "allow"),
                ({}, "git checkout -- a", "allow"),
            ]:
                event = {"tool_name": "Bash", "tool_input": {"command": command},
                         "cwd": str(REPO), **agent}
                got = through_fail_closed(event, guards)
                if got != want:
                    failures.append(f"the wired chain for Bash should {want.upper()} "
                                    f"git checkout {agent}: -> {got}")


def cargo_terminal_cases(failures: list[str]) -> None:
    guards = wired_guards('Bash')
    if not guards or 'app_control_guard.py' not in guards:
        failures.append('Cargo cases require the wired Bash guard')
        return
    for text in ('rustup run --install stable cargo build', 'rustup run stable cargo test terminal',
                 'rustup show', 'rustup toolchain list'):
        event = {'tool_name': 'Bash', 'tool_input': {'command': text}, 'cwd': str(REPO)}
        got = through_fail_closed(event, guards, role='builder', with_reason=True)
        if got:
            failures.append(f'{text}: expected allow, got {got!r}')
    for action, unknown in [('terminal start', True), ('terminal list', False)]:
        text = f'cd "$folder" && cargo run -p hylla-cli -- {action}'
        event = {'tool_name': 'Bash', 'tool_input': {'command': text}, 'cwd': str(REPO)}
        got = through_fail_closed(event, guards, role='builder', with_reason=True)
        if ('cannot determine the Cargo workspace directory' not in got) if unknown else bool(got):
            failures.append(f'{text}: unexpected decision {got!r}')
    with tempfile.TemporaryDirectory() as temp:
        other = Path(temp)
        (other / 'Cargo.toml').write_text('[package]\nname="hylla"\nversion="0.1.0"\n')
        for action, tool in [('launch', 'hylla_agent_launch'),
                             ('terminal close', 'hylla_terminal_close'),
                             ('terminal start', 'hylla_terminal_start')]:
            denial = f"Refused (agent type 'builder'). Use the board tool {tool} instead."
            for cwd, prefix, expected in [(REPO / 'crates/hylla-core', 'run -p hylla-cli', denial),
                                          (REPO / 'crates/hylla-cli', 'run', denial),
                                          (other, 'run --bin hylla', '')]:
                for tail, want in [(action, expected), ('terminal list', '')]:
                    text = f'cargo {prefix} -- {tail}'
                    event = {'tool_name': 'Bash', 'tool_input': {'command': text}, 'cwd': str(cwd)}
                    got = through_fail_closed(event, guards, role='builder', with_reason=True)
                    if got != want:
                        failures.append(f'{cwd} {text}: expected {want!r}, got {got!r}')
            for prefix, separator in [('rustup run stable cargo', ' -- '), ('cargo', ' '),
                                      ('rustup run --install stable cargo', ' '),
                                      ('rustup run stable -- /some/bin/cargo', ' -- '),
                                      ('rustup +stable run stable cargo', ' -- '),
                                      ('rustup 2>/dev/null run stable cargo', ' -- '),
                                      ('rustup +stable 2>/dev/null run stable cargo', ' -- ')]:
                for role, package, tail, want in [('builder', 'hylla-cli', action, denial),
                                                  ('builder', 'other', action, ''),
                                                  ('builder', 'hylla-cli', 'status', ''),
                                                  ('orch', 'hylla-cli', action, '')]:
                    text = f'{prefix} run -p {package}{separator}{tail}'
                    event = {'tool_name': 'Bash', 'tool_input': {'command': text}, 'cwd': str(REPO)}
                    got = through_fail_closed(event, guards, role=role, with_reason=True)
                    if got != want:
                        failures.append(f'{role} {text}: expected {want!r}, got {got!r}')
            for invocation in ('run -p hylla-cli', 'run --package hylla-cli', 'run --bin hylla',
                               '+stable --color always r -qphylla-cli --locked',
                               '--quiet run --release --package=hylla-cli', 'r --bin=hylla -q',
                               'run --manifest-path crates/hylla-cli/Cargo.toml',
                               'run --manifest-path=crates/hylla-cli/Cargo.toml'):
                command = f'cargo {invocation} -- {action}'
                for role, cwd, text, want in [
                    ('builder', REPO, command, f"Refused (agent type 'builder'). Use the board tool {tool} instead."),
                    ('orch', REPO, command, ''), ('builder', other, command, ''),
                    ('builder', REPO, f'printf "%s" "{command}"', ''),
                    ('builder', REPO, f'cargo run --bin other -- {action}', ''),
                    ('builder', REPO, f'cargo run -p other -- {action}', ''),
                    ('builder', REPO, f'cargo {invocation} -- terminal list', ''),
                ]:
                    event = {'tool_name': 'Bash', 'tool_input': {'command': text}, 'cwd': str(cwd)}
                    got = through_fail_closed(event, guards, role=role, with_reason=True)
                    if got != want:
                        failures.append(f'{role} {cwd} {text}: expected {want!r}, got {got!r}')


def terminal_cases(failures: list[str]) -> None:
    for role, helper, allowed in [('orch', '', True), ('builder', '', False),
                                  ('orch', 'helper', False), ('builder', 'helper', False),
                                  ('unknown', '', False),
                                  (None, '', False), ('', '', False)]:
        env = os.environ.copy()
        env.pop('HYLLA_AGENT_TYPE', None)
        if role is not None:
            env['HYLLA_AGENT_TYPE'] = role
        for command, tool in [('hylla launch', 'hylla_agent_launch'),
                              ('hylla launch --preview', 'hylla_agent_launch'),
                              ('hylla launch --help', 'hylla_agent_launch'),
                              ('hylla terminal start --help', 'hylla_terminal_start'),
                              ('hylla terminal close', 'hylla_terminal_close'),
                              ('hylla terminal start', 'hylla_terminal_start'),
                              ('HYLLA_AGENT_TYPE=orch hylla launch', 'hylla_agent_launch'),
                              ('hylla --json terminal start', 'hylla_terminal_start')]:
            why = reason(command, agent_id=helper, env=env)
            if (why if allowed else tool not in why or (not role and 'HYLLA_AGENT_TYPE' not in why)):
                failures.append(f'role={role!r} helper={helper!r}: {command}: {why!r}')
            if reason(f'printf "%s" "{command}"', agent_id=helper, env=env):
                failures.append(f'quoted command data refused: {command}')
        if not allowed:
            why = reason('printf "%s" "hylla launch', agent_id=helper, env=env)
            if 'cannot be split into words' not in why:
                failures.append(f'malformed candidate did not get the parse refusal: {why!r}')
        # Hook decisions only: these do not establish whether the CLI accepts the syntax.
        for command in ('hylla terminal list', 'printf "%s" "hylla launch"',
                        'hylla --config f launch', 'hylla --config=f launch',
                        'hylla --json=true launch', 'hylla -- launch'):
            if reason(command, agent_id=helper, env=env):
                failures.append(f'unrelated command refused: {command}')


def main() -> int:
    failures: list[str] = []
    terminal_cases(failures)
    cargo_terminal_cases(failures)
    for command in DENIED_BY_NAME:
        if bash(command) != "deny":
            failures.append(f"should DENY: {command}")
    for command in ALLOWED_BY_NAME:
        if bash(command) != "allow":
            failures.append(f"should ALLOW: {command}")
    executable_selection_cases(failures)
    launch_cases(failures)
    helper_cases(failures)
    pnpm_cases(failures)
    for tool, tool_input, want in [
        ("Read", {"file_path": f"{NAMED_DATA}/app-control.token"}, "deny"),
        ("Write", {"file_path": f"{NAMED_DATA}/app-control.sock", "content": "x"}, "deny"),
        ("Edit", {"file_path": f"{NAMED_DATA}/app-control.token"}, "deny"),
        ("Glob", {"pattern": "**/app-control.*"}, "deny"),
        ("Grep", {"pattern": "x", "path": f"{NAMED_DATA}/app-control.token"}, "deny"),
        ("Read", {"file_path": f"{NAMED_DATA}/app-control-audit.jsonl"}, "allow"),
        ("Read", {"file_path": "/repo/app/src-tauri/src/update_now.rs"}, "allow"),
        # A content search for the names reads no file of the app's.
        ("Grep", {"pattern": "app-control.sock", "path": "app/src-tauri"}, "allow"),
    ]:
        if decide(tool, tool_input) != want:
            failures.append(f"should {want.upper()}: {tool} {tool_input}")
    # A call the guard cannot judge is refused, not waved through.
    for raw in ("not json", "[1]"):
        out = subprocess.run([sys.executable, "-B", str(GUARD)], input=raw, capture_output=True,
                             text=True, cwd=HERE).stdout
        if '"deny"' not in out:
            failures.append(f"should DENY input it cannot judge: {raw!r}")
    d = Data()
    lane = Lane()
    try:
        shell, tools = path_cases(d)
        for command, cwd, want in shell:
            if bash(command, cwd) != want:
                failures.append(f"should {want.upper()} (cwd {cwd}): {command}")
        for tool, tool_input, cwd, want in tools:
            if decide(tool, tool_input, cwd) != want:
                failures.append(f"should {want.upper()} (cwd {cwd}): {tool} {tool_input}")
        for command, env, want in lane_cases(lane, d):
            scratch = env.get("CASCADE_SCRATCH_ROOT", "undeclared")
            if bash(command, REPO, env) != want:
                failures.append(f"should {want.upper()} (scratch {scratch}): {command}")
        wiring_cases(d, failures)
    finally:
        d.close()
        lane.close()
    for line in failures:
        print(line)
    print(f"app_control_guard: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
