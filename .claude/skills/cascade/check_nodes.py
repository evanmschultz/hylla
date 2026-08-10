#!/usr/bin/env python3
"""Validate a cascade node directory against docs/cascades/FORMAT.md. Fail loud."""
import json, sys, pathlib

REQUIRED = ["id","cascade","structural_type","kind","title","objective","status",
            "blocked_by","acceptance","unknowns"]
PLANNER_FIELDS = ["paths","crates","context_blocks","sizing","validation_plan"]

d = pathlib.Path(sys.argv[1])
nodes, problems = {}, []

for f in sorted(d.glob("*.json")):
    try:
        n = json.loads(f.read_text())
    except Exception as e:
        problems.append(f"{f.name}: INVALID JSON — {e}"); continue
    nid = n.get("id")
    if not nid:
        problems.append(f"{f.name}: no id"); continue
    stem = f.stem
    if stem != nid and stem != "cascade":
        problems.append(f"{f.name}: filename/id mismatch (id={nid})")
    if nid in nodes:
        problems.append(f"DUPLICATE id {nid}")
    nodes[nid] = n
    for k in REQUIRED:
        if k not in n:
            problems.append(f"{nid}: missing required key '{k}'")
    if n.get("kind") in ("build","probe") and n.get("structural_type") == "droplet":
        for k in PLANNER_FIELDS:
            if k not in n:
                problems.append(f"{nid}: droplet missing planner field '{k}'")
    if n.get("kind","").startswith("qa"):
        if not n.get("target_id"):
            problems.append(f"{nid}: QA node without target_id")
        if n.get("qa_phase") not in ("plan","build"):
            problems.append(f"{nid}: QA node qa_phase must be 'plan' or 'build', got {n.get('qa_phase')!r}")
    for cb in n.get("context_blocks") or []:
        st = cb.get("anchor_state")
        if st not in ("existing","new"):
            problems.append(f"{nid}: context_block ref={cb.get('ref')!r} anchor_state must be 'existing' or 'new', got {st!r}")

# blocked_by resolution
for nid, n in nodes.items():
    for b in n.get("blocked_by") or []:
        if b not in nodes:
            problems.append(f"{nid}: DANGLING blocked_by -> {b}")

# cycles (Kahn)
indeg = {k: 0 for k in nodes}
for nid, n in nodes.items():
    for b in n.get("blocked_by") or []:
        if b in nodes: indeg[nid] += 1
q = [k for k, v in indeg.items() if v == 0]; seen = 0
while q:
    cur = q.pop(); seen += 1
    for nid, n in nodes.items():
        if cur in (n.get("blocked_by") or []):
            indeg[nid] -= 1
            if indeg[nid] == 0: q.append(nid)
if seen != len(nodes):
    problems.append(f"CYCLE: only {seen} of {len(nodes)} nodes topologically ordered")

def require_twins(nid, phase, why):
    """Assert both QA lenses exist for <nid> at <phase>, targeted and blocked correctly.

    Derived ids exist precisely so a MISSING QA node is detectable by name construction.
    """
    for lens in ("proof", "falsification"):
        want = f"{nid}-{phase}-qa-{lens}"
        q = nodes.get(want)
        if q is None:
            problems.append(f"{nid}: MISSING {phase}-QA twin '{want}' ({why})")
            continue
        if q.get("target_id") != nid:
            problems.append(f"{want}: target_id must be '{nid}', got {q.get('target_id')!r}")
        if q.get("qa_phase") != phase:
            problems.append(f"{want}: qa_phase must be {phase!r}, got {q.get('qa_phase')!r}")
        if nid not in (q.get("blocked_by") or []):
            problems.append(f"{want}: must be blocked_by '{nid}'")

# PLAN-QA: required on every planner node the moment it exists (§5.3). It gates descent, so it
# cannot be deferred — a plan with no plan-QA may not spawn children at all.
for nid, n in nodes.items():
    if n.get("kind") == "plan":
        require_twins(nid, "plan", "METHODOLOGY §5.3")

# BUILD-QA: required on planner nodes (§5.2) and on every BUILD droplet (§5.4, DL-213 — the
# RISKY-only tier is repealed). These appear LATER in the node's life than plan-QA, so the
# assertion is tied to `complete`: a node MAY be pending/in_progress without them, and MAY NOT
# be complete with them missing. That is what makes `complete` unclaimable without QA.
#
# Deliberately EXEMPT: qa-*, probe, audit, human-verify, research. Those kinds ARE verification
# or evidence dispatches; requiring twins on them recurses without bottom.
BUILD_QA_KINDS = {"plan", "build"}
for nid, n in nodes.items():
    if n.get("kind") not in BUILD_QA_KINDS:
        continue
    if n.get("status") != "complete":
        continue
    require_twins(nid, "build", "DL-213 — a node cannot be complete without build-QA")

# DL-212 SEAL, STRUCTURAL. A QA node is `complete` only when its verdict SEALS. Marking a
# refuting lens complete unblocks every dependent that named it in blocked_by — which is the
# whole seal, silently gone, with the checker GREEN. Found round 4 on t0-eviction, where both
# plan-QA records sat `complete` carrying `not supported` while A0/B0/P0 listed them as blockers.
# The "no builder may dispatch" bar lived only in comments, and this cascade's own ruling is that
# COMMENTS DO NOT BOUND EXECUTION. A refuting lens belongs in `failed` (first-class, §8).
SEALING_VERDICTS = {"supported", "sealed", "sealed-pre-fork", "supported-pre-fork"}
for nid, n in nodes.items():
    if not n.get("kind", "").startswith("qa") or n.get("status") != "complete":
        continue
    oc = n.get("outcome")
    if not isinstance(oc, dict) or not oc.get("verdict"):
        problems.append(f"{nid}: QA node is 'complete' with no outcome.verdict — a QA node "
                        f"cannot be complete without a recorded verdict (DL-212)")
        continue
    v = str(oc["verdict"]).strip().lower()
    if v not in SEALING_VERDICTS:
        problems.append(f"{nid}: QA node is 'complete' but its verdict {oc['verdict']!r} does not "
                        f"SEAL. A refuting lens must be status 'failed', not 'complete' — "
                        f"otherwise its dependents are structurally unblocked (DL-212). "
                        f"Sealing verdicts: {sorted(SEALING_VERDICTS)}")

# FORMAT.md: unknown keys are a validation error, not a warning.
KNOWN = set(REQUIRED) | set(PLANNER_FIELDS) | {
    "parent","lens","risky","multiplicity","require_children_complete",
    "target_id","qa_phase","comments","outcome","seams",
}

# seams[] entries must carry all three refs (METHODOLOGY §5.5). Empty list is
# legal; a half-specified seam is not — it is the undefined-term failure that
# made the first planner substitute whole-tree rg scans.
for nid, n in nodes.items():
    for s in n.get("seams") or []:
        for k in ("producer_ref", "consumer_ref", "wire_ref"):
            if not s.get(k):
                problems.append(f"{nid}: seam missing '{k}' — all three refs "
                                f"are required (got {sorted(s)})")
for nid, n in nodes.items():
    for k in n:
        if k not in KNOWN:
            problems.append(f"{nid}: UNKNOWN key '{k}' — not in the FORMAT.md schema")

qa = [k for k, n in nodes.items() if n.get("kind","").startswith("qa")]
print(f"nodes={len(nodes)}  qa_nodes={len(qa)}  problems={len(problems)}")
for p in problems: print("  FAIL:", p)
print("RESULT:", "GREEN" if not problems else "RED")
sys.exit(1 if problems else 0)
