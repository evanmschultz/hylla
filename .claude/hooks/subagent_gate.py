#!/usr/bin/env python3
"""subagent_gate.py — PreToolUse gate: subagents get READ-ONLY git.

CLAUDE.md HARD RULE: the orchestrator (main session) is the SOLE actor that
may mutate git or the remote. Every subagent (Agent/Workflow-spawned — the
detection signal is top-level `agent_id`/`agent_type` in the hook stdin,
present only for subagent tool calls) is limited to read-only git.

Design: ALLOW-LIST, fail-closed for git and gh. A Bash command is split on
shell separators (;, &&, ||, |, newline); any segment invoking `git` or `gh`
with a subcommand outside the read-only set is
denied via permissionDecision=deny with a reason the agent can act on
(report BLOCKED to the orchestrator — never work around).

Beside git, ONE question, asked of every subagent — the MECHANISM: whether a
repo file is written through the shell at all, because a shell write leaves no
auditable tool call. Command execution, reads, and writes outside the repo are
untouched by it, so cargo/pnpm/rg stay usable. Main-session calls (no agent_id)
pass through untouched.

Fail-CLOSED: once the payload names a subagent, ANY unexpected exception DENIES
with the real error in the reason — a crash inside the gate is not evidence the
command was safe, and a subagent can report BLOCKED. EVERY failure before
identity resolution DENIES for the same reason, whatever its class: empty or
whitespace stdin, undecodable stdin, unparseable JSON, a non-object body, and
any other exception raised before the caller is known. Such a payload carries
no identity, so it cannot be shown to be the main session, and a denial nobody
sees is indistinguishable from success. Nothing reaches a pass-through without
being read to completion.
Exceptions log to .claude/hooks/subagent_gate_errors.log; the deny reason names
that log, or says the log write failed too, so the traceback is never merely
lost. Malformed GIT segments (unparseable) are DENIED.

Wired in .claude/settings.json: PreToolUse, matcher "Bash".
"""

from __future__ import annotations

import json
import os
import re
import sys
import traceback
from pathlib import Path
from typing import NamedTuple

# Read-only git subcommands subagents may run.
GIT_READONLY = frozenset({
    "diff", "status", "log", "show", "blame", "grep", "shortlog",
    "describe", "rev-parse", "rev-list", "ls-files", "ls-tree", "ls-remote",
    "cat-file", "count-objects", "reflog", "name-rev", "merge-base",
    "cherry", "whatchanged", "show-ref", "for-each-ref", "var", "version",
    "help", "check-ignore", "diff-tree", "diff-index",
})
# Subcommands allowed only with read-only forms.
GIT_CONDITIONAL = {
    "branch": re.compile(r"^(?:\s*(?:-[avr]+|--list|--show-current|"
                         r"--contains\s+\S+|--merged(?:\s+\S+)?|"
                         r"--no-merged(?:\s+\S+)?))*\s*$"),
    "worktree": re.compile(r"^\s*list\b"),
    "remote": re.compile(r"^\s*(?:-v|show\b.*)?\s*$"),
    "stash": re.compile(r"^\s*(?:list|show\b.*)\s*$"),
    "config": re.compile(r"^\s*(?:--get\S*|--list|-l)\b"),
    "tag": re.compile(r"^\s*(?:-l\b.*|--list\b.*|-n\d*\s*)?$"),
}

# gh spellings that only READ GitHub state. An ALLOWLIST: the mutating surface
# belongs to another project's release cycle, so naming it is a claim about
# every verb gh ships next, and an unrecognised or newly minted spelling must
# SHRINK authority rather than sail through. `gh alias set` and extensions can
# also mint arbitrary top-level words, which no name pattern can anticipate.
GH_READONLY_TOPICS = frozenset({"status", "version", "help"})
GH_READONLY_VERBS = {
    "pr": frozenset({"view", "list", "status", "checks", "diff"}),
    "issue": frozenset({"view", "list", "status"}),
    "repo": frozenset({"view", "list", "read-file", "read-dir"}),
    "release": frozenset({"view", "list"}),
    "run": frozenset({"view", "list", "watch"}),
    "workflow": frozenset({"view", "list"}),
    "cache": frozenset({"list"}),
    "label": frozenset({"list"}),
    "gist": frozenset({"view", "list"}),
    "variable": frozenset({"list", "get"}),
    "ssh-key": frozenset({"list"}),
    "gpg-key": frozenset({"list"}),
    "org": frozenset({"list"}),
    "project": frozenset({"view", "list", "field-list", "item-list"}),
    "search": frozenset({"code", "commits", "issues", "prs", "repos"}),
}
# Flags whose VALUE is the next token. Without them the value stands where the
# subcommand is read, and a read spelled `gh -R o/r pr view` refuses for a cause
# that is not the real one.
GH_VALUE_FLAGS = frozenset({"-R", "--repo", "--hostname", "--jq", "-q",
                            "--template", "-t", "--limit", "-L", "--json"})
# `gh api` POSTs whenever one of these is present, so the METHOD is not where
# mutation is declared and the most natural mutating spelling carries no `-X`.
GH_API_LONG_BODY_FLAGS = ("--field", "--raw-field", "--input")
GH_API_READ_METHODS = frozenset({"GET", "HEAD"})

ENV_ASSIGN = re.compile(r"^\w+=(?:'[^']*'|\"[^\"]*\"|\S*)$")

# Shells reached through an argument rather than a segment. Whatever they are
# handed is a command string, so it must face the same verdicts as one. Every
# member takes `-c`; an operand shape a particular member does not have — fish
# has no here-string — costs at most a refusal of text that shell would reject
# anyway, and never an allowance.
SHELL_CMDS = frozenset({"sh", "bash", "zsh", "ksh", "dash", "fish"})
# The same carrier with no `-c`: the builtin rejoins its words and hands the
# result back to the parser, so its arguments ARE a command string.
EVAL_CMDS = frozenset({"eval"})
# Current-shell carriers whose command string names only a FILE, never the
# commands that file contributes. This is a closed shell-language capability
# class, not a raw-text denylist: `_effective_cmd_index` first resolves command
# position through assignments, redirections and transparent wrappers, and the
# operand test below decides whether any external payload is handed to it.
FILE_PAYLOAD_CMDS = frozenset({"source", "."})
# Nesting past this cannot be shown safe, so it is refused rather than parsed.
MAX_SHELL_DEPTH = 4


def split_segments(command: str):
    """Split on separators a shell would ACT on — quoted ones are DATA.

    A quote-blind split invents segments no shell ever sees: it cuts a quoted
    argument in half and leaves an unbalanced fragment that shlex cannot parse,
    so the fail-closed branch would refuse prose — any quoted argument carrying
    a semicolon — for a cause that is not a real execution boundary.

    Narrowing, not widening: a separator that cannot reach the shell as an
    operator was never an execution boundary. What a quoted separator CAN hide is
    a nested shell payload, which `_shell_c_payload` re-enters.

    The `|` of the clobber operator `>|` is likewise not a separator — it is the
    second half of one token. Cutting there deletes the redirection target, so
    the write reaches the repo check with nothing to judge and is refused
    for a cause that is not the real one. `prev_gt` is set only by a `>` that
    OPENS an operator: after `>>`, `<>` or `&>` the pipe is a pipe again.

    `&` ends a command as `;` does — it only backgrounds the one it ends — so the
    word after it is a COMMAND word. Left unsplit it read as an argument of the
    backgrounded command, and `cat x & git push` reached the git rule as `cat`.
    The `&` of a redirection is not a separator: `&>` opens one, and an `&`
    directly after `>` or `<` is fd duplication. Adjacency is the shell's own
    rule for both, so a spaced `&` stays a separator.
    """
    segs, cur, quote, i, n = [], "", "", 0, len(command)
    prev_gt = False
    while i < n:
        c = command[i]
        if quote:
            cur += c
            quote = "" if c == quote else quote
            i += 1
        elif c == "\\":
            cur += command[i:i + 2]
            i, prev_gt = i + 2, False
        elif c in "'\"":
            quote, cur, i, prev_gt = c, cur + c, i + 1, False
        elif c == "|" and prev_gt:
            cur, i, prev_gt = cur + c, i + 1, False
        elif command[i:i + 2] in ("||", "&&"):
            segs.append(cur)
            cur, i, prev_gt = "", i + 2, False
        elif c == "&" and (command[i + 1:i + 2] == ">"
                           or cur.endswith((">", "<"))):
            cur, i, prev_gt = cur + c, i + 1, False
        elif c in ";|&\n":
            segs.append(cur)
            cur, i, prev_gt = "", i + 1, False
        else:
            prev_gt = c == ">" and not cur.endswith((">", "<", "&"))
            cur += c
            i += 1
    segs.append(cur)
    return segs


def _substitution_body(command: str, i: int):
    """Body of a `$(` opened just before `i`, plus the index past its close.

    Quote-aware and depth-aware: bash closes on the paren that BALANCES, and a
    paren inside quotes is data (`$(echo ")")` runs to the second paren).

    `$((` is NOT treated as arithmetic. Bash falls back to command substitution
    when the arithmetic will not parse — `$((echo hi); (echo there))` executes
    both — so a special case here would be a hole, and refusing an arithmetic
    body is the cheaper error.

    An unterminated body runs to end of string. Text a shell would still try to
    execute must stay visible to the verdict.
    """
    depth, n, quote, start = 1, len(command), "", i
    while i < n:
        c = command[i]
        if quote:
            if c == "\\" and quote == '"':
                i += 2
                continue
            quote = "" if c == quote else quote
        elif c == "\\":
            i += 2
            continue
        elif c in "'\"":
            quote = c
        elif c == "(":
            depth += 1
        elif c == ")":
            depth -= 1
            if depth == 0:
                return command[start:i], i + 1
        i += 1
    return command[start:], n


