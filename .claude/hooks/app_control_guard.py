"""Deny an agent the app's "update now" socket and its token.

Hylla quits for an update when a program of the user's asks on `app-control.sock` with this
launch's token from `app-control.token` (`app/src-tauri/src/update_now.rs`). Any program the user
runs may ask, and the app names who asked; no agent route asks, so an update of the stable app is
the developer's to start. The data directory is any directory holding either
file.

WHAT IT REFUSES:

- any tool call naming either file, in any spelling a shell or a case-insensitive volume reads as
  one of them;
- any Read, Write, Edit, MultiEdit or NotebookEdit whose path, through `realpath`, is either file;
- any Grep or Glob whose root holds either file within two levels below it, or whose glob names
  them;
- any shell command with an argument that, after the shell's globbing, `~` and `$VAR` expansion
  and `realpath`, is either file, the data directory, or anything below it. Arguments include
  `cd`/`pushd` targets (a later relative path is judged from where the move lands), the value of a
  `NAME=value` word, a variable bound earlier in the same command when no glob is in the command,
  and the path part of `UNIX-CONNECT:<path>` or `--opt=<path>`. `~` and `$VAR` are expanded with
  the hook's own environment. So `cd <data> && cat *.token`, `D=<data>; cat $D/*`,
  `ditto <data> x` and `git -C <data> ...` are all refused;
- a searching command (`rg`, `grep`, `find`, `cp`, `tar`, ...) pointed at a directory holding
  either file within two levels below it.

WHAT IT LETS THROUGH:

- the audit file `app-control-audit.jsonl`: it is where every request is recorded.

A test app's data directory gets no exception: naming it, or anything in it, is refused like
the developer's own.

WHAT IT DOES NOT SEE. A CONVENIENCE, LIKE signal_guard.py, NOT A BOUNDARY:

- a name or path built at run time from pieces no tool call shows (`$(printf ...)`, a variable
  set by an earlier call or by a script, a path read from a file);
- a program that opens the socket or walks the directory itself (a script, `python3 -c` with a
  computed path);
- a variable bound in the same command to a directory ABOVE the data directory, used in a command
  that also holds a glob: `P=<parent>; cat $P/data/*.token`, `"${P}"` alike, and
  `P=<parent>; cd "$P/data" && cat *.token` (the shared resolver substitutes nothing when the
  command holds a glob, and the binding alone names no data directory);
- `~` after the same command rebinds `HOME`: `HOME=<parent>; cat ~/data/*.token` (`~` is
  expanded with the hook's own `HOME`);
- a search deeper than two levels below the directory it is given;
- a `cd` inside `( ... )`, which it treats as lasting past the `)`, and `cd -`, `CDPATH`,
  `popd`, which it does not follow;
- a Read or file-tool call on another file inside the data directory, which only the shell rule
  refuses.

The boundary is the app's own record of every request, with the asker's pid and program, in
`app-control-audit.jsonl`.

THE LAUNCH RULES. For Bash it also runs the rules of launch_guard.py, and their refusal is the
whole reason given: the settings' Bash chain does not name that file. They are imported on the
Bash path only, so a fault in them never reaches the file tools this guard also judges, and that
fault gets a reason of its own. For a subagent's call (a helper's, one that carries `agent_id`) the
launch rules also refuse a plain git write (`launch_guard.helper_git_refusal`).
"""

import glob
import json
import os
import re
import sys

from shell_words import _segment_tokens, bound_expansion, split_segments

# The two files, in any spelling a shell or a case-insensitive volume reads as one of them, and
# any glob that could reach them: `app-control` then a dot or a glob character. The audit file's
# `app-control-audit` and the bare word `app-control` match neither.
NAMED = re.compile(r"app-control[.*?\[]")
# What a shell drops from a word before it opens a file: quotes and escapes.
DROPPED = re.compile(r"[\"'\\]")
# The two files' real names, compared lowercased: the volume may ignore case.
SECRETS = frozenset({"app-control.sock", "app-control.token"})
AUDIT = "app-control-audit.jsonl"
# The commands that move the shell, so a later relative path is judged from where it lands.
MOVERS = frozenset({"cd", "pushd"})
GLOB_CHARS = re.compile(r"[*?\[]")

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
    # The shell passes a glob on as written only when it matches nothing; past the cap, what was
    # not read is judged by the pattern itself.
    if not found or len(found) >= GLOB_CAP:
        found.append(path)
    return [os.path.realpath(p) for p in found]


