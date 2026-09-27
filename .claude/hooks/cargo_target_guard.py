"""Refuse a cargo invocation whose build artefacts would land outside the declared scratch root.

Build output outside CASCADE_SCRATCH_ROOT is invisible to `reap.py sweep` and fills the boot disk; a
rule in a brief did not stop agents building into session scratch, so the rule sits at the tool call.

ONLY AN INVOCATION IS JUDGED. The command is lexed the way a POSIX shell reads it (quotes, escapes,
`$(...)`, backticks, heredocs, separators, reserved words) and the executable position of every
simple command is found, after env assignments and through the wrappers in WRAPPERS, `sh -c`,
`eval`, `find -exec` and `rustup run`. `cargo` and `cargo-<sub>` binaries (`cargo-nextest`,
`cargo-clippy`) there, by any path, are invocations. A word that merely NAMES cargo — `rg cargo`,
`git commit -m "... cargo ..."`, a heredoc body inside `$(...)`, a `${X:-cargo}` default — is not,
and passes.

AN ALIAS IS THE COMMAND IT STANDS FOR. An array alias is every config file's array JOINED,
shallowest first, then `CARGO_ALIAS_<NAME>` (on the command, then the environment) appended; a
string alias is replaced by a deeper one and by the env var; a string meeting an array is refused.
Chains are followed, and a name cargo builds in is never expanded, so `cargo fmt` aliased to a
build is judged as that build. `--config alias.*` is refused.

AN INVOCATION MUST LAND INSIDE THE ROOT. Overrides are read from the RAW string (every flag in
TARGET_FLAGS, the same keys under `--config`, an assignment of any name in TARGET_VARS) and from
this process's environment; every one must be an absolute path inside the marker-verified root. A
target-dir override (CARGO_TARGET_DIR, CARGO_BUILD_TARGET_DIR, `--target-dir`, `--config
build.target-dir`) is coverage. Without one, cargo's config decides: the config file cargo reads in
each directory from the cwd up, then CARGO_HOME (`config` over `config.toml` when both exist),
`include`s followed, the deepest string per key winning. Its `build.target-dir` must land inside
the root, and a `build.build-dir` or `build.artifact-dir` any config sets must too.

REFUSED as undecidable or as removing coverage: an assignment of CARGO_HOME; `unset`, `export -n` or
`env -u` of CARGO_HOME or a TARGET_VARS name; `env -i` / `env -`; a cwd the tool call did not name;
`cd` / `pushd` / `popd` / `env -C` / `cargo -C` with no target-dir override; an unreadable config; a
command name built from a value this cannot evaluate; `eval` of a runtime value; `arch -c` /
`arch -d` as for `env -i` / `env -u`; a shell reading its
script from stdin (`... | sh`, `bash <<EOF`) in a string that names cargo; a string that does not lex.

KNOWN OPEN, and this list is the ones that have been LOOKED FOR, never a proof there are no others:
- a program that runs cargo itself — a script (`bash gate.sh`, `source x`), `make`, `pnpm tauri`,
  `cross`, `wasm-pack`, `maturin` — or runs a command it is handed that WRAPPERS does not name
  (`parallel`, `watchexec`, `hyperfine`, `nix-shell --run`); no string can decide those;
- an alias or shell function defined OUTSIDE the command (the user's shell profile), and a glob
  standing for the name (`carg? build`);
- an assignment credited without proving it reaches cargo: `CARGO_TARGET_DIR=<in-root>; cargo build`
  is allowed although a bare assignment is not exported, and a prefix assignment binds only the one
  command it prefixes;
- an assignment made by `read` or `printf -v` (of CARGO_TARGET_DIR, CARGO_ALIAS_*, any name) is not
  seen;
- a command name known only at runtime is denied even when it cannot be cargo; loosening it is owed
  a decision;
- a command that relocates into an UNCOVERED directory while it also carries a target-dir override,
  whose config `build-dir` / `artifact-dir` is then not read; after any relocation, aliases are read
  from the tool call's cwd, not the directory cargo runs in;
- a payload that is not JSON, which is allowed.
`reap.py sweep` remains the backstop.
"""

import codecs
import json
import os
import re
import sys
import tomllib

HOOKS = os.path.dirname(os.path.abspath(__file__))
TOOLS = os.path.join(os.path.dirname(HOOKS), "tools")
VAR = "CARGO_TARGET_DIR"
HOME_VAR = "CARGO_HOME"
# Every env name cargo reads for an artefact location. All are checked; none may point outside.
TARGET_VARS = (VAR, "CARGO_BUILD_TARGET_DIR", "CARGO_BUILD_BUILD_DIR", "CARGO_BUILD_ARTIFACT_DIR")
# Names whose removal or reassignment changes where a build lands without naming a path.
PROTECTED_VARS = TARGET_VARS + (HOME_VAR,)
# Every flag that names one. `--artifact-dir` copies FINAL artefacts anywhere the caller likes;
# `--out-dir` is its older spelling.
TARGET_FLAGS = ("--target-dir", "--build-dir", "--artifact-dir", "--out-dir")
# The keys those flags carry under `--config`.
TARGET_CONFIG_KEYS = ("target-dir", "build-dir", "artifact-dir", "out-dir")
# The keys a config FILE may set for an artefact location.
FILE_KEYS = ("target-dir", "build-dir", "artifact-dir")
# Sources whose value is the FINAL target dir; only these make coverage without a config.
TARGET_SOURCES = (VAR, "CARGO_BUILD_TARGET_DIR", "--target-dir", "--config target-dir")
QUOTED = r"\"[^\"]*\"|'[^']*'"
ASSIGN = re.compile(r"(?:^|[\s;&|(){}<>'\"`])([A-Za-z_][A-Za-z0-9_]*)=("
                    + QUOTED + r"|[^\s;&|(){}<>]*)")
