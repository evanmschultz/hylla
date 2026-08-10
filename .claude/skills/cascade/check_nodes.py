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

# Every planner node MUST have both QA twins (METHODOLOGY §5.3), authored independently (§4.6).
# Derived ids exist precisely so a MISSING QA node is detectable by name construction.
for nid, n in nodes.items():
    if n.get("kind") != "plan":
        continue
    for lens in ("plan-qa-proof", "plan-qa-falsification"):
        want = f"{nid}-{lens}"
        q = nodes.get(want)
        if q is None:
            problems.append(f"{nid}: planner node MISSING plan-QA twin '{want}'")
            continue
        if q.get("target_id") != nid:
            problems.append(f"{want}: target_id must be '{nid}', got {q.get('target_id')!r}")
        if nid not in (q.get("blocked_by") or []):
            problems.append(f"{want}: must be blocked_by '{nid}'")

# FORMAT.md: unknown keys are a validation error, not a warning.
KNOWN = set(REQUIRED) | set(PLANNER_FIELDS) | {
    "parent","lens","risky","multiplicity","require_children_complete",
    "target_id","qa_phase","comments","outcome",
}
for nid, n in nodes.items():
    for k in n:
        if k not in KNOWN:
            problems.append(f"{nid}: UNKNOWN key '{k}' — not in the FORMAT.md schema")

qa = [k for k, n in nodes.items() if n.get("kind","").startswith("qa")]
print(f"nodes={len(nodes)}  qa_nodes={len(qa)}  problems={len(problems)}")
for p in problems: print("  FAIL:", p)
print("RESULT:", "GREEN" if not problems else "RED")
sys.exit(1 if problems else 0)
