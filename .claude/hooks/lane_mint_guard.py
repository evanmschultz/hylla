"""Lanes are minted by lanes.py, never by a bare `git worktree add`.

A bare worktree gets no warm build dir, so its first cargo build compiles every
dependency from scratch. Six such lanes at once drove this 12-core host to a
load of 72 and timed out the developer's phone. `lanes.py new <job>` clones a
prebuilt seed instead, so a lane compiles only our own crates.

Any command whose git invocation reaches `worktree add` is refused, however it
is spelled; lanes.py runs git itself, as a subprocess this hook never sees.

The rule is about THIS repository, the one lanes.py seeds. Another repository
(bage, which has no lanes.py) mints its worktrees with git, so a `worktree add`
is let through only when every one on the line provably targets a repository
that is not Hylla: a plain `cd <path> && ... git [-C <path>] [--git-dir <path>]`
chain of literal paths, resolved by git itself. Redirections and a pipe into a
reader (`2>&1 | tail -1`) may ride along: they move no directory and run nothing.
A target the guard cannot name (a variable, a `~`, a subshell, an env override, a
missing path) stays refused.

`--allow-stale-seed` is refused too. A stale seed shares nothing with the lane
for every dependency that moved since it was built, so each lane compiles those
privately; ten such lanes filled the 140 GiB build volume twice in one night.
The fix is `lanes.py seed refresh`, which is safe while lanes run.
"""

import json
import os
import re
import shlex
import subprocess
import sys

# git options that take a separate value, so the value is not read as the subcommand.
VALUED = {"-C", "-c", "--git-dir", "--work-tree", "--namespace", "--exec-path"}
# A newline ends a command just as `;` does, so it is an operator here, not whitespace.
OPERATOR = re.compile(r"^[;&|()<>\n]+$")
SHELLS = {"sh", "bash", "zsh", "dash", "ksh", "fish", "csh", "tcsh", "mksh", "yash"}
# Programs that run text they are handed as commands: a shell reading its input, or a
# program that turns its input or arguments into a command line.
EXECUTORS = SHELLS | {"xargs", "eval", "source", ".", "parallel"}
# git accepts any unambiguous shortening of a long option, so `--open` is this one.
GIT_PAGER_OPTION = "--open-files-in-pager"
# An option cluster that carries `c` (`-c`, `-lc`, `-ec`): the next word is a command line.
SHELL_C = re.compile(r"^-[a-zA-Z]*c[a-zA-Z]*$")
# An option word with a command line attached: `--name=text` or `-Xtext`, the text holding a space.
ATTACHED = re.compile(r"^(?:(--[\w-]+=)|-[A-Za-z])\S*\s", re.S)
FLAG = "--allow-stale-seed"
ASSIGNMENT = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")
# Programs that only read and print. Their arguments are patterns and paths, so a guarded
# word among them names the word and runs nothing.
READERS = {"rg", "grep", "egrep", "fgrep", "head", "tail", "wc", "cd"}
GIT_READERS = {"grep", "log", "show"}


def lex(command: str) -> list[str] | None:
    lexer = shlex.shlex(command, posix=True, punctuation_chars="();<>|&\n")
    lexer.whitespace_split = True
    lexer.whitespace = " \t\r"
    # shlex drops everything after any `#`, but the shell starts a comment only at a word's
    # start; `rg x#y; cmd` runs cmd. Reading a real comment as commands only refuses more.
    lexer.commenters = ""
    try:
        return list(lexer)
    except ValueError:
        return None


def is_redirect(token: str) -> bool:
    return OPERATOR.match(token) is not None and not set(token) - set("<>&") and (
        "<" in token or ">" in token
    )


def simple_commands(tokens: list[str]) -> list[list[str]]:
    """The words of each simple command. A redirection's target stays with its command, so
    `rg x > out` is one reader and not a reader plus a program named `out`; it stays among
    the words because the shell expands it, and a substitution there runs."""
    groups: list[list[str]] = [[]]
    for token in tokens:
        if is_redirect(token):
            continue
        if OPERATOR.match(token):
            groups.append([])
            continue
        groups[-1].append(token)
    return [g for g in groups if g]


