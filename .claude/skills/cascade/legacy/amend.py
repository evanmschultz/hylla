"""SUPERSEDED: mint_spec.py is the one spec-driven writer over node.py.

Apply a planner's AMENDED field set to existing records, through node.py, via argv lists.

Amending rather than re-minting is what the planner specified, and it keeps the node's identity
and its comment history — including the developer ruling — attached to the same record.

`sizing` goes through node.py's own `sizing` verb rather than `set`, because sizing is planner-
authored and re-derived by QA (DL-152) and `set` deliberately does not expose it.
"""

import datetime
import json
import pathlib
import subprocess
import sys

# Derived from this file so the script works from any cwd — it now lives BESIDE node.py.
NODE = str(pathlib.Path(__file__).resolve().parent / "node.py")
spec = json.loads(pathlib.Path(sys.argv[1]).read_text())
D = sys.argv[2]
TS = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")

SCALARS = ("title", "objective")
LISTS = ("acceptance", "paths", "crates", "validation_plan", "context_blocks")


def run(*argv):
    r = subprocess.run(["python3", "-B", NODE, *argv], capture_output=True, text=True)
    if r.returncode:
        print("  FAIL", argv[0], argv[-2] if len(argv) > 2 else "",
              (r.stderr or r.stdout).strip()[:240])
    return r.returncode


fails = 0
for n in spec:
    nid = n["id"]
    print(nid)
    for k in SCALARS:
        if k in n:
            fails += run("set", D, "--id", nid, "--field", k, "--value", n[k])
    for k in LISTS:
        if k in n:
            argv = ["replace", D, "--id", nid, "--field", k]
            for v in n[k]:
                argv += ["--value", v]
            fails += run(*argv)
    if "sizing" in n:
        s = n["sizing"]
        fails += run("sizing", D, "--id", nid, "--by", "planner", "--ts", TS,
                     "--prod-symbols", str(s["prod_symbols"]),
                     "--prod-loc", str(s["prod_loc"]),
                     "--test-loc", str(s["test_loc"]),
                     "--prod-files", str(s["prod_files"]),
                     "--why", "re-cut against the revived-hook root cause")

print("OK" if not fails else f"{fails} failures")
sys.exit(1 if fails else 0)
