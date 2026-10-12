"""Run an agent's build work at nice 10, whatever priority its session runs at.

Every command an agent runs through Bash is a child of its Claude Code session and inherits the
session's priority. The developer's interactive sessions run at nice 0 so his typing stays
responsive; left alone, every cargo, pnpm and gate run an agent starts would then compete with that
typing at the same priority. This rewrites the HEAVY commands of a Bash call so each runs under
`nice -n <delta>`, the delta that lands it at nice 10 from the session's own priority, and leaves
light commands (git, rg, ls, gh, the board) exactly as written.

    `cd lane && CARGO_TARGET_DIR=x cargo build`  ->  `cd lane && CARGO_TARGET_DIR=x nice -n 10 cargo build`

WHY `nice` AND AT THE COMMAND WORD: Claude Code strips `nice` (with `timeout`, `time`, `nohup`,
`stdbuf`) before it matches a Bash permission rule (code.claude.com/docs/en/permissions,
"Wrappers"), so `Bash(pnpm *)` still matches `nice -n 10 pnpm test`. Wrapping the whole line in
`nice sh -c '...'` would turn every heavy call into an unmatched `sh -c` and prompt for it.

WHY A REWRITE AND NOT A DENY: a PreToolUse hook may return `hookSpecificOutput.updatedInput`; with
no `permissionDecision` "the modified input still applies and flows through the normal permission
evaluation" (code.claude.com/docs/en/agent-sdk/hooks, "Modified input not applied"). It is NOT a
guard: it never denies, and a line it cannot read with certainty is left as written, since a build
at the session's priority is slower typing, never a broken command. `fail_closed.py` runs every
guard on the rewritten line too, so the rewrite can never run something the guards did not judge.

WHY A DELTA: `nice -n` ADDS to the caller's priority. A session at nice 10 would put builds at 20;
this hook runs as the session's child, as the Bash call does, so its own priority is the one the
call starts from, and a session already at 10 or above is left alone.

What stays at the session's priority (each written as is, never broken): a heavy command inside a
quoted payload (`bash -c '...'`), a command substitution (`$(cargo metadata)`), a heavy command a
launcher runs from its arguments (`xargs cargo build`, `find -exec`), a function body, and any line
with a here-document, whose body lines would read as commands. Reading each launcher's own options
to find the command it runs is a parser per launcher; the agent can write `nice -n 10` itself there.
"""

import json
import os
import re
import sys

import shell_words as sw

TARGET_NICE = 10

# Programs whose run is build or test work: compilers, package managers, JS runners, test runners.
HEAVY_PROGRAMS = frozenset({
    "rustc", "rustdoc", "pnpm", "npm", "npx", "node", "yarn", "vitest", "playwright", "tsc",
    "vite", "xcodebuild",
})
# `cargo` and every `cargo-<sub>` binary (cargo-nextest, cargo-clippy, cargo-llvm-cov).
_CARGO = re.compile(r"^cargo(?:-[A-Za-z0-9_-]+)?$")
# The repository's own tools that build, land, gate or rebuild a graph: they run cargo, pnpm or
# graphify themselves.
HEAVY_SCRIPTS = frozenset({"lanes.py", "land.py", "lanegraph.py"})
# A tool suite (`lanes_test.py`, `fail_closed_test.py`): test work, and some build xtask.
_TEST_SCRIPT = re.compile(r"_test\.py$")
_PYTHON = re.compile(r"^python(?:3(?:\.\d+)?)?$")
_SHELLS = frozenset({"bash", "sh", "zsh"})
# An assignment word as written: an unquoted name and `=`, whatever quoting its value carries.
_RAW_ASSIGN = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")
# Per interpreter: the short options after which no script path follows (code, a module, stdin),
# and the short options that take the next word as their value.
_PY_OPTS = ("cm", "XW")
_SH_OPTS = ("cs", "oO")


def session_nice():
    """This process's priority, which is the session's: the hook and the call are both its
    children."""
    return os.getpriority(os.PRIO_PROCESS, 0)


def _script_arg(tokens, opts):
    """The script path the interpreter at tokens[0] runs, or None when it runs none."""
    no_script, takes_value = opts
    i = 1
    while i < len(tokens):
        t = tokens[i]
        if t == "-" or t == "--":
            return None
        if t.startswith("--"):
            i += 1
            continue
        if t.startswith("-"):
            if any(ch in no_script for ch in t[1:]):
                return None
            i += 2 if t[-1] in takes_value else 1
            continue
        return t
    return None


