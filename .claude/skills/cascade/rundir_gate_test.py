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

# ROUND 2 — holes a QA lens found by execution.
SCR = "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad"
with tempfile.TemporaryDirectory() as _t:
    C = os.path.realpath(_t)
    RUNDIR = os.path.join(C, "..")
    lens = dict(CASCADE_GATE_COPY=C)
    builder = dict(CASCADE_GATE_PROFILE="builder", CASCADE_GATE_COPY=C)

    def deny_all(label, cmds, cwd=RUNDIR, env=lens):
        for c in cmds:
            attempt(f"{label}: {c}", lambda c=c: bash(c, cwd=cwd, **env))

    def allow_all(label, cmds, cwd=RUNDIR, env=lens):
        for c in cmds:
            attempt(f"{label}: {c}", lambda c=c: not bash(c, cwd=cwd, **env))

    # 1 — a same-command `cd` moves where relative targets land.
    deny_all("R2-1 lens cd", [f"cd {REPO} && rm -rf crates/x", f"cd {REPO} && cp /tmp/x HYLLA.md",
                              f"cd {REPO} && mv crates/a crates/b", f"pushd {REPO} && touch crates/x.rs",
                              f"cd {REPO}; (cd {C}); rm HYLLA.md", "cd - && rm HYLLA.md", "cd && rm x",
                              "cd $HOME && rm x"])
    deny_all("R2-1 builder cd", [f"cd {REPO} && rm docs/cascades/x.json", f"cd {REPO}/.claude && touch hooks/x.py"], env=builder)
    allow_all("R2-1 cd stays allowed", [f"cd {C} && rm crates/x.rs", f"cd {C} && touch a.rs"])

    # 2 — rsync value-taking flags.
    deny_all("R2-2 rsync", [f"rsync -a /tmp/x/ {REPO}/crates/ --exclude foo", f"rsync -a --exclude foo /tmp/x/ {REPO}/crates/",
                            f"rsync -e ssh /tmp/x {REPO}/crates/ --filter '- a'"])
    allow_all("R2-2 rsync into copy", [f"rsync -a {REPO}/crates/ {C}/crates/ --exclude target"])

    # 3 — chmod mode beginning with `-`.
    deny_all("R2-3 chmod", [f"chmod -w {REPO}/HYLLA.md", f"chmod -R -x {REPO}/xtask"])
    allow_all("R2-3 chmod copy", [f"chmod -x {C}/a.sh", f"chmod -R +x {C}/a"])

    # 4 — target-directory flags.
    deny_all("R2-4 target dir", [f"cp -t {REPO}/crates /tmp/x.rs", f"cp --target-directory={REPO}/crates /tmp/x.rs",
                                 f"cp --target-directory {REPO}/crates /tmp/x.rs", f"install -t {REPO}/crates /tmp/x.rs",
                                 f"ln -t {REPO}/crates /tmp/x.rs", f"mv -t {C} {REPO}/HYLLA.md", f"cp -t{REPO}/crates /tmp/x"])
    allow_all("R2-4 target dir copy", [f"cp -t {C}/crates {REPO}/crates/a.rs"])

    # 5 — truncate size after the file.
    deny_all("R2-5 truncate", [f"truncate {REPO}/HYLLA.md -s 0"])

    # 6 — command position.
    deny_all("R2-6 wrappers", [f"env -i rm {REPO}/HYLLA.md", f"env -u X A=1 rm {REPO}/HYLLA.md", f"nice -n 5 rm {REPO}/HYLLA.md",
                               f"nohup rm {REPO}/HYLLA.md", f"time rm {REPO}/HYLLA.md", f"command rm {REPO}/HYLLA.md",
                               f"exec rm {REPO}/HYLLA.md", f"for f in a b; do cp /tmp/x {REPO}/$f; done",
                               f"if true; then rm {REPO}/HYLLA.md; fi", f"if false; then :; else rm {REPO}/HYLLA.md; fi",
                               f"(rm {REPO}/HYLLA.md)", f"{{ rm {REPO}/HYLLA.md; }}", f"! rm {REPO}/HYLLA.md",
                               f"bash -c 'rm {REPO}/HYLLA.md'", f"sh -c \"cd {REPO} && rm HYLLA.md\"",
                               f"zsh -lc 'touch {REPO}/x'", f"bash -c 'echo x > {REPO}/HYLLA.md'",
                               f"x=$(rm {REPO}/HYLLA.md)", f"echo \"$(rm {REPO}/HYLLA.md)\"",
                               f"timeout 60 rm {REPO}/HYLLA.md"])
    deny_all("R2-4 one-operand ln lands in cwd", ["ln -s /tmp/evil"], cwd=REPO)
    deny_all("R2-6 xargs from repo cwd", ["ls | xargs rm", "ls | xargs -n 1 touch", f"cd {REPO} && ls | xargs rm"], cwd=REPO)
    deny_all("R2-6 xargs after cd into repo", [f"cd {REPO} && ls | xargs rm"])
    allow_all("R2-6 xargs from copy cwd", ["ls | xargs rm"], cwd=C)

    # 7 — missing writers.
    deny_all("R2-7 writers", [f"unlink {REPO}/HYLLA.md", f"find {REPO}/crates -name '*.rs' -delete",
                              f"find {REPO}/crates -exec rm {{}} ;", f"sed -E -i 's/a/b/' {C}/x", f"sed 's/a/b/' -i {C}/x",
                              f"sed -Ei 's/a/b/' {C}/x", f"sed --in-place 's/a/b/' {C}/x", f"perl -i -pe 's/a/b/' {C}/x",
                              f"perl -pi -e 's/a/b/' {C}/x", f"perl -pie 's/a/b/' {C}/x"])
    allow_all("R2-7 read-only kin", [f"sed -n '1,5p' {REPO}/HYLLA.md", f"find {REPO}/crates -name '*.rs'",
                                     f"perl -ne 'print if /i/' {REPO}/HYLLA.md", f"find {C} -name '*.o' -delete"])

    # 8 — git globals.
    deny_all("R2-8 git exec", ["git -ccore.fsmonitor=touch_x status", "git -c core.pager=touch log",
                               "git --config-env=core.pager=X log", "git grep -Otouch foo", "git grep -O foo",
                               "git grep --open-files-in-pager=vim foo", f"git -C {REPO} commit -m x"], cwd=REPO)
    allow_all("R2-8 git -C read", [f"git -C {REPO} diff HEAD~1 --stat", f"git -C {REPO} log --oneline -3",
                                   f"git --git-dir {REPO}/.git --work-tree {REPO} status", "git --no-pager log -1",
                                   "git grep -n foo"])

    # 10 — /dev/null and fd duplication are not file writes.
    allow_all("R2-10 redirects", ["cargo nextest run -p hylla-model 2>/dev/null", "cargo test >/dev/null",
                                  "cargo test &>/dev/null", "cargo test 2>&1 | tail -5", "cargo test > /dev/null 2>&1"],
              cwd=REPO, env=builder)
    deny_all("R2-10 real redirects still refused", ["cargo test 2>err.txt", "cargo test &>out.log"], cwd=REPO, env=builder)

    # Legitimate work stays allowed.
    allow_all("R2 legit lens", [f"cp {REPO}/HYLLA.md {SCR}/v.md",
                                f"python3 -B {REPO}/.claude/skills/cascade/node.py outcome {REPO}/docs/cascades/x --id X --evidence-file {SCR}/v.md",
                                f"cd {C} && cargo nextest run -p hylla-model 2>&1 | tail -5",
                                f"cp {REPO}/crates/a.rs {C}/crates/a.rs", f"git -C {REPO} log --oneline -3"])
    attempt("R2 legit: lens Write verdict under scratch",
            lambda: not run_gate({"tool_name": "Write", "cwd": RUNDIR, "tool_input": {"file_path": f"{SCR}/qa-tooling/v.md"}}, **lens))
    attempt("R2 legit: builder Edit in crates/",
            lambda: not run_gate({"tool_name": "Edit", "cwd": REPO, "tool_input": {"file_path": f"{REPO}/crates/hylla-model/src/lib.rs"}},
                                 CASCADE_GATE_PROFILE="builder"))

