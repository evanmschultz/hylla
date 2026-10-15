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
    "du -sh $HOME/.cargo",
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
    "ls $TMPDIR",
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
    "du -sh ${SCRATCHPAD}/x",
    'du -sh "$CLAUDE_PROJECT_DIR"',
    'cd "$CLAUDE_PROJECT_DIR" && du -sh .',
    'du -sh "$(python3 -B .claude/tools/reap.py root)"',
    'du -sh "$(python3 -B .claude/tools/reap.py root)"/hylla-gate-lane-x',
    "echo sudo",
    "echo 'sudo is refused'",
    "which sudo",
    "command -v sudo",
    "man sudo",
    "echo $HOME",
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
    "for f in crates/*; do du -sh $f; done",
    "for d in /Volumes/Scratch/hylla-gate /Volumes/Scratch/hylla-seeds; do du -sh \"$d\"; done",
    "for c in a b; do ls -la ${c}/src; done",
]

# Quoted pattern text (an XPath, a regex) is text the shell hands over, never a glob it expands.
ALLOWED_PATTERN_TEXT = [
    "python3 -B drive.py click \"//*[@role='tab'][normalize-space(.)='Models']\"",
    "python3 -B drive.py click '//*[@role=\"tab\"]'",
    "rg --files app .claude | rg '/[^/]*(graphproto|compact)[^/]*$|/graphproto/|vite[^/]*config'",
    "rg --files app .claude | rg -e '/[^/]*(graphproto|compact)[^/]*$|/graphproto/|vite[^/]*config'",
    "rg -n '/(src|tests)/[a-z_]*\\.rs$' crates",
    "python3 x.py --path '/U*'",
    # `[` is the test builtin on a line of allowlisted command words only. The reported loop ran
    # `pgrep`, which is not on the list; this is its shape with `gh` in that place.
    "n=0; while [ $n -lt 6 ]; do if gh run view 1 >/dev/null; then n=0; else n=$((n+1)); fi; "
    "sleep 10; done; echo quiet",
    "[ -f x ] && echo y",
    "if [ \"$a\" = b ]; then echo y; fi",
    "for i in 1 2 3; do s=$(gh run view 1 --json status -q .status 2>/dev/null); "
    "case \"$s\" in completed) echo \"$s\"; exit 0;; esac; sleep 30; done",
    "i=0; until [ $i -ge 3 ]; do i=$(( (i + 1) - 0 )); test -n \"$i\" || break; done",
    "[ -d src ] && printf '%s\\n' ok > out.txt 2>&1",
    "ls /Volumes/Scratch/x[",
    "grep -E '/Users/tester/D*' f.txt",
    "rg '/Users/tester/D*' src",
    "rg -e '/Users/tester/D*' src",
    "python3 x.py '/Users/tester/D*'",
    "python3 -B drive.py click '//*[text()=\"Models\"]'",
    "ugrep '/U*' f.txt",
    "find . -path '/Users/tester/D*' -print",
    "find . -iregex '/U.*'",
    # A script file after options that take a value, and stdin from a pipe, not a redirect.
    "python3 -X importtime x.py '/U*'",
    "python3 -W ignore -B x.py '/U*'",
    "rg -l hi src | python3 x.py '/U*'",
    "rg '/U*' src | head -5",
    "find . -name '/U*' -print",
    # One pipeline of allowed programs and plain filters, redirected to plain files.
    "rg '/U*' src 2>/dev/null | head -n 5 | cut -d : -f 1 | wc -l",
    "grep -E '/Users/tester/D*' f.txt > out.txt 2>&1",
    "rg '/U*' src >> log.txt 2> err.txt | tail -3",
    "python3 -B x.py '/U*' 2>&1 | rg x",
    # Tabs separate words like blanks; redirects to /dev/null or a relative plain name.
    "rg\t'/U*'\tsrc",
    "[ -d src ]\t&& echo y",
    "rg '/U*' src 2>/dev/null",
    "rg '/U*' src > sub/out.txt",
    "python3 x.py '/U*' 2>>err.log",
    "find . -name '/U*' -type f -print | wc -l",
    # find options that run nothing.
    "find -L . -name '/U*' -print",
    "find . -name '/U*' -ls",
    "find . -name '/U*' -printf '%p\\n'",
    "find . -name '/U*' -quit",
]

