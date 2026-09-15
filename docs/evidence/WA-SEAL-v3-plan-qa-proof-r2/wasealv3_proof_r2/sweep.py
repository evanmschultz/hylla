import json, glob, os, sys, collections
D = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/45-2026-09-08-workflow-autonomy"
recs = {}
dups = []
for p in sorted(glob.glob(D + "/*.json")):
    try:
        n = json.load(open(p))
    except Exception as e:
        print("UNPARSEABLE", p, e); continue
    if not isinstance(n, dict) or "id" not in n:
        print("NONREC", os.path.basename(p)); continue
    if n["id"] in recs: dups.append(n["id"])
    if os.path.basename(p) != n["id"] + ".json": print("FILENAME-MISMATCH", p, n["id"])
    recs[n["id"]] = n
print("records", len(recs), "dups", dups)
print("kinds", dict(collections.Counter(n.get("kind") for n in recs.values())))
print("kind/status", dict(collections.Counter((n.get("kind"), n.get("status")) for n in recs.values())))
unres = [(i, b) for i, n in recs.items() for b in (n.get("blocked_by") or []) if b not in recs]
print("unresolved blocked_by", unres)
color = {}
cyc = []
sys.setrecursionlimit(10000)
def dfs(u, stack):
    color[u] = 1; stack.append(u)
    for v in recs[u].get("blocked_by") or []:
        if v not in recs: continue
        if color.get(v) == 1: cyc.append(stack[stack.index(v):] + [v])
        elif color.get(v) is None: dfs(v, stack)
    stack.pop(); color[u] = 2
for u in recs:
    if color.get(u) is None: dfs(u, [])
print("cycles", cyc[:5])
SEAL = "WA-SEAL-v3"
sealb = set(recs[SEAL]["blocked_by"])
def sup(n): return n.get("superseded_by") in recs
rev = collections.defaultdict(set)
for i, n in recs.items():
    for b in n.get("blocked_by") or []: rev[b].add(i)
behind = set(); st = [SEAL]
while st:
    x = st.pop()
    for y in rev[x]:
        if y not in behind: behind.add(y); st.append(y)
print("plans behind seal", [x for x in behind if recs[x].get("kind") == "plan"])
print("kinds behind seal", dict(collections.Counter(recs[x].get("kind") for x in behind)))
def latest(t, kind, phase="plan"):
    for s in ("-r2", ""):
        tid = f"{t}-{phase}-qa-{kind}{s}"
        if tid in recs: return tid
    return None
print("latest plan-qa twins NOT ordered before seal:")
for i, n in sorted(recs.items()):
    if n.get("kind") in ("qa-proof", "qa-falsification"): continue
    for k in ("proof", "falsification"):
        t = latest(i, k)
        if t and t not in sealb:
            print("  ", i, n.get("kind"), n.get("status"), "sup" if sup(n) else "live", t, recs[t].get("status"))
print("seal blockers states:")
for b in recs[SEAL]["blocked_by"]:
    r = recs[b]; tgt = b.split("-plan-qa-")[0]
    print("  ", b, r.get("status"), (r.get("outcome") or {}).get("verdict"), "disch" if r.get("discharged") else "", "tgt_sup" if sup(recs.get(tgt, {})) else "", recs.get(tgt, {}).get("kind"), recs.get(tgt, {}).get("status"), "latest" if latest(tgt, "proof" if "proof" in b else "falsification") == b else "NOT-LATEST")
for i, n in sorted(recs.items()):
    if n.get("kind") in ("plan", "seal") and not sup(n):
        if not latest(i, "proof") or not latest(i, "falsification"):
            print("NO-TWIN-PAIR", i, n.get("kind"), n.get("status"))
def newest_outcome(t):
    ts = []
    for k in ("proof", "falsification"):
        tid = latest(t, k)
        if tid and recs[tid].get("outcome"): ts.append(recs[tid]["outcome"].get("ts") or "")
    return max(ts) if ts else None
print("created-time check (live build/probe, no own pair):")
for i, n in sorted(recs.items()):
    if n.get("kind") not in ("build", "probe") or sup(n): continue
    own = latest(i, "proof") and latest(i, "falsification")
    par = n.get("parent")
    no = newest_outcome(par) if par else None
    if own:
        print("   own-pair", i, n.get("status"), n.get("created"), "own newest", newest_outcome(i))
        continue
    flag = "FINDING" if (no is None or (n.get("created") or "") > no) else "ok"
    print("  ", flag, i, n.get("status"), "created", n.get("created"), "parent", par, "parent_newest_pqa", no)
seam = "crates/hylla-cli/src/cmd/workflow.rs"
print("live builds carrying seam:", [(i, recs[i].get("status")) for i in sorted(i for i, n in recs.items() if n.get("kind") == "build" and not sup(n) and seam in (n.get("paths") or []))])
print("superseded builds carrying seam:", sorted(i for i, n in recs.items() if n.get("kind") == "build" and sup(n) and seam in (n.get("paths") or [])))
def reach(a, b, seen=None):
    seen = set() if seen is None else seen
    for x in recs[a].get("blocked_by") or []:
        if x == b: return True
        if x in recs and x not in seen:
            seen.add(x)
            if reach(x, b, seen): return True
    return False
kids = collections.defaultdict(list)
for i, n in recs.items():
    if n.get("kind") in ("build", "probe") and not sup(n): kids[n.get("parent")].append(i)
print("shared-file siblings without ordering:")
for p, ks in kids.items():
    for x in range(len(ks)):
        for y in range(x + 1, len(ks)):
            a, b = ks[x], ks[y]
            sh = set(recs[a].get("paths") or []) & set(recs[b].get("paths") or [])
            if sh and not reach(a, b) and not reach(b, a): print("  ", p, a, b, sorted(sh))
print("orphans:", [i for i, n in recs.items() if n.get("parent") and n["parent"] not in recs])
print("discharged:", [(i, recs[i].get("status")) for i in recs if recs[i].get("discharged")])
print("superseded:", sorted(i for i in recs if sup(recs[i])))
print("superseded_by dangling:", [i for i, n in recs.items() if n.get("superseded_by") and n["superseded_by"] not in recs])
print("live seals:", [(i, n.get("status")) for i, n in recs.items() if n.get("kind") == "seal" and not n.get("superseded_by")])
print("all seals:", [(i, n.get("status"), n.get("superseded_by")) for i, n in recs.items() if n.get("kind") == "seal"])
print("builders not blocked (transitively) by seal:", sorted(i for i, n in recs.items() if n.get("kind") == "build" and not sup(n) and n.get("status") == "pending" and i not in behind))
print("WA-0", {k: recs["WA-0"].get(k) for k in ("status", "superseded_by", "blocked_by")} if "WA-0" in recs else None)