with tempfile.TemporaryDirectory() as t:
    # 9 — sibling worktree lanes share the bare root.
    bare = os.path.join(os.path.realpath(t), "bare")
    for wt in ("main", "lane"):
        os.makedirs(os.path.join(bare, "worktrees", wt))
        os.makedirs(os.path.join(bare, wt, "src"))
        with open(os.path.join(bare, wt, ".git"), "w") as f:
            f.write(f"gitdir: {bare}/worktrees/{wt}\n")
        with open(os.path.join(bare, "worktrees", wt, "commondir"), "w") as f:
            f.write("../..\n")
        with open(os.path.join(bare, "worktrees", wt, "gitdir"), "w") as f:
            f.write(f"{bare}/{wt}/.git\n")
    main_wt = os.path.join(bare, "main")

    def sib(profile, rel):
        return g.file_write_refusal(os.path.join(bare, rel), environ={"CASCADE_GATE_PROFILE": profile}, repo=main_wt)

    attempt("R2-9 lens may not write a sibling lane", lambda: sib("lens", "lane/src/x.rs") is not None)
    attempt("R2-9 builder may not write a sibling lane's code", lambda: sib("builder", "lane/src/x.rs") is not None)
    attempt("R2-9 builder may not write a sibling lane's tooling", lambda: sib("builder", "lane/.claude/hooks/x.py") is not None)
    attempt("R2-9 builder may still write its own worktree", lambda: sib("builder", "main/src/x.rs") is None)

