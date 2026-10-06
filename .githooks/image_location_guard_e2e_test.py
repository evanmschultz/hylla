#!/usr/bin/env python3
"""Drives the real `.githooks/pre-commit` with real `git commit`s in throwaway repositories.

The unit falsifier locks `classify`. This locks the WIRING around it — the hook calling the check,
staged-file discovery, the citation search over the index, and the EXIT CODE, which is the only
thing git reads. A check whose predicate is right and whose exit code is wrong refuses nothing.
"""

from __future__ import annotations

import os
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent

# A PNG signature and some filler. Content is irrelevant to an extension-keyed
# check, but a real signature keeps git from calling the blob text.
PNG = bytes.fromhex("89504e470d0a1a0a") + b"\x00" * 32

# A hook inherits git's own GIT_* variables; a scratch repository must not.
ENV = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}


def git(repo: Path, *args: str) -> subprocess.CompletedProcess:
    return subprocess.run(["git", *args], cwd=repo, capture_output=True, text=True, env=ENV)


def must(repo: Path, *args: str) -> None:
    r = git(repo, *args)
    if r.returncode:
        raise RuntimeError(f"git {' '.join(args)}: {r.stderr.strip()}")


def case(files: dict[str, bytes | str], extra: tuple[str, ...] = ()) -> tuple[int, str]:
    with tempfile.TemporaryDirectory() as tmp:
        repo = Path(tmp)
        must(repo, "init", "-q", "-b", "main")
        must(repo, "config", "init.defaultBranch", "main")
        must(repo, "config", "user.email", "probe@example.invalid")
        must(repo, "config", "user.name", "probe")
        (repo / "seed.txt").write_text("seed\n")
        must(repo, "add", "seed.txt")
        must(repo, "commit", "-qm", "seed")
        # Off the default branch, which the hook refuses before any check runs.
        must(repo, "checkout", "-q", "-b", "work")
        must(repo, "config", "core.hooksPath", str(HERE))
        for rel, content in files.items():
            target = repo / rel
            target.parent.mkdir(parents=True, exist_ok=True)
            if isinstance(content, bytes):
                target.write_bytes(content)
            else:
                target.write_text(content)
            must(repo, "add", rel)
        r = git(repo, "commit", "-q", "-m", "x", *extra)
        return r.returncode, r.stderr


ALLOWED, REFUSED = "allowed", "refused"

CASES: list[tuple[str, dict[str, bytes | str], tuple[str, ...], str]] = [
    ("repo-root screenshot", {"graph-dark.png": PNG}, (), REFUSED),
    ("shipped app icon", {"app/src-tauri/icons/128x128.png": PNG}, (), ALLOWED),
    ("docs image nobody cites", {"docs/evidence/X/shot.png": PNG}, (), REFUSED),
    (
        "docs image cited by a staged report",
        {
            "docs/evidence/X/shot.png": PNG,
            "docs/evidence/X/REPORT.md": "See shot.png for leg 1.\n",
        },
        (),
        ALLOWED,
    ),
    ("playwright canonical-run capture", {"app/.hylla/fe3b-evidence/pan.png": PNG}, (), REFUSED),
    ("no image in the commit", {"src/main.rs": "fn main() {}\n"}, (), ALLOWED),
    # The control: git's own escape skips the hook, so the refusals above were the hook's.
    ("repo-root screenshot under --no-verify (control)", {"graph-dark.png": PNG},
     ("--no-verify",), ALLOWED),
]


def main() -> int:
    failures: list[str] = []
    for name, files, extra, expect in CASES:
        code, err = case(files, extra)
        got = ALLOWED if code == 0 else REFUSED
        ok = got == expect and (expect == ALLOWED or "DENIED" in err)
        print(f"{'ok  ' if ok else 'FAIL'} {name}: expected {expect}, got {got} (exit {code})")
        for line in err.strip().splitlines():
            print(f"       | {line}")
        if not ok:
            failures.append(name)
    print(f"{'FAIL' if failures else 'PASS'} {len(CASES) - len(failures)}/{len(CASES)}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
