"""Deny an agent the app's "update now" socket and its token, except through the install tool.

Hylla quits for an update when a program of the user's asks on `app-control.sock` with this
launch's token from `app-control.token` (`app/src-tauri/src/update_now.rs`). Any program the user
runs may ask, and the app names who asked; agents may ask only through
`.claude/tools/stable_install.py`, which checks every terminal survives the update (DL-645 item
2). So a tool call is refused when it reaches either file:

- by name, in any spelling a shell or a case-insensitive volume reads as one of them;
- by path: every argument, after the shell's globbing, `~` and `$VAR` expansion and `realpath`
  (so through a symlink too), is checked against the two names;
- by searching a data directory: Grep, Glob, and a searching command (`rg`, `grep`, `find`, ...)
  pointed at a directory that holds either file within two levels below it.

The install tool is let through only when the script run is, by `realpath`, THIS repository's
`.claude/tools/stable_install.py`: a file of the same name elsewhere is anyone's code.

The audit file `app-control-audit.jsonl` stays readable: it is where every request is recorded.

A CONVENIENCE, NOT A BOUNDARY. A name spelled out at run time from pieces no tool call shows, a
program that opens the socket itself, or a search deeper than two levels is not seen. The boundary
is the app's own record of every request, with the asker's pid and program, in
`app-control-audit.jsonl`.
"""

import glob
import json
import os
import re
import sys
from pathlib import Path

from shell_words import _segment_tokens, bound_expansion, split_segments

# The two files, in any spelling a shell or a case-insensitive volume reads as one of them, and
# any glob that could reach them: `app-control` then a dot or a glob character. The audit file's
# `app-control-audit` and the bare word `app-control` match neither.
NAMED = re.compile(r"app-control[.*?\[]")
# What a shell drops from a word before it opens a file: quotes and escapes.
DROPPED = re.compile(r"[\"'\\]")
# The two files' real names, compared lowercased: the volume may ignore case.
SECRETS = frozenset({"app-control.sock", "app-control.token"})
GLOB_CHARS = re.compile(r"[*?\[]")

TOOL = Path(__file__).resolve().parent.parent / "tools" / "stable_install.py"
PYTHONS = re.compile(r"^python3?(\.\d+)?$")
# Commands that read every file under a directory they are given.
SEARCHERS = frozenset({
    "rg", "grep", "egrep", "fgrep", "ag", "ack", "find", "fd", "tar", "zip", "rsync", "cp", "scp",
})
# How far below a searched directory a data directory is looked for, and how many entries are
# read at most: the hook runs on every call, so the look stays cheap.
LEVELS = 2
BUDGET = 5000
GLOB_CAP = 500
# The keys of each tool's input that name a file. Grep's and Glob's search roots are judged as
# directories below; Grep's `pattern` is a search of file contents, so it is not a path.
FILE_KEYS = {
    "Read": ("file_path",),
    "Write": ("file_path",),
    "Edit": ("file_path",),
    "MultiEdit": ("file_path",),
    "NotebookEdit": ("notebook_path",),
}


def names_it(text: str) -> bool:
    return bool(NAMED.search(DROPPED.sub("", text).lower()))


def resolve(word: str, cwd: str) -> list[str]:
    """Every real path `word` reaches as a shell would open it: expanded, globbed, made absolute
    against `cwd`, and resolved through symlinks."""
    word = os.path.expanduser(os.path.expandvars(DROPPED.sub("", word)))
    if not word:
        return []
    path = word if os.path.isabs(word) else os.path.join(cwd, word)
    found = []
    if GLOB_CHARS.search(path):
        for match in glob.iglob(path):
            found.append(match)
            if len(found) >= GLOB_CAP:
                break
    found.append(path)
    return [os.path.realpath(p) for p in found]


def is_secret(path: str) -> bool:
    return os.path.basename(path).lower() in SECRETS


def holds_secret(directory: str) -> bool:
    """Whether `directory` holds either file, itself or up to LEVELS below it."""
    budget = [BUDGET]

    def look(d: str, levels: int) -> bool:
        try:
            entries = list(os.scandir(d))
        except OSError:
            return False
        subdirs = []
        for entry in entries:
            budget[0] -= 1
            if entry.name.lower() in SECRETS:
                return True
            if levels > 1 and entry.is_dir(follow_symlinks=False):
                subdirs.append(entry.path)
        return any(budget[0] > 0 and look(s, levels - 1) for s in subdirs)

    return os.path.isdir(directory) and look(directory, LEVELS)


