"""Lanes are minted by lanes.py, never by a bare `git worktree add`.

A bare worktree gets no warm build dir, so its first cargo build compiles every
dependency from scratch. Six such lanes at once drove this 12-core host to a
load of 72 and timed out the developer's phone. `lanes.py new <job>` clones a
prebuilt seed instead, so a lane compiles only our own crates.

Any command whose git invocation reaches `worktree add` is refused, however it
is spelled; lanes.py runs git itself, as a subprocess this hook never sees.

`--allow-stale-seed` is refused too. A stale seed shares nothing with the lane
for every dependency that moved since it was built, so each lane compiles those
privately; ten such lanes filled the 140 GiB build volume twice in one night.
The fix is `lanes.py seed refresh`, which is safe while lanes run.
"""

import json
import re
import shlex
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
    if adds_worktree(command):
        deny(
            "Mint lanes with `python3 -B .claude/tools/lanes.py new <job>`: it clones "
            "prebuilt seeds so the lane compiles only our crates. A bare worktree "
            "builds every dependency cold and overloads the machine. If a seed is "
            "missing, run `lanes.py seed refresh --set <set>` first."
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
