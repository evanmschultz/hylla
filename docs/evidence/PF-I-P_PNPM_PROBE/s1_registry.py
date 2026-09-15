import json, urllib.request, datetime, re, sys

OUT = "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/pfip/s1_registry.json"
UA = {"User-Agent": "pfip-probe", "Accept": "application/json"}
now = datetime.datetime.now(datetime.timezone.utc)
cutoff = now - datetime.timedelta(hours=72)
print("NOW_UTC", now.isoformat(), "CUTOFF", cutoff.isoformat())

def get(url):
    req = urllib.request.Request(url, headers=UA)
    with urllib.request.urlopen(req, timeout=60) as r:
        return json.load(r)

def post(url, body):
    req = urllib.request.Request(url, data=json.dumps(body).encode(), headers={**UA, "Content-Type": "application/json"}, method="POST")
    with urllib.request.urlopen(req, timeout=60) as r:
        return json.load(r)

def ptime(s):
    return datetime.datetime.fromisoformat(s.replace("Z", "+00:00"))

STABLE = re.compile(r"^\d+\.\d+\.\d+$")
def key(v):
    return tuple(int(x) for x in v.split("."))

result = {"now": now.isoformat(), "cutoff": cutoff.isoformat(), "pkgs": {}}
for name in ["pnpm", "react-grab", "react-doctor", "deslop-js", "react-scan", "bippy", "oxc-parser"]:
    doc = get(f"https://registry.npmjs.org/{name}")
    t = doc["time"]
    stables = sorted([v for v in doc["versions"] if STABLE.match(v)], key=key)
    elig = [v for v in stables if ptime(t[v]) <= cutoff and not doc["versions"][v].get("deprecated")]
    young = [v for v in stables if ptime(t[v]) > cutoff]
    newest = elig[-1] if elig else None
    info = {
        "dist_tags": doc.get("dist-tags"),
        "newest_eligible": newest,
        "newest_eligible_time": t.get(newest),
        "newest_eligible_age_h": round((now - ptime(t[newest])).total_seconds() / 3600, 1) if newest else None,
        "younger_than_72h": {v: t[v] for v in young},
        "deprecated_stables": {v: doc["versions"][v]["deprecated"] for v in stables if doc["versions"][v].get("deprecated")},
    }
    for v in ["12.3.4", "11.26.0", "11.9.0", "12.4.0", "0.2.0", "0.9.13", "0.1.48", "0.8.1", "0.5.7", "0.9.12"]:
        if v in doc["versions"]:
            vd = doc["versions"][v]
            info.setdefault("versions", {})[v] = {
                "time": t[v],
                "integrity": vd["dist"].get("integrity"),
                "tarball": vd["dist"].get("tarball"),
                "engines": vd.get("engines"),
                "deps": vd.get("dependencies"),
                "bin": vd.get("bin"),
                "deprecated": vd.get("deprecated"),
            }
    if name == "pnpm":
        info["last_12_stables"] = [(v, t[v]) for v in stables[-12:]]
        v11 = [v for v in elig if v.startswith("11.")]
        info["newest_eligible_11"] = v11[-1] if v11 else None
    result["pkgs"][name] = info
    print("==", name, json.dumps({k: info[k] for k in ["dist_tags", "newest_eligible", "newest_eligible_time", "newest_eligible_age_h", "younger_than_72h", "deprecated_stables"]}))
    if name == "pnpm":
        print("   pnpm last stables:", info["last_12_stables"])
        print("   newest_eligible_11:", info["newest_eligible_11"])
    for v, vd in info.get("versions", {}).items():
        print("   ", v, json.dumps(vd))

bulk = {"pnpm": ["12.3.4", "11.26.0", "11.9.0"], "react-grab": ["0.2.0"], "react-doctor": ["0.9.13"], "lodash": ["4.17.15"]}
adv = post("https://registry.npmjs.org/-/npm/v1/security/advisories/bulk", bulk)
result["advisories_bulk"] = adv
print("== ADVISORIES bulk query", json.dumps(bulk))
for n, lst in adv.items():
    print("  ", n, [(a.get("github_advisory_id") or a.get("url"), a.get("severity"), a.get("vulnerable_versions")) for a in lst])

with open(OUT, "w") as f:
    json.dump(result, f, indent=1)
print("WROTE", OUT)
