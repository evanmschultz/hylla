"""Deny an agent the app's "update now" socket and its token, except through the install tool.

Hylla quits for an update when a program of the user's asks on `app-control.sock` with this
launch's token from `app-control.token` (`app/src-tauri/src/update_now.rs`). Any program the user
runs may ask, and the app names who asked; agents may ask only through
`.claude/tools/stable_install.py`, which checks every terminal survives the update (DL-645 item
2). So an agent's tool call that names either file, in a shell command or as a path, is refused,
unless the shell command runs the install tool itself.

The audit file `app-control-audit.jsonl` stays readable: it is where every request is recorded.

A convenience, not a boundary: a name spelled out at run time from pieces no tool call shows is
not seen. The boundary is the app's own record of every request, with the asker's pid and
program.
"""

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

TOOL = ".claude/tools/stable_install.py"
PYTHONS = re.compile(r"^python3?(\.\d+)?$")
# The keys of each tool's input that name a file or a path glob. Grep's `pattern` is a search
# of file contents, so it is not one.
PATH_KEYS = {
    "Read": ("file_path",),
    "Write": ("file_path",),
    "Edit": ("file_path",),
    "MultiEdit": ("file_path",),
    "NotebookEdit": ("notebook_path",),
    "Glob": ("pattern", "path"),
    "Grep": ("path", "glob"),
}


def names_it(text: str) -> bool:
    return bool(NAMED.search(DROPPED.sub("", text).lower()))


def runs_the_install_tool(segment: str) -> bool:
    """`python3 [-B] <...>/.claude/tools/stable_install.py ...`, with nothing run inside it."""
    if any(opener in segment for opener in ("$(", "`", "<(", ">(")):
        return False
    tokens = _segment_tokens(segment)
    if not tokens:
        return False
    words = [t for t in tokens if not re.match(r"^\w+=", t)]
    if len(words) < 2 or not PYTHONS.match(os.path.basename(words[0])):
        return False
    script = next((w for w in words[1:] if not w.startswith("-")), "")
    return script == TOOL or script.endswith("/" + TOOL)


def offending_command(command: str) -> bool:
    for text in filter(None, (command, bound_expansion(command))):
        for segment in split_segments(text):
            if names_it(segment) and not runs_the_install_tool(segment):
                return True
    return False


def offending(event: dict) -> str | None:
    """Why this tool call is refused, or None."""
    tool = event.get("tool_name")
    args = event.get("tool_input") or {}
    if tool == "Bash":
        command = args.get("command", "")
        if offending_command(command):
            return "the shell command names the app's update socket or its token"
        return None
    for key in PATH_KEYS.get(tool, ()):
        value = args.get(key)
        if isinstance(value, str) and names_it(value):
            return f"`{key}` names the app's update socket or its token"
    return None


def main() -> int:
    try:
        event = json.load(sys.stdin)
    except Exception:
        return 0
    why = offending(event)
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
