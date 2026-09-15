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

Two questions, asked separately. REGION: which paths a write-confined persona
may touch (DL-211). MECHANISM: whether a repo file is written through the shell
at all — asked of EVERY other subagent, because a shell write leaves no
auditable tool call. Command execution, reads, and writes outside the repo are
untouched by the mechanism arm, so cargo/pnpm/node.py/rg stay usable.
Main-session calls (no agent_id) pass through untouched.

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
    so the fail-closed branch fires on prose. That refused a cascade record whose
    acceptance clause contained a semicolon, and the clause is the whole contract.

    Narrowing, not widening: a separator that cannot reach the shell as an
    operator was never an execution boundary. What a quoted separator CAN hide is
    a nested shell payload, which `_shell_c_payload` re-enters.

    The `|` of the clobber operator `>|` is likewise not a separator — it is the
    second half of one token. Cutting there deletes the redirection target, so
    the write reaches the confinement check with nothing to judge and is refused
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
    `diff <(git status) x` — a read the persona may run — unusable.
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


# ---------------------------------------------------------------- DL-211 ----
# Planner and QA personas hold no Write/Edit tool but DO hold Bash, so before
# this gate the absent tool was a RULE, not a boundary: the pdfcaps planner
# wrote all 11 node records through the shell. They legitimately need to write
# node records, so the boundary is a PATH one — writes are confined to
# docs/cascades/.
#
# NOT a verb denylist. HYLLA.md §1 records why deny-by-name is not a capability
# boundary, and a `>`/`tee` blocklist is exactly that. Two allowlists instead:
# every mutation must NAME its target and the target must be inside
# docs/cascades/, and the command word itself must be on CONFINED_TOOLS. An
# agent therefore cannot author a script that writes elsewhere — authoring it is
# itself a gated write, and running one is refused whatever it is called.
WRITE_CONFINED_AGENTS = frozenset({
    "cas_rs_plan", "cas_fe_plan",
    "cas_rs_qa_proof", "cas_rs_qa_falsification",
    "cas_fe_qa_proof", "cas_fe_qa_falsification",
})

# The file-writing TOOLS, as distinct from a shell write. A confined persona holding one of
# these may use it ONLY outside the repository — see the handler. Named here so the set is
# one list rather than a condition repeated at each call site.
FILE_WRITE_TOOLS = frozenset({"Write", "Edit", "NotebookEdit"})


def _under(p, root) -> bool:
    """True when `p` is inside `root`, decided on RESOLVED paths.

    A lexical compare is defeated by `..` and by a symlink pointing back into the tree, and
    both are spellings a confined persona controls.
    """
    try:
        return Path(os.path.realpath(str(p))) == Path(os.path.realpath(str(root))) or \
            Path(os.path.realpath(str(root))) in Path(os.path.realpath(str(p))).parents
    except OSError:
        return True  # unreadable target -> treat as inside, so the refusal is the safe answer

# The `cas_` personas that are deliberately NOT confined. Confinement is the
# DEFAULT for the `cas_` namespace, so a persona added later is gated until it
# is listed here rather than silently unrestricted. Scoped to the prefix: types
# outside it belong to the harness, not to us, and keep their own behaviour.
KNOWN_UNCONFINED_AGENTS = frozenset({
    "cas_rs_build", "cas_fe_build", "cas_audit", "cas_closeout",
    "cas_probe", "cas_research", "cas_retro",
})
WRITE_ROOT = "docs/cascades"
# Anchor for the write root. Taken from the hook's OWN location: the payload
# `cwd` is client-supplied, so it cannot be the authority for a boundary the
# client is being held to.
REPO_ROOT = Path(__file__).resolve().parents[2]

# The repo itself, as a root. Confining a persona to the WHOLE repo confines
# nothing, so this root cannot mean containment — it asks the other question:
# is the shell writing repo files at all. Empty because REPO_ROOT joined with
# no subpath IS the repo.
MECHANISM_ROOT = ""
# Answer to that question. Names the mechanism rather than the region, and
# offers no shell retry: a shorter shell write is still a shell write, and it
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
# ON THE MECHANISM ARM THIS WHOLE SET IS REFUSED ON A REPO PATH, deliberately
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
# The command words a write-confined persona may run. An ALLOWLIST because the
# complement cannot be enumerated: `python3.13` is not the string `python3`,
# `perl5.34` is not `perl`, and every version bump mints a new spelling that a
# name denylist has never heard of. Membership means the command's writes are
# visible in argv or in a redirection `_redirections` resolves, so `_confined`
# can decide them; anything unlisted — an interpreter under any spelling, a
# shell, an unknown binary — is refused whether or not it can write, because
# proving it cannot is the thing that is impossible.
#
# `awk` and `find` are absent deliberately: `print > file` and `-exec`/`-delete`
# put the write outside the argv positions this gate reads.
#
# RESIDUAL, not rounded up to confinement: `cargo` and `pnpm` run project code,
# so they are arbitrary execution. QA lenses re-run the gates, so refusing them
# makes those nodes unexecutable by the persona the node assigns them to — the
# same trade the validator exemption records.
CONFINED_TOOLS = frozenset({
    "cat", "head", "tail", "wc", "ls", "rg", "grep", "egrep", "fgrep",
    "diff", "cmp", "sort", "uniq", "cut", "tr", "nl", "column", "fold",
    "basename", "dirname", "realpath", "readlink", "stat", "file", "du",
    "df", "tree", "seq", "date", "pwd", "echo", "printf", "true", "false",
    "test", "jq", "yq", "shasum", "sha256sum", "md5sum", "od", "xxd",
    "strings", "sed", "which", "hexdump", "sleep",
    # git verbs are gated separately, by git_segment_verdict.
    "git", "gh",
    "graphify", "cargo", "rustc", "rustup", "pnpm",
    # Their targets are argv positions, path-checked below.
}) | frozenset(MUTATING_CMDS)
# `mv` REMOVES its source, so a source inside the repo is mutated however the
# destination reads. Consulted only where the question is whether the repo is
# mutated at all; where the question is where a WRITE LANDS, the destination
# stands alone.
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
    the same confinement question. Without them an allowlisted, read-only-looking
    command word writes wherever it likes.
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