FLAG = re.compile(r"(" + "|".join(TARGET_FLAGS) + r")(?:=|\s+)(" + QUOTED + r"|[^\s;&|(){}<>]+)?")
CONFIG_FLAG = re.compile(r"--config(?:=|\s+)(" + QUOTED + r"|[^\s;&|(){}<>]+)?")
EXPAND = re.compile(r"\$\{([A-Za-z_][A-Za-z0-9_]*)\}|\$([A-Za-z_][A-Za-z0-9_]*)")
UNRESOLVABLE = re.compile(r"[$`]")
# A cargo token anywhere in the raw string: used ONLY where the string cannot be lexed or a shell
# reads its script from stdin, so a mention there is the one signal left.
CARGO_WORD = re.compile(r"(?:^|[^\w.-])(?:[\w./-]*/)?cargo(?:-[a-z][a-z0-9-]*)?(?![\w.])")
CARGO_BIN = re.compile(r"cargo(?:-[a-z][a-z0-9-]*)?")
READ_ONLY_SUBS = frozenset({"fmt", "locate-project", "--version", "-V", "--help", "-h", "--list"})
READ_ONLY_BINS = frozenset({"cargo-fmt"})
NAME = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
ASSIGN_WORD = re.compile(r"[A-Za-z_][A-Za-z0-9_]*(?:\[[^\]]*\])?\+?=")
RESERVED = frozenset({"if", "then", "else", "elif", "fi", "do", "done", "while", "until", "for",
                      "case", "esac", "in", "{", "}", "!", "function", "select", "[[", "]]"})
SHELLS = frozenset({"sh", "bash", "zsh", "dash", "ksh", "mksh", "fish", "ash"})
# Shell options that take a value, so the value is not mistaken for a script path.
SHELL_ARG_OPTS = frozenset({"-o", "+o", "-O", "+O", "--rcfile", "--init-file"})
# wrapper -> (options taking a value, positionals before the wrapped command)
WRAPPERS = {
    "time": ({"-f", "-o", "--format", "--output"}, 0),
    "timeout": ({"-s", "-k", "--signal", "--kill-after"}, 1),
    "gtimeout": ({"-s", "-k", "--signal", "--kill-after"}, 1),
    "nice": ({"-n", "--adjustment"}, 0),
    "nohup": (set(), 0),
    "setsid": (set(), 0),
    "sudo": ({"-u", "-g", "-C", "-h", "-p", "-U", "-r", "-t", "-D", "-R", "-T", "--user",
              "--group", "--close-from", "--host", "--prompt", "--other-user", "--role", "--type",
              "--chdir", "--chroot", "--command-timeout"}, 0),
    "doas": ({"-u", "-C"}, 0),
    "exec": ({"-a"}, 0),
    "builtin": (set(), 0),
    "stdbuf": ({"-i", "-o", "-e", "--input", "--output", "--error"}, 0),
    "caffeinate": ({"-t", "-w"}, 0),
    "ionice": ({"-c", "-n", "-p", "--class", "--classdata"}, 0),
    "xargs": ({"-I", "-L", "-n", "-P", "-s", "-E", "-d", "-a", "--max-args", "--max-procs",
               "--arg-file", "--delimiter", "--replace", "--eof", "--max-chars", "--max-lines",
               "--process-slot-var"}, 0),
    "env": ({"-u", "-C", "-S", "-P", "--unset", "--chdir", "--split-string"}, 0),
    "command": (set(), 0),
    "watch": ({"-n", "--interval", "-d"}, 0),
    "unbuffer": (set(), 0),
    "chronic": (set(), 0),
    # macOS: `-arm64`, `-x86_64`, `-arch <name>`, `-e VAR=v`, `-d VAR`, `-c` (clear env).
    "arch": ({"-arch", "-e", "-d"}, 0),
}
# Wrappers whose single-dash options are whole words, never clusters of letters.
WORD_OPTION_WRAPPERS = frozenset({"arch"})
RELOCATORS = frozenset({"cd", "pushd", "popd"})
MAX_DEPTH = 8


class Undecidable(Exception):
    """A value this cannot resolve. Carries the reason a denial should print."""


def _scratch_root():
    """The marker-verified scratch root, or a reason it cannot be resolved."""
    sys.path.insert(0, TOOLS)
    try:
        import reap
    except Exception as e:  # noqa: BLE001
        return None, f"reap.py could not be imported ({e})"
    try:
        return reap.scratch_root(), None
    except Exception as e:  # noqa: BLE001
        return None, str(e)


# ---------------------------------------------------------------------------------------------
# Lexing: words keep their unquoted text, whether a runtime value shaped them, and the bodies of
# every command substitution inside them, which are commands in their own right.


class Word:
    __slots__ = ("text", "template", "dynamic", "subs")

    def __init__(self):
        self.text = ""        # the literal a shell passes, runtime parts left out
        self.template = ""    # the literal with simple $NAME kept as ${NAME}, for expansion
        self.dynamic = False  # a runtime value other than a simple $NAME shaped it
        self.subs = []        # command strings run to produce parts of it

    def add(self, s):
        self.text += s
        self.template += s.replace("$", "\x00")


OPS = ("&&", "||", ";;&", ";;", ";&", "|&", "&>>", "&>", ">>", "<<<", "<<-", "<<", ">&", "<&",
       ">|", "<>", ";", "&", "|", "(", ")", "<", ">", "\n")
REDIRECTS = frozenset({"&>>", "&>", ">>", "<<<", "<<-", "<<", ">&", "<&", ">|", "<>", "<", ">"})
SEPARATORS = frozenset({"&&", "||", ";;&", ";;", ";&", "|&", ";", "&", "|", "(", ")", "\n"})


