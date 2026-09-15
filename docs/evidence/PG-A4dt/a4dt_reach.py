import json, pathlib
d = pathlib.Path("/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/37-2026-09-07-prompt-groups")
nodes = {}
for p in d.glob("*.json"):
    try:
        j = json.loads(p.read_text())
    except Exception:
        continue
    if isinstance(j, dict) and "id" in j:
        nodes[j["id"]] = j

# completion edges: a parent plan completes only after its children, so child -> parent is an ordering edge too
def preds(n):
    out = list(nodes.get(n, {}).get("blocked_by") or [])
    out += [k for k, v in nodes.items() if v.get("parent") == n and not v.get("superseded_by")]
    return out

def ancestors(start, with_children):
    seen, stack, par = set(), [start], {}
    while stack:
        n = stack.pop()
        nxt = preds(n) if with_children else (nodes.get(n, {}).get("blocked_by") or [])
        for b in nxt:
            if b not in seen:
                seen.add(b); par[b] = n; stack.append(b)
    return seen, par

for target, needle, wc in [("PG-A4dt", "PG-A4d", False), ("PG-E13", "PG-A4dt", True), ("PG-D9c", "PG-A4dt", True), ("PG-A4dt", "PG-E13", True), ("PG-A4dt", "PG-D9c", True)]:
    s, par = ancestors(target, wc)
    path = []
    if needle in s:
        n = needle
        while n != target:
            path.append(n); n = par[n]
        path.append(target)
    print(target, "after", needle, needle in s, " -> ".join(path))
