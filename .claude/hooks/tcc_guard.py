"""Refuse Bash commands that would reach the developer's private files or run as root.

Three refusals:

1. A WALK of the home folder itself, or of a big folder that holds private data as a whole:
   `~`, `~/Library`, `~/Library/Containers`, `~/Library/Group Containers`,
   `~/Library/Application Support`, `/Library`, `/private/var`, and any folder above one of them
   (`/`, `/Users`). A walk is du, find, ls, tree, stat, mdfind and their kin, plus rg, fd, ag and a
   recursive grep. Walking these reaches macOS privacy folders, raises a privacy prompt on the
   developer's screen, and reads files no agent needs. A named sub-path stays allowed:
   `du -sh ~/Library/Caches/Homebrew` is fine.
2. ANY command naming a macOS privacy folder as a path: `~/Downloads`, `~/Documents`, `~/Desktop`,
   `~/Music`, `~/Movies`, `~/Pictures`, and `Mail`, `Messages`, `Safari`, `Calendars`, `Photos`
   under `~/Library`. For every user's home, matched without regard to case, since the disk ignores
   case. The privacy PATH is looked for anywhere in the raw text, before `..` is folded, so inline
   code, a glued option, a here-document and a commit message all count: fail closed. A bare
   folder name with no home before it (`rg Downloads src`) is not a path, unless an option set the
   working directory to a home folder first (`tar -C ~ Documents`).
3. `sudo`, `sudoedit`, `doas` or `su`, however spelled: a path, quotes, escapes, `$'...'`, a
   variable, a wrapper, `env -S`, `xargs`, `find -exec`, `sh -c`, `eval`, an alias, a function, a
   zsh `=sudo`, a command handed to git (`-c`, a `!` alias), `rg --pre`, `man -P` or cargo's
   `--config`, a launcher this has no grammar for (`watch sudo`, `pnpm exec sudo`), or
   AppleScript's `with administrator privileges`. The bare word is DATA to a program known never
   to run its arguments (`echo`, `rg`, `git`, `cargo test su`, `python3 x.py --name sudo`).

A HERE-DOCUMENT is input, not commands. Its body is a script only to a shell or `source`; an
unquoted one still runs its `$(...)`; an interpreter reading one is refused a body naming sudo.
So `git commit -m "$(cat <<'EOF' ... sudo ... EOF)"` passes.

Paths are judged as TEXT: nothing here lists, reads or stats the disk. `~`, `$HOME` and other plain
variables are expanded from this process's environment, `..` is folded, `/var` is read as
`/private/var` and `/System/Volumes/Data` is stripped.

UNDECIDABLE IS REFUSED ONLY WHEN IT COULD LAND IN THE REFUSED SET. A word built from a value this
cannot evaluate (`$(...)`, an unset variable, a glob, a brace list) is read as its known prefix plus
anything. A pattern character is text, not a glob, in two places only. One is the exact
unquoted word `[` as a program (the test builtin), on a line whose every command word, in every
substitution too, is one of BRACKET_LINE_WORDS written bare, or a plain lowercase assignment of a
plain value: an allowlist, so nothing on the line can define, alias, disable or look up the name
`[`. The line may hold no subshell, group, here-document, comment, `${...}` other than `${NAME}`,
subscript, or arithmetic that assigns. Any other `[` is a glob, since its `]` can come from a
substitution or a variable. The other is a quoted pattern (an
XPath, a regex) handed straight to `rg`, `grep`, `ugrep`, a `python3`/`python` script FILE, or
find's `-name`/`-path`/`-regex` family, when every spelling of that word on the line quotes it:
those programs neither glob it nor give it to a shell. An option with which rg or ugrep runs
another program (RUNS_PROGRAM_OPTS) turns that off. That holds only on a line that is ONE
simple command, or one `|` pipeline whose every stage is one of those programs or a
`head`/`tail`/`cut`/`wc` with options only, each written as its bare name first. A python stage
must run a literal `.py` script with no `-i`/`-c`/`-m` and no `-`/`-c`/`-m` among its words; a
find stage may carry no action primary (`-exec`, `-ok`, `-delete`, `-fprint`, `-fls` and kin).
Nothing else may stand on that line: no `;`, `&&`, `||`, `&`, newline, carriage return,
backslash or unquoted `#`, no subshell, group or brace, no `$` or backtick (in or out of double
quotes), no assignment, no redirect but `>`/`>>` from fd 1 or 2 to `/dev/null` or a relative
plain file name without `..`, or `>&1`/`>&2`, and no word naming a shell, `eval`, xargs or
parallel. A second command could rename the program, glob the same text, or source a script;
this asks for the shape, not the spelling. Anywhere else a quoted pattern is a glob. A walk root is read as a glob either way. A walk whose root could
be a refused folder is refused: `du -sh /Volumes/Scratch/*`
passes, `du -sh "$(pwd)"` does not. A word whose unknown part could be a home folder and whose
known tail names a privacy folder (`$X/Downloads`) is refused. A program name built at run time is
refused, since it could be sudo. A top-level `for NAME in WORDS` variable is read as each of its
words, or as empty, but only when nothing else on the line can give it a value; otherwise it is
unknown like any other variable. `$SCRATCHPAD`, `$CLAUDE_PROJECT_DIR` and
`$(python3 -B .claude/tools/reap.py root)` are scratch roots, not home folders: unset, each is read
as a non-home folder, unless the line itself could give it a value.

The working directory starts at the tool call's `cwd`. Every `cd`/`pushd` adds a POSSIBLE working
directory rather than replacing it, so a relative walk is judged against every place it could run.
No `cwd` in the payload, an undecidable `cd` target, or a `popd` makes the working directory
unknown, and then a relative walk is refused.

KNOWN OPEN — looked for, never a proof there are no others:
- a program that reads or walks paths it is not handed in argv: a script file (`bash x.sh`,
  `python3 x.py`), an interpreter's inline code that BUILDS a path (`os.environ["HOME"] + ...`),
  `make`, a launcher this does not model (`parallel`, `watch`, `watchexec`);
- recursive tools outside the walk list (`cp -r`, `rsync`, `tar`, `zip`, `chmod -R`, `rm -r`) handed
  the whole home folder; a privacy folder named to them is still refused;
- `CDPATH`, `env -C` resolution beyond adding its directory, `git -C`;
- a variable reaching `..` (`/Volumes/x/$UP/Users/...`);
- an alias or function defined OUTSIDE the command (the shell profile);
- a program run from an environment variable or a config file rather than argv (`GIT_PAGER`,
  `MANPAGER`, `LESSOPEN`, `CARGO_TARGET_<triple>_RUNNER`, an alias already in `~/.gitconfig`),
  and launch options beyond git's `-c`/`!`, rg's `--pre`, man's `-P`/`--pager` and cargo's
  `--config`;
- a program in the argv-inert list that runs a bare argument after all;
- a python script FILE that globs a quoted pattern it is handed: this reads that text as text;
- an allowed program name or a script replaced on disk by an EARLIER tool call (a file written
  into a PATH folder, a `.py` rewritten): each call is judged alone, so this cannot see it;
- Claude Code's own Read, Glob, Grep and LS tools: this guard sees only Bash.
"""

from __future__ import annotations

import json
import os
import posixpath
import re
import shlex
import sys

from shell_words import (CMD_POS_PUNCT, ENV_ASSIGN, KEYWORDS_BEFORE_WORDS,
                         KEYWORDS_NAME_THEN_COMMAND, COMPOUND_OPENERS, SHELL_KEYWORDS, SUBST,
                         WRAPPER_GRAMMARS, _PATTERN_CHARS, _backtick_body, _has_unquoted,
                         _mask_substitutions, _prerender, _raw_words, _redirection_span,
                         _segment_tokens, _shell_set, _skip_wrapper, _substitution_body,
                         bound_expansion, split_segments)

HOME_LEAVES = ("downloads", "documents", "desktop", "music", "movies", "pictures")
LIBRARY_LEAVES = ("mail", "messages", "safari", "calendars", "photos")
# Under a home folder: refused as a WHOLE walk root, never as the parent of a named sub-path.
WHOLE_HOME_SUBS = ("", "library", "library/containers", "library/group containers",
                   "library/application support")
WHOLE_SYSTEM = ("/library", "/private/var")
# Folders that contain every home folder, so walking one walks all of them.
HOME_ANCESTORS = frozenset({"/", "/users", "/system", "/system/volumes", "/system/volumes/data",
                            "/private"})
