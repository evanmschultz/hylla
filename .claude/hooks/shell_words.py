"""shell_words.py — the shell reading every Bash hook shares.

Cuts a command line where the shell cuts it, tokenizes each segment, names the
words the shell runs as commands, and substitutes names a command binds to a
literal. One reader for every hook, so each one judges the line the shell runs
rather than its own guess at it: a hook that reads `$P` as the program name
passes `P=pgrep; $P -fl x` that it refuses written out.

Not a hook itself; the hooks import it.
"""

from __future__ import annotations

import os
import re
import shlex
from typing import NamedTuple

ENV_ASSIGN = re.compile(r"^\w+=(?:'[^']*'|\"[^\"]*\"|\S*)$")


def split_segments(command: str):
    """Split on separators a shell would ACT on — quoted ones are DATA.

    A quote-blind split invents segments no shell ever sees: it cuts a quoted
    argument in half and leaves an unbalanced fragment that shlex cannot parse,
    so the fail-closed branch would refuse prose — any quoted argument carrying
    a semicolon — for a cause that is not a real execution boundary.

    Narrowing, not widening: a separator that cannot reach the shell as an
    operator was never an execution boundary. What a quoted separator CAN hide is
    a nested shell payload, which a caller re-enters.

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

    Inside DOUBLE quotes a backslash escapes the next character, so `\\"` does
    not close the word. Closing there inverts the quote state for the rest of
    the line: the separators still inside the word start cutting it, and a real
    separator after the word reads as quoted and hides the command behind it.
    Single quotes give a backslash no meaning, so there the quote does close.
    """
    return [seg for seg, _ in _segments_with_separators(command)]