# The ONE interpreter exemption. QA and planner nodes carry
# `check_nodes.py <cascade-dir>` in their own `validation_plan`, so a blanket
# python3 refusal made those nodes unexecutable BY THE PERSONA THE NODE ASSIGNS
# THEM TO — found by the T0 plan-QA proof lens, which reported BLOCKED rather
# than working around it. The validator only reads and prints.
#
# Narrow by construction: the script token must BE this exact path, `-c` is
# still refused (it is code, not a path), and no other `.py` may appear — so
# this cannot be widened into "python3 is allowed".
VALIDATOR = ".claude/skills/cascade/check_nodes.py"
# The ONLY write path for confined personas. Field-level by construction: a field
# its subcommands do not expose is unreachable, not merely forbidden. Stands in for
# the Hylla MCP + kanban surface; delete with its tool once Hylla writes nodes (RM25).
NODE_WRITER = ".claude/skills/cascade/node.py"
# Read-and-print, like the validator: renders a dispatch from a record's own bytes to stdout.
# Without it a persona cannot obtain the brief it was dispatched with, and the methodology's
# rendered-brief rule inverts — the orchestrator's typed prose becomes the only brief, which is
# the ungraded layer that rule exists to prevent.
RENDERER = ".claude/skills/cascade/brief.py"
# The suites of those two scripts, plus this gate's own. A QA lens whose
# `validation_plan` IS a suite cannot execute its own node without them.
#
# STRICTLY MORE authority than the validator exemption: these WRITE. Each
# builds its fixtures under its own mkdtemp root — nothing any of them creates
# lives in the repo — but none is read-and-print. The narrowing is an EXACT
# STRING match against the pinned spelling, so a planted copy, a link and every
# other spelling of the same file are outside it.
EXEMPT_SUITES = (
    ".claude/skills/cascade/check_nodes_test.py",
    ".claude/skills/cascade/node_test.py",
    ".claude/hooks/subagent_gate_test.py",
    ".claude/hooks/agent_audit_test.py",
    # LOWER authority than the four above, not more: pure in-process assertions over
    # `supervise`'s crate-conflict predicates, with no write vector of any kind. Absent the
    # pin, only the orchestrator can run it — the gate exempts every subagent from a suite it
    # cannot name, so a QA lens whose validation_plan is this file is denied its own oracle.
    ".claude/skills/cascade/supervise_test.py",
    # Same authority as the line above: in-process assertions over `advance`'s seal predicate.
    ".claude/skills/cascade/advance_test.py",
    # In-process assertions over role routing and the RunDir gate's write profiles.
    ".claude/skills/cascade/routing_test.py",
    ".claude/skills/cascade/rundir_gate_test.py",
    # Writes only under a TemporaryDirectory it creates and deletes.
    ".claude/skills/cascade/copies_test.py",
)
EXEMPT_SCRIPTS = (VALIDATOR, NODE_WRITER, RENDERER) + EXEMPT_SUITES
# The command's own directory, from the hook payload. Set in main(). Resolves
# the CANDIDATE only — it is where the shell will look — never the pinned set,
# which answers to REPO_ROOT.
REPO_CWD = ""


# From CPython's own option table, restricted to the options that leave the
# interpreter running THIS script and nothing else: warnings, bytecode, import
# path, buffering, verbosity. Everything else costs the exemption, including
# `-O` (drops asserts from the pinned script), `-x` (drops its first source
# line), and the value-taking `-W`/`-X` whose values this gate cannot read.
# No LONG option qualifies — `--help`, `--version` and `--help-all` all exit
# before the script runs.
PY_SAFE_OPTS = "bBdEIPqsSuv"


