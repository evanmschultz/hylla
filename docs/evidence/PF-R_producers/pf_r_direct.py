import json
OUT = "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/"
d = json.load(open(OUT + "pf_r_ledger.json"))
by = {}
for r in d["rows"]:
    by.setdefault(r["name"], []).append(r)
print("verified_utc", d["verified_utc"], "cutoff", d["cutoff_utc"])
print("name|specifier|resolved(lock)|resolved_published|cand_same_line(published,age_h)|cand_newest(published,age_h)|latest_tag(age_h)|disp|adv_on_current|young_newer")
for ln, name, spec, ver in d["direct"]:
    base = ver.split("(")[0]
    r = next((x for x in by.get(name, []) if x["cur"] == base), None)
    if not r:
        print(name, spec, ver, "NO-ROW"); continue
    yn = ",".join(v for v, t in r.get("young_newer", []))
    print("|".join(str(x) for x in [name, spec, ver + " L%d" % ln, r.get("cur_time"),
        "%s(%s,%s)" % (r.get("cand_inrange"), r.get("cand_inrange_time"), r.get("cand_inrange_age_h")),
        "%s(%s,%s)" % (r.get("cand_any"), r.get("cand_any_time"), r.get("cand_any_age_h")),
        "%s(%s)" % (r.get("latest_tag"), r.get("latest_age_h")), r["disp"],
        ";".join(a[0] for a in r["cur_adv"]) or "none", yn or "-"]))
