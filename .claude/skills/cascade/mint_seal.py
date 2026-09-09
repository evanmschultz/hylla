"""Mint the cascade's single seal, ordered behind EVERY plan-QA twin.

DL-212/DL-236: the seal is the barrier a builder is ordered behind, and it is required of every
cascade rather than only ones already holding droplets. Its blocked_by is derived from the tree
so a twin minted later cannot be silently outside the barrier.
"""

import json
import pathlib
import subprocess
import sys

# Derived from this file so the script works from any cwd — it now lives BESIDE node.py.
NODE = str(pathlib.Path(__file__).resolve().parent / "node.py")
d = pathlib.Path(sys.argv[1])
cascade = sys.argv[2]
seal_id = sys.argv[3]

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
        "Run the DL-212 whole-tree sweep over cascade 40 and hold every builder shut until both "
        "lenses pass. Verify: the blocker graph is acyclic; no two sibling droplets share a file "
        "without blocked_by; leaf acceptance composes into the cascade outcome; there are no "
        "orphan droplets; every blocked_by resolves; no duplicate id; and run the seam-deferral "
        "hunt. AP-M-1 through AP-M-3 land in three separate files but AP-M-2 and AP-M-3 both "
        "depend on AP-M-1, so confirm the ordering is real rather than assumed. AP-P-1 and AP-P-2 "
        "share both files and one test command and are already serialized; confirm no third node "
        "reaches those files. The 23 AP-T-C* segments each own a distinct cascade directory and "
        "must be genuinely disjoint.",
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
        "--validation-plan",
        "python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/40-2026-09-08-astra-planning",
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