def _segments_with_separators(command: str):
    """`split_segments`' segments, each paired with the separator that ENDS it
    (`""` for the last). One scanner for both, so the variable resolver reads
    the same boundaries every verdict reads."""
    segs, cur, quote, i, n = [], "", "", 0, len(command)
    prev_gt = False
    while i < n:
        c = command[i]
        if quote:
            if c == "\\" and quote == '"':
                cur += command[i:i + 2]
                i += 2
                continue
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
            segs.append((cur, command[i:i + 2]))
            cur, i, prev_gt = "", i + 2, False
        elif c == "&" and (command[i + 1:i + 2] == ">"
                           or cur.endswith((">", "<"))):
            cur, i, prev_gt = cur + c, i + 1, False
        elif c in ";|&\n":
            segs.append((cur, c))
            cur, i, prev_gt = "", i + 1, False
        else:
            prev_gt = c == ">" and not cur.endswith((">", "<", "&"))
            cur += c
            i += 1
    segs.append((cur, ""))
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
    """Apply the renderings bash performs BEFORE it splits words, so a hook
    tokenizes the text the shell tokenizes.

    Two of them, both invisible to shlex, both yielding `git` from text shlex
    renders as something else — `$'git'` and a line continuation inside the
    word. This is a TOKENIZER seam, not a verdict seam: every rule downstream
    reasons about whatever word comes out of here, so patching one verdict
    would leave the rest reading the same wrong word.

    Both are suppressed inside single quotes, exactly as bash suppresses them;
    a line continuation is removed inside double quotes, where ANSI-C quoting
    is literal. Denying inert text teaches agents to route around a hook.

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
# absent one: `git $(echo notes list)` degraded to bare `git`.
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
    region and never enters `$( )`, so `echo "$(git push)"` would reach a verdict
    as the command word `echo`.

    Masked rather than left in place so the outer segment stays honest — the
    substitution's own text is not the word it will expand to, and inventing a
    target or a subcommand out of it decides authority on a fiction.

    SINGLE quotes suppress both forms, so that text never executes and is left
    alone: denying inert text teaches agents to route around a hook. Double
    quotes suppress NEITHER.

    `>(` and `<(`, and zsh's `=(` at the start of a word, are the same idea with a
    different sigil — the body is a full
    command bash runs, so `cat >(git push)` would reach a verdict as the command
    word `cat`. Double quotes DO suppress these two, unlike `$(`.
    The sigil is consumed with the body: leaving the `>` behind would name no
    target and deny as a dangling redirect, which is the wrong reason and makes
    `diff <(git status) x` unusable.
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
        elif not dq and (command[i:i + 2] in (">(", "<(") or (
                command[i:i + 2] == "=(" and command[i - 1:i] in _DELIM_END | {""})):
            body, i = _substitution_body(command, i + 2)
            bodies.append(body)
            out.append(SUBST)
        else:
            out.append(c)
            i += 1
    return "".join(out), bodies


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


def split_tokens(segment: str):
    """shlex tokens for one segment, or None when it does not tokenize."""
    try:
        return shlex.split(segment, posix=True)
    except ValueError:
        return None


class Redirect(str):
    """An operator recognized before shell quoting is removed, including its fd."""


class SegmentView(NamedTuple):
    tokens: list[str]

    @property
    def words(self):
        return [word for _, word in self.parts() if _ is None]

    @property
    def redirects(self):
        return [(op, word) for op, word in self.parts() if op is not None]

    def parts(self):
        tokens = iter(self.tokens)
        for token in tokens:
            if isinstance(token, Redirect):
                yield token, next(tokens, '')
            else:
                yield None, token


_REDIR_SYNTAX = re.compile(r'&?>>?!|&>>?|<<<|<<-|<<|<&|<>|>>|>&|>\||[<>]')


def segment_view(segment: str) -> SegmentView | None:
    """Keep operators separate from their targets; quoted metacharacters are data."""
    tokens = []
    begin = i = 0
    quote = ''
    while i < len(segment):
        c = segment[i]
        if c == '\\' and quote != "'":
            i += 2
            continue
        if quote:
            if c == quote:
                quote = ''
        elif c in "\"'":
            quote = c
        elif (match := _REDIR_SYNTAX.match(segment, i)) or c in ' \t\r\n':
            raw = segment[begin:i]
            fd = ''
            if c not in ' \t\r\n' and c != '&' and re.fullmatch(r'[0-9]+', raw):
                fd = raw
            elif raw:
                tokens.extend(shlex.split(raw))
            if match:
                tokens.append(Redirect(fd + match[0]))
                i = match.end() - 1
            begin = i + 1
        i += 1
    if quote or i > len(segment):
        return None
    if begin < i:
        tokens.extend(shlex.split(segment[begin:]))
    return SegmentView(tokens)


# Options whose operand can occupy the following word. Callers decide what a
# launcher does with its input; the position of its command is common to all.
LAUNCHER_VALUES = {
    'env': '-u -C -P -S --unset --chdir --split-string', 'command': '', 'builtin': '',
    'exec': '-a', 'nohup': '', 'noglob': '', 'nocorrect': '', 'time': '',
    'nice': '-n --adjustment', 'stdbuf': '-i -o -e --input --output --error',
    'setsid': '', 'caffeinate': '-t -w', 'doas': '-u -C',
    'sudo': ('-u -g -C -D -h -p -r -t -U -R -T --user --group --close-from --chdir '
             '--host --prompt --role --type --other-user --chroot --command-timeout'),
    'timeout': '-s -k --signal --kill-after', 'gtimeout': '-s -k --signal --kill-after',
    'xargs': '-E -I -J -L -n -P -R -S -s -a -d --max-args --max-procs --arg-file --delimiter --replace --eof --max-chars --max-lines',
    'arch': '-arch -e -d', 'ionice': '-c -n -p --class --classdata --pid', 'watch': '-n -d --interval',
    'unbuffer': '', 'eval': '', 'ssh': '-p -i -l -o -F -J -L -R -D -b -c -E -e -m -O -Q -S -W -w -B -I',
}
_LAUNCH_OPTIONS = {name: frozenset(values.split()) for name, values in LAUNCHER_VALUES.items()}
_LAUNCH_ASSIGN = re.compile(r'^[A-Za-z_][A-Za-z0-9_]*=')


class LaunchStep(NamedTuple):
    position: int
    operand: int | None  # None marks the executable, rather than a launcher.


def launcher_walk(words, start=0, *, keywords=(), program=os.path.basename, function=False):
    """Walk command words only. Positions always refer to the caller's word list.

    This does not split command text passed as an env -S option value.
    It does not reparse the joined command text of eval, watch or ssh.
    """
    i = start
    while i < len(words):
        word = words[i]
        if word in keywords or _LAUNCH_ASSIGN.match(word):
            i += 1
            continue
        if function and word == 'function':
            i += 2
            continue
        name = program(word)
        pos = i
        i += 1
        if name == 'rustup':
            while i < len(words) and words[i].startswith(('+', '-')):
                i += 1
            if words[i:i+1] != ['run']:
                yield LaunchStep(pos, None)
                return
            i += 1
            while i < len(words) and words[i].startswith('-'):
                i += 1
            i += 1  # toolchain
            if words[i:i+1] == ['--']:
                i += 1
        elif name in _LAUNCH_OPTIONS:
            values = _LAUNCH_OPTIONS[name]
            while i < len(words) and words[i].startswith('-') and (words[i] != '-' or name == 'env'):
                opt = words[i]
                i += 1
                if opt == '--':
                    break
                if name == 'command' and not opt.startswith('--') and set(opt) & {'v', 'V'}:
                    return
                if opt.startswith('--') or name == 'arch':
                    i += int(opt in values)
                else:
                    for j, ch in enumerate(opt[1:], 1):
                        if '-' + ch in values:
                            i += int(j == len(opt) - 1)
                            break
            i += int(name in ('timeout', 'gtimeout', 'ssh'))
        else:
            yield LaunchStep(pos, None)
            return
        yield LaunchStep(pos, i)


def shell_script(args: list[str]) -> str | None:
    """The text a shell runs from `-c`: its first operand once a `-c` was given, whatever options
    stand between them and whether or not `--` ends them; None without `-c`."""
    given, i = False, 0
    while i < len(args):
        a = args[i]
        if a == "--":
            i += 1
            break
        if a in ("-o", "+o", "-O", "+O"):
            i += 2
            continue
        if a.startswith("--") or (a[:1] in "-+" and len(a) > 1):
            given |= not a.startswith("--") and "c" in a[1:]
            i += 1
            continue
        break
    return args[i] if given and i < len(args) else None


class _Wrapper(NamedTuple):
    """One transparent launcher's option grammar.

    `values`/`long_values` are the options whose VALUE is a separate word. Which
    is the whole point: a wrapper is transparent only where a reader can say
    which words are options, which are option VALUES, and which is the command.
    Skipping every `-*` word instead made a flag's value the command word, so
    `timeout -s cat 5 git notes list` resolved to `cat` and the git that
    followed was never in command position again.

    `operand` is the ONE positional word a wrapper consumes before the command,
    and it must MATCH — a wrapper whose operand does not look like its own
    grammar is running something no reader can name.
    """
    flags: str
    values: str
    long_flags: frozenset
    long_values: frozenset
    operand: object = None


_DURATION = re.compile(r"^\d+(?:\.\d+)?[smhd]?$")

# ALLOWLIST, because an option nobody anticipated must SHRINK what is resolved.
# An unmodelled option is UNPROVABLE, so the chain resolves to no command word
# rather than to whichever word happened to land in that slot.
WRAPPER_GRAMMARS = {
    "command": _Wrapper("pvV", "", frozenset(), frozenset()),
    "builtin": _Wrapper("", "", frozenset(), frozenset()),
    "exec": _Wrapper("cl", "a", frozenset(), frozenset()),
    "nohup": _Wrapper("", "", frozenset(), frozenset()),
    # zsh precommand modifiers: they take no options and run the rest.
    "noglob": _Wrapper("", "", frozenset(), frozenset()),
    "nocorrect": _Wrapper("", "", frozenset(), frozenset()),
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
# git` runs `git notes list` while argv holds a bare `git`. `sudo`/`doas` run
# under another identity and their `-e`/`-i`/`-s` forms replace the program
# outright. Neither can be resolved from argv, so no command word is named.
REFUSED_WRAPPERS = frozenset({"xargs", "sudo", "doas"})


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
# reserved word. It is honoured only in COMMAND position, exactly as the shell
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
# A NAME, then a COMPOUND COMMAND. The name is not a command word; yielding it
# as one would CLOSE command position, and nothing reopens it, since a keyword
# is a keyword only in reserved-word position and `{` is not punctuation. So
# `function f { tee README.md; }` would walk past its own body.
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
# `coproc tee README.md` would have its command word swallowed as a name.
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
    never runs and deny inert text — which teaches agents to route around a hook
    rather than report it.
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


class Paren(str):
    """A paren the shell reads as grammar, as a word of its own. A quoted one is a plain string."""


def paren_tokens(segment: str):
    """shlex tokens of `segment`, each unquoted paren broken out as a `Paren`; a quoted or escaped
    paren stays the data it is. None when the segment does not tokenize."""
    # Stand for the quoted parens while the words are split: characters the segment does not hold.
    unused = (c for c in map(chr, range(0xE000, 0xF900)) if c not in segment)
    stand_ins = {"(": next(unused), ")": next(unused)}
    out, quote, i, n = [], "", 0, len(segment)
    while i < n:
        c = segment[i]
        if c == "\\" and quote != "'":
            pair = segment[i:i + 2]
            out.append(pair[0] + stand_ins.get(pair[1:], pair[1:]))
            i += 2
            continue
        if quote:
            quote = "" if c == quote else quote
            out.append(stand_ins.get(c, c))
        else:
            quote = c if c in "'\"" else ""
            out.append(c)
        i += 1
    tokens = split_tokens("".join(out))
    if tokens is None:
        return None
    return [Paren(t) if t in CMD_POS_PUNCT
            else t.replace(stand_ins["("], "(").replace(stand_ins[")"], ")")
            for t in _word_break(tokens)]


def _has_unquoted_paren(text: str) -> bool:
    """True when a `(` or `)` in `text` reaches the shell as a METACHARACTER.

    `split_segments` cuts on `; | & && || newline` and NOTHING else, so a paren
    — subshell open or close, case-arm terminator, function-definition suffix —
    never ends a segment and the command word behind it hides inside one. The
    fix is to re-split the tokens; but shlex drops the quotes, leaving
    `rg 'fn foo()'` indistinguishable from a subshell.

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
    """Every index the shell will read as a command word, in order; None for a
    command word no reader can name (and nothing after it is yielded).

    A segment holds ONE command word only when it holds no compound construct.
    `then`, `do`, `{` and `(` are grammar the parser eats, and the command
    follows them — so reading index zero and stopping misses an ordinary loop
    over branches as readily as a deliberate evasion.

    ONLY punctuation reopens a CLOSED position, and that is the shell's own
    rule: a reserved word is reserved in command position and is an ordinary
    argument anywhere else, so `echo do git push` runs echo. Position is
    reopened where the SHELL reopens it — past a NAME_THEN_COMMAND head, whose
    name never closed it in the first place — and CLOSED past a head whose class
    takes data, whose next word the shell never executes.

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
                # command. Left open, the next DATA word is yielded as a
                # command word and `for git in a b` reads as a git command.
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
# is the grouping keyword, and treating it as one would misread `{ git status; }`.
_BRACE_LIST = re.compile(r"\{[^{}]*(?:,|\.\.)[^{}]*\}")


def _unrenderable(word: str) -> bool:
    """True when the shell will run a program this word does not name.

    Not a spelling denylist: the question is whether ANY expansion survives
    tokenizing in command position, and every survivor is undecidable for the
    same reason — `$X`, `{git,push}` and `gi*` each resolve to a program argv
    does not carry. `$'...'` is decoded before this is asked, so the decidable
    half of the class resolves.

    Scoped to the command WORD: ordinary commands carry `$` in their arguments
    all day.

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

    Returning an index regardless is what put an option's value in command
    position.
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
            end = _skip_wrapper(tokens, i)
            if end is None:
                return None
            # `command -v`/`-V` only describes its operands and runs none of
            # them, so `command` itself is the command word and what follows is
            # data. Read from the parsed option words, never the raw text.
            if name == "command" and any(
                    not t.startswith("--") and ("v" in t or "V" in t)
                    for t in tokens[i + 1:end] if t.startswith("-")):
                return i
            i = end
            continue
        break
    # A substitution in command position IS the command: `$(echo git) push`
    # runs git. Nothing can name that word, so it joins the launchers above.
    if i < len(tokens) and (_opaque(tokens[i]) or _unrenderable(tokens[i])):
        return None
    return i


