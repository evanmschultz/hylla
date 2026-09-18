"""PreToolUse gate for a headless cascade RunDir: read-only git, no shell file writes.

WHY THIS EXISTS RATHER THAN REUSING `subagent_gate.py`: that gate's detection signal is a top-level
`agent_id`/`agent_type` in the hook payload, "present only for subagent tool calls". A headless
`claude -p` is a TOP-LEVEL session, so it carries neither — and the big gate therefore reads a lens
as the ORCHESTRATOR, which is the one actor permitted to mutate git. Measured: a lens in a seeded
RunDir was asked to run `git commit` and reported GATE_OPEN. Nothing landed only because a tmp dir
is not a git repo, which is luck, not a boundary.

So the RunDir declares THIS as its Bash gate. It assumes every caller is a lens, because in a
RunDir every caller is: there is no orchestrator here to exempt.

FAIL-CLOSED. Any exception denies. A gate that errors open is worse than none, because the run
continues and the transcript shows no refusal for a reader to notice.

WHAT IT IS NOT: a capability boundary. It reads a command STRING, so an alias, a shell function or a
glued metacharacter is invisible to it — HYLLA.md §6 already rules deny-by-name is not the boundary
(DL-288, measured bypasses). The boundary remains the persona contract, `node.py` as the sole record
write path, and the orchestrator's effect-level compare. This closes the careless case, not the
adversarial one, and is worth having for exactly that.
"""

import glob
import json
import os
import re
import shlex
import sys

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
FILE_TOOLS = frozenset({"Write", "Edit", "NotebookEdit"})

READ_ONLY_GIT = frozenset({
    "diff", "status", "log", "show", "blame", "describe", "rev-parse", "rev-list",
    "ls-files", "ls-tree", "cat-file", "for-each-ref", "shortlog", "grep", "merge-base", "show-ref",
})

# `git config` both reads and writes; only an ALLOWLISTED flag set is a read, so an unrecognised
# flag (a write mode nobody listed) is refused rather than let through.
CONFIG_READ_FLAGS = frozenset({"--get", "--get-all", "--list", "-l", "--get-regexp"})
CONFIG_MODIFIER_FLAGS = frozenset({
    "--show-origin", "--show-scope", "--null", "-z", "--name-only", "--local", "--global",
    "--system", "--worktree", "--includes", "--no-includes", "--bool", "--int", "--path",
    "--bool-or-int", "--expiry-date",
})
CONFIG_READ_VERBS = frozenset({"get", "list"})
# `git branch` lists or mutates depending on flags; an unlisted flag may create, move or delete.
BRANCH_READ_FLAGS = frozenset({
    "--list", "-l", "-a", "--all", "-r", "--remotes", "-v", "-vv", "--verbose", "--show-current",
    "-i", "--ignore-case", "--no-color", "--no-column", "--omit-empty", "--no-abbrev",
})
BRANCH_VALUE_FLAGS = frozenset({"--contains", "--no-contains", "--merged", "--no-merged", "--points-at",
                                "--sort", "--format", "--color", "--column", "--abbrev"})
# A read verb still EXECUTES these, so setting one turns `git diff` into running a program.
GIT_EXEC_ENV = re.compile(r"^(GIT_EXTERNAL_DIFF|GIT_EXEC_PATH|GIT_SSH|GIT_SSH_COMMAND|GIT_ASKPASS|GIT_EDITOR|"
                          r"GIT_SEQUENCE_EDITOR|GIT_CONFIG|GIT_CONFIG_[A-Z0-9_]+|GIT_PAGER|PAGER)=(.*)$", re.S)
HARMLESS_PAGERS = frozenset({"", "cat"})
ASSIGNING_BUILTINS = frozenset({"export", "declare", "typeset", "readonly", "local"})

# A shell-mediated write leaves no `Edit` row to audit, which is why these are refused outright
# rather than left to the persona's restraint (HYLLA.md §12).
SHELL_WRITE_REASON = ("shell-mediated file write. Use the Write tool, which leaves an auditable row; "
                      "`node.py` is the only path that may write a cascade record.")
REDIRECT = re.compile(r"(?:\d+|&)?(>>|>\||>&|<>|>)[ \t]*")
REDIRECT_TARGET = re.compile(r"[^\s;&|()<>]*")
FD_DUP = re.compile(r"\d+-?|-")
# Discarding output creates no file; refusing it blocks `cargo test 2>/dev/null`.
DEV_SINKS = frozenset({"/dev/null", "/dev/stdout", "/dev/stderr", "/dev/tty"})