def substitutions(word: str) -> list[str]:
    """The command lines inside a word's `$(...)` and backtick pairs. The shell runs them even
    inside double quotes. Quote removal has already happened, so a single-quoted `$(` reads as
    one too; judging literal text as a command only refuses more. An unclosed one runs to the
    end of the word."""
    out = []
    i = 0
    while i < len(word):
        if word.startswith("$(", i):
            depth, j = 1, i + 2
            while j < len(word) and depth:
                depth += {"(": 1, ")": -1}.get(word[j], 0)
                j += 1
            out.append(word[i + 2 : j - 1 if depth == 0 else j])
            i = j
        elif word[i] == "`":
            end = word.find("`", i + 1)
            end = len(word) if end < 0 else end
            out.append(word[i + 1 : end])
            i = end + 1
        else:
            i += 1
    return out


def git_subcommand(words: list[str]) -> tuple[str | None, list[str]]:
    """git's subcommand and the global options before it."""
    j = 1
    while j < len(words) and words[j].startswith("-"):
        j += 2 if words[j] in VALUED else 1
    return (words[j] if j < len(words) else None), words[1:j]


def is_reader(words: list[str]) -> bool:
    """True only when the command word is spelled literally as a known reader and no option
    can make it run a program. A command word that is an expansion, a glob or an assignment
    could be anything, so it is not a reader. Nor is a path: only a bare name is found through
    PATH, and a path runs whatever file sits there, whatever its basename says."""
    if any(substitutions(w) for w in words):
        return False
    name = words[0]
    if "/" in name:
        return False
    if name in READERS:
        # `--pre` and `--hostname-bin` each name a program rg runs.
        return not (
            name == "rg" and any(w.startswith(("--pre", "--hostname-bin")) for w in words)
        )
    if name == "git":
        sub, options = git_subcommand(words)
        # `-c` and `--exec-path` can name a pager or helper that git runs.
        if sub not in GIT_READERS or any(
            o.startswith("-") and o not in {"-C", "--no-pager"} for o in options
        ):
            return False
        return not any(w.startswith("-O") or is_git_pager_option(w) for w in words)
    return False


def is_git_pager_option(word: str) -> bool:
    name = word.split("=", 1)[0]
    return len(name) > 2 and GIT_PAGER_OPTION.startswith(name)


def nested_commands(tokens: list[str]) -> list[str]:
    """Command lines handed on to be run as commands of their own. In a program that is not a
    reader, any `-c` cluster hands one on, whatever the program is called. In a reader, `-c` is
    a count and its pattern is text, so only a shell word before it counts."""
    out = []
    for words in simple_commands(tokens):
        reader = is_reader(words)
        if words[0].rsplit("/", 1)[-1] == "eval":
            out.append(" ".join(words[1:]))
        shell_seen = False
        for i, word in enumerate(words):
            out.extend(substitutions(word))
            if not reader and is_git_pager_option(word) and "=" not in word:
                out.extend(words[i + 1 : i + 2])
            if word.rsplit("/", 1)[-1] in SHELLS:
                shell_seen = True
                continue
            if reader and not shell_seen:
                continue
            if word.startswith("--command="):
                out.append(word.split("=", 1)[1])
            elif word == "--command" or SHELL_C.match(word):
                rest = words[i + 1 :]
                if rest[:1] == ["--"]:
                    rest = rest[1:]
                if rest:
                    out.append(rest[0])
            elif not reader and (m := ATTACHED.match(word)):
                # An option can carry a command line in its own word (`-O'cmd'`,
                # `--open-files-in-pager=cmd`, fish's `-c'cmd'`). Where the option name ends
                # cannot be read from the text, so every split is judged.
                if m.group(1):
                    out.append(word.split("=", 1)[1])
                else:
                    letters = re.match(r"^-([A-Za-z]+)", word).group(1)
                    out.extend(word[1 + k :] for k in range(1, len(letters) + 1))
    return out


def feeds_executor(tokens: list[str]) -> bool:
    """True when a command on the line runs text it is handed (`| sh`, `| xargs git`). What
    that text says cannot be read here, so a line naming `worktree` beside one is refused."""
    return any(words[0].rsplit("/", 1)[-1] in EXECUTORS for words in simple_commands(tokens))


