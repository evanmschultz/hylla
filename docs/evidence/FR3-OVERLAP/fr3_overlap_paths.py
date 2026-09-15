import json, pathlib, collections
root = pathlib.Path("/Users/evanschultz/Developer/hylla/hylla/main/docs/cascades")
FR = ["crates/hylla-cli/src/cmd/ingest.rs", "crates/hylla-ingest/src/pipeline.rs",
      "crates/hylla-cli/tests/finalize_recovery.rs", "crates/hylla-mcp/src/tools/ingest.rs"]
hits = collections.defaultdict(list)
for d in sorted(root.iterdir()):
    if not d.is_dir() or d.name.startswith("60-"):
        continue
    if not d.name[:2].isdigit() or int(d.name[:2]) < 31:
        continue
    for f in sorted(d.glob("*.json")):
        try:
            j = json.loads(f.read_text())
        except Exception:
            continue
        if not isinstance(j, dict):
            continue
        st = j.get("status")
        if st not in ("pending", "in_progress", "blocked"):
            continue
        if j.get("kind") not in ("build", "plan"):
            continue
        for p in j.get("paths") or []:
            if p in FR:
                hits[p].append("%s:%s(%s,%s)" % (d.name[:2], j.get("id"), j.get("kind"), st))
for p in FR:
    print(p, len(hits[p]))
    for h in hits[p]:
        print("   ", h)
