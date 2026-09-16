"""SUPERSEDED: proto/project.board reports every cascade's frontier through advance.classify.

Whole-repo cascade census: what is live, what is wedged, what is finished.

The question this answers is "did earlier work get lost while attention moved elsewhere". Records
are the state authority (state never lives in prose), so the answer must be derived from them
rather than from any doc.

READY means: not terminal, and every blocker is complete. That is the set an orchestrator could
dispatch right now. WEDGED means: not terminal, but at least one blocker is itself terminal-failed,
so it can never start without a supersede.
"""

import collections
import json
import os
import sys

BASE = sys.argv[1] if len(sys.argv) > 1 else "docs/cascades"

rows = []
for d in sorted(os.listdir(BASE)):
    p = os.path.join(BASE, d)
    if not os.path.isdir(p):
        continue
    recs = {}
    for f in os.listdir(p):
        if f.endswith(".json"):
            try:
                n = json.load(open(os.path.join(p, f)))
                recs[n["id"]] = n
            except Exception:
                pass
    if not recs:
        continue
    st = collections.Counter(n.get("status") for n in recs.values())
    ready = wedged = 0
    for nid, n in recs.items():
        if n.get("status") in ("complete", "failed"):
            continue
        blockers = n.get("blocked_by") or []
        dead = [b for b in blockers if recs.get(b, {}).get("status") == "failed"]
        if dead:
            wedged += 1
        elif all(recs.get(b, {}).get("status") == "complete" for b in blockers):
            ready += 1
    total = len(recs)
    done = st.get("complete", 0)
    rows.append((d, total, done, st.get("failed", 0), ready, wedged,
                 round(100 * done / total) if total else 0))

print(f"{'cascade':36} {'nodes':>5} {'done':>5} {'fail':>5} {'READY':>6} {'wedged':>7} {'%':>4}")
print("-" * 76)
for r in rows:
    print(f"{r[0][:36]:36} {r[1]:5} {r[2]:5} {r[3]:5} {r[4]:6} {r[5]:7} {r[6]:3}%")

t = [sum(x[i] for x in rows) for i in range(1, 6)]
print("-" * 76)
print(f"{'TOTAL ' + str(len(rows)) + ' cascades':36} {t[0]:5} {t[1]:5} {t[2]:5} {t[3]:6} {t[4]:7}")
print(f"\nREADY = dispatchable right now. WEDGED = blocked by a terminal node; needs supersede.")
