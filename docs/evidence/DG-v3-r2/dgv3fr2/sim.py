"""In-memory simulation of DG-v3 acceptance[7] / validation_plan[5] closure predicates.
Reads records, mutates COPIES only. State S: every pending/in_progress/blocked record becomes
complete+supported (no r3 reruns minted); the four ORCHESTRATOR-OWED unfireable twins
(DG-2-build-qa-*, DG-AUDITKEY-build-qa-*) are retired to failed as the planner requested."""
import json, glob, os, copy
D = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly"
orig = {}
for p in glob.glob(os.path.join(D, "*.json")):
    n = json.load(open(p))
    orig[n["id"]] = n
nodes = copy.deepcopy(orig)
OWED_RETIRE = {"DG-2-build-qa-proof", "DG-2-build-qa-falsification",
               "DG-AUDITKEY-build-qa-proof", "DG-AUDITKEY-build-qa-falsification"}
for i, n in nodes.items():
    if i in OWED_RETIRE:
        n["status"] = "failed"; n["outcome"] = {"verdict": "refuted"}
    elif n.get("status") in ("pending", "in_progress", "blocked"):
        n["status"] = "complete"; n["outcome"] = {"verdict": "supported"}
ROOT = "DG-v3"
def chain(nid):
    seen = []; cur = nodes.get(nid, {}).get("parent")
    while cur and cur not in seen:
        seen.append(cur); cur = nodes.get(cur, {}).get("parent")
    return seen
PASS = lambda n: n.get("status") == "complete" and (n.get("outcome") or {}).get("verdict") == "supported"
live = {i for i in nodes if ROOT in chain(i) and nodes[i].get("status") != "failed" and not nodes[i].get("superseded_by")}
all_twins = {i for i, n in nodes.items() if n.get("target_id") in live}
# acceptance[7]: twins "not itself retired"; the only retirement marker on these records is status failed
acc7 = live | {t for t in all_twins if nodes[t].get("status") != "failed"}
# validation_plan[5]: "plus QA twins targeting them" (no retirement exclusion)
vp5 = live | all_twins
def verdict(s):
    bad = sorted(i for i in s if not PASS(nodes[i]))
    return ("GREEN" if not bad else "RED"), bad
print("acceptance[7] reading:", verdict(acc7)[0], "size", len(acc7), "failing", verdict(acc7)[1])
print("validation_plan[5] reading:", verdict(vp5)[0], "size", len(vp5), "failing", verdict(vp5)[1])
print("--- live targets with NO passing twin for a lens under state S")
for t in sorted(live):
    if "qa" in nodes[t].get("kind", "") or nodes[t].get("kind") == "seal":
        continue
    for lens in ("qa-proof", "qa-falsification"):
        ts = [x for x in all_twins if nodes[x].get("target_id") == t and nodes[x].get("kind") == lens]
        if ts and not any(PASS(nodes[x]) for x in ts):
            print(f"  {t:18} {lens:17} twins={sorted(ts)} target_status={nodes[t]['status']}")
