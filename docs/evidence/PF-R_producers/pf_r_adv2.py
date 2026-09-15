import json, urllib.request, datetime
def bulk(p):
    req = urllib.request.Request("https://registry.npmjs.org/-/npm/v1/security/advisories/bulk", data=json.dumps(p).encode(),
                                 headers={"Content-Type": "application/json"}, method="POST")
    with urllib.request.urlopen(req, timeout=120) as r:
        return r.status, json.load(r)
p = {"pnpm": ["11.9.0", "11.26.0", "12.3.4", "12.4.0"], "@pnpm/exe": ["11.9.0", "12.3.4"], "lodash": ["4.17.15"]}
st, out = bulk(p)
print(datetime.datetime.now(datetime.timezone.utc).isoformat(), "status", st)
for n, advs in out.items():
    for a in advs:
        print(n, a["url"], a["severity"], a["vulnerable_versions"], "|", a["title"][:80])
print("pnpm hits:", len(out.get("pnpm", [])), "@pnpm/exe hits:", len(out.get("@pnpm/exe", [])), "control lodash hits:", len(out.get("lodash", [])))
# all-history pnpm advisories: query every 11.x/12.x version to show the endpoint is not vacuous for pnpm
st, out2 = bulk({"pnpm": ["9.0.0", "10.0.0", "8.0.0", "7.0.0"]})
print("pnpm historic-version probe hits:", [(a["url"], a["vulnerable_versions"]) for a in out2.get("pnpm", [])])