def _heredoc_delim(s, i):
    """(delimiter Word, whether it was quoted, index after it) for a `<<` operator ending at `i`."""
    while i < len(s) and s[i] in " \t":
        i += 1
    delim = Word()
    start = i
    while i < len(s) and s[i] not in " \t\n;&|<>()":
        if s[i] in "'\"":
            end = s.find(s[i], i + 1)
            if end < 0:
                raise Undecidable("an unterminated heredoc delimiter")
            delim.add(s[i + 1:end])
            i = end + 1
        elif s[i] == "\\":
            delim.add(s[i + 1:i + 2])
            i += 2
        else:
            delim.add(s[i])
            i += 1
    return delim, any(q in s[start:i] for q in "'\"\\"), i


def _heredoc_bodies(s, i, pending):
    """([(body, quoted)], index after the last closing line) for `pending` bodies starting at `i`."""
    bodies = []
    for delim, strip, quoted in pending:
        lines, found = [], False
        while i < len(s):
            j = s.find("\n", i)
            line = s[i:] if j < 0 else s[i:j]
            i = len(s) if j < 0 else j + 1
            if (line.lstrip("\t") if strip else line) == delim:
                found = True
                break
            lines.append(line)
        if not found:
            raise Undecidable(f"a heredoc with no closing `{delim}`")
        bodies.append(("\n".join(lines), quoted))
    return bodies, i


def _match_close(s, i, open_ch, close_ch, commands=False):
    """Index just past the `close_ch` matching an `open_ch` already consumed before `i`.

    `commands`: the span is shell commands (`$(...)`, `<(...)`), so a heredoc body or a comment in
    it is text, and an apostrophe or bracket there must not unbalance the scan.
    """
    depth, pending, start = 1, [], i
    while i < len(s):
        c = s[i]
        if c == "\n" and pending:
            _, i = _heredoc_bodies(s, i + 1, pending)
            pending = []
            continue
        if commands and c == "#" and (i == start or s[i - 1] in " \t\n;&|()"):
            j = s.find("\n", i)
            i = len(s) if j < 0 else j
            continue
        if commands and s.startswith("<<<", i):
            i += 3
            continue
        if commands and s.startswith("<<", i):
            strip = s.startswith("<<-", i)
            delim, quoted, i = _heredoc_delim(s, i + (3 if strip else 2))
            pending.append((delim.text, strip, quoted))
            continue
        if c == "\\":
            i += 2
            continue
        if c == "'":
            j = s.find("'", i + 1)
            if j < 0:
                raise Undecidable("an unterminated single quote")
            i = j + 1
            continue
        if c == '"':
            i = _dq_end(s, i + 1)
            continue
        if c == "`":
            j = _bq_end(s, i + 1)
            i = j
            continue
        if c == open_ch:
            depth += 1
        elif c == close_ch:
            depth -= 1
            if depth == 0:
                return i + 1
        i += 1
    raise Undecidable(f"an unterminated `{open_ch}`")


def _bq_end(s, i):
    while i < len(s):
        if s[i] == "\\":
            i += 2
            continue
        if s[i] == "`":
            return i + 1
        i += 1
    raise Undecidable("an unterminated backtick")


def _dq_end(s, i):
    while i < len(s):
        c = s[i]
        if c == "\\":
            i += 2
            continue
        if c == '"':
            return i + 1
        if c == "`":
            i = _bq_end(s, i + 1)
            continue
        if s.startswith("$((", i):
            i = _match_close(s, i + 3, "(", ")")
            continue
        if s.startswith("$(", i):
            i = _match_close(s, i + 2, "(", ")", commands=True)
            continue
        if s.startswith("${", i):
            i = _match_close(s, i + 2, "{", "}")
            continue
        i += 1
    raise Undecidable("an unterminated double quote")


def _dollar(s, i, word):
    """Consume a `$` form at `s[i]`; return the index after it."""
    if s.startswith("$((", i):
        end = _match_close(s, i + 3, "(", ")")
        word.subs.append(s[i + 3:end - 1])
        word.dynamic = True
        if end < len(s) and s[end] == ")":
            end += 1
        return end
    if s.startswith("$(", i):
        end = _match_close(s, i + 2, "(", ")", commands=True)
        word.subs.append(s[i + 2:end - 1])
        word.dynamic = True
        return end
    if s.startswith("${", i):
        end = _match_close(s, i + 2, "{", "}")
        inner = s[i + 2:end - 1]
        if NAME.fullmatch(inner):
            word.template += "${" + inner + "}"
        else:
            # A parameter expansion is a value, not a command; only substitutions inside it run.
            word.subs.extend(_substitutions(inner))
            word.dynamic = True
        return end
    m = NAME.match(s, i + 1)
    if m:
        word.template += "${" + m.group(0) + "}"
        return m.end()
    if i + 1 < len(s) and (s[i + 1].isdigit() or s[i + 1] in "@*#?$!-"):
        word.dynamic = True
        return i + 2
    word.add("$")
    return i + 1


def _double_quoted(s, i, word):
    """Consume the body of a double-quoted span starting after its opening quote."""
    while i < len(s):
        c = s[i]
        if c == '"':
            return i + 1
        if c == "\\" and i + 1 < len(s):
            nxt = s[i + 1]
            if nxt in '$`"\\':
                word.add(nxt)
            elif nxt != "\n":
                word.add("\\" + nxt)
            i += 2
            continue
        if c == "`":
            end = _bq_end(s, i + 1)
            word.subs.append(s[i + 1:end - 1])
            word.dynamic = True
            i = end
            continue
        if c == "$":
            i = _dollar(s, i, word)
            continue
        word.add(c)
        i += 1
    raise Undecidable("an unterminated double quote")


