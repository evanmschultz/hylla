from __future__ import annotations

import json
from collections import Counter, defaultdict
from pathlib import Path


ROOT = Path("/Users/evanschultz/Developer/hylla/hylla/main")
CASCADE = ROOT / "docs/cascades/48-2026-09-10-composite-key"
SEAL = "CK-SEAL-v3"


records = []
for path in sorted(CASCADE.glob("*.json")):
    data = json.loads(path.read_text(encoding="utf-8"))
    if isinstance(data, dict) and "id" in data:
        data["_path"] = str(path)
        records.append(data)

by_id_lists: dict[str, list[dict]] = defaultdict(list)
for record in records:
    by_id_lists[record["id"]].append(record)
by_id = {node_id: values[0] for node_id, values in by_id_lists.items()}


def closure(node_id: str) -> set[str]:
    seen: set[str] = set()
    stack = list(by_id[node_id].get("blocked_by", []))
    while stack:
        current = stack.pop()
        if current in seen:
            continue
        seen.add(current)
        if current in by_id:
            stack.extend(by_id[current].get("blocked_by", []))
    return seen


cycles = []
for node_id in by_id:
    if node_id in closure(node_id):
        cycles.append(node_id)

unresolved = sorted(
    (record["id"], blocker)
    for record in records
    for blocker in record.get("blocked_by", [])
    if blocker not in by_id
)

duplicate_ids = sorted(
    (node_id, len(values))
    for node_id, values in by_id_lists.items()
    if len(values) > 1
)

unordered_same_parent_paths = []
work_kinds = {"probe", "build", "audit"}
work = [r for r in records if r.get("kind") in work_kinds and r.get("status") != "failed"]
for index, left in enumerate(work):
    for right in work[index + 1 :]:
        if left.get("parent") != right.get("parent"):
            continue
        shared = sorted(set(left.get("paths", [])) & set(right.get("paths", [])))
        if not shared:
            continue
        if left["id"] not in closure(right["id"]) and right["id"] not in closure(left["id"]):
            unordered_same_parent_paths.append((left["id"], right["id"], shared))

live_plans_behind_seal = sorted(
    record["id"]
    for record in records
    if record.get("kind") == "plan"
    and record.get("status") != "failed"
    and SEAL in closure(record["id"])
)

active_work = sorted(record["id"] for record in work)
active_parentless_work = sorted(
    record["id"] for record in work if not record.get("parent")
)
missing_parent = sorted(
    (record["id"], record.get("parent"))
    for record in work
    if record.get("parent") not in by_id
)
missing_qa_targets = sorted(
    (record["id"], record.get("target_id"))
    for record in records
    if record.get("kind") in {"qa-proof", "qa-falsification"}
    and record.get("target_id") not in by_id
)
active_work_not_behind_seal = sorted(
    record["id"] for record in work if SEAL not in closure(record["id"])
)

seal = by_id[SEAL]
seal_blockers = seal.get("blocked_by", [])
qa_targets: dict[str, dict[str, list[dict]]] = defaultdict(lambda: defaultdict(list))
for record in records:
    if record.get("qa_phase") == "plan" and record.get("target_id"):
        qa_targets[record["target_id"]][record["kind"]].append(record)

latest_live_plan_qa = []
for target, kinds in sorted(qa_targets.items()):
    for kind, candidates in sorted(kinds.items()):
        live = [r for r in candidates if r.get("status") != "failed"]
        if not live:
            continue
        latest = max(live, key=lambda r: (r.get("created", ""), r["id"]))
        latest_live_plan_qa.append(
            (target, kind, latest["id"], latest.get("status"), latest["id"] in seal_blockers)
        )

print(f"records={len(records)}")
print("status_counts=" + json.dumps(Counter(r.get("status") for r in records), sort_keys=True))
print("kind_counts=" + json.dumps(Counter(r.get("kind") for r in records), sort_keys=True))
print(f"duplicate_ids={duplicate_ids}")
print(f"unresolved_blockers={unresolved}")
print(f"cycle_nodes={cycles}")
print(f"unordered_same_parent_same_path={unordered_same_parent_paths}")
print(f"active_work_count={len(active_work)} active_work={active_work}")
print(f"active_parentless_work={active_parentless_work}")
print(f"missing_parent={missing_parent}")
print(f"missing_qa_targets={missing_qa_targets}")
print(f"active_work_not_behind_{SEAL}={active_work_not_behind_seal}")
print(f"live_plans_behind_{SEAL}={live_plans_behind_seal}")
print("seal_blockers=" + json.dumps(seal_blockers))
print("latest_live_plan_qa:")
for row in latest_live_plan_qa:
    print("  " + "\t".join(map(str, row)))
