import json, glob
D = "/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades/45-2026-09-08-workflow-autonomy"
recs = {json.load(open(p))["id"]: json.load(open(p)) for p in glob.glob(D + "/*.json")}
for i, n in sorted(recs.items()):
    if not n.get("discharged"): continue
    o = n.get("outcome") or {}
    d = n["discharged"]
    t = n.get("target_id") or i.split("-plan-qa-")[0]
    tw = {k: (recs.get(k, {}).get("status"), (recs.get(k, {}).get("outcome") or {}).get("ts")) for k in recs if k.startswith(t + "-plan-qa-")}
    tgt = recs.get(t, {})
    amends = [c.get("ts") for c in tgt.get("comments") or []]
    print(i, "outcome_ts", o.get("ts"), "disch_ts", d.get("ts"), "ORDER-OK" if (o.get("ts") or "") <= d.get("ts", "") else "DISCHARGE-PRECEDES-OUTCOME")
    print("   twins", tw)
    print("   target created", tgt.get("created"), "updated", tgt.get("updated"), "comment ts", amends[-3:])
    print("   repaired:", (d.get("repaired") or "")[:300])
    print("   residual:", (d.get("residual") or "")[:200])