def lex(s):
    """Tokens of `s`: Word or operator string. Heredoc bodies become ('heredoc', body, quoted)."""
    tokens, pending, i = [], [], 0
    word = None

    def flush():
        nonlocal word
        if word is not None:
            tokens.append(word)
            word = None

    while i < len(s):
        c = s[i]
        if c == "\n":
            flush()
            tokens.append("\n")
            i += 1
            bodies, i = _heredoc_bodies(s, i, pending)
            tokens.extend(("heredoc", body, quoted) for body, quoted in bodies)
            pending = []
            continue
        if c in " \t":
            flush()
            i += 1
            continue
        if c == "#" and word is None:
            j = s.find("\n", i)
            i = len(s) if j < 0 else j
            continue
        if c == "\\":
            if i + 1 < len(s) and s[i + 1] == "\n":
                i += 2
                continue
            word = word or Word()
            if i + 1 < len(s):
                word.add(s[i + 1])
            i += 2
            continue
        if c in "<>" and i + 1 < len(s) and s[i + 1] == "(":
            word = word or Word()
            end = _match_close(s, i + 2, "(", ")", commands=True)
            word.subs.append(s[i + 2:end - 1])
            word.dynamic = True
            i = end
            continue
        op = next((o for o in OPS if s.startswith(o, i)), None)
        if op:
            # A digit run just before a redirect is its fd, not a word.
            if op in REDIRECTS and word is not None and word.text.isdigit() and not word.dynamic \
                    and not word.subs:
                word = None
            flush()
            tokens.append(op)
            i += len(op)
            if op in ("<<", "<<-"):
                delim, quoted, i = _heredoc_delim(s, i)
                pending.append((delim.text, op == "<<-", quoted))
                tokens.append(delim)
            continue
        word = word or Word()
        if c == "'":
            j = s.find("'", i + 1)
            if j < 0:
                raise Undecidable("an unterminated single quote")
            word.add(s[i + 1:j])
            i = j + 1
        elif c == '"':
            i = _double_quoted(s, i + 1, word)
        elif c == "$" and s.startswith("$'", i):
            j = i + 2
            while j < len(s) and s[j] != "'":
                j += 2 if s[j] == "\\" else 1
            if j >= len(s):
                raise Undecidable("an unterminated $'...' quote")
            try:
                word.add(codecs.decode(s[i + 2:j], "unicode_escape"))
            except (UnicodeDecodeError, ValueError):
                word.dynamic = True
            i = j + 1
        elif c == "$" and s.startswith('$"', i):
            i = _double_quoted(s, i + 2, word)
        elif c == "$":
            i = _dollar(s, i, word)
        elif c == "`":
            end = _bq_end(s, i + 1)
            word.subs.append(s[i + 1:end - 1])
            word.dynamic = True
            i = end
        else:
            word.add(c)
            i += 1
    flush()
    if pending:
        raise Undecidable("a heredoc with no body")
    return tokens


# ---------------------------------------------------------------------------------------------
# Finding invocations.


class Analysis:
    def __init__(self):
        self.invocations = []     # (binary name, [arg texts])
        self.undecidable = []     # reasons an invocation may be hidden
        self.stdin_shell = False  # a shell reads its script from stdin or a heredoc
        self.relocates = False
        self.env_cleared = False
        self.unset = set()


def _substitutions(body):
    """Command substitutions that run inside an unquoted heredoc body or a `${...}` expansion."""
    w, i = Word(), 0
    while i < len(body):
        c = body[i]
        if c == "\\":
            i += 2
        elif c == "`":
            end = _bq_end(body, i + 1)
            w.subs.append(body[i + 1:end - 1])
            i = end
        elif c == "$":
            i = _dollar(body, i, w)
        else:
            i += 1
    return w.subs


# Stands for a word this cannot evaluate; a command name, script or wrapped command holding it is
# undecidable.
UNKNOWN = "\x01"


def _word_value(word, assigned):
    """The text a shell passes for this word, or UNKNOWN."""
    if word.dynamic:
        return UNKNOWN
    if "\x00" not in word.template and "${" not in word.template:
        return word.text
    try:
        return _expand(word.template.replace("\x00", "$"), assigned)
    except Undecidable:
        return UNKNOWN


def _is_option(text):
    return len(text) > 1 and text[0] == "-"


def _split_wrapper(name, args):
    """(argv of the wrapped command, [(option, value)], an option this does not know was seen).

    An unknown option might take a value, and then the word read as the wrapped command is that
    value; the caller treats that as undecidable when a cargo binary appears later on the line.
    """
    with_arg, positionals = WRAPPERS[name]
    opts, unknown, i = [], False, 0
    while i < len(args):
        a = args[i]
        nxt = args[i + 1] if i + 1 < len(args) else ""
        if a == "--":
            i += 1
            break
        if ASSIGN_WORD.match(a) and name in ("env", "sudo"):
            i += 1
            continue
        if name == "env" and a == "-":
            opts.append(("-", ""))
            i += 1
            continue
        if not _is_option(a):
            break
        if a.startswith("--") or name in WORD_OPTION_WRAPPERS:
            flag, eq, glued = a.partition("=")
            if flag in with_arg and not eq:
                opts.append((flag, nxt))
                i += 2
                continue
            opts.append((flag, glued))
            # `arch`'s every other option is an architecture name or `-c`/`-h`, none taking a value.
            unknown = unknown or (flag not in with_arg and name not in WORD_OPTION_WRAPPERS)
            i += 1
            continue
        # A short option, or a cluster of them: the first value-taking one ends the cluster, taking
        # the rest of the word or else the next word as its value.
        for k in range(1, len(a)):
            flag = "-" + a[k]
            if flag in with_arg:
                if k + 1 < len(a):
                    opts.append((flag, a[k + 1:]))
                    i += 1
                else:
                    opts.append((flag, nxt))
                    i += 2
                break
            opts.append((flag, ""))
            unknown = True
        else:
            i += 1
    rest = args[i + positionals:]
    # `time` is a reserved word and binds a following assignment as a prefix; reading every
    # wrapper that way only ever finds more invocations, never fewer.
    k = 0
    while k < len(rest) and ASSIGN_WORD.match(rest[k]):
        k += 1
    return rest[k:], opts, unknown


