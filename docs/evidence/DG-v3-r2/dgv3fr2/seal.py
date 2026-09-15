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
def reaches(nid, target):
    stack = list(nodes.get(nid, {}).get("blocked_by") or [])
    seen = set()
    while stack:
        x = stack.pop()
        if x == target:
            return True
        if x in seen:
            continue
        seen.add(x)
        stack.extend(nodes.get(x, {}).get("blocked_by") or [])
    return False
live_builds = [i for i, n in nodes.items() if ROOT in chain(i) and n.get("kind") == "build"
               and n.get("status") not in ("failed", "complete") and not n.get("superseded_by")]
print("live unfinished builds", len(live_builds))
for i in sorted(live_builds):
    n = nodes[i]
    print(f"{i:22} st={n.get('status'):11} parent={n.get('parent'):16} seal_reach={reaches(i, 'DG-SEAL-v2')} planner_reach={reaches(i, n.get('parent')) } bb={n.get('blocked_by')}")
# twins of the parent planner of AUDITKEY children
for i in ("DG-AUDITKEY-SCHEMA", "DG-AUDITKEY-WRITER"):
    print(i, "reaches AUDITKEY-v3 plan-qa-falsification:", reaches(i, "DG-AUDITKEY-v3-plan-qa-falsification"))
