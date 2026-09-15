import json, pathlib, sys, re
d = pathlib.Path(sys.argv[1])
recs = {}
for f in sorted(d.glob("*.json")):
    if f.name.startswith("."): continue
    n = json.loads(f.read_text()); recs[n["id"]] = n
print("parentless non-seal non-root:", [(k, n.get("kind")) for k, n in recs.items() if not n.get("parent") and n.get("kind") in ("build", "plan")])
print("builds by parent:", {p: [k for k, n in recs.items() if n.get("kind") == "build" and n.get("parent") == p] for p in ("HC", "HC-R2", "HC-R3")})
print("\nDISCHARGED (all keys):")
for k, n in recs.items():
    if "discharged" in n and n["discharged"]:
        print("##", k, n.get("status"), json.dumps(n["discharged"]))
print("\nsuperseded_by set:", [(k, n.get("superseded_by")) for k, n in recs.items() if n.get("superseded_by")])
print("\nHC root acceptance:")
for a in recs["HC"].get("acceptance", []): print(" -", a[:400])
print("\nstatus by kind:")
from collections import Counter
print(Counter((n.get("kind"), n.get("status")) for n in recs.values()))
pat = re.compile(r"defer|follow-?up|out of scope|later droplet|future|TODO|not owned|no owner|unowned", re.I)
print("\nDEFERRAL HITS (non-QA records):")
for k, n in recs.items():
    if str(n.get("kind")).startswith("qa"): continue
    for fld in ("objective", "acceptance", "unknowns", "seams"):
        v = n.get(fld); items = v if isinstance(v, list) else [v]
        for it in items:
            s = json.dumps(it) if not isinstance(it, str) else it
            for m in pat.finditer(s or ""):
                print(f"  {k}.{fld}: ...{s[max(0, m.start()-120):m.end()+120]}...")
                break
    for c in n.get("comments") or []:
        m = pat.search(c.get("body", ""))
        if m: print(f"  {k}.comment[{c.get('ts')}]: ...{c['body'][max(0, m.start()-120):m.end()+120]}...")
