import json, glob, re
R = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/"
live = ["38-2026-09-08-dogfood-assembly", "44-2026-09-08-hardcode-conformance", "45-2026-09-08-workflow-autonomy", "46-2026-09-09-harness-generation", "47-2026-09-10-summary-fidelity", "49-2026-09-11-pin-freshness", "50-2026-09-11-chunk-embed"]
pat = re.compile(r"composite_(get|upsert|list|delete)|hylla_composite|CompositeRow|persist_declared|CompositeLibrary")
for c in live:
    for f in sorted(glob.glob(R + c + "/*.json")):
        n = json.load(open(f))
        if n.get("kind") not in ("build", "probe", "audit", "plan"):
            continue
        txt = " ".join([n.get("objective") or ""] + (n.get("acceptance") or []))
        hits = sorted(set(m.group(0) for m in pat.finditer(txt)))
        if hits:
            print(c[:2], n["id"], n.get("kind"), n.get("status"), n.get("paths"), hits)
