"""ORPHANED, NOT SUPERSEDED: no check_nodes rule covers a kind=plan node behind the seal — rule_build_is_behind_the_seal reads kind=build only, so retiring this file drops the coverage.

Is any kind=plan node transitively ordered BEHIND the seal?

DL-212 requires planning to COMPLETE before the seal, so a planner behind the barrier can never
run — it is the defect that capped AP-M in cascade 40, found there by a LENS and not by the
checker. check_nodes has no rule for it, so a GREEN tree can still carry it.
"""

import json
import pathlib
import sys

d = pathlib.Path(sys.argv[1])
seal = sys.argv[2]

recs = {}
for f in sorted(d.glob("*.json")):
    # A dot-prefixed file is not a record: the supervisor writes `.supervise-status.json` beside
    # the tree, and reading it died on a missing `id` — a crashing instrument the seal can't pass.
    if f.name.startswith("."):
        continue
    n = json.loads(f.read_text())
    recs[n["id"]] = n


def reaches(start, target, seen=None):
    """Does `start` transitively depend on `target` through blocked_by?"""
    if seen is None:
        seen = set()
    if start in seen:
        return False
    seen.add(start)
    for b in recs.get(start, {}).get("blocked_by") or []:
        if b == target or reaches(b, target, seen):
            return True
    return False


bad = []
for nid, n in sorted(recs.items()):
    if n.get("kind") != "plan":
        continue
    if reaches(nid, seal):
        chain = [b for b in (n.get("blocked_by") or []) if reaches(nid, seal)]
        bad.append((nid, chain))

if bad:
    print(f"DEFECT — {len(bad)} planner(s) ordered BEHIND {seal}:")
    for nid, chain in bad:
        print(f"  {nid}  (via {', '.join(chain)})")
    print("\nDL-212: planning COMPLETES before the seal. A planner behind it can never run.")
    sys.exit(1)

print(f"OK — no kind=plan node is transitively behind {seal}")
