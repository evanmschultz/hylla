import json, glob, os
R = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/"
live = ["38-2026-09-08-dogfood-assembly", "44-2026-09-08-hardcode-conformance", "45-2026-09-08-workflow-autonomy", "46-2026-09-09-harness-generation", "47-2026-09-10-summary-fidelity", "49-2026-09-11-pin-freshness", "50-2026-09-11-chunk-embed"]
ck = {}
for f in glob.glob(R + "48-2026-09-10-composite-key/*.json"):
    n = json.load(open(f))
    if n.get("kind") in ("build", "probe", "audit"):
        ck[n["id"]] = set(n.get("paths") or [])
ckall = set().union(*ck.values())
from collections import Counter
st = Counter()
for c in live:
    for f in glob.glob(R + c + "/*.json"):
        n = json.load(open(f))
        st[(c[:2], n.get("kind"), n.get("status"))] += 1
        if n.get("kind") not in ("build", "probe", "audit"):
            continue
        sh = set(n.get("paths") or []) & ckall
        if sh:
            print(c, n["id"], n.get("kind"), n.get("status"), sorted(sh), [k for k, p in ck.items() if p & sh])
print("status histogram (build/probe/audit only):", sorted((k, v) for k, v in st.items() if k[1] in ("build", "probe", "audit")))
