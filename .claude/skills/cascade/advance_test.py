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

# A SEAL REFUTED BY ITS OWN LENS OWES A REPAIR, NOT A HUMAN.
refuted_seal = seal("S", "pending")
refuted_seal["blocked_by"] = ["S-plan-qa-proof", "S-plan-qa-falsification"]
own = recs(refuted_seal, twin("S", "proof", "complete"), twin("S", "falsification", "failed"))
checks.append(("seal refuted by its own lens routes to repair",
               [r[:2] for r in classify(own)["repair"]] == [("S", "S-plan-qa-falsification")]))
# NEGATIVE CONTROL: a seal behind someone ELSE's undischarged failed lens is still stuck.
other_dead = seal("S", "pending")
other_dead["blocked_by"] = ["P-plan-qa-falsification"]
checks.append(("seal behind another node's failed lens stays stuck",
               [s[0] for s in classify(recs(other_dead,
                                            twin("P", "falsification", "failed")))["stuck"]]
               == ["S"]))

# A SEAL WAITS WHILE ANY LIVE PLANNER HAS NO CHILDREN.
def plan(nid, parent=None):
    return {"id": nid, "kind": "plan", "structural_type": "cascade", "status": "pending",
            "parent": parent, "blocked_by": []}


def sealed_over(*nodes):
    s = seal("S", "pending")
    s["blocked_by"] = ["P-plan-qa-proof", "P-plan-qa-falsification"]
    return recs(s, plan("P"), twin("P", "proof", "complete"),
                twin("P", "falsification", "complete"), *nodes)


checks.append(("seal not offered over a childless planner",
               all(r[0] != "S" for r in classify(sealed_over())["lens_pair"] + classify(sealed_over())["seal"])))
leaf = build("D")
leaf["parent"] = "P"
checks.append(("seal offered once the planner has a child",
               ("S", None, None) in classify(sealed_over(leaf))["seal"]))

# A PLANNER WAITING ON RESEARCH IS NOT OFFERED FOR DECOMPOSITION.
def graded_planner(blockers):
    p = plan("Q")
    p["blocked_by"] = blockers
    return recs(p, twin("Q", "proof", "complete"), twin("Q", "falsification", "complete"),
                {"id": "R", "kind": "research", "status": "pending", "blocked_by": []})


checks.append(("planner blocked on pending research not offered decompose",
               classify(graded_planner(["R"]))["decompose"] == []))
checks.append(("unblocked graded planner offered decompose",
               ("Q", None, None) in classify(graded_planner([]))["decompose"]))

# A CHILDLESS PLANNER DECOMPOSES BEFORE ITS LENSES RUN; one with children gets its lens pair.
def fresh_planner(*extra):
    return recs(plan("Q"), twin("Q", "proof", "pending"), twin("Q", "falsification", "pending"), *extra)


fp = classify(fresh_planner())
checks.append(("childless planner with pending lenses is offered decompose, not lenses",
               ("Q", None, None) in fp["decompose"] and fp["lens_pair"] == []))
kid = build("K")
kid["parent"] = "Q"
wk = classify(fresh_planner(kid))
checks.append(("decomposed planner gets its lens pair",
               ("Q", "Q-plan-qa-proof", "Q-plan-qa-falsification") in wk["lens_pair"]))

# A FAILED (TERMINAL) PLANNER IS NEVER OFFERED A REPAIR.
dead = plan("Z")
dead["status"] = "failed"
dz = classify(recs(dead, twin("Z", "proof", "failed"), twin("Z", "falsification", "failed")))
checks.append(("failed planner is offered no repair", all(r[0] != "Z" for r in dz["repair"] + dz["capped"])))
# NEGATIVE CONTROL: a pending planner with a failed round-one lens is still offered its repair.
live_bad = classify(recs(plan("Y"), build("YK") | {"parent": "Y"}, twin("Y", "proof", "complete"),
                         twin("Y", "falsification", "failed")))
checks.append(("pending planner with a refuted lens still gets its repair",
               [r[:2] for r in live_bad["repair"]] == [("Y", "Y-plan-qa-falsification")]))

# A SUB-PLANNER WAITS FOR ITS PARENT PLANNER'S GRADE BEFORE DECOMPOSING.
def sub_tree(parent_lens_status):
    root = plan("R")
    sub = plan("C", parent="R")
    return recs(root, sub, twin("R", "proof", "complete"), twin("R", "falsification", parent_lens_status),
                twin("C", "proof", "pending"), twin("C", "falsification", "pending"))


