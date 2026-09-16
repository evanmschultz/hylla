#!/usr/bin/env python3
"""Lock what `sol_record.py` writes into `outcome.evidence`.

WHY THIS EXISTS: this script was one production source of the addresses measured in this tree.
It appended `--evidence <path>` as an evidence ELEMENT and then created that path's target AFTER
the node write, so any failure in between left a record addressing a file that never appeared.
The verdict text rides `--evidence-file` and is inlined; the capture is named in a SENTENCE
carrying its byte count and sha256, which cannot dangle — a reclaimed capture still leaves a
record saying what the stream was and what it hashed to.

    python3 -B .claude/skills/cascade/sol_record_test.py
"""

from __future__ import annotations

import hashlib
import json
import pathlib
import shutil
import subprocess
import sys

HERE = pathlib.Path(__file__).parent
SOL = HERE / "sol_record.py"
SCRATCH = HERE / ".sol_record_scratch"
VERDICT = "VERDICT: SUPPORTED\nre-derived every cited line"

SEED = {
    "id": "X-plan-qa-falsification", "cascade": "x", "parent": None,
    "structural_type": "droplet", "kind": "qa-falsification", "lens": "sol",
    "title": "fixture", "objective": "fixture", "status": "in_progress", "risky": False,
    "blocked_by": [], "paths": [], "crates": [], "acceptance": [], "context_blocks": [],
    "sizing": {"prod_symbols": 0, "prod_loc": 0, "test_loc": 0, "prod_files": 0},
    "validation_plan": [], "unknowns": [], "seams": [], "require_children_complete": False,
    "target_id": "X", "qa_phase": "plan", "comments": [], "outcome": None,
}


def fresh() -> pathlib.Path:
    if SCRATCH.exists():
        shutil.rmtree(SCRATCH)
    (SCRATCH / "casc").mkdir(parents=True)
    (SCRATCH / "casc" / f"{SEED['id']}.json").write_text(json.dumps(SEED, indent=2) + "\n")
    cap = SCRATCH / "o_X.jsonl"
    cap.write_text(json.dumps({"type": "item.completed", "item": {"text": VERDICT}}) + "\n")
    return cap


def run(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run([sys.executable, "-B", str(SOL), *args],
                          capture_output=True, text=True)


def main() -> int:
    graded: list[bool] = []
    failures: list[str] = []

    def check(ok: bool, why: str) -> None:
        graded.append(ok)
        if not ok:
            failures.append(why)

    cap = fresh()
    base = ["--dir", str(SCRATCH / "casc"), "--id", SEED["id"], "--jsonl", str(cap)]

    r = run(*base, "--evidence", "docs/evidence/X.txt", "--dry-run")
    check(r.returncode != 0, "FALSE NEGATIVE: --evidence still accepted")
    # POSITIVE CONTROL ON THE ORACLE: any non-zero exit satisfies the arm above, including one
    # from an unrelated failure. Reading the message proves WHICH refusal spoke.
    check("--evidence is gone" in r.stderr, f"refusal came from elsewhere: {r.stderr!r}")

    fresh()
    r = run(*base)
    rec = json.loads((SCRATCH / "casc" / f"{SEED['id']}.json").read_text())
    ev = (rec.get("outcome") or {}).get("evidence") or []
    digest = hashlib.sha256(cap.read_bytes()).hexdigest()
    check(r.returncode == 0 and rec.get("status") == "complete",
          f"landing failed: {r.stdout!r} {r.stderr!r}")
    check(VERDICT in ev, f"the verdict text is not on the node: {ev!r}")
    check(any(digest in e and f"{len(cap.read_bytes())} bytes" in e for e in ev),
          f"no element names the capture with its sha256 and byte count: {ev!r}")
    # The defect itself: no element may BE an address.
    check(not any(e.strip().startswith("docs/evidence/") and len(e.split()) < 5 for e in ev),
          f"an evidence element is still a bare path: {ev!r}")

    shutil.rmtree(SCRATCH, ignore_errors=True)
    if failures:
        for line in failures:
            print(line)
        print(f"FAIL {len(failures)}/{len(graded)}")
        return 1
    print(f"PASS {sum(graded)}/{len(graded)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