def _python_script_operand(args):
    """The path python will RUN, or None when it may run anything else.

    An ALLOWLIST because the complement is open. `-c`/`-m` replace the program,
    `-i` runs stdin AFTER the script and forces that even off a pipe, `--help`
    and `-V` never run it at all — and in every case the pinned path rides along
    as an inert operand that still satisfies the pinned equality. A denylist of
    the options known to do this fails OPEN on the next one; an allowlist of the
    options known to be inert fails closed on it. Spelling cannot be matched
    either: `-Bc` is `-c`, `-iB` is `-i`.

    Unknown option, long option, or misparse loses the operand and the caller
    denies, so the exemption can only ever shrink.
    """
    for a in args:
        if not a.startswith("-") or len(a) < 2:
            # A bare `-` is stdin: code arriving off a pipe, never a path.
            return None if a == "-" else a
        if a.startswith("--") or any(c not in PY_SAFE_OPTS for c in a[1:]):
            return None
    return None


def _is_validator_run(cmd: str, args) -> bool:
    """True only when python RUNS a pinned exempt script, matched AS A STRING.

    THE OPERAND IS NEVER RESOLVED. This gate judges a whole command string
    BEFORE the shell runs any of it, so every filesystem question asked of the
    operand is answered at a moment the persona picks and can move: a link onto
    the pinned file, a directory link repointed after the verdict, a `..` that
    a resolver collapses lexically past a component that does not exist yet and
    an `ln` in the same string then creates. The persona may legally write
    under docs/cascades/, so it supplies those components. A string comparison
    has no such moment in it, and `_string_mutates` refuses the exemption when
    the same string could create anything at all.

    A SUFFIX or BASENAME match is exploitable for the same reason — the persona
    can plant docs/cascades/z/.claude/skills/cascade/check_nodes.py — so the
    match is on the WHOLE operand.

    TWO SPELLINGS, both anchored to REPO_ROOT, which is the gate's OWN location:
    the payload cwd is client-supplied and cannot be the authority for the one
    file this grants arbitrary execution to. The physical absolute spelling is
    accepted from anywhere, so a persona outside the root keeps the exemption.
    The pinned relative spelling is accepted ONLY when the shell's cwd IS that
    root, because from any other directory that same string names whatever the
    persona planted under its own.

    A leading `./` is stripped: every shell reads it as the same word, and the
    exempt runs are spelled both ways. Everything else FAILS CLOSED — an
    interior `/./`, any `..`, a doubled or trailing separator, a link, a copy —
    because each names the pinned file only by asking something outside the
    string. The refusal says how to spell it, so nothing legitimate is stranded.

    A lone extra script stays refused even though it is only an argument to the
    pinned one, because nothing here can know what that script does with it.

    THE INTERPRETER IS ANCHORED THE SAME WAY, and it must be: a BASENAME match
    reads `docs/cascades/python3` as python, and that path is one the persona may
    legally write — so the pinned script rode along while the shell executed the
    persona's own file. `cmd` is therefore the word AS WRITTEN, and only a bare
    name qualifies, because a bare name is resolved by the shell through PATH,
    which is not a region this persona writes. Any spelling carrying a directory
    is undecidable here and fails closed; an assignment that could redirect PATH
    is refused by the caller.
    """
    if cmd not in ("python", "python3"):
        return False
    # VERBATIM, quote characters included. shlex has already removed every quote
    # the shell removes, so one surviving inside a token is a character of the
    # FILENAME — stripping it compared a string the shell will never open.
    if len([a for a in args if a.endswith(".py")]) != 1:
        return False
    script = _python_script_operand(args)
    if script is None:
        return False
    if script.startswith("./"):
        script = script[2:]
    # The ONE path this function consults the filesystem for, and it is the
    # gate's own: the pinned spellings must be PHYSICAL, or the operand could
    # match a spelling of the root that a link decides.
    root = os.path.realpath(REPO_ROOT)
    at_root = REPO_CWD.rstrip("/") == root
    return any(script == f"{root}/{s}" or (at_root and script == s)
               for s in EXEMPT_SCRIPTS)


# Narrow by construction: every other /dev entry stays a FILE and faces the
# confinement check, so a device write is refused rather than waved through.
DEVICES = frozenset({"/dev/null", "/dev/stdout", "/dev/stderr"})
# A redirection target word ends at whitespace or the next operator.
WORD_END = " \t\n<>|;&"