# A plain shell assignment: the NAME and the word after `=`, quotes already
# removed by the tokenizer.
_ASSIGN = re.compile(r"^([A-Za-z_][A-Za-z0-9_]*)=(.*)$", re.S)
# A value a reader can substitute and still read the word bash reads: nothing
# in it expands, splits, globs or re-parses (no `$`, backtick, `~`, glob, brace,
# quote, space or separator), and no `=` that could turn a word into an
# assignment. An ALLOWLIST, so a character nobody considered resolves nothing.
_LITERAL_VALUE = re.compile(r"^[A-Za-z0-9_./@%+,:-]+$")
# What may follow an unbraced `$NAME` for the substitution to equal the shell's
# expansion. zsh applies `:` modifiers (`$L:s/a/b/`) and `[` subscripts to an
# unbraced name, which rewrite the value at the use; any follower outside this
# set leaves the use unresolved, so it is judged as written.
_SAFE_FOLLOW = frozenset("/.-\"' \t\n;|&<>")
# Names the SHELL assigns as a side effect of running something else — `_`
# after every command, PWD on cd, REPLY on read, zsh's `status` after every
# command — so a literal bound to one does not survive to its use. Taken from
# the bash "Shell Variables" and zsh "Parameters Set By The Shell" lists; the
# prefixes close each family. A name missing here is the one limit of this
# resolver, so the list errs toward resolving nothing.
_SHELL_SET_NAMES = frozenset({
    "_", "ARGC", "CDPATH", "COLUMNS", "COPROC", "CPUTYPE", "DIRSTACK",
    "EGID", "EPOCHREALTIME", "EPOCHSECONDS", "ERRNO", "EUID", "FUNCNAME",
    "GID", "GROUPS", "HOME", "HOST", "HOSTNAME", "HOSTTYPE", "IFS", "LINENO",
    "LINES", "LOGNAME", "MACHTYPE", "MAPFILE", "MATCH", "MBEGIN", "MEND",
    "OLDPWD", "OPTARG", "OPTERR", "OPTIND", "OSTYPE", "PATH", "PIPESTATUS",
    "PPID", "PWD", "RANDOM", "REPLY", "SECONDS", "SHELLOPTS", "SHLVL",
    "SRANDOM", "TRY_BLOCK_ERROR", "TTY", "TTYIDLE", "UID", "USERNAME",
    "VENDOR", "argv", "cdpath", "dirstack", "fpath", "funcfiletrace",
    "funcsourcetrace", "funcstack", "functrace", "manpath", "match",
    "mbegin", "mend", "module_path", "path", "pipestatus", "psvar", "reply",
    "signals", "status", "watch",
})
_SHELL_SET_PREFIXES = ("BASH", "COMP_", "HIST", "PS", "READLINE_", "ZSH")