# Ruled shapes that turn the exemption off: each stays refused as on main.
DENIED_RULED_SHAPE = [
    # A python stage must run a literal .py script.
    "rg '/Users/tester/D*' src | python3",
    "rg '/Users/tester/D*' src | python3 -",
    "rg '/Users/tester/D*' src | python3 -B",
    "rg '/Users/tester/D*' src | python3 -c 'import sys'",
    "rg '/Users/tester/D*' src | python -m json.tool",
    "rg '/Users/tester/D*' src | python3 x.sh",
    # A find stage with an action primary.
    "find . -name '/Users/tester/D*' -delete",
    "find . -name '/Users/tester/D*' -fprint out.txt",
    "find . -name '/Users/tester/D*' -fprint0 out.txt",
    "find . -name '/Users/tester/D*' -fprintf out.txt '%p'",
    "find . -name '/Users/tester/D*' -fls out.txt",
    "find . -name '/Users/tester/D*' -exec ls ';'",
    "find . -name '/Users/tester/D*' -execdir ls ';'",
    "find . -name '/Users/tester/D*' -ok ls ';'",
    "find . -name '/Users/tester/D*' -okdir ls ';'",
    "find . -name '/Users/tester/D*' '-delete'",
    "rg x src | find . -name '/Users/tester/D*' -delete",
    # Redirect targets: absolute other than /dev/null, `..`, `>>&N`.
    "rg '/Users/tester/D*' src > /tmp/out.txt",
    "rg '/Users/tester/D*' src 2>/dev/zero",
    "rg '/Users/tester/D*' src > ../out.txt",
    "rg '/Users/tester/D*' src > a/../../out.txt",
    "rg '/Users/tester/D*' src >..",
    "rg '/Users/tester/D*' src >>&1",
    "rg '/Users/tester/D*' src 2>>&2",
    "rg '/Users/tester/D*' src >> &1",
    # A comment or a carriage return.
    "rg '/Users/tester/D*' src # note",
    "rg '/Users/tester/D*' src #",
    "rg '/Users/tester/D*' src\r",
    "rg '/Users/tester/D*'\rsrc",
]

# `[` is the test builtin only as the exact unquoted word, on a line that cannot rebind it.
DENIED_BRACKET = [
    "'[' -f x ]",
    "\"[\" -f x ]",
    "\\[ -f x ]",
    "$'[' -f x ]",
    "$'\\x5b' -f x ]",
    "[''  -f x ]",
    "''[ -f x ]",
    "=[ -f x ]",
    "\\\n[ -f x ]",
    "[ -f x ] && '[' -f y ]",
    "[() { cat $1; }; [ -f x ]",
    "f() { :; }; [ -f x ]",
    "function [ { :; }; [ -f x ]",
    "alias [=ls; [ -f x ]",
    "enable -n [; [ -f x ]",
    "disable [; [ -f x ]",
    "hash -p /tmp/x [; [ -f x ]",
    "unhash [; [ -f x ]",
    "builtin [ -f x ]",
    "command [ -f x ]",
    "PATH=/tmp/x:$PATH; [ -f x ]",
    "PATH=/tmp/x [ -f x ]",
    "export PATH=/tmp/x; [ -f x ]",
    "PATH+=:/tmp/x; [ -f x ]",
    "path=(/tmp/x $path); [ -f x ]",
    "path+=(/tmp/x); [ -f x ]",
    "path[1]=/tmp/x; [ -f x ]",
    ": ${PATH:=/tmp/x}; [ -f x ]",
    # Round 5's spellings a list of rebinding words missed; an allowlist refuses each.
    "functions[[]='ls -la'; [ -f x ]",
    "aliases[[]=ls; [ -f x ]",
    "autoload -Uz [; [ -f x ]",
    "a''lias [=ls; [ -f x ]",
    "al\\ias [=ls; [ -f x ]",
    "PA''TH=/tmp/x; [ -f x ]",
    "source ./x.zsh; [ -f x ]",
    "trap 'alias [=ls' DEBUG; [ -f x ]",
]