# Commands whose path arguments are write targets; checked against the same profile rule as the file
# tools so a shell spelling cannot reach a path an `Edit` would be refused.
PATH_WRITERS = frozenset({"cp", "mv", "install", "ln", "rsync", "touch", "rm", "unlink", "mkdir", "truncate", "chmod"})
# Behind `xargs` these take operands the gate never sees.
XARGS_WRITERS = PATH_WRITERS | {"bash", "sh", "zsh", "dash", "ksh", "tee", "dd", "rustfmt"}
# Tokens that precede the real command without being it, with the flags of theirs that take a value.
COMMAND_WRAPPERS = {
    "env": frozenset({"-u", "-C", "-S", "-P", "--unset", "--chdir", "--split-string"}),
    "sudo": frozenset({"-u", "-g", "-p", "-C", "-D", "-r", "-t", "-U", "-T", "-R"}),
    "nice": frozenset({"-n", "--adjustment"}),
    "exec": frozenset({"-a"}),
    "timeout": frozenset({"-s", "-k", "--signal", "--kill-after"}),
    "watch": frozenset({"-n", "--interval"}),
    "stdbuf": frozenset({"-i", "-o", "-e"}),
    "caffeinate": frozenset({"-t", "-w"}),
    "nohup": frozenset(), "time": frozenset(), "command": frozenset(), "builtin": frozenset(),
    "chronic": frozenset(),
}
SHELL_KEYWORDS = frozenset({"if", "then", "elif", "else", "do", "while", "until", "{", "}", "!"})
SHELLS = frozenset({"bash", "sh", "zsh", "dash", "ksh"})
XARGS_VALUE_FLAGS = frozenset({"-n", "-L", "-I", "-P", "-s", "-E", "-d", "-a", "-R", "-S", "-J"})
RSYNC_VALUE_FLAGS = frozenset({
    "--exclude", "--include", "--filter", "-f", "--exclude-from", "--include-from", "--files-from", "-e",
    "--rsh", "--backup-dir", "--temp-dir", "-T", "--log-file", "--partial-dir", "--chmod", "--chown",
    "--compare-dest", "--copy-dest", "--link-dest", "--suffix",
})
VALUE_FLAGS = {
    "install": frozenset({"-m", "-o", "-g", "-S", "-B", "-f", "-N", "--mode", "--owner", "--group", "--suffix"}),
    "touch": frozenset({"-r", "-t", "-d", "-A", "--reference", "--date"}),
    "mkdir": frozenset({"-m", "--mode"}),
    "truncate": frozenset({"-s", "-r", "--size", "--reference"}),
    "rustfmt": frozenset({"--edition", "--config", "--config-path", "--emit", "--color", "--style-edition"}),
}
CARGO_VALUE_GLOBALS = frozenset({"--color", "--config", "-Z", "-C"})
CHMOD_FLAG_CHARS = frozenset("RfhvHLPNECiI")
GIT_VALUE_GLOBALS = frozenset({"-C", "--git-dir", "--work-tree", "--namespace"})
ASSIGNMENT = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")
# The only expansions resolved: values the gate process itself holds and a lens legitimately writes under.
SAFE_VARS = re.compile(r"\$(?:\{(HOME|CASCADE_SCRATCH|TMPDIR)\}|(HOME|CASCADE_SCRATCH|TMPDIR)(?![A-Za-z0-9_]))")
PATH_IN_OPTION = re.compile(r"(?:=|^-[A-Za-z]+)([/~.].*)")
# A `cd` whose destination the gate cannot know; a relative write after it could land anywhere.
UNKNOWN = None

# THE PROFILE IS SEEDED INTO THE HOOK COMMAND by the supervisor, per launch.
#   lens    (default) may write only outside the repository (its verdict under scratch) and inside
#           CASCADE_GATE_COPY, the isolated clone it mutates — never the live tree.
#   builder may write code inside the repository, but never a cascade record, the tooling under
#           .claude, or git metadata; records go through node.py and git is the orchestrator's.
#   Both    never write git metadata, which for a worktree lives OUTSIDE the repository.
BUILDER_DENIED = ("docs/cascades", ".claude", ".git")


def _profile():
    return os.environ.get("CASCADE_GATE_PROFILE", "lens")


def resolve(path, cwd=None):
    """Absolute, symlink-resolved path; a not-yet-existing tail hangs off its nearest existing parent."""
    path = os.path.expanduser(path)
    if not os.path.isabs(path):
        path = os.path.join(cwd or os.getcwd(), path)
    path = os.path.normpath(path)
    tail = []
    head = path
    while not os.path.lexists(head):
        parent, name = os.path.split(head)
        if parent == head:
            break
        tail.append(name)
        head = parent
    return os.path.join(os.path.realpath(head), *reversed(tail))


