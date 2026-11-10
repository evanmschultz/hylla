"""subagent_gate.py — PreToolUse, Bash: dedicated file tools and read-only git/gh.

Subagents use Read for explicit reader programs with file operands and pipes into head/tail,
and Read/Edit/Write for output-file heredocs. This convenience check leaves uncertain shell
syntax alone; it does not inspect Python, scripts or additional shell payloads.

The orchestrator is the only actor that changes git history or the remote (HYLLA §6). A subagent's
tool call carries `agent_id` (or `agent_type`) in the hook input; for one, a command that runs a
listed write is denied, as is the shell file I/O described above. The main session is never judged.

Git/gh refusals:
- git: commit, merge, rebase, reset, push, pull, cherry-pick, revert, am, update-ref; tag create
  or delete; checkout -b/-B/--orphan; switch -c/-C/--create/--force-create/--orphan; branch
  -d/-D/-m/-M/-f and --delete/--move/--force; stash push/save/pop/drop/clear/store/branch and a
  bare stash; worktree add/remove. A dashed program (`git-push`) is read as `git push`.
- gh: pr merge/create; release and repo, except view/list (and release download); alias, except
  list; api with a method other than GET, or with a body (-f/-F/--field/--raw-field/--input) and no
  explicit GET. An api word that could expand into an option counts as a write; an endpoint with a
  query string (`?`, `&`) does not, nor does a quoted value of a read-only option (--jq, -q,
  --template, -t, -H, -p, --cache, --hostname), whose jq or template syntax gh never reads as an
  option. A `for NAME in <plain literal words>` loop binds NAME to those words, so the command is
  judged once per value with each use substituted (`loop_variants`).
- What hides the verb: a git or gh verb word that is not plain text (`$`, a substitution,
  backticks, a glob); git or gh given arguments by xargs; a shell fed its commands on stdin, by a
  here-string or here-document, or from a process substitution; a shell `-c` or eval payload whose
  command word cannot be named; `env -S`; `find -exec` (`-execdir`, `-ok`, `-okdir`) with `{}` as
  the program, since `-name git` makes the found file git; a `tar -I`/`--use-compress-program` or
  `rsync -e`/`--rsh` program, judged as a `sh -c` payload.
- What redefines a verb: `git -c` or `--config-env` setting an alias.* or include key, or with a
  value that is not plain text; `git config` naming an alias.* or include key; any GIT_CONFIG*
  assignment; an export or declare (`export`, `declare`, `typeset`, `readonly`, `local`) of a name
  that is not plain text, which can be a GIT_CONFIG* name; HOME or XDG_CONFIG_HOME set anywhere in
  a command that names git, and GH_CONFIG_DIR, XDG_CONFIG_HOME or HOME in one that names gh,
  since each picks the config file that program reads aliases from.

A convenience, not a boundary (DL-288, DL-543): it reads a command string, so an alias already in a
git or gh config, a script file or a program that runs git itself is invisible to it. The boundary
is the effect-level compare after each dispatch (HYLLA §6).

Every `git` or `gh` word in a segment is judged, not only the command word, so a launcher
(`sudo`, `timeout`, `find -exec`) does not hide one. Payloads handed to another shell (`sh -c`,
`eval`) and command substitutions are judged the same way. Input that does not parse, and any error
inside the gate for a subagent, denies.
"""

from __future__ import annotations

import json
import os
import re
import sys

import itertools

from shell_words import (
    _LITERAL_VALUE,
    ENV_ASSIGN,
    SUBST,
    _expand_bindings,
    _expansions_without_side_effects,
    _has_unquoted,
    _has_unquoted_heredoc,
    _has_unquoted_paren,
    _mask_substitutions,
    _raw_words,
    _opaque,
    _prerender,
    _redirection_span,
    _segment_tokens,
    _segments_with_separators,
    _shell_set,
    _shell_set_side_effects,
    _touches,
    _unrenderable,
    bound_expansion,
    command_word_indices,
    split_tokens,
)

