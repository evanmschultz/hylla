#!/usr/bin/env python3
"""Field-level writer for cascade node records — the ONLY write path.

Agents hold no file-write tool and cannot redirect into docs/cascades/. They call
this, so a field the subcommand does not expose is unreachable rather than merely
forbidden. Stands in for the Hylla MCP + kanban surface until that ships; delete
both this and its hook exemption once Hylla writes its own nodes (RM25).

    node.py create  <dir> --id X --cascade C --parent P --kind plan --title T --objective O [...]
    node.py set     <dir> --id X --field status --value complete
    node.py comment <dir> --id X --author orchestrator --body "..."
    node.py outcome <dir> --id X --verdict supported --status complete [--evidence E ...]
    node.py block   <dir> --id X --on Y
"""
import argparse, json, pathlib, sys

KINDS = {"plan", "build", "probe", "research", "qa-proof", "qa-falsification",
         "audit", "retro", "closeout", "human-verify"}
STRUCTURAL = {"cascade", "drop", "segment", "confluence", "droplet"}
STATUSES = {"pending", "in_progress", "complete", "failed", "blocked"}
# Terminal states are terminal. Reopening rewrites history the audit trail rests on.
LEGAL_NEXT = {
    "pending": {"in_progress", "blocked", "failed"},
    "in_progress": {"complete", "failed", "blocked"},
    "blocked": {"pending", "in_progress", "failed"},
    "complete": set(),
    "failed": set(),
}
# Fields `set` may touch. sizing/outcome/comments/blocked_by are absent BY DESIGN:
# sizing is planner-authored and re-derived by QA (DL-152), outcome has its own
# transition-checked subcommand, comments is append-only, blocked_by has `block`.
SETTABLE = {"status", "title", "objective", "risky", "require_children_complete"}
SEALING = {"supported", "sealed", "sealed-pre-fork", "supported-pre-fork"}


def die(msg: str):
    print(f"REFUSED: {msg}", file=sys.stderr)
    raise SystemExit(2)


def load(d: pathlib.Path, nid: str):
    f = d / f"{'cascade' if (d / 'cascade.json').exists() and _is_root(d, nid) else nid}.json"
    if not f.exists():
        die(f"no node {nid!r} in {d}")
    return f, json.loads(f.read_text())


def _is_root(d: pathlib.Path, nid: str) -> bool:
    root = d / "cascade.json"
    try:
        return json.loads(root.read_text()).get("id") == nid
    except Exception:
        return False


def save(f: pathlib.Path, n: dict):
    f.write_text(json.dumps(n, indent=2) + "\n")
    print(f"OK {f.name}")


def cmd_create(a):
    d = pathlib.Path(a.dir)
    if not d.is_dir():
        die(f"{d} is not a directory — create the cascade dir first")
    if a.kind not in KINDS:
        die(f"kind {a.kind!r} not in {sorted(KINDS)}")
    if a.structural_type not in STRUCTURAL:
        die(f"structural_type {a.structural_type!r} not in {sorted(STRUCTURAL)}")
    f = d / f"{a.id}.json"
    if f.exists():
        die(f"{a.id} already exists — use `set`, never a silent overwrite")
    if a.kind.startswith("qa") and not a.target_id:
        die("a QA node needs --target-id")
    if a.kind.startswith("qa") and a.qa_phase not in ("plan", "build"):
        die("a QA node needs --qa-phase plan|build")
    n = {
        "id": a.id, "cascade": a.cascade, "parent": a.parent,
        "structural_type": a.structural_type, "kind": a.kind, "lens": a.lens,
        "title": a.title, "objective": a.objective, "status": "pending",
        "risky": a.risky, "blocked_by": a.blocked_by or [],
        "paths": a.paths or [], "crates": a.crates or [],
        "acceptance": a.acceptance or [], "context_blocks": [],
        "sizing": {"prod_symbols": a.prod_symbols, "prod_loc": a.prod_loc,
                   "test_loc": a.test_loc, "prod_files": a.prod_files},
        "validation_plan": a.validation_plan or [], "unknowns": [], "seams": [],
        "require_children_complete": a.require_children_complete,
        "target_id": a.target_id, "qa_phase": a.qa_phase,
        "comments": [], "outcome": None,
    }
    save(f, n)