def reaches(word: str, cwd: str, searching: bool) -> bool:
    """Whether `word` reaches either file: by name, by real path, or, for a command that reads a
    whole directory, by holding one."""
    if names_it(word):
        return True
    # `UNIX-CONNECT:<path>`, `--file=<path>`: the path part is opened too.
    parts = {word, *re.split(r"[:=]", word)}
    for part in filter(None, parts):
        for path in resolve(part, cwd):
            if is_secret(path) or (searching and holds_secret(path)):
                return True
    return False


def runs_the_install_tool(tokens: list[str], cwd: str) -> bool:
    """`python3 [-B] <this repo's .claude/tools/stable_install.py> ...`, by real path."""
    words = [t for t in tokens if not re.match(r"^\w+=", t)]
    if len(words) < 2 or not PYTHONS.match(os.path.basename(words[0])):
        return False
    script = next((w for w in words[1:] if not w.startswith("-")), "")
    if not script:
        return False
    path = script if os.path.isabs(script) else os.path.join(cwd, script)
    return os.path.realpath(path) == str(TOOL)


def offending_segment(segment: str, cwd: str) -> bool:
    tokens = _segment_tokens(segment)
    if not tokens:
        # Not tokenizable: judged by name alone.
        return names_it(segment)
    runs_inside = any(opener in segment for opener in ("$(", "`", "<(", ">("))
    if not runs_inside and runs_the_install_tool(tokens, cwd):
        return False
    words = [t for t in tokens if not re.match(r"^\w+=", t)]
    program = os.path.basename(words[0]) if words else ""
    searching = program in SEARCHERS
    return names_it(segment) or any(reaches(t, cwd, searching) for t in tokens)


def offending_command(command: str, cwd: str) -> bool:
    for text in filter(None, (command, bound_expansion(command))):
        for segment in split_segments(text):
            if offending_segment(segment, cwd):
                return True
    return False


def static_prefix(pattern: str) -> str:
    """The part of a glob pattern before its first glob character, cut back to a directory."""
    head = GLOB_CHARS.split(pattern, 1)[0]
    return head if head.endswith("/") or not GLOB_CHARS.search(pattern) else os.path.dirname(head)


def offending(event: dict) -> str | None:
    """Why this tool call is refused, or None."""
    tool = event.get("tool_name")
    args = event.get("tool_input") or {}
    cwd = event.get("cwd") or os.getcwd()
    if tool == "Bash":
        command = args.get("command", "")
        if not isinstance(command, str):
            return "the shell command is not text"
        if offending_command(command, cwd):
            return "the shell command reaches the app's update socket or its token"
        return None
    for key in FILE_KEYS.get(tool, ()):
        value = args.get(key)
        if isinstance(value, str) and reaches(value, cwd, searching=False):
            return f"`{key}` reaches the app's update socket or its token"
    if tool in ("Grep", "Glob"):
        root = args.get("path")
        root = root if isinstance(root, str) and root else cwd
        pattern = args.get("glob" if tool == "Grep" else "pattern")
        if isinstance(pattern, str) and names_it(pattern):
            return f"`{tool}` names the app's update socket or its token"
        if reaches(root, cwd, searching=True):
            return f"`{tool}` searches the app's data directory, which holds its update token"
        if tool == "Glob" and isinstance(pattern, str):
            base = os.path.join(root if os.path.isabs(root) else os.path.join(cwd, root),
                                static_prefix(pattern))
            if reaches(base, cwd, searching=True):
                return "`Glob` searches the app's data directory, which holds its update token"
    return None


def main() -> int:
    try:
        event = json.load(sys.stdin)
        if not isinstance(event, dict):
            raise ValueError("the hook input is not an object")
        why = offending(event)
    except Exception as e:  # noqa: BLE001 - a call this guard cannot judge is refused
        why = f"the call could not be judged ({type(e).__name__}: {e})"
    if why is None:
        return 0
    print(
        json.dumps(
            {
                "hookSpecificOutput": {
                    "hookEventName": "PreToolUse",
                    "permissionDecision": "deny",
                    "permissionDecisionReason": (
                        f"Refused: {why}. Asking Hylla to update now quits it, so an agent asks "
                        "only through the install tool, which keeps every terminal and waits "
                        "for unsaved files: `python3 -B .claude/tools/stable_install.py --app "
                        "<installed .app> --new <built .app> --data-dir <its data dir>`. Who "
                        "asked, and what came of it, is in app-control-audit.jsonl (DL-645). "
                        "To search the source for these names, search for `SOCKET_FILE` or "
                        "`TOKEN_FILE` in update_now.rs instead."
                    ),
                }
            }
        )
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