def _dispatch(argv, assigned, out, depth):
    """Record what running `argv` (already-resolved texts) invokes."""
    if not argv:
        return
    if UNKNOWN in argv[0]:
        out.undecidable.append("a command name built from a value this cannot evaluate")
        return
    base = os.path.basename(argv[0])
    args = argv[1:]
    if CARGO_BIN.fullmatch(base):
        out.invocations.append((base, args))
        if base == "cargo":
            for a in args:
                if a == "--":
                    break
                if a == "-C" or a.startswith("--chdir") or (a.startswith("-C") and len(a) > 2):
                    out.relocates = True
        return
    if base in RELOCATORS:
        out.relocates = True
        return
    if base == "unset":
        out.unset.update(a for a in args if not _is_option(a))
        return
    if base == "export" and "-n" in args:
        out.unset.update(a for a in args if not _is_option(a))
        return
    if base == "eval":
        _analyze(" ".join(args), assigned, out, depth + 1)
        return
    if base in SHELLS:
        _shell(args, assigned, out, depth)
        return
    if base == "find":
        for k, a in enumerate(args):
            if a in ("-exec", "-execdir", "-ok", "-okdir"):
                rest = args[k + 1:]
                end = next((j for j, x in enumerate(rest) if x in (";", "+")), len(rest))
                _dispatch(rest[:end], assigned, out, depth)
        return
    if base == "rustup":
        if args[:1] == ["run"]:
            rest = [a for a in args[1:] if not _is_option(a)]
            _dispatch(rest[1:], assigned, out, depth)
        return
    if base in WRAPPERS:
        rest, opts, unknown = _split_wrapper(base, args)
        flags = {f for f, _ in opts}
        if base == "command" and flags & {"-v", "-V"}:
            return
        if base == "env":
            if flags & {"-i", "--ignore-environment", "-"}:
                out.env_cleared = True
            for f, v in opts:
                if f in ("-u", "--unset"):
                    out.unset.add(v)
                if f in ("-C", "--chdir"):
                    out.relocates = True
                if f in ("-S", "--split-string"):
                    _analyze(v + " " + " ".join(rest), assigned, out, depth + 1)
                    return
        if base == "arch":
            if "-c" in flags:
                out.env_cleared = True
            out.unset.update(v for f, v in opts if f == "-d")
        if base == "watch":
            _analyze(" ".join(rest), assigned, out, depth + 1)
            return
        before = len(out.invocations)
        _dispatch(rest, assigned, out, depth)
        if unknown and len(out.invocations) == before \
                and any(CARGO_BIN.fullmatch(os.path.basename(a)) for a in args):
            out.undecidable.append(f"`{base}` was given an option this cannot read, ahead of cargo")


def _shell(args, assigned, out, depth):
    i = 0
    while i < len(args):
        a = args[i]
        if a == "--" or a == "-":
            i += 1
            break
        if a in SHELL_ARG_OPTS:
            i += 2
            continue
        if a[:1] in "-+" and len(a) > 1:
            if not a.startswith("--") and "c" in a[1:]:
                script = next((x for x in args[i + 1:] if not _is_option(x)), None)
                if script is None:
                    out.undecidable.append("`-c` was given no command string")
                else:
                    _analyze(script, assigned, out, depth + 1)
                return
            if not a.startswith("--") and "s" in a[1:]:
                out.stdin_shell = True
                return
            i += 1
            continue
        break
    if i >= len(args):
        out.stdin_shell = True


def _analyze(command, assigned, out, depth):
    if depth > MAX_DEPTH:
        out.undecidable.append(f"commands nested deeper than {MAX_DEPTH} levels")
        return
    tokens = lex(command)
    simple, redirect_next, heredoc_ops = [], False, []

    def close():
        nonlocal simple, heredoc_ops
        if simple:
            _simple(simple, heredoc_ops, assigned, out, depth)
        simple, heredoc_ops = [], []

    for tok in tokens:
        if isinstance(tok, tuple):
            _, body, quoted = tok
            if not quoted:
                for sub in _substitutions(body):
                    _analyze(sub, assigned, out, depth + 1)
            continue
        if isinstance(tok, str):
            if tok in REDIRECTS:
                redirect_next = True
                heredoc_ops.append(tok)
                continue
            close()
            continue
        for sub in tok.subs:
            _analyze(sub, assigned, out, depth + 1)
        if redirect_next:
            redirect_next = False
            continue
        simple.append(tok)
    close()


def _simple(words, redirects, assigned, out, depth):
    argv = []
    for w in words:
        if not argv:
            plain = not w.dynamic and "${" not in w.template
            if plain and w.text in RESERVED:
                continue
            if ASSIGN_WORD.match(w.text):
                continue
        argv.append(_word_value(w, assigned))
    if not argv:
        return
    if os.path.basename(argv[0]) in SHELLS and any(r in ("<<", "<<-", "<<<", "<") for r in redirects):
        # A shell with a heredoc or input redirect reads its script from it, unless -c says otherwise.
        if not any(a[:1] == "-" and "c" in a[1:] and not a.startswith("--") for a in argv[1:]):
            out.stdin_shell = True
            return
    _dispatch(argv, assigned, out, depth)


def analyze(command):
    """What `command` invokes, read without running it."""
    out = Analysis()
    _analyze(command, _assignments(command), out, 0)
    return out


# ---------------------------------------------------------------------------------------------
# Overrides.


def _unquote(raw):
    if len(raw) >= 2 and raw[0] == raw[-1] and raw[0] in "\"'":
        return raw[1:-1]
    return raw