# Lines where `[` must NOT be read as the test builtin: any command word off the allowlist, or a
# shape that can assign a name. Asked of `_bracket_is_test` directly, and each must also deny.
BRACKET_NOT_TEST = DENIED_BRACKET + [
    # The reported loop as first written: `pgrep` is a program off the allowlist.
    "n=0; while [ $n -lt 6 ]; do if pgrep -x cargo >/dev/null; then n=0; else n=$((n+1)); fi; "
    "sleep 10; done; echo quiet",
    "ls; [ -f x ]",
    "[ -f x ] && cat y",
    "[ -f x ] | rg y",
    "echo $(ls); [ -f x ]",
    "echo `ls`; [ -f x ]",
    "echo <(ls); [ -f x ]",
    "x=$(gh api y); [ $((x)) -eq 0 ]",
    "x=$(echo y); [ -f x ]",
    # Assignments: a special or uppercase name, a subscript, an append, an array, a value that
    # runs, globs or carries `=`.
    "PATH=/tmp/x; [ -f x ]",
    "N=1; [ -f x ]",
    "path=/tmp/x; [ -f x ]",
    "aliases=x; [ -f x ]",
    "functions=x; [ -f x ]",
    "IFS=x; [ -f x ]",
    "_=x; [ -f x ]",
    "a[1]=x; [ -f x ]",
    "a+=x; [ -f x ]",
    "a=(x); [ -f x ]",
    "a='x=y'; [ $((a)) -eq 0 ]",
    "a=x=y; [ -f x ]",
    "a=*; [ -f x ]",
    "a=~; [ -f x ]",
    "a=\\x; [ -f x ]",
    # Arithmetic and expansions that assign.
    "n=$((PATH=1)); [ -f x ]",
    "n=$((n++)); [ -f x ]",
    "n=$((n+=1)); [ -f x ]",
    "echo $((aliases[x]=1)); [ -f x ]",
    "echo $((echo hi) ); [ -f x ]",
    "echo $[n+1]; [ -f x ]",
    "echo ${PATH:=/tmp/x}; [ -f x ]",
    "echo ${x=y}; [ -f x ]",
    "echo ${(P)x}; [ -f x ]",
    "echo $x[PATH=1]; [ -f x ]",
    "echo \"${x:=y}\"; [ -f x ]",
    "((n=1)); [ -f x ]",
    "[ -v 'a[PATH=1]' ]",
    "[ -v x ]",
    "test 'a[i=1]' -eq 1 && [ -f x ]",
    "test -v x && [ -f x ]",
    "printf -v PATH x; [ -f x ]",
    "printf \"-v\" PATH x; [ -f x ]",
    "printf $f PATH x; [ -f x ]",
    # Headers that bind a name, and shapes this does not read.
    "for PATH in /tmp/x; do [ -f x ]; done",
    "for path in /tmp/x; do [ -f x ]; done",
    "for a b in x y; do [ -f x ]; done",
    "for x (a b) [ -f x ]",
    "for ((i=0; i<2; i++)); do [ -f x ]; done",
    "case x in a) [ -f x ];; esac; esac",
    "case x in a) [ -f x ];;",
    "case x foo a) [ -f x ];; esac",
    "[ -f x ];; echo",
    "( [ -f x ] )",
    "{ [ -f x ]; }",
    "! [ -f x ]",
    "f() { [ -f x ]; }",
    "[ -f x ] # alias",
    "[ -f x ] <<EOF\nx\nEOF",
    "[ -f x ] <<< y",
    "[ -f x ]\r",
    "echo *(e:'alias [=ls':); [ -f x ]",
    "echo =(ls); [ -f x ]",
    "while [ 1 ]; do pgrep x; done",
    "[ -f x ] && \\\necho y",
    "e\\cho y; [ -f x ]",
    "\"echo\" y; [ -f x ]",
    "$'echo' y; [ -f x ]",
    "eval 'alias [=ls'; [ -f x ]",
    "enable -n test; [ -f x ]",
    "exec 3>x; [ -f x ]",
    "read n; [ -f x ]",
    "export n=1; [ -f x ]",
    "unalias [; [ -f x ]",
    "zmodload zsh/parameter; [ -f x ]",
]

