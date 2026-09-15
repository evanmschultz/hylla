import json, glob, os, sys
D = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/54-2026-09-14-community-detection"
nodes = {}
for p in glob.glob(os.path.join(D, "*.json")):
    with open(p) as f:
        r = json.load(f)
    nodes[r["id"]] = r
bb = {k: list(v.get("blocked_by") or []) for k, v in nodes.items()}
# parent completion edge: a plan node completes after its children
parent_edges = {}
for k, v in nodes.items():
    par = v.get("parent")
    if par and not k.endswith(("qa-proof", "qa-falsification")) and "-qa-" not in k:
        parent_edges.setdefault(par, []).append(k)

def reach(start, edges):
    seen, stack = set(), [start]
    while stack:
        n = stack.pop()
        for m in edges.get(n, []):
            if m not in seen:
                seen.add(m); stack.append(m)
    return seen

missing = [(k, b) for k, bs in bb.items() for b in bs if b not in nodes]
print("dangling blocked_by:", missing)
# cycles in blocked_by alone
for k in bb:
    if k in reach(k, bb):
        print("CYCLE blocked_by through", k)
# combined with parent-completion edges
comb = {k: bb.get(k, []) + parent_edges.get(k, []) for k in set(bb) | set(parent_edges)}
cyc = [k for k in comb if k in reach(k, comb)]
print("combined cycles (blocked_by + plan waits children):", sorted(cyc))
kids = sorted(k for k, v in nodes.items() if v.get("parent") == "CD-FE" and "-qa-" not in k)
print("children:", kids)
seal_up = reach("CD-SEAL", bb)
for k in kids:
    r = reach(k, bb)
    print(k, nodes[k]["kind"], "| direct:", bb[k], "| reaches CD-SEAL:", "CD-SEAL" in r,
          "| reaches CD-DETECT-STORED:", "CD-DETECT-STORED" in r, "| SEAL waits on it:", k in seal_up)
print("who blocks on CD-FE:", [k for k, v in bb.items() if "CD-FE" in v])
# path overlap among children without ordering
for i, a in enumerate(kids):
    for b in kids[i+1:]:
        common = set(nodes[a].get("paths") or []) & set(nodes[b].get("paths") or [])
        if common and a not in reach(b, bb) and b not in reach(a, bb):
            print("UNORDERED SHARED PATH", a, b, common)
fe_paths = set(nodes["CD-FE"]["paths"])
for k in kids:
    extra = set(nodes[k].get("paths") or []) - fe_paths
    if extra:
        print("child path outside CD-FE.paths", k, extra)
covered = set().union(*[set(nodes[k].get("paths") or []) for k in kids])
print("CD-FE paths with no child owner:", fe_paths - covered)
tot = {"prod_symbols": 0, "prod_loc": 0, "test_loc": 0, "prod_files": 0}
for k in kids:
    s = nodes[k].get("sizing") or {}
    for f in tot:
        tot[f] += s.get(f, 0) or 0
print("child sizing sum:", tot, "CD-FE sizing:", nodes["CD-FE"]["sizing"])