def _backtick_body(command: str, i: int):
    """Body of a backtick substitution opened just before `i`, and the index
    past its close. Backslash escapes the closing tick."""
    n, start = len(command), i
    while i < n:
        if command[i] == "\\":
            i += 2
            continue
        if command[i] == "`":
            return command[start:i], i + 1
        i += 1
    return command[start:], n


_ANSI_C_SIMPLE = {"a": "\a", "b": "\b", "e": "\x1b", "E": "\x1b", "f": "\f",
                  "n": "\n", "r": "\r", "t": "\t", "v": "\v", "\\": "\\",
                  "'": "'", '"': '"', "?": "?"}
_HEX = "0123456789abcdefABCDEF"


def _ansi_c_body(command: str, i: int):
    """Decoded value of a `$'` opened just before `i`, and the index past its
    close.

    Octal and hex forms are decoded too: `$'\\147\\151\\164'` is the same three
    letters, so leaving them would close one spelling of the word and none of
    the others.

    A backslash escapes the terminator, so a quote-blind scan ends the word
    early and every later word shifts by one. An unterminated body runs to the
    end — bash rejects it, and text no shell accepts is not a word to resolve.
    """
    out, n = [], len(command)
    while i < n:
        c = command[i]
        if c == "'":
            return "".join(out), i + 1
        if c != "\\":
            out.append(c)
            i += 1
            continue
        e = command[i + 1:i + 2]
        if e in _ANSI_C_SIMPLE:
            out.append(_ANSI_C_SIMPLE[e])
            i += 2
        elif e in ("x", "u", "U"):
            width = {"x": 2, "u": 4, "U": 8}[e]
            j = i + 2
            while j < n and j - i - 2 < width and command[j] in _HEX:
                j += 1
            if j == i + 2:
                out.append("\\" + e)
                i += 2
            else:
                out.append(chr(int(command[i + 2:j], 16)))
                i = j
        elif e in "01234567":
            j = i + 1
            while j < n and j - i <= 3 and command[j] in "01234567":
                j += 1
            out.append(chr(int(command[i + 1:j], 8) & 0xFF))
            i = j
        elif e == "c" and i + 2 < n:
            out.append(chr(ord(command[i + 2].upper()) ^ 0x40))
            i += 3
        elif e:
            out.append("\\" + e)
            i += 2
        else:
            out.append("\\")
            i += 1
    return "".join(out), n


def _prerender(command: str) -> str:
    """Apply the renderings bash performs BEFORE it splits words, so the gate
    tokenizes the text the shell tokenizes.

    Two of them, both invisible to shlex, both yielding `git` from text shlex
    renders as something else — `$'git'` and a line continuation inside the
    word. This is a TOKENIZER seam, not a verdict seam: every rule downstream
    reasons about whatever word comes out of here, so patching one verdict
    would leave the rest reading the same wrong word.

    Both are suppressed inside single quotes, exactly as bash suppresses them;
    a line continuation is removed inside double quotes, where ANSI-C quoting
    is literal. Denying inert text teaches agents to route around the gate.

    A decoded value is re-emitted single-quoted, with the `'\\''` idiom for an
    embedded quote, so a separator or a space the escape produced stays DATA
    through segment splitting and tokenizing, as it is to bash.
    """
    out, i, n, quote = [], 0, len(command), ""
    while i < n:
        c = command[i]
        if quote:
            if c == "\\" and quote == '"':
                if command[i + 1:i + 2] == "\n":
                    i += 2
                    continue
                out.append(command[i:i + 2])
                i += 2
                continue
            out.append(c)
            quote = "" if c == quote else quote
            i += 1
        elif c == "\\":
            if command[i + 1:i + 2] == "\n":
                i += 2
                continue
            out.append(command[i:i + 2])
            i += 2
        elif command[i:i + 2] == "$'":
            value, i = _ansi_c_body(command, i + 2)
            out.append("'" + value.replace("'", "'\\''") + "'")
        elif c in "'\"":
            quote = c
            out.append(c)
            i += 1
        else:
            out.append(c)
            i += 1
    return "".join(out)


# Stands where a substitution stood, so the outer segment keeps a WORD there.
# Blanking to whitespace deleted the word, and a deleted word reads as an
# absent one: `git $(echo notes list)` degraded to bare `git`, which the git
# rule calls harmless, and the gate ALLOWED having proved nothing.
#
# Opaque by construction, so no verdict can resolve it to a permitted value.
# Spoofing it in literal text can only ADD denials, never remove one.
#
# `\x01` and NOT a separator control like `\x1f`: Python calls `\x1c`-`\x1f`
# whitespace, so `segment.strip()` ate the closing sentinel and the marker
# stopped being recognisable exactly where a redirection target is read.
SUBST = "\x01SUBST\x01"


def _opaque(word: str) -> bool:
    """True if a substitution's output reaches this word — so its value is
    undecidable, whatever else the word carries."""
    return SUBST in word


def _mask_substitutions(command: str):
    """Replace every command substitution with `SUBST`; return the command with
    the bodies that must be judged separately.

    A substitution RUNS a command, so what it hides faces the same verdicts.
    Nothing else sees it: `split_segments` treats a double quote as a quote
    region and never enters `$( )`, so `echo "$(git push)"` reached
    `git_segment_verdict` as the command word `echo`.

    Masked rather than left in place so the outer segment stays honest — the
    substitution's own text is not the word it will expand to, and inventing a
    target or a subcommand out of it decides authority on a fiction.

    SINGLE quotes suppress both forms, so that text never executes and is left
    alone: denying inert text teaches agents to route around the gate. Double
    quotes suppress NEITHER.

    `>(` and `<(` are the same idea with a different sigil — the body is a full
    command bash runs, so `cat >(git push)` reached `git_segment_verdict` as the
    command word `cat`. Double quotes DO suppress these two, unlike `$(`.
    The sigil is consumed with the body: leaving the `>` behind would name no
    target and deny as a dangling redirect, which is the wrong reason and makes
    `diff <(git status) x` — a read any subagent may run — unusable.
    """
    out, bodies, i, n, dq = [], [], 0, len(command), False
    while i < n:
        c = command[i]
        if c == "\\":
            out.append(command[i:i + 2])
            i += 2
        elif c == "'" and not dq:
            j = command.find("'", i + 1)
            j = n if j < 0 else j + 1
            out.append(command[i:j])
            i = j
        elif c == '"':
            dq = not dq
            out.append(c)
            i += 1
        elif command[i:i + 2] == "$(":
            body, i = _substitution_body(command, i + 2)
            bodies.append(body)
            out.append(SUBST)
        elif c == "`":
            body, i = _backtick_body(command, i + 1)
            bodies.append(body)
            out.append(SUBST)
        elif command[i:i + 2] in (">(", "<(") and not dq:
            body, i = _substitution_body(command, i + 2)
            bodies.append(body)
            out.append(SUBST)
        else:
            out.append(c)
            i += 1
    return "".join(out), bodies


def _paren_body(args, k: int):
    """The command string the parens opening at `args[k]` wrap, or None.

    `_word_break` runs BEFORE a carrier's payload is extracted, so a payload
    that opens with a paren arrives already split into its own tokens: `-c`
    then named the bare `(` as the whole payload and the eval word list ended
    at it, leaving the body the parens wrap unjudged. Rejoining hands the
    recursion the command the shell will actually run.

    Depth is counted so the OUTER pair closes the body, not the first inner
    close paren.
    """
    depth, out = 0, []
    for a in args[k:]:
        if a == "(":
            depth += 1
            if depth == 1:
                continue
        elif a == ")":
            depth -= 1
            if depth <= 0:
                break
        out.append(a)
    return " ".join(out) if out else None


def _paren_span(args, k: int):
    """Index past the `)` that closes the `(` at `k`, so the body is read once
    rather than re-read word by word as if each were an operand of its own."""
    depth = 0
    for j in range(k, len(args)):
        if args[j] == "(":
            depth += 1
        elif args[j] == ")":
            depth -= 1
            if depth == 0:
                return j + 1
    return len(args)


# Longest first: a prefix test that met `>` before `>>` would take the second
# `>` for the target word and the redirection would end one token early.
_REDIR_OPS = ("<<<", "<<", "<&", "<>", ">>", ">&", ">|", "<", ">")


def _redirection_span(tokens, i: int):
    """Index past the redirection at `i`, or None when none stands there.

    An fd prefix opens the same operator, and shlex glues the operand onto the
    operator whenever it was written without a space — so the operand is either
    inside this token or the next word.
    """
    op = tokens[i].lstrip("0123456789")
    for r in _REDIR_OPS:
        if op.startswith(r):
            return i + (1 if op[len(r):] else 2)
    return None


def _pre_operands(tokens, i: int):
    """Redirection words standing BEFORE the command word at `i`.

    A redirection may precede the command it belongs to, so its operand is that
    command's however the two are ordered: `<<< "cmd" bash` runs `cmd`, and a
    reading that starts at the command word finds no operand at all.
    """
    out, j = [], 0
    while j < i:
        end = _redirection_span(tokens, j)
        if end is None:
            j += 1
            continue
        out += tokens[j:min(end, i)]
        j = end
    return out