# ROUND 3 — false refusals and holes a QA lens found by execution.
with tempfile.TemporaryDirectory() as _t:
    C = os.path.realpath(_t)
    RUNDIR = os.path.join(C, "..")
    lens = dict(CASCADE_GATE_COPY=C)
    builder = dict(CASCADE_GATE_PROFILE="builder", CASCADE_GATE_COPY=C)
    NODE = f"python3 -B {REPO}/.claude/skills/cascade/node.py comment {REPO}/docs/cascades/x --id n --body"
    common = git_layout_from_disk(REPO)[1]

    def deny_all(label, cmds, cwd=RUNDIR, env=lens):
        for c in cmds:
            attempt(f"{label}: {c}", lambda c=c: bash(c, cwd=cwd, **env))

    def allow_all(label, cmds, cwd=RUNDIR, env=lens):
        for c in cmds:
            attempt(f"{label}: {c}", lambda c=c: not bash(c, cwd=cwd, **env))

    # 1 — single-quoted text is never expanded by bash, so it is never a substitution.
    allow_all("R3-1 single-quoted body", [
        f"{NODE} 'the `a -> b` edge'", f"{NODE} 'returns `Option<Vec<u8>>`'", f"{NODE} 'never `git push` from a lens'",
        f"{NODE} 'a; b | c > d $(rm x) `touch y`'", f"{NODE} 'x $(git commit -m y) z'",
        f"rg -F '$(git commit)' {REPO}/docs", "echo \"\\$(git commit)\"", "echo \\`git push\\`",
        f"{NODE} $'ansi `a > b` \\' $(git push)'"], cwd=REPO)
    deny_all("R3-1 double-quoted and bare substitution still run", [
        "echo \"$(git commit -m x)\"", f"echo \"`rm {REPO}/HYLLA.md`\"", "echo `git push`",
        f"x=$(echo a > {REPO}/b)", "echo $(echo $(git commit -m x))", f"echo \"a $(cd {REPO} && rm HYLLA.md) b\"",
        f"echo 'q' \"$(git push)\" 'r'"], cwd=REPO)

    # 2 — xargs operands arrive on stdin, so a writer behind it reaches whatever the pipeline named.
    deny_all("R3-2 lens xargs writer", [
        f"rg -l foo {REPO}/crates | xargs rm", f"find {REPO}/crates -name '*.orig' | xargs rm -f",
        f"cd {C} && find {REPO}/crates | xargs rm", f"find {REPO} | xargs sh -c 'rm \"$@\"'",
        f"cd {C} && find ../.. -name x | xargs rm", f"find {REPO} -name x | xargs -I{{}} cp /tmp/y {{}}",
        # The RunDir stays a cwd candidate after `cd`, and stdin paths from it are unknowable.
        f"cd {C} && find . -name '*.orig' | xargs rm -f"])
    deny_all("R3-2 lens xargs reading a list outside the copy", ["xargs -a /tmp/list rm"], cwd=C)
    deny_all("R3-2 lens xargs with no copy issued", ["ls | xargs rm"], cwd=C, env={})
    allow_all("R3-2 lens xargs inside its copy (cwd)", [f"find {C} -name '*.o' | xargs rm", "rg -l foo | xargs rm"], cwd=C)
    allow_all("R3-2 lens xargs non-writer", [f"rg -l foo {REPO}/crates | xargs wc -l"])
    deny_all("R3-2 builder xargs into a denied path", [
        f"rg -l foo {REPO}/.claude | xargs rm", f"find {REPO}/docs/cascades -name '*.json' | xargs rm",
        f"ls {common}/hooks | xargs rm", "find .claude -name x | xargs rm"], cwd=REPO, env=builder)
    allow_all("R3-2 builder xargs in code", [f"rg -l foo {REPO}/crates | xargs rm", "find crates -name '*.orig' | xargs rm -f"],
              cwd=REPO, env=builder)

    # 3 — a `$` or backtick in a write target is unknown until the shell expands it.
    home = os.path.realpath(os.path.expanduser("~"))
    via_home = REPO.replace(home, "$HOME", 1) if REPO.startswith(home + os.sep) else None
    attempt("R3-3 precondition: repo lives under $HOME", lambda: via_home is not None)
    if via_home:
        deny_all("R3-3 lens $HOME into the repo", [f"touch {via_home}/HYLLA.md",
                                                   f"rm -f \"{via_home.replace('$HOME', '${HOME}')}/HYLLA.md\""])
        deny_all("R3-3 builder $HOME into tooling", [f"touch {via_home}/.claude/hooks/x.py"], cwd=REPO, env=builder)
    for label, env in (("lens", lens), ("builder", builder)):
        deny_all(f"R3-3 {label} unknown variable target", [
            f"R={REPO}; cp /tmp/x $R/HYLLA.md", "touch $UNSET_THING/x", "touch \"`pwd`/x\"", "rm -f ${R}/x",
            "touch $HOMEX/x"], cwd=REPO, env=env)
    allow_all("R3-3 $HOME outside the repo", ["touch $HOME/.cascade-gate-probe"])
    allow_all("R3-3 $CASCADE_SCRATCH", [f"cp {REPO}/HYLLA.md $CASCADE_SCRATCH/v.md", "touch ${CASCADE_SCRATCH}/x"],
              env=dict(lens, CASCADE_SCRATCH=SCR))
    deny_all("R3-3 $CASCADE_SCRATCH unset is unknown", ["touch $CASCADE_SCRATCH/x"], env=dict(lens, CASCADE_SCRATCH=""))

    # 4 — cargo subcommands that rewrite source.
    deny_all("R3-4 lens cargo writer on the live tree", [
        f"cd {REPO} && cargo fmt --all", f"cargo fmt --manifest-path {REPO}/Cargo.toml",
        f"cargo clippy --fix --allow-dirty --manifest-path {REPO}/Cargo.toml",
        f"cargo fmt --manifest-path={REPO}/crates/hylla-model/Cargo.toml", f"cargo +stable fix --allow-dirty --manifest-path {REPO}/Cargo.toml"])
    deny_all("R3-4 lens cargo writer cwd in repo", ["cargo fmt", "cargo fix --allow-dirty", "cargo clippy --fix -p hylla-model",
                                                   f"rustfmt {REPO}/crates/hylla-model/src/lib.rs"], cwd=REPO)
    allow_all("R3-4 lens cargo read on the live tree", [
        "cargo fmt --check", "cargo fmt --all -- --check", "cargo clippy --all-targets -- -D warnings",
        "cargo nextest run -p hylla-model", "rustfmt --check crates/hylla-model/src/lib.rs"], cwd=REPO)
    allow_all("R3-4 lens cargo writer in its copy", [f"cd {C} && cargo fmt", f"cargo fmt --manifest-path {C}/Cargo.toml",
                                                    f"cargo clippy --fix --allow-dirty --manifest-path {C}/Cargo.toml"])
    allow_all("R3-4 builder cargo writer", ["cargo fmt -p hylla-model", "cargo clippy --fix --allow-dirty -p hylla-model"],
              cwd=REPO, env=builder)

    # 5 — read-only git verbs, and `git` as an argument.
    allow_all("R3-5 read git", [
        "git merge-base HEAD main", "git reflog", "git reflog show HEAD", "git reflog -5", "git show-ref",
        "git show-ref --verify refs/heads/main", "git remote", "git remote -v", "git remote show origin",
        "git remote get-url origin", "git worktree list", "git worktree list --porcelain", "git branch --list",
        "git branch -a", "git branch -vv", "git branch --show-current", "git branch --contains HEAD",
        "git branch -l 'feat*'", "git branch -r -v", "rg -n git crates/", "rg -l git -g '*.rs'",
        f"rg -n git {REPO}/crates/hylla-gdd", "rg -n tee crates/"], cwd=REPO)
    deny_all("R3-5 mutating git still refused", [
        "git reflog expire --all", "git reflog delete HEAD@{1}", "git remote add x y", "git remote set-url origin x",
        "git remote remove origin", "git remote -v add x y", "git worktree add ../x", "git worktree remove x",
        "git worktree prune", "git branch newname", "git branch -d x", "git branch -D x", "git branch -m a b",
        "git branch --set-upstream-to=origin/x", "git branch -f x HEAD", "git branch -c a b",
        "git branch --contains HEAD newname", "sudo git commit -m x", "watch -n 1 git commit -m x"], cwd=REPO)

    # 6 — redirect operators, absolute tee, eval, env -C, builtin cd, git exec hooks.
    deny_all("R3-6 holes", [
        f"echo x >| {REPO}/HYLLA.md", f"echo x >&{REPO}/HYLLA.md", f"echo x >& {REPO}/HYLLA.md", "echo x > /dev/null.x",
        f"echo x | /usr/bin/tee {REPO}/HYLLA.md", f"eval 'touch {REPO}/HYLLA.md'", f"eval \"rm {REPO}/HYLLA.md\"",
        f"env -C {REPO} touch HYLLA.md", f"env --chdir={REPO} rm HYLLA.md", f"env -C{REPO} rm HYLLA.md",
        f"builtin cd {REPO} && rm HYLLA.md", f"env -S 'rm {REPO}/HYLLA.md'",
        f"echo \\\" > {REPO}/HYLLA.md \\\"", f"cat <> {REPO}/HYLLA.md"])
    deny_all("R3-6 git exec hooks", [
        "GIT_EXTERNAL_DIFF=/tmp/x.sh git diff", "env GIT_EXTERNAL_DIFF=/tmp/x git diff",
        "export GIT_EXTERNAL_DIFF=/tmp/x; git diff", "git diff --ext-diff", "git log -p --textconv",
        "GIT_PAGER=/tmp/x.sh git log", "GIT_CONFIG_COUNT=1 git status"], cwd=REPO)
    allow_all("R3-6 legit", [
        "cargo test 2>&1 | tail -5", "echo x >&2", "cargo test 1>&2", "cargo test 2>&-", "cargo test > /dev/null",
        "git diff --no-ext-diff", "GIT_PAGER=cat git log -1", "rg -n 'a > b' crates/"], cwd=REPO)
    allow_all("R3-6 env -C into copy", [f"env -C {C} touch x"])

