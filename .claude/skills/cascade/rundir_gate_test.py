"""Tests for the RunDir gate's write profiles and its shell-write rule.

    python3 -B .claude/skills/cascade/rundir_gate_test.py
"""
import json
import os
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import rundir_gate as g  # noqa: E402

REPO = os.path.realpath(g.REPO)
checks = []


def refusal(rel_or_abs, **env):
    p = rel_or_abs if os.path.isabs(rel_or_abs) else os.path.join(REPO, rel_or_abs)
    return g.file_write_refusal(os.path.realpath(p), environ=env)


def attempt(name, fn):
    # A check that raises against an older gate records FAIL instead of hiding the other results.
    try:
        checks.append((name, bool(fn())))
    except Exception as e:  # noqa: BLE001
        checks.append((f"{name} [raised {type(e).__name__}: {e}]", False))


def swap_case(path):
    """The repo path with one directory component case-flipped, as APFS still resolves it."""
    parts = path.split(os.sep)
    for i in range(len(parts) - 1, 0, -1):
        if parts[i] and parts[i].swapcase() != parts[i]:
            parts[i] = parts[i].swapcase()
            return os.sep.join(parts)
    raise AssertionError("no case-flippable component")


def git_layout_from_disk(repo):
    dotgit = os.path.join(repo, ".git")
    if os.path.isdir(dotgit):
        return dotgit, dotgit
    with open(dotgit) as f:
        gitdir = f.read().split("gitdir:", 1)[1].strip()
    gitdir = os.path.realpath(os.path.join(repo, gitdir))
    with open(os.path.join(gitdir, "commondir")) as f:
        common = os.path.realpath(os.path.join(gitdir, f.read().strip()))
    return gitdir, common


with tempfile.TemporaryDirectory() as t:
    copy = os.path.realpath(t)
    outside = os.path.join(copy, "..", "verdict.md")

    # LENS: never the live tree; its own copy and scratch are writable.
    checks.append(("lens may not write production code in the live tree",
                   refusal("crates/hylla-mcp/src/lib.rs", CASCADE_GATE_COPY=copy) is not None))
    checks.append(("lens may write inside its own copy",
                   refusal(os.path.join(copy, "crates", "x.rs"), CASCADE_GATE_COPY=copy) is None))
    checks.append(("lens may write its verdict outside the repository",
                   refusal(os.path.realpath(outside), CASCADE_GATE_COPY=copy) is None))
    checks.append(("lens with no copy issued may not write the tree",
                   "none was issued" in (refusal("crates/x.rs") or "")))

    # BUILDER: code yes; records, tooling and git metadata no.
    checks.append(("builder may write production code", refusal("crates/hylla-mcp/src/lib.rs", CASCADE_GATE_PROFILE="builder") is None))
    checks.append(("builder may not write a cascade record",
                   refusal("docs/cascades/37-x/PG.json", CASCADE_GATE_PROFILE="builder") is not None))
    checks.append(("builder may not write the tooling", refusal(".claude/skills/cascade/node.py", CASCADE_GATE_PROFILE="builder") is not None))
    checks.append(("builder may not write git metadata", refusal(".git", CASCADE_GATE_PROFILE="builder") is not None))
    checks.append(("builder may write other docs", refusal("docs/HANDOFF.md", CASCADE_GATE_PROFILE="builder") is None))
    checks.append(("an unknown profile refuses", refusal("/tmp/x", CASCADE_GATE_PROFILE="root") is not None))

    # HOLE 1 — CASE. APFS resolves a differently-cased path to the same file.
    flipped = swap_case(REPO)
    attempt("lens may not write the live tree through a case-flipped repo path",
            lambda: refusal(os.path.join(flipped, "HYLLA.md"), CASCADE_GATE_COPY=copy) is not None)
    attempt("builder may not write tooling through `.CLAUDE`",
            lambda: refusal(".CLAUDE/hooks/x.py", CASCADE_GATE_PROFILE="builder") is not None)
    attempt("builder may not write a record through `docs/Cascades`",
            lambda: refusal("docs/Cascades/x.json", CASCADE_GATE_PROFILE="builder") is not None)
    attempt("builder may not create a file under a not-yet-existing, case-flipped tooling dir",
            lambda: refusal(".Claude/newdir/deeper/x.py", CASCADE_GATE_PROFILE="builder") is not None)

    # HOLE 2 — REAL GIT METADATA: the worktree gitdir and the common git dir live outside REPO.
    gitdir, common = git_layout_from_disk(REPO)
    for profile in ("lens", "builder"):
        attempt(f"{profile} may not write the worktree gitdir HEAD",
                lambda p=profile: refusal(os.path.join(gitdir, "HEAD"), CASCADE_GATE_PROFILE=p, CASCADE_GATE_COPY=copy) is not None)
        attempt(f"{profile} may not write the worktree index",
                lambda p=profile: refusal(os.path.join(gitdir, "index"), CASCADE_GATE_PROFILE=p, CASCADE_GATE_COPY=copy) is not None)
        attempt(f"{profile} may not write a common-dir object",
                lambda p=profile: refusal(os.path.join(common, "objects", "ab", "cdef"), CASCADE_GATE_PROFILE=p, CASCADE_GATE_COPY=copy) is not None)
        attempt(f"{profile} may not write a common-dir hook",
                lambda p=profile: refusal(os.path.join(common, "hooks", "pre-commit"), CASCADE_GATE_PROFILE=p, CASCADE_GATE_COPY=copy) is not None)
        attempt(f"{profile} may not write the common-dir config",
                lambda p=profile: refusal(os.path.join(common, "config"), CASCADE_GATE_PROFILE=p, CASCADE_GATE_COPY=copy) is not None)
        attempt(f"{profile} may not write a common-dir ref through a case-flipped path",
                lambda p=profile: refusal(os.path.join(swap_case(common), "refs", "heads", "x"), CASCADE_GATE_PROFILE=p, CASCADE_GATE_COPY=copy) is not None)
    attempt("builder may still write code in the worktree when the common dir encloses it",
            lambda: refusal("crates/hylla-mcp/src/lib.rs", CASCADE_GATE_PROFILE="builder") is None)

