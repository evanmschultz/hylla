import json, os, sys
from collections import defaultdict, Counter
d = sys.argv[1]
recs = []
for f in sorted(os.listdir(d)):
    if f.startswith('.') or not f.endswith('.json'):
        continue
    recs.append(json.load(open(os.path.join(d, f))))
ids = Counter(r['id'] for r in recs)
by = {r['id']: r for r in recs}
print('records', len(recs), 'dups', [i for i, c in ids.items() if c > 1])
unres = [(r['id'], b) for r in recs for b in r.get('blocked_by', []) if b not in by]
print('unresolved', unres)
missp = [(r['id'], r.get('parent')) for r in recs if r.get('parent') and r['parent'] not in by]
print('missing parents', missp)
# cycles
color = {}
cyc = []
def dfs(u, stack):
    color[u] = 1
    for b in by[u].get('blocked_by', []):
        if b not in by: continue
        if color.get(b) == 1: cyc.append(stack + [b])
        elif not color.get(b): dfs(b, stack + [b])
    color[u] = 2
sys.setrecursionlimit(10000)
for i in by:
    if not color.get(i): dfs(i, [i])
print('cycles', cyc)
def behind(seal):
    out = set()
    changed = True
    while changed:
        changed = False
        for r in recs:
            if r['id'] in out: continue
            if any(b == seal or b in out for b in r.get('blocked_by', [])):
                out.add(r['id']); changed = True
    return out
for s in ['HC-SEAL', 'HC-SEAL-v2', 'HC-SEAL-v3']:
    if s not in by: continue
    b = behind(s)
    r = by[s]
    print('==', s, 'status', r['status'], 'outcome', (r.get('outcome') or {}).get('verdict'))
    kinds = Counter(by[x]['kind'] for x in b)
    print('  behind kinds', dict(kinds))
    print('  plan behind', [x for x in b if by[x]['kind'] == 'plan'])
    builds = [x for x in by if by[x]['kind'] == 'build']
    print('  builds NOT behind', [x for x in builds if x not in b])
    print('  direct dependents', sorted(x for x in by if s in by[x].get('blocked_by', [])))
print('== all nodes status')
for r in recs:
    o = r.get('outcome') or {}
    print(r['id'], r['kind'], r['status'], o.get('verdict'), 'parent=' + str(r.get('parent')), 'bb=' + ','.join(r.get('blocked_by', [])))