def _shell_set(name: str) -> bool:
    return name in _SHELL_SET_NAMES or name.startswith(_SHELL_SET_PREFIXES)


# Builtins that can assign a variable whose NAME is an argument, or that run
# text as code in the current shell. Only an assignment word, one of these, or
# an expansion with a side effect can change a variable, and a name built by an
# expansion (`printf -v "${A#x}"`, `eval "${A#x}=."`) never appears in a token
# for the touch scan to see — so their presence anywhere voids every binding.
# Closed by the language, like SHELL_KEYWORDS: the bash builtins and the zsh
# builtins and precommand modifiers. `printf`/`print` are judged separately,
# because they assign only under `-v`.
_ASSIGNING_BUILTINS = frozenset({
    ".", "source", "eval", "declare", "typeset", "local", "export",
    "readonly", "read", "readarray", "mapfile", "getopts", "unset", "let",
    "wait", "trap", "alias", "enable", "fc", "set",
    "integer", "float", "private", "vared", "getln", "zparseopts", "zstyle",
    "zformat", "zregexparse", "strftime", "zstat", "sysread", "sysopen",
    "zsystem", "zselect", "ztcp", "zsocket", "zpty", "zle", "sched",
    "emulate", "autoload", "functions", "zmodload", "noglob", "nocorrect",
    "repeat",
})
_PRINTERS = frozenset({"printf", "print"})


