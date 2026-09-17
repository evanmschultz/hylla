"""Mint a seal: the cascade's whole-tree seal, or a SEGMENT seal over one subtree.

DL-212/DL-236: the seal is the barrier a builder is ordered behind, and it is required of every
cascade rather than only ones already holding droplets. Its blocked_by is derived from the tree
so a twin minted later cannot be silently outside the barrier.

DL-339: `--segment <root>` mints a seal whose scope is ONE subtree. It blocks on that subtree's
CURRENT-round plan-QA twins only, and the subtree's pending build droplets are wired onto it, so a
stable segment builds while its siblings are still being planned.

THE SEAL-SPECIFIC HALF OF THE OBJECTIVE IS THE CALLER'S AND IS REQUIRED. This script previously
carried one cascade's node names in a hardcoded body while accepting a cascade argument, so every
later cascade got a seal whose prose described a DIFFERENT tree and whose validation command
pointed at a DIFFERENT directory. A lens found the symptom, a planner found this cause. A script
that invents prose for a record is the ungraded layer `brief.py` exists to prevent, so the
cascade-specific sentence is now an argument and its absence is a refusal, never a default.

    mint_seal.py <dir> <cascade> <seal-id> --objective-file <path> [--segment <root-id>]
"""

import argparse
import json
import pathlib
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
# Derived from this file so the script works from any cwd — it now lives BESIDE node.py.
NODE = str(HERE / "node.py")
sys.path.insert(0, str(HERE))
# The dispatcher's own round and scope rules, so the seal is wired to exactly the lenses and
# droplets `advance.py` will later read it against.
from advance import containing_seal, latest, within  # noqa: E402

_ap = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
_ap.add_argument("dir")
_ap.add_argument("cascade")
_ap.add_argument("seal_id")
_ap.add_argument("--objective-file", required=True,
                 help="file holding the CASCADE-SPECIFIC half of the seal objective: which files "
                      "are contended, which subtrees are serial, which orderings must be "
                      "re-derived. Required, because a default here silently describes the wrong "
                      "tree.")
_ap.add_argument("--segment", default=None,
                 help="segment ROOT id: mint a DL-339 segment seal scoped to that subtree instead "
                      "of the whole-cascade seal")
_a = _ap.parse_args()

d = pathlib.Path(_a.dir)
cascade = _a.cascade
seal_id = _a.seal_id
segment = _a.segment
_specific = pathlib.Path(_a.objective_file).read_text().strip()
if not _specific:
    sys.exit("REFUSED: --objective-file is empty. The seal's cascade-specific clause cannot be "
             "defaulted; an empty one produces a barrier that describes no tree.")

recs = {}
for f in sorted(d.glob("*.json")):
    if f.name.startswith("."):
        continue
    n = json.loads(f.read_text())
    recs[n["id"]] = n


def live(n):
    return n.get("superseded_by") not in recs


if segment is None:
    twins = [nid for nid, n in recs.items()
             if str(n.get("kind", "")).startswith("qa") and n.get("qa_phase") == "plan"]
    scope_words = f"cascade {cascade}"
    title = "Whole-tree seal before any builder dispatches"
else:
    root = recs.get(segment)
    if root is None:
        sys.exit(f"REFUSED: --segment {segment!r} is no record in {d}. A seal scoped to nothing "
                 f"bars no builder.")
    if not live(root):
        sys.exit(f"REFUSED: --segment {segment!r} is superseded by {root['superseded_by']!r}; "
                 f"its subtree moved there, so scope the seal to the successor.")
    clash = sorted(s for s, n in recs.items() if n.get("kind") == "seal" and live(n)
                   and n.get("target_id") == segment)
    if clash:
        sys.exit(f"REFUSED: {segment!r} is already scoped by live seal(s) {clash}. Two seals over "
                 f"one root contain every droplet under it twice.")
    # CURRENT round only: a superseded round graded a contract that no longer exists, and the
    # checker demands exactly the round `advance.latest` returns.
    twins = []
    for nid, n in sorted(recs.items()):
        if n.get("kind") not in ("plan", "build") or not live(n) or not within(recs, nid, segment):
            continue
        for lens in ("proof", "falsification"):
            tid, _t = latest(recs, nid, lens)
            if tid:
                twins.append(tid)
    scope_words = f"segment {segment} of cascade {cascade} (its root and every descendant)"
    title = f"Segment seal over {segment} before any builder under it dispatches"