DATA_VOLUME = "/system/volumes/data"
# `/Users/Shared` is a shared drop folder, not anyone's home.
NOT_HOMES = frozenset({"shared"})

ESCALATORS = frozenset({"sudo", "sudoedit", "doas", "su"})
# Programs that never run a word they are handed, so naming sudo to them is data.
DATA_COMMANDS = frozenset({
    "echo", "printf", "print", "rg", "grep", "egrep", "fgrep", "ugrep", "ag", "git", "gh", "man",
    "which", "whereis", "whence", "where", "type", "command", "apropos", "whatis", "wc", "head",
    "tail", "cat", "less", "more", "sort", "uniq", "diff", "jq", "true", "false", "test", "[",
    ":"})
# Programs that take a bare word as a file, a test name or a value, never as a program to run.
# Their own launch options are read where they have one (cargo's `--config`).
ARGV_INERT = frozenset({"cargo", "rustc", "tee", "touch", "mkdir", "cp", "mv", "ln", "rm"})
# Interpreters run a script FILE, so a bare word is its argument; with inline code (`-c`, `-e`,
# `-m`, `-`) that code may run the word, so then it is not data.
INTERPRETER_INLINE = {
    "python": re.compile(r"^-$|^-[A-Za-z]*[cm]"),
    "python3": re.compile(r"^-$|^-[A-Za-z]*[cm]"),
    "node": re.compile(r"^-$|^-[ep]$|^--(?:eval|print)(?:=|$)"),
    "ruby": re.compile(r"^-$|^-[A-Za-z]*e"),
    "perl": re.compile(r"^-$|^-[A-Za-z]*[eE]"),
}
SHELLS = frozenset({"sh", "bash", "zsh", "dash", "ksh", "mksh", "fish", "ash"})
# Builtins that read a script, here from a here-document.
SOURCERS = frozenset({"source", "."})
# Shell options whose value is the next word, so the value is not read as a script file.
SHELL_VALUE_OPTS = frozenset({"-o", "+o", "-O", "+O", "--rcfile", "--init-file"})

GENERIC_WALKERS = frozenset({
    "du", "gdu", "ls", "gls", "tree", "stat", "gstat", "eza", "exa", "lsd", "dust", "ncdu", "dua"})
PATTERN_WALKERS = frozenset({"rg", "ag"})
GREPS = frozenset({"grep", "egrep", "fgrep", "ugrep", "ggrep"})
FINDS = frozenset({"find", "gfind", "bfs"})
FDS = frozenset({"fd", "fdfind"})
WALKERS = GENERIC_WALKERS | PATTERN_WALKERS | GREPS | FINDS | FDS | {"mdfind"}

# Options whose value is the NEXT word, so it is not read as a root.
VALUE_OPTS = {
    "du": {"-d", "-B", "-t", "-X", "--max-depth", "--exclude", "--block-size", "--threshold",
           "--exclude-from", "--time-style", "--files0-from"},
    "ls": {"-w", "-I", "-T", "--hide", "--ignore", "--block-size", "--format", "--sort", "--time",
           "--time-style", "--width", "--tabsize", "--quoting-style", "--indicator-style"},
    "tree": {"-L", "-P", "-I", "-o", "-H", "-T", "--charset", "--filelimit", "--sort",
             "--timefmt", "--fromfile"},
    "stat": {"-f", "-t", "-c", "--format", "--printf"},
    "rg": {"-e", "-f", "-g", "-t", "-T", "-m", "-A", "-B", "-C", "-E", "-M", "-j", "-d", "-r",
           "--regexp", "--file", "--glob", "--iglob", "--type", "--type-not", "--max-count",
           "--after-context", "--before-context", "--context", "--encoding", "--max-columns",
           "--threads", "--max-depth", "--replace", "--sort", "--sortr", "--colors", "--color",
           "--type-add", "--pre", "--pre-glob", "--max-filesize", "--context-separator",
           "--field-match-separator", "--path-separator", "--ignore-file", "--engine"},
    "fd": {"-e", "-t", "-E", "-d", "-c", "-j", "-S", "--extension", "--type", "--exclude",
           "--max-depth", "--min-depth", "--exact-depth", "--color", "--threads", "--size",
           "--changed-within", "--changed-before", "--owner", "--path-separator",
           "--max-results", "--ignore-file", "--format", "--base-directory", "--search-path"},
    "grep": {"-e", "-f", "-m", "-A", "-B", "-C", "-d", "-D", "--regexp", "--file", "--include",
             "--exclude", "--exclude-dir", "--max-count", "--context", "--label", "--color",
             "--colour", "--directories", "--devices"},
}
for _alias, _base in (("gdu", "du"), ("dust", "du"), ("ncdu", "du"), ("dua", "du"),
                      ("gls", "ls"), ("eza", "ls"), ("exa", "ls"), ("lsd", "ls"),
                      ("gstat", "stat"), ("ag", "rg"), ("fdfind", "fd")):
    VALUE_OPTS[_alias] = VALUE_OPTS[_base]
for _g in GREPS:
    VALUE_OPTS[_g] = VALUE_OPTS["grep"]
XARGS_VALUE_OPTS = frozenset({"-I", "-L", "-n", "-P", "-s", "-E", "-d", "-a", "--max-args",
                              "--max-procs", "--arg-file", "--delimiter", "--replace", "--eof",
                              "--max-chars", "--max-lines", "--process-slot-var"})

# Raw-text readings. A privacy path is looked for in the WHOLE command text, at any position, so
# inline code, a glued option, a message and a here-document body are all read the same way.
_LEAF = (r"(?:downloads|documents|desktop|music|movies|pictures"
         r"|library/+(?:mail|messages|safari|calendars|photos))(?![\w.-])")
_LIB_LEAF = r"(?:mail|messages|safari|calendars|photos)(?![\w.-])"
# Quotes and backslashes join a path the shell joins; dropping them only finds more.
_QUOTING = re.compile(r"['\"\\]")
ESCALATOR_RE = re.compile(r"(?<![\w.-])(?:sudo|sudoedit|doas|su)(?![\w.-])")
ADMIN_RE = re.compile(r"with\s+administrator\s+privileges", re.I)
RAW_WORD = re.compile(r"[^\s'\"`;|&()<>]+")

UNKNOWN_CWD = None
MAX_DEPTH = 6
_BRACE = re.compile(r"\{[^{}]*(?:,|\.\.)[^{}]*\}")
# Stands where a here-document's delimiter stood; the body is kept aside under its number.
HEREDOC_MARK = re.compile("\x02HD(\\d+)\x02")


class Refused(Exception):
    """Carries the reason the denial prints."""


# ---------------------------------------------------------------------------------------------
# Paths as text.


def _home() -> str | None:
    home = os.environ.get("HOME")
    return _norm(home) if home and home.startswith("/") else None


def _norm(path: str) -> str:
    """A whole absolute path, folded the way the disk folds it."""
    p = posixpath.normpath(re.sub(r"/+", "/", path)).casefold()
    if p.startswith("//"):
        p = p[1:]
    if p == DATA_VOLUME:
        p = "/"
    elif p.startswith(DATA_VOLUME + "/"):
        p = p[len(DATA_VOLUME):]
    if p == "/var" or p.startswith("/var/"):
        p = "/private" + p
    return p


def _norm_prefix(prefix: str) -> str:
    """A path PREFIX whose last component may be partial: the complete part is folded, the partial
    one kept, so `/Users/e` stays a prefix of every `/Users/e...`."""
    cut = prefix.rfind("/")
    head, partial = prefix[:cut], prefix[cut + 1:]
    head = _norm(head or "/")
    return head.rstrip("/") + "/" + partial.casefold()


def _homes(path: str) -> set[str]:
    out = set()
    home = _home()
    if home:
        out.add(home)
    m = re.match(r"^/users/([^/]+)(?:/|$)", path)
    if m and m.group(1) not in NOT_HOMES:
        out.add("/users/" + m.group(1))
    return out


def _privacy_targets(home: str) -> list[str]:
    return ([f"{home}/{leaf}" for leaf in HOME_LEAVES]
            + [f"{home}/library/{leaf}" for leaf in LIBRARY_LEAVES])


def _whole_targets(home: str) -> list[str]:
    return [home if not sub else f"{home}/{sub}" for sub in WHOLE_HOME_SUBS]


def _under(path: str, top: str) -> bool:
    return path == top or path.startswith(top.rstrip("/") + "/")


def _above(path: str, below: str) -> bool:
    return path != below and below.startswith(path.rstrip("/") + "/")