def is_heavy(tokens):
    """True when the simple command `tokens` (command word first) is build work."""
    name = os.path.basename(tokens[0])
    if name in HEAVY_PROGRAMS or _CARGO.match(name):
        return True
    if _PYTHON.match(name):
        script = _script_arg(tokens, _PY_OPTS)
        if script is None:
            return False
        base = os.path.basename(script)
        return base in HEAVY_SCRIPTS or bool(_TEST_SCRIPT.search(base))
    if name in _SHELLS:
        # A script FILE run by a shell: the gate recipe is run this way, from a copy.
        return _script_arg(tokens, _SH_OPTS) is not None
    return False


def _word_spans(segment):
    """(start, end) of each word of `segment` split at unquoted blanks, quotes kept, so a word's
    place in the raw text is known. The same cut as `shell_words._raw_words`."""
    spans, start, quote, i, n = [], None, "", 0, len(segment)
    while i < n:
        c = segment[i]
        if quote:
            if c == "\\" and quote == '"':
                i += 2
                continue
            quote = "" if c == quote else quote
        elif c == "\\":
            if start is None:
                start = i
            i += 2
            continue
        elif c in "'\"":
            quote = c
            if start is None:
                start = i
        elif c in " \t\n":
            if start is not None:
                spans.append((start, i))
                start = None
        elif start is None:
            start = i
        i += 1
    if start is not None:
        spans.append((start, min(i, n)))
    return spans


def _nice_segment(segment, delta):
    """`segment` with `nice -n <delta>` before its command word when that command is heavy, or
    None to leave it as written."""
    spans = _word_spans(segment)
    tokens = sw.split_tokens(segment)
    if tokens is None or len(tokens) != len(spans) or not tokens:
        return None
    i = 0
    # Grammar a command may follow: `then cargo test`, `do pnpm build`, `! cargo check`.
    while i < len(tokens) and tokens[i] in sw.KEYWORDS_BEFORE_COMMAND:
        i += 1
    if i >= len(tokens):
        return None
    # A subshell opened on the command word itself: `(cargo build)`. Only a literal leading paren
    # in the raw text opens one; a quoted one is data.
    raw_first = segment[spans[i][0]:spans[i][1]]
    parens = len(raw_first) - len(raw_first.lstrip("("))
    rest = [tokens[i][parens:]] + tokens[i + 1:]
    if not rest[0]:
        return None
    # The shell decides a word is an assignment from its RAW text: an unquoted name, then `=`.
    # `split_tokens` has already dropped the quotes, so `RUSTFLAGS="-D warnings"` arrives as
    # `RUSTFLAGS=-D warnings`, which `ENV_ASSIGN` no longer reads as one and which would be taken
    # for the command word. Each word that is an assignment as written is handed on as a bare
    # `NAME=`, which reads as one; the value never decides which word is the command.
    raws = [raw_first[parens:]] + [segment[s:e] for s, e in spans[i + 1:]]
    words = [_RAW_ASSIGN.match(raw).group(0) if _RAW_ASSIGN.match(raw) else tok
             for raw, tok in zip(raws, rest)]
    k = sw._effective_cmd_index(words)
    if k is None or k >= len(rest):
        return None
    # Already under nice: the agent chose its own priority, and a second nice would add to it.
    if any(os.path.basename(t) == "nice" for t in rest[:k + 1]):
        return None
    # The command's own arguments as the shell passes them, values intact: a script path is one.
    if not is_heavy(rest[k:]):
        return None
    at = spans[i + k][0] + (parens if k == 0 else 0)
    return segment[:at] + "nice -n %d " % delta + segment[at:]


def rewrite(command, delta):
    """`command` with every heavy simple command under `nice -n <delta>`, or None when nothing
    changes."""
    if delta <= 0 or not isinstance(command, str) or sw._has_unquoted_heredoc(command):
        return None
    out, changed = [], False
    for segment, sep in sw._segments_with_separators(command):
        new = _nice_segment(segment, delta)
        if new is not None:
            segment, changed = new, True
        out.append(segment + sep)
    return "".join(out) if changed else None


def main():
    try:
        event = json.load(sys.stdin)
    except ValueError:
        return 0
    if not isinstance(event, dict) or event.get("tool_name") != "Bash":
        return 0
    tool_input = event.get("tool_input")
    if not isinstance(tool_input, dict):
        return 0
    new = rewrite(tool_input.get("command"), TARGET_NICE - session_nice())
    if new is None:
        return 0
    # The whole input, every other field kept: updatedInput replaces the call's input.
    updated = dict(tool_input, command=new)
    print(json.dumps({"hookSpecificOutput": {"hookEventName": "PreToolUse",
                                             "updatedInput": updated}}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