def adds_worktree(command: str) -> bool:
    # Quoted text stays one token, so a message that merely names the command passes;
    # every bare `git` token is checked wherever it sits, so a newline or operator
    # cannot hide one.
    tokens = lex(command)
    if tokens is None:
        return "worktree" in command and "add" in command
    if any(adds_worktree(nested) for nested in nested_commands(tokens)):
        return True
    if feeds_executor(tokens) and any("worktree" in token for token in tokens):
        return True
    for i, token in enumerate(tokens):
        # `x=\`git ...\`` lexes the substitution's first word as `x=\`git`.
        token = ASSIGNMENT.sub("", token, count=1).lstrip("`")
        if token != "git" and not token.endswith("/git"):
            continue
        rest = []
        for t in tokens[i + 1 :]:
            if OPERATOR.match(t):
                break
            rest.append(t)
        j = 0
        while j < len(rest) and rest[j].startswith("-"):
            j += 2 if rest[j] in VALUED else 1
        if rest[j : j + 2] == ["worktree", "add"]:
            return True
    return False


# A path word the shell would pass through unchanged: no expansion, glob, tilde or brace.
LITERAL_PATH = re.compile(r"^[A-Za-z0-9_./@+:,=-]+$")
# Environment that points git at a repository other than the one a path names.
GIT_ENV = ("GIT_DIR", "GIT_COMMON_DIR", "GIT_WORK_TREE")
GIT_TIMEOUT_S = 3


def git_out(args: list[str]) -> str | None:
    try:
        done = subprocess.run(
            ["git", *args], capture_output=True, text=True, timeout=GIT_TIMEOUT_S
        )
    except (OSError, subprocess.SubprocessError):
        return None
    return done.stdout.strip() if done.returncode == 0 else None


def common_dir(where: list[str]) -> str | None:
    """The absolute common git dir of the repository `git <where>` reaches, or None."""
    out = git_out([*where, "rev-parse", "--path-format=absolute", "--git-common-dir"])
    return os.path.realpath(out) if out else None


def is_hylla(where: list[str]) -> bool:
    """True unless the repository is shown to be another one: same common git dir as the
    repository this guard lives in, or a tree carrying lanes.py, is Hylla; so is a failure."""
    target = common_dir(where)
    home = common_dir(["-C", os.path.dirname(os.path.abspath(__file__))])
    if target is None or home is None or target == home:
        return True
    # A separate clone of Hylla has its own git dir but still mints through lanes.py.
    return git_out([*where, "cat-file", "-e", "HEAD:.claude/tools/lanes.py"]) is not None


def join(base: str | None, word: str) -> str | None:
    if not LITERAL_PATH.match(word):
        return None
    if os.path.isabs(word):
        return os.path.normpath(word)
    return os.path.normpath(os.path.join(base, word)) if base else None


def chain_stages(tokens: list[str]) -> list[tuple[str | None, list[str]]] | None:
    """Each simple command with the operator before it (None for the first), or None when the
    line uses an operator other than `&&`, `|` and a redirection."""
    stages: list[tuple[str | None, list[str]]] = []
    joined_by: str | None = None
    words: list[str] = []
    for token in tokens:
        if is_redirect(token):
            continue
        if OPERATOR.match(token):
            if token not in ("&&", "|") or not words:
                return None
            stages.append((joined_by, words))
            joined_by, words = token, []
            continue
        words.append(token)
    if not words:
        return None
    stages.append((joined_by, words))
    return stages


