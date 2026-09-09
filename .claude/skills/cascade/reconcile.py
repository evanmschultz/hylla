"""Which non-terminal droplets already have their work in HEAD?

THE FAILURE THIS EXISTS TO CATCH, measured 2026-09-08: six droplets dispatched in one wave came back
"already built, no edit owed". Closing a node is a manual orchestrator verb, so code lands and the
node stays open; `ready.py` then keeps offering it because it asks only "not terminal, blockers
complete" and never "is this in the tree already". The cost is a full builder cycle per stale node,
and the finding arrives at the LAST possible moment instead of the first.

THE SIGNAL: commits touching the node's declared `paths` that are NEWER than the node's own creation.
That is evidence a builder already worked this scope, never proof the acceptance is discharged — two
droplets can share a file legitimately. So this REPORTS SUSPECTS for a human to close; it writes
nothing and decides nothing.

A node with no `paths` is UNDECIDABLE here and is reported as such rather than passed over silently —
an absent path list is exactly the hollow-record defect that lets work go untracked, so it must stay
visible instead of reading as "nothing to see".
"""

import json
import os
import subprocess
import sys

BASE = "docs/cascades"
want = sys.argv[1] if len(sys.argv) > 1 else ""

TERMINAL = ("complete", "failed")


def commits_touching(paths, since_iso):
    """Commits after `since_iso` touching any of `paths`. Empty list is a real answer."""
    if not paths:
        return None
    cmd = ["git", "log", "--oneline", f"--since={since_iso}", "--"] + list(paths)
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.returncode != 0:
        return None
    return [ln for ln in r.stdout.splitlines() if ln.strip()]


suspects, undecidable, clean = [], [], 0

for d in sorted(os.listdir(BASE)):
    p = os.path.join(BASE, d)
    if not os.path.isdir(p) or (want and want not in d):
        continue
    for f in sorted(os.listdir(p)):
        if not f.endswith(".json"):
            continue
        try:
            n = json.load(open(os.path.join(p, f)))
        except Exception:
            continue
        if n.get("kind") != "build" or n.get("status") in TERMINAL:
            continue

        # ANCHOR, best available. `created` is authoritative once node.py stamps it. Older records
        # predate that, and `docs/cascades/` is not version controlled, so there is no git history to
        # recover it from — the earliest COMMENT is then the oldest thing the record itself knows.
        # File mtime is the last resort and is deliberately last: it moves on every write, so it
        # UNDER-reports rather than inventing a suspect.
        created = n.get("created") or ""
        if not created:
            tss = sorted(c.get("ts", "") for c in (n.get("comments") or []) if c.get("ts"))
            created = tss[0] if tss else ""
        anchor = "created" if n.get("created") else ("earliest comment" if created else "mtime")
        if not created:
            try:
                import datetime
                created = datetime.datetime.fromtimestamp(
                    os.path.getmtime(os.path.join(p, f))).strftime("%Y-%m-%d")
            except OSError:
                pass

        paths = n.get("paths") or []
        if not paths or not created:
            undecidable.append((d, n["id"], "no paths" if not paths else "no time anchor"))
            continue

        hits = commits_touching(paths, created)
        if hits is None:
            undecidable.append((d, n["id"], "git log failed"))
        elif hits:
            suspects.append((d, n["id"], n.get("status"), len(hits), hits[0], anchor))
        else:
            clean += 1

print(f"SUSPECT already-built: {len(suspects)}   undecidable: {len(undecidable)}   "
      f"no landed commits: {clean}\n")

print("=== SUSPECTS — commits touching declared paths landed AFTER the node was created ===")
print("Verify each against acceptance before closing; a shared file is not a discharge.")
for d, nid, st, cnt, newest, anchor in suspects:
    print(f"  {nid:32} [{st}] {cnt} commit(s) since {anchor}  newest: {newest}")

if undecidable:
    print("\n=== UNDECIDABLE — cannot be checked, which is itself the finding ===")
    for d, nid, why in undecidable:
        print(f"  {nid:32} {why}")