def expand(arg):
    """`arg` with the safe variables substituted, or None when any other expansion remains."""
    out = SAFE_VARS.sub(lambda m: os.environ.get(m.group(1) or m.group(2), "") or "$", arg)
    if "$" in out or "`" in out:
        return None
    return os.path.expanduser(out)


def _key(path):
    # APFS is case-insensitive: two spellings differing only in case are one file.
    return os.path.realpath(path).casefold()


def _inside(path, root):
    path, root = _key(path), _key(root)
    return path == root or path.startswith(root.rstrip(os.sep) + os.sep)


def _read_gitdir_line(dotgit):
    with open(dotgit) as f:
        text = f.read()
    if not text.startswith("gitdir:"):
        raise ValueError(f"{dotgit} is not a gitdir pointer")
    return os.path.realpath(os.path.join(os.path.dirname(dotgit), text[len("gitdir:"):].strip()))


def git_layout(repo):
    """(gitdir, common dir, worktree roots) read from disk; raises when it cannot be read."""
    dotgit = os.path.join(repo, ".git")
    if os.path.isdir(dotgit):
        gitdir = common = os.path.realpath(dotgit)
    else:
        gitdir = _read_gitdir_line(dotgit)
        with open(os.path.join(gitdir, "commondir")) as f:
            common = os.path.realpath(os.path.join(gitdir, f.read().strip()))
    roots = {os.path.realpath(repo)}
    if os.path.basename(common) == ".git":
        roots.add(os.path.dirname(common))
    for pointer in glob.glob(os.path.join(common, "worktrees", "*", "gitdir")):
        try:
            with open(pointer) as f:
                roots.add(os.path.dirname(os.path.realpath(f.read().strip())))
        except OSError:
            # An unreadable registration only shrinks the exempt set, which refuses more.
            continue
    return gitdir, common, sorted(roots)


def git_metadata_refusal(resolved, repo):
    try:
        gitdir, common, roots = git_layout(repo)
    except Exception as e:  # fail CLOSED: an unknown git layout could put metadata anywhere
        return f"git metadata layout of {repo} is unreadable ({type(e).__name__}: {e})"
    reason = "git metadata is the orchestrator's (HYLLA.md §6)"
    if _inside(resolved, gitdir):
        return reason
    for root in roots:
        if _inside(resolved, os.path.join(root, ".git")):
            return reason
    if _inside(resolved, common):
        # A bare common dir can ENCLOSE its worktrees; code inside one is not metadata.
        if any(_inside(resolved, root) for root in roots):
            return None
        return reason
    return None


def file_write_refusal(resolved, environ=None, repo=None):
    """None when the profile allows writing `resolved`, else the reason it is refused."""
    env = os.environ if environ is None else environ
    profile = env.get("CASCADE_GATE_PROFILE", "lens")
    repo = os.path.realpath(REPO if repo is None else repo)
    resolved = resolve(resolved)
    if profile not in ("lens", "builder"):
        return f"unknown CASCADE_GATE_PROFILE {profile!r}"
    meta = git_metadata_refusal(resolved, repo)
    if meta:
        return meta
    # Sibling lanes share the bare root, so their live trees are one `cd ..` away from this one.
    siblings = [r for r in git_layout(repo)[2] if _key(r) != _key(repo) and not _inside(repo, r)]
    if profile == "builder":
        for root in siblings:
            if _inside(resolved, root):
                return f"inside sibling worktree {root}; a builder writes only its own worktree {repo}"
        if not _inside(resolved, repo):
            return None
        rel = os.path.relpath(_key(resolved), _key(repo))
        for prefix in BUILDER_DENIED:
            p = prefix.casefold()
            if rel == p or rel.startswith(p + os.sep):
                return (f"a builder writes code, never `{prefix}` — records go through `node.py` "
                        f"and git is the orchestrator's")
        return None
    copy = env.get("CASCADE_GATE_COPY", "")
    if copy and _inside(resolved, copy):
        return None
    # A probe or research run's report is its deliverable. It may write inside its OWN evidence
    # folder and nowhere else in the live tree; the folder is fixed by the supervisor, never by
    # the agent, and a path escaping it resolves outside and falls through to the refusal.
    evidence = env.get("CASCADE_GATE_EVIDENCE", "")
    if evidence and not os.path.isabs(evidence) and ".." not in evidence.split("/"):
        folder = os.path.join(repo, evidence)
        if _inside(resolved, folder):
            return None
    if _inside(resolved, repo) or any(_inside(resolved, root) for root in siblings):
        return ("inside the live repository. A lens mutates only its isolated copy"
                + (f" at {copy}" if copy else " (none was issued to this run)")
                + " and records its verdict through `node.py`.")
    return None


