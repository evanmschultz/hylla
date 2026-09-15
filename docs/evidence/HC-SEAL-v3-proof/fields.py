import json, os, sys
d = sys.argv[1]
spec = sys.argv[2:]
for s in spec:
    nid, field = s.split(':')
    r = json.load(open(os.path.join(d, nid + '.json')))
    v = r.get(field)
    print('##', nid, field)
    if isinstance(v, list):
        for i, x in enumerate(v):
            print('  [%d]' % i, json.dumps(x)[:900])
    else:
        print('  ', json.dumps(v)[:900])