def cmd_set(a):
    if a.field not in SETTABLE:
        die(f"field {a.field!r} is not settable here (settable: {sorted(SETTABLE)}). "
            "sizing/outcome/comments/blocked_by have their own rules")
    f, n = load(pathlib.Path(a.dir), a.id)
    if a.field == "status":
        if a.value not in STATUSES:
            die(f"status {a.value!r} not in {sorted(STATUSES)}")
        cur = n.get("status")
        if a.value != cur and a.value not in LEGAL_NEXT.get(cur, set()):
            die(f"illegal transition {cur} -> {a.value}. Legal: "
                f"{sorted(LEGAL_NEXT.get(cur, set())) or 'none — terminal'}")
        if a.value == "complete" and str(n.get("kind", "")).startswith("qa"):
            oc = n.get("outcome") or {}
            if str(oc.get("verdict", "")).strip().lower() not in SEALING:
                die("a QA node may only be `complete` with a SEALING verdict — "
                    "a refuting lens is `failed` (DL-212). Use `outcome` first")
        n["status"] = a.value
    else:
        n[a.field] = {"true": True, "false": False}.get(str(a.value).lower(), a.value)
    save(f, n)


def cmd_comment(a):
    f, n = load(pathlib.Path(a.dir), a.id)
    n.setdefault("comments", []).append(
        {"ts": a.ts, "author": a.author, "body": a.body})
    save(f, n)


def cmd_outcome(a):
    f, n = load(pathlib.Path(a.dir), a.id)
    if n.get("outcome"):
        die(f"{a.id} already has an outcome — outcomes are written once")
    cur = n.get("status")
    if a.status not in LEGAL_NEXT.get(cur, set()) and a.status != cur:
        die(f"illegal transition {cur} -> {a.status}")
    if str(n.get("kind", "")).startswith("qa") and a.status == "complete" \
            and a.verdict.strip().lower() not in SEALING:
        die("refuting verdict cannot be `complete` — use --status failed (DL-212)")
    n["outcome"] = {"verdict": a.verdict, "evidence": a.evidence or [], "ts": a.ts}
    n["status"] = a.status
    save(f, n)


def cmd_block(a):
    d = pathlib.Path(a.dir)
    f, n = load(d, a.id)
    if not (d / f"{a.on}.json").exists() and not _is_root(d, a.on):
        die(f"blocker {a.on!r} does not exist — dangling blocked_by is a validation error")
    if a.on == a.id:
        die("a node cannot block itself")
    if a.on not in n["blocked_by"]:
        n["blocked_by"].append(a.on)
    save(f, n)


p = argparse.ArgumentParser(prog="node.py", description=__doc__)
sub = p.add_subparsers(dest="cmd", required=True)


def common(sp):
    sp.add_argument("dir")
    sp.add_argument("--id", required=True)
    return sp


c = common(sub.add_parser("create"))
c.add_argument("--cascade", required=True)
c.add_argument("--parent", default=None)
c.add_argument("--structural-type", dest="structural_type", required=True)
c.add_argument("--kind", required=True)
c.add_argument("--title", required=True)
c.add_argument("--objective", required=True)
c.add_argument("--lens", default=None)
c.add_argument("--risky", action="store_true")
c.add_argument("--blocked-by", dest="blocked_by", action="append")
c.add_argument("--paths", action="append")
c.add_argument("--crates", action="append")
c.add_argument("--acceptance", action="append")
c.add_argument("--validation-plan", dest="validation_plan", action="append")
c.add_argument("--target-id", dest="target_id", default=None)
c.add_argument("--qa-phase", dest="qa_phase", default=None)
c.add_argument("--prod-symbols", dest="prod_symbols", type=int, default=0)
c.add_argument("--prod-loc", dest="prod_loc", type=int, default=0)
c.add_argument("--test-loc", dest="test_loc", type=int, default=0)
c.add_argument("--prod-files", dest="prod_files", type=int, default=0)
c.add_argument("--require-children-complete", dest="require_children_complete",
               action="store_true")
c.set_defaults(fn=cmd_create)

s = common(sub.add_parser("set"))
s.add_argument("--field", required=True)
s.add_argument("--value", required=True)
s.set_defaults(fn=cmd_set)

m = common(sub.add_parser("comment"))
m.add_argument("--author", required=True)
m.add_argument("--body", required=True)
m.add_argument("--ts", required=True)
m.set_defaults(fn=cmd_comment)

o = common(sub.add_parser("outcome"))
o.add_argument("--verdict", required=True)
o.add_argument("--status", required=True)
o.add_argument("--ts", required=True)
o.add_argument("--evidence", action="append")
o.set_defaults(fn=cmd_outcome)

b = common(sub.add_parser("block"))
b.add_argument("--on", required=True)
b.set_defaults(fn=cmd_block)

if __name__ == "__main__":
    args = p.parse_args()
    args.fn(args)