def _expand(value, assigned):
    """`value` with $VAR / ${VAR} taken from `assigned` then the environment.

    An unset name, or anything else a shell would evaluate, raises: a guard that guesses at a path
    is a guard that lets a build land somewhere nobody chose.
    """

    def one(m):
        name = m.group(1) or m.group(2)
        if name in assigned:
            if assigned[name] is None:
                raise Undecidable(f"`${name}` was assigned a value this cannot evaluate")
            return assigned[name]
        if name in os.environ:
            return os.environ[name]
        raise Undecidable(f"`${name}` is not set in this environment")

    expanded = EXPAND.sub(one, value)
    if UNRESOLVABLE.search(expanded):
        raise Undecidable(f"{value!r} holds a substitution this cannot evaluate")
    return expanded


def _assignments(command):
    """Every `NAME=value` in the raw string, later ones winning; unresolvable values map to None.

    Read from the RAW string, so an override wrapped in a string an inner shell will run is seen
    exactly as a bare one is.
    """
    assigned = {}
    for m in ASSIGN.finditer(command):
        name, raw = m.group(1), _unquote(m.group(2))
        try:
            assigned[name] = _expand(raw, assigned)
        except Undecidable:
            assigned[name] = None
    return assigned


def _resolve(source, raw, assigned):
    try:
        return (source, _expand(_unquote(raw), assigned), None)
    except Undecidable as e:
        return (source, None, str(e))


def _config_sources(raw, assigned):
    """What a single `--config` value says about an artefact location."""
    if not raw:
        return [("--config", None, "`--config` was given no value")]
    if not re.search(r"[a-z-]+\s*=", raw):
        return [("--config", None, f"`--config {raw}` names a config file this cannot read, and a "
                                   "config file can set build.target-dir")]
    if re.search(r"\balias\b", raw):
        return [("--config", None, f"`--config {raw}` defines an alias, which can turn any "
                                   "subcommand into a build")]
    out = []
    for key in TARGET_CONFIG_KEYS:
        if not re.search(r"\b" + key + r"\b", raw):
            continue
        m = re.search(r"\b" + key + r"\b\s*=\s*['\"]([^'\"]*)['\"]", raw)
        if not m:
            out.append((f"--config {key}", None,
                        f"`--config` sets {key} to a value this cannot read"))
        else:
            out.append(_resolve(f"--config {key}", m.group(1), assigned))
    return out


def overrides(command, assigned=None):
    """Every artefact location this command names, as (source, value, reason).

    The flag outranks the environment and the environment outranks the config file, so all three are
    read and none is trusted to lose. A source this cannot resolve carries its reason instead of a
    value, and a reason denies.
    """
    assigned = _assignments(command) if assigned is None else assigned
    out = []
    for name in TARGET_VARS:
        if name in assigned:
            value = assigned[name]
            out.append((name, None, f"{name} holds a value this cannot evaluate")
                       if value is None else (name, value, None))
        elif name in os.environ:
            out.append((f"{name} (environment)", os.environ[name], None))
    return out + flag_overrides(command, assigned)


def flag_overrides(command, assigned):
    """The artefact locations the flags and `--config` values in `command` name."""
    out = []
    for m in FLAG.finditer(command):
        flag, raw = m.group(1), m.group(2)
        out.append((flag, None, f"`{flag}` was given no value") if raw is None
                   else _resolve(flag, raw, assigned))
    for m in CONFIG_FLAG.finditer(command):
        out.extend(_config_sources(_unquote(m.group(1) or ""), assigned))
    return out


def _inside(path, root):
    real = os.path.realpath(path)
    return real == root or real.startswith(root.rstrip(os.sep) + os.sep)


# ---------------------------------------------------------------------------------------------
# Config files.


def _include_paths(path, data):
    """[(absolute include path, optional)] from `path`'s `include` key, or raise Undecidable.

    Cargo errors on a malformed include, so refusing one costs no build that could have run.
    """
    raw = data.get("include")
    if raw is None:
        return []
    if not isinstance(raw, list):
        raise Undecidable(f"{path} sets include to {raw!r}, which is not an array")
    out = []
    for item in raw:
        if isinstance(item, str):
            rel, optional = item, False
        elif isinstance(item, dict) and isinstance(item.get("path"), str):
            rel, optional = item["path"], item.get("optional", False)
            if not isinstance(optional, bool):
                raise Undecidable(f"{path} include {item!r} has a non-boolean optional")
        else:
            raise Undecidable(f"{path} include entry {item!r} is not a path")
        if not rel.endswith(".toml"):
            raise Undecidable(f"{path} includes {rel!r}; cargo accepts only .toml includes")
        out.append((os.path.join(os.path.dirname(path), rel), optional))
    return out


def _config_keys(path, chain=()):
    """({key: absolute path} for FILE_KEYS cargo takes from the config at `path`, unread reason).

    Follows `include` the way cargo merges it: included files load left to right, later ones win,
    and the file's own keys win over all of them. Anything in that tree this cannot read — a missing
    required include, bad TOML, a cycle — is a reason, because an unread file may carry a key.
    A relative value resolves against the PARENT of the directory of the file that set it, which is
    what cargo does for included and probed files alike.
    """
    real = os.path.realpath(path)
    if real in chain:
        return None, f"{path} includes itself through {' -> '.join(chain)}"
    try:
        with open(path, "rb") as fh:
            data = tomllib.load(fh)
        includes = _include_paths(path, data)
    except (OSError, ValueError) as e:
        return None, f"{path} cannot be read as TOML ({e})"
    except Undecidable as e:
        return None, str(e)
    found = {}
    try:
        for inc, optional in includes:
            if not os.path.isfile(inc):
                if optional:
                    continue
                return None, f"{path} requires include {inc}, which does not exist"
            keys, why = _config_keys(inc, chain + (real,))
            if why:
                return None, why
            for key, entry in keys.items():
                _merge(found, key, entry)
        build = data.get("build", {})
        if not isinstance(build, dict):
            return None, f"{path} sets build to {build!r}, which is not a table"
        base = os.path.dirname(os.path.dirname(path))
        for key in FILE_KEYS:
            value = build.get(key)
            if value is None:
                continue
            if not isinstance(value, str):
                return None, f"{path} sets build.{key} to {value!r}, which is not a path"
            if "{" in value:
                return None, f"{path} sets build.{key}={value!r}, a template this cannot resolve"
            _merge(found, key, (value if os.path.isabs(value) else os.path.join(base, value), path))
        aliases = data.get("alias", {})
        if not isinstance(aliases, dict):
            return None, f"{path} sets alias to {aliases!r}, which is not a table"
        for name, value in aliases.items():
            if not (isinstance(value, str)
                    or isinstance(value, list) and all(isinstance(v, str) for v in value)):
                return None, f"{path} sets alias.{name} to {value!r}, which is not a command"
            _merge(found, ("alias", name), (value, path))
    except Undecidable as e:
        return None, str(e)
    return found, None


