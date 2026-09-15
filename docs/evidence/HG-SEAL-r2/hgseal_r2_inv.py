import json, glob, os, sys
from collections import Counter
D = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/46-2026-09-09-harness-generation"
recs = {}
dups = []
keys = set()
for f in sorted(glob.glob(os.path.join(D, "*.json"))):
    r = json.load(open(f))
    keys |= set(r.keys())
    if r["id"] in recs:
        dups.append(r["id"])
    recs[r["id"]] = r
print("records", len(recs), "dups", dups)
print("keys", sorted(keys))
unres = [(i, b) for i, r in recs.items() for b in r.get("blocked_by", []) if b not in recs]
print("unresolved blocked_by", unres)
color = {}
cyc = []
sys.setrecursionlimit(10000)
def dfs(n, stack):
    color[n] = 1
    for b in recs[n].get("blocked_by", []):
        if b not in recs: continue
        if color.get(b) == 1: cyc.append(stack + [b])
        elif color.get(b) is None: dfs(b, stack + [b])
    color[n] = 2
for n in recs:
    if color.get(n) is None: dfs(n, [n])
print("cycles", cyc[:3])
def closure(n):
    seen = set(); st = [n]
    while st:
        x = st.pop()
        for b in recs[x].get("blocked_by", []):
            if b in recs and b not in seen:
                seen.add(b); st.append(b)
    return seen
behind_seal = [i for i in recs if "HG-SEAL" in closure(i)]
print("plan-kind behind seal", [i for i in behind_seal if recs[i]["kind"] == "plan"])
print("kinds behind seal", sorted({recs[i]["kind"] for i in behind_seal}))
print("kind/status", Counter((r["kind"], r["status"]) for r in recs.values()))
live = {i: r for i, r in recs.items() if r["kind"] in ("build", "research") and r["status"] != "failed" and not r.get("superseded_by")}
print("live leaves", len(live), sorted(live))
print("live leaves not behind seal", [i for i in live if i not in behind_seal])
print("non-pending build/research", [(i, r["status"]) for i, r in recs.items() if r["kind"] in ("build", "research") and r["status"] != "pending"])
print("plans/seals", [(i, r["status"], r.get("superseded_by")) for i, r in recs.items() if r["kind"] in ("plan", "seal")])
print("seal blocked_by", recs["HG-SEAL"]["blocked_by"])
REPAIR = "2026-09-14T18:44:51Z"
for i, r in sorted(recs.items()):
    if r["kind"].startswith("qa") and str(r.get("created", "")) > REPAIR:
        print("QA created after repair", i, r.get("created"), r.get("target"), r["status"])
for i, r in sorted(recs.items()):
    if i in live or r["kind"] in ("plan", "seal"):
        cts = [str(c.get("ts", "")) for c in r.get("comments", [])]
        print("MUT", i, "created", r.get("created"), "ncomments", len(cts), "last_comment", max(cts) if cts else None)
for a, b in [("HG3-GATE", "HG3-ADMIN"), ("HG3-ADMIN", "HG3-PARITY"), ("HG3-GATE", "HG3-PARITY")]:
    print("order", a, "before", b, a in closure(b))
for i in ("HG3-GATE", "HG3-ADMIN", "HG3-PARITY", "HG-X2", "HG-R2", "HG-W2"):
    if i in recs: print("BB", i, recs[i]["blocked_by"], "|", recs[i]["title"][:120])
