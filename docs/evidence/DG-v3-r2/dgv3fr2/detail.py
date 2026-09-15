import json, glob, os
D = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly"
nodes = {}
for p in glob.glob(os.path.join(D, "*.json")):
    n = json.load(open(p))
    nodes[n["id"]] = n
ROOT = "DG-v3"
def chain(nid):
    seen = []
    cur = nodes.get(nid, {}).get("parent")
    while cur and cur not in seen:
        seen.append(cur)
        cur = nodes.get(cur, {}).get("parent")
    return seen
desc = [i for i in nodes if ROOT in chain(i)]
live = [i for i in desc if nodes[i].get("status") != "failed" and not nodes[i].get("superseded_by")]
twins = [i for i, n in nodes.items() if n.get("target_id") in live]
bb = set(nodes[ROOT].get("blocked_by") or [])
closure = set(live) | set(twins)
def v(n):
    return (n.get("outcome") or {}).get("verdict")
print("=== closure - bb")
for i in sorted(closure - bb):
    n = nodes[i]
    t = n.get("target_id")
    tn = nodes.get(t, {})
    print(f"{i:50} kind={n.get('kind'):18} st={n.get('status'):9} v={v(n)} tgt={t} tgt_st={tn.get('status')} tgt_sup={tn.get('superseded_by')} parent={n.get('parent')}")
print("=== live non-QA descendants with status + twins by lens")
for i in sorted(live):
    n = nodes[i]
    if "qa" in n.get("kind", ""):
        continue
    ts = sorted(t for t in twins if nodes[t].get("target_id") == i)
    print(f"{i:28} kind={n.get('kind'):6} st={n.get('status'):9} parent={n.get('parent')}")
    for t in ts:
        print(f"     {t:52} st={nodes[t].get('status'):9} v={v(nodes[t])} inBB={t in bb}")
print("=== DG-SEAL-v2 blocked_by")
print(nodes["DG-SEAL-v2"].get("blocked_by"))
print("=== who blocks on DG-SEAL-v2 / DG-v3")
for i, n in sorted(nodes.items()):
    b = n.get("blocked_by") or []
    if "DG-SEAL-v2" in b or "DG-v3" in b:
        print(i, n.get("status"), [x for x in b if x in ("DG-SEAL-v2", "DG-v3")])
print("=== plan-QA twins of DG-v3")
for i, n in sorted(nodes.items()):
    if n.get("target_id") == ROOT:
        print(i, n.get("status"), v(n), "parent=", n.get("parent"), "sup=", n.get("superseded_by"))
print("=== any live twin whose target is failed/superseded (not in closure but blocks?)")
for i, n in sorted(nodes.items()):
    t = n.get("target_id")
    if t and t in nodes and (nodes[t].get("status") == "failed" or nodes[t].get("superseded_by")) and n.get("status") not in ("failed",):
        print(i, n.get("status"), "tgt", t, nodes[t].get("status"), nodes[t].get("superseded_by"), "desc=", i in desc)