def _shell_payloads(args):
    """(every command string this shell will run, script-not-in-string).

    A UNION, not an extractor. A shell takes its script from whichever operand
    it was given — a `-c` value, a word past the option terminator, a
    here-string body, a positional, a subshell body — and WHICH one is not
    decidable a spelling at a time: bash applies fd-0 redirections left to right
    so the LAST here-string is the script, and a positional after `-c` is `$0`,
    which the script reaches with `eval "$1"`. So every operand is handed to the
    same recursion and any deny wins. An operand the shell will not run costs a
    refusal of inert text; an operand left unjudged costs the boundary.

    A `>` redirection is skipped WITH its target: the target is a write, which
    the write arm reads out of the raw segment, and counting it as an operand
    would hand the recursion a filename to run.

    CLOSED where the script is not in this string — a file operand, a `<` from
    a file, an operand only a substitution names, or an fd 0 no readable operand
    SATISFIED. Those bytes are never opened here and can change between the
    verdict and the run, so no reading of the string can decide them.

    Whether a here-string SATISFIED stdin is the question, never whether any
    operand was collected: `-s` and a bare `-` both say the script arrives on
    fd 0, and the word after them is `$0` for a script still coming from a pipe
    or a terminal. Counting operands reads that word as the script and answers
    yes to a string that holds none of it.

    Which DESCRIPTOR the here-string opens decides that: `3<<<` opens fd 3 and
    leaves fd 0 to the pipe, so its body is still handed to the recursion as an
    operand while the script itself arrives from outside the string. A bare
    operator and an explicit `0` are the fd-0 spellings and do satisfy it.
    """
    payloads, source, closed, satisfied = [], None, False, False
    k, n, terminated = 0, len(args), False
    while k < n:
        a = args[k]
        span = None if terminated else _redirection_span(args, k)
        if span is not None:
            op = a.lstrip("0123456789")
            feeds_script = a[:len(a) - len(op)] in ("", "0")
            if op.startswith("<<<"):
                if op[3:]:
                    payloads.append(op[3:])
                    satisfied = satisfied or feeds_script
                elif k + 1 < n and args[k + 1] == "(":
                    body = _paren_body(args, k + 1)
                    if body:
                        payloads.append(body)
                    satisfied = satisfied or feeds_script
                    k = _paren_span(args, k + 1)
                    continue
                elif k + 1 < n:
                    payloads.append(args[k + 1])
                    satisfied = satisfied or feeds_script
            elif op.startswith("<"):
                closed = True
            k = span
            continue
        if a == "(":
            body = _paren_body(args, k)
            if body:
                payloads.append(body)
            k = _paren_span(args, k)
            continue
        if a == ")":
            break  # the simple command ends here; what follows is its own
        if a == "--" and not terminated:
            terminated = True
        elif not terminated and a == "-":
            source = source or "stdin"
        elif not terminated and a.startswith("-") and len(a) > 1:
            if not a.startswith("--") and "c" in a[1:]:
                source = source or "c"
            elif not a.startswith("--") and "s" in a[1:]:
                source = source or "stdin"
        elif source is None:
            # The first positional of a shell told nothing else is its SCRIPT
            # FILE, and a path is not a command string.
            source, closed = "file", True
        elif source == "file":
            closed = True
        else:
            payloads.append(a)
            closed = closed or _opaque(a)
        k += 1
    # An fd 0 nothing here filled means the script arrives from a pipe, a
    # terminal, or a redirection another segment owns.
    if source in (None, "stdin") and not satisfied:
        closed = True
    return payloads, closed


def _eval_payload(args):
    """The one command string `eval` re-parses, or None.

    It JOINS every word it is given and hands the result back to the parser, so
    `eval git push`, `eval "git" "push"` and `eval 'git push'` are one command
    string, and a word standing AFTER a subshell body runs exactly as one
    standing before it. Joining models that faithfully — shlex has already
    removed the quoting the re-parse removes, so a separator hidden in
    `eval echo 'a; git push'` reappears as the separator it becomes, and the
    parens `_word_break` split out rejoin as the metacharacters they are.

    The option terminator is consumed by the builtin, so leaving it in command
    position would name `--` as the command and hide the real one.
    """
    words = args[1:] if args and args[0] == "--" else list(args)
    return " ".join(words) if words else None


def _has_file_payload(args):
    """Whether this current-shell carrier receives a file operand.

    Redirections are shell plumbing rather than the filename the builtin
    executes, and `--` only terminates option parsing. A bare carrier therefore
    stays inert, while every actual operand closes the observable boundary:
    its contents are absent from the command string and may change after the
    verdict.
    """
    i = 0
    while i < len(args):
        if args[i] == ")":
            return False
        span = _redirection_span(args, i)
        if span is not None:
            i = span
            continue
        if args[i] == "--":
            i += 1
            continue
        return True
    return False


def _carrier_payloads(tokens):
    """(every payload a carrier in this segment runs, script-not-in-string).

    A segment holds several command words whenever it holds a compound
    construct, so reading only the first missed `if true; then eval 'git push';
    fi` as readily as it missed the bare spelling.
    """
    tokens = _word_break(tokens)
    payloads, closed = [], False
    for i in command_word_indices(tokens):
        # None is already a deny in `git_segment_verdict`; nothing to re-enter.
        if i is None:
            return payloads, closed
        name = os.path.basename(tokens[i])
        if name in SHELL_CMDS:
            found, shut = _shell_payloads(_pre_operands(tokens, i)
                                          + tokens[i + 1:])
            payloads += found
            closed = closed or shut
        elif name in EVAL_CMDS:
            body = _eval_payload(tokens[i + 1:])
            if body is not None:
                payloads.append(body)
        elif tokens[i] in FILE_PAYLOAD_CMDS:
            # Unlike `eval` and `-c`, there is no command-string argument to
            # recurse into. Exact resolved words distinguish the shell builtins
            # from an external path whose basename happens to match one; the
            # operand names bytes the gate never receives, so an actual file
            # payload can only close this boundary.
            closed = closed or _has_file_payload(tokens[i + 1:])
    return payloads, closed


# Answer where the bytes a shell will execute stand outside the command string.
# Names its OWN cause: no write was attempted, so the mechanism reason would
# send an agent hunting a path it never touched. Carries the remedy, because a
# refusal an agent cannot act on is the one it routes around.
CLOSED_SCRIPT_DENY = (
    "a shell running a file payload the gate cannot see is denied: the bytes "
    "stand outside this command — a current-shell file payload, a shell script "
    "operand, an input redirection, a substitution, or an fd 0 no here-string "
    "on that descriptor filled — so they are never opened here and can change "
    "between this verdict and the run. Spell the command "
    "inline (`bash -c '<command>'`) so it is judged, or make the edit with the "
    "Edit or Write tool. Report BLOCKED to the orchestrator if neither can "
    "express what you need."
)

# git global flags that take a value as the NEXT token
GIT_FLAG_WITH_ARG = frozenset({"-C", "-c", "--git-dir", "--work-tree",
                               "--namespace", "--exec-path"})


# The repository whose files a shell write may not touch. Taken from the hook's
# OWN location: the payload `cwd` is client-supplied, so it cannot be the
# authority for a boundary the client is being held to.
REPO_ROOT = Path(__file__).resolve().parents[2]

# NOT a verb denylist. HYLLA.md §1 records why deny-by-name is not a capability
# boundary. Every mutation must NAME its target, and a target inside REPO_ROOT
# is refused: the actor holds Edit/Write, so the shell is never how it reaches a
# repo file, and the MECHANISM is the boundary.
#
# Offers no shell retry: a shorter shell write is still a shell write, and it
# is the missing tool call — not the command's shape — that is refused.
MECHANISM_DENY = (
    "shell write into the repo denied: make this edit with the Edit or Write "
    "tool. A shell write leaves no auditable tool call, so the MECHANISM is "
    "the boundary — no shell form of it is permitted. Report BLOCKED to the "
    "orchestrator if Edit/Write cannot express what you need."
)

# Commands that mutate the filesystem, mapped to which argv positions are
# targets. `ALL` = every non-flag token is a target.
#
# THIS WHOLE SET IS REFUSED ON A REPO PATH, deliberately
# and not as a side effect. `rm`, `truncate`, `shred`, `dd`, `patch`, `unlink`,
# `tee`, `cp`, `mv`, `install` and `ln` change tracked bytes; `chmod` and
# `chown` change the mode git tracks alongside them. None leaves a tool call to
# reconcile the change against, which is the whole boundary.
#
# `mkdir` and `rmdir` are the arguable pair — a directory holds no bytes and git
# records no empty one — and they stay refused anyway, because Write and Edit
# create their own parents, so nothing legitimate is inside the refusal and a
# per-command carve-out would have to be re-justified on every future entry.
# The refusal is loud and names Edit/Write, so an agent that genuinely needs one
# reports BLOCKED rather than routing around.
MUTATING_CMDS = {
    "cp": "LAST", "mv": "LAST", "install": "LAST", "ln": "LAST",
    "rm": "ALL", "mkdir": "ALL", "rmdir": "ALL", "touch": "ALL",
    "truncate": "ALL", "chmod": "ALL", "chown": "ALL", "shred": "ALL",
    "dd": "ALL", "patch": "ALL", "tee": "ALL", "unlink": "ALL",
}
# `mv` REMOVES its source, so a source inside the repo is mutated however the
# destination reads.
REMOVES_SOURCE = frozenset({"mv"})

# In-place editors — they mutate without a redirection token, so the edited path
# has to be read out of argv. Keyed BY COMMAND because `-i` means in-place only
# to a command that has such a flag: to `rg` and `grep` it is case-insensitive
# matching, and a pattern that cannot tell which command it is looking at reads
# the most common read in the repo as a write.
#
# Values: short options whose value swallows the rest of its token, so an `i`
# after one is data rather than a flag. Digits are skipped instead of listed —
# `perl -0777pi` is one cluster and breaking at the `0` would miss the `i`.
INPLACE_VALUE_OPTS = {"sed": "ef", "perl": "eEFIMm"}
# Options supplying the SCRIPT. Absent, the first operand is the script rather
# than a file, and confining `s/a/b/` would read every edit as a repo write.
INPLACE_SCRIPT_CHARS = {"sed": "ef", "perl": "eE"}
INPLACE_SCRIPT_LONG = {"sed": frozenset({"--expression", "--file"}),
                       "perl": frozenset()}