def _privacy_hit(path: str) -> str | None:
    for home in _homes(path):
        for target in _privacy_targets(home):
            if _under(path, target):
                return target
    return None


def _walk_hit(path: str) -> str | None:
    for home in _homes(path):
        for target in _whole_targets(home):
            if path == target:
                return target
        for target in _whole_targets(home) + _privacy_targets(home):
            if _above(path, target):
                return target
    for target in WHOLE_SYSTEM:
        if path == target or _above(path, target):
            return target
    if path in HOME_ANCESTORS:
        return "every home folder"
    return None


def _tail_privacy(prefix: str, tail: str) -> bool:
    """Whether a word that is `prefix` + anything + `tail` could name a privacy folder."""
    if not tail.startswith("/"):
        return False
    # Where the unknown part could end: a home folder, its Library, or (unknown from the start)
    # the root itself.
    anchors = [a for home in _homes(prefix) for a in (home, home + "/library")
               if a.startswith(prefix)]
    if prefix == "":
        anchors.append("")
    if prefix == "" or "/users/".startswith(prefix) or re.fullmatch(r"/users/[^/]*", prefix):
        # Any user's home: a stand-in name, since the unknown part could spell any of them.
        anchors += ["/users/someone", "/users/someone/library"]
    return any(_privacy_hit(_norm(anchor + tail)) for anchor in anchors)


def _undecided_hit(prefix: str, tail: str, walk: bool) -> str | None:
    """Reason a word known only as `prefix` + anything + `tail` could be refused, or None."""
    if prefix == "":
        if walk:
            return "an unknown path"
        return "a privacy folder" if _tail_privacy(prefix, tail) else None
    targets = []
    for home in _homes(prefix):
        targets += _privacy_targets(home)
    for target in targets:
        if target.startswith(prefix) or _under(prefix.rstrip("/"), target):
            return target
    any_user = "/users/".startswith(prefix) or re.fullmatch(r"/users/[^/]*", prefix)
    if _tail_privacy(prefix, tail):
        return "a privacy folder"
    if walk:
        if any_user:
            return "every home folder"
        walk_targets = list(WHOLE_SYSTEM) + sorted(HOME_ANCESTORS) + targets
        for home in _homes(prefix):
            walk_targets += _whole_targets(home)
        for target in walk_targets:
            if target.startswith(prefix) or target + "/" == prefix:
                return target
    return None


def _home_spelling() -> str:
    """Every way the text can spell a home folder: `~`, `~user`, `$HOME`, `${HOME}`, any
    `/Users/<name>` (the data-volume spelling contains it) and this process's own home."""
    alts = [r"~[\w.-]*", r"\$home", r"\$\{home\}", r"/users/(?!shared/)[^/\s]+"]
    home = os.environ.get("HOME")
    if home and home.startswith("/"):
        alts.append(re.escape(home.casefold().rstrip("/")))
    return "(?:" + "|".join(alts) + ")"


def _text_privacy(command: str) -> str | None:
    """A privacy path anywhere in the text, before any `..` is folded, or a privacy folder named
    after an option that sets the working directory to a home folder (`tar -C ~ Documents`)."""
    text = _QUOTING.sub("", command).casefold()
    home = _home_spelling()
    m = re.search(home + r"/+" + _LEAF, text)
    if m:
        return m.group(0)
    for m in re.finditer(r"(?:-c|--directory|--chdir)(?:\s+|=)?" + home
                         + r"(/+library)?/*(?=\s|$)", text):
        leaf = _LIB_LEAF if m.group(1) else _LEAF
        hit = re.search(r"(?<![\w./-])" + leaf, text[m.end():])
        if hit:
            return f"{m.group(0)} ... {hit.group(0)}"
    return None


# Variables the documented commands use for scratch roots. Unset, each stands for a folder that is
# not a home folder, unless the line itself gives it a value.
SCRATCH_ROOTS = {"SCRATCHPAD": "/scratchpad", "CLAUDE_PROJECT_DIR": "/project-dir"}
REAP_ROOT = re.compile(r"\$\(\s*python3?\s+(?:-B\s+)?(?:\S*/)?\.claude/tools/reap\.py\s+root\s*\)")


def _pin_scratch_roots(command: str) -> str:
    text = REAP_ROOT.sub("/reap-root", command)
    for name, stand_in in SCRATCH_ROOTS.items():
        use = _use_of(name)
        if name in os.environ or not use.search(text) or _SETS_VARIABLES.search(text):
            continue
        if re.search(r"(?<![\w$])" + name + r"(?!\w)", use.sub("", text)):
            continue
        text = use.sub(stand_in, text)
    return text


# ---------------------------------------------------------------------------------------------
# Words.


def _parts(word: str, globs: bool = True) -> list[tuple[str, str]]:
    """`word` as ('lit', text) and ('unk', 'glob'|'var') parts, with `~` and plain variables taken
    from this process's environment. `globs=False` reads pattern characters as the literal text a
    quoted word hands its program."""
    parts: list[tuple[str, str]] = []

    def lit(text):
        if parts and parts[-1][0] == "lit":
            parts[-1] = ("lit", parts[-1][1] + text)
        else:
            parts.append(("lit", text))

    i, n = 0, len(word)
    if word.startswith("~"):
        m = re.match(r"~([A-Za-z0-9._-]*)(?=/|$)", word)
        if m and m.group(1) == "":
            home = os.environ.get("HOME")
            parts.append(("lit", home) if home else ("unk", "var"))
            i = m.end()
        elif m:
            lit("/Users/" + m.group(1))
            i = m.end()
        else:
            parts.append(("unk", "var"))
            i = 1
    while i < n:
        if word.startswith(SUBST, i):
            parts.append(("unk", "var"))
            i += len(SUBST)
            continue
        c = word[i]
        if c == "$":
            braced = re.match(r"\{([A-Za-z_][A-Za-z0-9_]*)\}", word[i + 1:])
            bare = re.match(r"[A-Za-z_][A-Za-z0-9_]*", word[i + 1:])
            name = braced.group(1) if braced else bare.group(0) if bare else None
            if name is not None:
                value = os.environ.get(name)
                if value is None:
                    parts.append(("unk", "var"))
                else:
                    lit(value)
                i += 1 + (braced.end() if braced else bare.end())
                continue
            if word[i + 1:i + 2] == "{":
                end = word.find("}", i)
                parts.append(("unk", "var"))
                i = n if end < 0 else end + 1
                continue
            if word[i + 1:i + 2] and (word[i + 1].isdigit() or word[i + 1] in "@*#?$!-"):
                parts.append(("unk", "var"))
                i += 2
                continue
            lit("$")
            i += 1
            continue
        if globs and c in "*?[":
            parts.append(("unk", "glob"))
            i += 1
            continue
        if globs and c == "{":
            m = _BRACE.match(word, i)
            if m:
                parts.append(("unk", "glob"))
                i = m.end()
                continue
        lit(c)
        i += 1
    return parts


def _candidates(token: str) -> list[str]:
    """The texts in one shell word that can name a path: the word, the value after `=`, and the
    target of a redirection glued to its operator."""
    out = [token]
    m = re.match(r"^\d*(?:&>>|&>|>>|>\||>&|<&|<>|<<<|<|>)", token)
    if m and token[m.end():]:
        out.append(token[m.end():])
    if "=" in token and not token.startswith("="):
        out.append(token.split("=", 1)[1])
    return out


def _judge_word(word: str, cwds: list, walk: bool, globs: bool = True) -> str | None:
    """Reason `word`, read as a path, is refused, or None."""
    if not word:
        return None
    parts = _parts(word, globs)
    if all(kind == "lit" for kind, _ in parts):
        text = "".join(value for _, value in parts)
        places = []
        if text.startswith("/"):
            places = [_norm(text)]
        else:
            for cwd in cwds:
                if cwd is UNKNOWN_CWD:
                    hit = _undecided_hit("", "/" + text.casefold(), walk)
                    if hit:
                        return hit
                else:
                    places.append(_norm(cwd + "/" + text))
        for place in places:
            hit = _privacy_hit(place) or (_walk_hit(place) if walk else None)
            if hit:
                return hit
        return None
    first = next(k for k, (kind, _) in enumerate(parts) if kind == "unk")
    last = max(k for k, (kind, _) in enumerate(parts) if kind == "unk")
    prefix = "".join(value for _, value in parts[:first])
    tail = "".join(value for _, value in parts[last + 1:]).casefold()
    if prefix.startswith("/"):
        prefixes = [_norm_prefix(prefix)]
    elif prefix == "" and parts[0][1] == "var":
        prefixes = [""]
    else:
        prefixes = ["" if cwd is UNKNOWN_CWD else _norm_prefix(cwd.rstrip("/") + "/" + prefix)
                    for cwd in cwds]
    for p in prefixes:
        hit = _undecided_hit(p, tail, walk)
        if hit:
            return hit
    return None