checks.append(("sub-planner under an ungraded parent is not offered decompose",
               all(r[0] != "C" for r in classify(sub_tree("pending"))["decompose"])))
checks.append(("sub-planner under a green parent is offered decompose",
               ("C", None, None) in classify(sub_tree("complete"))["decompose"]))
checks.append(("ungraded parent with a sub-planner child gets its own lens pair",
               ("R", None, "R-plan-qa-falsification") in classify(sub_tree("pending"))["lens_pair"]))

# RESEARCH IS A PLANNER'S INPUT, NOT ITS DECOMPOSITION.
def asker(research_status, lens_status="complete", research_blockers=()):
    r = {"id": "RQ", "kind": "research", "status": research_status, "parent": "Q",
         "blocked_by": list(research_blockers)}
    return recs(plan("Q"), twin("Q", "proof", lens_status), twin("Q", "falsification", lens_status),
                r, seal("S", "pending"))


checks.append(("unblocked pending research is offered for investigation",
               ("RQ", None, None) in classify(asker("pending"))["investigate"]))
checks.append(("research behind an open seal is not offered",
               classify(asker("pending", research_blockers=["S"]))["investigate"] == []))
checks.append(("green planner with only pending research waits, not decomposes",
               classify(asker("pending"))["decompose"] == []))
checks.append(("green planner whose research landed is offered decompose",
               ("Q", None, None) in classify(asker("complete"))["decompose"]))
checks.append(("ungraded planner with only research children is not lensed",
               classify(asker("complete", lens_status="pending"))["lens_pair"] == []
               and ("Q", None, None) in classify(asker("complete", lens_status="pending"))["decompose"]))
checks.append(("post-seal research does not hold decomposition",
               ("Q", None, None) in classify(asker("pending", research_blockers=["S"]))["decompose"]))
checks.append(("seal holds over a planner whose only children are research",
               all(r[0] != "S" for r in classify(asker("complete"))["seal"])))

# A PRUNED DROPLET (failed, never ran) IS HISTORY; a droplet that ran and failed is not.
pruned = build("PR") | {"status": "failed", "blocked_by": ["PR2"]}
pruned2 = build("PR2") | {"status": "failed"}
pc = classify(recs(pruned, pruned2))
checks.append(("pruned droplets are not reported stuck", all(s[0] not in ("PR", "PR2") for s in pc["stuck"])))
ran = build("RF") | {"status": "failed", "outcome": {"verdict": "refuted"}, "blocked_by": ["PR2"]}
checks.append(("a droplet that ran and failed still surfaces",
               any(s[0] == "RF" for s in classify(recs(ran, pruned2))["stuck"])))

# BUILD-QA HAS NO CAP, and its live round is the highest one minted.
def built(fals_rounds):
    b = build("BD") | {"status": "in_progress", "outcome": {"verdict": "supported"}}
    nodes = [seal("S", "complete"), b, twin("BD", "proof", "complete", phase="build")]
    for i, st in enumerate(fals_rounds):
        t = twin("BD", "falsification", st, phase="build")
        if i:
            t["id"] += f"-r{i + 1}"
        nodes.append(t)
    return classify(recs(*nodes))


r2 = built(["failed", "failed"])
checks.append(("build-QA refuted at round 2 routes to repair, not capped",
               [r[:2] for r in r2["repair"]] == [("BD", "BD-build-qa-falsification-r2")] and r2["capped"] == []))
r3 = built(["failed", "failed", "pending"])
checks.append(("a pending third build-QA round is offered as build_qa",
               ("BD", None, "BD-build-qa-falsification-r3") in r3["build_qa"] and r3["repair"] == []))
checks.append(("round 10 outranks round 9 numerically",
               ("BD", None, "BD-build-qa-falsification-r10")
               in built(["failed"] * 9 + ["pending"])["build_qa"]))

# A PLAN ROUND PAST THE CAP IS STILL CAPPED, never offered a repair.
r3 = plan("P3")
r3_recs = recs(r3, build("P3K") | {"parent": "P3"}, twin("P3", "proof", "complete"),
               twin("P3", "falsification", "failed"),
               twin("P3", "falsification", "failed") | {"id": "P3-plan-qa-falsification-r2"},
               twin("P3", "falsification", "failed") | {"id": "P3-plan-qa-falsification-r3"})
