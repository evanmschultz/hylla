import json, os, sys
d = sys.argv[1]
for f in sorted(os.listdir(d)):
    if f.startswith('.') or not f.endswith('.json'):
        continue
    r = json.load(open(os.path.join(d, f)))
    if 'plan-qa' not in r['id'] and r['kind'] != 'seal' and not r.get('discharged'):
        continue
    o = r.get('outcome') or {}
    print('##', r['id'], r['status'], o.get('verdict'), 'target=', r.get('target_id'),
          'superseded_by=', r.get('superseded_by'), 'discharged=', json.dumps(r.get('discharged'))[:600])
    for c in (r.get('comments') or [])[-2:]:
        print('   C', c.get('ts'), c.get('author'), c.get('body', '')[:400].replace('\n', ' '))
