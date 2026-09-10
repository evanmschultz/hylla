"""Mint a batch of droplets from a JSON spec, through node.py.

A decomposition arrives as ONE artifact — a planner's droplet list — and minting it one shell command
at a time is where clauses get mangled and entries get dropped. The spec is the graded thing; this
walks it and lets `node.py` own every field write, so validation and refusal stay in one place.

Acceptance and validation_plan go through a temp JSON file rather than argv, because a clause quoting
code carries backticks and `$` that a shell eats before the process sees them.

Usage: mint_spec.py <cascade-dir> <cascade-name> <spec.json> [--parent ID]
Spec: a JSON array of objects with id, title, objective, paths, acceptance, validation_plan,
blocked_by, and optional risky.
"""

import json
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
NODE = str(HERE / "node.py")

if len(sys.argv) < 4:
    sys.exit("usage: mint_spec.py <cascade-dir> <cascade-name> <spec.json> [--parent ID]")

d, cascade, spec_path = sys.argv[1], sys.argv[2], sys.argv[3]
parent = None
if "--parent" in sys.argv:
    parent = sys.argv[sys.argv.index("--parent") + 1]

spec = json.loads(pathlib.Path(spec_path).read_text())
if not isinstance(spec, list):
    sys.exit("REFUSED: spec must be a JSON array of droplet objects")

# EVERY id must be unique and every blocked_by must name something the spec or the tree provides.
# A forward reference to a droplet nobody mints is a blocker that can never clear, and it reads as
# in-flight work forever.
ids = [n["id"] for n in spec]
if len(ids) != len(set(ids)):
    sys.exit(f"REFUSED: duplicate ids in spec: {[i for i in ids if ids.count(i) > 1]}")
present = set(ids) | {p.stem for p in pathlib.Path(d).glob("*.json")}
for n in spec:
    missing = [b for b in n.get("blocked_by", []) if b not in present]
    if missing:
        sys.exit(f"REFUSED: {n['id']} blocked_by names nothing that exists or is being minted: {missing}")

made, failed = 0, 0
for n in spec:
    with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False) as f:
        json.dump(n["acceptance"], f)
        acc_file = f.name
    argv = ["python3", "-B", NODE, "create", d,
            "--cascade", cascade, "--id", n["id"],
            # STRUCTURAL_TYPE AND KIND COME FROM THE RECORD. Hardcoding them minted four QA twins
            # as `build` droplets — which no rule can pair with a target, and which `kind` was
            # create-only to prevent repairing. A spec stating neither still gets droplet/build,
            # which is what most build specs are.
            "--structural-type", n.get("structural_type", "droplet"),
            "--kind", n.get("kind", "build"),
            "--title", n["title"], "--objective", n["objective"],
            "--acceptance-file", acc_file]
    # A PER-RECORD `parent` WINS over the batch flag. A planner's field set states where each
    # droplet belongs, and a batch flag cannot express a spec spanning several segments — so
    # honouring only the flag silently minted 306 parentless records, every one an orphan whose
    # work composes into nothing. The flag stays as the fallback for a spec that omits it.
    if n.get("parent") or parent:
        argv += ["--parent", n.get("parent") or parent]
    # A QA NODE'S IDENTITY FIELDS. `node.py create` REFUSES a lens with no `--target-id`, so a spec
    # carrying one and a minter that drops it fails at the last step with a message about a flag the
    # planner never saw. Same class as `parent`, `kind` and `structural_type`: the record states it,
    # so the minter passes it rather than flattening it.
    for field, flag in (("target_id", "--target-id"), ("qa_phase", "--qa-phase"),
                        ("lens", "--lens")):
        if n.get(field):
            argv += [flag, n[field]]
    if n.get("risky"):
        argv.append("--risky")
    for p in n.get("paths", []):
        argv += ["--paths", p]
    for b in n.get("blocked_by", []):
        argv += ["--blocked-by", b]
    for v in n.get("validation_plan", []):
        argv += ["--validation-plan", v]
    r = subprocess.run(argv, capture_output=True, text=True)
    if r.returncode:
        failed += 1
        print(f"FAIL {n['id']}: {(r.stderr or r.stdout).strip()[:300]}")
    else:
        made += 1
        print(f"OK   {n['id']}  ({len(n['acceptance'])} clauses, "
              f"{len(n.get('paths', []))} paths)")

print(f"\nminted {made}, failed {failed}")
sys.exit(1 if failed else 0)