def _literal_export(args) -> bool:
    """True if an `export` handed `args` assigns only names those words spell.

    Every word must be `NAME=value`: then each name it assigns is in a token,
    where the touch scan sees it, so it cannot change a name it does not show.
    An option, a bare name, a redirection or a name built by an expansion keeps
    `export` an assigning builtin, which voids every binding.
    """
    return all(_ASSIGN.match(a) for a in args)


def _shell_set_side_effects(tokens, unnameable_ok: bool = False) -> bool:
    """True if a command word in `tokens` can assign a variable by a name it
    is handed, or cannot be named at all.

    `unnameable_ok` lets a word that may be a bound name through, so the
    bindings can be found at all; the caller must then ask again, strictly, of
    the text with those bindings substituted.
    """
    for i in command_word_indices(tokens):
        if i is None:
            if unnameable_ok:
                return False
            return True
        word = os.path.basename(tokens[i])
        if word == "export" and _literal_export(tokens[i + 1:]):
            continue
        if word in _ASSIGNING_BUILTINS:
            return True
        if word in _PRINTERS and any(
                t.startswith("-") and "v" in t for t in tokens[i + 1:]):
            return True
    return False


def _expansions_without_side_effects(command: str) -> bool:
    """True if every `$` the shell expands is a plain parameter use.

    `${X:=v}` assigns, `$[ ]` and a zsh `$X[ ]` subscript evaluate arithmetic
    — and arithmetic evaluates a variable's VALUE as an expression, so `i`
    holding `L=0` assigns L. Each is refused by SHAPE, whatever name it holds.
    Command, arithmetic and process substitutions were masked to SUBST before
    this runs, and the caller resolves nothing when one is present.
    """
    i, n, quote = 0, len(command), ""
    while i < n:
        c = command[i]
        if quote == "'":
            quote = "" if c == "'" else quote
            i += 1
            continue
        if c == "\\":
            i += 2
            continue
        if c == '"':
            quote = "" if quote == '"' else '"'
        elif c == "'" and not quote:
            quote = "'"
        elif c == "$":
            rest = command[i + 1:]
            if rest.startswith("{"):
                if not re.match(r"\{[A-Za-z_][A-Za-z0-9_]*\}", rest):
                    return False
            elif rest.startswith("["):
                return False
            else:
                m = re.match(r"[A-Za-z_][A-Za-z0-9_]*", rest)
                if m and rest[m.end():m.end() + 1] == "[":
                    return False
        i += 1
    return True


def _has_unquoted_heredoc(command: str) -> bool:
    """True if a `<<` stands outside quotes. A here-document's body is split
    into segments like commands, so a body line `L=x` would read as a binding
    the shell never makes."""
    i, n, quote = 0, len(command), ""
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
        elif command.startswith("<<", i):
            return True
        i += 1
    return False


def _strip_uses(token: str, name: str) -> str:
    """`token` with every plain `$NAME` and `${NAME}` removed: what is left
    can only mention the name by touching it."""
    return re.sub(r"\$\{" + name + r"\}|\$" + name + r"(?![A-Za-z0-9_])", "",
                  token)


def _touches(token: str, name: str) -> bool:
    """True if `token` can assign, unset, rename or re-read `name` other than
    by expanding it.

    Any bare occurrence of the identifier counts — `read L`, `L+=x`, `for L`,
    `declare -n R=L`, `${L:=x}` — and so does the name anywhere inside an
    option word, because `printf -vL` attaches it with no boundary. Over-
    matching only resolves less: an ordinary word that happens to equal the
    name leaves the use unresolved, judged as written.
    """
    rest = _strip_uses(token, name)
    if re.search(r"(?<![A-Za-z0-9_])" + name + r"(?![A-Za-z0-9_])", rest):
        return True
    return rest.startswith("-") and name in rest


