"""Deny a program fed to an interpreter on the command line: `python3 - <<'PY'`, `bash <<EOF`,
`cat <<E | sh`.

File writes go through Read, Edit and Write, and a payload goes in a file run with `python3 -B`. This
form is how a whole file gets rewritten through the shell, past every review of an edit.

A HOOK CANNOT COMPLETE THAT RULE. It reads one command string, so `python3 -c`, `cat >`, `tee`, a saved
script, a queue wrapper that hands its stdin along and `P=python3; $P - <<EOF` all stay open, and
`> log` has to stay allowed since every queued run records through it. This refuses the one form that
needs nothing but a habit to stop; the written rule covers the rest.

A heredoc given to a named program is that program's data, so `python3 -B tool.py <<EOF` passes.
"""

import json
import os
import re
import sys

from shell_words import (_mask_substitutions, _prerender, _redirection_span,
                         _segment_tokens, _segments_with_separators, command_word_indices)
from tcc_guard import _cut_heredocs

MAX_DEPTH = 8
# Which short flags name the program in place of stdin, by family: a shell's `-e` is errexit and
# python's is nothing, so one list for all would pass `bash -e <<EOF`.
CODE_FLAGS = (
    (re.compile(r"^python[0-9.]*$"), "cm"),
    (re.compile(r"^(?:node|nodejs)$"), "ep"),
    (re.compile(r"^ruby[0-9.]*$"), "e"),
    (re.compile(r"^perl[0-9.]*$"), "eE"),
    (re.compile(r"^(?:bash|sh|zsh|dash|ksh)$"), "c"),
)
LONG_CODE_FLAGS = frozenset({"--eval", "--print", "--command"})
HERE = re.compile(r"^[0-9]*<<")


def _code_flags(word):
    name = os.path.basename(word)
    return next((flags for pattern, flags in CODE_FLAGS if pattern.match(name)), None)


def _program_on_stdin(args, code_flags):
    """Whether these arguments leave the interpreter reading its program from stdin. The first word
    that is no option names a program, and `-` asks for stdin outright. An option's value reads as
    that word, so `python3 -W ignore -` passes: a miss, and never a wrong refusal."""
    i, options_ended = 0, False
    while i < len(args):
        span = _redirection_span(args, i)
        if span is not None:
            i = span
            continue
        word = args[i]
        if word == "-":
            return True
        if options_ended:
            return False
        if word == "--":
            options_ended = True
        elif word.startswith("--"):
            if word.split("=")[0] in LONG_CODE_FLAGS:
                return False
        elif word.startswith("-"):
            if any(c in code_flags for c in word[1:]):
                return False
        else:
            return False
        i += 1
    return True


def _judge(command, depth=0):
    """The interpreter this line feeds a program to, or None."""
    if depth > MAX_DEPTH:
        return None
    masked, bodies = _mask_substitutions(_prerender(_cut_heredocs(command, {})))
    for body in bodies:
        found = _judge(body, depth + 1)
        if found:
            return found
    piped = False
    for segment, separator in _segments_with_separators(masked):
        tokens = _segment_tokens(segment)
        if tokens is None:
            piped = False
            continue
        here = any(HERE.match(t) for t in tokens)
        if here or piped:
            for k in command_word_indices(tokens):
                if k is None:
                    break
                flags = _code_flags(tokens[k])
                if flags is not None and _program_on_stdin(tokens[k + 1:], flags):
                    return os.path.basename(tokens[k])
        piped = separator == "|" and here
    return None


def main():
    try:
        event = json.load(sys.stdin)
    except Exception:
        return 0
    if event.get("tool_name") != "Bash":
        return 0
    found = _judge((event.get("tool_input") or {}).get("command", ""))
    if not found:
        return 0
    print(json.dumps({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": (
            f"this feeds {found} a program on the command line. Put the program in a file and run "
            "it with `python3 -B <file>`; to change a file, use Read, Edit and Write. A heredoc "
            "given to a named program is its data, and passes."),
    }}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
