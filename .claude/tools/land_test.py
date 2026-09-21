"""The subject guard must refuse exactly what the commit rules refuse."""

import subprocess
import sys
from pathlib import Path

TOOL = Path(__file__).with_name("land.py")
sys.path.insert(0, str(TOOL.parent))

from land import subject_problem  # noqa: E402

REFUSED = [
    ("Feat(x): capitalised type", "not a conventional type"),
    ("banana(x): unknown type", "not a conventional type"),
    ("feat(graph): ends with a period.", "period"),
    ("feat(graph):", "no message"),
    ("feat(graph): " + "x" * 80, "over"),
    ("feat(graph): two\nlines", "one line"),
]

ALLOWED = [
    "feat(graph): labels keep the name that identifies the node",
    "fix(ingest): re-ingest keeps summaries nothing changed under",
    "chore(deps): bage v0.9.2 and the handshake fields it added",
    "test(e2e): the seeded corpus carries declared concept groups",
    "docs(decisions): spawned-agent defaults and no parallelism caps",
]


def main() -> int:
    failures = []
    for subject, expect in REFUSED:
        got = subject_problem(subject)
        if got is None:
            failures.append(f"should REFUSE {subject!r}")
        elif expect not in got:
            failures.append(f"{subject!r} refused for the wrong reason: {got}")
    for subject in ALLOWED:
        got = subject_problem(subject)
        if got is not None:
            failures.append(f"should ALLOW {subject!r} — got {got}")

    # The tool must never PASS --no-verify; the hooks are the point. Match the
    # quoted argument form, not the bare word — the docstring says the word
    # while promising the opposite, and a substring match cannot tell them
    # apart.
    if '"--no-verify"' in TOOL.read_text() or "'--no-verify'" in TOOL.read_text():
        failures.append("land.py passes --no-verify as an argument")

    for line in failures:
        print(line)
    print(f"land: {len(failures)} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
