import json, glob, collections
D = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/45-2026-09-08-workflow-autonomy"
recs = {json.load(open(f))["id"]: json.load(open(f)) for f in glob.glob(D + "/*.json")}
memo = {}
def anc(u):
    if u in memo: return memo[u]
    s = set()
    for v in recs[u].get("blocked_by", []):
        if v in recs:
            s.add(v); s |= anc(v)
    memo[u] = s
    return s
live = lambda r: not r.get("superseded_by")
SEAL = "WA-SEAL-v4"
builds = [u for u, r in recs.items() if r["kind"] in ("build", "probe") and live(r)]
print("live build/probe", len(builds), "statuses", collections.Counter(recs[u]["status"] for u in builds))
print("live plans", [(u, r["status"]) for u, r in recs.items() if r["kind"] == "plan" and live(r)])
print("live seals", [(u, r["status"]) for u, r in recs.items() if r["kind"] == "seal" and live(r)])
print("live builds parents", collections.Counter(recs[u]["parent"] for u in builds))
gshare = []
for i in range(len(builds)):
    for j in range(i + 1, len(builds)):
        a, b = builds[i], builds[j]
        common = set(recs[a]["paths"]) & set(recs[b]["paths"])
        if common and a not in anc(b) and b not in anc(a):
            gshare.append((a, b, sorted(common)))
print("LIVE share w/o ordering", gshare)
seam = sorted(u for u in builds if "crates/hylla-cli/src/cmd/workflow.rs" in recs[u]["paths"])
print("LIVE seam builds", len(seam), seam)
nodg = [u for u in seam if "DG-2d" not in json.dumps({k: v for k, v in recs[u].items() if k != "comments"})]
print("seam w/o DG-2d (excl comments)", len(nodg), nodg)
print("seam w/o DG-2d anywhere", [u for u in seam if "DG-2d" not in json.dumps(recs[u])])
qa = [r for r in recs.values() if r.get("qa_phase") == "plan"]
bt = collections.defaultdict(list)
for r in qa: bt[r["target_id"]].append(r)
sa = anc(SEAL)
print("--- per live target plan-QA ---")
for t in sorted(bt):
    if t not in recs or not live(recs[t]): continue
    for r in sorted(bt[t], key=lambda r: r["created"]):
        o = r.get("outcome") or {}
        print(f"  {t:12} {r['id']:45} cr={r['created']} st={r['status']:8} v={o.get('verdict')} ots={o.get('ts')} ordered={r['id'] in sa} dis={(r.get('discharged') or {}).get('ts')}")
print("live build/probe without any plan-QA:", [(u, recs[u]["created"], recs[u]["parent"]) for u in builds if u not in bt])
print("seal anc build/probe? ", [u for u in sa if recs[u]["kind"] in ("build", "probe", "plan")])