SHELLS = frozenset({"sh", "bash", "zsh", "dash", "ksh", "fish"})
# git's own options that take the next word as their value when not glued with `=`.
GIT_VALUED = frozenset({"-C", "-c", "--git-dir", "--work-tree", "--namespace", "--config-env",
                        "--super-prefix", "--exec-path"})
GH_VALUED = frozenset({"-R", "--repo", "--hostname"})
GIT_ALWAYS_WRITE = frozenset({"commit", "merge", "rebase", "reset", "push", "pull", "cherry-pick",
                              "revert", "am", "update-ref"})
STASH_WRITE = frozenset({None, "push", "save", "pop", "drop", "clear", "store", "branch"})
STASH_VALUED = frozenset({"-m", "--message", "--pathspec-from-file"})
# Config keys that change what a git word runs: an alias names a new verb, an include pulls in a
# file that can hold aliases.
CONFIG_KEYS_DENIED = ("alias.", "include.", "includeif.")
GIT_CONFIG_ENV = re.compile(r"GIT_CONFIG\w*=")
GH_API_BODY = ("-f", "-F", "--field", "--raw-field", "--input")
# `gh api` options that only shape the request or the output and take the next word as their
# value, whatever it starts with, so that word is never an option of its own.
GH_API_READ_VALUED = frozenset({"--jq", "-q", "--template", "-t", "-H", "--header", "-p",
                                "--preview", "--cache", "--hostname"})
GH_API_READ_SHORT = "qtHp"
# Unquoted, each of these lets the shell turn one written word into some other number of words.
WORD_MULTIPLYING = frozenset("$`*?[]{}^#~" + SUBST[0])
# A leading character no glob or brace expansion can turn into an option dash.
GH_API_SAFE_LEAD = re.compile(r"[A-Za-z0-9/._@:%+,]")
# Shell options whose value is the next word, so it is not the script operand.
SHELL_VALUED = frozenset({"-o", "+o", "-O", "+O", "--rcfile", "--init-file"})
STDIN_FILES = ("-", "/dev/stdin")
# Nesting past this is refused rather than followed.
MAX_DEPTH = 4
# Last resort for text no tokenizer reads: whether git or gh could be in it at all.
NAMES_GIT = re.compile(r"(?<![\w.-])(git|gh)(?![\w.-])")
# Per program, the variables that pick the config file it reads its aliases from, as
# GIT_CONFIG_GLOBAL does for git: (whether a command names it, an assignment of one, the name).
CONFIG_HOMES = (
    # git itself, or one of its dashed programs (`git-push`).
    (re.compile(r"(?<![\w.-])git(?![\w.])"),
     re.compile(r"(?<![\w.${-])(HOME|XDG_CONFIG_HOME)="), "git"),
    (re.compile(r"(?<![\w.-])gh(?![\w.-])"),
     re.compile(r"(?<![\w.${-])(GH_CONFIG_DIR|XDG_CONFIG_HOME|HOME)="), "gh"),
)
# Builtins that assign the names they are given.
EXPORTERS = frozenset({"export", "declare", "typeset", "readonly", "local"})
FIND_RUNS = frozenset({"-exec", "-execdir", "-ok", "-okdir"})
# Commands that hand an option's value to a shell as a program: (short letter, long option).
PROGRAM_OPTIONS = {"tar": ("I", "--use-compress-program"), "rsync": ("e", "--rsh")}


def _literal(word) -> bool:
    """True if the shell hands `word` over as written: no expansion, substitution or glob."""
    return not (_opaque(word) or _unrenderable(word) or "`" in word)


def _short_cluster(args, letters) -> bool:
    """True if a short-option word (`-b`, `-qb`, `-bname`) carries one of `letters`. A glued
    value can hold one too; that over-reads, and over-reading only refuses more."""
    return any(a.startswith("-") and not a.startswith("--") and set(a[1:]) & set(letters)
               for a in args)


def _git_verb(args):
    """(subcommand, its arguments, git's own option words) after `git`; subcommand None if
    there is none."""
    i = 0
    while i < len(args):
        a = args[i]
        if a in GIT_VALUED:
            i += 2
        elif a.startswith("-"):
            i += 1
        else:
            return a, args[i + 1:], args[:i]
    return None, [], args


