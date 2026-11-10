"""The guard must refuse walks of the home folder, every touch of a macOS privacy folder and every
spelling of sudo, and stay out of the way of named, safe sub-paths.

Every path here is a STRING. Nothing is listed, read or measured on this machine: the home folder
is a made-up one passed through HOME, so a wrong verdict can never touch the developer's files.
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).parent
GUARD = HERE / "tcc_guard.py"
FAIL_CLOSED = HERE / "fail_closed.py"
SETTINGS = HERE.parent / "settings.json"

FAKE_HOME = "/Users/tester"
# Stand-ins, never this machine's names (DL-569): `/Users/alice` is a home folder other than
# $HOME, and `/Volumes/Scratch` a build volume that holds no home folder.
LANE = "/Volumes/Scratch/hylla-lanetest-tcc/work"
UNSET = ("UNSET_DIR", "UNSET", "UNSET_PROG", "X", "S", "SCRATCHPAD", "CLAUDE_PROJECT_DIR")


def _env() -> dict:
    env = {k: v for k, v in os.environ.items() if k not in UNSET}
    env["HOME"] = FAKE_HOME
    env["TMPDIR"] = "/var/folders/ab/cd/T/"
    return env


def _payload(command: str, tool: str = "Bash", cwd: str | None = LANE) -> str:
    event = {"tool_name": tool, "tool_input": {"command": command}}
    if cwd is not None:
        event["cwd"] = cwd
    return json.dumps(event)


def decide(command: str, tool: str = "Bash", cwd: str | None = LANE) -> str:
    """deny / allow, or `error` when the guard did not run cleanly."""
    run = subprocess.run(
        [sys.executable, "-B", str(GUARD)],
        input=_payload(command, tool, cwd),
        capture_output=True,
        text=True,
        env=_env(),
    )
    if run.returncode != 0:
        return f"error (exit {run.returncode}: {run.stderr.strip()[-200:]})"
    if not run.stdout.strip():
        return "allow"
    decision = json.loads(run.stdout)["hookSpecificOutput"]
    if decision.get("permissionDecision") != "deny" or not decision.get("permissionDecisionReason"):
        return f"error (not a deny with a reason: {run.stdout.strip()[:200]})"
    return "deny"


def reason(command: str) -> str:
    """The reason the guard prints, or empty when it allows."""
    run = subprocess.run([sys.executable, "-B", str(GUARD)], input=_payload(command),
                         capture_output=True, text=True, env=_env())
    if not run.stdout.strip():
        return ""
    return json.loads(run.stdout)["hookSpecificOutput"].get("permissionDecisionReason", "")


# (a) Walks of the home folder itself and of the big folders that hold private data.
DENIED_WALKS = [
    "du -sh ~",
    "du -sh ~/",
    "du -sh $HOME",
    'du -sh "$HOME"',
    "du -sh ${HOME}",
    "du -sh /Users/tester",
    "du -sh /Users/alice",
    "du -sh /System/Volumes/Data/Users/tester",
    "ls ~tester",
    "find ~ -name '*.plist'",
    "find -L ~ -name x",
    "ls ~",
    "ls -la ~/",
    "stat ~",
    "tree ~/Library",
    "du -sh ~/Library",
    "du -sh ~/Library/",
    "du -sh ~/Library/Containers",
    'du -sh ~/Library/"Group Containers"',
    "ls -R ~/Library/Group\\ Containers",
    "du -sh '/Users/tester/Library/Application Support'",
    "du -sh /Library",
    "find /private/var -name x",
    "du -sh /var",
    "du -sh /",
    "find / -name x",
    "ls /Users",
    "du -sh /Users/",
    "mdfind -onlyin ~ foo",
    "mdfind kMDItemFSName=x",
    "du -sh ~/*",
    "du -sh ~/Library/C*",
    "du -sh ~/{Library,.cargo}",
    "cd ~ && du -sh .",
    "cd && ls",
    "cd ~; ls",
    "cd /Users/tester && find . -name x",
    "rg foo ~",
    "rg --files ~",
    "fd x ~",
    "grep -rn foo ~",
    "nice du -sh ~",
    "timeout 5 du -sh ~",
    "env du ~",
    "/usr/bin/du -sh ~",
    "X=~; du -sh $X",
    "du -sh $UNSET_DIR",
    'du -sh "$(echo ~)"',
    "bash -c 'du -sh ~'",
    "echo ~ | xargs du -sh",
    "(du -sh ~)",
    "if true; then du -sh ~; fi",
    "du -sh ~ 2>/dev/null | sort -h",
    'env -S "du -sh ~"',
    "env --split-string='find ~ -name x'",
]

# (b) Any command, any tool, naming a privacy folder as a path.
DENIED_PRIVACY = [
    "ls ~/Downloads",
    "cat ~/Documents/notes.txt",
    "cp x ~/Desktop/",
    "open ~/Pictures",
    "echo hi > ~/Desktop/x",
    "echo hi >~/Desktop/x",
    "rm $HOME/Music/a",
    'cat "/Users/alice/Movies/a.mov"',
    "ls ~/Library/Mail",
    "sqlite3 ~/Library/Messages/chat.db",
    "ls ~/Library/Safari",
    "ls ~/Library/Calendars",
    "ls ~/Library/Photos",
    "ls ~/downloads",
    "ls ~/DOCUMENTS/x",
    "cd ~ && cat Documents/x",
    "cd ~/Downloads",
    "ls ~/Down*",
    "cat $(ls ~/Documents)",
    "python3 x.py --out=~/Desktop/x",
    "bash -c 'cat ~/Documents/x'",
    "echo 'cat ~/Downloads/x' | sh",
    "cat $UNSET/Downloads/x",
    "ls /Users/tester/Library/../Downloads",
    "ls /System/Volumes/Data/Users/tester/Documents",
    "ls /Users/someone/Library/Mail/V10",
    "D=Downloads; ls ~/$D",
    # A privacy path anywhere in the text: inline code, an option it is glued to, a message.
    "python3 -c 'open(\"/Users/tester/Documents/a\")'",
    "python3 -c 'open(\"/Users/alice/Documents/a\")'",
    "osascript -e 'POSIX file \"/Users/alice/Documents/a\"'",
    "cc -o/Users/alice/Downloads/x a.c",
    "cc -o~/Downloads/x a.c",
    "node -e 'require(\"fs\").readdirSync(\"/users/tester/desktop\")'",
    "cat \"$HOME\"/Documents/x",
    "cat ~/\"Documents\"/x",
    "cat ~/Docu\\ments/x",
    "cat ${HOME}/Pictures/x",
    "git commit -m 'refuse ~/Downloads walks'",
    "git commit -m \"$(cat <<'EOF'\ndon't run sudo or touch ~/Downloads\nEOF\n)\"",
    "echo x | python3 -c 'import sys; print(sys.stdin.read())' /Users/tester/Library/Mail",
    # `..` does not hide a privacy folder the text passes through.
    "cat ~/Documents/../Developer/x",
    "ls /Users/tester/Desktop/../.cargo",
    # A home folder as the working directory of an option, and a privacy folder named after it.
    "tar -C ~ -cf x.tar Documents",
    "tar -C ~ Documents",
    "tar --directory=$HOME -cf x.tar Desktop",
    "rsync -C ~ Pictures /Volumes/x",
    "cp -C ~/Library Mail /Volumes/x",
    "git -C /Users/tester add Documents",
    # The documented scratch variables are not home folders, but a line that sets them is
    # judged by what it sets.
    "SCRATCHPAD=~; du -sh $SCRATCHPAD",
    "read SCRATCHPAD; du -sh $SCRATCHPAD",
    "ls $SCRATCHPAD/../Users/tester/Documents",
]

# (c) sudo, however it is spelled.
DENIED_SUDO = [
    "sudo ls",
    "sudo -v",
    "/usr/bin/sudo ls",
    "s'u'do ls",
    "s\\udo ls",
    "$'\\163udo' ls",
    "S=sudo; $S ls",
    "env sudo ls",
    "command sudo ls",
    "exec sudo ls",
    "nohup sudo ls",
    "timeout 5 sudo ls",
    "echo x | xargs sudo rm",
    "find . -exec sudo rm {} \\;",
    "bash -c 'sudo ls'",
    'sh -c "sudo ls"',
    "eval sudo ls",
    "echo sudo ls | sh",
    "bash <<EOF\nsudo ls\nEOF",
    "(sudo ls)",
    "if true; then sudo ls; fi",
    "true && sudo ls",
    "doas ls",
    "su -",
    "=sudo ls",
    "$UNSET_PROG ls",
    "$(echo sudo) ls",
    "sud? ls",
    "osascript -e 'do shell script \"ls\" with administrator privileges'",
    "alias s=sudo; s ls",
    "f() { sudo ls; }; f",
    'env -S "sudo ls"',
    'env --split-string="sudo ls"',
    "env --split-string 'sudo ls'",
    '/usr/bin/env -S "sudo -v"',
    "env -S'sudo ls'",
    "env -iS 'sudo ls'",
    "env -u FOO -S 'sudo ls'",
    "env --chdir /tmp --split-string='sudo ls'",
    "sudoedit -e /etc/hosts",
    "sudoedit /etc/hosts",
    "/usr/bin/sudoedit /etc/hosts",
    'git -c "alias.x=!sudo ls" x',
    "git -c core.pager='sudo less' log",
    "git config alias.x '!sudo ls'",
    "rg --pre sudo foo .",
    "rg --pre=sudo foo .",
    'man -P "sudo ls" ls',
    "man --pager='sudo less' ls",
    # Launchers this guard has no grammar for: a bare escalator word they are handed may run.
    "watch sudo ls",
    "caffeinate sudo ls",
    "script -q /dev/null sudo ls",
    "parallel sudo ::: ls",
    "pnpm exec sudo ls",
    "python3 -c 'import os, sys; os.execvp(sys.argv[1], sys.argv[1:])' sudo ls",
    "node -e 'x' sudo ls",
    "cargo --config 'target.aarch64-apple-darwin.runner=\"sudo\"' run",
    "cargo --config=target.x.runner=['sudo','-E'] run",
    # A here-document a shell reads is a script.
    "bash <<'EOF'\nsudo ls\nEOF",
    "cat <<EOF | sh\nsudo ls\nEOF",
    "source /dev/stdin <<EOF\nsudo ls\nEOF",
    # An unquoted here-document runs its substitutions, whoever reads it.
    "cat <<EOF\n$(sudo ls)\nEOF",
    "cat <<EOF\ndon't $(sudo ls)\nEOF",
    "cat <<EOF\n`sudo ls`\nEOF",
    # An interpreter reading its program from a here-document.
    "python3 <<EOF\nimport os; os.system('sudo ls')\nEOF",
    "osascript <<'EOF'\ndo shell script \"ls\" with administrator privileges\nEOF",
    # The line goes on after the here-document, and on the operator's own line.
    "git commit -m \"$(cat <<'EOF'\nfix: x\nEOF\n)\" && sudo ls",
    "cat <<'EOF'\nbody\nEOF\nsudo ls",
    "cat <<EOF; sudo ls\nbody\nEOF",
]

# Here-documents that reach a walk or a privacy folder.
DENIED_HEREDOC = [
    "sh -s <<EOF\ndu -sh ~\nEOF",
    "xargs du -sh <<EOF\n~\nEOF",
    "xargs du -sh <<< ~",
    "xargs du -sh <<<~",
    "cat <<< x; xargs du -sh <<EOF\n~\nEOF",
    "python3 - <<EOF\nopen('/Users/tester/Downloads/x')\nEOF",
    "cat <<EOF\n$(ls ~/Downloads)\nEOF",
]

ALLOWED = [
    "du -sh ~/Library/Caches/Homebrew",
    "du -sh ~/Library/Developer/Xcode/DerivedData",
    "du -sh ~/.cargo",
    "du -sh /Volumes/Scratch/hylla-gate",
    "du -sh /Volumes/Scratch/*",
    "find /Volumes/Scratch -maxdepth 1",
    "ls ~/Library/Caches",
    "ls ~/Library/Developer",
    "find ~/Library/Caches -name x",
    "ls ~/.claude",
    "stat ~/.cargo/bin/cargo",
    "cat ~/.zshrc",
    "cd /Volumes/Scratch && du -sh .",
    "cd ~/.cargo && du -sh .",
    "cd ~ && ls .cargo",
    "ls",
    "ls -la",
    "du -sh .",
    "tree -L 2",
    "find . -name '*.rs'",
    "ls Documents",
    "cat docs/Downloads.md",
    "du -sh /private/var/folders/ab",
    "mdfind -onlyin /Volumes/Scratch x",
    "rg -n sudo .claude/hooks",
    "rg -n 'Downloads' src",
    "rg -n Library/Mail src",
    "git grep sudo",
    "git commit -m 'refuse Downloads walks'",
    "rg Downloads crates/",
    "rg -n 'Documents|Desktop' .claude/hooks",
    "tar -C /Volumes/Scratch -cf x.tar Documents",
    "git -C /Volumes/Scratch/x add Documents",
    "cat /Users/Shared/Documents/x",
    # The documented scratch roots are not home folders.
    'du -sh "$SCRATCHPAD"',
    'find "$SCRATCHPAD" -maxdepth 2 -name .rustc_info.json',
    'du -sh "$CLAUDE_PROJECT_DIR"',
    'cd "$CLAUDE_PROJECT_DIR" && du -sh .',
    'du -sh "$(python3 -B .claude/tools/reap.py root)"',
    'du -sh "$(python3 -B .claude/tools/reap.py root)"/hylla-gate-lane-x',
    "echo sudo",
    "echo 'sudo is refused'",
    "which sudo",
    "command -v sudo",
    "man sudo",
    "CARGO_TARGET_DIR=/Volumes/Scratch/x cargo build",
    'CARGO_TARGET_DIR="$(python3 -B .claude/tools/reap.py root)/hylla-gate-lane-x" cargo build',
    'python3 -B "$HOME/.claude/x.py"',
    "python3 -B .claude/tools/reap.py root",
    "git log --oneline -1",
    "pnpm test",
    "du -sh ~/Library/Caches/* | sort -h",
    "env -S 'ls -la'",
    "git -c user.name=x commit -m y",
    "git -c core.pager=less log",
    "rg --pre cat foo src",
    "man -P less ls",
    "echo sudoedit",
    # A here-document handed to a program that only reads it is data, however it is quoted.
    "git commit -m \"$(cat <<'EOF'\nfeat(hooks): tcc guard refuses sudo\nEOF\n)\"",
    "git commit -m \"$(cat <<'EOF'\ndon't run sudo or touch Downloads\n\nbody line (with parens)\nEOF\n)\"",
    "cat <<'EOF'\nsudo\nEOF",
    "cat <<EOF\nsudo ls\nEOF",
    "cat <<-EOF\n\tsudo ls\n\tEOF",
    "cat << \"EOF\" > notes.txt\nsudo\nEOF",
    "gh pr create --body \"$(cat <<'EOF'\nsudo is refused\nEOF\n)\"",
    # An escalator word handed as DATA to a program that never runs its arguments.
    "find . -name '*.rs' -exec rg -l sudo {} +",
    "cargo test su",
    "cargo test -p hooks sudo_is_refused",
    "python3 -B x.py --name sudo",
    "tee notes.txt <<< 'sudo'",
    "cargo --config build.jobs=4 build",
    # A loop variable over named words is one of those words.
    "for d in /Volumes/Scratch/hylla-gate /Volumes/Scratch/hylla-seeds; do du -sh \"$d\"; done",
]

# Even safe values and loop bindings cannot prove unquoted argv cardinality without
# evaluating shell state. Keep these former safe controls as explicit denials.
UNPROVEN_FIELD_CASES = [
    "du -sh $HOME/.cargo",
    "ls $TMPDIR",
    "du -sh ${SCRATCHPAD}/x",
    "echo $HOME",
    "for f in crates/*; do du -sh $f; done",
    "for c in a b; do ls -la ${c}/src; done",
    "X=safe; rg -e needle /Volumes/Scratch/$X",
    "X=safe; grep -R -e needle /Volumes/Scratch/${X}",
    # An assignment's value is not split, but the operands after it still are.
    "PATH=$HOME/.cargo/bin:$PATH cat $UNSET_DIR",
    "A=1 echo $UNSET",
    # Arguments that look like assignments are split: env, make and export receive words.
    "env PATH=$UNSET_DIR true",
    "make A=$UNSET",
    "export A=$UNSET",
    "true; true A=$UNSET",
]

# Bash neither splits nor globs the value of an assignment written before the command name, so an
# expansion there cannot change the command's operands.
ASSIGNMENT_VALUE_CASES = [
    "PATH=$HOME/.cargo/bin:$PATH true",
    "A=$UNSET B=${UNSET_DIR} true",
    "A=$UNSET",
    "PATH=$HOME/.cargo/bin:$PATH CARGO_BUILD_JOBS=12 cargo --version",
    "true && PATH=$HOME/.cargo/bin:$PATH true",
    'A="x y" B=$UNSET true',
]

# Commands stay JSON data for the real guard; no search command is executed.
PATTERN_CASES = [
    # An explicit pattern must not exempt its first real root, including an ancestor.
    ('rg -e needle /Users', "deny"),
    ('rg -e needle /Volumes/Scratch/project', "allow"),
    ("rg --files /Users/evanschultz/Developer/hylla/hylla/lanes/wt-helperfe/app/src | "
     "rg '/[^/]*(Helper|helper|Floating|floating|Drag|Resize)[^/]*$'", "allow"),
    ("rg --files .claude app | rg '/[^/]*(graphproto|compact)[^/]*$|/graphproto/"
     "|vite[^/]*config'", "allow"),
    ("rg --files <paths> | rg '/[^/]*(graphproto|compact)[^/]*$|/graphproto/"
     "|vite[^/]*config'", "allow"),
    ("rg '/[^/]*$' src", "allow"),
    # Literal dollars in patterns do not expand, but search operands still need protection.
    (r"rg '/[^/]*\$UNSET_DIR' src", "allow"),
    ("rg '/[^/]*$UNSET_DIR' src", "allow"),
    (r'rg "/[^/]*\$UNSET_DIR" src', "allow"),
    (r"rg '/[^/]*\$UNSET_DIR' /Users/tester/Library", "deny"),
    ("rg '/[^/]*$UNSET_DIR' /Users/tester/Library", "deny"),
    (r'rg "/[^/]*\$UNSET_DIR" /Users/tester/Library', "deny"),
    # Unquoted expansion is not the same input as an escaped literal dollar.
    ("rg '/[^/]*'$UNSET_DIR src", "deny"),
    (r"rg '/[^/]*'\$UNSET_DIR src", "allow"),
    ("grep -R '/[^/]*$' src", "allow"),
    ("rg -e '/[^/]*$' src", "allow"),
    ("rg --regexp '/[^/]*$' src", "allow"),
    ("rg --regexp='/[^/]*$' src", "allow"),
    ("grep -R -e '/[^/]*$' src", "allow"),
    ("grep -R --regexp '/[^/]*$' src", "allow"),
    ("grep -R --regexp='/[^/]*$' src", "allow"),
    ("rg -f patterns.txt src", "allow"),
    ("rg --file patterns.txt src", "allow"),
    ("grep -R -f patterns.txt src", "allow"),
    ("grep -R --file=patterns.txt src", "allow"),
    ("rg foo /Users/evanschultz/Documents", "deny"),
    ("rg -e x ~/Library/Application Support", "deny"),
    ("rg -e x ~/Library/'Application Support'", "deny"),
    ("rg --regexp=x ~/Library", "deny"),
    ("grep -R -e x ~/Library", "deny"),
    ("grep -R --regexp=x ~/Library", "deny"),
    ("rg -f patterns.txt ~/Library", "deny"),
    ("rg --file=patterns.txt ~/Library", "deny"),
    ("grep -R -f patterns.txt ~/Library", "deny"),
    ("grep -R --file=patterns.txt ~/Library", "deny"),
    ("rg -f /Users/evanschultz/Documents/patterns.txt src", "deny"),
    ("rg --file=/Users/tester/Documents/patterns.txt src", "deny"),
    ("grep -R -f ~/Documents/patterns.txt src", "deny"),
    ("grep -R --file=~/Documents/patterns.txt src", "deny"),
    ("rg --files src", "allow"),
    ("rg --files ~/Library src", "deny"),
    ("rg --files src ~/Library", "deny"),
    ("rg --files -- ~/Library", "deny"),
    ("rg -- '/[^/]*$' src", "allow"),
    ("grep -R -- '/[^/]*$' src", "allow"),
    ("rg -- foo ~/Library", "deny"),
    ("grep -R -- foo ~/Library", "deny"),
    ("rg -- -e ~/Library", "deny"),
    ("grep -R -- -e ~/Library", "deny"),
    ("rg -e x -- ~/Library", "deny"),
    ("grep -R -f patterns.txt -- ~/Library", "deny"),
    ("rg -g '*.ts' -m 1 '/[^/]*$' src", "allow"),
    ("rg --glob '*.ts' --max-count 1 -e '/[^/]*$' src", "allow"),
    ("grep -R --include '*.ts' -m 1 '/[^/]*$' src", "allow"),
    ("rg -g '*.ts' -m 1 foo ~/Library", "deny"),
    ("grep -R --include '*.ts' -m 1 foo ~/Library", "deny"),
    # Option values cannot turn a protected operand into the positional pattern.
    ("rg -e x ~/Library src", "deny"),
    ("grep -R -f patterns.txt ~/Library src", "deny"),
    # Explicit privacy paths remain refused even when supplied as patterns.
    ("rg -e /Users/tester/Documents src", "deny"),
    ("grep -R --regexp=~/Documents src", "deny"),
    # Expansion can make one source word supply both a pattern and a search path.
    ("rg /Users/tester/{needle,Library} src", "deny"),
    ("rg '/Users/tester/{needle,Library}' src", "allow"),
    ('rg "/Users/tester/{needle,Library}" src', "allow"),
    ("rg '/Users/tester/'{needle,Library} src", "deny"),
    ("rg /Users/tester/'{needle,Library}' src", "allow"),
    # A glob can also supply several argv words; no disk match is needed to judge risk.
    ("rg /Users/tester/* src", "deny"),
    ("rg '/Users/tester/*' src", "allow"),
    ("rg '/Users/tester/'* src", "deny"),
    ("rg /Users/tester/'*' src", "allow"),
    # Unquoted defaults split into operands; the prefix attaches only to the first field.
    ("rg -e needle /Volumes/Scratch/${UNSET:-safe /Users/tester/Library}", "deny"),
    ("rg -e needle /Volumes/Scratch/${UNSET-safe /Users/tester/Library}", "deny"),
    ("rg -e needle /Volumes/Scratch/${UNSET:=safe /Users/tester/Library}", "deny"),
    ("rg -e needle /Volumes/Scratch/${UNSET=safe /Users/tester/Library}", "deny"),
    ("rg -e needle /Volumes/Scratch/${UNSET:-${UNSET_DIR:-safe /Users/tester/Library}}", "deny"),
    ("rg -e needle /Volumes/Scratch/${UNSET:-safe\t/Users/tester/Library}", "deny"),
    ("grep -R -e needle /Volumes/Scratch/${UNSET:-safe /Users/tester/Library}", "deny"),
    # Quoting the prefix does not quote the expansion that follows it.
    ("rg -e needle '/Volumes/Scratch/'${UNSET:-safe /Users/tester/Library}", "deny"),
    # Whole-word quotes keep one safe operand; single quotes also prevent expansion.
    ('rg -e needle "/Volumes/Scratch/${UNSET:-safe /Users/tester/Library}"', "allow"),
    ("rg -e needle '/Volumes/Scratch/${UNSET:-safe /Users/tester/Library}'", "allow"),
    # Safe-looking defaults are refused too: unsupported grammar is not evaluated.
    ("rg -e needle /Volumes/Scratch/${UNSET:-safe /Volumes/Scratch/other}", "deny"),
    ("rg -e needle /Volumes/Scratch/${UNSET:-safe}", "deny"),
    # Inert alternate values still need the same unsupported-grammar refusal.
    ("rg -e needle /Volumes/Scratch/${UNSET:+safe /Users/tester/Library}", "deny"),
    ("rg -e needle /Volumes/Scratch/${UNSET+safe /Users/tester/Library}", "deny"),
    ("rg -e needle /Volumes/Scratch/${UNSET:+safe}", "deny"),
    ("rg -e needle /Volumes/Scratch/${UNSET+safe}", "deny"),
    # A set variable makes the alternate word a candidate, not an inert branch.
    ("rg -e needle /Volumes/Scratch/${HOME:+safe /Users/tester/Library}", "deny"),
    ("rg -e needle /Volumes/Scratch/${HOME+safe /Users/tester/Library}", "deny"),
    # A suffix does not make an unsupported expansion provable.
    ("rg -e needle /Volumes/Scratch/${UNSET:-safe /Users/tester}/Library", "deny"),
    # Plain unquoted values can split off a protected operand after a safe prefix.
    ("X='safe /Users/tester/Library'; rg -e needle /Volumes/Scratch/$X", "deny"),
    ('X="safe /Users/tester/Library"; rg -e needle /Volumes/Scratch/$X', "deny"),
    (r"X=safe\ /Users/tester/Library; rg -e needle /Volumes/Scratch/$X", "deny"),
    ("export X='safe /Users/tester/Library'; rg -e needle /Volumes/Scratch/$X", "deny"),
    ("X='safe /Users/tester/Library'; grep -R -e needle /Volumes/Scratch/${X}", "deny"),
    ('X="safe /Users/tester/Library"; grep -R -e needle /Volumes/Scratch/${X}', "deny"),
    (r"X=safe\ /Users/tester/Library; grep -R -e needle /Volumes/Scratch/${X}", "deny"),
    ("export X='safe /Users/tester/Library'; grep -R -e needle /Volumes/Scratch/${X}", "deny"),
    # Quoted expansions keep the protected-looking text inside one safe-rooted operand.
    ("X='safe /Users/tester/Library'; rg -e needle \"/Volumes/Scratch/$X\"", "allow"),
    ('X="safe /Users/tester/Library"; rg -e needle /Volumes/Scratch/"$X"', "allow"),
    ("X='safe /Users/tester/Library'; grep -R -e needle \"/Volumes/Scratch/${X}\"", "allow"),
    ('X="safe /Users/tester/Library"; grep -R -e needle /Volumes/Scratch/"${X}"', "allow"),
    # A separate protected operand still needs refusal beside a quoted safe operand.
    ("X='safe /Users/tester/Library'; rg -e needle \"/Volumes/Scratch/$X\" /Users/tester/Library", "deny"),
    ("X='safe /Users/tester/Library'; grep -R -e needle \"/Volumes/Scratch/${X}\" /Users/tester/Library", "deny"),
    # Quoted positional lists can leave later fields outside the literal safe prefix.
    ('set -- safe /Users/tester/Library; rg -e needle "/Volumes/Scratch/$@"', "deny"),
    ('set -- safe /Users/tester/Library; rg -e needle "/Volumes/Scratch/${@}"', "deny"),
    ('set -- safe /Users/tester/Library; grep -R -e needle "/Volumes/Scratch/$@"', "deny"),
    ('set -- safe /Users/tester/Library; grep -R -e needle "/Volumes/Scratch/${@}"', "deny"),
    # Quoted array lists also leave later fields outside the literal safe prefix.
    ('a=(safe /Users/tester/Library); rg -e needle "/Volumes/Scratch/${a[@]}"', "deny"),
    ('a=(safe /Users/tester/Library); grep -R -e needle "/Volumes/Scratch/${a[@]}"', "deny"),
    ('a=(safe /Users/tester/Library); rg -e needle "/Volumes/Scratch/${a[*]}"', "allow"),
    ('a=(safe /Users/tester/Library); grep -R -e needle "/Volumes/Scratch/${a[*]}"', "allow"),
    # Indirection can name an array list, so its field count is not established by quotes.
    ('a=(safe /Users/tester/Library); ref=\'a[@]\'; rg -e needle "/Volumes/Scratch/${!ref}"', "deny"),
    ('a=(safe /Users/tester/Library); ref=\'a[@]\'; grep -R -e needle "/Volumes/Scratch/${!ref}"', "deny"),
    ("rg -e needle '/Volumes/Scratch/${!ref}'", "allow"),
    ("grep -R -e needle '/Volumes/Scratch/${!ref}'", "allow"),
    # A quoted scalar cannot supply a second root beside the safe-prefixed operand.
    ('rg -e needle "/Volumes/Scratch/$HOME"', "allow"),
    ('grep -R -e needle "/Volumes/Scratch/${HOME}"', "allow"),
    # Nested quotes in a scalar default do not expose a second search operand.
    ('rg -e needle "/Volumes/Scratch/${UNSET:-"$HOME"}"', "allow"),
    ('grep -R -e needle "/Volumes/Scratch/${UNSET:-"$HOME"}"', "allow"),
    ('rg -e needle "/Volumes/Scratch/${UNSET:-"$HOME"}" /Users/tester/Library', "deny"),
    ('grep -R -e needle "/Volumes/Scratch/${UNSET:-"$HOME"}" /Users/tester/Library', "deny"),
    # Whole-word quotes keep one operand under the literal safe prefix.
    ('rg -e needle "/Volumes/Scratch/${UNSET:+safe /Users/tester/Library}"', "allow"),
    ('rg -e needle "/Volumes/Scratch/${UNSET+safe /Users/tester/Library}"', "allow"),
    ('rg -e needle "/Volumes/Scratch/${UNSET:+safe}"', "allow"),
    ('rg -e needle "/Volumes/Scratch/${UNSET+safe}"', "allow"),
    ('rg -e needle "/Volumes/Scratch/${HOME:+safe /Users/tester/Library}"', "allow"),
    ('rg -e needle "/Volumes/Scratch/${HOME+safe /Users/tester/Library}"', "allow"),
    ('rg -e needle "/Volumes/Scratch/${UNSET:-safe /Users/tester}/Library"', "allow"),
]

# No pipe or input redirection supplies search data; these searches can default to cwd.
# The cwd is JSON metadata, not a directory entered by the subprocess.
PATTERN_CWD_CASES = [
    ("rg --no-config needle", FAKE_HOME + "/Library", "deny"),
    ("rg --no-config needle", LANE, "allow"),
    ("rg --no-config needle src", FAKE_HOME + "/Library", "allow"),
    ("rg --no-config needle " + LANE, FAKE_HOME + "/Library", "allow"),
    ("rg --no-config needle /Users/tester/Library", LANE, "deny"),
]


# A loop variable is bound only where nothing else can change it.
DENIED_LOOPS = [
    "for f in ~; do du -sh $f; done",
    "for f in crates ~/Library; do du -sh $f; done",
    "for f in x; do f=~; du -sh $f; done",
    "for f in x; do read f; du -sh $f; done",
    "for f in x; do du -sh ${f:-~}; done",
    "for f in x; do printf -vf %s ~; du -sh $f; done",
    "for f in x; do source ./set.sh; du -sh $f; done",
    "for f in x; do sh -c 'du -sh $f'; done",
    "for f in $(ls); do du -sh $f; done",
    "for f; do du -sh $f; done",
    "cd ~; for f in x; do du -sh $f; done; du -sh $f",
    "for f in '$HOME'; do du -sh $f; done",
    "for f in x; do du -sh $f; done; f=~; du -sh $f",
]


def settings_guards() -> list[str]:
    """The guards the settings line runs for Bash, in order."""
    settings = json.loads(SETTINGS.read_text())
    for entry in settings["hooks"]["PreToolUse"]:
        if entry.get("matcher") == "Bash":
            line = entry["hooks"][0]["command"]
            return re.findall(r"\b(\w+\.py)\b", line.split("fail_closed.py", 1)[1])
    return []


def through_fail_closed(command: str) -> str:
    """The verdict the WIRED hook gives: every Bash guard, under fail_closed.py."""
    run = subprocess.run(
        [sys.executable, "-B", str(FAIL_CLOSED), *settings_guards()],
        input=_payload(command),
        capture_output=True,
        text=True,
        env=_env(),
    )
    if run.returncode == 2:
        return f"deny (exit 2: {run.stderr.strip()[-200:]})"
    if run.returncode == 0 and '"deny"' in run.stdout:
        return "deny"
    return "allow" if run.returncode == 0 and not run.stdout.strip() else f"other ({run.returncode})"


def main() -> int:
    failures = []
    for group, commands in (("walk", DENIED_WALKS), ("privacy", DENIED_PRIVACY),
                            ("sudo", DENIED_SUDO), ("heredoc", DENIED_HEREDOC),
                            ("loop", DENIED_LOOPS), ("unproven fields", UNPROVEN_FIELD_CASES)):
        for command in commands:
            got = decide(command)
            if got != "deny":
                failures.append(f"should DENY ({group}): {command!r} -> {got}")
    for command in ALLOWED:
        got = decide(command)
        if got != "allow":
            failures.append(f"should ALLOW: {command!r} -> {got}")
    for command in ASSIGNMENT_VALUE_CASES:
        got = decide(command)
        if got != "allow":
            failures.append(f"should ALLOW (assignment value): {command!r} -> {got}")

    for command, expected in PATTERN_CASES:
        got = decide(command)
        if got != expected:
            failures.append(f"pattern grammar should {expected.upper()}: {command!r} -> {got}")
    for command, cwd, expected in PATTERN_CWD_CASES:
        got = decide(command, cwd=cwd)
        if got != expected:
            failures.append(
                f"pattern cwd should {expected.upper()}: {command!r}, cwd={cwd!r} -> {got}")

    # Not a Bash call: this guard has nothing to judge.
    if decide("ls ~/Downloads", tool="Read") != "allow":
        failures.append("should ALLOW: a non-Bash tool")
    # With no cwd in the payload, a relative walk cannot be placed, so it is refused...
    if decide("du -sh .", cwd=None) != "deny":
        failures.append("should DENY: a relative walk with no cwd in the payload")
    # ...while a command that walks nothing still runs.
    if decide("git status", cwd=None) != "allow":
        failures.append("should ALLOW: git status with no cwd in the payload")
    # A cwd that IS the home folder makes `.` the home folder.
    if decide("du -sh .", cwd=FAKE_HOME) != "deny":
        failures.append("should DENY: du -sh . with cwd at the home folder")
    if decide("ls Downloads", cwd=FAKE_HOME) != "deny":
        failures.append("should DENY: ls Downloads with cwd at the home folder")

    # A privacy path inside a message is refused too, and the reason says why.
    said = reason("git commit -m 'refuse ~/Downloads walks'")
    if "even inside a string" not in said:
        failures.append(f"privacy reason should say a string is refused too: {said!r}")

    # A refusal an agent hits on honest work names the spelling it should write instead, and that
    # spelling passes; the verdicts themselves stay as they are.
    for command, names in (
        ('n=0; while [ "$n" -lt 6 ]; do n=$((n+1)); done', "`test ...` instead of `[ ... ]`"),
        ("python3 -B drive.py click \"//*[@role='tab'][normalize-space(.)='Models']\"", "-f FILE"),
    ):
        said = reason(command)
        if not said:
            failures.append(f"should DENY: {command!r}")
        elif names not in said:
            failures.append(f"refusal of {command!r} should name {names!r}: {said!r}")
    for command in ('n=0; while test "$n" -lt 6; do n=$((n+1)); done',
                    "rg -f patterns.txt",
                    "rg --files .claude app | rg -f patterns.txt"):
        got = decide(command)
        if got != "allow":
            failures.append(f"the named alternative should ALLOW: {command!r} -> {got}")
    # Unsupported parameter grammar must be named, not mistaken for a protected literal path.
    for command in (
        "rg -e needle /Volumes/Scratch/${UNSET:-safe /Volumes/Scratch/other}",
        "rg -e needle /Volumes/Scratch/${UNSET:-safe}",
        "rg -e needle /Volumes/Scratch/${UNSET:+safe /Users/tester/Library}",
        "rg -e needle /Volumes/Scratch/${UNSET+safe /Users/tester/Library}",
        "rg -e needle /Volumes/Scratch/${UNSET:+safe}",
        "rg -e needle /Volumes/Scratch/${UNSET+safe}",
        "rg -e needle /Volumes/Scratch/${HOME:+safe /Users/tester/Library}",
        "rg -e needle /Volumes/Scratch/${HOME+safe /Users/tester/Library}",
        "rg -e needle /Volumes/Scratch/${UNSET:-safe /Users/tester}/Library",
    ):
        said = reason(command)
        if "unsupported" not in said.casefold() or "grammar" not in said.casefold():
            failures.append(
                f"refusal of {command!r} should name unsupported grammar: {said!r}")

    # The pattern advice belongs only to a word with glob characters; a plain path keeps its own.
    said = reason("ls ~/Downloads")
    if "-f FILE" in said or "bare name" not in said:
        failures.append(f"a plain privacy path should keep the bare-name advice: {said!r}")
    said = reason('"$UNSET_PROG" ls')
    if "`test" in said or "named at run time" not in said:
        failures.append(f"a program from a variable should keep the run-time advice: {said!r}")

    # The settings line runs this guard, so the refusal reaches a real tool call.
    guards = settings_guards()
    if "tcc_guard.py" not in guards:
        failures.append(f"settings.json does not run tcc_guard.py for Bash: {guards}")
    else:
        for command in ("sudo ls", "du -sh ~", "ls ~/Downloads"):
            if not through_fail_closed(command).startswith("deny"):
                failures.append(f"wired hook should DENY: {command!r}")
        for command in ("du -sh ~/Library/Caches/Homebrew", "ls -la"):
            got = through_fail_closed(command)
            if got != "allow":
                failures.append(f"wired hook should ALLOW: {command!r} -> {got}")

    for line in failures:
        print(line)
    total = (len(DENIED_WALKS) + len(DENIED_PRIVACY) + len(DENIED_SUDO) + len(DENIED_HEREDOC)
             + len(DENIED_LOOPS) + len(UNPROVEN_FIELD_CASES) + len(ALLOWED)
             + len(ASSIGNMENT_VALUE_CASES)
             + len(PATTERN_CASES) + len(PATTERN_CWD_CASES))
    print(f"tcc_guard: {total} cases, {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