def _judge_token(token: str, cwds: list, walk: bool, globs: bool = True) -> str | None:
    for text in _candidates(token):
        hit = _judge_word(text, cwds, walk, globs)
        if hit:
            return hit
    return None


def _program(word: str, bracket: bool = False) -> str | None:
    """The program a command word names (its file name), or None when it cannot be told.
    `bracket` reads the word `[` as the test builtin, for a line `_bracket_is_test` admits."""
    if bracket and word == "[":
        return "["
    word = word[1:] if word.startswith("=") and len(word) > 1 else word
    parts = _parts(word)
    if all(kind == "lit" for kind, _ in parts):
        return posixpath.basename("".join(value for _, value in parts))
    last = max(k for k, (kind, _) in enumerate(parts) if kind == "unk")
    tail = "".join(value for _, value in parts[last + 1:])
    if "/" in tail:
        return posixpath.basename(tail)
    return None


# ---------------------------------------------------------------------------------------------
# Commands.


class Context:
    def __init__(self, cwd, raw: str):
        self.cwds = [cwd if isinstance(cwd, str) and cwd.startswith("/") else UNKNOWN_CWD]
        self.raw = raw
        self.line_tokens: list[str] = []
        # Here-document bodies by number: (delimiter was quoted, body text).
        self.heredocs: dict[int, tuple[bool, str]] = {}
        # Top-level `for NAME in WORDS` variables nothing else on the line can change.
        self.loops: dict[str, list[str]] = {}
        # Quoted pattern words read as text, set only for a line `_exempt_line` admits.
        self.literal: frozenset = frozenset()
        # Whether the bare word `[` is the test builtin, set only for a line `_bracket_is_test`
        # admits.
        self.bracket = False

    def add_cwd(self, cwd):
        if cwd not in self.cwds:
            self.cwds.append(cwd)


def _skip_xargs(tokens: list[str], j: int) -> int:
    j += 1
    while j < len(tokens) and tokens[j].startswith("-") and tokens[j] != "-":
        if tokens[j] == "--":
            return j + 1
        j += 2 if tokens[j] in XARGS_VALUE_OPTS else 1
    return j


def _command_at(tokens: list[str], i: int):
    """(index of the command word from `i`, whether xargs feeds it) past assignments, redirections
    and launchers. Refuses an escalator met on the way, and a launcher whose options cannot be
    read when an escalator follows it."""
    j, n, fed = i, len(tokens), False
    while j < n:
        t = tokens[j]
        if ENV_ASSIGN.match(t):
            j += 1
            continue
        span = _redirection_span(tokens, j)
        if span is not None:
            j = span
            continue
        name = _program(t)
        if name in ESCALATORS:
            raise Refused(_SUDO.format(word=t))
        if name == "xargs":
            fed = True
            j = _skip_xargs(tokens, j)
            continue
        if name in WRAPPER_GRAMMARS:
            end = _skip_wrapper(tokens, j)
            if end is None:
                rest = tokens[j + 1:]
                if any(_program(r) in ESCALATORS for r in rest):
                    raise Refused(_SUDO.format(word=t))
                return None, fed
            if name == "command" and any(
                    not o.startswith("--") and ("v" in o or "V" in o)
                    for o in tokens[j + 1:end] if o.startswith("-")):
                return j, fed
            j = end
            continue
        break
    return (j if j < n else None), fed


def _command_words(tokens: list[str]):
    """Every (index, xargs-fed) the shell reads as a command word, through compound grammar."""
    i, n, at_cmd = 0, len(tokens), True
    while i < n:
        if not at_cmd:
            at_cmd = tokens[i] in CMD_POS_PUNCT
            i += 1
            continue
        k, fed = _command_at(tokens, i)
        if k is None:
            return
        if tokens[k] in CMD_POS_PUNCT or tokens[k] in SHELL_KEYWORDS:
            i = k + 1
            if tokens[k] in KEYWORDS_BEFORE_WORDS:
                at_cmd = False
            elif (tokens[k] in KEYWORDS_NAME_THEN_COMMAND
                    and tokens[k + 2:k + 3] and tokens[k + 2] in COMPOUND_OPENERS):
                i = k + 2
            continue
        yield k, fed
        i, at_cmd = k + 1, False


def _args(tokens: list[str], k: int) -> list[str]:
    """The words handed to the command at `k`, without redirections, up to a closing paren."""
    out, j = [], k + 1
    while j < len(tokens) and tokens[j] not in CMD_POS_PUNCT:
        span = _redirection_span(tokens, j)
        if span is not None:
            j = span
            continue
        out.append(tokens[j])
        j += 1
    return out


def _operands(args: list[str], value_opts) -> list[str]:
    out, i, ended = [], 0, False
    while i < len(args):
        a = args[i]
        if ended or not a.startswith("-") or a == "-":
            out.append(a)
            i += 1
            continue
        if a == "--":
            ended = True
            i += 1
            continue
        if a.startswith("--"):
            i += 2 if "=" not in a and a in value_opts else 1
            continue
        i += 2 if a in value_opts else 1
    return out


def _option_values(args: list[str], names) -> list[str]:
    out = []
    for i, a in enumerate(args):
        flag, eq, glued = a.partition("=")
        if flag in names:
            if eq:
                out.append(glued)
            elif i + 1 < len(args):
                out.append(args[i + 1])
    return out


INDEX = object()


def _walk_roots(name: str, args: list[str]):
    """The roots a walker reads, `["."]` when it defaults to the working directory, INDEX for a
    search of the whole Spotlight index, or None when it walks nothing."""
    if name == "mdfind":
        roots = _option_values(args, {"-onlyin"})
        return roots or INDEX
    if name in FINDS:
        roots, i = [], 0
        while i < len(args) and args[i] in ("-H", "-L", "-P", "-E", "-X", "-x", "-s", "-d", "-f"):
            if args[i] == "-f" and i + 1 < len(args):
                roots.append(args[i + 1])
                i += 1
            i += 1
        while i < len(args) and not args[i].startswith("-") and args[i] not in ("(", "!", ")"):
            roots.append(args[i])
            i += 1
        return roots or ["."]
    opts = VALUE_OPTS.get(name, set())
    if name in GREPS:
        recursive = any(
            a in ("--recursive", "--dereference-recursive", "--directories=recurse")
            or (a.startswith("-") and not a.startswith("--") and re.search(r"[rR]", a))
            for a in args) or "recurse" in _option_values(args, {"-d", "--directories"})
        if not recursive:
            return None
    ops = _operands(args, opts)
    if name in FDS:
        roots = ops[1:] + _option_values(args, {"--search-path", "--base-directory"})
        return roots or ["."]
    if name in PATTERN_WALKERS or name in GREPS:
        given = _option_values(args, {"-e", "-f", "--regexp", "--file"})
        paths = ops if (given or "--files" in args) else ops[1:]
        return paths or ["."]
    return ops or ["."]


def _shell_payload(args: list[str]):
    """(the `-c` string, or None; whether the shell reads its script from stdin). A script FILE
    operand is neither: its contents are not on the line (KNOWN OPEN)."""
    i = 0
    while i < len(args):
        a = args[i]
        if a == "--":
            i += 1
            break
        if a == "-":
            return None, True
        if a in SHELL_VALUE_OPTS:
            i += 2
            continue
        if a.startswith("--"):
            i += 1
            continue
        if a[:1] in "-+" and len(a) > 1:
            if "c" in a[1:]:
                rest = [x for x in args[i + 1:] if not x.startswith(("-", "+"))]
                return (rest[0] if rest else ""), False
            if "s" in a[1:]:
                return None, True
            i += 1
            continue
        break
    return None, i >= len(args)


def _raw_refusal(text: str, ctx: Context) -> str | None:
    """The raw-text reading, for text a shell runs that no word reading reaches."""
    if ESCALATOR_RE.search(text):
        return _SUDO.format(word="sudo")
    for word in RAW_WORD.findall(text):
        if word.startswith(("~", "$", "/")):
            hit = _judge_word(word, ctx.cwds, walk=True)
            if hit:
                return _WALK.format(cmd="a script read from stdin", word=word, target=hit)
    return None


