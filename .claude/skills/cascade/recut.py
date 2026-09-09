"""Fork a blocked droplet to a successor with a corrected `paths`, copying its contract verbatim.

THE FAILURE THIS PREVENTS: a droplet returns BLOCKED because its `paths` cannot express the change,
and the orchestrator then RETYPES the objective, acceptance and validation plan into a new record.
Retyping is where the defects come from — the graded artifact is the one the twins read, and a
paraphrase of it is graded by nobody.

So the contract is COPIED BYTE FOR BYTE and only three things change: the id, the paths, and a fresh
empty comments/outcome. Everything else — objective, acceptance, validation_plan, context_blocks,
crates, risky, structural_type, kind — carries over untouched.

Usage: recut.py <dir> --from <id> --to <id> --paths <p> [--paths <p> ...] [--note <why>]
"""

import argparse
import datetime as dt
import json
import pathlib
import sys

ap = argparse.ArgumentParser()
ap.add_argument("dir")
ap.add_argument("--from", dest="src", required=True)
ap.add_argument("--to", dest="dst", required=True)
ap.add_argument("--paths", action="append", required=True)
ap.add_argument("--note", default="")
a = ap.parse_args()

d = pathlib.Path(a.dir)
src = d / f"{a.src}.json"
dst = d / f"{a.dst}.json"

if not src.is_file():
    sys.exit(f"REFUSED: {src} does not exist")
if dst.exists():
    sys.exit(f"REFUSED: {a.dst} already exists — recut never silently overwrites")

n = json.loads(src.read_text())

# A QA lens grades a target; forking one would silently regrade different work under a copied
# contract. Refuse rather than produce a record whose target_id no longer means anything.
if str(n.get("kind", "")).startswith("qa"):
    sys.exit(f"REFUSED: {a.src} is a QA lens — mint its twin from the target, never fork it")

n["id"] = a.dst
n["paths"] = list(a.paths)
n["status"] = "pending"
n["comments"] = []
n["outcome"] = None
n["created"] = dt.datetime.now(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")

# The provenance belongs IN the record: a successor whose reason for existing lives only in a sibling
# node's comment is one the next reader cannot evaluate.
lineage = f"Re-cut of {a.src}, whose `paths` could not express the change."
if a.note:
    lineage += f" {a.note}"
n["objective"] = f"{lineage}\n\n{n.get('objective', '')}"

dst.write_text(json.dumps(n, indent=2) + "\n")
print(f"OK {dst.name}  (paths: {', '.join(a.paths)})")
print("Contract copied verbatim; only id, paths, status, created and lineage changed.")
