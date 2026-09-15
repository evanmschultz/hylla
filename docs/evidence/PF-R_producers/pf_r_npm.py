import json, re, sys, urllib.request, urllib.parse, datetime, concurrent.futures as cf

LOCK = "/Users/evanschultz/Developer/hylla/hylla/main/app/pnpm-lock.yaml"
OUT = "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/"

now = datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0)
cutoff = now - datetime.timedelta(hours=72)

lines = open(LOCK).read().split("\n")
sec = None
pkgs, snaps, direct = [], [], []
cur_imp_dep = None
for i, ln in enumerate(lines):
    if re.match(r"^[a-z]+:", ln):
        sec = ln.split(":")[0]
        continue
    if sec in ("packages", "snapshots"):
        m = re.match(r"^  ('?)(.+?)\1:\s*(\{\})?$", ln)
        if m and not ln.startswith("   "):
            key = m.group(2)
            (pkgs if sec == "packages" else snaps).append((i + 1, key))
    if sec == "importers":
        m = re.match(r"^      '?([^':]+)'?:$", ln)
        if m:
            cur_imp_dep = (i + 1, m.group(1))
        m2 = re.match(r"^        specifier: (.+)$", ln)
        if m2 and cur_imp_dep:
            spec = m2.group(1)
        m3 = re.match(r"^        version: (.+)$", ln)
        if m3 and cur_imp_dep:
            direct.append((cur_imp_dep[0], cur_imp_dep[1], spec, m3.group(1)))
            cur_imp_dep = None

def split_key(k):
    at = k.rfind("@", 1) if not k.startswith("@") else k.find("@", 1)
    return k[:at], k[at + 1:]

resolved = {}
for ln, k in pkgs:
    n, v = split_key(k)
    resolved.setdefault(n, []).append((v, ln))

SEMVER = re.compile(r"^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?(?:\+[0-9A-Za-z.-]+)?$")
def parse(v):
    m = SEMVER.match(v)
    if not m:
        return None
    return (int(m.group(1)), int(m.group(2)), int(m.group(3)), m.group(4))

def caret_compat(cur, cand):
    if cur[0] > 0:
        return cand[0] == cur[0]
    if cur[1] > 0:
        return cand[0] == 0 and cand[1] == cur[1]
    return cand[:3] == cur[:3]

def fetch(name):
    url = "https://registry.npmjs.org/" + urllib.parse.quote(name, safe="@")
    url = url.replace("@", "@", 1)
    if name.startswith("@"):
        url = "https://registry.npmjs.org/" + name.replace("/", "%2F")
    for attempt in range(4):
        try:
            with urllib.request.urlopen(urllib.request.Request(url, headers={"Accept": "application/json"}), timeout=60) as r:
                return url, json.load(r), None
        except Exception as e:
            err = repr(e)
    return url, None, err

def iso(t):
    return datetime.datetime.fromisoformat(t.replace("Z", "+00:00"))

rows = []
meta_digest = {}
with cf.ThreadPoolExecutor(16) as ex:
    futs = {ex.submit(fetch, n): n for n in resolved}
    for f in cf.as_completed(futs):
        n = futs[f]
        url, doc, err = f.result()
        if doc is None:
            for v, ln in resolved[n]:
                rows.append({"name": n, "cur": v, "lock_line": ln, "url": url, "error": err})
            continue
        times = doc.get("time", {})
        versions = doc.get("versions", {})
        stables = []
        for ver, vd in versions.items():
            p = parse(ver)
            if p and p[3] is None and ver in times:
                stables.append((p, ver, iso(times[ver]), vd.get("deprecated")))
        stables.sort()
        tags = doc.get("dist-tags", {})
        meta_digest[n] = {"url": url, "modified": times.get("modified"), "dist_tags": tags,
                          "time": {v: times.get(v) for v in list(versions)}, "deprecated": {v: vd.get("deprecated") for v, vd in versions.items() if vd.get("deprecated")},
                          "unpublished": times.get("unpublished")}
        for v, ln in resolved[n]:
            cp = parse(v)
            r = {"name": n, "cur": v, "lock_line": ln, "url": url}
            r["cur_time"] = times.get(v)
            r["cur_deprecated"] = (versions.get(v) or {}).get("deprecated")
            r["cur_present"] = v in versions
            r["cur_prerelease"] = bool(cp and cp[3])
            elig = [s for s in stables if s[2] <= cutoff and not s[3]]
            young = [s for s in stables if s[2] > cutoff]
            r["latest_tag"] = tags.get("latest")
            r["latest_tag_time"] = times.get(tags.get("latest", ""))
            if elig:
                top = elig[-1]
                r["cand_any"] = top[1]; r["cand_any_time"] = times[top[1]]
            if cp:
                inr = [s for s in elig if caret_compat(cp, s[0])]
                if inr:
                    r["cand_inrange"] = inr[-1][1]; r["cand_inrange_time"] = times[inr[-1][1]]
                r["young_newer"] = [(s[1], times[s[1]]) for s in young if s[0][:3] > cp[:3]]
                r["deprecated_newer_skipped"] = [s[1] for s in stables if s[3] and s[0][:3] > cp[:3] and s[2] <= cutoff][-3:]
            rows.append(r)

for r in rows:
    if "error" in r:
        r["disp"] = "UNKNOWN-FETCH"; continue
    ca = r.get("cand_any"); ci = r.get("cand_inrange"); cur = r["cur"]
    if r["cur_prerelease"]:
        r["disp"] = "PRERELEASE"
    elif ca == cur:
        r["disp"] = "CURRENT"
    elif ci and parse(ci)[:3] > parse(cur)[:3]:
        r["disp"] = "BEHIND-IN-RANGE"
    elif ca and parse(ca)[:3] > parse(cur)[:3]:
        r["disp"] = "BEHIND-MAJOR-ONLY"
    elif ca and parse(ca)[:3] < parse(cur)[:3]:
        r["disp"] = "AHEAD-OF-ELIGIBLE"
    else:
        r["disp"] = "UNKNOWN"
    if r.get("cur_time"):
        r["cur_age_h"] = round((now - iso(r["cur_time"])).total_seconds() / 3600, 1)

json.dump({"verified_utc": now.isoformat(), "cutoff_utc": cutoff.isoformat(), "packages_keys": len(pkgs),
           "snapshot_keys": len(snaps), "unique_names": len(resolved), "direct": direct, "rows": rows,
           "snapshots": snaps}, open(OUT + "pf_r_npm_rows.json", "w"), indent=1)
json.dump(meta_digest, open(OUT + "pf_r_npm_meta.json", "w"))
from collections import Counter
print("verified_utc", now.isoformat(), "cutoff", cutoff.isoformat())
print("packages_keys", len(pkgs), "snapshot_keys", len(snaps), "unique_names", len(resolved), "direct", len(direct), "rows", len(rows))
print(Counter(r["disp"] for r in rows))
