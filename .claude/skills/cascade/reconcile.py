"""Which non-terminal droplets already have their work in HEAD?

THE FAILURE THIS EXISTS TO CATCH: a droplet whose work already landed keeps being offered for
dispatch, because closing a node is a manual verb and `ready.py` asks only "not terminal, blockers
complete" — never "is this in the tree already". The cost is a full builder cycle per stale node,
and the finding then arrives inside a builder instead of before one.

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


def _git_add_date(record_path):
    """When this record FIRST appeared in git, or None.

    Records are gitignored now, but they were tracked until `1f90568b`, so ~92% of them still have a
    real add-date reachable through history. That beats every other anchor: it is the true planning
    moment, where mtime is merely the last time anything wrote the file.
    """
    r = subprocess.run(
        ["git", "log", "--diff-filter=A", "--format=%ad", "--date=short", "--", record_path],
        capture_output=True, text=True)
    if r.returncode != 0:
        return None
    dates = [ln.strip() for ln in r.stdout.splitlines() if ln.strip()]
    return dates[-1] if dates else None  # oldest add wins; a re-add is not the birth


def _anchor(record_path, node):
    """(date, label) for 'when was this planned' — best source first.

    ORDER MATTERS AND IS THE WHOLE ACCURACY STORY. mtime moves on every write, so a node commented
    on today looks planned today and its landed work falls outside the window — that is why a
    mtime-anchored run measured a 75% false-positive rate. Prefer the stamp, then git's add-date,
    then the record's own oldest comment, and treat mtime as the last resort it is.
    """
    if node.get("created"):
        return node["created"], "created"
    added = _git_add_date(record_path)
    if added:
        return added, "git add-date"
    tss = sorted(c.get("ts", "") for c in (node.get("comments") or []) if c.get("ts"))
    if tss and tss[0]:
        return tss[0], "earliest comment"
    try:
        import datetime
        return (datetime.datetime.fromtimestamp(os.path.getmtime(record_path))
                .strftime("%Y-%m-%d"), "mtime")
    except OSError:
        return "", "none"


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

        created, anchor = _anchor(os.path.join(p, f), n)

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
