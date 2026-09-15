import json, datetime, hashlib, re
OUT = "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/"
d = json.load(open(OUT + "pf_r_ledger2.json"))
now = datetime.datetime.fromisoformat(d["verified_utc"])
def age(t): return "%.1f" % ((now - datetime.datetime.fromisoformat(t.replace("Z", "+00:00"))).total_seconds() / 3600) if t else "-"
def pv(v): m = re.match(r"^(\d+)\.(\d+)\.(\d+)", v); return (int(m[1]), int(m[2]), int(m[3]))
HOLD = {
 "CURRENT": "none",
 "BUMP-WITHIN-SPEC": "PROPOSE bump to cand_under_constraints; no hold",
 "SPEC-BLOCKED": "HOLD: newest eligible is a major outside package.json specifier; trigger=PF-I major-upgrade decision (re-eval 2026-10-11)",
 "REFRESHABLE-UNDER-PARENTS": "PROPOSE lockfile re-resolution to cand_under_constraints (satisfies every parent range); no hold",
 "PARENT-BLOCKED": "HOLD: newer eligible excluded by parent range(s) in blocked_by; trigger=bump of the named parent(s)",
 "OVERRIDE-PINNED": "HOLD: app/pnpm-workspace.yaml:8-11 override (react-scan@0.5.7 transitives declare unpublished versions); trigger=react-scan upgrade or removal",
 "PRERELEASE-NO-STABLE-LINE": "HOLD: upstream ships no stable release in the line the parent requires; trigger=upstream stable or parent bump",
 "NO-ELIGIBLE-STABLE": "HOLD: every published version deprecated by upstream; trigger=parent drops dependency",
}
rows = sorted(d["rows"], key=lambda r: r["lock_line"])
hdr = ["lock_line", "name", "resolved", "resolved_published_utc", "direct", "constraints", "cand_under_constraints", "cand_uc_published_utc", "cand_uc_age_h",
       "newest_eligible_stable", "newest_published_utc", "newest_age_h", "newer_stable_under_72h", "deprecated_current", "advisories_current", "security_fix_min", "disposition", "blocked_by", "hold_or_action", "registry_url"]
out = ["\t".join(hdr)]
for r in rows:
    disp = r["disp2"]; base = disp.replace("SECURITY-", "")
    cons = ";".join("%s=%s" % (p, rg) for p, rg in r["parents"])
    act = HOLD[base]
    if disp.startswith("SECURITY-"):
        act = "SECURITY: move to >= %s (published %s, age_h %s, >72h so no exception needed); then %s" % (r.get("sec_fix"), r.get("sec_fix_time"), r.get("sec_fix_age_h"), act)
    na = r.get("cand_any")
    if base in ("BUMP-WITHIN-SPEC", "CURRENT") and r["direct"] and na and r.get("cand_under_parents") and pv(na) > pv(r["cand_under_parents"]):
        act += " | MAJOR AVAILABLE %s outside specifier: HOLD pending PF-I decision, trigger re-eval 2026-10-11" % na
    out.append("\t".join(str(x) for x in [r["lock_line"], r["name"], r["cur"], r.get("cur_time"), "Y" if r["direct"] else "N", cons,
        r.get("cand_under_parents"), r.get("cand_under_parents_time"), age(r.get("cand_under_parents_time")),
        na, r.get("cand_any_time"), age(r.get("cand_any_time")), ",".join(v for v, t in r.get("young_newer", [])) or "-",
        (r.get("cur_deprecated") or "-")[:80], ",".join("%s(%s)" % (a[0], a[2]) for a in r["cur_adv"]) or "none", r.get("sec_fix") or "-", disp,
        ";".join("%s=%s" % b for b in r["blocked_by"]) or "-", act, r["url"]]))
txt = "\n".join(out) + "\n"
open(OUT + "pf_r_ledger.tsv", "w").write(txt)
print("rows", len(rows), "sha256", hashlib.sha256(txt.encode()).hexdigest(), "bytes", len(txt))
for r in rows:
    if r["disp2"].startswith("SECURITY") or r["disp2"] in ("OVERRIDE-PINNED", "PRERELEASE-NO-STABLE-LINE", "NO-ELIGIBLE-STABLE"):
        print(r["disp2"], r["name"], r["cur"], "L%d" % r["lock_line"], "parents:", r["parents"][:4], "cand_uc:", r.get("cand_under_parents"), "newest:", r.get("cand_any"), "blocked_by:", r["blocked_by"][:3])