INPLACE_LONG = frozenset({"--in-place"})


class _ArgScan(NamedTuple):
    """What argv reveals about a script-taking editor's writes.

    `scripts` carries the script TEXT because a sed script writes files of its
    own, and that path stands in no operand and in no redirection. `script_file`
    says the text is not in argv at all, so nothing can be shown about it.
    """
    in_place: bool
    operands: list
    scripts: list
    script_file: bool


def _inplace_scan(cmd: str, args):
    """Argv scan for `cmd`, or an empty scan when it has no in-place grammar.

    Operand extraction is what makes the verdict answerable: without it the flag
    alone has to stand for the write, which refuses scratch work outside the
    repository the arm has no claim on.

    A short option's value is the rest of its token, or the next word when the
    option is the token's last character — the getopt rule both commands follow.
    """
    value_opts = INPLACE_VALUE_OPTS.get(cmd)
    if value_opts is None:
        return _ArgScan(False, [], [], False)
    script_chars = INPLACE_SCRIPT_CHARS[cmd]
    in_place = script_given = script_file = False
    operands, scripts = [], []
    i, n, opts_done = 0, len(args), False
    while i < n:
        a = args[i]
        i += 1
        if opts_done or not a.startswith("-") or len(a) < 2:
            # An empty word is BSD `-i`'s zero-length suffix, never a file.
            if a:
                operands.append(a)
            continue
        if a == "--":
            opts_done = True
            continue
        if a.startswith("--"):
            name, eq, val = a.partition("=")
            if name in INPLACE_LONG:
                in_place = True
            if name in INPLACE_SCRIPT_LONG[cmd]:
                script_given = True
                if not eq:
                    val = args[i] if i < n else ""
                    i += 1
                if name == "--file":
                    script_file = True
                else:
                    scripts.append(val)
            continue
        for k, ch in enumerate(a[1:], 1):
            if ch == "i":
                in_place = True
                break
            if ch.isdigit():
                continue
            if ch in value_opts:
                val = a[k + 1:]
                if not val and k == len(a) - 1:
                    val = args[i] if i < n else ""
                    i += 1
                if ch in script_chars:
                    script_given = True
                    if ch == "f":
                        script_file = True
                    else:
                        scripts.append(val)
                break
    if operands and not script_given:
        scripts.append(operands[0])
        operands = operands[1:]
    return _ArgScan(in_place, operands, scripts, script_file)

# A write whose target is an option VALUE. Neither shape the rest of this file
# reads — a redirection, or an argv position of a known mutator — sees it, and
# the command word itself looks read-only: `sort -o FILE` writes anywhere.
# Keyed BY COMMAND for the reason `-i` is: an option letter means an output file
# only to a command that has such an option.
VALUE_WRITE_OPTS = {"sort": ("o", frozenset({"--output"}))}

# Tools whose SECOND operand is an output file. Their value-taking options are
# listed so an option's VALUE is never counted as that operand — omitting one
# only invents an extra operand and denies, while inventing one swallows a real
# operand and MISSES the write.
OPERAND_WRITE_TOOLS = {
    "uniq": ("fsw", frozenset({"--skip-fields", "--skip-chars",
                               "--check-chars"})),
    "xxd": ("cglnos", frozenset()),
}

# sed script commands that write. `w`/`W` take a filename; `s` takes one through
# its `w` flag. Everything else in the language either reads or stays in the
# pattern space, so the parser below has to be able to tell them apart at all.
_SED_ADDR_MODS = "IM"
_SED_S_FLAGS = "gpiImMe"
_SED_PLAIN = "=dDgGhHnNpPxzF{}"


def _value_option_targets(args, short: str, long_opts):
    """(option VALUES that are write targets, value_missing).

    Lenient about options it does not model: an unrecognised letter can only
    ADD a target here, never hide one, so guessing at a full option table would
    buy nothing and would refuse ordinary reads.
    """
    targets, missing = [], False
    i, n, opts_done = 0, len(args), False
    while i < n:
        a = args[i]
        i += 1
        if opts_done or not a.startswith("-") or len(a) < 2:
            continue
        if a == "--":
            opts_done = True
            continue
        if a.startswith("--"):
            name, eq, val = a.partition("=")
            if name in long_opts:
                if not eq:
                    val = args[i] if i < n else ""
                    i += 1
                if val:
                    targets.append(val)
                else:
                    missing = True
            continue
        for k, ch in enumerate(a[1:], 1):
            if ch in short:
                val = a[k + 1:]
                if not val:
                    val = args[i] if i < n else ""
                    i += 1
                if val:
                    targets.append(val)
                else:
                    missing = True
                break
    return targets, missing


def _trailing_operands(args, value_short: str, value_long):
    """Operands past the first — the output file for tools that take one."""
    operands = []
    i, n, opts_done = 0, len(args), False
    while i < n:
        a = args[i]
        i += 1
        if opts_done or not a.startswith("-") or len(a) < 2:
            operands.append(a)
            continue
        if a == "--":
            opts_done = True
            continue
        if a.startswith("--"):
            name, eq, _ = a.partition("=")
            if name in value_long and not eq:
                i += 1
            continue
        for k, ch in enumerate(a[1:], 1):
            if ch in value_short:
                if k == len(a) - 1:
                    i += 1
                break
    return operands[1:]


def _sed_field(script: str, i: int, delim: str):
    """Index past the field closed by the next unescaped `delim`, or None.

    None is a verdict: a field this cannot close leaves every later position —
    including the one a filename would stand in — undecidable.
    """
    n = len(script)
    while i < n:
        c = script[i]
        if c == "\\":
            i += 2
            continue
        if c == delim:
            return i + 1
        if c == "\n":
            return None
        i += 1
    return None


def _sed_address(script: str, i: int):
    """Index past one address, `i` when none stands there, or None if unreadable."""
    n = len(script)
    c = script[i]
    if c.isdigit():
        while i < n and script[i].isdigit():
            i += 1
        if i < n and script[i] == "~":
            i += 1
            while i < n and script[i].isdigit():
                i += 1
        return i
    if c == "$":
        return i + 1
    if c == "/":
        j = _sed_field(script, i + 1, "/")
    elif c == "\\":
        if i + 1 >= n:
            return None
        j = _sed_field(script, i + 2, script[i + 1])
    else:
        return i
    if j is None:
        return None
    while j < n and script[j] in _SED_ADDR_MODS:
        j += 1
    return j


def _sed_filename(script: str, i: int):
    """(filename, index past it). A sed filename runs to end of LINE, so a `;`
    inside it is part of the name rather than the next command."""
    n = len(script)
    while i < n and script[i] in " \t":
        i += 1
    end = script.find("\n", i)
    end = n if end < 0 else end
    return script[i:end].strip(), end


def _sed_script_writes(script: str):
    """Filenames a sed script writes, or None when it cannot be shown not to.

    A sed script is a language, and `w` is a command in it — so the write is
    neither an operand nor a redirection and only a parse can name its target.
    Refusing every script holding the LETTER instead would deny `s/answer/x/`,
    and a gate that refuses ordinary reads is routed around rather than fixed.

    Fails closed on anything unmodelled: `e` executes a shell command, and an
    unknown command letter may take a filename this does not know to read.
    """
    out, i, n = [], 0, len(script)
    while i < n:
        c = script[i]
        if c in " \t\n;":
            i += 1
            continue
        if c == "#":
            _, i = _sed_filename(script, i)
            continue
        j = _sed_address(script, i)
        if j is None:
            return None
        i = j
        while i < n and script[i] in " \t":
            i += 1
        if i < n and script[i] == ",":
            i += 1
            while i < n and script[i] in " \t+~":
                i += 1
            if i >= n:
                return None
            j = _sed_address(script, i)
            if j is None:
                return None
            i = j
        while i < n and script[i] in " \t!":
            i += 1
        if i >= n:
            break
        cmd = script[i]
        i += 1
        if cmd in "wWrR":
            name, i = _sed_filename(script, i)
            if cmd in "wW":
                if not name:
                    return None
                out.append(name)
        elif cmd in "sy":
            if i >= n:
                return None
            delim = script[i]
            i = _sed_field(script, i + 1, delim)
            if i is None:
                return None
            i = _sed_field(script, i, delim)
            if i is None:
                return None
            while i < n and (script[i].isdigit() or script[i] in _SED_S_FLAGS):
                if script[i] == "e":
                    return None
                i += 1
            if i < n and script[i] == "w":
                name, i = _sed_filename(script, i + 1)
                if not name:
                    return None
                out.append(name)
        elif cmd in "aic":
            while i < n:
                if script[i] == "\\":
                    i += 2
                    continue
                if script[i] == "\n":
                    break
                i += 1
        elif cmd in "btT:":
            while i < n and script[i] not in ";\n":
                i += 1
        elif cmd in "lqQ":
            while i < n and script[i].isdigit():
                i += 1
        elif cmd not in _SED_PLAIN:
            return None
    return out


def _argv_write_targets(cmd: str, args):
    """(write targets only this command's OWN grammar reveals, unprovable).

    The paths here are written exactly as a redirection target is, so they face
    the same question. Without them a read-only-looking command word writes
    wherever it likes.
    """
    targets, unprovable = [], False
    opts = VALUE_WRITE_OPTS.get(cmd)
    if opts:
        found, missing = _value_option_targets(args, *opts)
        targets += found
        unprovable = unprovable or missing
    operand_opts = OPERAND_WRITE_TOOLS.get(cmd)
    if operand_opts:
        targets += _trailing_operands(args, *operand_opts)
    if cmd == "sed":
        scan = _inplace_scan(cmd, args)
        # A script read from a file is not in argv, so what it writes is
        # unreadable from here.
        unprovable = unprovable or scan.script_file
        for text in scan.scripts:
            if _opaque(text):
                unprovable = True
                continue
            wrote = _sed_script_writes(text)
            if wrote is None:
                unprovable = True
            else:
                targets += wrote
    return targets, unprovable


