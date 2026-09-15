import json, urllib.request, datetime, sys
OUT = "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/"
d = json.load(open(OUT + "pf_r_npm_rows.json"))
extra = json.load(open(OUT + "pf_r_extra.json")) if len(sys.argv) > 1 else {}
payload = {}
for r in d["rows"]:
    payload.setdefault(r["name"], []).append(r["cur"])
    for k in ("cand_any", "cand_inrange"):
        if r.get(k):
            payload[r["name"]].append(r[k])
for n, vs in extra.items():
    payload.setdefault(n, []).extend(vs)
payload = {n: sorted(set(v)) for n, v in payload.items()}

def bulk(p):
    req = urllib.request.Request("https://registry.npmjs.org/-/npm/v1/security/advisories/bulk",
                                 data=json.dumps(p).encode(), headers={"Content-Type": "application/json"}, method="POST")
    with urllib.request.urlopen(req, timeout=120) as r:
        return r.status, json.load(r)

# positive control first, alone
st, ctl = bulk({"lodash": ["4.17.15"]})
print("CONTROL lodash@4.17.15 status", st, "advisories", [(a.get("id"), a.get("url"), a.get("vulnerable_versions")) for a in ctl.get("lodash", [])])
# negative-shape control inside the real batch
payload.setdefault("lodash", []).append("4.17.15")
res = {}
names = list(payload)
for i in range(0, len(names), 200):
    chunk = {n: payload[n] for n in names[i:i + 200]}
    st, out = bulk(chunk)
    print("chunk", i, "status", st, "hits", len(out))
    res.update(out)
now = datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0).isoformat()
json.dump({"queried_utc": now, "endpoint": "POST https://registry.npmjs.org/-/npm/v1/security/advisories/bulk", "names": len(payload),
           "versions": sum(len(v) for v in payload.values()), "result": res}, open(OUT + "pf_r_adv.json", "w"), indent=1)
print("queried_utc", now, "names", len(payload), "versions", sum(len(v) for v in payload.values()))
print("lodash control in batch:", "lodash" in res)
for n, advs in res.items():
    for a in advs:
        print("ADV", n, a.get("id"), a.get("severity"), a.get("url"), "vuln:", a.get("vulnerable_versions"), "|", (a.get("title") or "")[:90])