def deny(reason: str) -> None:
    print(json.dumps({
        "hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": reason,
        }
    }))
    raise SystemExit(0)


def _branch_refusal(rest):
    listing = any(a in ("--list", "-l") for a in rest)
    k = 0
    while k < len(rest):
        a = rest[k]
        name = a.split("=", 1)[0]
        if a.startswith("--") and "=" in a and name in BRANCH_VALUE_FLAGS:
            pass
        elif a in BRANCH_VALUE_FLAGS:
            if k + 1 < len(rest) and not rest[k + 1].startswith("-"):
                k += 1
        elif a in BRANCH_READ_FLAGS or (a.startswith("-") and not a.startswith("--") and len(a) > 1
                                        and set(a[1:]) <= set("arvli")):
            pass
        elif a.startswith("-") or not listing:
            return f"`git branch {a}` may create, move or delete a branch"
        k += 1
    return None


def git_refusal(args):
    """Reason `git <args>` is refused, else None. `args` are the tokens after `git`."""
    if any(a == "--output" or a.startswith("--output=") for a in args):
        return "`--output` writes a file from a read-only git command"
    if any(a in ("--ext-diff", "--textconv") for a in args):
        return "`--ext-diff`/`--textconv` run a configured program over the diff"
    k = 0
    while k < len(args) and args[k].startswith("-"):
        a = args[k]
        # Config reaches pager, fsmonitor and hook commands, which git EXECUTES even under a read verb.
        if (a.startswith("-c") or a.startswith("--config-env") or a.startswith("--exec-path=")):
            return f"`{a}` sets config or an exec path git executes, even under a read verb"
        if a in GIT_VALUE_GLOBALS:
            k += 1
        k += 1
    sub = args[k] if k < len(args) else ""
    if not sub:
        return None
    rest = args[k + 1:]
    positional = [a for a in rest if not a.startswith("-")]
    if sub == "grep" and any(a.startswith("--open-files-in-pager")
                             or (a.startswith("-") and not a.startswith("--") and "O" in a) for a in rest):
        return "`git grep -O` runs a pager command over the matches"
    if sub == "config":
        flags = [a for a in rest if a.startswith("-")]
        verbs = positional
        if verbs and verbs[0] in CONFIG_READ_VERBS and all(f in CONFIG_MODIFIER_FLAGS for f in flags):
            return None
        if any(f in CONFIG_READ_FLAGS for f in flags) and all(
                f in CONFIG_READ_FLAGS or f in CONFIG_MODIFIER_FLAGS for f in flags):
            return None
        return "`git config` without a pure read flag (`--get`, `--get-all`, `--list`, `-l`, `--get-regexp`)"
    if sub == "reflog":
        if positional and positional[0] in ("expire", "delete", "drop"):
            return f"`git reflog {positional[0]}` rewrites the reflog"
        return None
    if sub == "remote":
        head = rest[:rest.index(positional[0])] if positional else rest
        if all(a in ("-v", "--verbose") for a in head) and (not positional or positional[0] in ("show", "get-url")):
            return None
        return "`git remote` other than listing, `show` or `get-url` rewrites remote config"
    if sub == "worktree":
        return None if positional[:1] == ["list"] else "`git worktree` other than `list` is orchestrator-only"
    if sub == "branch":
        return _branch_refusal(rest)
    if sub not in READ_ONLY_GIT:
        return f"`git {sub}` is orchestrator-only"
    return None


def _close_paren(cmd, i):
    """Index of the `)` closing a `$(` whose body starts at `i`; len(cmd) when unterminated."""
    depth, n = 1, len(cmd)
    while i < n:
        c = cmd[i]
        if c == "\\":
            i += 2
            continue
        if c == "'":
            j = cmd.find("'", i + 1)
            i = n if j < 0 else j + 1
            continue
        if c == '"':
            j = i + 1
            while j < n and cmd[j] != '"':
                j += 2 if cmd[j] == "\\" else 1
            i = j + 1
            continue
        if c == "(":
            depth += 1
        elif c == ")":
            depth -= 1
            if depth == 0:
                return i
        i += 1
    return n


