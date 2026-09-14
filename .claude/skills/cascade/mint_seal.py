"""Mint the cascade's single seal, ordered behind EVERY plan-QA twin.

DL-212/DL-236: the seal is the barrier a builder is ordered behind, and it is required of every
cascade rather than only ones already holding droplets. Its blocked_by is derived from the tree
so a twin minted later cannot be silently outside the barrier.

THE SEAL-SPECIFIC HALF OF THE OBJECTIVE IS THE CALLER'S AND IS REQUIRED. This script previously
carried one cascade's node names in a hardcoded body while accepting a cascade argument, so every
later cascade got a seal whose prose described a DIFFERENT tree and whose validation command
pointed at a DIFFERENT directory. A lens found the symptom, a planner found this cause. A script
that invents prose for a record is the ungraded layer `brief.py` exists to prevent, so the
cascade-specific sentence is now an argument and its absence is a refusal, never a default.

    mint_seal.py <dir> <cascade> <seal-id> --objective-file <path>
"""

import argparse
import json
import pathlib
import subprocess
import sys

# Derived from this file so the script works from any cwd — it now lives BESIDE node.py.
NODE = str(pathlib.Path(__file__).resolve().parent / "node.py")

_ap = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
_ap.add_argument("dir")
_ap.add_argument("cascade")
_ap.add_argument("seal_id")
_ap.add_argument("--objective-file", required=True,
                 help="file holding the CASCADE-SPECIFIC half of the seal objective: which files "
                      "are contended, which subtrees are serial, which orderings must be "
                      "re-derived. Required, because a default here silently describes the wrong "
                      "tree.")
_a = _ap.parse_args()

d = pathlib.Path(_a.dir)
cascade = _a.cascade
seal_id = _a.seal_id
_specific = pathlib.Path(_a.objective_file).read_text().strip()
if not _specific:
    sys.exit("REFUSED: --objective-file is empty. The seal's cascade-specific clause cannot be "
             "defaulted; an empty one produces a barrier that describes no tree.")

twins = []
for f in sorted(d.glob("*.json")):
    n = json.loads(f.read_text())
    if str(n.get("kind", "")).startswith("qa") and n.get("qa_phase") == "plan":
        twins.append(n["id"])

argv = ["python3", "-B", NODE, "create", str(d),
        "--cascade", cascade,
        "--id", seal_id,
        "--structural-type", "confluence",
        "--kind", "seal",
        "--risky",
        "--title", "Whole-tree seal before any builder dispatches",
        "--objective",
        f"Run the DL-212 whole-tree sweep over cascade {cascade} and hold every builder shut "
        f"until both lenses pass. Verify: the blocker graph is acyclic; no two sibling droplets "
        f"share a file without blocked_by; leaf acceptance composes into the cascade outcome; "
        f"there are no orphan droplets; every blocked_by resolves; no duplicate id; and run the "
        f"seam-deferral hunt. CONFIRM NO kind=plan NODE IS TRANSITIVELY ORDERED BEHIND THIS SEAL: "
        f"DL-212 requires planning to COMPLETE before the seal, so a planner behind the barrier "
        f"can never run, and check_nodes carries no rule for it — a lens had to find exactly that "
        f"defect by hand. {_specific}",
        "--acceptance",
        "ORACLE: The whole-tree sweep completes over every node in the cascade and reports each "
        "of the seven checks by name with its result. A sweep that skips a check silently is not "
        "a pass.",
        "--acceptance",
        "GUARD: No builder has dispatched anywhere in this cascade before both seal lenses pass, "
        "however green a local subtree looks.",
        "--acceptance",
        "GUARD: Every plan-QA twin in the tree is ordered before this node, including any twin "
        "minted after this record was written.",
        # A DISCHARGE IS A CLAIM THAT A REPAIR LANDED, and past the DL-237 cap nothing else
        # re-grades it — so the seal is where that claim gets tested, or the barrier opens over
        # a repair nobody checked. Three seal lenses in one cascade refuted on exactly this.
        "--acceptance",
        "GUARD: For every DISCHARGED refutation in the tree, this sweep re-grades the repaired "
        "finding against current bytes and reports, per discharge, whether the finding still "
        "holds. A discharge whose finding still holds is a finding against this seal, however the "
        "checker treats the discharged blocker.",
        "--validation-plan",
        f"python3 -B .claude/skills/cascade/check_nodes.py {d} must report RESULT: GREEN",
        "--validation-plan",
        "Re-derive the blocked_by graph from the records rather than from any planner's edge list "
        "(methodology §9.1 rule 4).",
        "--prod-symbols", "0", "--prod-loc", "0", "--test-loc", "0", "--prod-files", "0"]

for t in twins:
    argv += ["--blocked-by", t]

r = subprocess.run(argv, capture_output=True, text=True)
print((r.stdout or r.stderr).strip()[:400])
print(f"seal ordered behind {len(twins)} plan-QA twins")
sys.exit(r.returncode)