def _merge(found, key, entry):
    """Merge `entry` (value, file) over `found[key]` as cargo does; `entry` has higher precedence.

    Arrays JOIN, lower precedence first; anything else is replaced. A string meeting an array is
    cargo's own error, so refusing it costs no build that could have run.
    """
    old = found.get(key)
    if old is not None:
        if isinstance(old[0], list) != isinstance(entry[0], list):
            raise Undecidable(f"{old[1]} and {entry[1]} set {key!r} as a string and an array, "
                              "which cargo refuses to merge")
        if isinstance(old[0], list):
            entry = (old[0] + entry[0], entry[1])
    found[key] = entry


def _config_file(directory):
    """The file cargo reads in `directory`: `config` when it exists, else `config.toml`."""
    for name in ("config", "config.toml"):
        path = os.path.join(directory, name)
        if os.path.isfile(path):
            return path
    return None


def _config_dirs(cwd):
    """Every directory cargo reads a config from, deepest first: cwd's ancestors, then CARGO_HOME."""
    out, d = [], os.path.realpath(cwd)
    while True:
        out.append(os.path.join(d, ".cargo"))
        parent = os.path.dirname(d)
        if parent == d:
            break
        d = parent
    out.append(os.environ.get(HOME_VAR) or os.path.join(os.path.expanduser("~"), ".cargo"))
    return out


def merged_config(cwd):
    """({key: (value, config file)} cargo takes from config at `cwd`, reason it cannot be read).

    Keys are FILE_KEYS and ("alias", name), merged shallowest first: a string from the DEEPEST
    config that sets it wins, so a shallower config cannot rescue a deeper one, and an array (an
    alias) is every file's array JOINED, shallowest first.
    """
    if not cwd or not os.path.isabs(cwd):
        return None, "the tool call named no working directory"
    found, seen = {}, set()
    paths = []
    for directory in _config_dirs(cwd):
        path = _config_file(directory)
        # CARGO_HOME under the cwd's ancestors is read once, at its ancestor's depth.
        if path is not None and os.path.realpath(path) not in seen:
            seen.add(os.path.realpath(path))
            paths.append(path)
    for path in reversed(paths):
        keys, why = _config_keys(path)
        if why:
            return None, why
        try:
            for key, entry in keys.items():
                _merge(found, key, entry)
        except Undecidable as e:
            return None, str(e)
    return found, None


def config_state(cwd, root):
    """({key: (path, config file)} for FILE_KEYS at `cwd`, reason it cannot be read or escapes).

    Every key that is set must land inside the root.
    """
    merged, why = merged_config(cwd)
    if why:
        return None, why
    found = {k: v for k, v in merged.items() if k in FILE_KEYS}
    for key, (target, path) in found.items():
        if not _inside(target, root):
            return None, (f"{path} sets build.{key}={target!r}, which is outside the declared "
                          f"scratch root {root}")
    return found, None


def covering_config(cwd, root):
    """(the config file whose build.target-dir redirects builds into `root`, reason there is none)."""
    found, why = config_state(cwd, root)
    if why:
        return None, why
    if "target-dir" not in found:
        return None, f"no cargo config at or above {cwd} sets build.target-dir"
    return found["target-dir"][1], None


# ---------------------------------------------------------------------------------------------


# Built-in subcommands: cargo ignores a user alias of the same name. Missing one here only makes
# the guard expand an alias cargo would ignore, which refuses more, never less.
BUILTINS = frozenset({
    "add", "bench", "build", "check", "clean", "config", "doc", "fetch", "fix",
    "generate-lockfile", "git-checkout", "help", "info", "init", "install", "locate-project",
    "login", "logout", "metadata", "new", "owner", "package", "pkgid", "publish", "read-manifest",
    "remove", "report", "run", "rustc", "rustdoc", "search", "test", "tree", "uninstall", "update",
    "vendor", "verify-project", "version", "yank"})
# Global options that take a value, so the value is not read as the subcommand.
CARGO_VALUE_OPTS = frozenset({"--config", "-Z", "-C", "--color", "--explain"})
ALIAS_ENV = "CARGO_ALIAS_"


def _subcommand(args):
    """(subcommand, its index) in cargo's argv after the binary, or (None, -1)."""
    i = 1 if args[:1] and args[0].startswith("+") else 0
    while i < len(args):
        a = args[i]
        if a == "--":
            break
        if a in CARGO_VALUE_OPTS:
            i += 2
            continue
        if _is_option(a):
            i += 1
            continue
        return a, i
    return None, -1


