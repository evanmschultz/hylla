"""SUPERSEDED: advance.classify's `builder` bucket owns this predicate, and gates it on the seal.

Which BUILD droplets could a builder be dispatched to right now?

READY = not terminal, every blocker complete. Filtered to `kind: build` because those are the ones
a builder takes; a ready plan node needs a planner and a ready QA node needs a lens.

A cascade whose seal is not complete is reported separately: DL-212 forbids dispatching a builder
anywhere in a cascade before its seal passes, however green a local subtree looks.
"""

import json
import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from advance import seals_passed  # noqa: E402

BASE = "docs/cascades"
want = sys.argv[1] if len(sys.argv) > 1 else ""

for d in sorted(os.listdir(BASE)):
    p = os.path.join(BASE, d)
    if not os.path.isdir(p) or (want and want not in d):
        continue
    recs = {}
    for f in os.listdir(p):
        if f.endswith(".json"):
            try:
                n = json.load(open(os.path.join(p, f)))
                recs[n["id"]] = n
            except Exception:
                pass

    seals = [n for n in recs.values() if n.get("kind") == "seal" and not n.get("superseded_by")]
    seal_ok = seals_passed(recs)

    ready = []
    for nid, n in sorted(recs.items()):
        # `blocked` belongs here beside the terminal states: it means a human decided this node
        # cannot proceed as written, and offering it anyway sends a builder at work someone already
        # ruled undispatchable. Only complete/failed were excluded before, so every blocked droplet
        # kept advertising itself.
        if n.get("kind") != "build" or n.get("status") in ("complete", "failed", "blocked"):
            continue
        if all(recs.get(b, {}).get("status") == "complete" for b in (n.get("blocked_by") or [])):
            ready.append(nid)

    if not ready:
        continue
    gate = "SEAL PASSED" if seal_ok else (
        f"SEAL NOT COMPLETE ({', '.join(s['id'] + '=' + str(s.get('status')) for s in seals) or 'no seal'})")
    print(f"\n{d}  —  {len(ready)} ready build droplet(s)  [{gate}]")
    for nid in ready[:12]:
        n = recs[nid]
        paths = ", ".join((n.get("paths") or [])[:2])
        print(f"    {nid:28} {paths[:70]}")
    if len(ready) > 12:
        print(f"    ... and {len(ready) - 12} more")
