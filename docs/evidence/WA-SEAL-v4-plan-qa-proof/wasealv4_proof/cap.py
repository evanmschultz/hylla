import json, glob
D = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/45-2026-09-08-workflow-autonomy"
recs = {}
for f in glob.glob(D + "/*.json"):
    r = json.load(open(f)); recs[r["id"]] = r
memo = {}
def anc(u):
    if u in memo: return memo[u]
    s = set()
    for v in recs[u]["blocked_by"]:
        s.add(v); s |= anc(v)
    memo[u] = s
    return s
a = anc("WA-v2-C")
for x in ["WA-R3-13B", "WA-R3-14T", "WA-R3-14X", "WA-R3-14R", "WA-7", "WA-R3-7D", "WA-12", "WA-11P", "WA-R3-11W", "WA-R3-11K"]:
    print("WA-v2-C after", x, x in a)
print("WA-v2-C acc", [s[:400] for s in recs["WA-v2-C"]["acceptance"]])
print("WA-R3-6E acc0", recs["WA-R3-6E"]["acceptance"][0][:500])
print("WA-R3-6V acc0", recs["WA-R3-6V"]["acceptance"][0][:400])
print("WA-R3-11W acc0", recs["WA-R3-11W"]["acceptance"][0][:400])
print("blocked build", [(u, r["status"]) for u, r in recs.items() if r["status"] in ("blocked", "in_progress")])
print("seal v4 missing discharged:", sorted(u for u, r in recs.items() if r.get("discharged") and u not in anc("WA-SEAL-v4")))
print("seal v3 had them:", sorted(u for u, r in recs.items() if r.get("discharged") and u in recs["WA-SEAL-v3"]["blocked_by"]))
