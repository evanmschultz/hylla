"""Which docs/evidence files is nothing pointing at?

Evidence is a DATED MEASUREMENT, frozen at a SHA — a third category beside normative docs and
state. It earns its place only while something cites it. An uncited measurement is not evidence,
it is residue, and the failure mode is that someone later reads a stale one as current state.

CITED means: named by any tracked .md/.rs/.py outside docs/evidence itself, or by any cascade
record. Records count because a node's validation_plan may be the only thing that needs the file.

Prints the orphan list; deletes NOTHING. Deletion is the caller's, under §12.
"""

import json
import os
import pathlib
import re
import subprocess

REPO = pathlib.Path(".").resolve()
EV = REPO / "docs" / "evidence"

files = sorted(p for p in EV.rglob("*") if p.is_file())
names = {p.name: p for p in files}

# Everything that could cite one, excluding evidence itself.
haystack = []
tracked = subprocess.run(["git", "ls-files"], capture_output=True, text=True).stdout.split()
for rel in tracked:
    if rel.startswith("docs/evidence/"):
        continue
    if rel.endswith((".md", ".rs", ".py", ".toml", ".json", ".sh", ".ts")):
        try:
            haystack.append((REPO / rel).read_text(errors="replace"))
        except Exception:
            pass

cas = REPO / "docs" / "cascades"
if cas.is_dir():
    for d in cas.iterdir():
        if d.is_dir():
            for f in d.glob("*.json"):
                try:
                    haystack.append(f.read_text(errors="replace"))
                except Exception:
                    pass

blob = "\n".join(haystack)
cited = {n for n in names if re.search(re.escape(n), blob)}
orphans = [names[n] for n in sorted(set(names) - cited)]

# A LENS VERDICT IS ORPHANED BY CONSTRUCTION AND MUST NOT BE SWEPT. `node.py outcome
# --evidence-file` and `sol_record.py` embed the verdict TEXT into the record; neither writes the
# PATH. So freshly-landed evidence has no citation anywhere and looks exactly like residue. The
# first run of this script listed today's lens verdicts as deletable — measure the tool's universe
# before trusting its answer.
#
# AGE IS THE DISCRIMINATOR, not citation alone: residue is old AND uncited. Anything recent is
# held back for a human read regardless.
import time  # noqa: E402

RECENT_DAYS = 3
cutoff = time.time() - RECENT_DAYS * 86400
recent = [p for p in orphans if p.stat().st_mtime >= cutoff]
orphans = [p for p in orphans if p.stat().st_mtime < cutoff]
print(f"held back as RECENT (< {RECENT_DAYS}d, uncited by construction): {len(recent)}")

print(f"evidence files: {len(files)}   cited: {len(cited)}   ORPHANED: {len(orphans)}")
print()
by_ext = {}
total_bytes = 0
for p in orphans:
    by_ext[p.suffix] = by_ext.get(p.suffix, 0) + 1
    total_bytes += p.stat().st_size
print("orphans by extension:", dict(sorted(by_ext.items(), key=lambda x: -x[1])))
print(f"orphan bytes: {total_bytes // 1024} KiB")
print()
print("=== ORPHAN LIST (nothing in the repo or any record names these) ===")
for p in orphans:
    print(" ", p.relative_to(REPO))