# Narrow by construction: every other /dev entry stays a FILE and faces the
# repo check, so a device write is judged rather than waved through.
DEVICES = frozenset({"/dev/null", "/dev/stdout", "/dev/stderr"})
# A redirection target word ends at whitespace or the next operator.
WORD_END = " \t\n<>|;&"


def _redirections(segment: str):
    """Yield (kind, target) for every write-capable redirection in a RAW segment.

    Kinds: FILE — a path the caller must place; DEVICE — a standard-stream
    sink, so no repo file is written; FD-DUP / FD-CLOSE — fd-table only, no
    write target exists; DANGLING — the target is not visible in this segment,
    so where it lands cannot be proven.

    WHY the raw segment rather than shlex tokens: an operator is an operator
    only in a TOKEN position. shlex erases quoting, so a quoted `&>` ARGUMENT
    reads as an operator; and shlex glues an operator to the word before it, so
    `x>path` reads as one opaque token while bash writes the file.

    Of bash's redirection families only `>`-forms and `<>` can write — `<`,
    `<<`, `<<<` and `<&` are reads. `>|` is one of them: the bar belongs to the
    operator, so the word after it is a path like any other.
    """
    i, n, quote = 0, len(segment), ""
    while i < n:
        c = segment[i]
        if quote:
            quote = "" if c == quote else quote
            i += 1
            continue
        if c in "'\"":
            quote = c
            i += 1
            continue
        if c == "\\":
            i += 2
            continue
        # Lookahead by TUPLE membership, never substring: the slice is empty at
        # end of segment and an empty string is `in` every string, so the
        # substring form matched nothing-at-all, walked the index past the end
        # and crashed the gate whose job is to refuse.
        if c == "<":
            nxt = segment[i + 1:i + 2]
            if nxt != ">":
                i += 2 if nxt in ("<", "&") else 1
                continue
            i += 2
        elif c == ">":
            nxt = segment[i + 1:i + 2]
            i += 2 if nxt in (">", "&", "|") else 1
        else:
            i += 1
            continue
        fd_form = segment[i - 1] == "&"
        while i < n and segment[i] in " \t":
            i += 1
        target = ""
        while i < n and segment[i] not in WORD_END:
            if segment[i] in "'\"":
                q, i = segment[i], i + 1
                while i < n and segment[i] != q:
                    target += segment[i]
                    i += 1
            elif segment[i] == "\\":
                target += segment[i + 1:i + 2]
                i += 1
            else:
                target += segment[i]
            i += 1
        # A substitution names the file no more provably than a missing word
        # does — both leave the landing place undecidable, so they share one
        # verdict.
        if not target or _opaque(target):
            yield ("DANGLING", "")
        elif fd_form and target == "-":
            yield ("FD-CLOSE", "")
        elif fd_form and target.rstrip("-").isdigit():
            # `n>&m` duplicates and `n>&m-` moves; neither names a path.
            yield ("FD-DUP", "")
        else:
            yield ("DEVICE" if target in DEVICES else "FILE", target)


def _in_repo(path: str) -> bool:
    """True if `path` resolves inside REPO_ROOT.

    Ancestry is decided on RESOLVED path COMPONENTS, so a prefix sibling and a
    link that leaves the root both fail the test, and a link INTO the root
    passes it.

    ONE resolved target, at parse time: a segment that changes directory first
    is `_placeable`'s question, not this one.

    EVERY argument is a PATH here — flagness is positional and belongs to the
    caller. In redirection position bash has no flags at all, so `> -x` writes a
    file named `-x`; in argument position the caller drops dash-words before
    asking.
    """
    p = path.strip().strip("'\"")
    if not p:
        return True
    root = Path(os.path.realpath(REPO_ROOT))
    target = Path(os.path.realpath(p if os.path.isabs(p) else REPO_ROOT / p))
    return target == root or root in target.parents


# Commands that move the shell's cwd. `_in_repo` places a relative target
# against REPO_ROOT, which IS the shell's base only until one of these runs.
DIR_CHANGERS = frozenset({"cd", "pushd", "popd", "chdir"})


def _placeable(target: str, dir_changed: bool) -> bool:
    """False when argv alone cannot say where a target lands.

    A relative path is placeable only while the shell still stands at
    REPO_ROOT. Past a directory change the gate's base and the shell's differ,
    and resolving against REPO_ROOT would read a repo write as landing outside
    it — a fail-open answer. So the gate refuses rather than answering against a
    root it cannot show is the shell's.
    """
    if not dir_changed:
        return True
    p = target.strip().strip("'\"")
    return not p or os.path.isabs(p)


def write_segment_verdict(tokens, segment: str,
                          dir_changed: bool = False) -> str | None:
    """Deny reason for a shell write into the repo, or None if allowed.

    No command allowlist: subagents legitimately run any toolchain, and refusing
    them by NAME is the boundary HYLLA.md §1 rules out. What is refused is a
    WRITE whose target lands in the repo, whatever command makes it.

    A segment may run SEVERAL commands — a compound construct is not a
    separator, so `then tee <path>` survives `split_segments` intact and every
    command word in it must be judged, not just the first. Shared with the git
    arm through `command_word_indices`: one rule, one implementation.

    Tokens are NOT paren-re-split here, unlike the git arm. shlex has already
    dropped the quotes, so `rg 'fn foo()'` is indistinguishable from a real
    subshell.
    """
    # Redirections first, and once for the whole segment: a redirection belongs
    # to the segment's text, not to any one command word.
    #
    # A segment that is ONLY a redirection is DECIDED HERE, by its target alone.
    # Bash truncates the file and runs nothing, so there is no command word to
    # ask about — and a command word never decided a redirection's verdict
    # anyway.
    for kind, target in _redirections(segment):
        if kind in ("FD-DUP", "FD-CLOSE", "DEVICE"):
            continue  # no repo file is written
        # DANGLING: no target word follows the operator (`printf x 3>`,
        # `printf x > ;`), so where it lands is unprovable and the gate FAILS
        # CLOSED.
        if (kind == "DANGLING" or not _placeable(target, dir_changed)
                or _in_repo(target)):
            return MECHANISM_DENY

    for i in command_word_indices(tokens):
        if i is None:
            return UNNAMEABLE_CMD_DENY
        reason = _write_command_verdict(tokens, i, dir_changed)
        if reason:
            return reason
    return None


def _write_command_verdict(tokens, i: int, dir_changed: bool) -> str | None:
    """Deny reason for the single command word at `i`, or None."""
    cmd = os.path.basename(tokens[i])
    # A paren ENDS the simple command, so words past it are not this command's
    # arguments — `(tee /tmp/x)` offered `)` as a second write target and
    # refused an out-of-repo write for a path that is not one. Nothing hides
    # behind the cut: the shell is at a command position after a paren, so
    # `command_word_indices` yields whatever follows in its own right.
    args = tokens[i + 1:]
    for k, t in enumerate(args):
        if t in CMD_POS_PUNCT:
            args = args[:k]
            break

    in_place, edited = _inplace_scan(cmd, args)[:2]
    # No operand means the edited path is not visible in argv — a glob or a
    # variable — so containment is unprovable and the gate FAILS CLOSED.
    if in_place and (not edited
                     or any(_opaque(t) or not _placeable(t, dir_changed)
                            or _in_repo(t) for t in edited)):
        return MECHANISM_DENY

    targets, unprovable = _argv_write_targets(cmd, args)
    if unprovable:
        return MECHANISM_DENY
    spec = MUTATING_CMDS.get(cmd)
    if spec:
        mutated = [a for a in args if a == "-" or not a.startswith("-")]
        if spec == "LAST" and cmd not in REMOVES_SOURCE:
            mutated = mutated[-1:]
        targets += mutated
    for t in targets:
        # An expanded target is no more provable than an absent one, and
        # `tee $(echo /x)` left this loop with zero targets to judge.
        if _opaque(t) or not _placeable(t, dir_changed) or _in_repo(t):
            return MECHANISM_DENY
    return None


def deny(reason: str) -> int:
    print(json.dumps({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }}))
    return 0


def split_tokens(segment: str):
    # shlex-lite: good enough to find the command word + subcommand.
    try:
        import shlex
        return shlex.split(segment, posix=True)
    except ValueError:
        return None  # unparseable → caller denies if it mentions git


class _Wrapper(NamedTuple):
    """One transparent launcher's option grammar.

    `values`/`long_values` are the options whose VALUE is a separate word. Which
    is the whole point: a wrapper is transparent only where the gate can say
    which words are options, which are option VALUES, and which is the command.
    Skipping every `-*` word instead made a flag's value the command word, so
    `timeout -s cat 5 git notes list` resolved to `cat` and the git that
    followed was never in command position again.

    `operand` is the ONE positional word a wrapper consumes before the command,
    and it must MATCH — a wrapper whose operand does not look like its own
    grammar is running something this gate cannot name.
    """
    flags: str
    values: str
    long_flags: frozenset
    long_values: frozenset
    operand: object = None


_DURATION = re.compile(r"^\d+(?:\.\d+)?[smhd]?$")