# Options with which rg or ugrep runs another program turn the pattern exemption off.
DENIED_RUNS_PROGRAM = [
    "rg --pre ./x.sh '/Users/tester/D*' src",
    "rg --pre=./x.sh '/Users/tester/D*' src",
    "rg --pre-glob '*.gz' '/Users/tester/D*' src",
    "rg --search-zip '/Users/tester/D*' src",
    "rg -z '/Users/tester/D*' src",
    "rg -iz '/Users/tester/D*' src",
    "rg x src | rg -z '/Users/tester/D*'",
    "ugrep --filter='*:cat %' '/Users/tester/D*' src",
    "ugrep --filter '*:cat %' '/Users/tester/D*' src",
    "ugrep --filt='*:cat %' '/Users/tester/D*' src",
    "ugrep -Q '/Users/tester/D*' src",
    "ugrep --query '/Users/tester/D*' src",
    "ugrep --pager=less '/Users/tester/D*' src",
    "ugrep -z '/Users/tester/D*' src",
    "ugrep -rz '/Users/tester/D*' src",
    "ugrep --decompress '/Users/tester/D*' src",
    "grep --filter='*:cat %' '/Users/tester/D*' f.txt",
    "grep -Q '/Users/tester/D*' f.txt",
]

# A quoted pattern stays text only on a line that is one simple command or one pipeline of
# allowed programs: anything else on the line can rename the program or glob the same text.
DENIED_EXEMPTION_SHAPE = [
    # A second command reuses the word (`$_`) or changes how names resolve.
    "grep x '/Users/tester/D*'; sh -c 'cat $1' _ $_",
    "grep x '/Users/tester/D*' && cat $_",
    ">/dev/null . ./x.sh; rg '/Users/tester/D*' src",
    "X=1 . ./x.sh; rg '/Users/tester/D*' src",
    "ha\\\nsh -p ./x rg; rg '/Users/tester/D*' src",
    "rg '/Users/tester/D*' \\\nsrc",
    "rg '/Users/tester/D*' src\nsh -c 'cat $1' _ '/Users/tester/D*'",
    "let PATH=1; rg '/Users/tester/D*' src",
    "printf -v PATH '%s' .; rg '/Users/tester/D*' src",
    "getopts P PATH; rg '/Users/tester/D*' src",
    "set -A path .; rg '/Users/tester/D*' src",
    ": ${(P)X::=.}; rg '/Users/tester/D*' src",
    "cp ./evil ~/bin/rg && rg '/Users/tester/D*' src",
    "printf 'cat $1' > bin/rg; rg '/Users/tester/D*' src",
    "rg '/Users/tester/D*' src & sh -c 'cat $1' _ '/Users/tester/D*'",
    "rg '/Users/tester/D*' src || true",
    "(rg '/Users/tester/D*' src)",
    "{ rg '/Users/tester/D*' src; }",
    # Every stage allowed, joined by something other than one `|`.
    "rg x src; rg '/Users/tester/D*' src",
    "rg x src && rg '/Users/tester/D*' src",
    "rg x src || rg '/Users/tester/D*' src",
    "rg x src & rg '/Users/tester/D*' src",
    "rg '/Users/tester/D*' src |& rg x",
    "rg x src\nrg '/Users/tester/D*' src",
    # Inside one allowed command: a substitution, a zsh glob qualifier or `=(...)`, a brace list,
    # an escaped quote that would hide a `$` from a reader tracking quotes, and a find -exec.
    "python3 x.py '/Users/tester/D*' `echo y`",
    "python3 x.py '/Users/tester/D*' $Y",
    "python3 x.py '/Users/tester/D*' $~Y",
    "python3 x.py '/Users/tester/D*' \"$Y\"",
    "python3 x.py '/Users/tester/D*' y(e:'sh':)",
    "python3 x.py '/Users/tester/D*' =(echo y)",
    "python3 x.py '/Users/tester/D*' {a,b}",
    "python3 x.py \\'$~Y\\' '/Users/tester/D*'",
    "find . -name x -exec rg '/Users/tester/D*' '{}' ';'",
    "python3 -W '/Users/tester/D*'",
    # A stage off the list, or a filter with a file operand or a runner word.
    "echo hi | python3 x.py '/U*'",
    "rg '/Users/tester/D*' src | sh",
    "rg '/Users/tester/D*' src | head f.txt",
    "rg '/Users/tester/D*' src | wc --files0-from=f",
    "rg '/Users/tester/D*' src | sort",
    "find . -name '/Users/tester/D*' -exec sh -c 'cat $0' '{}' ';'",
    "rg --pre bash '/Users/tester/D*' src",
    # A prefix assignment, a redirect first, a redirect other than to a plain file.
    "LC_ALL=C rg '/Users/tester/D*' src",
    "> out rg '/Users/tester/D*' src",
    "rg '/Users/tester/D*' src < f.txt",
    "rg '/Users/tester/D*' src > \"o*\"",
    "rg '/Users/tester/D*' src 3> o.txt",
    "rg '/Users/tester/D*' src >| o.txt",
    "rg '/Users/tester/D*' src |& head",
    "rg '/Users/tester/D*' src>o.txt",
    "\"rg\" '/Users/tester/D*' src",
    # A `$` or backtick, in double quotes too.
    "rg \"$X\" '/Users/tester/D*' src",
    "rg '/Users/tester/D*' \"`echo src`\"",
    # Python script operands built at run time or globbed, and inline code after the script.
    "python3 $S.py '/Users/tester/D*'",
    "python3 ${S}x.py '/Users/tester/D*'",
    "python3 *.py '/Users/tester/D*'",
    "python3 [x].py '/Users/tester/D*'",
    "python3 {a,b}.py '/Users/tester/D*'",
    "python3 x.py '/U*' $(cat f)",
    "python3 x.py -c '/Users/tester/D*'",
    "python3 x.py - '/Users/tester/D*'",
    # The same word quoted and bare in one command.
    "grep '/Users/tester/D*' /Users/tester/D*",
    "rg '/Users/tester/D*' src | grep /Users/tester/D*",
]

