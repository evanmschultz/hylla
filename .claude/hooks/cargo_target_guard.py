"""Refuse a cargo invocation whose build artefacts would land outside the declared scratch root, or
that compiles with no CPU bound.

Build output outside CASCADE_SCRATCH_ROOT is invisible to `reap.py sweep` and fills the boot disk; a
rule in a brief did not stop agents building into session scratch, so the rule sits at the tool call.

ONLY AN INVOCATION IS JUDGED. The command is lexed the way a POSIX shell reads it (quotes, escapes,
`$(...)`, backticks, heredocs, separators, reserved words) and the executable position of every
simple command is found, after env assignments and through the wrappers in WRAPPERS, `sh -c`,
`eval`, `find -exec`, `rustup run` and the value of an `alias`. `cargo` and `cargo-<sub>` binaries
(`cargo-nextest`, `cargo-clippy`) there, by any path, are invocations. A word that merely NAMES cargo — `rg cargo`,
`git commit -m "... cargo ..."`, a heredoc body inside `$(...)`, a `${X:-cargo}` default — is not,
and passes. A `case` subject and its patterns are matched, never run, so a runtime value there is
not a command name; each arm's body is read as commands, and a `case` this cannot read to its
`esac` is refused.

AN ALIAS IS THE COMMAND IT STANDS FOR. An array alias is every config file's array JOINED,
shallowest first, then `CARGO_ALIAS_<NAME>` (on the command, then the environment) appended; a
string alias is replaced by a deeper one and by the env var; a string meeting an array is refused.
Chains are followed, and a name cargo builds in is never expanded, so `cargo fmt` aliased to a
build is judged as that build. `--config alias.*` is refused.

AN INVOCATION MUST LAND INSIDE THE ROOT. Overrides are read from each invocation's own words (every
flag in TARGET_FLAGS, the same keys under `--config`), from an assignment of any name in TARGET_VARS
in the raw string, and from this process's environment; every one must be an absolute path inside
the marker-verified root. Words cargo never reads are skipped: everything after an
OWN_FLAG_EXTERNALS subcommand (`cargo deny --config deny.toml`), and after `--` for
PROGRAM_ARG_SUBS (`cargo run -- --config x`). After `--` for anything else (`rustc`, `clippy`) the
words are still read, since the compiler writes where they say, and so is an assigned value of
any name ending in RUSTFLAGS or RUSTDOCFLAGS. The subcommand is found the way clap reads a short
cluster: `-vC deny build` gives `deny` to `-C` and runs `build`. An invocation with a word this
cannot evaluate in cargo's part, or one `xargs` feeds, has the raw string read as well. A
target-dir override (CARGO_TARGET_DIR, CARGO_BUILD_TARGET_DIR, `--target-dir`, `--config
build.target-dir`) is coverage. Without one, cargo's config decides: the config file cargo reads in
each directory from the cwd up, then CARGO_HOME (`config` over `config.toml` when both exist),
`include`s followed, the deepest string per key winning. Its `build.target-dir` must land inside
the root, and a `build.build-dir` or `build.artifact-dir` any config sets must too.

`cargo clean` WRITES NOTHING, so a line whose every invocation is a typed `cargo clean` leaves that
rule; an alias that expands to clean does not, and one build on the line judges the whole line as
builds. So does a line whose raw text, nested quotes included, holds anything in RENAMING_TEXT or a
dot command, or that defines an alias or function the lexer sees: any of those can rename a
command. Clean removes the WHOLE dir it is given, files cargo never wrote included, so every location
it would clean must be under the root, a `<dir with a Cargo.toml>/target`, a dir holding cargo's
CACHEDIR.TAG, or not there yet. With no override and no config, it cleans the default `target/`.

A COMPILING INVOCATION MUST NAME A JOB BOUND. Cargo defaults to one job per core, so every lane
demands the whole machine and N lanes thrash it. Every invocation that can start rustc (anything
but the read-only commands and NON_COMPILING_SUBS; an unknown subcommand counts) needs
CARGO_BUILD_JOBS on the command or in the environment, a whole number from 1 to the core count,
and any `-j`/`--jobs` (also inside a short-flag cluster), `--config build.jobs=<n>` or
`--build-jobs` it passes must be one too, since each outranks the variable. Inside nextest's own
words (`cargo nextest`, and `cargo llvm-cov ... nextest` wherever `nextest` stands) `-j` is test
threads; when that `nextest` may be an llvm-cov option's value, `-j` there is checked too. Every
`--config` must be KEY=VALUE with a key cargo documents (CONFIG_KEYS), and must name no existing
file, since cargo reads a file of that name instead; any `unset`, `env -u`, `export -n` or
`declare`/`typeset`/`local +x` of CARGO_BUILD_JOBS on the line is refused as unreadable.

REFUSED as undecidable or as removing coverage: an assignment of CARGO_HOME; `unset`, `export -n`,
`declare +x` or `env -u` of CARGO_HOME or a TARGET_VARS name; `env -i` / `env -`; a cwd the tool
call did not name; a `--config` naming an existing file, or given after a relocation;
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
  command it prefixes; CARGO_BUILD_JOBS is credited the same way;
- an assignment made by `read` or `printf -v` (of CARGO_TARGET_DIR, CARGO_ALIAS_*, any name) is not
  seen;
- a command name known only at runtime is denied even when it cannot be cargo; loosening it is owed
  a decision;
- a command that relocates into an UNCOVERED directory while it also carries a target-dir override,
  whose config `build-dir` / `artifact-dir` is then not read; after any relocation, aliases are read
  from the tool call's cwd, not the directory cargo runs in;
- an OWN_FLAG_EXTERNALS entry is trusted to keep its words to itself and never compile; a release
  of it that started forwarding them to a build would not be seen;
- rustc's own output options (`-o`, `--emit <kind>=<path>`, an `@argfile`) after `cargo rustc --`
  or in RUSTFLAGS, and RUSTFLAGS-style values exported in the environment, are not read;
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
# Built-ins that write artefacts or state but never start rustc, so they need a target dir and no
# job bound. `package` and `publish` are absent: both verify by building.
NON_COMPILING_SUBS = frozenset({
    "add", "clean", "config", "fetch", "generate-lockfile", "git-checkout", "help", "info", "init",
    "locate-project", "login", "logout", "metadata", "new", "owner", "pkgid", "read-manifest",
    "remove", "report", "search", "tree", "uninstall", "update", "vendor", "verify-project",
    "version", "yank"})
JOBS_VAR = "CARGO_BUILD_JOBS"
# External subcommands whose every word after the subcommand is their own and that never start
# rustc. cargo-deny's `--config` is its deny.toml, and it reads the graph through `cargo metadata`
# alone. An external absent here keeps the full reading: its words are scanned as cargo's.
OWN_FLAG_EXTERNALS = frozenset({"deny"})
# Subcommands that hand every word after `--` to the program they build, never to cargo or rustc.
# `rustc`, `rustdoc` and `clippy` are absent on purpose: rustc writes artefacts where those words say.
PROGRAM_ARG_SUBS = frozenset({"run", "test", "bench"})
# Names whose value rustc or rustdoc reads as its own arguments (RUSTFLAGS, CARGO_ENCODED_RUSTFLAGS,
# CARGO_BUILD_RUSTDOCFLAGS, CARGO_TARGET_<triple>_RUSTFLAGS, ...), so a location flag there is read.
RUSTC_FLAG_SUFFIXES = ("RUSTFLAGS", "RUSTDOCFLAGS")
NAME = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")
ASSIGN_WORD = re.compile(r"[A-Za-z_][A-Za-z0-9_]*(?:\[[^\]]*\])?\+?=")
RESERVED = frozenset({"if", "then", "else", "elif", "fi", "do", "done", "while", "until", "for",
                      "case", "esac", "in", "{", "}", "!", "function", "select", "[[", "]]"})
SHELLS = frozenset({"sh", "bash", "zsh", "dash", "ksh", "mksh", "fish", "ash"})
# Shell options that take a value, so the value is not mistaken for a script path.
SHELL_ARG_OPTS = frozenset({"-o", "+o", "-O", "+O", "--rcfile", "--init-file"})
# Long shell options that read an rc or profile file, whose aliases and functions are not read here.
RC_OPTS = frozenset({"--rcfile", "--init-file", "--login"})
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
# Builtins whose `+x` un-exports a name (bash `declare`/`typeset`/`local`, zsh `typeset`).
UNEXPORTERS = frozenset({"declare", "typeset", "local"})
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
    __slots__ = ("text", "template", "dynamic", "subs", "quoted")

    def __init__(self):
        self.text = ""        # the literal a shell passes, runtime parts left out
        self.template = ""    # the literal with simple $NAME kept as ${NAME}, for expansion
        self.dynamic = False  # a runtime value other than a simple $NAME shaped it
        self.subs = []        # command strings run to produce parts of it
        self.quoted = False   # a quote or backslash in it, so the shell never reads it as a keyword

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
            word.quoted = True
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
        if c in "'\"" or s.startswith(("$'", '$"'), i):
            word.quoted = True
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
        self.visitor = None       # optional consumer; True means the command is fully handled
        self.undecidable = []     # reasons an invocation may be hidden
        self.stdin_shell = False  # a shell reads its script from stdin or a heredoc
        self.relocates = False
        self.env_cleared = False
        self.unset = set()
        self.expanded = []        # invocations with aliases expanded, once the target rule ran
        self.assigned = {}        # the command's own assignments
        self.fed = False          # a cargo invocation takes more words at runtime (`xargs`)
        self.defines = []         # ways this line can rename a command: an alias, a function, eval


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
        if ASSIGN_WORD.match(a) and name == "sudo":
            i += 1
            continue
        # env reads every non-option word holding `=` as an assignment, whatever precedes it, so
        # `X%%=1` or a `BASH_FUNC_name%%=...` export is skipped and the command after it judged.
        if name == "env" and "=" in a and not _is_option(a):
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
    # wrapper that way only ever finds more invocations, never fewer. `--` ends env's options but
    # not its assignments, so any word holding `=` is still skipped there.
    k = 0
    while k < len(rest) and (ASSIGN_WORD.match(rest[k]) or (name == "env" and "=" in rest[k])):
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
    if out.visitor is not None and out.visitor(argv):
        return
    if CARGO_BIN.fullmatch(base):
        out.invocations.append((base, args))
        if base == "cargo":
            for a in args:
                if a == "--":
                    break
                if _relocates(a):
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
    if base in UNEXPORTERS:
        # `+x` (alone or in a cluster such as `+rx`) takes the export attribute away, so cargo no
        # longer sees the name, exactly as after `unset`.
        if any(a[:1] == "+" and "x" in a[1:] for a in args):
            out.unset.update(a.split("=", 1)[0] for a in args if a[:1] not in ("-", "+"))
        return
    if base == "eval":
        out.defines.append("`eval`")
        _analyze(" ".join(args), assigned, out, depth + 1)
        return
    if base == "alias":
        # An alias is the command it stands for: `alias x='cargo build'` then `x` builds, and
        # `alias cargo='cargo build #'` turns a typed `cargo clean` into one.
        out.defines.append("`alias`")
        for a in args:
            name, eq, value = a.partition("=")
            if eq and not _is_option(name):
                if UNKNOWN in value:
                    out.undecidable.append(f"the alias `{name}` stands for a value this cannot "
                                           "evaluate")
                else:
                    _analyze(value, assigned, out, depth + 1)
        return
    if base in ("source", "."):
        out.defines.append(f"`{base}`, whose file can define aliases and functions")
        return
    if base == "shopt" and "expand_aliases" in args:
        out.defines.append("`shopt expand_aliases`")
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
        if base == "xargs" and len(out.invocations) > before:
            out.fed = True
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
            if a == "-O" and args[i + 1:i + 2] == ["expand_aliases"] or a in RC_OPTS:
                out.defines.append(f"a shell started with `{a} {args[i + 1]}`")
            i += 2
            continue
        if a in RC_OPTS or a[:1] == "-" and not a.startswith("--") and set(a[1:]) & set("il"):
            # An interactive or login shell reads rc files whose aliases and functions are unread.
            out.defines.append(f"a shell started with `{a}`, which reads an rc file")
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
    # One entry per open `case`: "subject", "in", "pattern" or "body". A subject and the patterns
    # are words the shell matches, never runs; only their substitutions run.
    cases = []

    def close():
        nonlocal simple, heredoc_ops
        if simple:
            _simple(simple, heredoc_ops, assigned, out, depth)
        simple, heredoc_ops = [], []

    def unreadable_case():
        out.undecidable.append("a `case` statement this cannot read")
        cases.clear()

    for tok in tokens:
        if isinstance(tok, tuple):
            _, body, quoted = tok
            if not quoted:
                for sub in _substitutions(body):
                    _analyze(sub, assigned, out, depth + 1)
            continue
        if cases and cases[-1] != "body":
            mode = cases[-1]
            if isinstance(tok, str):
                if mode == "pattern" and tok in ("(", "|", "\n"):
                    continue
                if mode == "pattern" and tok == ")":
                    cases[-1] = "body"
                    continue
                if mode == "in" and tok == "\n":
                    continue
                unreadable_case()
                continue
            for sub in tok.subs:
                _analyze(sub, assigned, out, depth + 1)
            if mode == "subject":
                cases[-1] = "in"
            elif mode == "in":
                if _keyword(tok, "in"):
                    cases[-1] = "pattern"
                else:
                    unreadable_case()
            elif _keyword(tok, "esac"):
                cases.pop()
            continue
        if isinstance(tok, str):
            if cases and tok in (";;", ";&", ";;&"):
                close()
                cases[-1] = "pattern"
                continue
            if tok in REDIRECTS:
                redirect_next = True
                heredoc_ops.append(tok)
                continue
            if tok == "(" and len(_after_reserved(simple)) == 1:
                # `name ( )` can only be a function definition, which can rename `cargo`.
                out.defines.append("a shell function definition")
            close()
            continue
        for sub in tok.subs:
            _analyze(sub, assigned, out, depth + 1)
        if redirect_next:
            redirect_next = False
            continue
        # A redirect makes the next word a command word, never a reserved one: bash runs
        # `>/dev/null case` as a program named `case`, and the lines after it as commands.
        if not heredoc_ops and all(_keyword(w, *BEFORE_COMMAND) for w in simple):
            if _keyword(tok, "case"):
                cases.append("subject")
                continue
            if cases and _keyword(tok, "esac"):
                close()
                cases.pop()
                continue
        simple.append(tok)
    close()
    if cases:
        out.undecidable.append("a `case` statement with no `esac`")


# Reserved words after which the next word is a command name.
BEFORE_COMMAND = frozenset({"if", "then", "else", "elif", "do", "while", "until", "{", "!"})


def _plain(word):
    """Whether no runtime value shaped `word`, so its text is what the shell reads."""
    return not word.dynamic and "${" not in word.template


def _keyword(word, *names):
    """Whether `word` is one of the reserved words `names`: written bare, as a shell reads one."""
    return _plain(word) and not word.quoted and word.text in names


def _after_reserved(words):
    """`words` from the first one a shell does not read as a reserved word."""
    k = 0
    while k < len(words) and _plain(words[k]) and words[k].text in RESERVED:
        k += 1
    return words[k:]


def _simple(words, redirects, assigned, out, depth):
    rest = _after_reserved(words)
    lead = [w.text for w in words[:len(words) - len(rest)]]
    if "function" in lead:
        # `function name { body`: the name is defined, never run, and the body is a command.
        out.defines.append("a shell function definition")
        _simple(rest[1:], redirects, assigned, out, depth)
        return
    argv = []
    for w in words:
        if not argv:
            if _plain(w) and w.text in RESERVED:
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


def env_overrides(assigned):
    """Every artefact location the command's assignments and this environment name, as (source,
    value, reason).

    The flag outranks the environment and the environment outranks the config file, so all three are
    read and none is trusted to lose. A source this cannot resolve carries its reason instead of a
    value, and a reason denies.
    """
    out = []
    for name in TARGET_VARS:
        if name in assigned:
            value = assigned[name]
            out.append((name, None, f"{name} holds a value this cannot evaluate")
                       if value is None else (name, value, None))
        elif name in os.environ:
            out.append((f"{name} (environment)", os.environ[name], None))
    return out


def _flag_value(word, flag, nxt):
    """(whether `word` is `flag`, its value or None, whether the next word was taken)."""
    if word == flag:
        return True, nxt, True
    if word.startswith(flag + "="):
        return True, word[len(flag) + 1:], False
    return False, None, False


def argv_overrides(words, assigned):
    """The artefact locations the flags and `--config` values in `words` name, read word by word.

    `words` are the texts cargo (or rustc after `--`) receives. A word holding whitespace is also read
    split, since an unquoted expansion reaches cargo as several words.
    """
    out, i = [], 0
    while i < len(words):
        a = words[i]
        nxt = words[i + 1] if i + 1 < len(words) else None
        step = 1
        for flag in TARGET_FLAGS + ("--config",):
            hit, value, took = _flag_value(a, flag, nxt)
            if not hit:
                continue
            step = 2 if took else 1
            if value is None:
                out.append((flag, None, f"`{flag}` was given no value"))
            elif UNKNOWN in value:
                out.append((flag, None, f"`{flag}` was given a value this cannot evaluate"))
            elif flag == "--config":
                out.extend(_config_sources(value, assigned))
            else:
                out.append(_resolve(flag, value, assigned))
            break
        else:
            if len(a.split()) > 1:
                out.extend(argv_overrides(a.split(), assigned))
        i += step
    return out


def _mutation_run(name, args):
    """Whether this invocation can replace test binaries with mutated ones."""
    return not _read_only(name, args) and (name == "cargo-mutants"
                                         or name == "cargo" and _subcommand(args)[0] == "mutants")


def _mutation_cargo_overrides(words, assigned, cwd):
    """Forwarded config files can override destinations even when their names look inline."""
    for value in _config_values("cargo-mutants", words):
        why = _config_file_problem(value, cwd, False)
        if why:
            return [("--config", None, why)]
    return argv_overrides(words, assigned)


def _mutation_overrides(args, assigned, cwd):
    """Read forwarded cargo words with the same destination checks as direct cargo words."""
    words, i = [], 0
    while i < len(args):
        if args[i] == "--":
            words += args[i + 1:]
            break
        for flag in ("--cargo-arg", "--cargo-test-arg"):
            hit, value, took = _flag_value(args[i], flag,
                                          args[i + 1] if i + 1 < len(args) else None)
            if hit:
                if value is None or UNKNOWN in value:
                    return [(flag, None, "mutation cargo arguments cannot be read")]
                words.append(value)
                break
        i += 2 if hit and took else 1
    return _mutation_cargo_overrides(words, assigned, cwd)


def _mutation_config(cwd, assigned):
    """Read mutation destinations so a tool config cannot redirect builds into the baseline."""
    merged, why = merged_config(cwd)
    if why:
        return [], why
    # Cargo takes the target dir from `--target-dir`, then CARGO_TARGET_DIR, then the config's
    # `build.target-dir`, where CARGO_BUILD_TARGET_DIR outranks every file (`target_dir()` in
    # cargo's src/context/mod.rs). A file's `build.target-dir` under either variable is never where
    # this run builds; the variable itself is judged as a destination like any other.
    overridden = any((name in assigned and assigned[name] is not None) or name in os.environ
                     for name in (VAR, "CARGO_BUILD_TARGET_DIR"))
    named = [(f"{path} build.{key}", target, None)
             for key, (target, path) in merged.items()
             if key in FILE_KEYS and not (key == "target-dir" and overridden)]
    directory = os.path.realpath(cwd)
    while not os.path.lexists(os.path.join(directory, ".git")):
        parent = os.path.dirname(directory)
        if parent == directory:
            directory = cwd
            break
        directory = parent
    path = os.path.join(directory, ".cargo", "mutants.toml")
    if os.path.lexists(path):
        try:
            with open(path, "rb") as fh:
                config = tomllib.load(fh)
        except (OSError, ValueError) as e:
            return [], f"mutation config {path} cannot be read ({e})"
        for key in ("additional_cargo_args", "additional_cargo_test_args"):
            words = config.get(key, [])
            if not isinstance(words, list) or not all(isinstance(w, str) for w in words):
                return [], f"mutation config {path} {key} is not an array of cargo words"
            named += _mutation_cargo_overrides(words, assigned, cwd)
    return named, None


def _mutation_target_problem(source, target, root, expected_baseline=None):
    """Mutation artefacts need a separate, reapable lane target, not a baseline cache."""
    real = os.path.realpath(target)
    if os.path.dirname(real) != root or not re.fullmatch(
            r"hylla-gate-lane-[a-z0-9][a-z0-9-]*-mutants", os.path.basename(real)):
        return (f"mutation destination {source}={target!r} must be an isolated target at "
                f"{root}/hylla-gate-lane-<job>-mutants, never the baseline.")
    if expected_baseline is not None:
        if not os.path.isabs(expected_baseline):
            return "the expected mutation baseline must be an absolute lane target"
        baseline = os.path.realpath(expected_baseline)
        if os.path.dirname(baseline) != root or not re.fullmatch(
                r"hylla-gate-lane-[a-z0-9][a-z0-9-]*", os.path.basename(baseline)):
            return f"the expected mutation baseline {expected_baseline!r} is not a lane target under {root}"
        if real != baseline + "-mutants":
            return (f"mutation destination {source}={target!r} must match the requested lane "
                    f"baseline: use {baseline}-mutants, not another lane's target.")
        return None
    baseline = os.environ.get(VAR)
    if baseline and os.path.isabs(baseline):
        baseline = os.path.realpath(baseline)
        if os.path.dirname(baseline) == root and re.fullmatch(
                r"hylla-gate-lane-[a-z0-9][a-z0-9-]*", os.path.basename(baseline)) \
                and not baseline.endswith("-mutants") and real != baseline + "-mutants":
            return (f"mutation destination {source}={target!r} must match the inherited lane "
                    f"baseline: use {baseline}-mutants, not another lane's target.")
    return None


def _cargo_words(name, args):
    """The words of this invocation that cargo, or a compiler it starts, reads as flags.

    An OWN_FLAG_EXTERNALS subcommand owns every word after it; `run`/`test`/`bench` hand the words
    after `--` to the built program. Every other invocation is read whole.
    """
    if name.startswith("cargo-") and name[len("cargo-"):] in OWN_FLAG_EXTERNALS:
        return []
    if name != "cargo":
        return args
    sub, k = _subcommand(args)
    if sub in OWN_FLAG_EXTERNALS:
        return args[:k]
    if sub in PROGRAM_ARG_SUBS:
        end = next((j for j in range(k + 1, len(args)) if args[j] == "--"), len(args))
        return args[:end]
    return args


def flag_overrides(command, assigned):
    """The artefact locations the flags and `--config` values anywhere in the raw `command` name.

    The fallback for an invocation that takes words this cannot see: a substitution in cargo's own
    words, or words `xargs` adds at runtime. It over-reads, which only ever refuses more.
    """
    out = []
    for m in FLAG.finditer(command):
        flag, raw = m.group(1), m.group(2)
        out.append((flag, None, f"`{flag}` was given no value") if raw is None
                   else _resolve(flag, raw, assigned))
    for m in CONFIG_FLAG.finditer(command):
        out.extend(_config_sources(_unquote(m.group(1) or ""), assigned))
    return out


def rustc_flag_overrides(command, assigned):
    """The artefact locations an assigned RUSTFLAGS-style value names.

    rustc reads those words as its own arguments, the same as words after `cargo rustc --`. A value
    this cannot evaluate has its raw text scanned instead, which only ever refuses more.
    """
    out = []
    for m in ASSIGN.finditer(command):
        if not m.group(1).endswith(RUSTC_FLAG_SUFFIXES):
            continue
        raw = _unquote(m.group(2))
        try:
            # str.split() also splits on \x1f, CARGO_ENCODED_RUSTFLAGS' separator.
            words = _expand(raw, assigned).split()
        except Undecidable:
            out.extend(flag_overrides(raw, assigned))
            continue
        out.extend(argv_overrides(words, assigned))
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

    Follows `include` the way cargo merges it: included files load left to right, then the file's
    own keys, each merged through `_merge` — a string from a later source replaces an earlier one,
    and an array JOINS, earlier sources first. Anything in that tree this cannot read — a missing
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
# The global short options among them, which a short cluster can end in (`-vC <dir>`).
GLOBAL_SHORT_VALUE_OPTS = frozenset("CZ")
ALIAS_ENV = "CARGO_ALIAS_"


def _short_value(word, letters):
    """(the first letter of `letters` in the short cluster `word`, whether it takes the NEXT word).

    clap reads a cluster left to right; at the first value-taking letter the rest of the word is
    its value, or the next word when nothing is left. (None, False) when `word` is no short cluster
    or holds none of `letters`.
    """
    if word[:1] != "-" or word[1:2] in ("", "-"):
        return None, False
    for k in range(1, len(word)):
        if word[k] in letters:
            return word[k], k + 1 == len(word)
    return None, False


def _relocates(word):
    """Whether this cargo word moves the directory cargo runs in (`-C`, inside a cluster too)."""
    return word.startswith("--chdir") or _short_value(word, SHORT_VALUE_OPTS)[0] == "C"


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
        letter, takes_next = _short_value(a, GLOBAL_SHORT_VALUE_OPTS)
        if letter:
            i += 2 if takes_next else 1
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


# Asked alone of a subcommand (`cargo mutants --version`, `cargo build --help`), each prints and
# exits: nothing is built. With any other word, or past `--`, it is the subcommand's own run.
INFO_FLAGS = frozenset({"--version", "-V", "--help", "-h"})


def info_only(name, args):
    """Whether this cargo invocation only asks a subcommand for its version or help."""
    if name.startswith("cargo-"):
        return len(args) == 1 and args[0] in INFO_FLAGS
    if name != "cargo":
        return False
    sub, k = _subcommand(args)
    return sub is not None and len(args) == k + 2 and args[k + 1] in INFO_FLAGS


def _read_only(name, args):
    if name in READ_ONLY_BINS or info_only(name, args):
        return True
    if name != "cargo":
        return False
    rest = args[1:] if args[:1] and args[0].startswith("+") else args
    return bool(rest) and rest[0] in READ_ONLY_SUBS


def _compiles(name, args):
    """Whether this invocation can start rustc. An unknown subcommand counts: an external
    `cargo-<x>` may build, and refusing a command that does not costs one assignment."""
    if info_only(name, args):
        return False
    if name != "cargo":
        return name not in READ_ONLY_BINS and name[len("cargo-"):] not in OWN_FLAG_EXTERNALS
    sub, _ = _subcommand(args)
    return sub is not None and sub not in READ_ONLY_SUBS and sub not in NON_COMPILING_SUBS \
        and sub not in OWN_FLAG_EXTERNALS


def _jobs_problem(value):
    """Why `value` is not a job bound, or None."""
    cores = os.cpu_count() or 1
    # Cargo reads a negative count as "all cores but N" and `default` as every core: no bound.
    if not value.isdigit() or not 1 <= int(value) <= cores:
        return f"{value!r} is not a whole number from 1 to {cores}, the cores here"
    return None


# Cargo's short options that take a value: in a cluster, the rest of the word after one is its
# value, so a `j` there is not the job flag.
SHORT_VALUE_OPTS = frozenset("pFZCj")
CONFIG_JOBS = re.compile(r"\s*build\s*\.\s*jobs\s*=\s*(\"[^\"]*\"|'[^']*'|[^\s\"']*)\s*")
# A `--config` value read as KEY=VALUE: bare dotted key segments only. A quoted segment
# (`build."jobs"`, which cargo reads as build.jobs) does not match and so is refused.
CONFIG_KEY_VALUE = re.compile(r"\s*([A-Za-z0-9_-]+(?:\s*\.\s*[A-Za-z0-9_-]+)*)\s*=.*", re.S)


def _keys(*specs):
    """Dotted keys from specs such as `build.{jobs,target}`; `*` stands for a user-chosen name."""
    out = set()
    for spec in specs:
        head, brace, rest = spec.partition("{")
        names = rest.rstrip("}").split(",") if brace else [""]
        out.update(tuple((head + n).split(".")) for n in names)
    return out


_PROFILE = ("inherits", "opt-level", "debug", "split-debuginfo", "strip", "debug-assertions",
            "overflow-checks", "lto", "panic", "incremental", "codegen-units", "rpath")
# Every key the cargo configuration reference documents (Context7 /websites/doc_rust-lang_cargo,
# reference/config.html, source-replacement.html, registries.html). `alias.*` is left out: the
# target rule refuses it, since an alias can turn any subcommand into a build.
CONFIG_KEYS = _keys(
    "paths",
    "build.{warnings,jobs,rustc,rustc-wrapper,rustc-workspace-wrapper,rustdoc,target,target-dir,"
    "build-dir,rustflags,rustdocflags,incremental,dep-info-basedir}",
    "credential-alias.*", "doc.browser", "env.*", "env.*.{value,force,relative}",
    "future-incompat-report.frequency", "cache.auto-clean-frequency", "cargo-new.vcs",
    "http.{debug,proxy,ssl-version,timeout,low-speed-limit,cainfo,proxy-cainfo,check-revoke,"
    "multiplexing,user-agent}", "http.ssl-version.{max,min}",
    "install.root", "net.{retry,git-fetch-with-cli,offline}", "net.ssh.known-hosts",
    "patch.*.*.{path,git,branch,tag,rev,version,package,registry}",
    "profile.*.{" + ",".join(_PROFILE) + "}",
    "profile.*.build-override.{" + ",".join(_PROFILE) + "}",
    "profile.*.package.*.{" + ",".join(_PROFILE) + "}",
    "resolver.{lockfile-path,incompatible-rust-versions}",
    "registries.*.{index,token,credential-provider,protocol}",
    "registry.{default,credential-provider,token,global-credential-providers}",
    "source.*.{replace-with,registry,local-registry,directory,git,branch,tag,rev}",
    "target.*.{linker,runner,rustflags,rustdocflags}",
    "term.{quiet,verbose,color,hyperlinks,unicode}",
    "term.progress.{when,width,term-integration}")


def _documented(key):
    parts = key.split(".")
    return any(len(k) == len(parts) and all(s in ("*", p) for s, p in zip(k, parts))
               for k in CONFIG_KEYS)


def _config_values(name, args):
    """Every `--config` value cargo itself reads in this invocation, up to `--`."""
    args = _cargo_words(name, args)
    for i, a in enumerate(args):
        if a == "--":
            return
        if a == "--config":
            yield args[i + 1] if i + 1 < len(args) else ""
        elif a.startswith("--config="):
            yield a[len("--config="):]


def _config_jobs(value):
    """(the job count a `--config` value sets or None, why it cannot be read or None).

    Only KEY=VALUE with a documented key is read. Anything else may be a config FILE (cargo tries
    the argument as a path first), whose `build.jobs` this does not read and which outranks
    CARGO_BUILD_JOBS.
    """
    m = CONFIG_KEY_VALUE.fullmatch(value)
    if not m:
        return None, (f"`--config {value}` is not KEY=VALUE, so it may be a config file whose "
                      "build.jobs is not read here")
    key = re.sub(r"\s+", "", m.group(1))
    if not _documented(key):
        return None, (f"`--config {value}` sets `{key}`, which is no key cargo documents, so it "
                      "may be a config file whose build.jobs is not read here")
    if key != "build.jobs":
        return None, None
    jobs = CONFIG_JOBS.fullmatch(value)
    if not jobs:
        return None, f"`--config {value}` sets a job count in a shape this cannot read"
    return _unquote(jobs.group(1)), None


# cargo-llvm-cov flags that take no value, so a `nextest` right after one is the subcommand
# (measured with cargo-llvm-cov 0.9.1: `--release nextest`, `--no-report nextest`, `-v nextest`).
LLVM_COV_BARE_FLAGS = frozenset({"--release", "--no-report", "-v", "--verbose", "-q", "--quiet"})


def _nextest_at(name, args):
    """(index where nextest's own words begin, whether that `nextest` is surely the subcommand), or
    (None, False) when nextest does not run.

    `cargo llvm-cov` takes its options before `nextest` too and still hands nextest's
    `--build-jobs` on to cargo (measured with cargo-llvm-cov 0.9.1 `-v`). A `nextest` that follows
    an llvm-cov option this cannot read may be that option's VALUE, so it is not sure.
    """
    if name == "cargo-nextest":
        return 0, True
    sub, k = _subcommand(args)
    if sub == "nextest":
        return k + 1, True
    if sub != "llvm-cov":
        return None, False
    for j in range(k + 1, len(args)):
        if args[j] == "--":
            break
        if args[j] == "nextest":
            prev = args[j - 1]
            sure = (j == k + 1 or not _is_option(prev) or "=" in prev
                    or prev in LLVM_COV_BARE_FLAGS)
            return j + 1, sure
    return None, False


def _cargo_jobs(a, nxt):
    """The job counts one word of a cargo argv passes with `-j`/`--jobs`."""
    if a == "--jobs":
        return [nxt]
    if a.startswith("--jobs="):
        return [a[len("--jobs="):]]
    if a[:1] == "-" and a[1:2] not in ("", "-"):
        # A short flag or a cluster (`-rj12`, `-vj 12`): clap reads the `j` inside it.
        for k in range(1, len(a)):
            if a[k] == "j":
                return [a[k + 1:] or nxt]
            if a[k] in SHORT_VALUE_OPTS:
                break
    return []


def _job_flags(name, args):
    """([job counts `args` pass by flag, as texts], why a job setting cannot be read or None).

    The flag and `--config build.jobs` both outrank CARGO_BUILD_JOBS. Inside nextest's words `-j`
    is its TEST thread count, so there only `--build-jobs` bounds the build; `--build-jobs` is read
    wherever it appears. Every `--config` must be KEY=VALUE with a documented key.
    """
    start, sure = _nextest_at(name, args)
    out = []
    for value in _config_values(name, args):
        jobs, why = _config_jobs(value)
        if why:
            return out, f"{why}, and it outranks CARGO_BUILD_JOBS"
        if jobs is not None:
            out.append(jobs)
    for i, a in enumerate(args):
        if a == "--":
            break
        nxt = args[i + 1] if i + 1 < len(args) else ""
        if a == "--config":
            continue
        if a == "--build-jobs":
            out.append(nxt)
        elif a.startswith("--build-jobs="):
            out.append(a[len("--build-jobs="):])
        elif start is None or i < start or not sure:
            out.extend(_cargo_jobs(a, nxt))
    return out, None


def jobs_refusal(invocations, found, assigned):
    """Why a compiling invocation here runs without a CPU bound, or None.

    Cargo defaults to one job per core, so every lane that compiles demands the whole machine and
    N lanes thrash it. CARGO_BUILD_JOBS on the command or in the environment is the bound.
    """
    compiling = [(n, a) for n, a in invocations if _compiles(n, a)]
    if not compiling:
        return None
    fix = (f"Set {JOBS_VAR}=<n> on the command (`lanes.py env <job>` prints the lane's share) so "
           "N lanes do not each demand every core.")
    for name, args in compiling:
        values, unreadable = _job_flags(name, args)
        if unreadable:
            return f"{unreadable}. {fix}"
        for value in values:
            why = _jobs_problem(value)
            if why:
                return f"`{name}` is given a job count {why}. {fix}"
    if JOBS_VAR in found.unset:
        # Whether the removal runs before or after an assignment on the same line is not read, and
        # `X=4 env -u X cargo` removes the very bound it names.
        return (f"this command unsets {JOBS_VAR}, so whether cargo still sees a bound cannot be "
                f"read. {fix}")
    if JOBS_VAR in assigned:
        value = assigned[JOBS_VAR]
        if value is None:
            return f"{JOBS_VAR} holds a value this cannot evaluate. {fix}"
    elif JOBS_VAR in os.environ:
        value = os.environ[JOBS_VAR]
    else:
        return (f"this cargo command compiles and names no {JOBS_VAR}: cargo then runs one job per "
                f"core. {fix}")
    why = _jobs_problem(value.strip())
    return f"{JOBS_VAR}={why}. {fix}" if why else None


def refusal(command, cwd):
    """Why this command must not run, or None."""
    why, invocations, found, assigned = _target_refusal(command, cwd)
    if why or not invocations:
        return why
    return jobs_refusal(invocations, found, assigned)


def _target_refusal(command, cwd, expected_baseline=None):
    """(why the build lands outside the root or None, the cargo invocations, the analysis, the
    command's assignments)."""
    try:
        found = analyze(command)
    except Undecidable as e:
        if not CARGO_WORD.search(command):
            return None, [], None, {}
        return (f"this command names cargo and cannot be read ({e}), so whether it builds is "
                f"undecidable. Rewrite it plainly with {VAR}=<root>/hylla-gate-lane-<lane>."), \
            [], None, {}
    why = _target_verdict(command, cwd, found, expected_baseline=expected_baseline)
    return why, found.expanded, found, found.assigned


def _config_file_problem(value, cwd, relocates):
    """Why a `--config` value may be read as a config FILE, or None.

    Cargo tries the argument as a path before it parses KEY=VALUE, so `j=.toml` or even
    `net.retry=3` is a file when one of that name exists (measured: a `j=.toml` holding
    `[build] jobs = 0` failed on the 0 under CARGO_BUILD_JOBS=4). Its contents are not read here,
    and a config file can set build.target-dir and build.jobs.
    """
    fix = "Pass the setting itself as KEY=VALUE, from a dir holding no file of that name."
    if UNKNOWN in value:
        return f"`--config` is given a value this cannot evaluate, which may name a file. {fix}"
    if relocates:
        return (f"`--config {value}` runs after the working directory moves, so whether it names "
                f"a config file there cannot be read. {fix}")
    if not cwd:
        return f"`--config {value}` may name a file, and the tool call named no cwd. {fix}"
    for path in {value, os.path.expanduser(value)}:
        full = os.path.join(cwd, path)
        if os.path.lexists(full):
            return (f"`--config {value}` names an existing file ({full}), which cargo reads as a "
                    f"config file whose build.target-dir and build.jobs are not read here. {fix}")
    return None


# The first line of the CACHEDIR.TAG cargo writes into every target dir it builds.
CACHEDIR_SIGNATURE = "Signature: 8a477f597d28d172789f06886806bc55"


# Text that can make a typed `cargo clean` run something else: an alias, a function, an rc file, a
# sourced file. Read from the WHOLE raw string, so no shell spelling or nesting hides it; a hit
# only takes the clean exemption away, which refuses more and never less.
RENAMING_TEXT = ("alias", "eval", "function", "shopt", "source", "-O", "BASH_FUNC", "()",
                 "--rcfile", "--init-file", "-i ", "-l ", "--login")
DOT_COMMAND = re.compile(r"(?:^|[\s;&|(){}`'\"])\. ")


def _can_rename(command):
    """Whether the raw `command` holds text that can rename a command, so a typed clean may not be
    the clean that runs."""
    return any(t in command for t in RENAMING_TEXT) or bool(DOT_COMMAND.search(command))


def _cleans(name, args):
    """Whether this invocation is `cargo clean` as typed. An alias that expands to clean is not:
    an alias is judged as the command it stands for, by the build rule."""
    return name == "cargo" and _subcommand(args)[0] == "clean"


def _clean_problem(source, target, root):
    """Why `cargo clean` must not remove `target`, or None.

    Clean writes nothing, so the root rule does not bind it; but it removes the WHOLE target dir,
    files cargo never wrote included (measured with `cargo clean --dry-run`). So a location outside
    the root is cleanable only where it is cargo's: the default `target/` beside a Cargo.toml, a dir
    cargo tagged, or one not there yet.
    """
    real = os.path.realpath(target)
    if not os.path.lexists(real) or _inside(real, root):
        return None
    if os.path.basename(real) == "target" \
            and os.path.isfile(os.path.join(os.path.dirname(real), "Cargo.toml")):
        return None
    try:
        with open(os.path.join(real, "CACHEDIR.TAG"), encoding="utf-8") as fh:
            if fh.read(len(CACHEDIR_SIGNATURE)) == CACHEDIR_SIGNATURE:
                return None
    except (OSError, UnicodeDecodeError):
        pass
    return (f"{source}={target!r} is not a cargo target dir, and `cargo clean` deletes the whole "
            "directory it is given, files cargo never wrote included. Clean runs anywhere on a "
            "`<dir with a Cargo.toml>/target`, a dir holding cargo's CACHEDIR.TAG, or a dir under "
            f"{root}.")


def _target_verdict(command, cwd, found, expected_baseline=None):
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
    found.assigned = assigned
    named = env_overrides(assigned) + rustc_flag_overrides(command, assigned)
    invocations = []
    unseen = found.fed
    # Only a line whose every invocation is a typed `cargo clean` leaves the root rule; one build
    # beside it and the whole line is judged as builds, the clean's own override included. So is a
    # line that can rename `cargo` itself, since then the typed clean may not be what runs.
    clean_only = not found.defines and not _can_rename(command) \
        and all(_cleans(name, args) for name, args in found.invocations)
    for name, args in found.invocations:
        if name == "cargo":
            try:
                args, added = expand_aliases(args, cwd, assigned)
            except Undecidable as e:
                return (f"what this cargo command runs cannot be read: {e}. Run the subcommand the "
                        f"alias stands for, with {VAR}=<root>/hylla-gate-lane-<lane>.")
            if any(_relocates(a) for a in added):
                found.relocates = True
        invocations.append((name, args))
        words = _cargo_words(name, args)
        named += argv_overrides(words, assigned)
        unseen = unseen or any(UNKNOWN in w for w in words)
    if unseen:
        named += flag_overrides(command, assigned)
    found.expanded = invocations
    mutation = any(_mutation_run(name, args) for name, args in invocations)
    if mutation:
        jobs_why = jobs_refusal(invocations, found, assigned)
        if jobs_why:
            return jobs_why
        if found.relocates:
            return "mutation cargo config cannot be checked after a working directory move"
        config_named, why = _mutation_config(cwd, assigned)
        if why:
            return why
        named += config_named
        for name, args in invocations:
            if _mutation_run(name, args):
                if any(a in ("-d", "--dir", "--manifest-path")
                       or a.startswith(("--dir=", "--manifest-path="))
                       or a.startswith("-d") and len(a) > 2 for a in args):
                    return "mutation source relocation hides the config; run from its source root"
                named += _mutation_overrides(args, assigned, cwd)
    for source, target, why in named:
        if why:
            return (f"{source} could not be resolved: {why}. A target location must be a literal "
                    "absolute path under the declared scratch root; a cargo config FILE given to "
                    "cargo's own `--config` is not allowed, so pass each setting as KEY=VALUE.")
        if root_error:
            return (f"{source}={target!r} cannot be checked: the declared scratch root does "
                    f"not resolve: {root_error}.")
        if not os.path.isabs(target):
            return (f"{source}={target!r} is relative: it resolves against a working dir this "
                    f"cannot see. Use an absolute path under {root}.")
        if clean_only:
            why = _clean_problem(source, target, root)
            if why:
                return why
            continue
        if mutation:
            why = _mutation_target_problem(source, target, root, expected_baseline=expected_baseline)
            if why:
                return why
        if not _inside(target, root):
            return (f"{source}={target!r} is outside the declared scratch root {root}. Build "
                    "scratch goes on the declared volume and nowhere else — a target dir "
                    "elsewhere is invisible to `reap.py sweep` and fills the boot disk. "
                    f"Use {root}/hylla-gate-lane-<lane> (or -mut-<unit>).")
    if all(_read_only(name, args) for name, args in invocations):
        return None
    for name, args in invocations:
        if not _read_only(name, args):
            for value in _config_values(name, args):
                why = _config_file_problem(value, cwd, found.relocates)
                if why:
                    return why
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
    if clean_only:
        # With no override, clean takes the location from config, else the default `target/`.
        merged, why = merged_config(cwd)
        if why:
            return f"{why}. Set {VAR} to the target dir to clean on this command."
        for key in FILE_KEYS:
            if key in merged:
                path, config = merged[key]
                why = _clean_problem(f"{config} build.{key}", path, root)
                if why:
                    return why
        return None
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
