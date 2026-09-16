"""SUPERSEDED: check_nodes.rule_existing_anchor_resolves owns the anchor re-derivation.

Re-derive every context_block anchor in a cascade against real bytes.

A planner's `anchor_state: existing` is a CLAIM (methodology §11.1b). Line numbers drift, so the
check is: does anchor_text occur in the named file at all, and is the recorded line still right?
A hit at a different line is a DRIFT to re-anchor, not a failure; no hit at all is a false claim.
"""

import json
import pathlib
import sys

d = pathlib.Path(sys.argv[1])
bad = drift = ok = 0

for f in sorted(d.glob("*.json")):
    n = json.loads(f.read_text())
    for cb in n.get("context_blocks") or []:
        state = cb.get("anchor_state")
        ref = cb.get("ref") or ""
        text = (cb.get("anchor_text") or "").strip()
        if state != "existing" or not text:
            continue
        path, _, lineno = ref.rpartition(":")
        p = pathlib.Path(path)
        if not p.exists():
            print(f"MISSING FILE {n['id']:10} {ref}")
            bad += 1
            continue
        lines = p.read_text(errors="replace").splitlines()
        hits = [i + 1 for i, ln in enumerate(lines) if text in ln]
        if not hits:
            print(f"NO MATCH     {n['id']:10} {ref}\n     want: {text[:100]!r}")
            bad += 1
        elif lineno.isdigit() and int(lineno) in hits:
            ok += 1
        else:
            print(f"DRIFT        {n['id']:10} {ref} -> found at {hits[:4]}")
            drift += 1

print(f"\nanchors: {ok} exact, {drift} drifted, {bad} unresolvable")
sys.exit(1 if bad else 0)
