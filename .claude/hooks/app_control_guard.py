"""Deny an agent the app's "update now" socket and its token, except through the install tool.

Hylla quits for an update when a program of the user's asks on `app-control.sock` with this
launch's token from `app-control.token` (`app/src-tauri/src/update_now.rs`). Any program the user
runs may ask, and the app names who asked; agents may ask only through
`.claude/tools/stable_install.py`, which checks every terminal survives the update (DL-645 item
2). The data directory is any directory holding either file.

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

- the install tool, only when the script run is, by `realpath`, THIS repository's
  `.claude/tools/stable_install.py`: a file of the same name elsewhere is anyone's code;
- the audit file `app-control-audit.jsonl`: it is where every request is recorded;
- a shell argument naming a lane's own test dir, or anything in it but the two files: a
  `hylla-lanetest-<job>` dir directly under the declared scratch root, with the marker
  `lanetest.py` mints it with. Its app is a lane's test app, never the developer's, and a lane
  hands that app its data dir. Naming either file, a glob or link reaching one, and a searching
  command on the dir stay refused there too.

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
AUDIT = "app-control-audit.jsonl"
# The commands that move the shell, so a later relative path is judged from where it lands.
MOVERS = frozenset({"cd", "pushd"})
GLOB_CHARS = re.compile(r"[*?\[]")

TOOLS = Path(__file__).resolve().parent.parent / "tools"
TOOL = TOOLS / "stable_install.py"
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


def in_lane_test_dir(path: str) -> bool:
    """Whether `path` lies in a lane's own test dir: `hylla-lanetest-<job>`, a direct child of the
    declared scratch root, carrying the marker naming its job that `lanetest.py` mints it with. Its
    app is a lane's test app, never the developer's, so handing that app its own data dir is not a
    reach for his update socket. The two files themselves stay refused by name and by real path.
    The scratch root and the minting rule are the tooling's own, read through it."""
    try:
        if str(TOOLS) not in sys.path:
            sys.path.insert(0, str(TOOLS))
        import lanetest  # noqa: PLC0415 - only a data-dir argument needs it
        import reap  # noqa: PLC0415

        root = os.path.realpath(reap._root(None))
    except Exception:  # noqa: BLE001 - no declared root, or no tooling: nothing is a lane's
        return False
    if os.path.commonpath([path, root]) != root or path == root:
        return False
    test = os.path.relpath(path, root).split(os.sep)[0]
    if not test.startswith(lanetest.TESTDIR_PREFIX):
        return False
    job = test[len(lanetest.TESTDIR_PREFIX):]
    return lanetest.refusal(os.path.join(root, test), job, root) is None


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
            if shell and in_data_dir(path) and not in_lane_test_dir(path):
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


def offending_segment(segment: str, cwd: str) -> tuple[bool, str]:
    """Whether `segment` reaches either file, and where the shell stands after it."""
    tokens = _segment_tokens(segment)
    if not tokens:
        # Not tokenizable: judged by name alone.
        return names_it(segment), cwd
    runs_inside = any(opener in segment for opener in ("$(", "`", "<(", ">("))
    if not runs_inside and runs_the_install_tool(tokens, cwd):
        return False, cwd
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
