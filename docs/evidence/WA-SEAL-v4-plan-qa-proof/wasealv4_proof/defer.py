import json, glob, re
D = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/45-2026-09-08-workflow-autonomy"
recs = {}
for f in glob.glob(D + "/*.json"):
    r = json.load(open(f)); recs[r["id"]] = r
pat = re.compile(r"(defer\w*|owned by|belongs to|moved to)[^.;]{0,80}?\b(WA-[A-Za-z0-9-]+)", re.I)
for i in ["WA-R3-7C", "WA-R3-11W", "WA-10", "WA-R3-6V", "WA-R3-13I", "WA-R3-14T", "WA-R3-1K"]:
    r = recs[i]
    for k in ("objective", "acceptance", "unknowns", "validation_plan"):
        txt = json.dumps(r[k])
        for m in pat.finditer(txt):
            s = max(0, m.start() - 250)
            print(f"--- {i}.{k}: ...{txt[s:m.end() + 120]}...")
            tid = m.group(2)
            print("    owner paths:", recs[tid]["paths"][:8])
            print("    owner acc0:", recs[tid]["acceptance"][0][:300])
