import json, re, datetime
OUT = "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/"
d = json.load(open(OUT + "pf_r_npm_rows.json"))
meta = json.load(open(OUT + "pf_r_npm_meta.json"))
adv = json.load(open(OUT + "pf_r_adv.json"))
now = datetime.datetime.fromisoformat(d["verified_utc"])
cutoff = datetime.datetime.fromisoformat(d["cutoff_utc"])
SEM = re.compile(r"^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?")
def pv(v):
    m = SEM.match(v)
    pre = m.group(4)
    return (int(m.group(1)), int(m.group(2)), int(m.group(3)), 0 if pre else 1, pre or "")
def cmp_ok(v, c):
    m = re.match(r"^(>=|<=|>|<|=)?\s*(\S+)$", c)
    op, t = m.group(1) or "=", m.group(2)
    a, b = pv(v), pv(t)
    return {">=": a >= b, "<=": a <= b, ">": a > b, "<": a < b, "=": a == b}[op]
def satisfies(v, rng):
    for alt in rng.split("||"):
        parts = re.findall(r"(?:>=|<=|>|<|=)?\s*\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?", alt)
        if parts and all(cmp_ok(v, p.replace(" ", "")) for p in parts):
            return True
    return False
def iso(t): return datetime.datetime.fromisoformat(t.replace("Z", "+00:00"))
def age(t): return round((now - iso(t)).total_seconds() / 3600, 1) if t else None

res = adv["result"]
rows = d["rows"]
out = []
for r in rows:
    n, cur = r["name"], r["cur"]
    hits = res.get(n, [])
    cur_adv = [a for a in hits if satisfies(cur, a["vulnerable_versions"])]
    r["cur_adv"] = [(a["url"].rsplit("/", 1)[-1], a["severity"], a["vulnerable_versions"]) for a in cur_adv]
    for k in ("cand_any", "cand_inrange"):
        if r.get(k):
            r[k + "_adv"] = [a["url"].rsplit("/", 1)[-1] for a in hits if satisfies(r[k], a["vulnerable_versions"])]
    # security fix: minimal stable >= cur (same caret line first) not matched by any cur_adv advisory
    if cur_adv:
        times = meta[n]["time"]
        cands = sorted([v for v in times if v and SEM.match(v) and not SEM.match(v).group(4) and pv(v) > pv(cur)], key=pv)
        fix = next((v for v in cands if not any(satisfies(v, a["vulnerable_versions"]) for a in cur_adv)), None)
        r["sec_fix"] = fix; r["sec_fix_time"] = times.get(fix) if fix else None
        r["sec_fix_age_h"] = age(times.get(fix)) if fix else None
    r["cand_any_age_h"] = age(r.get("cand_any_time")); r["cand_inrange_age_h"] = age(r.get("cand_inrange_time"))
    r["latest_age_h"] = age(r.get("latest_tag_time"))
json.dump(d, open(OUT + "pf_r_ledger.json", "w"), indent=1)
from collections import Counter
print(Counter(r["disp"] for r in rows))
print("rows with advisory on CURRENT:", sum(1 for r in rows if r["cur_adv"]))
for r in rows:
    if r["cur_adv"]:
        print("CURADV", r["name"], r["cur"], "L%d" % r["lock_line"], r["cur_adv"], "fix", r.get("sec_fix"), r.get("sec_fix_time"), "age_h", r.get("sec_fix_age_h"), "cand_inrange", r.get("cand_inrange"), r.get("cand_inrange_adv"), "cand_any", r.get("cand_any"), r.get("cand_any_adv"))
for r in rows:
    if r["disp"] in ("PRERELEASE", "UNKNOWN", "AHEAD-OF-ELIGIBLE") or not r.get("cur_present", True) or r.get("cur_deprecated"):
        print("SPECIAL", r["disp"], r["name"], r["cur"], "present", r.get("cur_present"), "dep", (r.get("cur_deprecated") or "")[:100], "cand_any", r.get("cand_any"), "latest", r.get("latest_tag"))
