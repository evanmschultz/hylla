import json, glob, os, sys, collections
D = sys.argv[1]
nodes = {}
dups = []
for f in sorted(glob.glob(os.path.join(D, "*.json"))):
    r = json.load(open(f))
    if r["id"] in nodes:
        dups.append(r["id"])
    if os.path.basename(f)[:-5] != r["id"]:
        print("FILENAME MISMATCH", f, r["id"])
    nodes[r["id"]] = r
print("nodes", len(nodes), "dups", dups)
print("kinds", dict(collections.Counter(n.get("kind") for n in nodes.values())))
print("kind/status", dict(collections.Counter((n.get("kind"), n.get("status")) for n in nodes.values())))
print("unresolved blocked_by", [(i, b) for i, n in nodes.items() for b in n.get("blocked_by", []) if b not in nodes])
color = {}
cycles = []
sys.setrecursionlimit(10000)
def dfs(u, stack):
    color[u] = 1; stack.append(u)
    for v in nodes[u].get("blocked_by", []):
        if v not in nodes: continue
        if color.get(v) == 1:
            cycles.append(stack[stack.index(v):] + [v])
        elif color.get(v) is None:
            dfs(v, stack)
    stack.pop(); color[u] = 2
for i in nodes:
    if i not in color: dfs(i, [])
print("cycles", cycles)
def ancestors(u):
    seen = set(); st = [u]
    while st:
        x = st.pop()
        for v in nodes.get(x, {}).get("blocked_by", []):
            if v in nodes and v not in seen:
                seen.add(v); st.append(v)
    return seen
SEAL = "HC-SEAL-v2"
seal_anc = ancestors(SEAL)
behind = [i for i in nodes if SEAL in ancestors(i)]
print("behind seal:", len(behind), dict(collections.Counter(nodes[i]["kind"] for i in behind)))
print("PLAN nodes behind seal:", [i for i in behind if nodes[i]["kind"] == "plan"])
twins = [i for i in nodes if "plan-qa" in i]
print("plan-qa twins:", len(twins))
for t in sorted(twins):
    n = nodes[t]; oc = n.get("outcome") or {}
    print(f"  {t:45s} status={n['status']} verdict={oc.get('verdict')} direct={t in nodes[SEAL]['blocked_by']} trans={t in seal_anc} behind={t in behind}")
print("builds NOT behind seal:")
for i, n in sorted(nodes.items()):
    if n["kind"] == "build" and i not in behind:
        print("  ", i, n["status"], "parent", n.get("parent"))
print("plan nodes:")
for i, n in sorted(nodes.items()):
    if n["kind"] == "plan":
        print("  ", i, n["status"], "seal_anc", i in seal_anc, "parent", n.get("parent"))
print("non plan/build/qa:")
for i, n in sorted(nodes.items()):
    if n["kind"] not in ("plan", "build") and "qa" not in n["kind"]:
        print("  ", i, n["kind"], n["status"], n.get("blocked_by"))
print("orphans:", [(i, n.get("parent")) for i, n in nodes.items() if n.get("parent") and n["parent"] not in nodes])
print("parent null:", [i for i, n in nodes.items() if not n.get("parent")])
pend = [i for i, n in nodes.items() if n["kind"] == "build"]
share = []
for a in range(len(pend)):
    for b in range(a + 1, len(pend)):
        x, y = nodes[pend[a]], nodes[pend[b]]
        common = set(x.get("paths", [])) & set(y.get("paths", []))
        if common and pend[b] not in ancestors(pend[a]) and pend[a] not in ancestors(pend[b]):
            share.append((pend[a], x["status"], pend[b], y["status"], sorted(common)))
print("unordered same-file build pairs:", len(share))
for s in share: print("  ", s)
print("discharge-ish keys:", sorted({k for n in nodes.values() for k in n}))
print("discharged nodes:", [i for i, n in nodes.items() if any('discharg' in json.dumps(c).lower() for c in n.get('comments', [])) or n.get('discharged')])
