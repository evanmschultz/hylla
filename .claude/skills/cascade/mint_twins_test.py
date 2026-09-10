"""Lock the twin-parent realignment sweep.

A twin carries its TARGET'S parent. Repairing a target's parent therefore orphans both its twins,
and the validator then fires on the twins rather than on the edit that caused it — thirty-four
failures in one cascade came from exactly that, after a correct repair.

The sweep has no standing case once the tree is clean, so this file is what keeps it honest: it
constructs the divergence, runs the real script, and asserts the repair. Without it the sweep is
code nothing exercises.
"""

import json
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parent.parent.parent
MINT = str(HERE / "mint_twins.py")

fails = []


def check(name, got, want):
    if got == want:
        print(f"ok    {name}")
    else:
        fails.append(name)
        print(f"FAIL  {name}\n        got  {got!r}\n        want {want!r}")


def write(d, rec):
    (d / f"{rec['id']}.json").write_text(json.dumps(rec), encoding="utf-8")


def record(nid, **kw):
    base = {
        "id": nid, "cascade": "zz-test", "parent": None, "structural_type": "droplet",
        "kind": "build", "title": nid, "objective": f"{nid} objective", "status": "pending",
        "risky": False, "blocked_by": [], "paths": [], "crates": [], "acceptance": [],
        "validation_plan": [], "context_blocks": [], "seams": [], "unknowns": [],
        "comments": [], "created": "2026-01-01T00:00:00Z",
    }
    base.update(kw)
    return base


def run(d):
    return subprocess.run(["python3", "-B", MINT, str(d), "zz-test", "build"],
                          capture_output=True, text=True, cwd=str(ROOT))


with tempfile.TemporaryDirectory() as td:
    d = pathlib.Path(td)
    write(d, record("SEG", kind="plan", structural_type="segment"))
    write(d, record("SEG-1", parent="SEG"))
    # The divergence: a twin left at the root while its target sits under the segment.
    write(d, record("SEG-1-build-qa-proof", kind="qa-proof", target_id="SEG-1", parent=None,
                    qa_phase="build", lens="proof"))
    write(d, record("SEG-1-build-qa-falsification", kind="qa-falsification", target_id="SEG-1",
                    parent=None, qa_phase="build", lens="falsification"))
    r = run(d)
    got = json.loads((d / "SEG-1-build-qa-proof.json").read_text(encoding="utf-8"))["parent"]
    check("a twin orphaned by a target's parent repair is realigned", got, "SEG")
    got2 = json.loads(
        (d / "SEG-1-build-qa-falsification.json").read_text(encoding="utf-8"))["parent"]
    check("...and so is its pair", got2, "SEG")
    check("the count is reported, so a silent no-op is visible",
          "twin parents realigned 2" in r.stdout, True)

with tempfile.TemporaryDirectory() as td:
    d = pathlib.Path(td)
    # `supersede` repoints existing dependents, but this sweep re-adds the target edge from
    # scratch. Binding to `nid` therefore RE-CREATES an edge onto a record supersede just retired,
    # and the twin is unstartable again — measured on twelve superseded droplets whose twins all
    # came back blocked on a failed target after a later mint run.
    write(d, record("OLD", status="failed", superseded_by="NEW"))
    write(d, record("NEW"))
    # Starts already blocked on the retired target, which is the state a real tree is in after a
    # supersession followed by a mint run.
    write(d, record("OLD-build-qa-proof", kind="qa-proof", target_id="OLD", parent=None,
                    qa_phase="build", lens="proof", blocked_by=["OLD"]))
    run(d)
    got = json.loads((d / "OLD-build-qa-proof.json").read_text(encoding="utf-8"))["blocked_by"]
    check("a build twin binds to the SURVIVOR and drops the retired edge", got, ["NEW"])

with tempfile.TemporaryDirectory() as td:
    d = pathlib.Path(td)
    # A target legitimately AT the cascade root has no parent to inherit. Writing "null" through
    # this path would need --null, not a value, so the sweep must leave the twin alone rather than
    # invent a parent for it.
    write(d, record("ROOT", kind="plan", structural_type="cascade"))
    write(d, record("ROOT-build-qa-proof", kind="qa-proof", target_id="ROOT", parent=None,
                    qa_phase="build", lens="proof"))
    r = run(d)
    got = json.loads((d / "ROOT-build-qa-proof.json").read_text(encoding="utf-8"))["parent"]
    check("a twin whose target has no parent is left alone", got, None)
    check("...and the sweep reports realigning nothing",
          "twin parents realigned 0" in r.stdout, True)

print()
if fails:
    print(f"{len(fails)} failed: {fails}")
    sys.exit(1)
print("all passed")
