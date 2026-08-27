#!/usr/bin/env python3
"""Command-recognition tests for the commit fmt guard.

These lock the DISCRIMINATION of `_is_commit`: a false positive blocks every
commit whose message mentions git, and a false negative lets unformatted bytes
into history. Each case names which of the two it guards against.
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
]

# Every one of these would block real work if it matched. The third is the
# defect this file was written after finding: joining tokens back together
# after a split turns a quoted MESSAGE into a matching command.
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
]


def main() -> int:
    failures: list[str] = []
    for command in MUST_MATCH:
        if not _is_commit(command):
            failures.append(f"FALSE NEGATIVE (unformatted bytes would land): {command!r}")
    for command in MUST_NOT_MATCH:
        if _is_commit(command):
            failures.append(f"FALSE POSITIVE (would block real work): {command!r}")

    if failures:
        for line in failures:
            print(line)
        print(f"FAIL {len(failures)}/{len(MUST_MATCH) + len(MUST_NOT_MATCH)}")
        return 1
    print(f"PASS {len(MUST_MATCH) + len(MUST_NOT_MATCH)}/{len(MUST_MATCH) + len(MUST_NOT_MATCH)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
