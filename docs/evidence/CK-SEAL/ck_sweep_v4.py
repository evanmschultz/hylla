import json, glob, os, sys
D = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/48-2026-09-10-composite-key"
recs = {}
dups = []
for f in sorted(glob.glob(D + "/*.json")):
    r = json.load(open(f))
    i = r.get("id")
    if i in recs:
        dups.append(i)
    recs[i] = r
    if os.path.basename(f)[:-5] != i:
        print("FILENAME/ID MISMATCH", f, i)
print("records", len(recs), "dups", dups)
unres = [(i, b) for i, r in recs.items() for b in (r.get("blocked_by") or []) if b not in recs]
print("unresolved blocked_by", unres)
sys.setrecursionlimit(10000)
color = {}
cyc = []
def dfs(u, stack):
    color[u] = 1
    for v in recs[u].get("blocked_by") or []:
        if v not in recs: continue
        if color.get(v) == 1: cyc.append(stack + [v])
        elif not color.get(v): dfs(v, stack + [v])
    color[u] = 2
for i in recs:
    if not color.get(i): dfs(i, [i])
print("cycles", cyc)
def closure(i):
    seen = set(); st = list(recs[i].get("blocked_by") or [])
    while st:
        x = st.pop()
        if x in seen or x not in recs: continue
        seen.add(x); st += recs[x].get("blocked_by") or []
    return seen
print("\n== table: id | kind | struct | status | parent | verdict | blocked_by ==")
for i, r in recs.items():
    o = r.get("outcome") or {}
    print(i, "|", r.get("kind"), "|", r.get("structural_type"), "|", r.get("status"), "|", r.get("parent"), "|", o.get("verdict") if isinstance(o, dict) else o, "|", r.get("blocked_by"))
SEAL = "CK-SEAL-v4"
behind = [i for i in recs if SEAL in closure(i)]
print("\nnodes transitively behind", SEAL, ":", behind)
print("plan nodes behind seal:", [i for i in behind if recs[i].get("kind") == "plan"])
work = [i for i, r in recs.items() if r.get("kind") in ("build", "probe", "audit")]
print("work nodes NOT behind seal:", [(i, recs[i].get("status")) for i in work if i not in behind])
print("work statuses:", [(i, recs[i].get("status")) for i in work])
print("seal closure:", sorted(closure(SEAL)))
print("\n== same-file pairs among work nodes ==")
for a in work:
    for b in work:
        if a >= b: continue
        sh = set(recs[a].get("paths") or []) & set(recs[b].get("paths") or [])
        if sh:
            ordered = a in closure(b) or b in closure(a)
            print(a, b, sorted(sh), "ORDERED" if ordered else "UNORDERED")
print("\n== paths ==")
for i in work:
    print(i, recs[i].get("parent"), recs[i].get("paths"))
print("\n== orphans (parent missing) ==")
for i, r in recs.items():
    p = r.get("parent")
    if p is not None and p not in recs:
        print("ORPHAN", i, p)
print("\n== failed/refuted nodes and dependents ==")
for i, r in recs.items():
    o = r.get("outcome") or {}
    if r.get("status") == "failed" or (isinstance(o, dict) and o.get("verdict") == "refuted"):
        deps = [j for j in recs if i in (recs[j].get("blocked_by") or [])]
        print(i, r.get("status"), "dependents:", deps, "keys:", [k for k in r if "disch" in k])
