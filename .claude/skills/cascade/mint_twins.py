"""Mint the missing QA twins for every gradeable node in a cascade, for one phase.

Phase selects what gets graded: `plan` grades planner nodes, `build` grades the droplets a builder
took. DL-213 owes a lens to EVERY droplet, routine included — the deterministic gate is a floor that
sees compile and test failure and nothing else, so it never substituted for one.

Methodology §4.6: the ORCHESTRATOR authors QA nodes, never the planner — a self-authored twin
lets the author define the test it is graded by. The CONTENT still comes from the target's own
record via node.twin_contract, which is the same derivation regen_twins.py refreshes with; doing
it any other way lets two briefs grade different plans with nothing reporting the split.

Ids are PHASE-SCOPED (`<target>-plan-qa-{proof,falsification}`): an unphased id silently collides
the plan and build pairs and loses one.

Acceptance clauses ride --acceptance one flag per clause through an argv LIST, so a clause quoting
code never traverses a shell.
"""

import json
import pathlib
import subprocess
import sys

# Derived from this file so the script works from any cwd — it now lives BESIDE node.py.
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from node import LENS_PREAMBLE, twin_contract  # noqa: E402

NODE = str(HERE / "node.py")
d = pathlib.Path(sys.argv[1])
cascade = sys.argv[2]
phase = sys.argv[3] if len(sys.argv) > 3 else "plan"
# Optional comma-separated id allowlist. Minting a lens for a droplet nobody has built yet buries
# the ones actually owed a verdict, so the caller may name the debt instead of sweeping the tree.
only = set(filter(None, (sys.argv[4] if len(sys.argv) > 4 else "").split(",")))

records = {}
for f in sorted(d.glob("*.json")):
    n = json.loads(f.read_text())
    records[n["id"]] = n

made = skipped = failed = 0
# A phase grades the node kind that PRODUCED it: plan-QA grades planners, build-QA grades the
# droplets a builder took. Filtering on "plan" alone left every build droplet lensless, which is
# the DL-213 obligation silently unmet rather than reported.
TARGET_KIND = {"plan": "plan", "build": "build"}[phase]

for nid, n in sorted(records.items()):
    if n.get("kind") != TARGET_KIND:
        continue
    if only and nid not in only:
        continue
    for kind in sorted(LENS_PREAMBLE):
        tid = f"{nid}-{phase}-qa-{'proof' if kind == 'qa-proof' else 'falsification'}"
        if tid in records:
            skipped += 1
            continue
        obj, acc = twin_contract(kind, n)
        # Shape matched to the twins already in the tree: structural_type `droplet`, no parent,
        # no blocked_by. A twin is not a child of what it grades — giving it one would make the
        # target's completion wait on its own lens through the parent-children invariant.
        argv = ["python3", "-B", NODE, "create", str(d),
                "--cascade", cascade,
                "--id", tid,
                "--structural-type", "droplet",
                "--kind", kind,
                "--lens", "proof" if kind == "qa-proof" else "falsification",
                "--target-id", nid,
                "--qa-phase", phase,
                "--title", f"{phase}-QA {kind.split('-')[1]} for {nid}",
                "--objective", obj]
        for c in acc:
            argv += ["--acceptance", c]
        if n.get("risky"):
            argv.append("--risky")
        r = subprocess.run(argv, capture_output=True, text=True)
        if r.returncode:
            failed += 1
            print(f"FAIL {tid}: {(r.stderr or r.stdout).strip()[:300]}")
        else:
            made += 1

print(f"\nminted {made}, already present {skipped}, failed {failed}")
sys.exit(1 if failed else 0)