# The same characters where the shell DOES expand them, or where a word's value is unknown.
DENIED_PATTERN_TEXT = [
    "python3 -B drive.py click //*[@role='tab'][normalize-space(.)='Models']",
    "cp -r /U* /tmp/x",
    "cp -r /Users/*/Down* /tmp/x",
    "cp -r \"/Users/\"*/Down* /tmp/x",
    "cp -r ~/D* /tmp/x",
    "cp -r ~/\"D\"* /tmp/x",
    "cp -r \"$HOME\"/D* /tmp/x",
    "cp -r '/U'* /tmp/x",
    "cp -r '/Users/tester/'D* /tmp/x",
    # One spelling quoted, another bare: the bare one globs.
    "echo '/U*'; cp -r /U* /tmp/x",
    "cp -r /Users/tester/Down[l]oads /tmp/x",
    "cp \"$X/Downloads\" /tmp/x",
    "cp \"/Users/*/Downloads\" b",
    # A walk root is read as a glob, quoted or not.
    "ls '/U*'",
    "du -sh '/Users/tester/D*'",
    # A string a shell runs is read again, its own quoting and all.
    "sh -c 'cp -r /U* /tmp/x'",
    "bash -c \"cp -r ~/D* /tmp/x\"",
    "eval 'cp -r /U* /tmp/x'",
    "find . -exec cp -r /U* x \\;",
    "alias q='cp -r /U* x'",
    # `[` is literal, but sudo after it or in front of it is still sudo.
    "sudo [ -f x ]",
    "[ -f x ] && sudo ls",
    "[ -f x ] && $UNSET_PROG ls",
    "[ /Users/tester/Downloads ] && echo y",
    # The same word quoted and bare in ONE command: the bare one globs.
    "cat \"/Users/tester/D*\" /Users/tester/D*",
    "rg x \"/Users/tester/D*\" /Users/tester/D*",
    # A quoted pattern handed to a shell or eval, which globs it once it is a value there.
    "bash -c 'cat $0' \"/Users/tester/D*\"",
    "sh -c 'cat $1' x \"/Users/tester/D*\"",
    "bash -c 'cp -r $1 /tmp/x' _ '/Users/tester/D*'",
    "eval cat \"/Users/tester/D*\"",
    "eval 'cat' '/Users/tester/D*'",
    # An assignment value, a `for` list or a substitution, expanded unquoted later.
    "X=\"/Users/tester/D*\"; cat $X",
    "X='/Users/tester/D*' && cat $X",
    "for f in \"/Users/tester/D*\"; do cat $f; done",
    "cat $(echo \"/Users/tester/D*\")",
    "cat `echo '/Users/tester/D*'`",
    # xargs and parallel, into a shell or not.
    "echo \"/Users/tester/D*\" | xargs -I{} sh -c 'cat {}'",
    "printf '%s\\n' '/Users/tester/D*' | xargs sh -c 'cat $0'",
    "parallel cat ::: \"/Users/tester/D*\"",
    "xargs python3 x.py \"/Users/tester/D*\" < /dev/null",
    # Programs off the list, which may match the pattern against the disk themselves.
    "zip -r o.zip \"/Users/tester/D*\"",
    "tar -cf o.tar '/Users/tester/D*'",
    "cp '/Users/tester/D*' /tmp/x",
    "env rg \"/Users/tester/D*\" src",
    "timeout 5 python3 x.py '/Users/tester/D*'",
    # An interpreter's inline code, and a find operand that is a path, not a pattern.
    "python3 -c 'import glob,sys; print(glob.glob(sys.argv[1]))' \"/Users/tester/D*\"",
    "python3 -Bc 'import sys' '/Users/tester/D*'",
    "python3 -m glob '/Users/tester/D*'",
    "find . -newer '/Users/tester/D*'",
    # zsh glob substitution anywhere on the line turns the exemption off.
    "zsh -c 'X=\"/Users/tester/D*\"; cat ${~X}'",
    "X=\"/Users/tester/D*\"; cat $~X",
    "setopt GLOB_SUBST; rg \"/Users/tester/D*\" src",
    "setopt glob_subst; python3 x.py '/Users/tester/D*'",
    "emulate sh; rg '/Users/tester/D*' src",
    "python3 x.py '/Users/tester/D*'; echo $~Y",
    "python3 x.py '/Users/tester/D*'; echo ${~Y}",
    # A function or alias on the line can rename an allowed program.
    "rg() { cat $1; }; rg \"/Users/tester/D*\" src",
    "\"rg\"() { cat $1; }; rg \"/Users/tester/D*\" src",
    "function rg { cat $1; }; rg \"/Users/tester/D*\" src",
    "alias rg=cat; rg \"/Users/tester/D*\" src",
    # A `]` that closes a `[` glob can come from a substitution or a variable.
    "du -sh ~/[$(echo D])*",
    "cp -r ~/Down[$X /tmp/x",
    "cp -r ~/Down[`echo l]`oads /tmp/x",
    "cp -r /Users/tester/Down[ /tmp/x",
    # A python "script" that is stdin, a process substitution, or an interactive prompt.
    "python3 /dev/stdin '/U*' <<'EOF'\nimport glob,sys\nprint(glob.glob(sys.argv[1]))\nEOF",
    "python3 /dev/fd/0 '/U*' < x.py",
    "python3 <(echo 'import sys') '/U*'",
    "python3 -i x.py '/U*'",
    "python3 -Bi x.py '/U*'",
    "python3 - '/U*' < x.py",
    "python3 x.py '/U*' < y.py",
    "python3 x.py '/U*' <<< 'import sys'",
    "python3 x.py '/U*' <<'EOF'\nx\nEOF",
    "python3 $S '/U*'",
    "python3 x.sh '/U*'",
    "python3 -B '/U*'",
    # A program written as a path is some other file that shares the allowed name.
    "./rg '/Users/tester/D*' src",
    "/tmp/evil/rg '/Users/tester/D*' src",
    "~/bin/grep '/Users/tester/D*' f",
    "./python3 x.py '/Users/tester/D*'",
    "/tmp/evil/find . -name '/Users/tester/D*'",
    # A line that changes how a bare name resolves.
    "hash -p ./x rg; rg '/Users/tester/D*' src",
    "PATH=.:$PATH rg '/Users/tester/D*' src",
    "export PATH=.:$PATH; rg '/Users/tester/D*' src",
    "path=(. $path); rg '/Users/tester/D*' src",
    "source ./x.sh; rg '/Users/tester/D*' src",
    ". ./x.sh; rg '/Users/tester/D*' src",
    "true && . ./x.sh && rg '/Users/tester/D*' src",
    "enable -f x rg; rg '/Users/tester/D*' src",
    "command rg '/Users/tester/D*' src",
    "builtin command rg '/Users/tester/D*' src",
    "eval \"$Y\"; rg '/Users/tester/D*' src",
    "commands[rg]=/tmp/x; rg '/Users/tester/D*' src",
    "functions[rg]='cat $1'; rg '/Users/tester/D*' src",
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
                            ("loop", DENIED_LOOPS), ("pattern", DENIED_PATTERN_TEXT),
                            ("shape", DENIED_EXEMPTION_SHAPE), ("ruled", DENIED_RULED_SHAPE),
                            ("bracket", BRACKET_NOT_TEST), ("runs", DENIED_RUNS_PROGRAM)):
        for command in commands:
            got = decide(command)
            if got != "deny":
                failures.append(f"should DENY ({group}): {command!r} -> {got}")
    # The bracket rule itself, so a deny for another reason cannot stand in for it.
    sys.path.insert(0, str(HERE))
    import tcc_guard
    for command in BRACKET_NOT_TEST:
        if tcc_guard._bracket_is_test(command):
            failures.append(f"`[` should NOT be the test builtin: {command!r}")
    for command in ALLOWED + ALLOWED_PATTERN_TEXT:
        if re.search(r"(?:^|[;&|\s])\[\s", command) and not tcc_guard._bracket_is_test(command):
            failures.append(f"`[` should be the test builtin: {command!r}")
    for command in ALLOWED + ALLOWED_PATTERN_TEXT:
        got = decide(command)
        if got != "allow":
            failures.append(f"should ALLOW: {command!r} -> {got}")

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
             + len(DENIED_LOOPS) + len(ALLOWED) + len(ALLOWED_PATTERN_TEXT)
             + len(DENIED_PATTERN_TEXT) + len(DENIED_EXEMPTION_SHAPE) + len(DENIED_RULED_SHAPE)
             + len(BRACKET_NOT_TEST) * 2 + len(DENIED_RUNS_PROGRAM))
    print(f"tcc_guard: {total} cases, {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