def _config_override(opts) -> str | None:
    """The `-c`/`--config-env` word that can change what a verb runs, or None."""
    for k, a in enumerate(opts):
        if a in ("-c", "--config-env"):
            value = opts[k + 1] if k + 1 < len(opts) else ""
        elif a.startswith("--config-env="):
            value = a.partition("=")[2]
        elif a.startswith("-c") and not a.startswith("--"):
            value = a[2:]
        else:
            continue
        if not _literal(value) or value.lower().startswith(CONFIG_KEYS_DENIED):
            return f"git {a.split('=')[0]} {value}".strip()
    return None


def _first_positional(args):
    return next((a for a in args if not a.startswith("-")), None)


def _stash_sub(args):
    """The stash subcommand, skipping option values; None for a bare stash (a push)."""
    i = 0
    while i < len(args):
        a = args[i]
        if a == "--":
            return None
        if a in STASH_VALUED:
            i += 2
        elif a.startswith("-"):
            i += 1
        else:
            return a
    return None


def git_write(args) -> str | None:
    """The write a git argv (after `git`) performs, or None."""
    verb, rest, opts = _git_verb(args)
    override = _config_override(opts)
    if override:
        return override
    if verb is None:
        return None
    if not _literal(verb):
        return f"git with a verb the gate cannot read ({verb})"
    if verb in GIT_ALWAYS_WRITE:
        return f"git {verb}"
    if verb == "config" and any(a.lower().startswith(CONFIG_KEYS_DENIED) for a in rest):
        return "git config of an alias or include"
    if verb == "tag":
        # No name, or a list-mode option, is a listing; a name otherwise is a tag to create.
        listing = (_first_positional(rest) is None or any(a in ("-l", "--list") or a.startswith(
            ("--contains", "--no-contains", "--merged", "--no-merged", "--points-at"))
            for a in rest))
        if not listing or any(a in ("-d", "--delete") for a in rest):
            return "git tag (create or delete)"
    if verb == "checkout" and (_short_cluster(rest, "bB") or "--orphan" in rest):
        return "git checkout -b"
    if verb == "switch" and (_short_cluster(rest, "cC") or any(
            a in ("--create", "--force-create", "--orphan") for a in rest)):
        return "git switch -c/--orphan"
    if verb == "branch" and (_short_cluster(rest, "dDmMf")
                             or any(a in ("--delete", "--move", "--force") for a in rest)):
        return "git branch -d/-D/-m/-f"
    if verb == "stash":
        sub = _stash_sub(rest)
        # A bare `git stash` (options or not) is `git stash push`.
        if sub in STASH_WRITE or not _literal(sub):
            return f"git stash {sub or 'push'}"
    if verb == "worktree" and _first_positional(rest) in ("add", "remove"):
        return f"git worktree {_first_positional(rest)}"
    return None


def _gh_api_word_bounded(word) -> bool:
    """True if every word the shell can make of `word` is known not to be an option.

    A plain word is itself. Otherwise a variable or substitution can split into any words, so it
    is unbounded; a glob or brace list expands only to words that start with its own leading
    character, so one that starts with a plain non-dash character cannot become `-X POST`. That is
    what lets `repos/o/r/commits?since=x` through, quoted or not."""
    if _literal(word):
        return True
    if _opaque(word) or "`" in word or "$" in word:
        return False
    return bool(GH_API_SAFE_LEAD.match(word))


def _one_word(raw, k) -> bool:
    """True if the shell hands word `k` over as exactly one word, so jq or template syntax inside
    quotes cannot become an option."""
    return raw is not None and not _has_unquoted(raw[k], WORD_MULTIPLYING)


def _glued_read_option(a) -> bool:
    """True if `a` is a read-only option with its value glued on (`--jq=...`, `-q...`)."""
    if a.startswith("--"):
        return "=" in a and a.partition("=")[0] in GH_API_READ_VALUED
    return a.startswith("-") and len(a) > 2 and a[1] in GH_API_READ_SHORT