def _env_split_strings(tokens: list[str]) -> list[str]:
    """The `-S`/`--split-string` values of every `env` in the segment: env splits each into a
    command line and runs it, so it is read as one."""
    out = []
    for e, t in enumerate(tokens):
        if _program(t) != "env":
            continue
        j = e + 1
        while j < len(tokens) and tokens[j] not in CMD_POS_PUNCT:
            a = tokens[j]
            if a == "--" or not a.startswith("-") and not ENV_ASSIGN.match(a):
                break
            if a.startswith("--"):
                flag, eq, glued = a.partition("=")
                if flag == "--split-string":
                    if eq:
                        out.append(glued)
                    elif j + 1 < len(tokens):
                        out.append(tokens[j + 1])
                elif flag in ("--unset", "--chdir") and not eq:
                    j += 1
            elif a.startswith("-"):
                for c, ch in enumerate(a[1:], 1):
                    if ch in "uCP":
                        if c == len(a) - 1:
                            j += 1
                        break
                    if ch == "S":
                        rest = a[c + 1:]
                        if rest:
                            out.append(rest)
                        elif j + 1 < len(tokens):
                            out.append(tokens[j + 1])
                        break
            j += 1
    return out


def _handed_commands(name: str, args: list[str]) -> list[str]:
    """Command lines a DATA command runs from its options: git's `-c` values and `!` aliases,
    rg's `--pre`, man's pager. Every git `-c` value is read, since many keys name a program; one
    that starts with `$(...)` is therefore refused as a program named at run time."""
    if name in ("git", "gh"):
        out = [v.partition("=")[2] for v in _option_values(args, {"-c"})]
        for a in args:
            if a.startswith("!"):
                out.append(a[1:])
            elif "=!" in a:
                out.append(a.split("=!", 1)[1])
        return [v[1:] if v.startswith("!") else v for v in out]
    if name in ("rg", "ag"):
        return _option_values(args, {"--pre"})
    if name == "man":
        return _option_values(args, {"-P", "--pager"})
    return []


_DELIM_END = frozenset(" \t\n;|&<>()")


def _cut_heredocs(text: str, bodies: dict) -> str:
    """`text` with every here-document body taken out, its delimiter word replaced by a numbered
    mark, and the body kept in `bodies`. Bash reads a body from the lines after its operator, so a
    body line is input to the command that holds the operator, never a command of this line. The
    operator is read wherever the shell reads it, inside `$(...)` too, even when double quotes
    surround the substitution; inside quotes it is text."""
    out, pending, stack = [], [], []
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


def _heredoc_readers(tokens: list[str], names: list[str], ctx: Context, depth: int):
    """Judge every here-document this segment feeds. A shell or `source` runs it as a script;
    an unquoted one runs its substitutions whoever reads it; a program that is not a pure data
    reader may open a path it names, and an interpreter may run what it says."""
    for t in tokens:
        for mark in HEREDOC_MARK.finditer(t):
            quoted, body = ctx.heredocs.get(int(mark.group(1)), (True, ""))
            if not quoted:
                for sub in _body_substitutions(body):
                    _analyze(sub, ctx, depth + 1)
            if any(n in SHELLS or n in SOURCERS for n in names):
                _analyze(body, ctx, depth + 1)
                continue
            readers = [n for n in names if n not in DATA_COMMANDS]
            if any(n in INTERPRETER_INLINE for n in readers) and ESCALATOR_RE.search(body):
                raise Refused(_SUDO.format(word="sudo"))
            if "osascript" in readers and ADMIN_RE.search(body):
                raise Refused(_SUDO.format(word="osascript ... with administrator privileges"))


# Words that can set a variable other than by a plain `NAME=`: their presence anywhere on the line
# voids every loop binding. Over-matching only leaves a use unresolved.
_SETS_VARIABLES = re.compile(
    r"(?<![\w.-])(?:read|printf|print|getopts|declare|typeset|local|export|readonly|eval|source|"
    r"unset|let|mapfile|readarray|select|vared|zparseopts|set)(?![\w-])|(?:^|[\s;&|(])\.(?=\s)")
_MAX_VARIANTS = 64


def _use_of(name: str) -> re.Pattern:
    return re.compile(r"\$\{" + name + r"\}|\$" + name + r"(?![A-Za-z0-9_])")


def _bind_loops(segments: list[list[str]], text: str, ctx: Context):
    """Bind each top-level `for NAME in WORDS` variable to its words, when the line gives the
    name no other value: it is never written bare except in its headers, and nothing on the line
    can set a variable by another route. A word that is itself a variable is not bound."""
    found: dict[str, list[str]] = {}
    headers: dict[str, int] = {}
    for tokens in segments:
        for i, t in enumerate(tokens):
            if t != "for" or (i and tokens[i - 1] not in ("do", "then", "else", "{", "(", "!")):
                continue
            name = tokens[i + 1] if i + 1 < len(tokens) else ""
            if not re.fullmatch(r"[A-Za-z_][A-Za-z0-9_]*", name) or tokens[i + 2:i + 3] != ["in"]:
                continue
            found.setdefault(name, []).extend(tokens[i + 3:])
            headers[name] = headers.get(name, 0) + 1
    if not found or _SETS_VARIABLES.search(text):
        return
    for name, words in found.items():
        rest = _use_of(name).sub("", text)
        bare = len(re.findall(r"(?<![A-Za-z0-9_])" + name + r"(?![A-Za-z0-9_])", rest))
        if bare != headers[name] or any("$" in w or "`" in w or SUBST in w for w in words):
            continue
        ctx.loops[name] = words


def _loop_variants(word: str, ctx: Context) -> list[str]:
    """`word` with each bound loop variable replaced by every value it can hold, the empty one
    included (a use before the loop, or a loop that never ran); an operand that comes out empty
    leaves the walker at its default, the working directory."""
    variants = [word]
    for name, values in ctx.loops.items():
        use = _use_of(name)
        if not use.search(word):
            continue
        variants = [use.sub(lambda _m, v=v: v, w) for w in variants for v in values + [""]]
        if len(variants) > _MAX_VARIANTS:
            return [word]
    return [v if v else "." for v in variants]


def _escalator_handed(name: str, args: list[str]) -> bool:
    """Whether a program that may run a word it is handed is handed sudo. A launcher this guard
    has no grammar for (`watch`, `script`, `parallel`, `pnpm exec`) is one, so only programs
    known never to run a bare argument are exempt. `find`'s `-exec` is read as its own command."""
    if name in DATA_COMMANDS or name in ARGV_INERT or name in FINDS:
        return False
    if not any(_program(a) in ESCALATORS for a in args):
        return False
    inline = INTERPRETER_INLINE.get(name)
    if inline is not None:
        return any(inline.match(a) for a in args)
    return True


def _quoted_patterns(line: str) -> set[str]:
    """Tokens of `line` whose every spelling in it quotes all its pattern characters, so the
    shell hands the program those characters as text and matches no path with them. A token one
    word spells unquoted, or that no single word spells, is left out."""
    quoted, bare = set(), set()
    for raw in _raw_words(line):
        try:
            words = shlex.split(raw)
        except ValueError:
            continue
        if len(words) != 1:
            continue
        (bare if _has_unquoted(raw, _PATTERN_CHARS) else quoted).add(words[0])
    return quoted - bare


# Programs handed a quoted pattern as text that neither glob it nor give it to a shell. Every other
# place a quoted pattern stands (a shell or eval argument, an assignment, a `for` list, a
# substitution, xargs, any other program) can be globbed later, so there it is read as a glob.
TEXT_PATTERN_PROGRAMS = frozenset({"rg", "grep", "ugrep"})
# find's operands that are patterns find matches itself, never paths.
FIND_PATTERN_OPTS = frozenset({"-name", "-iname", "-path", "-ipath", "-regex", "-iregex"})
# Filters a pipeline may carry between those programs, each with the options whose value is the
# next word. They take no file operand there, so they read only the pipe.
PIPE_FILTERS = {"head": frozenset({"-n", "-c"}), "tail": frozenset({"-n", "-c"}),
                "cut": frozenset({"-b", "-c", "-d", "-f"}), "wc": frozenset()}
