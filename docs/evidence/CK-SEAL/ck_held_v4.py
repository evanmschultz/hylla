import json, glob, os
C = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades"
LIVE = ["38-2026-09-08-dogfood-assembly", "44-2026-09-08-hardcode-conformance", "45-2026-09-08-workflow-autonomy", "46-2026-09-09-harness-generation", "47-2026-09-10-summary-fidelity", "48-2026-09-10-composite-key", "49-2026-09-11-pin-freshness", "50-2026-09-11-chunk-embed"]
ck = {}
for f in glob.glob(C + "/48-2026-09-10-composite-key/*.json"):
    r = json.load(open(f))
    if r.get("kind") in ("build", "probe", "audit") and r.get("status") not in ("complete", "failed"):
        for p in r.get("paths") or []:
            ck.setdefault(p, []).append(r["id"])
print("CK paths:", sorted(ck))
statuses = {}
for c in LIVE:
    for f in glob.glob(C + "/" + c + "/*.json"):
        r = json.load(open(f))
        st = r.get("status")
        statuses[st] = statuses.get(st, 0) + 1
        if c.startswith("48"):
            continue
        if st in ("blocked", "held", "in_progress") or r.get("kind") in ("build", "probe", "audit") and st not in ("complete", "failed", "pending"):
            hit = sorted(set(r.get("paths") or []) & set(ck))
            print(c, r.get("id"), r.get("kind"), st, "CK-intersections:", [(h, ck[h]) for h in hit])
print("status histogram across live set:", statuses)
