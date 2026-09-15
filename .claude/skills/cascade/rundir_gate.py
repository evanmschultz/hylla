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
    "ls-files", "ls-tree", "cat-file", "for-each-ref", "shortlog", "grep",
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

# A shell-mediated write leaves no `Edit` row to audit, which is why these are refused outright
# rather than left to the persona's restraint (HYLLA.md §12).
SHELL_WRITE = re.compile(r"(^|[\s;&|])(sed\s+-i|tee\b|dd\b)|>>?\s*[^\s&|]", re.I)
# Discarding output or duplicating a descriptor creates no file; refusing it blocks `cargo test 2>&1`.
NON_FILE_REDIRECT = re.compile(r"(?:\d+|&)?>>?\s*(?:/dev/null\b|&\d+-?|&-)")
SHELL_WRITE_REASON = ("shell-mediated file write. Use the Write tool, which leaves an auditable row; "
                      "`node.py` is the only path that may write a cascade record.")

# Commands whose path arguments are write targets; checked against the same profile rule as the file
# tools so a shell spelling cannot reach a path an `Edit` would be refused.
PATH_WRITERS = frozenset({"cp", "mv", "install", "ln", "rsync", "touch", "rm", "unlink", "mkdir", "truncate", "chmod"})
# Tokens that precede the real command without being it, with the flags of theirs that take a value.
COMMAND_WRAPPERS = {
    "env": frozenset({"-u", "-C", "-S", "-P", "--unset", "--chdir", "--split-string"}),
    "sudo": frozenset({"-u", "-g", "-p", "-C", "-D", "-r", "-t", "-U", "-T", "-R"}),
    "nice": frozenset({"-n", "--adjustment"}),
    "exec": frozenset({"-a"}),
    "timeout": frozenset({"-s", "-k", "--signal", "--kill-after"}),
    "nohup": frozenset(), "time": frozenset(), "command": frozenset(),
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
}
CHMOD_FLAG_CHARS = frozenset("RfhvHLPNECiI")
GIT_VALUE_GLOBALS = frozenset({"-C", "--git-dir", "--work-tree", "--namespace"})
ASSIGNMENT = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")
SUBSTITUTION = re.compile(r"\$\(([^()]*)\)|`([^`]*)`")
# A `cd` whose destination the gate cannot know; a relative write after it could land anywhere.
UNKNOWN = None

QUOTED = re.compile(r"'[^']*'|\"(?:[^\"\\]|\\.)*\"")

# THE PROFILE IS SEEDED INTO THE HOOK COMMAND by the supervisor, per launch.
#   lens    (default) may write only outside the repository (its verdict under scratch) and inside
#           CASCADE_GATE_COPY, the isolated clone it mutates — never the live tree.
#   builder may write code inside the repository, but never a cascade record, the tooling under
#           .claude, or git metadata; records go through node.py and git is the orchestrator's.
#   Both    never write git metadata, which for a worktree lives OUTSIDE the repository.
BUILDER_DENIED = ("docs/cascades", ".claude", ".git")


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


def _is_git(tok):
    return os.path.basename(tok) == "git"


def git_refusal(args):
    """Reason `git <args>` is refused, else None. `args` are the tokens after `git`."""
    if any(a == "--output" or a.startswith("--output=") for a in args):
        return "`--output` writes a file from a read-only git command"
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
    if sub == "grep" and any(a.startswith("--open-files-in-pager")
                             or (a.startswith("-") and not a.startswith("--") and "O" in a) for a in rest):
        return "`git grep -O` runs a pager command over the matches"
    if sub == "config":
        flags = [a for a in rest if a.startswith("-")]
        verbs = [a for a in rest if not a.startswith("-")]
        if verbs and verbs[0] in CONFIG_READ_VERBS and all(f in CONFIG_MODIFIER_FLAGS for f in flags):
            return None
        if any(f in CONFIG_READ_FLAGS for f in flags) and all(
                f in CONFIG_READ_FLAGS or f in CONFIG_MODIFIER_FLAGS for f in flags):
            return None
        return "`git config` without a pure read flag (`--get`, `--get-all`, `--list`, `-l`, `--get-regexp`)"
    if sub not in READ_ONLY_GIT:
        return f"`git {sub}` is orchestrator-only"
    return None


def split_segments(cmd):
    """Split on unquoted `; & | ( ) \\n` and backticks; quoted text stays one argument."""
    segs, cur, quote, i = [], [], None, 0
    while i < len(cmd):
        c = cmd[i]
        if quote:
            cur.append(c)
            if c == "\\" and quote == '"' and i + 1 < len(cmd):
                cur.append(cmd[i + 1])
                i += 1
            elif c == quote:
                quote = None
        elif c == "\\" and i + 1 < len(cmd):
            cur.extend((c, cmd[i + 1]))
            i += 1
        elif c in "'\"":
            quote = c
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


