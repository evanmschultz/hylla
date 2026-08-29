"""Regenerate every QA twin's graded contract from its target's CURRENT record.

A twin authored at mint time and never refreshed grades the plan as it was, not as it is. Sol
measured this: after two rounds of correction, four twins still graded a compile-red plan that
QA had already rejected. The twin is the instrument; an instrument frozen against a superseded
contract reports on nothing.
"""
import json
import pathlib
import sys

D = pathlib.Path(sys.argv[1] if len(sys.argv) > 1
                 else "docs/cascades/14-2026-08-28-temporal-proof")

PROOF = ("Re-derive the target's claims against real bytes. Every cited path, symbol and line "
         "must resolve; every acceptance clause must be traceable to something that actually "
         "runs. Line numbers in the record are HINTS to re-derive, never facts. Use rg -n, never "
         "rg -r — the latter consumes the next token as a REPLACEMENT string and has produced "
         "three false findings.")
FALS = ("Attack to REFUTE. Hunt: an acceptance clause no test can fail; a vacuous shape "
        "(declared-value readback, substring containment, or an expectation derived from the "
        "value under test); a prescribed mutation that never reaches the assertion it grades; a "
        "clause describing an outcome no test can observe; a fabricated path or symbol; "
        "acceptance clauses no SINGLE observable serves, which is two droplets wearing one id; "
        "acceptance an INERT change satisfies; a droplet that cannot build and lint clean alone; "
        "a crate whose acceptance names an unreachable surface. Re-derive the measured counts and "
        "REPORT them, but never refute on a count alone.")

recs = {json.loads(p.read_text())["id"]: p for p in D.glob("*.json")}
refreshed = stale = 0
for nid, path in sorted(recs.items()):
    r = json.loads(path.read_text())
    if not (r.get("kind") or "").startswith("qa"):
        continue
    tgt_path = recs.get(r.get("target_id"))
    if not tgt_path:
        continue
    t = json.loads(tgt_path.read_text())
    want_acc = t.get("acceptance") or ["(target declared none - that is itself a finding)"]
    base = PROOF if r["lens"] == "proof" else FALS
    want_obj = f"{base} TARGET OBJECTIVE: {t['objective']}"
    if r.get("acceptance") == want_acc and r.get("objective", "").endswith(t["objective"]):
        continue
    # A twin that already RAN graded the old contract; its verdict is now historical, and the
    # replacement rerun is what regrades. Never silently rewrite a recorded verdict's basis.
    if (r.get("outcome") or {}).get("verdict"):
        stale += 1
        print(f"  STALE-BUT-RUN (needs a rerun twin, not a rewrite): {nid}")
        continue
    r["acceptance"] = want_acc
    r["objective"] = want_obj
    path.write_text(json.dumps(r, indent=2) + "\n")
    refreshed += 1

print(f"refreshed {refreshed} unrun twins; {stale} already-run twins left untouched")
