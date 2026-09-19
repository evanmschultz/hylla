#!/usr/bin/env python3
"""Lock the prose guard on `node.py`'s record writers.

WHY THIS EXISTS: record bodies quoting code used to reach `node.py` through a
shell argument. Unescaped backticks there are COMMAND SUBSTITUTION — bash runs
them and splices stdout in with exit 0 and no diagnostic, so the record loses
the very name it was written to preserve and the writer reports OK, having
stored exactly what bash handed over. Measured: one node's evidence read
"gave RED ' is dotted" with the name eaten.

The guard refuses an inline value carrying a backtick pair and offers a `-file`
form that never traverses that layer. Both directions cost: a FALSE POSITIVE
blocks ordinary prose, a FALSE NEGATIVE lets a silently-gutted record through.
"""

from __future__ import annotations

import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).parent
NODE = HERE / "node.py"
SCRATCH = HERE / ".node_guard_scratch"

# Built, never literal: a backtick in this file's own source would be one more
# thing for a shell to eat if these cases are ever pasted into a command.
TICK = chr(96)
TICKED = f"names {TICK}hylla.ingest.fabricated{TICK} literally"

POINTER = "docs/evidence/TR_R1_SOL_TR_INDEX.txt"
MENTIONS = (f"Raw capture {POINTER}, 4765 bytes, sha256 9f2c. VERDICT: SUPPORTED -- "
            "the lens re-derived every cited line.")
# The gate dir sits under the declared scratch root; any outside-repo dir stands in when undeclared.
_SCRATCH_ROOT = os.environ.get("CASCADE_SCRATCH_ROOT", "").strip() or tempfile.gettempdir()
SCRATCH_MENTION = (f"EXECUTED: CARGO_TARGET_DIR={os.path.join(_SCRATCH_ROOT, 'hylla-gate')} "
                   "cargo nextest run -p hylla-ingest -> PASS 3/3")

SEED = {
    "id": "GUARD", "cascade": "guard", "parent": None,
    "structural_type": "droplet", "kind": "build", "lens": None,
    "title": "fixture", "objective": "fixture", "status": "in_progress",
    "risky": False, "blocked_by": [], "paths": [], "crates": [],
    "acceptance": [], "context_blocks": [],
    "sizing": {"prod_symbols": 0, "prod_loc": 0, "test_loc": 0, "prod_files": 0},
    "validation_plan": [], "unknowns": [], "seams": [],
    "require_children_complete": False, "target_id": None, "qa_phase": None,
    "comments": [], "outcome": None,
}


def fresh() -> pathlib.Path:
    if SCRATCH.exists():
        shutil.rmtree(SCRATCH)
    SCRATCH.mkdir(parents=True)
    (SCRATCH / "GUARD.json").write_text(json.dumps(SEED, indent=2) + "\n")
    return SCRATCH / "GUARD.json"