class Shell:
    """Walks one Bash command, tracking every directory a relative path could resolve against."""

    def __init__(self, cwd):
        # Every directory the shell could be in: a `cd` inside a subshell or a pipeline does not
        # persist, and a string gate cannot tell which, so a relative target must pass from all of them.
        self.cwds = [resolve(cwd)]

    def check(self, cmd, depth=0):
        if depth > 16:
            deny("rundir_gate: command nesting too deep to read — refusing rather than guessing")
        cmd = NON_FILE_REDIRECT.sub(" ", cmd)
        # QUOTED TEXT IS AN ARGUMENT, NOT A REDIRECT. A planner's `node.py create --objective "a -> b"`
        # carries a `>` that matched the redirect pattern and was denied, stranding the record write.
        if SHELL_WRITE.search(QUOTED.sub("''", cmd)):
            deny(f"rundir_gate: {SHELL_WRITE_REASON}")
        # Substitution runs even inside double quotes, where the segment split keeps it one argument.
        for m in SUBSTITUTION.finditer(cmd):
            self.nested(m.group(1) if m.group(1) is not None else m.group(2), depth)
        for seg in split_segments(cmd):
            toks = _tokens(seg)
            for i, t in enumerate(toks):
                if _is_git(t) and i + 1 < len(toks):
                    reason = git_refusal(toks[i + 1:])
                    if reason:
                        deny(f"rundir_gate: read-only git in a cascade RunDir — {reason} (HYLLA.md §6). "
                             f"Report what you found; do not land it.")
            start = command_start(toks)
            if start is not None:
                self.invocation(toks[start:], depth)

    def nested(self, cmd, depth):
        # A child shell's `cd` does not move this one.
        child = Shell.__new__(Shell)
        child.cwds = list(self.cwds)
        child.check(cmd, depth + 1)

    def targets(self, name, args):
        for arg in args:
            path = os.path.expanduser(arg)
            bases = [None] if os.path.isabs(path) else self.cwds
            for base in bases:
                if base is UNKNOWN and not os.path.isabs(path):
                    deny(f"rundir_gate: `{name}` writes relative {arg} after a `cd` the gate cannot resolve; "
                         f"use an absolute path")
                refusal = file_write_refusal(resolve(path, base))
                if refusal:
                    deny(f"rundir_gate: `{name}` touches {arg}: {refusal}")

    def cd(self, args):
        dest = [a for a in args if a not in ("-L", "-P", "-e", "-@", "--")]
        if not dest or dest[0] == "-" or dest[0].startswith("+") or "$" in dest[0] or "`" in dest[0]:
            self.cwds.append(UNKNOWN)
            return
        path = os.path.expanduser(dest[0])
        for base in ([None] if os.path.isabs(path) else list(self.cwds)):
            new = UNKNOWN if (base is UNKNOWN and not os.path.isabs(path)) else resolve(path, base)
            if new not in self.cwds:
                self.cwds.append(new)

    def invocation(self, toks, depth):
        name, args = os.path.basename(toks[0]), toks[1:]
        if name in ("cd", "pushd"):
            self.cd(args)
        elif name == "popd":
            self.cwds.append(UNKNOWN)
        elif name in SHELLS:
            flags = [a for a in args if a.startswith("-") and not a.startswith("--")]
            if any("c" in f for f in flags):
                for a in args:
                    if not a.startswith("-"):
                        self.nested(a, depth)
        elif name == "xargs":
            k = 0
            while k < len(args) and args[k].startswith("-"):
                k += 2 if args[k] in XARGS_VALUE_FLAGS else 1
            start = command_start(args, k)
            if start is None:
                return
            if os.path.basename(args[start]) in PATH_WRITERS:
                # Its operands arrive on stdin, so only the directory they would resolve in is knowable.
                self.targets(f"xargs {args[start]}", ["<xargs operand from stdin>"])
            self.invocation(args[start:], depth)
        elif name == "find":
            self.find(args, depth)
        elif name == "sed" and _in_place(args, "efl"):
            deny(f"rundir_gate: `sed -i` is a {SHELL_WRITE_REASON}")
        elif name == "perl" and _in_place(args, "eEMmIdDxlC0V"):
            deny(f"rundir_gate: `perl -i` is a {SHELL_WRITE_REASON}")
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