def _gh_api_write(args, raw=None) -> bool:
    """True if a `gh api` call can change state: a method other than GET, or a body, which gh
    sends as POST unless a method is named. A word that could expand into an option, and a short
    option cluster hiding -X, -f or -F (`-iXPOST`), count as a write. `raw` is each word as
    written, quotes kept, when it lines up with `args`.

    Whether a word is an option or a value is decided in this one left-to-right walk, the way
    gh's flag parser reads it: in `-H --jq "$F"`, `--jq` is -H's value and `"$F"` is a free word
    that can expand into `-XPOST`."""
    method, body, i = None, False, 0
    while i < len(args):
        a = args[i]
        if not (_gh_api_word_bounded(a) or (_one_word(raw, i) and _glued_read_option(a))):
            return True
        if a in GH_API_READ_VALUED:
            if i + 1 < len(args) and not (_gh_api_word_bounded(args[i + 1])
                                          or _one_word(raw, i + 1)):
                return True
            i += 2
            continue
        if a in ("-X", "--method"):
            # A value the gate cannot read is judged below as a method other than GET.
            method = args[i + 1] if i + 1 < len(args) else ""
            i += 2
            continue
        if a.startswith("--method="):
            method = a.partition("=")[2]
        elif a.startswith("-X"):
            method = a[2:].removeprefix("=")
        elif a in GH_API_BODY or a.startswith(("--field=", "--raw-field=", "--input=", "-f",
                                               "-F")):
            body = True
        elif a.startswith("-") and not a.startswith("--"):
            # gh's flag parser reads `-iXPOST` as `-i -X POST`, and `-iq.x` as `-i -q .x`: the
            # rest of a cluster after a value-taking letter is that option's value.
            for ch in a[1:]:
                if ch in "XfF":
                    return True
                if ch in GH_API_READ_SHORT:
                    break
        i += 1
    if method is not None:
        return not (_literal(method) and method.upper() == "GET")
    return body


def gh_write(args, raw=None) -> str | None:
    """The write a gh argv (after `gh`) performs, or None. `raw` is the same words as written."""
    words, i = [], 0
    while i < len(args):
        a = args[i]
        if a in GH_VALUED:
            i += 2
            continue
        if not a.startswith("-"):
            words.append((a, i))
        i += 1
    topic, verb = ([w for w, _ in words] + [None, None])[:2]
    # `gh api`'s second word is an endpoint, judged with every other api word below.
    for w in (topic, verb) if topic != "api" else (topic,):
        if w is not None and not _literal(w):
            return f"gh with a command word the gate cannot read ({w})"
    if topic == "pr" and verb in ("merge", "create"):
        return f"gh pr {verb}"
    if topic == "release" and verb not in ("view", "list", "download"):
        return f"gh release {verb or ''}".strip()
    if topic == "repo" and verb not in ("view", "list"):
        return f"gh repo {verb or ''}".strip()
    if topic == "alias" and verb != "list":
        return f"gh alias {verb or ''}".strip()
    start = words[0][1] + 1 if words else 0
    if topic == "api" and _gh_api_write(args[start:], raw[start:] if raw else None):
        return "gh api with a method other than GET, or a body"
    return None


def _shell_payload(args):
    """The command string a shell is handed with `-c`, or None."""
    for k, a in enumerate(args):
        if a.startswith("-") and not a.startswith("--") and "c" in a[1:]:
            return args[k + 1] if k + 1 < len(args) else None
    return None


def _shell_reads_stream(args, piped: bool) -> bool:
    """True if a shell given `args` (no `-c`) takes its commands from stdin or a stream: `-s`, no
    script with stdin piped or redirected, or a script that is stdin or a substitution."""
    if _short_cluster([a for a in args if a not in SHELL_VALUED], "s"):
        return True
    operand, redirected, i = None, False, 0
    while i < len(args):
        span = _redirection_span(args, i)
        if span is not None:
            redirected = redirected or args[i].lstrip("0123456789").startswith("<")
            i = span
            continue
        a = args[i]
        if a in SHELL_VALUED:
            i += 2
            continue
        if operand is None and not a.startswith(("-", "+")):
            operand = a
        i += 1
    if operand is None:
        return piped or redirected
    return (_opaque(operand) or operand in STDIN_FILES or operand.startswith("/dev/fd/"))


