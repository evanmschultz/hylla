import json, pathlib, sys
d = pathlib.Path("/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/46-2026-09-09-harness-generation")
nodes = {}
for p in sorted(d.glob("*.json")):
    try:
        n = json.loads(p.read_text())
    except Exception as e:
        print("BADJSON", p, e); continue
    if isinstance(n, dict) and "id" in n:
        if n["id"] in nodes: print("DUP", n["id"])
        nodes[n["id"]] = n
seal = nodes["HG-SEAL"]
sb = set(seal["blocked_by"])
print("== non-qa nodes")
for i, n in sorted(nodes.items()):
    if n.get("qa_phase") or n.get("lens"):
        continue
    o = n.get("outcome") or {}
    print(i, n.get("kind"), n.get("structural_type"), n.get("status"), "parent=", n.get("parent"),
          "sup=", n.get("superseded_by"), "created=", n.get("created"),
          "bb=", n.get("blocked_by"))
print("== plan-qa twins")
for i, n in sorted(nodes.items()):
    if n.get("qa_phase") != "plan" and not ("plan-qa" in i):
        continue
    o = n.get("outcome") or {}
    t = n.get("target_id")
    tn = nodes.get(t) or {}
    print(i, "target=", t, "tstatus=", tn.get("status"), "tsup=", tn.get("superseded_by"),
          "status=", n.get("status"), "verdict=", o.get("verdict"), "ts=", o.get("ts"),
          "disch=", n.get("discharged"), "IN_SEAL" if i in sb else "-", "created=", n.get("created"))
print("== seal blockers resolve")
for b in seal["blocked_by"]:
    print(b, b in nodes, (nodes.get(b) or {}).get("status"))
# cycle check
import sys
sys.setrecursionlimit(10000)
state = {}
def dfs(u, path):
    state[u] = 1
    for v in (nodes.get(u) or {}).get("blocked_by") or []:
        if v not in nodes: print("UNRESOLVED", u, "->", v); continue
        if state.get(v) == 1: print("CYCLE", path + [v])
        elif not state.get(v): dfs(v, path + [v])
    state[u] = 2
for u in nodes:
    if not state.get(u): dfs(u, [u])
print("done")
