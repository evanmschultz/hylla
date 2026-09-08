#!/usr/bin/env python3
"""Same-file droplet pairs that no single cascade can see.

`check_nodes.py` walks ONE directory, and `node.py block` refuses a blocker outside it, so a
collision spanning two cascades is invisible to every existing check AND unorderable once found.
The standing order runs cascades concurrently, so it produces exactly this collision.

Reports WITHIN-cascade pairs too: those are orderable and a fix is a `block` call away.
"""

import json
import pathlib
import sys
from collections import defaultdict

# `blocked` is deliberately absent: a blocked node cannot dispatch, so it is a HELD collision,
# not a live one. Counting it hides which pairs still need a decision behind pairs already
# decided — and holding-by-status is the only instrument available once a collision crosses
# cascades, so the fix would keep reading as the defect.
LIVE = {"pending", "in_progress"}
HELD = {"blocked"}


def candidates(root):
    """Cascades holding an `in_progress` node.

    NOT a liveness test, and must not be used as one: a cascade whose lens died mid-grade
    strands a node `in_progress` forever, so this over-reports badly — measured 23 directories
    where 3 were actually being worked, and the unscoped pair count was 20x the real one. It
    exists to populate the error message, never to pick a scope.
    """
    out = []
    for d in sorted(pathlib.Path(root).iterdir()):
        if not d.is_dir():
            continue
        for f in d.glob("*.json"):
            try:
                j = json.loads(f.read_text(encoding="utf-8"))
            except (json.JSONDecodeError, OSError):
                continue
            if j.get("status") == "in_progress":
                out.append(d.name)
                break
    return out


def load(root, only):
    nodes = {}
    for d in sorted(pathlib.Path(root).iterdir()):
        if not d.is_dir():
            continue
        if d.name not in only:
            continue
        for f in d.glob("*.json"):
            try:
                j = json.loads(f.read_text(encoding="utf-8"))
            except (json.JSONDecodeError, OSError) as e:
                print(f"UNREADABLE {f}: {e}", file=sys.stderr)
                continue
            nid = j.get("id")
            if not nid:
                continue
            # A duplicate id across cascades makes every blocked_by ambiguous; say so rather
            # than letting the second load win silently.
            if nid in nodes and nodes[nid]["_dir"] != d.name:
                print(f"DUPLICATE ID {nid}: {nodes[nid]['_dir']} and {d.name}", file=sys.stderr)
            j["_dir"] = d.name
            nodes[nid] = j
    return nodes


def ancestors(nid, nodes, seen=None):
    """Transitive blocked_by closure. Cycles are check_nodes' job, so just don't loop."""
    seen = set() if seen is None else seen
    for b in nodes.get(nid, {}).get("blocked_by") or []:
        if b not in seen:
            seen.add(b)
            ancestors(b, nodes, seen)
    return seen


def main(root, only=None):
    nodes = load(root, only)
    dirs = sorted({j["_dir"] for j in nodes.values()})
    print(f"cascades in scope ({len(dirs)}): {', '.join(dirs)}")
    by_file = defaultdict(list)
    for j in nodes.values():
        if j.get("kind") != "build" or j.get("status") not in LIVE:
            continue
        for p in j.get("paths") or []:
            by_file[p].append(j["id"])

    cross, within = [], []
    for path, ids in by_file.items():
        for i, x in enumerate(ids):
            for y in ids[i + 1:]:
                if y in ancestors(x, nodes) or x in ancestors(y, nodes):
                    continue
                pair = (path, x, y)
                if nodes[x]["_dir"] != nodes[y]["_dir"]:
                    cross.append(pair)
                else:
                    within.append(pair)

    for label, rows in (("CROSS-CASCADE", cross), ("WITHIN-CASCADE", within)):
        print(f"\n{label}: {len(rows)} unordered same-file pair(s)")
        for path, x, y in sorted(rows):
            print(f"  {path}\n    {x} [{nodes[x]['_dir']}]  vs  {y} [{nodes[y]['_dir']}]")

    if cross:
        print(
            "\nCROSS-CASCADE pairs are NOT fixable with `node.py block` — it refuses a blocker "
            "outside the cascade directory. Cede the seam to one cascade by ruling, then re-scope "
            "the other; or hold the loser at `status: blocked` with a comment naming the owner."
        )
    print(f"\nRESULT: {'RED' if cross or within else 'GREEN'}")
    return 1 if cross or within else 0


if __name__ == "__main__":
    # cross_cascade.py <root> <cascade-dir-name> [cascade-dir-name ...]
    # THE SCOPE IS NEVER INFERRED. Only the caller knows which cascades are being dispatched
    # into, and a guessed scope produces a number that looks authoritative and is not.
    args = sys.argv[1:]
    if len(args) < 2:
        root = args[0] if args else "docs/cascades"
        print("REFUSED: name the cascades to compare — the scope is not inferable.\n")
        print("Directories holding an `in_progress` node (INCLUDES cascades stranded by a dead")
        print("lens, so this is a menu, not an answer):")
        for c in candidates(root):
            print(f"  {c}")
        sys.exit(2)
    sys.exit(main(args[0], set(args[1:])))
