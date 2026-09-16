"""SUPERSEDED: mint_spec.py is the one spec-driven writer over node.py.

Mint planner-authored children through node.py with an argv LIST, never a shell string.

The planners' field text carries backticks, curly and straight apostrophes, and em dashes. Passing
any of that through a shell is how a `--body` once executed `cargo clean` and deleted 38 GiB. An
argv list has no shell in it, so the text lands byte-for-byte as the planner wrote it — which is
also the whole point of rendering rather than retyping.

INPUT IS EITHER a JSON array of node dicts OR the planner's own markdown, from which every fenced
```json block is taken in order. The markdown route exists because a planner returns prose with the
records embedded, and the alternative is the orchestrator retyping them — the ungraded layer this
whole toolchain exists to remove.

STRUCTURED FIELDS GO THROUGH FILES, NEVER THE SPEC GRAMMAR. `acceptance` and `context_blocks` have
`--*-file` routes on `create` precisely because a clause with backticks and an `anchor_text`
containing `=>` are both lost by the comma/equals grammar; `seams` and `unknowns` have no `create`
flag at all and are written by a follow-on `replace --values-json`. A field the planner wrote and
this script drops is a silent hollow record, so each one is reported per node.
"""

import argparse
import json
import pathlib
import re
import subprocess
import sys
import tempfile

# Derived from this file so the script works from any cwd — it now lives BESIDE node.py.
NODE = str(pathlib.Path(__file__).resolve().parent / "node.py")
REPEATED = {
    "paths": "--paths",
    "crates": "--crates",
    "validation_plan": "--validation-plan",
    "blocked_by": "--blocked-by",
}
SCALAR = {
    "id": "--id",
    "parent": "--parent",
    "structural_type": "--structural-type",
    "kind": "--kind",
    "title": "--title",
    "objective": "--objective",
    "lens": "--lens",
    "target_id": "--target-id",
    "qa_phase": "--qa-phase",
    "prod_symbols": "--prod-symbols",
    "prod_loc": "--prod-loc",
    "test_loc": "--test-loc",
    "prod_files": "--prod-files",
}
# Written after the record exists, because `create` has no flag for them.
POST = ("seams", "unknowns")

FENCE = re.compile(r"```json\s*\n(.*?)\n```", re.DOTALL)


def records(src: pathlib.Path, amending: bool = False) -> list:
    text = src.read_text()
    if src.suffix == ".json":
        return json.loads(text)
    out = []
    for i, block in enumerate(FENCE.findall(text)):
        try:
            obj = json.loads(block)
        except json.JSONDecodeError as e:
            # NAMED, never skipped: a dropped block is a node that silently does not exist, and the
            # cascade then reads as planned when a piece of it was never minted.
            sys.exit(f"fenced json block #{i + 1} in {src} does not parse: {e}")
        # A planner's prose carries fenced json that is NOT a record — a repair snippet, an example
        # payload, a field excerpt. Minting one produces an argv missing every required flag and a
        # confusing usage dump, and minting a partial DUPLICATE of a real id is worse: it half-writes
        # a node that already exists. The record shape is what admits a block, and every rejection is
        # PRINTED, because a silent skip is how a planned node fails to exist.
        # An AMEND block carries an id and the corrected field and nothing else, so demanding the
        # full record shape there would reject every one of them.
        shaped = obj.get("id") if amending else (obj.get("id") and obj.get("structural_type"))
        if not (isinstance(obj, dict) and shaped):
            print(f"skipped fenced block #{i + 1}: not a record (no id + structural_type)")
            continue
        out.append(obj)
    return out


def _tmp(obj, tmpdir) -> str:
    f = pathlib.Path(tempfile.mkstemp(dir=tmpdir, suffix=".json")[1])
    f.write_text(json.dumps(obj))
    return str(f)


ap = argparse.ArgumentParser(description=(__doc__ or "mint records").split("\n")[0])
ap.add_argument("src", help="JSON array of node dicts, or planner markdown holding ```json blocks")
ap.add_argument("dir")
ap.add_argument("cascade")
ap.add_argument("--amend", metavar="FIELD[,FIELD]",
                help=("skip `create` and write ONLY these list fields onto records that already "
                      "exist. The repair route: a planner returns a corrected field for a minted "
                      "record, and re-minting is impossible because `create` refuses a duplicate id"))
a = ap.parse_args()

amend = [f.strip() for f in a.amend.split(",")] if a.amend else None
spec = records(pathlib.Path(a.src), amending=bool(amend))
cdir = a.dir
cascade = a.cascade

fails = 0
with tempfile.TemporaryDirectory() as tmpdir:
    for n in spec:
        if amend:
            bad = []
            for field in amend:
                if field not in n:
                    continue
                p = subprocess.run(
                    ["python3", "-B", NODE, "replace", cdir, "--id", str(n["id"]),
                     "--field", field, "--values-json", _tmp(n[field], tmpdir)],
                    capture_output=True, text=True)
                if p.returncode != 0:
                    bad.append(f"{field}: {(p.stderr or p.stdout).strip()[:200]}")
            print(f"{n['id']:10} amended {[f for f in amend if f in n]}"
                  + (f"  FAILED {bad}" if bad else ""))
            fails += 1 if bad else 0
            continue
        argv = ["python3", "-B", NODE, "create", cdir, "--cascade", cascade]
        for key, flag in SCALAR.items():
            if n.get(key) not in (None, ""):
                argv += [flag, str(n[key])]
        for key, flag in REPEATED.items():
            for v in n.get(key) or []:
                argv += [flag, str(v)]
        if n.get("acceptance"):
            argv += ["--acceptance-file", _tmp(n["acceptance"], tmpdir)]
        if n.get("context_blocks"):
            argv += ["--context-block-file", _tmp(n["context_blocks"], tmpdir)]
        if n.get("require_children_complete"):
            argv.append("--require-children-complete")
        if n.get("risky"):
            argv.append("--risky")
        r = subprocess.run(argv, capture_output=True, text=True)
        tail = (r.stdout or r.stderr).strip().splitlines()
        extra = []
        if r.returncode == 0:
            for field in POST:
                if not n.get(field):
                    continue
                p = subprocess.run(
                    ["python3", "-B", NODE, "replace", cdir, "--id", str(n["id"]),
                     "--field", field, "--values-json", _tmp(n[field], tmpdir)],
                    capture_output=True, text=True)
                extra.append(f"{field}={'ok' if p.returncode == 0 else 'FAILED'}")
                if p.returncode != 0:
                    r.returncode = p.returncode
                    r.stderr = p.stderr
        print(f"{n['id']:10} rc={r.returncode}  {tail[-1] if tail else ''}  {' '.join(extra)}")
        if r.returncode != 0:
            fails += 1
            print("   ", (r.stderr or "").strip()[:400])

print(f"\n{len(spec) - fails}/{len(spec)} minted")
sys.exit(1 if fails else 0)