# Words that run a string or a list of words as commands, where a quoted pattern is globbed later.
_RUNNERS = SHELLS | {"eval", "xargs", "parallel"}
# `>`/`>>` from stdout or stderr, the only redirect such a line may carry.
_OUT_REDIRECT = re.compile(r"^[12]?>>?")
_PLAIN_FILE = re.compile(r"^[A-Za-z0-9_./+-]+$")
# find's primaries that run, delete or write: a stage carrying one is no plain matcher.
FIND_ACTIONS = frozenset({"-exec", "-execdir", "-ok", "-okdir", "-delete", "-fprint", "-fprint0",
                          "-fprintf", "-fls"})


def _redirect_target_ok(target: str) -> bool:
    """True for `/dev/null` or a relative plain file name that cannot climb out with `..`."""
    if target == "/dev/null":
        return True
    return (bool(_PLAIN_FILE.match(target)) and not target.startswith("/")
            and ".." not in target)
# Python options that run code other than a script file, or read the script from stdin.
_PYTHON_INLINE_OPT = re.compile(r"^-[A-Za-z]*[icm]")
# Python options whose value is the next word.
_PYTHON_VALUE_OPTS = frozenset({"-W", "-X", "--check-hash-based-pycs"})


def _one_pipeline(line: str) -> bool:
    """True when nothing outside single quotes on `line` can start a second command, substitute a
    value, group or define anything, or redirect other than `>`/`>&1`/`>&2`."""
    if "\n" in line or "\r" in line or "`" in line:
        return False
    quote, i, n = "", 0, len(line)
    while i < n:
        c = line[i]
        if quote == "'":
            quote = "" if c == "'" else quote
        elif quote == '"':
            if c == "$":
                return False
            if c == "\\":
                i += 1
            quote = "" if c == '"' else quote
        elif c in "'\"":
            quote = c
        elif c == "|":
            if line[i + 1:i + 2] in ("|", "&") or line[i - 1:i] == ">":
                return False
        elif c == "&":
            if not (line[i - 1:i] == ">" and line[i + 1:i + 2] in ("1", "2")
                    and line[i + 2:i + 3] in ("", " ", "\t", "|")):
                return False
        elif c in ";(){}$<\\#":
            return False
        i += 1
    return quote == ""


# Options with which a pattern program runs another program on what it searches: (long options,
# short option letters). `grep` here may be ugrep, so it takes ugrep's. A long option is matched
# by any prefix too, since a getopt-style reader accepts one.
RUNS_PROGRAM_OPTS = {
    "rg": (frozenset({"--pre", "--pre-glob", "--search-zip"}), "z"),
    "ugrep": (frozenset({"--filter", "--query", "--pager", "--decompress"}), "Qz"),
}
RUNS_PROGRAM_OPTS["grep"] = RUNS_PROGRAM_OPTS["ugrep"]


def _runs_program(name: str, args: list[str]) -> bool:
    """True when `args` carries an option with which `name` runs another program. Any word that
    looks like one counts, an option's value included: that only refuses more."""
    longs, shorts = RUNS_PROGRAM_OPTS.get(name, (frozenset(), ""))
    for a in args:
        if a.startswith("--"):
            flag = a.split("=", 1)[0]
            if len(flag) > 2 and any(opt.startswith(flag) for opt in longs):
                return True
        elif a.startswith("-") and any(ch in a[1:] for ch in shorts):
            return True
    return False


def _stage_ok(stage: str) -> bool:
    """True when one pipeline stage is an allowed program, written as its bare name first, with
    only plain words and stdout/stderr redirects to a plain file."""
    raws = _raw_words(stage)
    words, i = [], 0
    while i < len(raws):
        raw = raws[i]
        m = _OUT_REDIRECT.match(raw)
        if m:
            rest = raw[m.end():]
            if not rest:
                i += 1
                rest = raws[i] if i < len(raws) else ""
            elif rest in ("&1", "&2") and not m.group(0).endswith(">>"):
                i += 1
                continue
            if not _redirect_target_ok(rest):
                return False
            i += 1
            continue
        if _has_unquoted(raw, ">"):
            return False
        try:
            split = shlex.split(raw)
        except ValueError:
            return False
        if len(split) != 1:
            return False
        if i == 0 and split[0] != raw:
            return False
        words.append(split[0])
        i += 1
    if not words or any(posixpath.basename(w) in _RUNNERS for w in words):
        return False
    name, args = words[0], words[1:]
    if name in TEXT_PATTERN_PROGRAMS:
        return not _runs_program(name, args)
    if name in ("python", "python3"):
        return _python_script_file(words, list(range(1, len(words))))
    if name == "find":
        return not any(a in FIND_ACTIONS for a in args)
    value_opts = PIPE_FILTERS.get(name)
    if value_opts is None:
        return False
    j = 0
    while j < len(args):
        a = args[j]
        if not a.startswith("-") or a == "-" or a.startswith("--files0"):
            return False
        j += 2 if a in value_opts else 1
    return True


# The only command words a line may hold for `[` to be the test builtin, each written exactly so.
# None of them can define, alias, disable, source or look up a command, so nothing on such a line
# can make the name `[` run anything else. An allowlist: a spelling nobody thought of is refused.
BRACKET_LINE_WORDS = frozenset({
    "[", "test", "while", "until", "do", "done", "if", "then", "elif", "else", "fi", "for", "in",
    "case", "esac", "true", "false", "echo", "printf", "sleep", "break", "continue", "exit", "gh"})
# Reserved words after which a command word follows.
_BRACKET_OPENERS = frozenset({"while", "until", "do", "if", "then", "elif", "else"})
# zsh's lowercase special parameters: assigning one changes the shell, not just a value.
_ZSH_SPECIALS = frozenset({
    "aliases", "galiases", "saliases", "dis_aliases", "dis_galiases", "dis_saliases", "functions",
    "functions_source", "dis_functions", "dis_functions_source", "builtins", "dis_builtins",
    "commands", "reswords", "dis_reswords", "options", "parameters", "modules", "nameddirs",
    "userdirs", "usergroups", "jobdirs", "jobstates", "jobtexts", "history", "historywords",
    "widgets", "keymaps", "termcap", "terminfo", "errnos", "sysparams", "patchars",
    "dis_patchars", "histchars", "prompt", "fignore", "mailpath", "langinfo", "zsh_eval_context",
    "zsh_scheduled_events", "epochtime", "precmd_functions", "preexec_functions",
    "chpwd_functions", "periodic_functions", "zshaddhistory_functions", "zshexit_functions"})
# An assignment value with nothing in it that runs, globs, splits or evaluates to an assignment:
# plain characters, `$NAME`, `${NAME}`, double quotes, and `0` where a checked `$((...))` stood.
_BRACKET_VALUE = re.compile(
    r"(?:[A-Za-z0-9_./@%+,:\"-]|\$[A-Za-z_][A-Za-z0-9_]*(?![A-Za-z0-9_\[])"
    r"|\$\{[A-Za-z_][A-Za-z0-9_]*\})*")
_ARITH_TOKEN = re.compile(r"\s+|\$?[A-Za-z_][A-Za-z0-9_]*|\d+|[=!<>]=|&&|\|\||<<|>>|.", re.S)
_ARITH_OPERAND = re.compile(r"\$?[A-Za-z_][A-Za-z0-9_]*|\d+")
_ARITH_OPERATORS = frozenset({"==", "!=", "<=", ">=", "&&", "||", "<<", ">>", "+", "-", "*", "/",
                              "%", "<", ">", "!", "&", "|", "^", "~"})
_BRACKET_OPS = (";;&", ";;", ";&", ";", "&&", "||", "|&", "|", "&", "(", ")", "\n")
_BRACKET_REDIR = re.compile(r">>|>\||>&|>|<<<|<<|<&|<>|<")


def _plain_name(name: str) -> bool:
    """A lowercase variable name the shell gives no meaning of its own."""
    return (bool(re.fullmatch(r"[a-z_][a-z0-9_]*", name)) and not _shell_set(name)
            and name not in _ZSH_SPECIALS)


def _arith_ok(body: str) -> bool:
    """True when `body` is arithmetic that assigns nothing: names, numbers, parentheses and
    operators other than `=`, `++`, `--` and the compound assignments."""
    prev_operand, prev_op, depth, operands = False, "", 0, 0
    for t in _ARITH_TOKEN.findall(body):
        if t.isspace():
            continue
        if _ARITH_OPERAND.fullmatch(t):
            if prev_operand:
                return False
            prev_operand, prev_op, operands = True, "", operands + 1
        elif t == "(":
            if prev_operand:
                return False
            depth, prev_op = depth + 1, ""
        elif t == ")":
            depth -= 1
            if depth < 0:
                return False
            prev_operand = True
        elif t in _ARITH_OPERATORS:
            if t in "+-" and prev_op in ("+", "-"):
                return False
            prev_operand, prev_op = False, t
        else:
            return False
    return depth == 0 and operands > 0