# A probe or research run may write ONLY its own evidence folder. POSITIVE CONTROL first: without
# the variable, the same path is refused, so the allow below is the carve-out and not a gap.
EV = "docs/evidence/HM-R1"
attempt("evidence: refused with no evidence folder declared",
        lambda: refusal(f"{EV}/REPORT.md") is not None)
attempt("evidence: own folder is writable",
        lambda: refusal(f"{EV}/REPORT.md", CASCADE_GATE_EVIDENCE=EV) is None)
attempt("evidence: a nested file in the own folder is writable",
        lambda: refusal(f"{EV}/sub/log.txt", CASCADE_GATE_EVIDENCE=EV) is None)
attempt("evidence: another node's folder is refused",
        lambda: refusal("docs/evidence/HM-P1/REPORT.md", CASCADE_GATE_EVIDENCE=EV) is not None)
attempt("evidence: a sibling folder sharing the prefix is refused",
        lambda: refusal("docs/evidence/HM-R1X/REPORT.md", CASCADE_GATE_EVIDENCE=EV) is not None)
attempt("evidence: source code stays refused",
        lambda: refusal("crates/hylla-model/src/lib.rs", CASCADE_GATE_EVIDENCE=EV) is not None)
attempt("evidence: a declared folder that climbs out is ignored",
        lambda: refusal("crates/hylla-model/src/lib.rs",
                        CASCADE_GATE_EVIDENCE="docs/evidence/../../crates") is not None)
attempt("evidence: an absolute declared folder is ignored",
        lambda: refusal("crates/hylla-model/src/lib.rs",
                        CASCADE_GATE_EVIDENCE=os.path.join(REPO, "crates")) is not None)

for name, ok in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}")
ok = all(o for _, o in checks)
print("RESULT:", "PASS" if ok else "FAIL")
raise SystemExit(0 if ok else 1)
