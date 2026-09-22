#!/usr/bin/env python3
"""Drives the real hook process over stdin against throwaway git repositories.

The unit falsifier locks `classify`. This locks the WIRING around it — the
payload shape, staged-file discovery, the citation search over the index, and
the process EXIT CODE, which is the only thing the harness reads. A guard whose
predicate is right and whose exit code is wrong refuses nothing.
"""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
from pathlib import Path

HOOK = Path(__file__).with_name("image_location_guard.py")

# A PNG signature and some filler. Content is irrelevant to an extension-keyed
# guard, but a real signature keeps git from calling the blob text.
PNG = bytes.fromhex("89504e470d0a1a0a") + b"\x00" * 32


def git(repo: Path, *args: str) -> None:
    subprocess.run(["git", *args], cwd=repo, check=True, capture_output=True)


def run_hook(repo: Path) -> tuple[int, str]:
    payload = json.dumps(
        {"tool_name": "Bash", "tool_input": {"command": "git commit -m 'x'"}, "cwd": str(repo)}
    )
    proc = subprocess.run(
        [sys.executable, "-B", str(HOOK)], input=payload, capture_output=True, text=True
    )
    return proc.returncode, proc.stderr


def case(files: dict[str, bytes | str], expect: int) -> tuple[bool, int, str]:
    with tempfile.TemporaryDirectory() as tmp:
        repo = Path(tmp)
        git(repo, "init", "-q")
        git(repo, "config", "user.email", "probe@example.invalid")
        git(repo, "config", "user.name", "probe")
        (repo / "seed.txt").write_text("seed\n")
        git(repo, "add", "seed.txt")
        git(repo, "commit", "-qm", "seed")
        for rel, content in files.items():
            target = repo / rel
            target.parent.mkdir(parents=True, exist_ok=True)
            if isinstance(content, bytes):
                target.write_bytes(content)
            else:
                target.write_text(content)
            git(repo, "add", rel)
        code, err = run_hook(repo)
        return code == expect, code, err


ALLOWED, REFUSED = 0, 2

CASES: list[tuple[str, dict[str, bytes | str], int]] = [
    ("repo-root screenshot", {"graph-dark.png": PNG}, REFUSED),
    ("shipped app icon", {"app/src-tauri/icons/128x128.png": PNG}, ALLOWED),
    ("docs image nobody cites", {"docs/evidence/X/shot.png": PNG}, REFUSED),
    (
        "docs image cited by a staged report",
        {
            "docs/evidence/X/shot.png": PNG,
            "docs/evidence/X/REPORT.md": "See shot.png for leg 1.\n",
        },
        ALLOWED,
    ),
    ("playwright canonical-run capture", {"app/.hylla/fe3b-evidence/pan.png": PNG}, REFUSED),
    ("no image in the commit", {"src/main.rs": "fn main() {}\n"}, ALLOWED),
]


def main() -> int:
    failures: list[str] = []
    for name, files, expect in CASES:
        ok, code, err = case(files, expect)
        print(f"{'ok  ' if ok else 'FAIL'} {name}: expected {expect}, got {code}")
        for line in err.strip().splitlines():
            print(f"       | {line}")
        if not ok:
            failures.append(name)
    print(f"{'FAIL' if failures else 'PASS'} {len(CASES) - len(failures)}/{len(CASES)}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
