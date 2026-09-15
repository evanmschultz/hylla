import json, glob, os, sys
D = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly"
nodes = {}
for p in glob.glob(os.path.join(D, "*.json")):
    try:
        n = json.load(open(p))
    except Exception as e:
        print("BADJSON", p, e); continue
    if isinstance(n, dict) and "id" in n:
        nodes[n["id"]] = n
print("records", len(nodes))
ROOT = "DG-v3"
def chain(nid):
    seen = []
    cur = nodes.get(nid, {}).get("parent")
    while cur and cur not in seen:
        seen.append(cur)
        cur = nodes.get(cur, {}).get("parent")
    return seen
QA = lambda n: "qa" in (n.get("kind") or "")
desc = [i for i, n in nodes.items() if ROOT in chain(i)]
print("all descendants (any status)", len(desc))
live = [i for i in desc if nodes[i].get("status") != "failed" and not nodes[i].get("superseded_by")]
print("live descendants", len(live))
for i in sorted(desc):
    n = nodes[i]
    print("  D", i, n.get("kind"), n.get("status"), "sup=", n.get("superseded_by"), "parent=", n.get("parent"), "target=", n.get("target_id"), "verdict=", (n.get("outcome") or {}).get("verdict"))
twins = [i for i, n in nodes.items() if n.get("target_id") in live]
print("twins targeting live", len(twins))
bb = set(nodes[ROOT].get("blocked_by") or [])
print("blocked_by", len(bb))
for t in sorted(twins):
    n = nodes[t]
    print("  T", t, n.get("kind"), n.get("status"), "sup=", n.get("superseded_by"), "target=", n.get("target_id"), "verdict=", (n.get("outcome") or {}).get("verdict"), "inBB=", t in bb, "parent=", n.get("parent"))
closure = set(live) | set(twins)
print("closure(all twins incl failed)", len(closure))
print("closure - bb:", sorted(closure - bb))
print("bb - closure:", sorted(bb - closure))
for b in sorted(bb):
    n = nodes.get(b)
    if n is None:
        print("  BB MISSING", b); continue
    print("  BB", b, n.get("kind"), n.get("status"), "verdict=", (n.get("outcome") or {}).get("verdict"), "target=", n.get("target_id"))
print("--- parentless non-QA records")
for i, n in sorted(nodes.items()):
    if not n.get("parent") and not QA(n):
        print("  P0", i, n.get("kind"), n.get("status"), n.get("superseded_by"))
print("--- live descendants and their twins")
for i in sorted(live):
    n = nodes[i]
    ts = [t for t in twins if nodes[t].get("target_id") == i]
    print("  L", i, n.get("kind"), n.get("status"), [(t, nodes[t].get("status"), (nodes[t].get("outcome") or {}).get("verdict")) for t in ts])