# ALLOWLIST, because an option nobody anticipated must SHRINK authority. An
# unmodelled option is UNPROVABLE, so the chain resolves to no command word and
# the segment is refused rather
# than resolved to whichever word happened to land in that slot.
WRAPPER_GRAMMARS = {
    "command": _Wrapper("pvV", "", frozenset(), frozenset()),
    "builtin": _Wrapper("", "", frozenset(), frozenset()),
    "exec": _Wrapper("cl", "a", frozenset(), frozenset()),
    "nohup": _Wrapper("", "", frozenset(), frozenset()),
    "time": _Wrapper("p", "", frozenset({"--portability"}), frozenset()),
    "env": _Wrapper("iv0", "uC",
                    frozenset({"--ignore-environment", "--null", "--debug"}),
                    frozenset({"--unset", "--chdir"})),
    "nice": _Wrapper("0123456789", "n", frozenset(),
                     frozenset({"--adjustment"})),
    "ionice": _Wrapper("t", "cnpPu", frozenset({"--ignore"}),
                       frozenset({"--class", "--classdata", "--pid",
                                  "--pgid", "--uid"})),
    "stdbuf": _Wrapper("", "ioe", frozenset(),
                       frozenset({"--input", "--output", "--error"})),
    "setsid": _Wrapper("cfw", "", frozenset({"--ctty", "--fork", "--wait"}),
                       frozenset()),
    "timeout": _Wrapper("fpv", "sk",
                        frozenset({"--foreground", "--preserve-status",
                                   "--verbose"}),
                        frozenset({"--signal", "--kill-after"}), _DURATION),
}

# Launchers that are NOT transparent, whatever their options say.
# `xargs` takes its trailing arguments from STDIN, so `echo notes list | xargs
# git` runs `git notes list` while argv holds a bare `git` the git rule reads as
# harmless. `sudo`/`doas` run under another identity and their `-e`/`-i`/`-s`
# forms replace the program outright. Neither can be resolved from argv, and a
# command word that cannot be determined is refused, never guessed.
REFUSED_WRAPPERS = frozenset({"xargs", "sudo", "doas"})

UNNAMEABLE_CMD_DENY = (
    "the command this segment would run cannot be determined, so it is denied: "
    "a launcher option this gate does not model, a launcher (`xargs`, `sudo`, "
    "`doas`) whose command comes from stdin or another identity, or an "
    "expansion standing in command position — a parameter, a brace list, a "
    "glob — that only the shell resolves. An unprovable command word is "
    "refused rather than guessed. Spell the program name out and run it "
    "directly. Report BLOCKED to the orchestrator if it cannot be."
)

# Same class as UNNAMEABLE_CMD_DENY — a word that cannot be determined — but it
# names the substitution, because the fix is to spell the word out rather than
# to drop a launcher.
SUBST_DENY = (
    "a command substitution stands where this segment's authority is decided, "
    "so what would run cannot be determined and it is denied. The substitution "
    "itself is judged on its own merits; it is the OUTER command that is "
    "unprovable. Spell the expanded word out literally. Report BLOCKED to the "
    "orchestrator if it cannot be."
)


def _skip_wrapper(tokens, i: int):
    """Index past the wrapper at `i` — its options, their values, its operand —
    or None when the grammar does not cover what is there."""
    g = WRAPPER_GRAMMARS[os.path.basename(tokens[i])]
    i += 1
    n = len(tokens)
    while i < n:
        t = tokens[i]
        if ENV_ASSIGN.match(t):
            i += 1
            continue
        if not t.startswith("-") or t == "-":
            break
        if t == "--":
            i += 1
            break
        if t.startswith("--"):
            name, eq, _ = t.partition("=")
            if name in g.long_values:
                i += 1 if eq else 2
                continue
            if name in g.long_flags:
                i += 1
                continue
            return None
        # A short option's value is the rest of its token, or the next word when
        # the option is the token's last character — the getopt rule.
        step = 1
        for k, ch in enumerate(t[1:], 1):
            if ch in g.values:
                step = 2 if k == len(t) - 1 else 1
                break
            if ch not in g.flags:
                return None
        i += step
    if g.operand is not None:
        if i >= n or not g.operand.match(tokens[i]):
            return None
        i += 1
    return i


# Words the shell parser consumes itself instead of executing. Closed by the
# LANGUAGE, not by policy: `then` has one spelling and no shell mints a new
# reserved word, which is what separates this from the name denylists HYLLA.md
# §1 rules out — those fail because their complement (`python3.13`, `perl5.34`)
# is open. It is honoured only in COMMAND position, exactly as the shell
# honours it, so `grep -r git .` keeps `git` an argument.
#
# PARTITIONED BY WHAT MAY FOLLOW, because the four classes are read differently
# and a keyword judged by the wrong class either hides a command or invents one.
# SHELL_KEYWORDS is DERIVED from the partition, so a reserved word added later
# lands in exactly one class by construction and cannot join the set unclassed.

# A command may follow, so the parser stays in reserved-word position.
KEYWORDS_BEFORE_COMMAND = frozenset({
    "!", "{", "do", "elif", "else", "if", "then", "until", "while",
})
# A NAME, then a COMPOUND COMMAND. THE BYPASS LIVED HERE: the name is not a
# command word, but it was yielded as one, which CLOSED command position — and
# nothing reopens it, since a keyword is a keyword only in reserved-word
# position and `{` is not punctuation. So `function f { tee HYLLA.md; }` walked
# past its own body while the paren spelling was refused by the word-splitter.
KEYWORDS_NAME_THEN_COMMAND = frozenset({"coproc", "function"})
# A NAME or a WORD LIST, never a command — a loop variable and a case pattern
# stand here, so treating one as a command position invents a command word out
# of data and refuses ordinary work.
KEYWORDS_BEFORE_WORDS = frozenset({"[[", "case", "for", "in", "select"})
# Terminators. They close a construct; what follows is a separator, which
# `split_segments` already ends the segment on.
KEYWORDS_AFTER_COMMAND = frozenset({"]]", "}", "done", "esac", "fi"})
SHELL_KEYWORDS = (KEYWORDS_BEFORE_COMMAND | KEYWORDS_NAME_THEN_COMMAND
                  | KEYWORDS_BEFORE_WORDS | KEYWORDS_AFTER_COMMAND)
# What a NAME_THEN_COMMAND head's body opens with. `coproc`'s name is OPTIONAL,
# so the body decides whether a name stands there at all: without this test
# `coproc tee HYLLA.md` would have its command word swallowed as a name.
COMPOUND_OPENERS = frozenset({"(", "{"})
# Metacharacters, so they break a word wherever they stand and open a command
# position even mid-token: `f()` is three tokens to the shell and one to shlex.
CMD_POS_PUNCT = frozenset({"(", ")"})


def _word_break(tokens):
    """Re-split shlex tokens on the paren metacharacters shlex glues on.

    shlex splits on whitespace only, so `(git push)` arrived as the command word
    `(git` — a word no shell ever forms.

    Only the positions a shell ACCEPTS are broken: parens opening a token, parens
    closing one, and the `name()` definition suffix. An interior `(` is a bash
    syntax error (`echo \\$(x)`), so breaking there would invent a construct that
    never runs and deny inert text — which teaches agents to route around the
    gate rather than report BLOCKED.
    """
    out = []
    for t in tokens:
        head = len(t) - len(t.lstrip("("))
        body = t[head:]
        tail = len(body) - len(body.rstrip(")"))
        body = body[:len(body) - tail]
        fn = bool(tail) and body.endswith("(")
        out += ["("] * head
        if fn:
            body = body[:-1]
        if body:
            out.append(body)
        if fn:
            out.append("(")
        out += [")"] * tail
    return out


def _has_unquoted_paren(text: str) -> bool:
    """True when a `(` or `)` in `text` reaches the shell as a METACHARACTER.

    `split_segments` cuts on `; | & && || newline` and NOTHING else, so a paren
    — subshell open or close, case-arm terminator, function-definition suffix —
    never ends a segment and the command word behind it hides inside one. The
    fix is to re-split the tokens, which is what the git arm has always done;
    what stopped the write arm doing it is that shlex drops the quotes, leaving
    `rg 'fn foo()'` indistinguishable from a subshell and denying an ordinary
    read.

    The RAW segment still carries the quoting, so asking it — rather than the
    tokens — separates the two: only an unquoted paren opens a command position,
    and a quoted or backslash-escaped one stays the data it is.
    """
    quote, i, n = "", 0, len(text)
    while i < n:
        c = text[i]
        if quote:
            if c == "\\" and quote == '"':
                i += 2
                continue
            quote = "" if c == quote else quote
            i += 1
        elif c == "\\":
            i += 2
        elif c in "'\"":
            quote, i = c, i + 1
        elif c in "()":
            return True
        else:
            i += 1
    return False


