#!/usr/bin/env python3
"""Land a headless Sol verdict on its own node without a human or model in the write path.

Sol runs read-only by design: it grades a tree it must not be able to edit. That leaves its
verdict stranded in a JSONL, and an orchestrator who retypes it becomes a stenographer whose
context absorbs every finding. This closes that gap mechanically — the verdict text is copied,
never paraphrased, so there is no step where a summary can drift from what the lens said.

Fails loud and writes nothing on: an empty capture (the DL-209 zero-exit trap), a provider-flagged
run, or a verdict line that does not parse. A run that produced no verdict must not silently
become a PASS.
"""

import argparse
import datetime
import json
import pathlib
import re
import subprocess
import sys
from typing import NoReturn

NODE = pathlib.Path(__file__).with_name("node.py")
SEALING = re.compile(r"^\s*VERDICT:\s*(PASS|SUPPORTED|SEALED)\b", re.I)
REFUTING = re.compile(r"^\s*VERDICT:\s*(REFUTED|FAIL(?:ED)?)\b", re.I)


def die(msg) -> NoReturn:
    print(f"sol_record: {msg}", file=sys.stderr)
    raise SystemExit(2)


def last_agent_message(path):
    """The findings live in the LAST agent_message; earlier ones narrate the plan."""
    texts = []
    flagged = False
    for line in path.read_text().splitlines():
        if not line.strip():
            continue
        try:
            ev = json.loads(line)
        except json.JSONDecodeError:
            continue
        if ev.get("type") == "error":
            flagged = True
        item = ev.get("item") or {}
        if ev.get("type") == "item.completed" and "text" in item:
            texts.append(item["text"])
    if flagged:
        die(f"{path.name}: capture carries a .type==error event — a provider-flagged run LOOKS "
            f"successful and its last message is a preamble, not a verdict. Re-run before recording.")
    if not texts:
        die(f"{path.name}: no agent_message in capture. A zero-exit empty JSONL is a FAILED run, "
            f"never a pass (DL-209).")
    return texts[-1]


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dir", required=True, help="cascade directory")
    ap.add_argument("--id", required=True, help="the QA twin node id this verdict belongs to")
    ap.add_argument("--jsonl", required=True, type=pathlib.Path)
    ap.add_argument("--evidence", help="repo-relative path to promote the verdict text to")
    ap.add_argument("--dry-run", action="store_true")
    a = ap.parse_args()

    if not a.jsonl.exists():
        die(f"{a.jsonl}: no capture")
    verdict_text = last_agent_message(a.jsonl)
    head = verdict_text.strip().splitlines()[0] if verdict_text.strip() else ""

    if REFUTING.match(head):
        verdict, status = "refuted", "failed"
    elif SEALING.match(head):
        verdict, status = "supported", "complete"
    else:
        die(f"first line does not carry a VERDICT token, so the outcome is undetermined and "
            f"nothing is written. Got: {head[:120]!r}")

    evidence = [head[:400]]
    if a.evidence:
        dest = pathlib.Path(a.evidence)
        if not a.dry_run:
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.write_text(verdict_text)
        evidence.insert(0, a.evidence)
    evidence.append(f"raw capture retained outside the repo at {a.jsonl}")

    cmd = [sys.executable, "-B", str(NODE), "outcome", a.dir, "--id", a.id,
           "--verdict", verdict, "--status", status,
           "--ts", datetime.datetime.now(datetime.UTC).strftime("%Y-%m-%dT%H:%M:%SZ")]
    for e in evidence:
        cmd += ["--evidence", e]

    if a.dry_run:
        print("DRY RUN " + " ".join(cmd))
        return
    r = subprocess.run(cmd, capture_output=True, text=True)
    print((r.stdout or r.stderr).strip())
    if r.returncode != 0:
        raise SystemExit(r.returncode)
    print(f"sol_record: {a.id} -> {verdict}/{status}")


main()