c3 = classify(r3_recs)
checks.append(("a refuted plan round 3 is capped, not repaired",
               [r[:2] for r in c3["capped"]] == [("P3", "P3-plan-qa-falsification-r3")] and c3["repair"] == []))

# AN ABANDONED CLAIM (in_progress, no outcome) IS RE-OFFERED; a landed one is not.
stale = recs(plan("SQ"), build("SQK") | {"parent": "SQ"},
             twin("SQ", "proof", "in_progress"), twin("SQ", "falsification", "complete"))
checks.append(("an in_progress lens with no outcome is offered again",
               ("SQ", "SQ-plan-qa-proof", None) in classify(stale)["lens_pair"]))
landed = recs(plan("SQ"), build("SQK") | {"parent": "SQ"},
              twin("SQ", "proof", "in_progress") | {"outcome": {"verdict": "supported"}},
              twin("SQ", "falsification", "complete"))
checks.append(("an in_progress lens that landed an outcome is not re-offered",
               classify(landed)["lens_pair"] == []))
checks.append(("an abandoned research claim is offered again",
               ("RQ", None, None) in classify(asker("in_progress"))["investigate"]))

# A SEGMENT SEAL RELEASES ITS OWN SUBTREE AND NOTHING ELSE (DL-339).
def seg_seal(nid, status, root):
    return seal(nid, status) | {"target_id": root}


def under(nid, parent):
    return build(nid) | {"parent": parent}


def segments(seg_status, whole_status, *extra):
    return recs(plan("R"), plan("G", parent="R"), seal("W", whole_status),
                seg_seal("GS", seg_status, "G"), under("IN", "G"), under("OUT", "R"), *extra)


open_whole = classify(segments("complete", "pending"))["builder"]
checks.append(("a droplet under a passed segment seal is offered while the whole seal is open",
               ("IN", None, None) in open_whole))
checks.append(("a droplet outside the segment still waits on the open whole seal",
               ("OUT", None, None) not in open_whole))
open_seg = classify(segments("pending", "complete"))["builder"]
checks.append(("a droplet under an open segment seal is held though the whole seal passed",
               ("IN", None, None) not in open_seg and ("OUT", None, None) in open_seg))
nested = classify(segments("complete", "pending", plan("H", parent="G"),
                           seg_seal("HS", "pending", "H"), under("DEEP", "H")))["builder"]
checks.append(("the NEAREST segment seal decides: an open inner seal holds its droplet",
               ("DEEP", None, None) not in nested and ("IN", None, None) in nested))
orphan = classify(recs(plan("R"), plan("G", parent="R"), seg_seal("GS", "complete", "G"),
                       under("OUT", "R")))["builder"]
checks.append(("with only segment seals, a droplet in no scope is never offered", orphan == []))

deep_bad = under("IN", "G") | {"status": "in_progress", "outcome": {"verdict": "supported"}}
rep = classify(recs(plan("R"), plan("G", parent="R"), seal("W", "pending"),
                    seg_seal("GS", "complete", "G"), deep_bad,
                    twin("IN", "proof", "complete", phase="build"),
                    twin("IN", "falsification", "failed", phase="build")))
checks.append(("a build repair under a passed segment seal is offered while the whole seal is open",
               [r[:2] for r in rep["repair"]] == [("IN", "IN-build-qa-falsification")]))


def seg_ready(*extra):
    s = seg_seal("GS", "pending", "G")
    s["blocked_by"] = ["G-plan-qa-proof", "G-plan-qa-falsification"]
    return classify(recs(plan("R"), plan("G", parent="R"), s, under("IN", "G"),
                         twin("G", "proof", "complete"), twin("G", "falsification", "complete"),
                         *extra))["seal"]


checks.append(("a segment seal is offered while a childless planner OUTSIDE its scope waits",
               ("GS", None, None) in seg_ready(plan("ELSE", parent="R"))))
checks.append(("a segment seal is held by a childless planner INSIDE its scope",
               ("GS", None, None) not in seg_ready(plan("SUB", parent="G"))))

for name, ok in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}")
ok = all(o for _, o in checks)
print("RESULT:", "PASS" if ok else "FAIL")
raise SystemExit(0 if ok else 1)