def _scalar_bindings(command: str) -> dict:
    """Names this command binds to a literal that every later use expands to,
    as {name: (segment index, value)}.

    Holds only where the shell's own rules leave no other value possible: the
    assignment is a whole segment of plain assignments, in the current shell
    (never in a pipeline or backgrounded), unconditional (never after `&&` or
    `||`), outside every compound construct, and the only time the command
    mentions the name other than by expanding it. Anything less returns no
    binding for that name, and its uses stay unresolved and are judged as
    written.

    Top-level command text only: a payload handed to another shell was already
    expanded by THIS shell when double-quoted, so its `$NAME` is not the one
    an assignment inside it binds.
    """
    if (_opaque(command) or _has_unquoted_heredoc(command)
            or not _expansions_without_side_effects(command)):
        return {}
    parts = _segments_with_separators(command)
    tokenized = []
    for segment, _ in parts:
        tokens = split_tokens(segment.strip())
        if tokens is None or _has_unquoted_paren(segment):
            return {}
        if tokens and tokens[0] in SHELL_KEYWORDS:
            return {}
        # A command word spelled through a name may be one this command binds,
        # so it cannot void the bindings yet; `_runtime_text_is_written` asks
        # again of the substituted text, where it must be named.
        if _shell_set_side_effects(tokens, unnameable_ok=True):
            return {}
        tokenized.append(tokens)
    if any(_touches(t, "IFS") for tokens in tokenized for t in tokens):
        return {}

    candidates = {}
    for k, tokens in enumerate(tokenized):
        # Every separator back to the previous non-empty segment: `|&` splits
        # into `|` and an empty segment ended by `&`, and the `|` is what puts
        # the next command in a pipeline.
        before, p = "", k - 1
        while p >= 0:
            before = parts[p][1] + before
            if tokenized[p]:
                break
            p -= 1
        after = parts[k][1]
        if (not tokens or "|" in before or "&&" in before
                or after in ("|", "&")
                or not all(_ASSIGN.match(t) for t in tokens)):
            continue
        # The shell assigns only when the name is written bare: `"H"=ls` and
        # `H''=ls` run a command called `H=ls` and leave H as it was, while
        # quote removal hands them over looking like assignments.
        raw = _raw_words(parts[k][0])
        if len(raw) != len(tokens) or not all(
                re.match(re.escape(_ASSIGN.match(t).group(1)) + "=", w)
                for t, w in zip(tokens, raw)):
            continue
        for j, t in enumerate(tokens):
            name, value = _ASSIGN.match(t).groups()
            # A second binding of one name is a touch of the first, so it is
            # recorded and then rejected by the scan below.
            candidates.setdefault(name, []).append((k, j, value))

    bindings = {}
    for name, sites in candidates.items():
        if len(sites) != 1 or _shell_set(name):
            continue
        k, j, value = sites[0]
        if not _LITERAL_VALUE.match(value):
            continue
        if any(_touches(t, name)
               for kk, tokens in enumerate(tokenized)
               for jj, t in enumerate(tokens) if (kk, jj) != (k, j)):
            continue
        bindings[name] = (k, value)
    if not bindings or not _runtime_text_is_written(parts, tokenized,
                                                    bindings):
        return {}
    return bindings


def _raw_words(segment: str) -> list[str]:
    """`segment` split at unquoted blanks with every quote and backslash kept,
    so a word shows how it was written and not only what it becomes."""
    words, cur, quote, started, i, n = [], [], "", False, 0, len(segment)
    while i < n:
        c = segment[i]
        if quote:
            if c == "\\" and quote == '"':
                cur.append(segment[i:i + 2])
                i += 2
                continue
            cur.append(c)
            quote = "" if c == quote else quote
        elif c == "\\":
            cur.append(segment[i:i + 2])
            started = True
            i += 2
            continue
        elif c in "'\"":
            quote, started = c, True
            cur.append(c)
        elif c in " \t\n":
            if started:
                words.append("".join(cur))
                cur, started = [], False
        else:
            cur.append(c)
            started = True
        i += 1
    if started:
        words.append("".join(cur))
    return words


# Characters that make the shell generate words from the filesystem or from a
# pattern — globs, brace lists, and zsh's extended-glob operators, which a
# user's profile may switch on. A name built that way is in no token.
_PATTERN_CHARS = frozenset("*?[]{}^#~")


def _runtime_text_is_written(parts, tokenized, bindings) -> bool:
    """True if every word the shell will see is the text written here, once
    the bound names are substituted.

    Arithmetic can assign any name its expression spells, and it runs in more
    places than a list can hold: subscripts, `test -v 'A[i]'`, and zsh's
    `printf %d` and `shift`. Its expression is a word or a variable's value, so
    when no expansion but a bound name's runs and nothing globs, every name it
    could assign is spelled in the substituted text — and the touch scan,
    run over that text, sees it. Any other expansion, a use before its
    binding, or a pattern character leaves that unprovable.
    """
    for k, (segment, _) in enumerate(parts):
        active = {name: value for name, (at, value) in bindings.items()
                  if at < k}
        if not _only_bound_expansions(segment, active):
            return False
        expanded = _expand_bindings(segment.strip(), active)
        if _has_unquoted(expanded, _PATTERN_CHARS):
            return False
        tokens = split_tokens(expanded)
        if tokens is None or len(tokens) != len(tokenized[k]):
            return False
        # Strictly, now: every command word must be named once substituted,
        # and none may be a builtin that assigns by a name it is handed.
        if _shell_set_side_effects(tokens):
            return False
        for name, (at, _) in bindings.items():
            if any(_touches(t, name) for j, t in enumerate(tokens)
                   if not (k == at and _ASSIGN.match(tokenized[k][j])
                           and _ASSIGN.match(tokenized[k][j]).group(1)
                           == name)):
                return False
    return True


