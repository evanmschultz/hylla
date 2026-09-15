import json, pathlib, sys
d = pathlib.Path(sys.argv[1]); SEAL = "HC-SEAL-v2"
recs = {}; dup = []; nonrec = []
for f in sorted(d.glob("*.json")):
    if f.name.startswith("."):
        nonrec.append(f.name); continue
    n = json.loads(f.read_text())
    if "id" not in n:
        nonrec.append(f.name); continue
    if n["id"] in recs: dup.append(n["id"])
    recs[n["id"]] = n
print("records", len(recs), "skipped", nonrec, "dup", dup)
unres = [(k, b) for k, n in recs.items() for b in (n.get("blocked_by") or []) if b not in recs]
print("unresolved blocked_by", unres)
misspar = [(k, n.get("parent")) for k, n in recs.items() if n.get("parent") and n["parent"] not in recs]
print("missing parents", misspar)
# cycles
color = {}; cycles = []
def dfs(u, stack):
    color[u] = 1; stack.append(u)
    for v in recs[u].get("blocked_by") or []:
        if v not in recs: continue
        if color.get(v) == 1: cycles.append(stack[stack.index(v):] + [v])
        elif not color.get(v): dfs(v, stack)
    stack.pop(); color[u] = 2
sys.setrecursionlimit(10000)
for k in recs:
    if not color.get(k): dfs(k, [])
print("cycles", cycles)
memo = {}
def behind(u, seen=()):
    if u in memo: return memo[u]
    r = False
    for v in recs[u].get("blocked_by") or []:
        if v == SEAL or (v in recs and v not in seen and behind(v, seen + (u,))): r = True; break
    memo[u] = r; return r
kinds = {}
for k, n in recs.items(): kinds.setdefault(n.get("kind"), []).append(k)
print("kinds", {k: len(v) for k, v in kinds.items()})
print("plan behind seal", [k for k in kinds.get("plan", []) if behind(k)])
b = kinds.get("build", [])
print("builds", len(b), "behind seal", sum(behind(k) for k in b), "NOT behind", [(k, recs[k]["status"]) for k in b if not behind(k)])
print("nonbuild behind seal", [(k, recs[k].get("kind"), recs[k]["status"]) for k in recs if behind(k) and recs[k].get("kind") != "build"])
sealb = set(recs[SEAL]["blocked_by"])
print("\nPLAN-QA twins:")
for k, n in sorted(recs.items()):
    if n.get("kind") in ("qa-proof", "qa-falsification", "qa") or "qa" in str(n.get("kind")):
        tgt = n.get("target_id"); tk = recs.get(tgt, {}).get("kind")
        if tk in ("plan", "seal") or n.get("qa_phase") == "plan":
            v = (n.get("outcome") or {}).get("verdict") if isinstance(n.get("outcome"), dict) else n.get("outcome")
            print(f"  {k:45} tgt={tgt:14} tk={tk} phase={n.get('qa_phase')} st={n['status']:9} v={v} sup={n.get('superseded_by')} disch={'Y' if n.get('discharged') else '-'} inSeal={k in sealb}")
print("\nseal blockers status:")
for x in recs[SEAL]["blocked_by"]:
    n = recs[x]; o = n.get("outcome")
    print(f"  {x:45} {n['status']:9} {(o or {}).get('verdict') if isinstance(o, dict) else o}")
print("\nplan nodes:")
for k in kinds.get("plan", []):
    n = recs[k]; print(f"  {k:12} st={n['status']} parent={n.get('parent')} disch={'Y' if n.get('discharged') else '-'} sup={n.get('superseded_by')}")
print("\ndischarged:")
for k, n in recs.items():
    if n.get("discharged"): print(" ", k, json.dumps(n["discharged"])[:600])
