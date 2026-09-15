import json, pathlib, sys
root = pathlib.Path("/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades")
LIVE = "37 38 39 41 44 45 46 47 48 50 51 52 53 54 55 56 57 58 59 60".split()
targets = sys.argv[1:]
for d in sorted(root.iterdir()):
    if not d.is_dir() or d.name.split("-")[0] not in LIVE:
        continue
    for f in sorted(d.glob("*.json")):
        try:
            j = json.loads(f.read_text())
        except Exception:
            continue
        if not isinstance(j, dict):
            continue
        ps = j.get("paths") or []
        hits = [p for p in ps if any(t in p for t in targets)]
        if hits and j.get("status") not in ("complete", "failed"):
            print(f"{d.name.split('-')[0]} {j.get('id')} kind={j.get('kind')} status={j.get('status')} hits={hits}")
