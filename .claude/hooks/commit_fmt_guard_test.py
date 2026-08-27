#!/usr/bin/env python3
"""Command-recognition tests for the commit fmt guard.

These lock the DISCRIMINATION of `_is_commit`. The two failure directions cost
differently and the labels say which is which: a FALSE POSITIVE hard-stops the
only actor permitted to commit, a FALSE NEGATIVE lets unformatted bytes into
history. Cases marked (QA) were supplied by an adversarial review that refuted
an earlier version of this guard; they are the ones that actually broke it.
"""

from __future__ import annotations

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))

from commit_fmt_guard import _is_commit  # noqa: E402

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
]


def main() -> int:
    failures: list[str] = []
    for command in MUST_MATCH:
        if not _is_commit(command):
            failures.append(f"FALSE NEGATIVE (unformatted bytes would land): {command!r}")
    for command in MUST_NOT_MATCH:
        if _is_commit(command):
            failures.append(f"FALSE POSITIVE (would hard-stop committing): {command!r}")

    total = len(MUST_MATCH) + len(MUST_NOT_MATCH)
    if failures:
        for line in failures:
            print(line)
        print(f"FAIL {len(failures)}/{total}")
        return 1
    print(f"PASS {total}/{total}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
