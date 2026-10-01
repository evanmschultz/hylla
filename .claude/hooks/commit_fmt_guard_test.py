#!/usr/bin/env python3
"""Command-recognition tests for the commit fmt guard, and its biome arm.

These lock the DISCRIMINATION of `_is_commit`. The two failure directions cost
differently and the labels say which is which: a FALSE POSITIVE hard-stops the
only actor permitted to commit, a FALSE NEGATIVE lets unformatted bytes into
history. Cases marked (QA) were supplied by an adversarial review that refuted
an earlier version of this guard; they are the ones that actually broke it.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(HERE))

from commit_fmt_guard import _is_commit  # noqa: E402

# The real pinned biome and the real app config, so the arm is proven against
# the formatter and the declaration a commit actually faces.
BIOME = REPO / "app" / "node_modules" / ".bin" / "biome"
APP_CONFIG = REPO / "app" / "biome.json"

UNFORMATTED = "const a = {b:1,c:2}\nexport default a\n"
FORMATTED = "const a = { b: 1, c: 2 };\nexport default a;\n"
UNPARSEABLE = "const = ;\n"


def _git(repo: Path, *args: str) -> None:
    subprocess.run(["git", "-C", str(repo), *args], check=True, capture_output=True)


def _config_with_includes(includes: list[str]) -> str:
    """The real app config with only its `files.includes` replaced."""
    config = json.loads(APP_CONFIG.read_text(encoding="utf-8"))
    config["files"]["includes"] = includes
    return json.dumps(config)


def _scratch_repo(files: dict[str, str], staged: bool, config: str | None = None) -> Path:
    """A throwaway repo shaped like this one: app/ with the real config and biome."""
    repo = Path(tempfile.mkdtemp(prefix="commit_fmt_guard_"))
    _git(repo, "init", "-q")
    (repo / "app" / "node_modules" / ".bin").mkdir(parents=True)
    # The real config sets `vcs.useIgnoreFile`, which refuses to run without one here.
    (repo / "app" / ".gitignore").write_text("node_modules/\n", encoding="utf-8")
    if config is None:
        shutil.copyfile(APP_CONFIG, repo / "app" / "biome.json")
    else:
        (repo / "app" / "biome.json").write_text(config, encoding="utf-8")
    (repo / "app" / "node_modules" / ".bin" / "biome").symlink_to(BIOME.resolve())
    # Committed, so the config is not itself a changed file under judgement.
    _git(repo, "add", "-A")
    _git(repo, "-c", "user.name=t", "-c", "user.email=t@t", "commit", "-q", "-m", "base")
    for rel, text in files.items():
        path = repo / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
    if staged:
        _git(repo, "add", "-A")
    return repo


def _run_guard(repo: Path, message: str = "x") -> tuple[int, str]:
    payload = {"tool_name": "Bash", "cwd": str(repo),
               "tool_input": {"command": f"git -C {repo} commit -m {message}"}}
    r = subprocess.run([sys.executable, "-B", str(HERE / "commit_fmt_guard.py")],
                       input=json.dumps(payload), capture_output=True, text=True,
                       env={k: v for k, v in os.environ.items() if k != "CLAUDE_PROJECT_DIR"})
    return r.returncode, r.stderr


# (label, files, staged, config, expected exit, text the stderr must carry,
#  text the stderr must NOT carry)
BIOME_CASES = [
    ("a staged unformatted app TS file is DENIED and named",
     {"app/src/bad.ts": UNFORMATTED}, True, None, 2, "app/src/bad.ts", None),
    ("a staged formatted app TS file is allowed",
     {"app/src/good.ts": FORMATTED}, True, None, 0, "", None),
    # `git add x && git commit` stages nothing before this hook runs.
    ("an unstaged unformatted app TS file is DENIED too",
     {"app/src/bad.ts": UNFORMATTED}, False, None, 2, "app/src/bad.ts", None),
    ("only the dirty file is named, not its clean neighbour",
     {"app/src/bad.ts": UNFORMATTED, "app/src/good.ts": FORMATTED}, True, None, 2,
     "biome-dirty (changed files):\n  app/src/bad.ts\n", None),
    # Allow-on-unknown: no parsed format diff means no denial, and says why.
    ("a file biome cannot parse is allowed with the reason shown",
     {"app/src/broken.ts": UNPARSEABLE}, True, None, 0,
     "could not determine biome format state", None),
    ("a directory with no biome config is named as unchecked, not judged",
     {"mobile/scripts/x.ts": UNFORMATTED}, True, None, 0,
     "mobile/ declares no biome config", None),
    ("a TS file outside the config's includes is not judged",
     {"app/scripts/x.ts": UNFORMATTED}, True, None, 0, "",
     "could not determine biome"),
    # THE CONFIG DECIDES, as it does for CI's `biome format .`: a non-TS file the
    # includes admit is judged. A suffix list in the guard would pass this file
    # while CI fails it.
    ("a JS file the config includes is judged, like `biome format .` judges it",
     {"app/src/bad.js": UNFORMATTED}, True,
     "js-included", 2, "app/src/bad.js", None),
    # A file type biome does not format, under an includes that admits it, is
    # skipped rather than reported as a failure to determine.
    ("an unformattable type the includes admit is skipped, not a failure",
     {"app/src/notes.txt": "x\n"}, True,
     "all-included", 0, "", "could not determine biome"),
]

CONFIGS = {
    "js-included": lambda: _config_with_includes(["src/**/*.js"]),
    "all-included": lambda: _config_with_includes(["src/**"]),
}


def biome_arm() -> tuple[list[str], int, str | None]:
    if not BIOME.exists() or not APP_CONFIG.exists():
        return [], 0, f"{BIOME} or {APP_CONFIG} absent; run `pnpm install` in app/"
    failures = []
    for label, files, staged, config, want_code, want_text, not_text in BIOME_CASES:
        repo = _scratch_repo(files, staged, CONFIGS[config]() if config else None)
        try:
            code, err = _run_guard(repo)
        finally:
            shutil.rmtree(repo, ignore_errors=True)
        ok = (code == want_code and want_text in err
              and (not_text is None or not_text not in err))
        print(f"{'ok  ' if ok else 'FAIL'}  [{want_code}] BIOME: {label}")
        if not ok:
            failures.append(f"BIOME ARM: {label}: exit={code} stderr={err.strip()[:400]!r}")
    # The whole hook, not only `_is_commit`: a multi-line message reaches the
    # format check and is denied on a dirty tree.
    multiline = [
        ("a multi-line -m message is DENIED on a dirty tree", '"subject\n\nbody"'),
        ("a heredoc message is DENIED on a dirty tree",
         "\"$(cat <<'EOF'\nsubject\n\ndon't\nEOF\n)\""),
    ]
    for label, message in multiline:
        repo = _scratch_repo({"app/src/bad.ts": UNFORMATTED}, True)
        try:
            code, err = _run_guard(repo, message)
        finally:
            shutil.rmtree(repo, ignore_errors=True)
        ok = code == 2 and "app/src/bad.ts" in err
        print(f"{'ok  ' if ok else 'FAIL'}  [2] BIOME: {label}")
        if not ok:
            failures.append(f"BIOME ARM: {label}: exit={code} stderr={err.strip()[:400]!r}")
    return failures, len(BIOME_CASES) + len(multiline), None


MUST_MATCH = [
    "git commit -m 'x'",
    "git commit",
    'git add -A && git commit -m "wip"',
    "GIT_AUTHOR_NAME=x git commit -m 'y'",
    "git -C /repo commit -m 'z'",
    "/usr/bin/git commit --amend",
    "cd /tmp; git commit -m 'a'",
    "git status\ngit commit -m 'x'",             # (QA) newline separates commands
    "cargo fmt --check\ngit commit -m x",        # (QA) commit is not the first line
    "env GIT_AUTHOR_NAME=x git commit -m 'y'",   # (QA) env wrapper, not a bare assignment
    "xargs git commit",                          # (QA) wrapper
    "command git commit",                        # (QA) wrapper
    "nohup git commit",                          # (QA) wrapper
    "time git commit",                           # (QA) wrapper
    "(git commit)",                              # (QA) subshell grouping
    "{ git commit; }",                           # (QA) brace grouping
    "git commit &",                              # (QA) backgrounded
    'git commit -m "fix: a && b"',               # separator inside the MESSAGE, still a commit
    # A message spanning lines leaves the first line's quote open, so a lexer
    # reading one line at a time never sees the commit.
    'git commit -m "feat(x): subject\n\nbody line"',
    "git commit -m 'subject\nbody'",
    "git add -A && git commit -m \"subject\nbody\"",
    "git -C /repo commit -m \"$(cat <<'EOF'\nfeat(x): subject\n\nbody\nEOF\n)\"",
    # The apostrophe inside the heredoc cannot be read by either lexer alone.
    "git commit -m \"$(cat <<'EOF'\nsubject\n\ndon't stop\nEOF\n)\"",
    "git commit -F - <<'EOF'\nsubject\n\nit's the body\nEOF",
    # A later apostrophe leaves the whole text unlexable and the commit's own
    # line unbalanced, so no lexer reads it; its raw text still names a commit.
    'git commit -m "subject\nbody"\necho don\'t',
    "git \\\n  commit -m x",                     # line continuation splits the words
    "cat <<EOF\ndon't\nEOF\ngit commit -m 'x'",  # unbalanced line BEFORE the commit
    # Punctuation runs into the newline (`;\n` lexes as one token), and the
    # multi-line message leaves only the whole-text pass to see the commit.
    'git status;\ngit commit -m "subject\nbody"',
    'git status &&\ngit commit -m "subject\nbody"',
    # A bare newline is the only separator, and the multi-line message leaves
    # only the whole-text pass to see the commit.
    'echo hi\ngit commit -m "a\nb"',
    'cd /repo\ngit commit -m "subject\n\nbody"',
    # A trailing comment must end at its newline, not swallow it.
    'echo x # c\ngit commit -m "a\nb"',
    '# stage first\ngit add -A\ngit commit -m "a\nb"',
    # A quote character inside a comment must not pair with a later one.
    'echo x # it\'s\ngit commit -m "a\nb" # it\'s',
    # A `#` in mid-word is not a comment in a shell.
    'echo a#b\ngit commit -m "a\nb"',
]

MUST_NOT_MATCH = [
    "git status",
    "git log --oneline -5",
    'echo "git commit"',
    "git diff --stat",
    'git commit-tree -m "x"',
    "rg -n 'git commit' docs/",
    "printf 'run git commit next'",
    "",
    "cargo nextest run -p hylla-cli",
    "rg -n 'git status; git commit' docs/",      # (QA) separator INSIDE quotes
    'echo "a && git commit"',                    # (QA) same family
    "git log | rg 'fix; git commit'",            # (QA) same family
    # Multi-line text that is QUOTED is a mention, whichever line it starts on.
    "rg -n 'first line\nsecond: git commit-tree' docs/",
    'echo "one\ntwo git status"',
    # A commit named only inside a comment is a mention, on any line.
    "ls # x; git commit",
    "ls # x && git commit -m y\ngit status",
    '# git commit -m "a\n# b"\ngit status',
    "echo hi # git commit",
    # A quoted `#` is text, so the quoted separator after it stays text too.
    'echo "a # b\ngit commit"',
    "rg -n '# x; git commit' docs/",
]


def main() -> int:
    failures: list[str] = []
    for command in MUST_MATCH:
        if not _is_commit(command):
            failures.append(f"FALSE NEGATIVE (unformatted bytes would land): {command!r}")
    for command in MUST_NOT_MATCH:
        if _is_commit(command):
            failures.append(f"FALSE POSITIVE (would hard-stop committing): {command!r}")

    biome_failures, biome_total, skipped = biome_arm()
    failures += biome_failures
    total = len(MUST_MATCH) + len(MUST_NOT_MATCH) + biome_total
    if skipped:
        # A skipped tier is named, never folded into a pass.
        print(f"SKIPPED TIER: biome arm — {skipped}")
    if failures:
        for line in failures:
            print(line)
        print(f"FAIL {len(failures)}/{total}")
        return 1
    print(f"PASS {total}/{total}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
