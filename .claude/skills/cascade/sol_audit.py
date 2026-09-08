#!/usr/bin/env python3
"""Tool-call audit for a `codex exec --json` capture.

HYLLA §5 requires the orchestrator to audit EVERY delegate's chronological tool-call stream
before accepting its result. `.claude/agent-audits/*.toon` covers Claude-family subagents
through the hook path; codex passes through no hook, so Sol runs had no audit at all and were
being accepted on their verdict text. Measured 2026-09-08: a Sol run left a production file
mutated and it surfaced through the commit hook, not through review; a second modified a file
on a task whose brief said in bold to modify nothing.

The stream carries what is needed. Each tool use is an `item.started` then an `item.completed`
sharing one `item.id`:
  command_execution  {id, command, aggregated_output, exit_code, status}
  file_change        {id, status, changes: [{path, kind}]}
Statuses run in_progress -> completed | failed.

Reports MUTATIONS and RISK first, because a Sol dispatch holds workspace-write unconditionally
(cargo cannot run without it) and a brief saying "read only" is advisory, never a boundary.
"""

import argparse
import json
import pathlib
import re
import sys
from collections import Counter

# A command string is not a capability boundary either — these are RECOGNISERS that raise a
# flag for a human to read, never a gate. Anything glued, aliased or quoted past them is why
# the effect-level compare (git status before/after) remains the real check.
GIT_MUTATING = re.compile(
    r"\bgit\s+(add|commit|push|merge|rebase|reset|checkout|switch|stash|restore|mv|rm|tag|branch\s+-\w*[dD])\b"
)
# Anchored on the redirect TARGET, not on `docs/` appearing anywhere after a `>`. The looser
# form fired on read-only `jq` filters that merely contained both characters.
DOCS_WRITE = re.compile(r"(?:>>?|\btee\b)\s*['\"]?\S*docs/|\bnode\.py\b")


def _in_scope(touched: str, allow: str) -> bool:
    """Does an ABSOLUTE reported path fall under a repo-relative declared prefix?

    Suffix matching, because the audit runs from the worktree while the stream carries whatever
    root the sandbox used, and those roots differ across worktrees. The separator on the allow
    side is what keeps `crates/hylla-run` from swallowing `crates/hylla-runtime`: a bare prefix
    compare is the substring trap, and this audit exists to catch exactly that class elsewhere.
    """
    a = allow.strip("/")
    t = touched.replace("\\", "/")
    return t == a or f"/{a}/" in f"/{t}/" or t.startswith(f"{a}/")


def events(path):
    for n, line in enumerate(pathlib.Path(path).read_text(errors="replace").splitlines(), 1):
        line = line.strip()
        if not line:
            continue
        try:
            yield n, json.loads(line)
        except json.JSONDecodeError:
            # A garbled line is itself worth surfacing: it means the capture is degraded and
            # any absence claim drawn from it is unsafe.
            yield n, {"type": "__unparseable__", "raw": line[:200]}


def audit(path, allow_prefixes):
    cmds, files, unparseable = {}, {}, []
    kinds = Counter()
    terminal = None
    for _, ev in events(path):
        t = ev.get("type")
        if t == "__unparseable__":
            unparseable.append(ev["raw"])
            continue
        if t in {"turn.completed", "turn.failed", "error"}:
            terminal = t
        item = ev.get("item")
        if not isinstance(item, dict):
            continue
        kind, iid = item.get("type"), item.get("id")
        kinds[kind] += 1
        if kind == "command_execution":
            # item.completed carries the outcome; keep the latest view of each id.
            cmds[iid] = {
                "command": item.get("command", ""),
                "exit_code": item.get("exit_code"),
                "status": item.get("status"),
            }
        elif kind == "file_change":
            for ch in item.get("changes") or []:
                files[(iid, ch.get("path"))] = ch.get("kind")

    touched = sorted({p for (_, p) in files})
    # codex reports ABSOLUTE paths; a scope is named repo-relative. Comparing them raw flagged
    # every in-scope write as out-of-scope — a false RED on the audit that exists to catch a real
    # one, which is the direction that gets an audit ignored.
    out_of_scope = [
        p for p in touched
        if p and allow_prefixes and not any(_in_scope(p, a) for a in allow_prefixes)
    ]
    docs_writes = [p for p in touched if p and "/docs/" in p]
    git_muts = [c["command"] for c in cmds.values() if GIT_MUTATING.search(c["command"] or "")]
    redirect_hits = [
        c["command"] for c in cmds.values() if DOCS_WRITE.search(c["command"] or "")
    ]
    failed = [c for c in cmds.values() if c["status"] == "failed" or (c["exit_code"] or 0) != 0]

    print(f"capture: {path}")
    print(f"terminal event: {terminal or 'NONE — run did not finish; treat findings as partial'}")
    if unparseable:
        print(f"UNPARSEABLE LINES: {len(unparseable)} — capture degraded, absence claims unsafe")
    print(f"item kinds: {dict(kinds)}")
    print(f"commands: {len(cmds)}  file_change items: {len({i for i, _ in files})}  files touched: {len(touched)}")

    print("\n== FILES THE RUN MODIFIED ==")
    print("  (none)" if not touched else "")
    for p in touched:
        flag = " <<< OUTSIDE DECLARED SCOPE" if p in out_of_scope else ""
        print(f"  {p}{flag}")

    print("\n== RISK ==")
    for label, rows in (
        ("docs/ write", docs_writes),
        ("git-mutating command", git_muts),
        ("redirect or node.py near docs/", redirect_hits),
    ):
        for r in rows:
            print(f"  {label}: {r[:160]}")
    if not (docs_writes or git_muts or redirect_hits or out_of_scope):
        print("  no recogniser fired — NOT a proof of absence; reconcile `git status` yourself")

    print(f"\nfailed/non-zero commands: {len(failed)}")
    for c in failed[:10]:
        print(f"  exit={c['exit_code']} status={c['status']} :: {(c['command'] or '')[:130]}")

    verdict = "RED" if (out_of_scope or docs_writes) else "REVIEW"
    print(f"\nAUDIT: {verdict}")
    print("A clean audit is necessary and NOT sufficient: run `git status --short` and reconcile")
    print("every change against this dispatch's declared scope before accepting the result.")
    return 1 if verdict == "RED" else 0


if __name__ == "__main__":
    # __doc__ is None under -OO, and this runs behind `python3 -B` from briefs.
    ap = argparse.ArgumentParser(description=(__doc__ or "codex tool-call audit").split("\n")[0])
    ap.add_argument("jsonl")
    ap.add_argument(
        "--allow",
        action="append",
        default=[],
        help="path prefix this dispatch was scoped to write; repeatable. "
        "Omit and no scope check runs — which is the weaker audit, so prefer naming it.",
    )
    a = ap.parse_args()
    sys.exit(audit(a.jsonl, a.allow))