def targets_other_repo(command: str, cwd: str | None) -> bool:
    """True only when every `worktree add` on the line provably targets a repository that is
    not Hylla. Only a chain of `cd <literal>` and `git` commands joined by `&&` is read, with
    redirections and a pipe into a reader (`2>&1 | tail -1`), which print and decide nothing;
    any other shape, operator or spelling cannot be followed here and returns False."""
    if any(os.environ.get(name) for name in GIT_ENV):
        return False
    tokens = lex(command)
    if tokens is None or nested_commands(tokens):
        return False
    stages = chain_stages(tokens)
    if stages is None:
        return False
    shell_dir = cwd if isinstance(cwd, str) and os.path.isabs(cwd) else None
    judged = False
    for i, (joined_by, words) in enumerate(stages):
        piped = joined_by == "|" or (i + 1 < len(stages) and stages[i + 1][0] == "|")
        if joined_by == "|":
            # Only a reader takes the output: it prints it and runs nothing it is handed.
            if not is_reader(words) or words[0] == "cd":
                return False
            continue
        if words[0] == "cd":
            # A `cd` in a pipeline runs in a subshell and moves nothing after it.
            if piped:
                return False
            if len(words) != 2:
                return False
            shell_dir = join(shell_dir, words[1])
            if shell_dir is None or not os.path.isdir(shell_dir):
                return False
            continue
        if words[0] != "git":
            return False
        # `-C` moves only this git process, never the shell.
        here, git_dir, j = shell_dir, None, 1
        while j < len(words) and words[j].startswith("-"):
            opt, eq, attached = words[j].partition("=")
            if opt == "--git-dir" or (opt == "-C" and not eq):
                value = attached if eq else (words[j + 1] if j + 1 < len(words) else "")
                j += 1 if eq else 2
                path = join(here, value)
                if path is None:
                    return False
                if opt == "-C":
                    # Which directory a relative --git-dir resolves against depends on order.
                    if git_dir is not None:
                        return False
                    here = path
                else:
                    git_dir = path
            elif words[j] == "--no-pager":
                j += 1
            else:
                return False
        if words[j : j + 2] != ["worktree", "add"]:
            continue
        if git_dir is not None:
            where = ["--git-dir", git_dir]
        elif here is not None:
            where = ["-C", here]
        else:
            return False
        if not os.path.isdir(where[1]) or is_hylla(where):
            return False
        judged = True
    return judged


def is_flag_word(word: str) -> bool:
    """A word the shell could hand to lanes.py as the flag: the flag itself, the flag with a
    value, the value of an assignment a later `$NAME` expands, or a substitution inside a
    word that prints it. A sentence that merely mentions the flag is none of these."""
    bare = ASSIGNMENT.sub("", word, count=1)
    if bare == FLAG or bare.startswith(FLAG + "="):
        return True
    return FLAG in word and ("`" in word or "$(" in word)


def allows_stale_seed(command: str) -> bool:
    """Which script a program runs cannot be read from the text: a glob, `python3 -m lanes`
    or a variable can each name lanes.py. So the flag is refused in any program's arguments,
    and only a line made wholly of readers may carry it, because a reader prints and runs
    nothing. One non-reader anywhere on the line withdraws that, since a pipe or a
    substitution can carry a reader's output into it."""
    tokens = lex(command)
    if tokens is None:
        return FLAG in command
    if any(allows_stale_seed(nested) for nested in nested_commands(tokens)):
        return True
    commands = simple_commands(tokens)
    if commands and all(is_reader(words) for words in commands):
        return False
    return any(is_flag_word(word) for words in commands for word in words)


def deny(reason: str) -> None:
    print(
        json.dumps(
            {
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": reason,
                }
            }
        )
    )


def main() -> int:
    try:
        event = json.load(sys.stdin)
    except Exception:
        return 0
    if event.get("tool_name") != "Bash":
        return 0
    command = (event.get("tool_input") or {}).get("command", "")
    if adds_worktree(command) and not targets_other_repo(command, event.get("cwd")):
        deny(
            "Mint lanes with `python3 -B .claude/tools/lanes.py new <job>`: it clones "
            "prebuilt seeds so the lane compiles only our crates. A bare worktree "
            "builds every dependency cold and overloads the machine. If a seed is "
            "missing, run `lanes.py seed refresh --set <set>` first. Another "
            "repository's `worktree add` passes when written as `cd <literal path> && "
            "git worktree add ...` (or `git -C <literal path>`), so its target can be read: "
            "commands joined only by `&&`, with redirections and at most a pipe into a "
            "reader such as `| tail -1`; no variable, `~`, `;`, `||` or subshell."
        )
    elif allows_stale_seed(command):
        deny(
            "`--allow-stale-seed` is refused: a stale seed shares nothing for the "
            "dependencies that moved, so every lane compiles them privately and the "
            "build volume fills. Run `python3 -B .claude/tools/lanes.py seed refresh` "
            "(safe while lanes run), then mint the lane."
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
