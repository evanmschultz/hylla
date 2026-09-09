"""Mint planner-authored children through node.py with an argv LIST, never a shell string.

The planners' field text carries backticks, curly and straight apostrophes, and em dashes. Passing
any of that through a shell is how a `--body` once executed `cargo clean` and deleted 38 GiB. An
argv list has no shell in it, so the text lands byte-for-byte as the planner wrote it — which is
also the whole point of rendering rather than retyping.

Reads a JSON array of node dicts. Repeated fields (acceptance, paths, validation_plan,
context_block) become repeated flags in declaration order.
"""

import json
import pathlib
import subprocess
import sys

# Derived from this file so the script works from any cwd — it now lives BESIDE node.py.
NODE = str(pathlib.Path(__file__).resolve().parent / "node.py")
REPEATED = {
    "acceptance": "--acceptance",
    "paths": "--paths",
    "crates": "--crates",
    "validation_plan": "--validation-plan",
    "blocked_by": "--blocked-by",
    "context_block": "--context-block",
}
SCALAR = {
    "id": "--id",
    "parent": "--parent",
    "structural_type": "--structural-type",
    "kind": "--kind",
    "title": "--title",
    "objective": "--objective",
    "prod_symbols": "--prod-symbols",
    "prod_loc": "--prod-loc",
    "test_loc": "--test-loc",
    "prod_files": "--prod-files",
}

spec = json.loads(pathlib.Path(sys.argv[1]).read_text())
cdir = sys.argv[2]
cascade = sys.argv[3]

fails = 0
for n in spec:
    argv = ["python3", "-B", NODE, "create", cdir, "--cascade", cascade]
    for key, flag in SCALAR.items():
        if n.get(key) not in (None, ""):
            argv += [flag, str(n[key])]
    for key, flag in REPEATED.items():
        for v in n.get(key) or []:
            argv += [flag, str(v)]
    if n.get("risky"):
        argv.append("--risky")
    r = subprocess.run(argv, capture_output=True, text=True)
    tail = (r.stdout or r.stderr).strip().splitlines()
    print(f"{n['id']:10} rc={r.returncode}  {tail[-1] if tail else ''}")
    if r.returncode != 0:
        fails += 1
        print("   ", (r.stderr or "").strip()[:400])

print(f"\n{len(spec) - fails}/{len(spec)} minted")
sys.exit(1 if fails else 0)
