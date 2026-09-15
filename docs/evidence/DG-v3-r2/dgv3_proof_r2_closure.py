import json, glob, os, sys

D = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/38-2026-09-08-dogfood-assembly"
recs = {}
for p in glob.glob(os.path.join(D, "*.json")):
    try:
        r = json.load(open(p))
    except Exception as e:
        print("BADJSON", p, e)
        continue
    if isinstance(r, dict) and "id" in r:
        recs[r["id"]] = r

ROOT = "DG-v3"
def chain(i):
    seen = []
    while i and i in recs and i not in seen:
        seen.append(i)
        i = recs[i].get("parent")
    return seen

def is_live(r):
    return r.get("status") != "failed" and not r.get("superseded_by")

desc = [i for i, r in recs.items() if i != ROOT and ROOT in chain(i)]
live_desc = sorted(i for i in desc if is_live(recs[i]))
print("DESCENDANTS all:", len(desc), "live:", len(live_desc))
for i in live_desc:
    r = recs[i]
    print("  ", i, r.get("kind"), r.get("structural_type"), r.get("status"), "parent=", r.get("parent"), "outcome=", (r.get("outcome") or {}).get("verdict"))
dead = sorted(set(desc) - set(live_desc))
print("DESCENDANTS retired:", dead)

targets = set(live_desc)
twins = sorted(i for i, r in recs.items() if r.get("kind", "").startswith("qa") and r.get("target_id") in targets)
print("TWINS targeting live descendants:", len(twins))
bb = set(recs[ROOT].get("blocked_by", []))
closure = set(live_desc) | set(twins)
for t in twins:
    r = recs[t]
    print("  ", t, "target=", r.get("target_id"), "status=", r.get("status"), "sup=", r.get("superseded_by"), "verdict=", (r.get("outcome") or {}).get("verdict"), "inBB=", t in bb)

print("BLOCKED_BY count:", len(bb))
for b in sorted(bb):
    r = recs.get(b)
    if not r:
        print("  MISSING", b); continue
    print("  ", b, "status=", r.get("status"), "target=", r.get("target_id"), "tgt_status=", recs.get(r.get("target_id"), {}).get("status"), "tgt_sup=", recs.get(r.get("target_id"), {}).get("superseded_by"), "verdict=", (r.get("outcome") or {}).get("verdict"))

print("BB not in closure:", sorted(bb - closure))
print("closure not in BB:", sorted(closure - bb))

print("LIVE DROPLET build-QA coverage:")
for i in live_desc:
    r = recs[i]
    if r.get("kind") != "build":
        continue
    tw = [t for t in twins if recs[t].get("target_id") == i and "build-qa" in t]
    livetw = [t for t in tw if recs[t].get("status") != "failed" and not recs[t].get("superseded_by")]
    print("  ", i, "status=", r.get("status"), "twins=", tw, "non-failed=", livetw, "non-failed-in-BB=", [t for t in livetw if t in bb], "proof_live=", any("proof" in t for t in livetw), "fals_live=", any("falsification" in t for t in livetw))

print("DG-v3 own twins:")
for i, r in recs.items():
    if r.get("target_id") == ROOT:
        print("  ", i, r.get("status"), (r.get("outcome") or {}).get("verdict"), r.get("superseded_by"))

for k in ["DG-SEAL-v2", "DG-v2", "DG-1c-v2", "DG-1e-v3", "DG-1c-REGRESSION", "DG-1c-DOC", "DG-3-v2", "DG-4", "DG-5", "DG-2d", "DG-6", "DG-HARNESS-DEFAULTS", "DG-AUDITKEY-v3", "DG-3M", "DG-7", "DG-7P", "DG-1d"]:
    r = recs.get(k)
    print("NODE", k, None if not r else (r.get("kind"), r.get("status"), r.get("parent"), r.get("superseded_by"), (r.get("outcome") or {}).get("verdict")))

print("PARENTLESS non-QA:", sorted(i for i, r in recs.items() if not r.get("parent") and not r.get("kind", "").startswith("qa")))