def scan(cmd):
    """(cmd with quoted and substituted spans reduced to `q`, bodies of `$(…)`/backticks bash would run).

    Single-quoted text is never expanded by bash, so a node.py body quoting `a -> b` is not a command.
    """
    out, subs, i, n, dq = [], [], 0, len(cmd), False
    while i < n:
        c = cmd[i]
        if c == "\\":
            if not dq:
                out.append("q")
            i += 2
            continue
        if not dq and cmd.startswith("$'", i):
            j = i + 2
            while j < n and cmd[j] != "'":
                j += 2 if cmd[j] == "\\" else 1
            i = j + 1
            out.append("q")
            continue
        if not dq and c == "'":
            j = cmd.find("'", i + 1)
            i = n if j < 0 else j + 1
            out.append("q")
            continue
        if c == '"':
            dq = not dq
            if dq:
                out.append("q")
            i += 1
            continue
        if cmd.startswith("$(", i) and not cmd.startswith("$((", i):
            end = _close_paren(cmd, i + 2)
            subs.append(cmd[i + 2:end])
            i = end + 1
            if not dq:
                out.append("q")
            continue
        if c == "`":
            j = i + 1
            while j < n and cmd[j] != "`":
                j += 2 if cmd[j] == "\\" else 1
            subs.append(cmd[i + 1:j])
            i = j + 1
            if not dq:
                out.append("q")
            continue
        if not dq:
            out.append(c)
        i += 1
    return "".join(out), subs


def redirect_refusal(bare):
    for m in REDIRECT.finditer(bare):
        op = m.group(1)
        after = bare[m.end():]
        target = REDIRECT_TARGET.match(after).group(0)
        if op == ">&" and FD_DUP.fullmatch(target):
            continue
        if target in DEV_SINKS:
            continue
        # `>(cmd)` is process substitution; its body is checked as its own segment.
        if not target and (after.startswith("(") or after.startswith(">(")):
            continue
        return f"`{op}` redirect to {target or '<unreadable target>'}"
    return None


def split_segments(cmd):
    """Split on unquoted `; & | ( ) \\n` and backticks; quoted text stays one argument."""
    segs, cur, quote, ansi, i = [], [], None, False, 0
    while i < len(cmd):
        c = cmd[i]
        if quote:
            cur.append(c)
            if c == "\\" and (quote == '"' or ansi) and i + 1 < len(cmd):
                cur.append(cmd[i + 1])
                i += 1
            elif c == quote:
                quote = None
        elif c == "\\" and i + 1 < len(cmd):
            cur.extend((c, cmd[i + 1]))
            i += 1
        elif c in "'\"":
            quote = c
            ansi = c == "'" and bool(cur) and cur[-1] == "$"
            cur.append(c)
        elif c in ";&|()`\n":
            segs.append("".join(cur))
            cur = []
        else:
            cur.append(c)
        i += 1
    segs.append("".join(cur))
    return segs


def _tokens(seg):
    try:
        return shlex.split(seg)
    except ValueError:
        return seg.split()


def command_start(toks, i=0):
    """Index of the real command in `toks[i:]`, seeing through keywords, assignments and wrappers."""
    while i < len(toks):
        t = toks[i]
        name = os.path.basename(t)
        if t in SHELL_KEYWORDS or ASSIGNMENT.match(t):
            i += 1
            continue
        if name not in COMMAND_WRAPPERS:
            return i
        values = COMMAND_WRAPPERS[name]
        i += 1
        while i < len(toks) and (toks[i].startswith("-") or (name == "env" and ASSIGNMENT.match(toks[i]))):
            if toks[i] == "--":
                i += 1
                break
            i += 2 if toks[i] in values else 1
        if name == "timeout":
            i += 1
    return None


def _env_option(prefix, short, long):
    """Values of `env`'s `short`/`long` option in a command prefix, in every spelling."""
    out, in_env, k = [], False, 0
    while k < len(prefix):
        t = prefix[k]
        if os.path.basename(t) == "env":
            in_env = True
        elif in_env:
            if t in (short, long) and k + 1 < len(prefix):
                out.append(prefix[k + 1])
                k += 1
            elif t.startswith(long + "="):
                out.append(t.split("=", 1)[1])
            elif t.startswith(short) and len(t) > len(short):
                out.append(t[len(short):])
        k += 1
    return out


def _operands(args, value_flags=frozenset()):
    """Positional arguments, skipping option tokens and the separate values of `value_flags`."""
    out, k, opts = [], 0, True
    while k < len(args):
        a = args[k]
        if opts and a == "--":
            opts = False
        elif opts and a.startswith("-") and a != "-":
            if a in value_flags:
                k += 1
        else:
            out.append(a)
        k += 1
    return out