def run(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run([sys.executable, "-B", str(NODE), *args],
                          capture_output=True, text=True)


def record() -> dict:
    return json.loads((SCRATCH / "GUARD.json").read_text())


def main() -> int:
    graded: list[bool] = []
    failures: list[str] = []

    def check(ok: bool, why: str) -> None:
        """One graded arm. The population is counted AT the arm, so the printed total cannot
        outlive the set it summarises — a denominator written down separately is a claim the
        run stops re-deriving."""
        graded.append(ok)
        if not ok:
            failures.append(why)

    comment = ["comment", str(SCRATCH), "--id", "GUARD",
               "--author", "t", "--ts", "2026-01-01"]
    outcome = ["outcome", str(SCRATCH), "--id", "GUARD",
               "--verdict", "shipped", "--status", "complete", "--ts", "2026-01-01"]

    fresh()
    check(run(*comment, "--body", TICKED).returncode != 0,
          "FALSE NEGATIVE: backticked --body accepted")

    fresh()
    src = SCRATCH / "body.txt"
    src.write_text(TICKED, encoding="utf-8")
    r = run(*comment, "--body-file", str(src))
    stored = record()["comments"][-1]["body"] if record()["comments"] else None
    check(r.returncode == 0 and stored == TICKED,
          f"--body-file lost or refused prose: {stored!r}")

    fresh()
    check(run(*comment).returncode != 0,
          "FALSE NEGATIVE: missing body accepted (silent empty)")

    fresh()
    check(run(*comment, "--body", "x", "--body-file", str(src)).returncode != 0,
          "FALSE NEGATIVE: both body sources accepted (silent precedence)")

    fresh()
    check(run(*comment, "--body", "ordinary prose, no code spans").returncode == 0,
          "FALSE POSITIVE: plain inline body refused")

    # The evidence path shares the detector but not the code path.
    fresh()
    check(run(*outcome, "--evidence", TICKED).returncode != 0,
          "FALSE NEGATIVE: backticked --evidence accepted")

    fresh()
    src.write_text(TICKED, encoding="utf-8")  # `fresh` clears SCRATCH, src with it
    r = run(*outcome, "--evidence-file", str(src))
    got = (record().get("outcome") or {}).get("evidence") or []
    check(r.returncode == 0 and got == [TICKED],
          f"--evidence-file lost or refused prose: {got!r}")

    fresh()
    check(run(*outcome, "--evidence", "plain evidence line").returncode == 0,
          "FALSE POSITIVE: plain inline evidence refused")

    # POINTERS. An evidence element is the FINDING, never the ADDRESS of one. Measured over
    # 8965 records: 495 elements were a bare path and 175 of those pointed at nothing, 58 of
    # them under a `complete` verdict — a node reading as graded while carrying no finding.
    # Both directions cost here too, and the FALSE POSITIVE is the expensive one: 1609 real
    # entries quote a path inside a sentence and every one must still land.
    fresh()
    r = run(*outcome, "--evidence", POINTER)
    check(r.returncode != 0, "FALSE NEGATIVE: bare path accepted as --evidence")
    # POSITIVE CONTROL ON THE ORACLE ITSELF. `returncode != 0` is satisfied by any refusal in
    # this writer, so the arm above passes even when the pointer guard is absent and something
    # unrelated died. Reading the message back is what proves WHICH guard spoke, and that it
    # named the one-token fix an agent holding the path can act on.
    check("--evidence-file" in r.stderr and "PATH" in r.stderr,
          f"refusal did not come from the pointer guard: {r.stderr!r}")

    fresh()
    check(run(*outcome, "--evidence", f"capture: {POINTER}").returncode != 0,
          "FALSE NEGATIVE: `label: path` accepted as --evidence")

    fresh()
    check(run(*outcome, "--evidence", MENTIONS).returncode == 0,
          "FALSE POSITIVE: docs/evidence path inside a sentence refused")

    fresh()
    check(run(*outcome, "--evidence", SCRATCH_MENTION).returncode == 0,
          "FALSE POSITIVE: scratch path inside a command line refused")

    fresh()
    src.write_text(f"VERDICT: SUPPORTED\nre-derived every cited line at {POINTER}",
                   encoding="utf-8")
    r = run(*outcome, "--evidence-file", str(src))
    got = (record().get("outcome") or {}).get("evidence") or []
    check(r.returncode == 0 and got == [src.read_text()],
          f"--evidence-file stopped storing the bytes it reads: {got!r}")

    # THE THIRD ROUTE TO THE SAME FIELD. A route left unguarded re-creates what the other two
    # refuse, so the piped arm is tested rather than assumed.
    fresh()
    piped = subprocess.run([sys.executable, "-B", str(NODE), *outcome, "--evidence-stdin"],
                           input=POINTER, capture_output=True, text=True)
    check(piped.returncode != 0 and "PATH" in piped.stderr,
          f"FALSE NEGATIVE: bare path accepted through --evidence-stdin: {piped.stderr!r}")

    fresh()
    piped = subprocess.run([sys.executable, "-B", str(NODE), *outcome, "--evidence-stdin"],
                           input=MENTIONS, capture_output=True, text=True)
    check(piped.returncode == 0,
          f"FALSE POSITIVE: a real piped verdict refused: {piped.stderr!r}")

    # The inline arm of `prose` shares the detector, not the code path.
    fresh()
    check(run(*comment, "--body", POINTER).returncode != 0,
          "FALSE NEGATIVE: bare path accepted as --body")

    fresh()
    check(run(*comment, "--body", MENTIONS).returncode == 0,
          "FALSE POSITIVE: path inside a sentence refused as --body")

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