def _fold_arithmetic(text: str) -> str:
    """`text` with every `$((...))` that `_arith_ok` admits replaced by `0`. Anything else is left
    for the substitution reader, which reads it as a command."""
    out, i = [], 0
    while True:
        j = text.find("$((", i)
        if j < 0:
            out.append(text[i:])
            return "".join(out)
        k, depth, end = j + 3, 0, None
        while k < len(text):
            c = text[k]
            if c in "'\"`\\" or text.startswith("$(", k):
                break
            if c == "(":
                depth += 1
            elif c == ")":
                if depth == 0:
                    end = k if text[k + 1:k + 2] == ")" else None
                    break
                depth -= 1
            k += 1
        if end is not None and _arith_ok(text[j + 3:end]):
            out.append(text[i:j] + "0")
            i = end + 2
        else:
            out.append(text[i:j + 1])
            i = j + 1


def _expansions_plain(text: str) -> bool:
    """True when every `$` outside single quotes is `$NAME` with no subscript, `${NAME}`, or a
    special parameter: no expansion that assigns, subscripts or evaluates."""
    quote, i, n = "", 0, len(text)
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
        elif c == "$":
            rest = text[i + 1:]
            if rest.startswith("{"):
                if not re.match(r"\{[A-Za-z_][A-Za-z0-9_]*\}", rest):
                    return False
            elif rest.startswith("["):
                return False
            else:
                name = re.match(r"[A-Za-z_][A-Za-z0-9_]*", rest)
                if name and rest[name.end():name.end() + 1] == "[":
                    return False
        i += 1
    return True


def _bracket_lex(text: str):
    """`text` as ('word', raw), ('op', operator) and ('redir', operator) tokens, quotes and
    backslashes kept in each word, or None for text this does not read: an unclosed quote, a
    carriage return, a comment, or a here-document."""
    toks, word, started, i, n = [], [], False, 0, len(text)

    def flush():
        nonlocal word, started
        if started:
            toks.append(("word", "".join(word)))
        word, started = [], False

    while i < n:
        c = text[i]
        if c in " \t":
            flush()
            i += 1
        elif c == "\r" or (c == "#" and not started):
            return None
        elif c == "'":
            j = text.find("'", i + 1)
            if j < 0:
                return None
            word.append(text[i:j + 1])
            started, i = True, j + 1
        elif c == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            if j >= n:
                return None
            word.append(text[i:j + 1])
            started, i = True, j + 1
        elif c == "\\":
            word.append(text[i:i + 2])
            started, i = True, i + 2
        elif c in "<>":
            if started and "".join(word).isdigit():
                word, started = [], False
            flush()
            op = _BRACKET_REDIR.match(text, i).group(0)
            if op in ("<<", "<<<"):
                return None
            toks.append(("redir", op))
            i += len(op)
        elif text.startswith("&>", i):
            flush()
            op = "&>>" if text.startswith("&>>", i) else "&>"
            toks.append(("redir", op))
            i += len(op)
        else:
            op = next((o for o in _BRACKET_OPS if text.startswith(o, i)), None)
            if op is None:
                word.append(c)
                started, i = True, i + 1
            else:
                flush()
                toks.append(("op", op))
                i += len(op)
    flush()
    return toks


def _bracket_args_ok(cmd: str | None, args: list[str]) -> bool:
    """Arguments that cannot assign: `printf -v` assigns a variable, and a test's `-v`/`-R` or a
    subscript evaluates arithmetic that can."""
    if cmd in ("[", "test"):
        return not any("[" in a or a in ("-v", "-R") for a in args)
    if cmd == "printf" and args:
        first = args[0]
        if "$" in first or "`" in first or SUBST in first:
            return False
        try:
            value = shlex.split(first)
        except ValueError:
            return False
        return not (value and value[0].startswith("-"))
    return True


def _bracket_walk(toks) -> bool:
    """True when every command word in `toks` is in BRACKET_LINE_WORDS, every assignment is a
    plain name given a plain value, and `for`/`case` headers read as written."""
    cases: list[str] = []
    expect, at_cmd, cmd, args = None, True, None, []
    i = 0
    while i < len(toks):
        kind, v = toks[i]
        i += 1
        if cases and cases[-1] == "pattern":
            if kind == "op" and v in ("\n", "(", "|"):
                continue
            if kind == "op" and v == ")":
                cases[-1], at_cmd = "body", True
                continue
            if kind == "word":
                if v == "esac":
                    cases.pop()
                    at_cmd = False
                continue
            return False
        if expect:
            if kind == "op" and v == "\n" and expect == "case_in":
                continue
            if kind != "word":
                return False
            if expect == "for_name":
                if not _plain_name(v):
                    return False
                expect = "for_in"
            elif expect == "for_in":
                if v != "in":
                    return False
                expect, at_cmd = None, False
            elif expect == "case_subject":
                expect = "case_in"
            else:
                if v != "in":
                    return False
                expect = None
                cases.append("pattern")
            continue
        if kind == "redir":
            if i >= len(toks) or toks[i][0] != "word":
                return False
            i += 1
            continue
        if kind == "op":
            if v in ("(", ")"):
                return False
            if not _bracket_args_ok(cmd, args):
                return False
            cmd, args, at_cmd = None, [], True
            if v in (";;", ";&", ";;&"):
                if not cases or cases[-1] != "body":
                    return False
                cases[-1] = "pattern"
            continue
        if not at_cmd:
            args.append(v)
            continue
        assign = re.fullmatch(r"([A-Za-z_][A-Za-z0-9_]*)=(.*)", v, re.S)
        if assign:
            if not (_plain_name(assign.group(1)) and _BRACKET_VALUE.fullmatch(assign.group(2))):
                return False
            continue
        if v not in BRACKET_LINE_WORDS or v == "in":
            return False
        if v in _BRACKET_OPENERS:
            continue
        if v in ("done", "fi"):
            at_cmd = False
        elif v == "esac":
            if not cases:
                return False
            cases.pop()
            at_cmd = False
        elif v == "for":
            expect = "for_name"
        elif v == "case":
            expect = "case_subject"
        else:
            cmd, args, at_cmd = v, [], False
    return _bracket_args_ok(cmd, args) and not cases and expect is None


def _bracket_is_test(command: str, depth: int = 0) -> bool:
    """True when `command`, and every substitution in it, holds only the command words in
    BRACKET_LINE_WORDS, written bare, and plain assignments: then nothing on the line can make the
    bare word `[` anything but the test builtin. Otherwise `[` is read as a glob, as everywhere."""
    if depth > MAX_DEPTH:
        return False
    masked, bodies = _mask_substitutions(_fold_arithmetic(command))
    if not all(_bracket_is_test(body, depth + 1) for body in bodies):
        return False
    if not _expansions_plain(masked):
        return False
    toks = _bracket_lex(masked)
    return toks is not None and _bracket_walk(toks)


def _exempt_line(line: str) -> bool:
    """True when `line` is one simple command or one `|` pipeline of allowed programs, the only
    shape in which a quoted pattern handed to them stays text."""
    return _one_pipeline(line) and all(_stage_ok(s) for s in split_segments(line))


def _python_script_file(tokens: list[str], at: list[int]) -> bool:
    """True when the python command whose arguments sit at `at` runs a script FILE written as a
    plain literal `.py` path, with no option that runs other code or drops into a prompt."""
    j = 0
    while j < len(at):
        a = tokens[at[j]]
        if a == "--":
            j += 1
            break
        if not a.startswith("-") or a == "-":
            break
        if _PYTHON_INLINE_OPT.match(a):
            return False
        j += 2 if a in _PYTHON_VALUE_OPTS else 1
    if j >= len(at):
        return False
    script = tokens[at[j]]
    if not script.endswith(".py") or not all(kind == "lit" for kind, _ in _parts(script)):
        return False
    return not any(INTERPRETER_INLINE["python3"].match(tokens[i]) for i in at)


def _arg_indices(tokens: list[str], k: int) -> list[int]:
    """Positions of the words `_args` hands the command at `k`."""
    out, j = [], k + 1
    while j < len(tokens) and tokens[j] not in CMD_POS_PUNCT:
        span = _redirection_span(tokens, j)
        if span is not None:
            j = span
            continue
        out.append(j)
        j += 1
    return out