def _only_bound_expansions(segment: str, active: dict) -> bool:
    """True if every `$` the shell expands in `segment` is a plain use of a
    name in `active`, read exactly as `_expand_bindings` substitutes it."""
    i, n, quote = 0, len(segment), ""
    while i < n:
        c = segment[i]
        if quote == "'":
            quote = "" if c == "'" else quote
        elif c == "\\":
            i += 2
            continue
        elif c == '"':
            quote = "" if quote == '"' else '"'
        elif c == "'" and not quote:
            quote = "'"
        elif c == "$":
            braced = re.match(r"\{([A-Za-z_][A-Za-z0-9_]*)\}", segment[i + 1:])
            bare = re.match(r"[A-Za-z_][A-Za-z0-9_]*", segment[i + 1:])
            if braced:
                if braced.group(1) not in active:
                    return False
            elif bare:
                end = i + 1 + bare.end()
                if (bare.group(0) not in active
                        or (end < n and segment[end] not in _SAFE_FOLLOW)):
                    return False
            else:
                return False
        i += 1
    return True


def _has_unquoted(text: str, chars) -> bool:
    """True if a character of `chars` stands in `text` outside quotes and
    unescaped, where the shell acts on it."""
    i, n, quote = 0, len(text), ""
    while i < n:
        c = text[i]
        if quote == "'":
            quote = "" if c == "'" else quote
        elif c == "\\":
            i += 2
            continue
        elif c == '"':
            quote = "" if quote == '"' else '"'
        elif c == "'" and not quote:
            quote = "'"
        elif not quote and c in chars:
            return True
        i += 1
    return False


def _expand_bindings(segment: str, bindings: dict) -> str:
    """`segment` with each plain use of a bound name replaced by its literal,
    where the shell expands it: unquoted or inside double quotes, never inside
    single quotes or after a backslash."""
    out, i, n, quote = [], 0, len(segment), ""
    while i < n:
        c = segment[i]
        if quote == "'":
            out.append(c)
            quote = "" if c == "'" else quote
            i += 1
            continue
        if c == "\\":
            out.append(segment[i:i + 2])
            i += 2
            continue
        if c == '"':
            quote = "" if quote == '"' else '"'
        elif c == "'" and not quote:
            quote = "'"
        elif c == "$":
            braced = re.match(r"\{([A-Za-z_][A-Za-z0-9_]*)\}", segment[i + 1:])
            bare = re.match(r"[A-Za-z_][A-Za-z0-9_]*", segment[i + 1:])
            if braced and braced.group(1) in bindings:
                out.append(bindings[braced.group(1)])
                i += 1 + braced.end()
                continue
            if bare and bare.group(0) in bindings:
                end = i + 1 + bare.end()
                if end == n or segment[end] in _SAFE_FOLLOW:
                    out.append(bindings[bare.group(0)])
                    i = end
                    continue
        out.append(c)
        i += 1
    return "".join(out)


# A superset of what `_scalar_bindings` can bind and `_expand_bindings` can
# substitute: missing either one proves no substitution, finding both proves
# nothing.
_ASSIGNED_NAME = re.compile(r"(?<![A-Za-z0-9_$])([A-Za-z_][A-Za-z0-9_]*)=")
_USED_NAME = re.compile(r"\$\{?([A-Za-z_][A-Za-z0-9_]*)")


def bound_expansion(command: str) -> str | None:
    """`command` with every name it binds to a literal substituted at its uses,
    or None when nothing substitutes.

    The ONE resolver every Bash hook shares. A hook that reads `$P` as the
    program name passes `P=pgrep; $P -fl x` that it refuses written out, so
    each hook judging programs must also judge this text. Judging more text
    only refuses more.
    """
    text = _prerender(command)
    # Nothing can substitute unless a name assigned somewhere is also used
    # somewhere. Asked first because it is one linear pass, and the full
    # resolver tokenizes with shlex, which is quadratic in a token's length.
    assigned = set(_ASSIGNED_NAME.findall(text))
    if not any(name in assigned for name in _USED_NAME.findall(text)):
        return None
    if _mask_substitutions(text)[1]:
        return None
    bindings = _scalar_bindings(text)
    if not bindings:
        return None
    out = []
    for k, (segment, sep) in enumerate(_segments_with_separators(text)):
        active = {name: value for name, (at, value) in bindings.items()
                  if at < k}
        out.append(_expand_bindings(segment, active) + sep)
    expanded = "".join(out)
    return expanded if expanded != text else None


def _segment_tokens(segment: str):
    """shlex tokens for one segment, with each unquoted paren broken out, or None
    when the segment does not tokenize.

    A paren is the ONE command-position opener `split_segments` cannot see, so
    it is re-split here.
    """
    tokens = split_tokens(segment)
    if tokens is not None and _has_unquoted_paren(segment):
        tokens = paren_tokens(segment)
    return tokens