def command_word_indices(tokens):
    """Every index the shell will read as a command word, in order.

    A segment holds ONE command word only when it holds no compound construct.
    `then`, `do`, `{` and `(` are grammar the parser eats, and the command
    follows them — so reading index zero and stopping missed an ordinary loop
    over branches as readily as a deliberate evasion.

    Tracking the POSITION rather than skipping named prefixes is what makes an
    unenumerated nesting resolve: a subshell inside a loop body, a brace group
    after `&&`, a function body, all reduce to the same question of whether the
    parser is currently expecting a command.

    ONLY punctuation reopens a CLOSED position, and that is the shell's own
    rule rather than a gap: a reserved word is reserved in command position and
    is an ordinary argument anywhere else, so `echo do git push` runs echo.
    Reopening on a keyword here refuses that, and a gate that refuses ordinary
    work is routed around. Position is reopened where the SHELL reopens it —
    past a NAME_THEN_COMMAND head, whose name never closed it in the first
    place — and CLOSED past a head whose class takes data, whose next word the
    shell never executes.

    Separators need no entry: `split_segments` cuts on `;`, `&&`, `||`, `&`,
    `|` and newline, so each starts a fresh segment with position already open.
    """
    i, n, at_cmd = 0, len(tokens), True
    while i < n:
        if not at_cmd:
            at_cmd = tokens[i] in CMD_POS_PUNCT
            i += 1
            continue
        k = _effective_cmd_index(tokens[i:])
        if k is None:
            # Yielded, not raised: the caller owns the deny message, and a
            # silent `return` here would read as "no command word — nothing to
            # judge", which is the failure this arm exists to end.
            yield None
            return
        k += i
        if k >= n:
            return
        if tokens[k] in CMD_POS_PUNCT or tokens[k] in SHELL_KEYWORDS:
            i = k + 1
            # WHICH class the head belongs to decides what follows it, so the
            # partition is CONSULTED rather than the spellings enumerated.
            if tokens[k] in KEYWORDS_BEFORE_WORDS:
                # A name, a pattern or a word list stands here — never a
                # command. Left open, the next DATA word was yielded as a
                # command word and `for git in a b` refused as a git write.
                # A body reopens through its own punctuation or its own
                # segment, so nothing executable stops being judged.
                at_cmd = False
            elif (tokens[k] in KEYWORDS_NAME_THEN_COMMAND
                    and tokens[k + 2:k + 3] and tokens[k + 2] in COMPOUND_OPENERS):
                # The head's NAME is data, so it is consumed WITH the head and
                # command position survives into the body. Read from the body's
                # opener rather than from the head's spelling: an optional name
                # is present only when a compound command follows it.
                i = k + 2
            continue
        yield k
        i, at_cmd = k + 1, False


# A brace LIST — the only brace form that mints a different word. A lone brace
# is the grouping keyword, and denying it would refuse `{ git status; }`.
_BRACE_LIST = re.compile(r"\{[^{}]*(?:,|\.\.)[^{}]*\}")


def _unrenderable(word: str) -> bool:
    """True when the shell will run a program this word does not name.

    Not a spelling denylist: the question is whether ANY expansion survives
    tokenizing in command position, and every survivor is undecidable for the
    same reason — `$X`, `{git,push}` and `gi*` each resolve to a program argv
    does not carry. `$'...'` is decoded before this is asked, so the decidable
    half of the class resolves rather than denying.

    Scoped to the command WORD. Ordinary commands carry `$` in their arguments
    all day, and refusing `echo $HOME` would teach route-around while proving
    nothing about authority.

    `[` is the test builtin and `[[` its keyword, so neither is a glob here.
    """
    if word in SHELL_KEYWORDS or word in CMD_POS_PUNCT:
        return False
    if "$" in word or "*" in word or "?" in word:
        return True
    if "[" in word and word != "[":
        return True
    return bool(_BRACE_LIST.search(word))


def _effective_cmd_index(tokens):
    """First index the shell reads as the command — past VAR=val and every
    launcher — or None when no word can be shown to be it.

    None is a VERDICT, not a miss: callers deny. Returning an index regardless
    is what put an option's value in command position.
    """
    i = 0
    while i < len(tokens):
        if ENV_ASSIGN.match(tokens[i]):
            i += 1
            continue
        # A redirection may STAND BEFORE the command it belongs to, so the
        # operator is not the command word: `<<< "cmd" bash` runs bash, and an
        # operator in that position names no program at all.
        span = _redirection_span(tokens, i)
        if span is not None:
            i = span
            continue
        name = os.path.basename(tokens[i])
        if name in REFUSED_WRAPPERS:
            return None
        if name in WRAPPER_GRAMMARS:
            i = _skip_wrapper(tokens, i)
            if i is None:
                return None
            continue
        break
    # A substitution in command position IS the command: `$(echo git) push`
    # runs git. Nothing can name that word, so it joins the launchers above
    # rather than resolving to the opaque marker and reading as an unknown but
    # harmless binary.
    if i < len(tokens) and (_opaque(tokens[i]) or _unrenderable(tokens[i])):
        return None
    return i


def _gh_api_verdict(args) -> str | None:
    """Deny reason for a `gh api` call, or None when it is provably a read.

    A body flag makes the request a POST with no method token anywhere, so a
    method-only predicate allowed the plainest mutation gh accepts. An explicit
    GET or HEAD overrides that — those send the fields as query parameters.

    GraphQL is refused whole: the endpoint is POST-only, and telling a query
    from a mutation means parsing another language out of a flag value.
    """
    method, body, i = None, False, 0
    while i < len(args):
        a = args[i]
        if a in ("-X", "--method"):
            if i + 1 >= len(args):
                return "gh api (method flag with no value)"
            method, i = args[i + 1], i + 2
            continue
        if a.startswith("--method="):
            method = a.split("=", 1)[1]
        elif a.startswith("-X"):
            method = a[2:]
        elif a.startswith(GH_API_LONG_BODY_FLAGS):
            body = True
        elif not a.startswith("--") and a.startswith(("-f", "-F")):
            body = True
        elif a == "graphql":
            return "gh api graphql"
        i += 1
    if method is not None:
        if method.upper() in GH_API_READ_METHODS:
            return None
        return f"gh api -X {method}"
    return "gh api (a body flag POSTs by default)" if body else None


def _gh_verdict(args) -> str | None:
    """Deny reason for one `gh` invocation, or None when it only reads.

    Bare `gh` prints help. Two words are read because gh's authority lives in
    the topic AND its verb — `pr view` and `pr merge` share a topic.
    """
    words, i = [], 0
    while i < len(args) and len(words) < 2:
        a = args[i]
        if a in GH_VALUE_FLAGS:
            i += 2
            continue
        if a.startswith("-"):
            i += 1
            continue
        words.append(a)
        i += 1
    if not words:
        return None
    spell = words[0]
    if spell == "api":
        spell = _gh_api_verdict(args)
        if spell is None:
            return None
    elif spell in GH_READONLY_TOPICS:
        return None
    else:
        verbs = GH_READONLY_VERBS.get(spell)
        if verbs and len(words) > 1 and words[1] in verbs:
            return None
        spell = "gh " + " ".join(words)
    return (f"read-only gh for subagents: `{spell}` is not a read-only "
            "spelling, and an unrecognised one denies. Allowed: pr/issue/run/"
            "workflow/release/gist view|list, repo view, search, gh status, "
            "and a `gh api` GET carrying no field or input flag. Do NOT work "
            "around; report BLOCKED to the orchestrator with what you needed.")


def git_segment_verdict(tokens) -> str | None:
    """Return a deny reason for one command segment, or None if allowed.

    A segment may run SEVERAL commands — a compound construct is not a
    separator, so it survives `split_segments` intact and every command word in
    it must be judged, not just the first.
    """
    tokens = _word_break(tokens)
    for i in command_word_indices(tokens):
        if i is None:
            return UNNAMEABLE_CMD_DENY
        reason = _git_command_verdict(tokens, i)
        if reason:
            return reason
    return None


def _git_command_verdict(tokens, i: int) -> str | None:
    """Deny reason for the single command word at `i`, or None."""
    cmd = os.path.basename(tokens[i])
    if cmd == "gh":
        args = tokens[i + 1:]
        # The WHOLE tail decides: a masked word may be the subcommand, the
        # method, or a body flag that turns the request into a POST. Coarser
        # than the git arm below, because the predicate it guards is coarser.
        if _opaque(" ".join(args)):
            return SUBST_DENY
        return _gh_verdict(args)
    if cmd != "git":
        return None
    # skip git global flags
    j = i + 1
    while j < len(tokens):
        t = tokens[j]
        if t in GIT_FLAG_WITH_ARG:
            j += 2
            continue
        if t.startswith("--") and "=" in t:
            j += 1
            continue
        if t.startswith("-") and t not in ("--",):
            j += 1
            continue
        break
    if j >= len(tokens):
        return None  # bare `git` — harmless
    sub = tokens[j]
    rest = " ".join(tokens[j + 1:])
    # The subcommand IS the authority decision, so a substitution standing in
    # its place leaves nothing to decide on.
    if _opaque(sub):
        return SUBST_DENY
    if sub in GIT_READONLY:
        return None
    # A read-only subcommand stays read-only whatever its arguments expand to,
    # which is why this is asked only past that gate: `git log --grep $(x)` is
    # a read and denying it would teach route-around. A CONDITIONAL subcommand
    # is the opposite — its arguments are what make it read-only.
    if _opaque(rest):
        return SUBST_DENY
    cond = GIT_CONDITIONAL.get(sub)
    if cond and cond.match(rest):
        return None
    return (f"read-only git for subagents: `git {sub}` is orchestrator-only "
            "(CLAUDE.md hard rule). Allowed: diff/status/log/show/blame/"
            "grep/rev-parse/ls-files/branch --list/worktree list/stash list/"
            "config --get. Do NOT work around; report BLOCKED to the "
            "orchestrator with what you needed.")


# `${parameter@operator}` transforms. The operator is one char before the `}`.
# The closed, documented bash set — ranged, not sampled, because unlike the Rust
# attribute grammar it is FINITE:
#   U u L  case fold        Q  shell-quote        E  ANSI-C backslash escapes
#   A      assignment form  K k array key/value   a  attribute flags
#   P      PROMPT expansion
# Only `P` re-parses the VALUE as a prompt, and prompt expansion runs command
# substitution — so a value holding `$(cmd)` or a backtick EXECUTES when expanded
# this way, while the same bytes are inert stored, read with a plain `$var`, or
# put through any other operator (each transforms bytes without re-parsing them
# as a command). So `P` is the whole re-evaluating class and the rest are left
# alone. Verified against bash 5.3: `@E` expands `\n`/`\xNN` but NOT `$()`.
_PARAM_TRANSFORM_OPS = frozenset("UuLQEPAKka")
_REEVALUATING_PARAM_OPS = frozenset("P")