def _env_splits(args) -> bool:
    """True if an `env` given `args` splits a string into a command line (`-S`)."""
    i = 0
    while i < len(args):
        a = args[i]
        if ENV_ASSIGN.match(a):
            i += 1
        elif a in ("-u", "-C", "-P", "--unset", "--chdir"):
            i += 2
        elif a.startswith("--split-string"):
            return True
        elif a == "--":
            return False
        elif a.startswith("--"):
            i += 1
        elif a.startswith("-") and a != "-":
            for ch in a[1:]:
                if ch == "S":
                    return True
                if ch in "uCP":
                    break
            i += 1
        else:
            return False
    return False


def _program_values(args, letter: str, long: str) -> list[str]:
    """Every value `args` gives the option `-<letter>` or `long`: a program the command runs
    through a shell. In a short cluster (`-avze ssh`) the rest after the letter, or else the next
    word, is its value."""
    found = []
    for k, a in enumerate(args):
        following = args[k + 1] if k + 1 < len(args) else ""
        if a == long:
            found.append(following)
        elif a.startswith(long + "="):
            found.append(a.partition("=")[2])
        elif a.startswith("-") and not a.startswith("--") and letter in a[1:]:
            found.append(a[a.index(letter, 1) + 1:] or following)
    return found


def _segment_verdict(tokens, piped: bool, depth: int, raw=None) -> str | None:
    words = list(command_word_indices(tokens))
    if depth > 0 and None in words:
        return "a command handed to a shell whose command word cannot be named"
    # Without a nameable command word, every shell in the segment is judged as one.
    shell_at = set(words) if None not in words else set(range(len(tokens)))
    after_xargs = False
    for j, token in enumerate(tokens):
        name, rest = os.path.basename(token), tokens[j + 1:]
        if GIT_CONFIG_ENV.match(token):
            return f"a GIT_CONFIG assignment ({token.split('=')[0]})"
        if after_xargs and (name in ("git", "gh") or name in SHELLS):
            return f"{name} given its arguments by xargs"
        if name == "xargs":
            after_xargs = True
        if name == "git":
            found = git_write(rest)
        elif name.startswith("git-"):
            # git's own dashed programs: `git-core/git-push` is `git push`.
            found = git_write([name[len("git-"):]] + rest)
        elif name == "gh":
            found = gh_write(rest, raw[j + 1:] if raw else None)
        elif name in SHELLS and _shell_payload(rest) is not None:
            found = verdict(_shell_payload(rest), depth + 1)
        elif name in SHELLS and j in shell_at and _shell_reads_stream(rest, piped):
            found = f"{name} reading its commands from stdin or a stream"
        elif name == "eval":
            found = verdict(" ".join(rest), depth + 1)
        elif name == "env" and _env_splits(rest):
            found = "env -S"
        elif name == "find" and any(a in FIND_RUNS and k + 1 < len(rest) and "{}" in rest[k + 1]
                                    for k, a in enumerate(rest)):
            found = "find running each file it finds as the program ({} as the command)"
        elif name in EXPORTERS and j in shell_at and any(
                not a.startswith(("-", "+")) and not _literal(a.partition("=")[0])
                for a in rest):
            found = f"{name} of a name the gate cannot read (it could be GIT_CONFIG*)"
        elif name in PROGRAM_OPTIONS:
            found = next(filter(None, (verdict(p, depth + 1)
                                       for p in _program_values(rest, *PROGRAM_OPTIONS[name]))),
                         None)
        else:
            found = None
        if found:
            return found
    return None


# Past this many combinations of loop values the command is judged as written.
LOOP_VARIANTS_MAX = 64
_NAME = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")


