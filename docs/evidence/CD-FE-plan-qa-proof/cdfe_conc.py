import json, glob, os
D = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/54-2026-09-14-community-detection"
nodes = {}
for p in glob.glob(os.path.join(D, "*.json")):
    with open(p) as f:
        r = json.load(f)
    nodes[r["id"]] = r
bb = {k: list(v.get("blocked_by") or []) for k, v in nodes.items()}

def reach(start):
    seen, stack = set(), [start]
    while stack:
        n = stack.pop()
        for m in bb.get(n, []):
            if m not in seen:
                seen.add(m); stack.append(m)
    return seen

work = [k for k, v in nodes.items() if v["kind"] in ("build", "probe") and "-qa-" not in k]
for pw in ["CD-FE-MODE", "CD-FE-SCALE-PROBE", "CD-FE-MEMBER", "CD-FE-COLOR", "CD-FE-PIN-UI"]:
    up = reach(pw)
    free = []
    for k in work:
        if k == pw or k in up or pw in reach(k):
            continue
        vp = " ".join(nodes[k].get("validation_plan") or [])
        runs_cargo = "cargo" in vp
        free.append((k, "cargo" if runs_cargo else "no-cargo"))
    print(pw, "unordered with:", sorted(free))
