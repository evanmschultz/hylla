import json, glob, re, collections
D = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/45-2026-09-08-workflow-autonomy"
recs = {}
for f in glob.glob(D + "/*.json"):
    r = json.load(open(f)); recs[r["id"]] = r
def show(i, fields=("acceptance", "blocked_by", "paths", "validation_plan")):
    r = recs[i]
    print("=====", i, r["status"], "created", r["created"])
    for k in fields:
        v = r.get(k)
        if isinstance(v, list):
            for n, x in enumerate(v):
                print(f"  {k}[{n}]:", (x if isinstance(x, str) else json.dumps(x))[:900])
        else:
            print(" ", k, v)
for i in ["WA-7", "WA-R3-7D", "WA-R3-13D", "WA-R3-13I", "WA-R3-13J", "WA-R3-13F", "WA-R3-13K", "WA-R3-13M", "WA-R3-13G", "WA-R3-13L", "WA-R3-14T"]:
    show(i)
print("#### seams on live records")
live = [r for r in recs.values() if not r.get("superseded_by") and not r["kind"].startswith("qa")]
for r in live:
    for s in r.get("seams") or []:
        print(r["id"], json.dumps(s)[:600])
print("#### deferral phrases naming ids in live non-QA records")
pat = re.compile(r"(defer\w*|owned by|owner is|belongs to|moved to|handled by|left to)[^.;]{0,80}?\b(WA-[A-Za-z0-9-]+|DG-[A-Za-z0-9-]+)", re.I)
for r in live:
    txt = json.dumps({k: r[k] for k in ("objective", "acceptance", "unknowns", "validation_plan")})
    for m in pat.finditer(txt):
        tid = m.group(2).rstrip("-")
        st = recs[tid]["status"] if tid in recs else "EXTERNAL/UNRESOLVED"
        sup = recs[tid].get("superseded_by") if tid in recs else None
        print(f"  {r['id']}: ...{m.group(0)[:140]}... -> {tid} {st} sup={sup}")