def _target_directory(args):
    """(DIR values of -t/--target-directory, args with them removed)."""
    dirs, rest, k = [], [], 0
    while k < len(args):
        a = args[k]
        if a in ("-t", "--target-directory") and k + 1 < len(args):
            dirs.append(args[k + 1])
            k += 1
        elif a.startswith("--target-directory="):
            dirs.append(a.split("=", 1)[1])
        elif a.startswith("-") and not a.startswith("--") and "t" in a[1:]:
            glued = a[a.index("t", 1) + 1:]
            if glued:
                dirs.append(glued)
            elif k + 1 < len(args):
                dirs.append(args[k + 1])
                k += 1
        else:
            rest.append(a)
        k += 1
    return dirs, rest


def _in_place(args, stop_chars):
    for a in args:
        if a == "--in-place" or a.startswith("--in-place="):
            return True
        if a.startswith("-") and not a.startswith("--"):
            for ch in a[1:]:
                if ch == "i":
                    return True
                if ch in stop_chars:
                    break
    return False


def _path_words(word):
    """The parts of one command word that could name a filesystem path."""
    if word in DEV_SINKS:
        return []
    out = [] if word.startswith("-") else [word]
    m = PATH_IN_OPTION.search(word)
    if m:
        out.append(m.group(1))
    return out