def expand_aliases(args, cwd, assigned):
    """(args with every alias expanded, the words aliases added) — cargo's own resolution.

    CARGO_ALIAS_<NAME> (the command's assignments, then the environment) has the highest precedence:
    over a config ARRAY its words are appended, over a config string or no config it replaces.
    """
    config = None
    seen, added = set(), []
    for _ in range(MAX_DEPTH):
        sub, k = _subcommand(args)
        if sub is None or sub in BUILTINS or sub in seen:
            return args, added
        if config is None:
            config, why = merged_config(cwd)
            if why:
                raise Undecidable(f"the aliases cargo would read cannot be: {why}")
        entry = config.get(("alias", sub))
        words = None
        if entry is not None:
            words = list(entry[0]) if isinstance(entry[0], list) else entry[0].split()
        env = ALIAS_ENV + sub.upper().replace("-", "_")
        if env in assigned:
            if assigned[env] is None:
                raise Undecidable(f"{env} holds a value this cannot evaluate")
            value = assigned[env]
        else:
            value = os.environ.get(env)
        if value is not None:
            words = words + value.split() if entry is not None and isinstance(entry[0], list) \
                else value.split()
        if words is None:
            return args, added
        seen.add(sub)
        added += words
        args = args[:k] + words + args[k + 1:]
    raise Undecidable(f"aliases nested deeper than {MAX_DEPTH} levels")


def _read_only(name, args):
    if name in READ_ONLY_BINS:
        return True
    if name != "cargo":
        return False
    rest = args[1:] if args[:1] and args[0].startswith("+") else args
    return bool(rest) and rest[0] in READ_ONLY_SUBS


def refusal(command, cwd):
    """Why this command must not run, or None."""
    try:
        found = analyze(command)
    except Undecidable as e:
        if not CARGO_WORD.search(command):
            return None
        return (f"this command names cargo and cannot be read ({e}), so whether it builds is "
                f"undecidable. Rewrite it plainly with {VAR}=<root>/hylla-gate-lane-<lane>.")
    if found.undecidable:
        return (f"whether this command runs cargo cannot be read: {found.undecidable[0]}. Name the "
                f"program literally, with {VAR}=<root>/hylla-gate-lane-<lane>.")
    if found.stdin_shell and CARGO_WORD.search(command):
        return ("a shell here reads its script from stdin, and the string names cargo, so what it "
                f"builds cannot be read. Run the command directly with {VAR}=<root>/"
                "hylla-gate-lane-<lane>.")
    if not found.invocations:
        return None
    root, root_error = _scratch_root()
    assigned = _assignments(command)
    named = overrides(command, assigned)
    invocations = []
    for name, args in found.invocations:
        if name == "cargo":
            try:
                args, added = expand_aliases(args, cwd, assigned)
            except Undecidable as e:
                return (f"what this cargo command runs cannot be read: {e}. Run the subcommand the "
                        f"alias stands for, with {VAR}=<root>/hylla-gate-lane-<lane>.")
            if added:
                named += [(f"alias {s}", t, w) for s, t, w in flag_overrides(" ".join(added),
                                                                               assigned)]
                if any(a == "-C" or a.startswith("-C") or a.startswith("--chdir") for a in added):
                    found.relocates = True
        invocations.append((name, args))
    for source, target, why in named:
        if why:
            return (f"{source} could not be resolved: {why}. Pass it as a literal absolute "
                    "path under the declared scratch root.")
        if root_error:
            return (f"{source}={target!r} cannot be checked: the declared scratch root does "
                    f"not resolve: {root_error}.")
        if not os.path.isabs(target):
            return (f"{source}={target!r} is relative: it resolves against a working dir this "
                    f"cannot see. Use an absolute path under {root}.")
        if not _inside(target, root):
            return (f"{source}={target!r} is outside the declared scratch root {root}. Build "
                    "scratch goes on the declared volume and nowhere else — a target dir "
                    "elsewhere is invisible to `reap.py sweep` and fills the boot disk. "
                    f"Use {root}/hylla-gate-lane-<lane> (or -mut-<unit>).")
    if all(_read_only(name, args) for name, args in invocations):
        return None
    if HOME_VAR in assigned:
        return (f"this command assigns {HOME_VAR}, which moves the config cargo reads and so where "
                f"it builds. Drop the assignment, or set {VAR} under the scratch root.")
    removed = sorted(found.unset & set(PROTECTED_VARS))
    if removed:
        return (f"this command unsets {', '.join(removed)}, removing the coverage it is judged by. "
                f"Set {VAR} under the scratch root instead.")
    if found.env_cleared:
        return ("`env -i` clears the environment cargo is judged by, so where it builds cannot "
                f"be read. Set {VAR} under the scratch root on the cargo command itself.")
    if root_error:
        return (f"the declared scratch root does not resolve: {root_error}. Declare it, then set "
                f"{VAR}=<root>/hylla-gate-lane-<lane> on this command.")
    target_overridden = any(source.split(" (")[0].removeprefix("alias ") in TARGET_SOURCES
                            for source, _, _ in named)
    if found.relocates:
        if target_overridden:
            return None
        return ("this command moves the working directory, so the cargo config that would "
                f"carry the default cannot be read from here. Set {VAR} to a dir under {root} "
                "on this command.")
    state, why = config_state(cwd, root)
    if why:
        return (f"{why}. A build must land under the declared scratch root. Set "
                f"{VAR}={root}/hylla-gate-lane-<lane> on this command.")
    if target_overridden or "target-dir" in state:
        return None
    return (f"no {VAR}, and no cargo config at or above {cwd} sets build.target-dir. A build with "
            f"no declared target dir fills whatever disk it lands on. Set "
            f"{VAR}={root}/hylla-gate-lane-<lane> on this command.")


def main():
    try:
        event = json.load(sys.stdin)
    except Exception:  # noqa: BLE001
        return 0
    if event.get("tool_name") != "Bash":
        return 0
    # A hook that crashes lets the call through, so a crash is a refusal like any other undecidable.
    try:
        why = refusal((event.get("tool_input") or {}).get("command", "") or "", event.get("cwd"))
    except Exception as e:  # noqa: BLE001
        why = f"cargo_target_guard could not decide ({type(e).__name__}: {e}); refusing."
    if not why:
        return 0
    print(json.dumps({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": why,
    }}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