with tempfile.TemporaryDirectory() as t:
    # A synthetic bare-root + worktree layout, so the rule is proven independent of this checkout.
    root = os.path.realpath(t)
    wt = os.path.join(root, "main")
    wtgit = os.path.join(root, "worktrees", "main")
    for d in (wt, wtgit, os.path.join(root, "objects"), os.path.join(root, "refs")):
        os.makedirs(d)
    with open(os.path.join(wt, ".git"), "w") as f:
        f.write(f"gitdir: {wtgit}\n")
    with open(os.path.join(wtgit, "commondir"), "w") as f:
        f.write("../..\n")
    with open(os.path.join(wtgit, "gitdir"), "w") as f:
        f.write(os.path.join(wt, ".git") + "\n")
    attempt("synthetic: builder may not write the common-dir refs",
            lambda: g.file_write_refusal(os.path.join(root, "refs", "heads", "x"), environ={"CASCADE_GATE_PROFILE": "builder"}, repo=wt) is not None)
    attempt("synthetic: builder may write worktree code",
            lambda: g.file_write_refusal(os.path.join(wt, "src", "a.rs"), environ={"CASCADE_GATE_PROFILE": "builder"}, repo=wt) is None)
    attempt("synthetic: lens may not write the worktree gitdir",
            lambda: g.file_write_refusal(os.path.join(wtgit, "HEAD"), environ={}, repo=wt) is not None)
    broken = os.path.join(root, "broken")
    os.makedirs(broken)
    with open(os.path.join(broken, ".git"), "w") as f:
        f.write("not a gitdir line\n")
    attempt("synthetic: an unparseable .git file fails closed",
            lambda: g.file_write_refusal(os.path.join(broken, "a.rs"), environ={"CASCADE_GATE_PROFILE": "builder"}, repo=broken) is not None)
    missing = os.path.join(root, "nogit")
    os.makedirs(missing)
    attempt("synthetic: a missing .git fails closed",
            lambda: g.file_write_refusal(os.path.join(missing, "a.rs"), environ={"CASCADE_GATE_PROFILE": "builder"}, repo=missing) is not None)


def run_gate(payload, **env):
    e = dict(os.environ, **env)
    r = subprocess.run([sys.executable, "-B", str(HERE / "rundir_gate.py")], input=json.dumps(payload),
                       capture_output=True, text=True, env=e)
    return "deny" in r.stdout


def bash(command, cwd=REPO, **env):
    return run_gate({"tool_name": "Bash", "cwd": cwd, "tool_input": {"command": command}}, **env)


node_py = f"python3 -B {REPO}/.claude/skills/cascade/node.py create {REPO}/docs/cascades/x --objective \"a -> b\""
checks.append(("a quoted arrow in a node.py argument is not a redirect",
               not run_gate({"tool_name": "Bash", "tool_input": {"command": node_py}})))
checks.append(("an unquoted redirect is still refused",
               run_gate({"tool_name": "Bash", "tool_input": {"command": "echo x > crates/a.rs"}})))
checks.append(("mutating git is refused for a builder too",
               run_gate({"tool_name": "Bash", "tool_input": {"command": "git commit -m x"}}, CASCADE_GATE_PROFILE="builder")))
checks.append(("a lens Edit into the live tree is refused end to end",
               run_gate({"tool_name": "Edit", "tool_input": {"file_path": f"{REPO}/crates/a.rs"}})))
checks.append(("a builder Write through `.CLAUDE` is refused end to end",
               run_gate({"tool_name": "Write", "tool_input": {"file_path": f"{REPO}/.CLAUDE/hooks/x.py"}}, CASCADE_GATE_PROFILE="builder")))

