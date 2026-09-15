import json, glob, os, sys, itertools
d = sys.argv[1]
recs = {}
files = sorted(glob.glob(os.path.join(d, "*.json")))
ids = []
for f in files:
    r = json.load(open(f))
    ids.append(r["id"])
    if os.path.basename(f)[:-5] != r["id"]:
        print("FILENAME MISMATCH", f, r["id"])
    recs[r["id"]] = r
print("files", len(files), "unique ids", len(set(ids)), "dups", [i for i in set(ids) if ids.count(i) > 1])
edges = 0
missing = []
for i, r in recs.items():
    for b in r.get("blocked_by") or []:
        edges += 1
        if b not in recs:
            missing.append((i, b))
print("edges", edges, "missing", missing)
WHITE, GREY, BLACK = 0, 1, 2
col = {i: WHITE for i in recs}
cycles = []
def dfs(u, stack):
    col[u] = GREY
    for v in recs[u].get("blocked_by") or []:
        if v not in recs: continue
        if col[v] == GREY: cycles.append(stack + [v])
        elif col[v] == WHITE: dfs(v, stack + [v])
    col[u] = BLACK
for i in recs:
    if col[i] == WHITE: dfs(i, [i])
print("cycles", cycles)
def closure(i):
    seen = set(); st = list(recs[i].get("blocked_by") or [])
    while st:
        x = st.pop()
        if x in seen or x not in recs: continue
        seen.add(x); st.extend(recs[x].get("blocked_by") or [])
    return seen
for i, r in recs.items():
    p = r.get("parent")
    if p and p not in recs: print("ORPHAN parent unresolved", i, p)
for i, r in sorted(recs.items()):
    o = r.get("outcome") or {}
    v = o.get("verdict") if isinstance(o, dict) else o
    print(f"{i:42} {str(r.get('kind')):16} {str(r.get('status')):9} v={v} parent={r.get('parent')} bb={r.get('blocked_by')}")
seal = "CK-SEAL-v4"
sc = closure(seal)
print("SEAL closure size", len(sc), "plan kinds in closure:", [x for x in sc if recs[x].get("kind") == "plan"])
behind = [i for i in recs if seal in closure(i)]
print("behind seal:", sorted(behind))
print("plan behind seal:", [i for i in behind if recs[i].get("kind") == "plan"])
work = [i for i, r in recs.items() if r.get("kind") in ("build", "probe", "audit")]
n = 0
for a, b in itertools.combinations(sorted(work), 2):
    pa, pb = set(recs[a].get("paths") or []), set(recs[b].get("paths") or [])
    sh = pa & pb
    if sh:
        ordered = a in closure(b) or b in closure(a)
        print("shared", a, b, "ordered" if ordered else "UNORDERED", sorted(sh))
        if not ordered: n += 1
print("unordered pairs", n)
for w in sorted(work):
    print("work", w, recs[w].get("kind"), recs[w].get("status"), "behind-seal", seal in closure(w), "paths", recs[w].get("paths"))
print("seal keys", sorted(recs[seal].keys()))