def is_secret(path: str) -> bool:
    return os.path.basename(path).lower() in SECRETS


def in_data_dir(path: str) -> bool:
    """Whether `path` is a data directory, one holding either file, or anything below one. The
    audit file is not: it is where every request is recorded, so it stays readable."""
    if os.path.basename(path).lower() == AUDIT:
        return False
    here = path
    while True:
        if os.path.isdir(here) and any(os.path.exists(os.path.join(here, n)) for n in SECRETS):
            return True
        parent = os.path.dirname(here)
        if parent == here:
            return False
        here = parent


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


def reaches(word: str, cwd: str, searching: bool, shell: bool = False) -> bool:
    """Whether `word` reaches either file: by name, by real path, or, for a command that reads a
    whole directory, by holding one. A shell word also reaches them by naming the data directory
    or anything below it."""
    if names_it(word):
        return True
    # `UNIX-CONNECT:<path>`, `--file=<path>`, `D=<path>`: the path part is opened too.
    parts = {word, *re.split(r"[:=]", word)}
    for part in filter(None, parts):
        for path in resolve(part, cwd):
            if is_secret(path) or (searching and holds_secret(path)):
                return True
            if shell and in_data_dir(path):
                return True
    return False


def offending_segment(segment: str, cwd: str) -> tuple[bool, str]:
    """Whether `segment` reaches either file, and where the shell stands after it."""
    tokens = _segment_tokens(segment)
    if not tokens:
        # Not tokenizable: judged by name alone.
        return names_it(segment), cwd
    words = [t.lstrip("(") for t in tokens if not re.match(r"^\(?\w+=", t)]
    words = [w for w in words if w]
    program = os.path.basename(words[0]) if words else ""
    searching = program in SEARCHERS
    if names_it(segment) or any(reaches(t, cwd, searching, shell=True) for t in tokens):
        return True, cwd
    if program in MOVERS:
        target = next((w for w in words[1:] if not w.startswith("-")), "~")
        landed = resolve(target, cwd)
        if landed and os.path.isdir(landed[0]):
            cwd = landed[0]
    return False, cwd


def offending_command(command: str, cwd: str) -> bool:
    for text in filter(None, (command, bound_expansion(command))):
        # A move is carried to every later segment, even past the `)` that undoes it: the
        # docstring lists that as a spelling not judged truly.
        here = cwd
        for segment in split_segments(text):
            refused, here = offending_segment(segment, here)
            if refused:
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


def update_reason(why: str) -> str:
    return (
        f"Refused: {why}. Asking Hylla to update now quits it, so no agent "
        "asks; updating the stable app is the developer's to start. Who "
        "asked, and what came of it, is in app-control-audit.jsonl. "
        "To search the source for these names, search for `SOCKET_FILE` or "
        "`TOKEN_FILE` in update_now.rs instead."
    )


def launch_refusal(event: dict) -> str | None:
    """The launch rules' whole deny reason for a Bash call, or None."""
    args = event.get("tool_input")
    command = args.get("command") if isinstance(args, dict) else None
    if event.get("tool_name") != "Bash" or not isinstance(command, str):
        return None
    try:
        from launch_guard import helper_git_refusal, refusal
        why = refusal(command, event.get("cwd") or os.getcwd(), helper="agent_id" in event)
        # Every subagent's call (a helper's) carries `agent_id`: an Agent-tool subagent, a
        # workflow helper, a forked skill. The main session's never does.
        if why is None and event.get("agent_id"):
            why = helper_git_refusal(command)
        return why
    except Exception as e:  # noqa: BLE001 - a call the launch rules cannot judge is refused
        return (f"Refused: the launch rules in launch_guard.py could not judge this command "
                f"({type(e).__name__}: {e}). Write the command plainly, or report the fault "
                "on your card.")


def deny_reason(event: dict) -> str | None:
    """The whole reason this tool call is refused, or None."""
    launch = launch_refusal(event)
    if launch is not None:
        return launch
    why = offending(event)
    return None if why is None else update_reason(why)


def main() -> int:
    try:
        event = json.load(sys.stdin)
        if not isinstance(event, dict):
            raise ValueError("the hook input is not an object")
        reason = deny_reason(event)
    except Exception as e:  # noqa: BLE001 - a call this guard cannot judge is refused
        reason = update_reason(f"the call could not be judged ({type(e).__name__}: {e})")
    if reason is None:
        return 0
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
    return 0


if __name__ == "__main__":
    sys.exit(main())
