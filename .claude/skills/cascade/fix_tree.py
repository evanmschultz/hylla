"""SUPERSEDED: check_nodes.rule_twin_is_its_targets_sibling and rule_build_is_behind_the_seal refuse both defects at the source.

Repair two structural defects in the freshly-minted cascade 40 tree.

1. A QA twin is its target's SIBLING, never its child (FORMAT.md:133-135) — otherwise the
   parent-children-complete invariant makes a target wait on its own lens. The shape was copied
   from a ROOT node's twin, whose parent is legitimately None because the root has none.
2. Every build droplet must be TRANSITIVELY blocked_by the seal (DL-236). Only the head of each
   build chain needs the edge; the rest inherit it through their existing ordering.
"""

import json
import pathlib
import subprocess
import sys

# Derived from this file so the script works from any cwd — it now lives BESIDE node.py.
NODE = str(pathlib.Path(__file__).resolve().parent / "node.py")
d = pathlib.Path(sys.argv[1])
seal = sys.argv[2]


def run(*argv):
    r = subprocess.run(["python3", "-B", NODE, *argv], capture_output=True, text=True)
    if r.returncode:
        print("FAIL", " ".join(argv[:6]), (r.stderr or r.stdout).strip()[:200])
    return r.returncode


recs = {}
for f in sorted(d.glob("*.json")):
    n = json.loads(f.read_text())
    recs[n["id"]] = n

fixed = 0
for nid, n in sorted(recs.items()):
    if not str(n.get("kind", "")).startswith("qa"):
        continue
    tgt = recs.get(n.get("target_id"))
    if not tgt:
        continue
    want = tgt.get("parent")
    if want and n.get("parent") != want:
        if run("set", str(d), "--id", nid, "--field", "parent", "--value", want) == 0:
            fixed += 1
print(f"twin parents repaired: {fixed}")

# Heads of each build chain: a build droplet with no build-droplet blocker in this cascade.
heads = 0
for nid, n in sorted(recs.items()):
    if n.get("kind") != "build":
        continue
    deps = [b for b in (n.get("blocked_by") or [])
            if recs.get(b, {}).get("kind") == "build"]
    if not deps:
        if run("block", str(d), "--id", nid, "--on", seal) == 0:
            heads += 1
print(f"build-chain heads ordered behind {seal}: {heads}")