def _redirections(segment: str):
    """Yield (kind, target) for every write-capable redirection in a RAW segment.

    Kinds: FILE — a path the caller must confine; DEVICE — a standard-stream
    sink, so no repo file is written; FD-DUP / FD-CLOSE — fd-table only, no
    write target exists; DANGLING — the target is not visible in this segment,
    so confinement cannot be proven.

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
        # does — both leave confinement undecidable, so they share one verdict.
        if not target or _opaque(target):
            yield ("DANGLING", "")
        elif fd_form and target == "-":
            yield ("FD-CLOSE", "")
        elif fd_form and target.rstrip("-").isdigit():
            # `n>&m` duplicates and `n>&m-` moves; neither names a path.
            yield ("FD-DUP", "")
        else:
            yield ("DEVICE" if target in DEVICES else "FILE", target)


def _reaches_json(path: str) -> bool:
    """True if `path` OPENS a `.json` file, whatever it is spelled.

    The suffix is asked of the RESOLVED path, case-folded, because neither the
    literal nor its case is what decides which bytes get truncated. This volume
    is case-insensitive, so `.JSON` opens the `.json` file; and a symlink named
    without the suffix opens one through a name that never carries it.
    """
    p = path.strip().strip("'\"")
    if not p:
        return False
    real = os.path.realpath(p if os.path.isabs(p) else REPO_ROOT / p)
    return real.lower().endswith(".json")


def _confined(path: str, root: str = WRITE_ROOT) -> bool:
    """True if `path` resolves inside `root`.

    Node records are EXCLUDED even though they live under WRITE_ROOT: they are
    written only through NODE_WRITER, so field authority is structural rather
    than advisory. A shell that can rewrite the whole file can set any field.
    That rule is a property of the cascade root — node records exist nowhere
    else — so it is asked only of that root, never of an arbitrary one.

    Ancestry is decided on RESOLVED path COMPONENTS, so a prefix sibling and a
    link that leaves the root both fail the test.

    ONE resolved target, at parse time: this is not filesystem confinement, and
    a segment that changes directory first is a different problem (AF37).

    EVERY argument is a PATH here — flagness is positional and belongs to the
    caller. In redirection position bash has no flags at all, so `> -x` writes a
    file named `-x`; in argument position the caller drops dash-words before
    asking. A dash test inside this function cannot see position, so it can only
    wave through writes the caller already meant to confine.
    """
    p = path.strip().strip("'\"")
    if not p:
        return True
    if root == WRITE_ROOT and _reaches_json(p):
        return False
    root = Path(os.path.realpath(REPO_ROOT / root))
    target = Path(os.path.realpath(p if os.path.isabs(p) else REPO_ROOT / p))
    return target == root or root in target.parents


def _deny_write(target: str) -> str:
    """Name the ACTUAL reason. A node record inside WRITE_ROOT is denied for a
    different reason than a path outside it, and saying `outside` for an inside
    path sends the agent hunting a path bug it does not have."""
    if _reaches_json(target):
        return (f"direct write to a node record ('{target}') denied: records are "
                f"written ONLY through `python3 -B {NODE_WRITER}` so field "
                "authority is structural. Run it with --help for subcommands.")
    return (f"write outside {WRITE_ROOT}/ denied: '{target}'. Planner and QA "
            f"personas may write ONLY under {WRITE_ROOT}/ (DL-211).")


# Commands that move the shell's cwd. `_confined` places a relative target
# against REPO_ROOT, which IS the shell's base only until one of these runs.
DIR_CHANGERS = frozenset({"cd", "pushd", "popd", "chdir"})


def _placeable(target: str, dir_changed: bool) -> bool:
    """False when argv alone cannot say where a target lands.

    A relative path is placeable only while the shell still stands at
    REPO_ROOT. Past a directory change the gate's base and the shell's differ,
    and the SAME resolution that merely over-denies on the region arm (where
    outside-the-root means deny) under-denies on the mechanism arm (where
    inside-the-root means deny) — a fail-closed weakness inverted into a
    fail-open one. So the mechanism arm refuses rather than answering against a
    root it cannot show is the shell's.
    """
    if not dir_changed:
        return True
    p = target.strip().strip("'\"")
    return not p or os.path.isabs(p)


def write_segment_verdict(tokens, segment: str, root: str = WRITE_ROOT,
                          dir_changed: bool = False,
                          sibling_mutation: bool = True) -> str | None:
    """Deny reason for a write this persona may not make, or None if allowed.

    `root` selects the QUESTION, not merely the boundary. WRITE_ROOT asks
    whether a write stays inside the cascade root. MECHANISM_ROOT asks whether
    the shell writes repo files at all, so the verdict inverts and the command
    allowlist drops out: the personas that arm serves legitimately run any
    toolchain, and refusing them by NAME is the boundary HYLLA.md §1 rules out.

    A segment may run SEVERAL commands — a compound construct is not a
    separator, so `then tee <path>` survives `split_segments` intact and every
    command word in it must be judged, not just the first. Shared with the git
    arm through `command_word_indices`: one rule, one implementation.

    Tokens are NOT paren-re-split here, unlike the git arm. shlex has already
    dropped the quotes, so `rg 'fn foo()'` is indistinguishable from a real
    subshell — and this arm, which refuses an unrecognised command word, would
    turn that ambiguity into a refusal of an ordinary read.

    `sibling_mutation` belongs to the whole command string, which one segment
    cannot see, so it arrives from the caller — defaulting to the refusing
    value, since a caller that forgets it must not hand out the exemption.
    """
    mechanism = root == MECHANISM_ROOT

    # Redirections first, and once for the whole segment: a redirection belongs
    # to the segment's text, not to any one command word. An operator with no
    # target is refused for THAT reason.
    #
    # A segment that is ONLY a redirection is DECIDED HERE, by its target alone.
    # Bash truncates the file and runs nothing, so there is no command word to
    # ask about — and a command word never decided a redirection's verdict
    # anyway. The mechanism arm refuses any repo target; the confined arm
    # refuses a node record and anything outside the write root, and allows an
    # ordinary in-scope file. That is the TARGET half of the confined rule
    # alone: a segment carrying a command word must clear its allowlist as
    # well, so the two verdicts are not equal and this one is weaker.
    for kind, target in _redirections(segment):
        if kind in ("FD-DUP", "FD-CLOSE", "DEVICE"):
            continue  # no repo file is written
        if kind == "DANGLING":
            # No target word follows the operator (`printf x 3>`, `printf x > ;`).
            # Confinement is unprovable, so FAIL CLOSED — and say THAT, never the
            # confinement reason, or the two causes collapse into one.
            if mechanism:
                return MECHANISM_DENY
            return (f"redirection with no visible target — denied for "
                    f"planner/QA personas, whose writes must be provably "
                    f"confined to {WRITE_ROOT}/ (DL-211). Simplify the "
                    "command.")
        if mechanism:
            if not _placeable(target, dir_changed) or _confined(target, root):
                return MECHANISM_DENY
        elif not _confined(target):
            return (_deny_write(target) + " Report BLOCKED with what you "
                    "needed written.")

    for i in command_word_indices(tokens):
        if i is None:
            return UNNAMEABLE_CMD_DENY
        reason = _write_command_verdict(tokens, i, root, mechanism, dir_changed,
                                        sibling_mutation)
        if reason:
            return reason
    return None


def _write_command_verdict(tokens, i: int, root: str, mechanism: bool,
                           dir_changed: bool,
                           sibling_mutation: bool = True) -> str | None:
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

    if mechanism:
        in_place, edited = _inplace_scan(cmd, args)[:2]
        # No operand means the edited path is not visible in argv — a glob or a
        # variable — so containment is unprovable and the arm FAILS CLOSED.
        if in_place and (not edited
                         or any(_opaque(t) or not _placeable(t, dir_changed)
                                or _confined(t, root) for t in edited)):
            return MECHANISM_DENY
    elif cmd not in CONFINED_TOOLS:
        # The word AS WRITTEN, not `cmd`: the basename is what the exemption is
        # anchored against, so handing it the basename hands it the bypass.
        if not _is_validator_run(tokens[i], args):
            return (f"`{cmd}` is not on the planner/QA allowlist, so it is "
                    "refused. Only commands whose writes are visible in argv "
                    "or in a redirection may run; an interpreter cannot be "
                    "shown to be one, under any spelling. Exempt, exactly: "
                    f"`python3 -B {NODE_WRITER} <subcommand> <dir> ...` to "
                    f"write node records, `python3 -B {VALIDATOR} <dir>` to "
                    "validate them, and their suites plus this gate's: "
                    + ", ".join(f"`python3 -B {s}`" for s in EXEMPT_SUITES)
                    + ". TWO SPELLINGS ARE ACCEPTED, AS TEXT — the path is "
                    "compared, never resolved. Either exactly as pinned above "
                    f"with this command running from {REPO_ROOT}, or that "
                    "same path absolute: "
                    f"`python3 -B {REPO_ROOT}/{VALIDATOR} <dir>`. A leading "
                    "`./` is ignored; everything else is refused, including an "
                    "interior `/./`, any `..`, a doubled or trailing `/`, a "
                    "copy, and a link — each of those names the pinned file "
                    "only if something outside this command decides it. The "
                    "interpreter must be the bare word `python3`, since a path "
                    "spelling can name a file the persona wrote. "
                    "Run `node.py --help` for the subcommands. Report BLOCKED "
                    "to the orchestrator if none of these covers what you "
                    "need.")
        # The exemption is granted to a STRING, before any of that string runs.
        # A `ln`, `mkdir`, `cp` or redirection elsewhere in it can therefore
        # create the very path the exemption was just granted for.
        if sibling_mutation:
            return ("an exempt script sharing a command string with a "
                    "filesystem change is refused. This gate decides the whole "
                    "string before its first segment runs, so another segment "
                    "can create the path the exemption was granted for. Run "
                    "the exempt script as a command of its own — a pipe into a "
                    "reader (`| tail`, `| rg`) is fine. Report BLOCKED to the "
                    "orchestrator if you genuinely need both in one call.")
        # The exemption's whole warrant is that the path is pinned. An
        # assignment can change what that pinned path IMPORTS, so it defeats
        # the pin without touching it: the persona may legally write a .py
        # under WRITE_ROOT, and PYTHONPATH puts WRITE_ROOT ahead of the stdlib
        # the exempt scripts import from.
        #
        # ANY assignment, never a set of variable names: PYTHONPATH is one of
        # several with this power and the dangerous complement is open, which
        # is the boundary HYLLA.md §1 rules out. The exempt runs their
        # validation_plans name carry no assignment, so nothing legitimate is
        # inside what this refuses.
        if any(ENV_ASSIGN.match(t) for t in tokens[:i]):
            return ("environment assignment before an exempt script denied: "
                    "the exemption is an exact-string PIN, and an assignment can "
                    "change what the pinned script imports — defeating the pin "
                    "without touching the path. Run it with no `VAR=val` "
                    "prefix. Report BLOCKED to the orchestrator if the "
                    "variable is genuinely needed.")

    # Confined-arm rule, and it names its own persona: the mechanism arm decides
    # in-place edits above, on the operand, and must not answer with a root the
    # personas it serves have no business under.
    if not mechanism and cmd == "sed" and _inplace_scan(cmd, args).in_place:
        return (f"in-place edit (`{cmd} -i`) denied for planner/QA personas "
                f"(DL-211). Writes are confined to {WRITE_ROOT}/.")

    targets, unprovable = _argv_write_targets(cmd, args)
    if unprovable:
        return MECHANISM_DENY if mechanism else (
            f"`{cmd}` names a write this gate cannot read out of the command, "
            f"so confinement to {WRITE_ROOT}/ cannot be proven — denied "
            "(DL-211). Spell the target out literally, and keep the script in "
            "the command rather than in a file.")
    spec = MUTATING_CMDS.get(cmd)
    if spec:
        mutated = [a for a in args if a == "-" or not a.startswith("-")]
        if spec == "LAST" and not (mechanism and cmd in REMOVES_SOURCE):
            mutated = mutated[-1:]
        targets += mutated
    for t in targets:
        # An expanded target is no more provable than an absent one, and
        # `tee $(echo /x)` left this loop with zero targets to judge.
        if _opaque(t):
            return MECHANISM_DENY if mechanism else (
                f"`{cmd}` writes a target supplied by a command "
                "substitution, so confinement to "
                f"{WRITE_ROOT}/ cannot be proven — denied (DL-211). "
                "Spell the path out literally.")
        if mechanism:
            if not _placeable(t, dir_changed) or _confined(t, root):
                return MECHANISM_DENY
        elif not _confined(t):
            return (f"`{cmd}`: " + _deny_write(t) + " Report BLOCKED to "
                    "the orchestrator.")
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

# ALLOWLIST, the same shape as PY_SAFE_OPTS and for the same reason: an option
# nobody anticipated must SHRINK authority. An unmodelled option is UNPROVABLE,
# so the chain resolves to no command word and the segment is refused rather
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


def _paren_words(tokens):
    """Re-split tokens on EVERY paren, not only a leading or trailing one.

    Stronger than `_word_break`, and deliberately so: an interior `)` is a
    metacharacter that opens a command position shlex glued shut, so
    `case x in x)cp a b;; esac` hid its command word from a leading/trailing
    break. The git and write arms cannot break there — inventing a command word
    out of ordinary text would deny work the persona may do, which teaches
    route-around — but a GUARD that can only cost an exemption can.

    QUOTING DOES NOT PROTECT A BARE MUTATING NAME. The caller gates on the
    SEGMENT, and shlex has already dropped the quotes by the time the tokens
    arrive, so inside a segment carrying an unquoted paren anywhere a quoted
    `(cp)` splits exactly like a bare one and costs the exemption on inert text.
    That is the CHEAP direction: a lost exemption costs a re-run, a missed
    mutation costs the boundary.
    WHITESPACE INSIDE THE GROUP defeats that: `(cp )` and `(cp a b)` survive
    shlex as one token whose word carries the space, and no mutating name
    carries one — so this guard sees nothing there.
    """
    return [p for t in tokens for p in re.split(r"([()])", t) if p]


def _string_mutates(command: str) -> bool:
    """True if a mutation is READABLE in this command string.

    The exemption is decided for a STRING, and the whole string is decided
    before its first segment runs. So a segment that CREATES the path another
    segment names is not a race the operand check can win: at decision time the
    operand is innocent. Refusing the exemption whenever a mutation is readable
    closes that by construction, and costs nothing legitimate — an exempt suite
    run alone, or piped into a reader, still runs.

    NOT a whole-string oracle, and the name must not be read as one. A CARRIER
    payload — `eval`, `bash -c`, `sh -c` — spells its mutation in an argument
    this guard can only read as inert text, and the exemption is already decided
    by the time that payload runs. The ALLOWLIST is what stops those segments on
    the CONFINED arm: it refuses a command word that is neither on it nor one of
    the pinned exempt runs, and no shell and no `eval` is either.
    `command_verdict` also re-enters whatever payload it can read out of a
    segment, but that recursion stands AFTER the confined refusal, so the
    MECHANISM arm — which drops the allowlist — is what reaches it. Reaching
    them from here would mean guessing at text no tokenizer owns.

    A SUBSTITUTION is the case that IS reachable, because its body is
    part of the string that runs, so it is asked the same question. The masked
    text carries none of it — the body is erased from what the segment loop
    reads — so `suite $(cp a b)` had no mutation anywhere in view.
    Backticks and `>(`/`<(` mask into the same body list, so all three are
    asked it.

    FAIL CLOSED on anything unreadable: a segment no tokenizer resolves, and a
    command word with no nameable position — which is what a substitution
    standing in command position leaves — both hide whatever they would do.
    """
    masked, bodies = _mask_substitutions(command)
    if any(_string_mutates(body) for body in bodies):
        return True
    for segment in split_segments(masked):
        tokens = split_tokens(segment)
        if tokens is None:
            return True
        # DEVICE, FD-DUP and FD-CLOSE write no path; FILE and DANGLING either
        # name one or hide it.
        if any(kind in ("FILE", "DANGLING")
               for kind, _target in _redirections(segment)):
            return True
        if _has_unquoted_paren(segment):
            tokens = _paren_words(tokens)
        for i in command_word_indices(tokens):
            if i is None or os.path.basename(tokens[i]) in MUTATING_CMDS:
                return True
    return False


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


def command_verdict(command: str, write_confined: bool, depth: int = 0,
                    mechanism: bool = True,
                    dir_changed: bool = False,
                    sibling_mutation: bool = False) -> str | None:
    """Deny reason for a whole command string, or None — recursing into shell payloads.

    `write_confined` and `mechanism` select the two INDEPENDENT questions of the
    module docstring, and a persona may face both: an unnameable one is confined
    by REGION and still owes the MECHANISM answer. Defaulting `mechanism` on
    keeps a caller that forgets it fail-closed.

    `dir_changed` is carried FORWARD across segments because that is where a
    directory change acts: `cd x` and the write that follows it are separated by
    `&&`, so no single segment can see both.

    `sibling_mutation` is answered for the WHOLE string, once, and only ever
    grows: a nested payload's own mutations are its own, but an outer one still
    reaches whatever the payload names.
    """
    command, substitutions = _mask_substitutions(_prerender(command))
    # A re-evaluating prompt expansion runs a command the mask never saw — the
    # value lives in an assignment masking left as inert text. `${…}` survives
    # the mask (only `$(…)` and backticks are replaced), and a `@P` inside a
    # `$(…)` body reaches this check when that body recurses below.
    if _reevaluating_param_ops(command):
        return PROMPT_EXPANSION_DENY
    # The bodies are asked SEPARATELY because `command` no longer holds them:
    # masking is what lets the outer segment stay honest, and it is also what
    # hid a mutating body from the guard. The body's mutation is the string's.
    sibling_mutation = (sibling_mutation or _string_mutates(command)
                        or any(_string_mutates(b) for b in substitutions))
    for body in substitutions:
        if depth >= MAX_SHELL_DEPTH:
            return (f"nested command substitution past depth "
                    f"{MAX_SHELL_DEPTH} — denied, because what it runs cannot "
                    "be shown permitted. Report BLOCKED to the orchestrator.")
        reason = command_verdict(body, write_confined, depth + 1, mechanism,
                                 False, sibling_mutation)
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
            if write_confined:
                # Fail CLOSED: an unparseable segment from a write-confined
                # persona cannot be shown to stay inside docs/cascades/.
                return ("unparseable shell segment — denied for planner/QA "
                        "personas, whose writes must be provably confined to "
                        f"{WRITE_ROOT}/ (DL-211). Simplify the command.")
            if mechanism:
                # Same fail-closed reason, other question: a segment no
                # tokenizer resolves cannot be shown to write no repo file.
                return MECHANISM_DENY
            continue
        # A paren is the ONE command-position opener `split_segments` cannot
        # see, so it is re-split here — once, for every arm plus `_changes_dir`,
        # since a subshell hides a directory change as readily as a write.
        if _has_unquoted_paren(segment):
            tokens = _word_break(tokens)
        reason = git_segment_verdict(tokens)
        if reason:
            return reason
        # Mechanism first: it names the missing tool call, which is the
        # actionable cause for every persona that holds Edit/Write.
        if mechanism:
            reason = write_segment_verdict(tokens, segment, MECHANISM_ROOT,
                                           dir_changed, sibling_mutation)
            if reason:
                return reason
        if write_confined:
            reason = write_segment_verdict(tokens, segment, WRITE_ROOT,
                                           dir_changed, sibling_mutation)
            if reason:
                return reason
        payloads, closed_script = _carrier_payloads(tokens)
        for payload in payloads:
            if depth >= MAX_SHELL_DEPTH:
                return (f"nested shell payload past depth {MAX_SHELL_DEPTH} — "
                        "denied, because what it runs cannot be shown "
                        "permitted. Report BLOCKED to the orchestrator.")
            reason = command_verdict(payload, write_confined, depth + 1,
                                     mechanism, dir_changed, sibling_mutation)
            if reason:
                return reason
        # After the payloads: a readable one names an actionable cause, and this
        # answers only where nothing was readable. Mechanism-only — the confined
        # arm refuses a shell by allowlist non-membership before reaching here.
        if closed_script and mechanism:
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
    write_confined = False
    cwd = ""
    try:
        try:
            cwd = os.getcwd()
        except OSError:
            # A vanished process cwd must not preempt identity resolution — the
            # handler can only fail closed for a persona it can name.
            cwd = ""
        try:
            raw = sys.stdin.read()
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
        # Where the shell will resolve a relative path. Not an authority: the
        # exempt scripts are pinned against REPO_ROOT.
        cwd = hook_input.get("cwd") or cwd
        if hook_input.get("hook_event_name") != "PreToolUse":
            return 0
        tool_name = str(hook_input.get("tool_name") or "")
        if tool_name in FILE_WRITE_TOOLS:
            # A LENS MUST BE ABLE TO HAND OVER ITS OWN WORDS. Its verdict is long, multi-line
            # and full of backticked `file:line`, and the only route it had was a shell pipe —
            # where the shell, not the lens, decides what survives quoting. That put the
            # fidelity of a verdict at the mercy of an apostrophe. So these personas now hold
            # `Write`, confined HERE to a scratch path: they compose the file with a tool that
            # traverses no shell, then hand the path to `node.py --evidence-file`.
            # THE REPO STAYS CLOSED TO THEM. A lens that could write under the repo could edit
            # the contract it grades or author a record it must not author (DL-291), so this
            # allows exactly one thing — a temp file outside the tree — and denies the rest.
            if not (hook_input.get("agent_id") or hook_input.get("agent_type")):
                return 0
            atype = str(hook_input.get("agent_type") or "")
            if atype not in WRITE_CONFINED_AGENTS:
                return 0
            target = str((hook_input.get("tool_input") or {}).get("file_path", ""))
            if not target:
                return deny(f"{tool_name} with no file_path: a write whose target this gate "
                            f"cannot read is a write it cannot confine.")
            p = Path(target)
            if not p.is_absolute():
                return deny(f"{tool_name} target {target!r} is relative, so where it lands "
                            f"depends on a cwd this gate does not own. Pass an absolute path "
                            f"under your scratch directory.")
            resolved = Path(os.path.realpath(str(p.parent))) / p.name
            if _under(resolved, REPO_ROOT):
                return deny(
                    f"{tool_name} into the repository is denied for a QA lens: you grade this "
                    f"tree and must not be able to edit it, and a record is written only by "
                    f"`node.py` (DL-291). Write your verdict to a file under your SCRATCH "
                    f"directory instead, then land it with "
                    f"`node.py outcome <dir> --id <your node> --verdict ... --status ... "
                    f"--ts ... --evidence-file <that path>`.")
            return 0
        if tool_name != "Bash":
            return 0
        # Subagent detection: agent_id/agent_type present ONLY for subagents.
        if not (hook_input.get("agent_id") or hook_input.get("agent_type")):
            return 0  # main session (orchestrator) — unrestricted
        # From here every exception is the confined actor's, so the handler can
        # fail closed on it.
        subagent = True
        # Identity must be known before anything else in the decision path can
        # raise: the handler can only fail closed for a persona it can name.
        # An unnameable subagent is confined — a missing or empty type carries
        # no evidence of write authority.
        agent_type = str(hook_input.get("agent_type") or "")
        write_confined = (
            agent_type in WRITE_CONFINED_AGENTS
            or agent_type == ""
            or (agent_type.startswith("cas_")
                and agent_type not in KNOWN_UNCONFINED_AGENTS)
        )
        # The other question, and its population is the COMPLEMENT of the one
        # above rather than a second list: DL-211's personas hold no Write tool,
        # so a shell write under docs/cascades/ is their sanctioned path and the
        # region rule is the whole boundary they get. Everyone else — builders,
        # audit, closeout, probe, research, retro, a harness type this repo
        # never named, a payload carrying no type at all — holds Edit/Write, so
        # a shell write is an unauditable one. Independent of the confinement
        # lists by construction: a persona added to neither still faces this.
        mechanism = agent_type not in WRITE_CONFINED_AGENTS
        command = str((hook_input.get("tool_input") or {}).get("command", ""))
        if not command:
            return 0
        global REPO_CWD
        REPO_CWD = cwd
        # EVERY command faces the verdict, whatever persona sent it. Which
        # program a string RUNS is not readable from the string: `g\it`,
        # `env -u X git` and `xargs git` all reach git and none of them spells
        # it where a word test can see it. So a cheap pre-test of the raw text
        # would decide authority on text the shell never executes.
        reason = command_verdict(command, write_confined, mechanism=mechanism)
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
            scope = (f"stay inside {WRITE_ROOT}/" if write_confined
                     else "be shown permitted")
            return deny(f"the subagent gate failed internally, so this command "
                        f"cannot {scope} — denied. Real error: "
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