def _reevaluating_param_ops(command: str) -> set:
    """Operator chars of every `${…@op}` transform that RE-EVALUATES its value,
    reading EXPANDING context only.

    Single quotes suppress the expansion, so an op inside them is inert text left
    alone — denying it would breach the storage-is-inert rule and teach agents to
    route around the gate. A backslash escapes the `$`. Double quotes suppress
    NEITHER. Brace depth is counted so a nested `${…@P}` is seen on its own `}`
    rather than skipped whole with the outer expansion.

    Reports only the re-evaluating operators: a plain `$var`, a `${var}`, or a
    byte-transform op is not a carrier and is never flagged.
    """
    found, i, n, sq, dq, depth = set(), 0, len(command), False, False, 0
    while i < n:
        c = command[i]
        if c == "\\" and not sq:
            i += 2
        elif c == "'" and not dq:
            sq = not sq
            i += 1
        elif c == '"' and not sq:
            dq = not dq
            i += 1
        elif not sq and command[i:i + 2] == "${":
            depth += 1
            i += 2
        elif not sq and c == "}" and depth:
            if i >= 2 and command[i - 2] == "@":
                op = command[i - 1]
                if op in _REEVALUATING_PARAM_OPS:
                    found.add(op)
            depth -= 1
            i += 1
        else:
            i += 1
    return found


# Names its own cause and carries the remedy: a refusal an agent cannot act on is
# the one it routes around. States the LIMIT where the claim is made — this rules
# on the `@P` OPERATOR only. It does NOT track variable VALUES, so it cannot tell
# an inert `@P` from a live one and refuses every one; and it does not cover
# re-evaluation reached another way — `eval`, `source`, a here-doc fed to a shell
# — which their own arms judge.
PROMPT_EXPANSION_DENY = (
    "a `${var@P}` prompt expansion is denied: it re-parses the variable's value "
    "as a prompt, and prompt expansion runs command substitution — so text the "
    "gate read as an inert stored `$(...)` or backtick EXECUTES when expanded "
    "this way, and what it runs cannot be seen here. The other `@` transforms "
    "(@Q @E @U @u @L @A @K @k @a) do not re-parse the value and are allowed; "
    "this rule reasons about the OPERATOR, not the variable's value, so it "
    "cannot tell an inert @P from a live one and refuses all of them, and it "
    "does not cover re-evaluation reached through eval/source/a here-doc, which "
    "their own arms judge. Spell the command inline (`bash -c '<command>'`) so "
    "it is judged, or use the Edit/Write tool. Report BLOCKED to the "
    "orchestrator if neither can express what you need."
)


def command_verdict(command: str, depth: int = 0,
                    dir_changed: bool = False) -> str | None:
    """Deny reason for a whole command string, or None — recursing into shell payloads.

    `dir_changed` is carried FORWARD across segments because that is where a
    directory change acts: `cd x` and the write that follows it are separated by
    `&&`, so no single segment can see both.
    """
    command, substitutions = _mask_substitutions(_prerender(command))
    # A re-evaluating prompt expansion runs a command the mask never saw — the
    # value lives in an assignment masking left as inert text. `${…}` survives
    # the mask (only `$(…)` and backticks are replaced), and a `@P` inside a
    # `$(…)` body reaches this check when that body recurses below.
    if _reevaluating_param_ops(command):
        return PROMPT_EXPANSION_DENY
    # The bodies are asked SEPARATELY because `command` no longer holds them:
    # masking is what lets the outer segment stay honest.
    for body in substitutions:
        if depth >= MAX_SHELL_DEPTH:
            return (f"nested command substitution past depth "
                    f"{MAX_SHELL_DEPTH} — denied, because what it runs cannot "
                    "be shown permitted. Report BLOCKED to the orchestrator.")
        reason = command_verdict(body, depth + 1, False)
        if reason:
            return reason
    for segment in split_segments(command):
        segment = segment.strip()
        if not segment:
            continue
        tokens = split_tokens(segment)
        if tokens is None:
            if re.search(r"\b(git|gh)\b", segment):
                return ("unparseable shell segment mentioning git/gh — denied "
                        "(read-only git for subagents). Simplify the command.")
            # Fail CLOSED: a segment no tokenizer resolves cannot be shown to
            # write no repo file.
            return MECHANISM_DENY
        # A paren is the ONE command-position opener `split_segments` cannot
        # see, so it is re-split here — once, for every arm plus `_changes_dir`,
        # since a subshell hides a directory change as readily as a write.
        if _has_unquoted_paren(segment):
            tokens = _word_break(tokens)
        reason = git_segment_verdict(tokens)
        if reason:
            return reason
        reason = write_segment_verdict(tokens, segment, dir_changed)
        if reason:
            return reason
        payloads, closed_script = _carrier_payloads(tokens)
        for payload in payloads:
            if depth >= MAX_SHELL_DEPTH:
                return (f"nested shell payload past depth {MAX_SHELL_DEPTH} — "
                        "denied, because what it runs cannot be shown "
                        "permitted. Report BLOCKED to the orchestrator.")
            reason = command_verdict(payload, depth + 1, dir_changed)
            if reason:
                return reason
        # After the payloads: a readable one names an actionable cause, and this
        # answers only where nothing was readable.
        if closed_script:
            return CLOSED_SCRIPT_DENY
        # AFTER the segment is judged: a cd binds what FOLLOWS it, and asking
        # first would refuse the very segment that names its own base.
        dir_changed = dir_changed or _changes_dir(tokens)
    return None


def _changes_dir(tokens) -> bool:
    """True if any command word in this segment moves the shell's cwd."""
    return any(i is not None and os.path.basename(tokens[i]) in DIR_CHANGERS
               for i in command_word_indices(tokens))


def _unidentified(detail: str) -> str:
    """Deny reason for stdin that resolves to no actor at all.

    A payload the gate cannot read is not the main session presenting valid
    credentials, so it cannot claim the pass-through the main session gets. The
    detail names the read failure, or the caller goes hunting a command rule it
    never broke.
    """
    return ("the subagent gate could not identify the caller: " + detail
            + " — denied. A payload the gate cannot read carries no identity, "
            "so it cannot be shown to be the main session. Report BLOCKED to "
            "the orchestrator.")


def main() -> int:
    # The handler below decides on these, so they must be bound whatever
    # raises: an unbound local would escape main() as a traceback instead of a
    # verdict.
    subagent = False
    cwd = ""
    try:
        try:
            cwd = os.getcwd()
        except OSError:
            # A vanished process cwd must not preempt identity resolution — the
            # handler can only fail closed for a caller it can identify.
            cwd = ""
        # Bytes, decoded strictly here: the text layer's error handler follows the
        # locale (surrogateescape under C/POSIX), so a text read lets an
        # undecodable byte through on some hosts and not on others.
        try:
            raw = sys.stdin.buffer.read().decode("utf-8")
        except UnicodeDecodeError as exc:
            return deny(_unidentified(f"stdin did not decode as UTF-8: {exc}"))
        if not raw.strip():
            return deny(_unidentified(
                "stdin carried no payload: it was empty or whitespace only"))
        try:
            hook_input = json.loads(raw)
        except ValueError as exc:
            return deny(_unidentified(f"stdin is not valid JSON: {exc}"))
        if not isinstance(hook_input, dict):
            return deny(_unidentified(
                "stdin is valid JSON but not an object: "
                f"{type(hook_input).__name__}"))
        # Where the error log lands. Not an authority: the boundary answers to
        # REPO_ROOT.
        cwd = hook_input.get("cwd") or cwd
        if hook_input.get("hook_event_name") != "PreToolUse":
            return 0
        tool_name = str(hook_input.get("tool_name") or "")
        if tool_name != "Bash":
            return 0
        # Subagent detection: agent_id/agent_type present ONLY for subagents.
        if not (hook_input.get("agent_id") or hook_input.get("agent_type")):
            return 0  # main session (orchestrator) — unrestricted
        # From here every exception is a subagent's, so the handler can fail
        # closed on it.
        subagent = True
        command = str((hook_input.get("tool_input") or {}).get("command", ""))
        if not command:
            return 0
        # EVERY command faces the verdict, whatever agent sent it. Which
        # program a string RUNS is not readable from the string: `g\it`,
        # `env -u X git` and `xargs git` all reach git and none of them spells
        # it where a word test can see it. So a cheap pre-test of the raw text
        # would decide authority on text the shell never executes.
        reason = command_verdict(command)
        return deny(reason) if reason else 0
    except Exception:
        detail = traceback.format_exc()
        logged = False
        try:
            lp = Path(cwd) / ".claude" / "hooks" / "subagent_gate_errors.log"
            lp.parent.mkdir(parents=True, exist_ok=True)
            with lp.open("a", encoding="utf-8") as f:
                f.write(detail + "\n")
            logged = True
        except Exception:
            pass
        where = (".claude/hooks/subagent_gate_errors.log" if logged
                 else "NOWHERE — the log write failed too")
        if subagent:
            # An error class the gate does not understand is not evidence the
            # command was permitted, and the reason carries the real error so
            # the escalation names the actual cause.
            return deny(f"the subagent gate failed internally, so this command "
                        f"cannot be shown permitted — denied. Real error: "
                        f"{detail.strip().splitlines()[-1]}. Full traceback: "
                        f"{where}. Report BLOCKED to the orchestrator.")
        # No actor is identified, so this payload cannot be shown to be the main
        # session and gets no pass-through: an exception class the gate does not
        # anticipate must not decide authority by escaping it.
        return deny(_unidentified(
            f"the gate raised before it could read an identity: "
            f"{detail.strip().splitlines()[-1]}. Full traceback: {where}"))


if __name__ == "__main__":
    sys.exit(main())
