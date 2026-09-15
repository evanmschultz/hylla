import json, urllib.request, datetime
now = datetime.datetime.now(datetime.timezone.utc)
cut = now - datetime.timedelta(hours=72)
print("NOW", now.isoformat(), "CUTOFF", cut.isoformat())
for n in ["zod", "react", "vite", "@types/node", "knip"]:
    req = urllib.request.Request("https://registry.npmjs.org/" + n.replace("/", "%2F"), headers={"User-Agent": "pfip-probe", "Accept": "application/json"})
    doc = json.load(urllib.request.urlopen(req, timeout=60))
    t = doc["time"]
    lat = doc["dist-tags"]["latest"]
    lt = datetime.datetime.fromisoformat(t[lat].replace("Z", "+00:00"))
    young = sorted([(v, t[v]) for v in doc["versions"] if datetime.datetime.fromisoformat(t[v].replace("Z", "+00:00")) > cut], key=lambda x: x[1])
    print(n, "latest", lat, t[lat], "age_h", round((now - lt).total_seconds() / 3600, 1), "young:", young[-6:])
