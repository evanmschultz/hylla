#!/usr/bin/env python3
"""Repair .ta/index.toml cascade entries.

WHY THIS EXISTS
---------------
`ta index rebuild` is RECOVERY-ONLY for multi-file TOML dbs: it can only
re-index brackets whose key STARTS WITH a declared type name (see ta
internal/index/rebuild.go `indexTOMLBuf` -> `listAtPrefix` with
`prefix = typeName`). Cascade records use SEMANTIC bracket keys
(`[root]`, `[droplet_46_1]`, `[planner_40_1]`, `[qa_proof_20_plan]`...)
that do NOT start with a type name, so a from-scratch rebuild indexes
ZERO cascade records and every `mcp__ta__get` on a drop fails with
"type unresolved ... db has multiple declared types".

Normally the authoritative id->type mapping is written incrementally by
`ops.Create`/`ops.Update`; a clean `ta index rebuild` (or a fresh
container that regenerated the index) destroys it. This script
reconstructs it from each record's own fields and is IDEMPOTENT.

DO NOT run `ta index rebuild` against this project. If you must, run this
script immediately afterwards. mcp__ta__create/update preserve the index.

Type discrimination (validated against all on-disk records):
  role == 'qa-proof'         -> qa_proof          (wins over structural_type)
  role == 'qa-falsification' -> qa_falsification  (wins over structural_type)
  'failure_kind' in fields   -> failure
  structural_type in {drop,droplet,segment,confluence} -> that type
  role == 'planner' (fallback) -> planner
"""
import tomllib, glob, re, sys, os, datetime

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
INDEX = os.path.join(ROOT, ".ta", "index.toml")
DEFAULT_TS = "2026-06-04T00:00:00Z"


def rectype(fields):
    role = fields.get("role")
    if role == "qa-proof":
        return "qa_proof"
    if role == "qa-falsification":
        return "qa_falsification"
    if "failure_kind" in fields:
        return "failure"
    st = fields.get("structural_type")
    if st in ("drop", "droplet", "segment", "confluence"):
        return st
    if role == "planner":
        return "planner"
    return None


def norm_ts(v):
    s = str(v).strip().replace(" ", "T") if v else DEFAULT_TS
    try:
        datetime.datetime.fromisoformat(s.replace("Z", "+00:00"))
    except Exception:
        s = DEFAULT_TS
    return s


def main():
    entries, unresolved = [], []
    for path in sorted(glob.glob(os.path.join(ROOT, ".ta/cascade/drops/drop_*/drop.toml"))):
        dirn = os.path.basename(os.path.dirname(path))
        with open(path, "rb") as fh:
            data = tomllib.load(fh)
        for bracket, fields in data.items():
            if not isinstance(fields, dict):
                continue
            t = rectype(fields)
            if t is None:
                unresolved.append(f"{path}::[{bracket}] fields={sorted(fields)[:6]}")
                continue
            entries.append((f"{dirn}.drop.{bracket}", t,
                            norm_ts(fields.get("created_at")),
                            norm_ts(fields.get("updated_at"))))
    if unresolved:
        sys.exit("UNRESOLVED records (aborting):\n" + "\n".join(unresolved))

    text = open(INDEX).read()
    # Strip any existing cascade (drop_*) table blocks for idempotency.
    out, skip = [], False
    for line in text.splitlines(keepends=True):
        m = re.match(r"^\[([^\]]+)\]", line)
        if m:
            skip = m.group(1).startswith("drop_")
        if not skip:
            out.append(line)
    base = "".join(out).rstrip("\n") + "\n"

    blocks = "".join(
        f"\n[{cid}]\ncreated = {ca}\ndb_name = 'cascade'\ntype = '{t}'\nupdated = {ua}\n"
        for cid, t, ca, ua in entries
    )
    open(INDEX, "w").write(base + blocks)

    with open(INDEX, "rb") as fh:
        tomllib.load(fh)  # validate
    from collections import Counter
    print(f"reindexed {len(entries)} cascade records: {dict(Counter(t for _, t, _, _ in entries))}")


if __name__ == "__main__":
    main()