argv = ["python3", "-B", NODE, "create", str(d),
        "--cascade", cascade,
        "--id", seal_id,
        "--structural-type", "confluence",
        "--kind", "seal",
        "--risky",
        "--title", title,
        "--objective",
        f"Run the DL-212 whole-tree sweep over {scope_words} and hold every builder in that scope "
        f"shut until both lenses pass. Verify: the blocker graph is acyclic; no two sibling droplets "
        f"share a file without blocked_by; leaf acceptance composes into the scope root's outcome; "
        f"there are no orphan droplets; every blocked_by resolves; no duplicate id; and run the "
        f"seam-deferral hunt. CONFIRM NO kind=plan NODE IS TRANSITIVELY ORDERED BEHIND THIS SEAL: "
        f"DL-212 requires planning to COMPLETE before the seal, so a planner behind the barrier "
        f"can never run, and check_nodes carries no rule for it — a lens had to find exactly that "
        f"defect by hand. {_specific}",
        "--acceptance",
        "ORACLE: The whole-tree sweep completes over every node in scope and reports each "
        "of the seven checks by name with its result. A sweep that skips a check silently is not "
        "a pass.",
        "--acceptance",
        "GUARD: No builder in scope has dispatched before both seal lenses pass, "
        "however green a local subtree looks.",
        "--acceptance",
        "GUARD: Every current-round plan-QA twin in scope is ordered before this node, including "
        "any twin minted after this record was written.",
        # A DISCHARGE IS A CLAIM THAT A REPAIR LANDED, and past the DL-237 cap nothing else
        # re-grades it — so the seal is where that claim gets tested, or the barrier opens over
        # a repair nobody checked. Three seal lenses in one cascade refuted on exactly this.
        "--acceptance",
        "GUARD: For every DISCHARGED refutation in scope, this sweep re-grades the repaired "
        "finding against current bytes and reports, per discharge, whether the finding still "
        "holds. A discharge whose finding still holds is a finding against this seal, however the "
        "checker treats the discharged blocker.",
        "--validation-plan",
        # A segment seal cannot demand a whole-cascade GREEN: the siblings it exists to build ahead
        # of are the ones still red, so the item could never pass.
        (f"python3 -B .claude/skills/cascade/check_nodes.py {d} must report no FAIL row naming an "
         f"id inside segment {segment} (this seal, its twins, the segment's records and their "
         f"twins); check_nodes has no segment mode, so out-of-segment rows are read and ignored"
         if segment is not None else
         f"python3 -B .claude/skills/cascade/check_nodes.py {d} must report RESULT: GREEN"),
        "--validation-plan",
        "Re-derive the blocked_by graph from the records rather than from any planner's edge list "
        "(methodology §9.1 rule 4).",
        "--prod-symbols", "0", "--prod-loc", "0", "--test-loc", "0", "--prod-files", "0"]
if segment is not None:
    argv += ["--target-id", segment]

for t in twins:
    argv += ["--blocked-by", t]

r = subprocess.run(argv, capture_output=True, text=True)
print((r.stdout or r.stderr).strip()[:400])
print(f"seal ordered behind {len(twins)} plan-QA twins")
if r.returncode or segment is None:
    sys.exit(r.returncode)

# WIRE THE SEGMENT'S DROPLETS. A droplet the new seal contains but cannot reach is a builder the
# checker reds and the dispatcher would never release. Blockers are wired first so a droplet
# reached through one it waits on needs no edge of its own.
recs[seal_id] = json.loads((d / f"{seal_id}.json").read_text())


def reaches(nid, goal, seen=None):
    seen = set() if seen is None else seen
    if nid == goal:
        return True
    seen.add(nid)
    return any(reaches(b, goal, seen) for b in recs.get(nid, {}).get("blocked_by") or []
               if b not in seen)


order, placed = [], set()


def place(nid, trail=()):
    if nid in placed or nid in trail:
        return
    for b in recs[nid].get("blocked_by") or []:
        if b in pending:
            place(b, trail + (nid,))
    placed.add(nid)
    order.append(nid)


pending = {nid for nid, n in recs.items()
           if n.get("kind") == "build" and n.get("structural_type") == "droplet"
           and n.get("status") == "pending" and live(n)
           and containing_seal(recs, nid) == seal_id}
for nid in sorted(pending):
    place(nid)
held = []
for nid in order:
    if not reaches(nid, seal_id):
        w = subprocess.run(["python3", "-B", NODE, "block", str(d), "--id", nid, "--on", seal_id],
                           capture_output=True, text=True)
        if w.returncode:
            print((w.stdout + w.stderr).strip()[:400])
            sys.exit(w.returncode)
        recs[nid].setdefault("blocked_by", []).append(seal_id)
        print(f"WIRED {nid} -> {seal_id}")
    held += [f"{nid} (blocked_by {b})" for b in recs[nid].get("blocked_by") or []
             if recs.get(b, {}).get("kind") == "seal" and b != seal_id
             and recs.get(b, {}).get("status") != "complete"]
# AN EDGE TO ANOTHER OPEN SEAL STILL HOLDS THE DROPLET, and removing it is an ordering decision
# this script does not make — it reports it so the caller can `node.py unblock` deliberately.
for h in held:
    print(f"NOTE still held by another open seal: {h}")