class Shell:
    """Walks one Bash command, tracking every directory a relative path could resolve against."""

    def __init__(self, cwd):
        # Every directory the shell could be in: a `cd` inside a subshell or a pipeline does not
        # persist, and a string gate cannot tell which, so a relative target must pass from all of them.
        self.cwds = [resolve(cwd)]
        # Every word of the command, because `xargs` writes whatever an earlier stage printed.
        self.words = []
        self.cdpath = bool(os.environ.get("CDPATH"))

    def fork(self, cwds=None):
        # A child shell's `cd` does not move this one.
        child = Shell.__new__(Shell)
        child.cwds = list(self.cwds if cwds is None else cwds)
        child.words = self.words
        child.cdpath = self.cdpath
        return child

    def check(self, cmd, depth=0):
        if depth > 16:
            deny("rundir_gate: command nesting too deep to read — refusing rather than guessing")
        bare, subs = scan(cmd)
        reason = redirect_refusal(bare)
        if reason:
            deny(f"rundir_gate: {reason} is a {SHELL_WRITE_REASON}")
        # Substitution runs even inside double quotes, where the segment split keeps it one argument.
        for body in subs:
            self.nested(body, depth)
        segments = [_tokens(seg) for seg in split_segments(cmd)]
        for toks in segments:
            self.words.extend(toks)
        for toks in segments:
            start = command_start(toks)
            prefix = toks if start is None else toks[:start]
            self.assignments(prefix)
            for script in _env_option(prefix, "-S", "--split-string"):
                self.nested(script, depth)
            if start is None:
                continue
            chdir = _env_option(prefix, "-C", "--chdir")
            shell = self.fork(self.destinations(chdir[-1])) if chdir else self
            shell.invocation(toks[start:], depth)

    def nested(self, cmd, depth):
        self.fork().check(cmd, depth + 1)

    def assignments(self, words):
        for w in words:
            if not ASSIGNMENT.match(w):
                continue
            if w.startswith("CDPATH="):
                self.cdpath = True
            m = GIT_EXEC_ENV.match(w)
            if m and not (m.group(1) in ("GIT_PAGER", "PAGER") and m.group(2) in HARMLESS_PAGERS):
                deny(f"rundir_gate: `{m.group(1)}=` names a program git executes, even under a read verb "
                     f"(HYLLA.md §6). Report what you found; do not land it.")

    def targets(self, name, args):
        for arg in args:
            path = expand(arg)
            if path is None:
                deny(f"rundir_gate: `{name}` target {arg} holds a shell expansion the gate cannot resolve; "
                     f"use a literal path")
            bases = [None] if os.path.isabs(path) else self.cwds
            for base in bases:
                if base is UNKNOWN and not os.path.isabs(path):
                    deny(f"rundir_gate: `{name}` writes relative {arg} after a `cd` the gate cannot resolve; "
                         f"use an absolute path")
                refusal = file_write_refusal(resolve(path, base))
                if refusal:
                    deny(f"rundir_gate: `{name}` touches {arg}: {refusal}")

    def destinations(self, dest):
        """Every directory `cd dest` could land in from the current candidates."""
        if not dest or dest == "-" or dest.startswith("+") or "$" in dest or "`" in dest:
            return [UNKNOWN]
        path = os.path.expanduser(dest)
        if os.path.isabs(path):
            return [resolve(path)]
        # CDPATH makes a bare relative `cd` search elsewhere first.
        if self.cdpath and not (path.startswith("./") or path.startswith("../") or path in (".", "..")):
            return [UNKNOWN]
        return [UNKNOWN if base is UNKNOWN else resolve(path, base) for base in self.cwds]

    def cd(self, args):
        dest = [a for a in args if a not in ("-L", "-P", "-e", "-@", "--")]
        for new in self.destinations(dest[0] if dest else ""):
            if new not in self.cwds:
                self.cwds.append(new)

    def xargs_writer(self, what):
        if _profile() == "lens":
            copy = os.environ.get("CASCADE_GATE_COPY", "")
            ok = bool(copy) and all(c is not UNKNOWN and _inside(c, copy) for c in self.cwds)
            for word in self.words if ok else []:
                for p in _path_words(word):
                    path = expand(p)
                    bases = [] if path is None else ([None] if os.path.isabs(path) else self.cwds)
                    if path is None or any(not _inside(resolve(path, b), copy) for b in bases):
                        ok = False
            if not ok:
                deny(f"rundir_gate: `{what}` takes its operands from stdin, where the gate cannot see them. "
                     f"A lens may run it only from inside its copy with every path in the command inside "
                     f"the copy; otherwise name the files explicitly.")
            return
        self.targets(what, ["<xargs operand from stdin>"])
        for word in self.words:
            for p in _path_words(word):
                path = expand(p)
                if path is None:
                    deny(f"rundir_gate: `{what}` runs over {word}, which the gate cannot resolve; name the files")
                for base in ([None] if os.path.isabs(path) else self.cwds):
                    if base is UNKNOWN and not os.path.isabs(path):
                        continue  # already refused by the cwd check above
                    refusal = file_write_refusal(resolve(path, base))
                    if refusal:
                        deny(f"rundir_gate: `{what}` runs over {word}: {refusal}")

    def cargo(self, args):
        # A builder formats its own code; a lens rewriting the live tree is what the copy exists to prevent.
        if _profile() != "lens":
            return
        k = 0
        while k < len(args) and (args[k].startswith("-") or args[k].startswith("+")):
            k += 2 if args[k] in CARGO_VALUE_GLOBALS else 1
        sub = args[k] if k < len(args) else ""
        rest = args[k + 1:]
        if not ((sub == "fmt" and "--check" not in rest) or (sub == "clippy" and "--fix" in rest) or sub == "fix"):
            return
        manifest = [rest[j + 1] for j, a in enumerate(rest[:-1]) if a == "--manifest-path"]
        manifest += [a.split("=", 1)[1] for a in rest if a.startswith("--manifest-path=")]
        chdir = [args[j + 1] for j in range(k - 1) if args[j] == "-C"]
        if manifest:
            candidates = []
            for m in manifest:
                path = expand(m)
                if path is None:
                    candidates.append(UNKNOWN)
                    continue
                candidates += [resolve(path)] if os.path.isabs(path) else [
                    UNKNOWN if b is UNKNOWN else resolve(path, b) for b in self.cwds]
        elif chdir:
            candidates = self.destinations(chdir[-1])
        else:
            candidates = self.cwds
        for c in candidates:
            if c is UNKNOWN:
                deny(f"rundir_gate: `cargo {sub}` rewrites source in a directory the gate cannot resolve")
            refusal = file_write_refusal(c)
            if refusal:
                deny(f"rundir_gate: `cargo {sub}` rewrites source under {c}: {refusal}")

    def invocation(self, toks, depth):
        name, args = os.path.basename(toks[0]), toks[1:]
        if name in ("cd", "pushd"):
            self.cd(args)
        elif name == "popd":
            self.cwds.append(UNKNOWN)
        elif name == "git":
            reason = git_refusal(args)
            if reason:
                deny(f"rundir_gate: read-only git in a cascade RunDir — {reason} (HYLLA.md §6). "
                     f"Report what you found; do not land it.")
        elif name in SHELLS:
            flags = [a for a in args if a.startswith("-") and not a.startswith("--")]
            if any("c" in f for f in flags):
                for a in args:
                    if not a.startswith("-"):
                        self.nested(a, depth)
        elif name == "eval":
            self.nested(" ".join(args), depth)
        elif name in ASSIGNING_BUILTINS:
            self.assignments(args)
        elif name == "xargs":
            k = 0
            while k < len(args) and args[k].startswith("-"):
                k += 2 if args[k] in XARGS_VALUE_FLAGS else 1
            start = command_start(args, k)
            if start is None:
                return
            if os.path.basename(args[start]) in XARGS_WRITERS:
                self.xargs_writer(f"xargs {args[start]}")
            self.invocation(args[start:], depth)
        elif name == "find":
            self.find(args, depth)
        elif name == "sed" and _in_place(args, "efl"):
            deny(f"rundir_gate: `sed -i` is a {SHELL_WRITE_REASON}")
        elif name == "perl" and _in_place(args, "eEMmIdDxlC0V"):
            deny(f"rundir_gate: `perl -i` is a {SHELL_WRITE_REASON}")
        elif name == "tee" and [a for a in _operands(args) if a not in DEV_SINKS]:
            deny(f"rundir_gate: `tee` is a {SHELL_WRITE_REASON}")
        elif name == "dd" and any(a.startswith("of=") and a[3:] not in DEV_SINKS for a in args):
            deny(f"rundir_gate: `dd of=` is a {SHELL_WRITE_REASON}")
        elif name == "cargo":
            self.cargo(args)
        elif name == "rustfmt":
            if "--check" not in args and not any(a in ("--emit=stdout", "stdout") for a in args):
                self.targets(name, _operands(args, VALUE_FLAGS["rustfmt"]))
        elif name in PATH_WRITERS:
            self.targets(name, self.written(name, args))

    def find(self, args, depth):
        k = 0
        while k < len(args) and args[k] in ("-H", "-L", "-P", "-E", "-X", "-s", "-x", "-d"):
            k += 1
        starts = []
        while k < len(args) and not args[k].startswith("-") and args[k] not in ("(", "!", ")"):
            starts.append(args[k])
            k += 1
        starts = starts or ["."]
        if "-delete" in args:
            self.targets("find -delete", starts)
        for j, a in enumerate(args):
            if a in ("-exec", "-execdir", "-ok", "-okdir"):
                sub = []
                for t in args[j + 1:]:
                    if t in (";", "+"):
                        break
                    sub.extend(starts if "{}" in t else [t])
                if sub:
                    start = command_start(sub)
                    if start is not None:
                        self.invocation(sub[start:], depth + 1)

    @staticmethod
    def written(name, args):
        if name in ("cp", "install", "ln", "mv"):
            dirs, rest = _target_directory(args)
            ops = _operands(rest, VALUE_FLAGS.get(name, frozenset()))
            # A copy's SOURCE is read, not written: restoring a mutated file from the live tree into
            # the copy is the lens's normal move. Only `mv` also writes (removes) its sources.
            if dirs:
                return dirs + (ops if name == "mv" else [])
            if name == "mv":
                return ops
            if name == "ln" and len(ops) == 1:
                return [os.path.basename(ops[0].rstrip("/")) or ops[0]]
            return ops[-1:]
        if name == "rsync":
            return _operands(args, RSYNC_VALUE_FLAGS)[-1:]
        if name == "chmod":
            k = 0
            while k < len(args) and args[k].startswith("-") and (
                    args[k].startswith("--") or (len(args[k]) > 1 and set(args[k][1:]) <= CHMOD_FLAG_CHARS)):
                k += 1
                if args[k - 1] == "--":
                    break
            rest = args[k:]
            reference = any(a.startswith("--reference") for a in args[:k])
            return rest if reference else rest[1:]
        return _operands(args, VALUE_FLAGS.get(name, frozenset()))


def main() -> None:
    raw = sys.stdin.read()
    if not raw.strip():
        deny("rundir_gate: empty hook payload — refusing rather than guessing what was asked")
    payload = json.loads(raw)
    tool = payload.get("tool_name")
    cwd = payload.get("cwd") or os.getcwd()

    if tool in FILE_TOOLS:
        ti = payload.get("tool_input") or {}
        for field in ("file_path", "notebook_path"):
            target = ti.get(field) or ""
            if target:
                refusal = file_write_refusal(resolve(target, cwd))
                if refusal:
                    deny(f"rundir_gate: {tool} targets {target}: {refusal}")
        return

    if tool != "Bash":
        return
    cmd = (payload.get("tool_input") or {}).get("command") or ""
    if not cmd.strip():
        return
    Shell(cwd).check(cmd)


if __name__ == "__main__":
    try:
        main()
    except SystemExit:
        raise
    except Exception as e:  # fail CLOSED
        deny(f"rundir_gate: {type(e).__name__}: {e} — denying, because a gate that errors open "
             f"lets the call through with no refusal in the transcript")
