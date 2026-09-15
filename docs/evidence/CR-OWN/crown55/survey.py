import json, pathlib, collections
root = pathlib.Path("/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades")
for d in sorted(root.iterdir()):
    if not d.is_dir():
        continue
    st = collections.Counter()
    builds = []
    latest = ""
    for f in d.glob("*.json"):
        try:
            j = json.loads(f.read_text())
        except Exception as e:
            print("UNREADABLE", f, e); continue
        if not isinstance(j, dict) or "id" not in j:
            continue
        st[j.get("status")] += 1
        for c in j.get("comments") or []:
            latest = max(latest, c.get("ts") or "")
        o = j.get("outcome") or {}
        latest = max(latest, (o.get("ts") if isinstance(o, dict) else "") or "")
        if j.get("kind") == "build" and j.get("status") in ("pending", "in_progress", "blocked"):
            builds.append((j["id"], j["status"], len(j.get("paths") or [])))
    nonterm = sum(v for k, v in st.items() if k not in ("complete", "failed", "superseded", "cancelled"))
    if nonterm:
        print(f"{d.name} | {dict(st)} | last_ts={latest} | open_builds={builds}")
    else:
        print(f"{d.name} | all-terminal {dict(st)}")