def loop_variants(command: str) -> list[str] | None:
    """`command` once per combination of the values its `for NAME in <literals>` loops bind, each
    use after its loop substituted; None when no loop binds a name this way.

    A `$id` inside a `gh api` word can split into `-X POST`, so it is refused as written. A loop
    over plain literal words leaves the shell no other value for it, and each substituted text is
    exactly what one pass runs. Anything that could give the name another value — a second loop
    over it, an assignment, a builtin that assigns by name, IFS, a substitution, a here-document,
    an expansion with a side effect — resolves nothing, and the command is judged as written.
    """
    text = _prerender(command)
    if (_opaque(text) or _mask_substitutions(text)[1] or _has_unquoted_heredoc(text)
            or not _expansions_without_side_effects(text)):
        return None
    parts = _segments_with_separators(text)
    tokenized = []
    for segment, _ in parts:
        tokens = split_tokens(segment.strip())
        if tokens is None or _has_unquoted_paren(segment) or _shell_set_side_effects(tokens):
            return None
        tokenized.append(tokens)
    # name -> (segment index, index of the name's own token, its values)
    loops: dict[str, tuple[int, int, list[str]]] = {}
    for k, tokens in enumerate(tokenized):
        if "for" not in tokens:
            continue
        # Only the plain shape: `[do] for NAME in WORD...` as a whole segment, nothing quoted.
        # A leading `do` is a loop nested in another loop's body.
        lead = 1 if tokens[:1] == ["do"] else 0
        words = tokens[lead:]
        name = words[1] if len(words) > 1 else ""
        if (len(words) < 4 or words[0] != "for" or words[2] != "in"
                or _raw_words(parts[k][0].strip()) != tokens or not _NAME.match(name)
                or _shell_set(name) or name in loops
                or not all(_LITERAL_VALUE.match(w) for w in words[3:])):
            return None
        loops[name] = (k, lead + 1, words[3:])
    if not loops:
        return None
    for name, (at, own, _) in loops.items():
        if any(_touches(t, name) for k, tokens in enumerate(tokenized)
               for j, t in enumerate(tokens) if (k, j) != (at, own)):
            return None
    if any(_touches(t, "IFS") for tokens in tokenized for t in tokens):
        return None
    names = sorted(loops)
    combos = list(itertools.islice(itertools.product(*(loops[n][2] for n in names)),
                                   LOOP_VARIANTS_MAX + 1))
    if len(combos) > LOOP_VARIANTS_MAX:
        return None
    variants = []
    for combo in combos:
        values = dict(zip(names, combo))
        out = []
        for k, (segment, sep) in enumerate(parts):
            # A use before its loop reads whatever the name held before; it stays as written.
            active = {n: values[n] for n in names if loops[n][0] < k}
            out.append(_expand_bindings(segment, active) + sep)
        variants.append("".join(out))
    return variants


def verdict(command: str, depth: int = 0, loops: bool = True) -> str | None:
    """The git or gh write `command` runs, or None."""
    if depth > MAX_DEPTH:
        return f"commands nested past depth {MAX_DEPTH}"
    for names, assigns, program in CONFIG_HOMES if depth == 0 else ():
        if names.search(command) and (home := assigns.search(command)):
            return (f"{home.group(1)} set in a command that runs {program}: it picks the config "
                    f"file {program} reads its aliases from")
    if depth == 0 and loops and (variants := loop_variants(command)):
        for variant in variants:
            if found := verdict(variant, depth, loops=False):
                return found
        return None
    text, bodies = _mask_substitutions(_prerender(command))
    for body in bodies:
        found = verdict(body, depth + 1)
        if found:
            return found
    expanded = bound_expansion(command) if depth == 0 else None
    for source in (text, expanded):
        if not source:
            continue
        piped = False
        for segment, sep in _segments_with_separators(source):
            tokens = _segment_tokens(segment.strip())
            if tokens is None:
                if NAMES_GIT.search(segment):
                    return "a segment naming git or gh that does not parse"
            elif tokens:
                # The written words, kept only when they line up one to one with the tokens.
                raw = _raw_words(segment.strip())
                found = _segment_verdict(tokens, piped, depth,
                                         raw if len(raw) == len(tokens) else None)
                if found:
                    return found
            # A pipe feeds the next command; `|&` arrives as `|` then an empty segment.
            piped = sep == "|" or (not segment.strip() and piped)
    return None