# Stands where a here-document's delimiter stood; the body is kept aside under its number.
HEREDOC_MARK = re.compile("\x02HD(\\d+)\x02")

_DELIM_END = frozenset(" \t\n;|&<>()")


def _cut_heredocs(text: str, bodies: dict, comments: list | None = None) -> str:
    """`text` with every here-document body taken out, its delimiter word replaced by a numbered
    mark, and the body kept in `bodies`. Bash reads a body from the lines after its operator, so a
    body line is input to the command that holds the operator, never a command of this line. The
    operator is read wherever the shell reads it, inside `$(...)` too, even when double quotes
    surround the substitution; inside quotes it is text. `comments`, when given, gets the span of
    each comment outside a body, and the comment is taken out too."""
    out, pending, stack = [], [], []
    backtick = False
    i, n, quote, depth = 0, len(text), "", 0
    while i < n:
        c = text[i]
        if quote == "'":
            out.append(c)
            quote = "" if c == "'" else quote
            i += 1
            continue
        if c == "\\":
            out.append(text[i:i + 2])
            i += 2
            continue
        if text.startswith("$(", i):
            stack.append((quote, depth))
            quote, depth = "", 0
            out.append("$(")
            i += 2
            continue
        if quote == '"':
            quote = "" if c == '"' else quote
            out.append(c)
            i += 1
            continue
        if text.startswith("$'", i):
            j = i + 2
            while j < n and text[j] != "'":
                j += 2 if text[j] == "\\" else 1
            out.append(text[i:j + 1])
            i = j + 1
            continue
        if text.startswith("<<<", i):
            # A here-STRING: its word stays on the line, where it is read like any other.
            out.append("<<<")
            i += 3
            continue
        starts_word = not out or out[-1][-1:] in _DELIM_END or (backtick and out[-1] == "`")
        if comments is not None and c == "#" and starts_word:
            ends = [text.find(stop, i) for stop in ("\n`" if backtick else "\n")]
            end = min((at for at in ends if at >= 0), default=n)
            comments.append((i, end))
            i = end
            continue
        if c == "`":
            backtick = not backtick
        if c in "'\"":
            quote = c
        elif c == "(":
            depth += 1
        elif c == ")":
            if depth == 0 and stack:
                quote, depth = stack.pop()
                out.append(c)
                i += 1
                continue
            depth = max(0, depth - 1)
        elif text.startswith("<<", i) and not text.startswith("<<<", i):
            j = i + 2 + (text[i + 2:i + 3] == "-")
            k = j
            while k < n and text[k] in " \t":
                k += 1
            out.append(text[i:k])
            mark = HEREDOC_MARK.match(text, k)
            if mark:
                out.append(mark.group(0))
                i = mark.end()
                continue
            word, quoted, m = [], False, k
            while m < n and text[m] not in _DELIM_END:
                ch = text[m]
                if ch in "'\"":
                    end = text.find(ch, m + 1)
                    end = n if end < 0 else end
                    word.append(text[m + 1:end])
                    quoted, m = True, end + 1
                elif ch == "\\":
                    word.append(text[m + 1:m + 2])
                    quoted, m = True, m + 2
                else:
                    word.append(ch)
                    m += 1
            num = len(bodies)
            bodies[num] = (quoted, "")
            pending.append((num, "".join(word), text[i + 2:i + 3] == "-", quoted))
            out.append(f"\x02HD{num}\x02")
            i = m
            continue
        elif c == "\n" and pending:
            out.append(c)
            i += 1
            for num, delim, dash, quoted in pending:
                lines = []
                while i < n:
                    end = text.find("\n", i)
                    line = text[i:] if end < 0 else text[i:end]
                    i = n if end < 0 else end + 1
                    if (line.lstrip("\t") if dash else line) == delim:
                        break
                    lines.append(line)
                bodies[num] = (quoted, "\n".join(lines))
            pending = []
            continue
        out.append(c)
        i += 1
    return "".join(out)


def readings(command: str) -> tuple[str, ...]:
    """The texts a guard judges for one command, each of which may refuse it. The splitter knows no
    comments, so a quote in one hides the lines after it: when a comment holds a character the
    splitter acts on, the command without its comments is judged too."""
    spans: list[tuple[int, int]] = []
    _cut_heredocs(command, {}, spans)
    if not any(set(command[start:end]) & set("'\"`\\$()<") for start, end in spans):
        return (command,)
    kept, at = [], 0
    for start, end in spans:
        kept.append(command[at:start])
        at = end
    return command, "".join(kept) + command[at:]


def _body_substitutions(body: str) -> list[str]:
    """The `$(...)` and backtick bodies an UNQUOTED here-document runs. Quotes mean nothing in a
    body, so an apostrophe does not hide what follows it."""
    out, i, n = [], 0, len(body)
    while i < n:
        if body[i] == "\\":
            i += 2
        elif body.startswith("$(", i):
            sub, i = _substitution_body(body, i + 2)
            out.append(sub)
        elif body[i] == "`":
            sub, i = _backtick_body(body, i + 1)
            out.append(sub)
        else:
            i += 1
    return out
