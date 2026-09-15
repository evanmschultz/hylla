import json, urllib.request, datetime, base64, re
now = datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0)
cut = now - datetime.timedelta(hours=72)
for name in ("pnpm", "@pnpm/exe"):
    url = "https://registry.npmjs.org/" + name.replace("/", "%2F")
    doc = json.load(urllib.request.urlopen(url, timeout=60))
    t = doc["time"]; tags = doc["dist-tags"]
    print("==", name, url, "dist-tags", {k: v for k, v in tags.items() if not k.startswith("next-") or True})
    def key(v):
        m = re.match(r"^(\d+)\.(\d+)\.(\d+)(-.*)?$", v); return (int(m[1]), int(m[2]), int(m[3]), 0 if m[4] else 1) if m else (0, 0, 0, 0)
    vs = sorted([v for v in doc["versions"] if re.match(r"^(1[12])\.\d+\.\d+", v)], key=key)
    for v in vs[-14:]:
        pt = datetime.datetime.fromisoformat(t[v].replace("Z", "+00:00"))
        print(v, t[v], "age_h=%.1f" % ((now - pt).total_seconds() / 3600), "eligible" if pt <= cut and "-" not in v else "NOT", "deprecated=" + str(doc["versions"][v].get("deprecated")))
    for v in ("11.9.0",):
        if v in doc["versions"]:
            integ = doc["versions"][v]["dist"]["integrity"]
            hexd = base64.b64decode(integ.split("-", 1)[1]).hex()
            print(name, v, "time", t[v], "integrity sha512 hex", hexd, "deprecated", doc["versions"][v].get("deprecated"))
    lines11 = [v for v in vs if v.startswith("11.") and "-" not in v]
    print("newest 11.x stable:", lines11[-1], t[lines11[-1]])
print("verified_utc", now.isoformat(), "cutoff", cut.isoformat())