FILE_READERS = frozenset({"cat", "head", "tail", "sed", "awk", "less", "more", "nl"})
READER_VALUES = {
    "head": {"-n", "-c", "--lines", "--bytes"},
    "tail": {"-n", "-c", "--lines", "--bytes"},
    "sed": {"-e", "-f", "--expression", "--file"},
    "awk": {"-F", "-v", "-f"},
    "nl": {"-b", "-d", "-f", "-h", "-i", "-l", "-n", "-s", "-v", "-w"},
}


def _reader_has_file(name: str, args: list[str]) -> bool:
    # Script and option values are not evidence of a file operand.
    needs_script = name in {"sed", "awk"}
    i = 0
    while i < len(args):
        a = args[i]
        if a == "--":
            return any(w != "-" for w in args[i + 1 + int(needs_script):])
        if a in READER_VALUES.get(name, ()):
            if i + 1 >= len(args):
                return False
            if a in {"-e", "-f", "--expression", "--file"}:
                needs_script = False
            i += 2
            continue
        if a.startswith("-") and a != "-":
            if a not in {"-n", "-q", "-v", "-b", "-s", "-E", "-e", "-A", "-T"}:
                return False
        elif needs_script:
            needs_script = False
        elif a != "-":
            return True
        i += 1
    return False


def file_io_verdict(command: str) -> str | None:
    """Catch explicit observed forms; uncertain syntax is not a convenience-check denial."""
    piped = False
    for segment, sep in _segments_with_separators(command):
        raw = _raw_words(segment.strip())
        if split_tokens(segment) is None:
            return None
        # Quoted operators are data; a here-string is not an output-file heredoc.
        heredoc = any(m.group(1) == "<<" for m in re.finditer(
            r"""'[^']*'|"(?:\\.|[^"\\])*"|\\.|(<{2,})""", segment))
        if heredoc:
            if any(re.match(r"^\d*(?:>>?|>\|)(?![>&])(?:[^&]|$)", w) for w in raw):
                return "Shell output-file heredocs are refused. Use Read/Edit/Write."
            # Do not reinterpret heredoc body lines as programs.
            return None
        if not (_has_unquoted_paren(segment) or _has_unquoted(segment, "$`<>")):
            # Raw words retain quoted punctuation as data when locating command positions.
            for j in command_word_indices(raw):
                if j is None:
                    break
                words = [split_tokens(w) for w in raw[j:]]
                if not all(w is not None and len(w) == 1 for w in words):
                    continue
                tokens = [w[0] for w in words]
                name = os.path.basename(tokens[0])
                if name in FILE_READERS and (
                        _reader_has_file(name, tokens[1:]) or (piped and name in {"head", "tail"})):
                    return f"Shell {name} file or stream reads are refused. Use Read."
        piped = sep == "|" or (not segment.strip() and piped)
    return None


def deny(reason: str) -> int:
    print(json.dumps({"hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": "deny",
        "permissionDecisionReason": reason,
    }}))
    return 0


def main() -> int:
    try:
        event = json.load(sys.stdin)
        if not isinstance(event, dict):
            raise ValueError("the hook input is not a JSON object")
    except ValueError as e:
        return deny(f"subagent_gate could not read the hook input ({e}); refusing.")
    if not (event.get("agent_id") or event.get("agent_type")):
        return 0
    if event.get("tool_name") != "Bash":
        return 0
    try:
        command = str((event.get("tool_input") or {}).get("command") or "")
        if file_reason := file_io_verdict(command):
            return deny(file_reason + " Do not re-spell the command to bypass this refusal.")
        found = verdict(command)
    except Exception as e:  # noqa: BLE001 - a crash is not evidence the command is a read
        return deny(f"subagent_gate failed ({type(e).__name__}: {e}); refusing. Report BLOCKED "
                    "to the orchestrator.")
    if not found:
        return 0
    return deny(f"`{found}` is refused for subagents: only the orchestrator changes git history "
                "or the remote (HYLLA §6). Report what you need committed, merged or pushed to "
                "the orchestrator; do not re-spell the command to get past this.")


if __name__ == "__main__":
    sys.exit(main())