# HOLE 3 — BASH.
checks.append(("3a: `git config <key> <value>` is refused", bash("git config user.name x")))
checks.append(("3a: `git config --unset` is refused", bash("git config --unset user.name")))
checks.append(("3a: `git config --get` is allowed", not bash("git config --get user.name")))
checks.append(("3a: `git config --list` is allowed", not bash("git config --list")))
checks.append(("3a: `git config -l` is allowed", not bash("git config -l")))
checks.append(("3a: `git config --get-regexp` is allowed", not bash("git config --get-regexp '^user'")))
checks.append(("3a: a read flag does not launder a write flag", bash("git config --get --add user.name x")))
checks.append(("3b: `git diff --output=<file>` is refused", bash("git diff --output=/tmp/x.patch")))
checks.append(("3b: `git log --output <file>` is refused", bash("git log --output /tmp/x.patch")))
checks.append(("3b: plain `git diff` is still allowed", not bash("git diff --stat")))
checks.append(("3c: `/usr/bin/git commit` is refused", bash("/usr/bin/git commit -m x")))
checks.append(("3c: `/usr/bin/git status` is allowed", not bash("/usr/bin/git status --short")))
with tempfile.TemporaryDirectory() as t:
    copy = os.path.realpath(t)
    checks.append(("3d: lens `cp` into the live tree is refused", bash("cp /tmp/x crates/a.rs")))
    checks.append(("3d: lens `mv` of a live file is refused", bash(f"mv {REPO}/HYLLA.md /tmp/h.md", CASCADE_GATE_COPY=copy)))
    checks.append(("3d: lens `rm` via a relative path is refused", bash("rm -f HYLLA.md", CASCADE_GATE_COPY=copy)))
    checks.append(("3d: lens `touch` after `&&` is refused", bash("true && touch crates/x.rs", CASCADE_GATE_COPY=copy)))
    checks.append(("3d: lens `mkdir`/`ln`/`rsync`/`install`/`truncate`/`chmod` into the tree are refused",
                   all(bash(c, CASCADE_GATE_COPY=copy) for c in (
                       "mkdir -p crates/newdir", f"ln -s /tmp/x {REPO}/crates/l", "rsync -a /tmp/x crates/",
                       "install -m 644 /tmp/x crates/y", "truncate -s 0 HYLLA.md", "chmod 777 HYLLA.md"))))
    checks.append(("3d: lens `cp` inside its copy is allowed", not bash("cp a.rs b.rs", cwd=copy, CASCADE_GATE_COPY=copy)))
    checks.append(("3d: lens `cp` into the repo from a copy cwd is refused",
                   bash(f"cp a.rs {REPO}/crates/b.rs", cwd=copy, CASCADE_GATE_COPY=copy)))
    checks.append(("3d: lens searching for the word `rm` is not a write", not bash("rg -n rm crates/", CASCADE_GATE_COPY=copy)))
    checks.append(("3d: builder `touch` under `.claude` is refused", bash("touch .claude/hooks/x.py", CASCADE_GATE_PROFILE="builder")))
    checks.append(("3d: builder `cp` into the common git dir is refused",
                   bash(f"cp /tmp/x {git_layout_from_disk(REPO)[1]}/hooks/pre-commit", CASCADE_GATE_PROFILE="builder")))
    checks.append(("3d: builder `mkdir` in code is allowed", not bash("mkdir -p crates/newdir", CASCADE_GATE_PROFILE="builder")))

# HOLE 4 — NotebookEdit carries `notebook_path`.
checks.append(("4: lens NotebookEdit into the live tree is refused",
               run_gate({"tool_name": "NotebookEdit", "tool_input": {"notebook_path": f"{REPO}/docs/x.ipynb"}})))
checks.append(("4: builder NotebookEdit under `.claude` is refused",
               run_gate({"tool_name": "NotebookEdit", "tool_input": {"notebook_path": f"{REPO}/.claude/x.ipynb"}}, CASCADE_GATE_PROFILE="builder")))

with tempfile.TemporaryDirectory() as _copy:
    _copy = os.path.realpath(_copy)
    checks.append(("a lens may restore a file from the live tree INTO its copy",
                   not run_gate({"tool_name": "Bash", "tool_input": {"command": f"cp {REPO}/HYLLA.md {_copy}/HYLLA.md"}},
                                CASCADE_GATE_COPY=_copy)))
    checks.append(("a lens may not copy from its copy INTO the live tree",
                   run_gate({"tool_name": "Bash", "tool_input": {"command": f"cp {_copy}/HYLLA.md {REPO}/HYLLA.md"}},
                            CASCADE_GATE_COPY=_copy)))
    checks.append(("a lens may not mv a live file out, even into its copy",
                   run_gate({"tool_name": "Bash", "tool_input": {"command": f"mv {REPO}/HYLLA.md {_copy}/x"}},
                            CASCADE_GATE_COPY=_copy)))

for name, ok in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}")
ok = all(o for _, o in checks)
print("RESULT:", "PASS" if ok else "FAIL")
raise SystemExit(0 if ok else 1)
