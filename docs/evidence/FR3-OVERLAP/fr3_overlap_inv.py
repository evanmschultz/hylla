import json, pathlib, sys, collections
root = pathlib.Path("/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades")
mode = sys.argv[1] if len(sys.argv) > 1 else "summary"
for d in sorted(root.iterdir()):
    if not d.is_dir():
        continue
    st = collections.Counter()
    rows = []
    for f in sorted(d.glob("*.json")):
        try:
            j = json.loads(f.read_text())
        except Exception as e:
            print("UNREADABLE", f, e); continue
        if not isinstance(j, dict):
            continue
        st[j.get("status")] += 1
        rows.append(j)
    if mode == "summary":
        lb = sum(1 for j in rows if j.get("kind") == "build" and j.get("status") in ("pending", "in_progress"))
        hb = sum(1 for j in rows if j.get("status") == "blocked")
        print(d.name, dict(st), "live_build=%d held=%d" % (lb, hb))
    elif mode == "held":
        for j in rows:
            if j.get("status") == "blocked":
                print(d.name, j.get("id"), j.get("kind"), j.get("paths"))
    elif mode == "c60" and d.name.startswith("60-"):
        for j in rows:
            print(j.get("id"), j.get("kind"), j.get("structural_type"), j.get("status"), j.get("parent"), j.get("blocked_by"), j.get("paths"), "outcome=" + str((j.get("outcome") or {}).get("verdict")), "comments=%d" % len(j.get("comments") or []))