def _text_positions(tokens: list[str]) -> set[int]:
    """Positions of `tokens`, one stage of an exempt line, where its program receives the word as
    text."""
    name, at = tokens[0], _arg_indices(tokens, 0)
    if name in TEXT_PATTERN_PROGRAMS:
        return set(at)
    if name in ("python", "python3"):
        return set(at) if _python_script_file(tokens, at) else set()
    if name == "find":
        return {j for j in at if tokens[j - 1] in FIND_PATTERN_OPTS}
    return set()


def _segment(tokens: list[str], ctx: Context, depth: int):
    text_at = _text_positions(tokens) if ctx.literal else set()
    for j, t in enumerate(tokens):
        hit = _judge_token(t, ctx.cwds, walk=False, globs=not (t in ctx.literal and j in text_at))
        if hit:
            raise Refused(_PRIVACY.format(word=t, target=hit))
    for line in _env_split_strings(tokens):
        _analyze(line, ctx, depth + 1)
    words = list(_command_words(tokens))
    for k, fed in words:
        word = tokens[k]
        name = _program(word, ctx.bracket)
        if name is None:
            raise Refused(_OPAQUE.format(word=word.replace(SUBST, "$(...)")))
        args = _args(tokens, k)
        if _escalator_handed(name, args):
            raise Refused(_SUDO.format(word=f"{name} ... sudo"))
        if name == "cargo" and any(ESCALATOR_RE.search(v)
                                   for v in _option_values(args, {"--config"})):
            raise Refused(_SUDO.format(word="cargo --config ... sudo"))
        for line in _handed_commands(name, args):
            _analyze(line, ctx, depth + 1)
        if name in SHELLS:
            payload, stdin = _shell_payload(args)
            if payload is not None:
                _analyze(payload, ctx, depth + 1)
            elif stdin:
                reason = _raw_refusal(ctx.raw, ctx)
                if reason:
                    raise Refused(reason)
        elif name == "eval":
            _analyze(" ".join(args), ctx, depth + 1)
        elif name == "alias":
            for a in args:
                if "=" in a:
                    _analyze(a.split("=", 1)[1], ctx, depth + 1)
        elif name == "osascript" and ADMIN_RE.search(" ".join(args)):
            raise Refused(_SUDO.format(word="osascript ... with administrator privileges"))
        elif name in FINDS:
            for i, a in enumerate(args):
                if a in ("-exec", "-execdir", "-ok", "-okdir"):
                    sub = args[i + 1:]
                    end = next((j for j, x in enumerate(sub) if x in (";", "+")), len(sub))
                    _analyze(shlex.join(sub[:end]), ctx, depth + 1)
        if name in ("cd", "pushd"):
            targets = [a for a in args if not a.startswith("-")]
            if args and args[0] == "-":
                pass
            elif not targets:
                home = _home()
                ctx.add_cwd(home if home else UNKNOWN_CWD)
            else:
                _add_cd(targets[0], ctx)
        elif name == "popd":
            ctx.add_cwd(UNKNOWN_CWD)
        for e in range(k):
            if _program(tokens[e]) == "env":
                for value in _option_values(tokens[e + 1:k], {"-C", "--chdir"}):
                    _add_cd(value, ctx)
        if name in WALKERS:
            roots = _walk_roots(name, args)
            if roots is INDEX:
                raise Refused(_INDEX)
            if roots is None:
                continue
            if fed and any(_judge_token(t, ctx.cwds, walk=True) for t in ctx.line_tokens):
                raise Refused(_WALK.format(cmd=f"xargs {name}", word="its input",
                                           target="a folder this line names"))
            # A loop binding holds only in this shell, so a nested payload is judged unbound.
            for root in roots:
                hit = next((h for v in (_loop_variants(root, ctx) if depth == 0 else [root])
                            if (h := _judge_word(v, ctx.cwds, walk=True))), None)
                if hit:
                    shown = root.replace(SUBST, "$(...)")
                    if hit == "an unknown path":
                        raise Refused(_UNDECIDABLE.format(cmd=name, word=shown))
                    raise Refused(_WALK.format(cmd=name, word=shown, target=hit))
    _heredoc_readers(tokens, [_program(tokens[k]) for k, _ in words], ctx, depth)


def _add_cd(target: str, ctx: Context):
    parts = _parts(target)
    if not all(kind == "lit" for kind, _ in parts):
        ctx.add_cwd(UNKNOWN_CWD)
        return
    text = "".join(value for _, value in parts)
    if text.startswith("/"):
        ctx.add_cwd(_norm(text))
        return
    for cwd in list(ctx.cwds):
        ctx.add_cwd(UNKNOWN_CWD if cwd is UNKNOWN_CWD else _norm(cwd + "/" + text))


def _analyze(command: str, ctx: Context, depth: int):
    if depth > MAX_DEPTH:
        raise Refused(f"Refused: commands nested deeper than {MAX_DEPTH} levels cannot be read.")
    if ADMIN_RE.search(command) and re.search(r"osascript", command):
        raise Refused(_SUDO.format(word="osascript ... with administrator privileges"))
    text = _prerender(_cut_heredocs(command, ctx.heredocs))
    masked, bodies = _mask_substitutions(text)
    for body in bodies:
        _analyze(body, ctx, depth + 1)
    for raw_segment in split_segments(masked):
        tokens = _segment_tokens(raw_segment.strip())
        if tokens is None:
            reason = _raw_refusal(raw_segment, ctx)
            if reason:
                raise Refused(reason)
            continue
        if depth == 0:
            ctx.line_tokens.extend(tokens)
        if tokens:
            _segment(tokens, ctx, depth)


def refusal(command: str, cwd) -> str | None:
    """Why `command`, run in `cwd`, is refused, or None."""
    named = _text_privacy(command)
    if named:
        return _PRIVACY.format(word=named, target="a home folder's private data")
    bracket = _bracket_is_test(command)
    command = _pin_scratch_roots(command)
    texts = [command]
    expanded = bound_expansion(command)
    if expanded:
        texts.append(expanded)
    for text in texts:
        ctx = Context(cwd, text)
        ctx.bracket = bracket and _bracket_is_test(text)
        if _exempt_line(text):
            ctx.literal = frozenset(_quoted_patterns(text))
        try:
            # Every word on the line first, so `xargs` can be judged against what feeds it,
            # here-document bodies included, since xargs reads them as its arguments.
            cut = _cut_heredocs(text, ctx.heredocs)
            masked, _ = _mask_substitutions(_prerender(cut))
            segments = [_segment_tokens(seg.strip()) or [] for seg in split_segments(masked)]
            for tokens in segments:
                ctx.line_tokens.extend(tokens)
            _bind_loops(segments, text, ctx)
            for _, body in ctx.heredocs.values():
                ctx.line_tokens.extend(body.split())
            _analyze(cut, ctx, 0)
        except Refused as r:
            return str(r)
    return None


_PRIVACY = ("Refused: `{word}` names a macOS privacy folder ({target}). Touching it can raise a "
            "privacy prompt on the developer's Mac and read his private files. Agents never read, "
            "list or write these folders. A privacy PATH is refused anywhere in a command, even "
            "inside a string or message; write the folder's bare name (`Downloads`) instead.")
_WALK = ("Refused: `{cmd}` would walk `{word}`, which is or holds {target}. A walk there reaches "
         "macOS privacy folders and raises a privacy prompt. Name the exact sub-folder you need, "
         "for example `du -sh ~/Library/Caches/Homebrew`.")
_UNDECIDABLE = ("Refused: `{cmd}` walks `{word}`, and this guard cannot tell where that points, so "
                "it could be the home folder. Write the path out literally.")
_INDEX = ("Refused: `mdfind` without `-onlyin <folder>` searches the whole Spotlight index, privacy "
          "folders included. Add `-onlyin` with the folder you mean.")
_SUDO = ("Refused: `{word}` runs as root, in any spelling. Agents never use sudo. If a step truly "
         "needs root, put it on the board for the developer.")
_OPAQUE = ("Refused: the program `{word}` is named at run time, so this guard cannot rule out sudo. "
           "Write the program name out.")


def main() -> int:
    try:
        event = json.load(sys.stdin)
    except Exception:
        return 0
    if event.get("tool_name") != "Bash":
        return 0
    command = (event.get("tool_input") or {}).get("command", "")
    if not isinstance(command, str) or not command:
        return 0
    reason = refusal(command, event.get("cwd"))
    if reason is None:
        return 0
    print(json.dumps({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
