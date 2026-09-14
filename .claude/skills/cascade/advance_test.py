"""Tests for the seal barrier as advance.py computes it.

    python3 -B .claude/skills/cascade/advance_test.py
"""
import pathlib, sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from advance import seals_passed, classify  # noqa: E402


def seal(nid, status, superseded_by=None):
    n = {"id": nid, "kind": "seal", "structural_type": "confluence", "status": status,
         "blocked_by": []}
    if superseded_by:
        n["superseded_by"] = superseded_by
    return n


def build(nid):
    return {"id": nid, "kind": "build", "structural_type": "droplet", "status": "pending",
            "blocked_by": []}


def recs(*nodes):
    return {n["id"]: n for n in nodes}


checks = []

# FIRING: a passed successor opens the barrier even though its predecessor retired to `failed`.
passed = recs(seal("S1", "failed", superseded_by="S2"), seal("S2", "complete"), build("B"))
checks.append(("superseded seal does not hold the barrier", seals_passed(passed)))
checks.append(("builder offered behind a passed successor",
               ("B", None, None) in classify(passed)["builder"]))

# NEGATIVE CONTROLS: an open live seal still holds, and no live seal is not a pass.
open_live = recs(seal("S1", "failed", superseded_by="S2"), seal("S2", "pending"), build("B"))
checks.append(("open successor still holds the barrier", not seals_passed(open_live)))
checks.append(("no builder behind an open successor", classify(open_live)["builder"] == []))
checks.append(("only superseded seals is not a pass",
               not seals_passed(recs(seal("S1", "failed", superseded_by="S2")))))
checks.append(("no seal at all is not a pass", not seals_passed(recs(build("B")))))
checks.append(("un-superseded failed seal still holds",
               not seals_passed(recs(seal("S1", "failed"), seal("S2", "complete")))))

# A DROPLET OWING PLAN-QA IS OFFERED ITS LENS PAIR; the seal blocks on that pair, so leaving it
# unoffered holds every builder with nothing dispatching.
def twin(target, lens, status, phase="plan"):
    return {"id": f"{target}-{phase}-qa-{lens}", "kind": f"qa-{lens}", "status": status,
            "target_id": target, "qa_phase": phase, "blocked_by": []}


owing = recs(seal("S", "pending"), build("D"), twin("D", "proof", "pending"),
             twin("D", "falsification", "pending"))
checks.append(("droplet plan-QA pair offered as lens_pair",
               ("D", "D-plan-qa-proof", "D-plan-qa-falsification") in classify(owing)["lens_pair"]))
refuted = recs(seal("S", "pending"), build("D"), twin("D", "proof", "complete"),
               twin("D", "falsification", "failed"))
checks.append(("droplet refuted at plan-QA routes to repair with the plan lens id",
               [r[:2] for r in classify(refuted)["repair"]] == [("D", "D-plan-qa-falsification")]))
# NEGATIVE CONTROL: a droplet with no plan pair is not invented a lens.
checks.append(("droplet without a plan pair owes no lens_pair",
               classify(recs(seal("S", "pending"), build("D")))["lens_pair"] == []))

for name, ok in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}")
ok = all(o for _, o in checks)
print("RESULT:", "PASS" if ok else "FAIL")
raise SystemExit(0 if ok else 1)
