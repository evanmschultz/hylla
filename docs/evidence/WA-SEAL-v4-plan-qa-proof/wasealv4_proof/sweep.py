import json, glob, os, collections, sys
D = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/45-2026-09-08-workflow-autonomy"
recs = {}
dups = []
keys = collections.Counter()
for f in sorted(glob.glob(D + "/*.json")):
    r = json.load(open(f))
    keys.update(r.keys())
    if r["id"] in recs:
        dups.append(r["id"])
    if os.path.basename(f)[:-5] != r["id"]:
        print("FILENAME MISMATCH", f, r["id"])
    recs[r["id"]] = r
print("nodes", len(recs), "dups", dups)
print("keys", dict(keys))
kinds = collections.Counter((r["kind"], r["status"]) for r in recs.values())
print("kind/status", dict(kinds))
unres = [(i, b) for i, r in recs.items() for b in r.get("blocked_by", []) if b not in recs]
print("unresolved blocked_by", unres)
sys.setrecursionlimit(10000)
color = {}
cyc = []
def dfs(u, stack):
    color[u] = 1
    stack.append(u)
    for v in recs[u].get("blocked_by", []):
        if v not in recs: continue
        if color.get(v) == 1:
            cyc.append(stack[stack.index(v):] + [v])
        elif color.get(v) is None:
            dfs(v, stack)
    stack.pop()
    color[u] = 2
for u in recs:
    if color.get(u) is None: dfs(u, [])
print("cycles", cyc[:5], len(cyc))
memo = {}
def anc(u):
    if u in memo: return memo[u]
    s = set()
    for v in recs[u].get("blocked_by", []):
        if v in recs:
            s.add(v); s |= anc(v)
    memo[u] = s
    return s
SEAL = "WA-SEAL-v4"
behind = [u for u in recs if SEAL in anc(u)]
print("behind seal count", len(behind))
print("plan nodes behind seal", [u for u in behind if recs[u]["kind"] == "plan"])
print("kinds behind seal", sorted({(recs[u]["kind"], recs[u]["status"]) for u in behind}))
live = lambda r: r["status"] not in ("superseded", "pruned")
builds = [u for u, r in recs.items() if r["kind"] in ("build", "probe") and live(r)]
print("live build/probe", len(builds))
notbehind = [(u, recs[u]["status"]) for u in builds if u not in behind]
print("live build/probe NOT behind seal", notbehind)
orph = [(u, r.get("parent")) for u, r in recs.items() if r.get("parent") and r["parent"] not in recs]
print("orphans(parent unresolved)", orph)
print("no parent", [(u, recs[u]["kind"], recs[u]["status"]) for u, r in recs.items() if not r.get("parent")])
bypar = collections.defaultdict(list)
for u in builds:
    bypar[recs[u].get("parent")].append(u)
share = []
for p, kids in bypar.items():
    for i in range(len(kids)):
        for j in range(i + 1, len(kids)):
            a, b = kids[i], kids[j]
            common = set(recs[a].get("paths", [])) & set(recs[b].get("paths", []))
            if common and a not in anc(b) and b not in anc(a):
                share.append((p, a, b, sorted(common)))
print("sibling share w/o ordering", share)
gshare = []
for i in range(len(builds)):
    for j in range(i + 1, len(builds)):
        a, b = builds[i], builds[j]
        common = set(recs[a].get("paths", [])) & set(recs[b].get("paths", []))
        if common and a not in anc(b) and b not in anc(a):
            gshare.append((a, b, sorted(common)))
print("global share w/o ordering", gshare)
seam = sorted(u for u in builds if "crates/hylla-cli/src/cmd/workflow.rs" in recs[u].get("paths", []))
print("seam-reaching live builds", len(seam), seam)
print("seam builds w/o DG-2d text", [u for u in seam if "DG-2d" not in json.dumps({k: v for k, v in recs[u].items() if k != "comments"})])
qa = [r for r in recs.values() if r.get("qa_phase") == "plan"]
bytarget = collections.defaultdict(list)
for r in qa:
    bytarget[r["target_id"]].append(r)
sealanc = anc(SEAL)
missing = []
for t, lst in sorted(bytarget.items()):
    if t not in recs:
        print("QA target unresolved", t); continue
    for lens in ("falsification", "proof"):
        l = [r for r in lst if r["kind"] == "qa-" + lens]
        if not l:
            print("no", lens, "twin for", t); continue
        latest = max(l, key=lambda r: r["created"])
        tl = recs[t]
        if live(tl) and latest["id"] not in sealanc:
            missing.append((t, tl["kind"], tl["status"], latest["id"], latest["status"]))
print("latest plan-qa twins of live targets NOT ordered before seal", missing)
for b in sorted(recs[SEAL]["blocked_by"]):
    r = recs[b]
    o = r.get("outcome") or {}
    t = r.get("target_id")
    sib = [x["id"] for x in bytarget.get(t, []) if x["kind"] == r["kind"] and x["created"] > r["created"]]
    print("  BB", b, r["status"], o.get("verdict"), t, recs[t]["kind"] if t in recs else None, recs[t]["status"] if t in recs else None, "NEWER:" + ",".join(sib) if sib else "")
for u, r in recs.items():
    if r["kind"] in ("plan", "seal") and live(r) and u not in bytarget:
        print("live plan/seal without plan-qa", u, r["status"])
def newest_outcome(t):
    ts = [r["outcome"]["ts"] for r in bytarget.get(t, []) if r.get("outcome")]
    return max(ts) if ts else None
tfind = []
for u in builds:
    r = recs[u]
    own = newest_outcome(u)
    gov = own if own else newest_outcome(r.get("parent"))
    if not own and (gov is None or r["created"] > gov):
        tfind.append((u, r["created"], r.get("parent"), gov))
print("created-time findings", tfind)
for u, r in recs.items():
    o = r.get("outcome") or {}
    extra = {k: r[k] for k in r if "discharg" in k or "supersed" in k}
    if o.get("verdict") == "refuted" or extra:
        print("REFUTED/DISCHARGE", u, r["status"], o.get("verdict"), extra)
