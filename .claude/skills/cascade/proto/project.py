"""Project cascade records into the three shapes a viewer draws. READ ONLY — no record is written.

THE TREE IS THE AUTHORITY, NEVER THIS FILE. Buckets and columns are `advance.classify`'s own keys, so
a viewer cannot disagree with the dispatcher about what a node owes; a single record is whatever
`node.py show` projects. Nothing here decides anything — a policy encoded here would be a second
source of truth for state that already has one.
"""

from __future__ import annotations

import contextlib
import io
import json
import os
import subprocess
import sys
import time
from typing import Any, Iterable

PROTO = os.path.dirname(os.path.abspath(__file__))
SKILL = os.path.dirname(PROTO)
REPO = os.path.dirname(os.path.dirname(os.path.dirname(SKILL)))

sys.path.insert(0, SKILL)
import advance  # noqa: E402

NODE_PY = os.path.join(SKILL, "node.py")

# Past this the payload reports what it dropped rather than shipping a graph nobody measured.
NODE_LIMIT = 3000

# A record in one of these owes nothing and can never owe anything again.
TERMINAL = frozenset({"complete", "failed"})

# `node.py show` defaults to its contract set, which omits the fields a board draws with. Naming the
# union keeps the projection node.py's while still carrying what the viewer renders.
SHOW_FIELDS = (
    "id", "cascade", "kind", "structural_type", "status", "parent", "blocked_by", "title",
    "objective", "acceptance", "validation_plan", "paths", "crates", "unknowns", "seams",
    "context_blocks", "sizing", "outcome", "superseded_by", "target_id", "qa_phase", "lens",
    "risky", "discharged", "verdict", "evidence", "ts",
)
SHOW_COMMENTS = 200

Record = dict[str, Any]


def _nid(item: Any) -> str:
    """`classify` yields a bare id or a tuple whose head is the id."""
    return item[0] if isinstance(item, (list, tuple)) else item


def _dirs(root: str) -> list[str]:
    return sorted(d for d in os.listdir(root)
                  if not d.startswith(".") and os.path.isdir(os.path.join(root, d)))


def _all_terminal(recs: dict[str, Record]) -> bool:
    return all(r.get("status") in TERMINAL or advance.superseded(r, recs) for r in recs.values())


def _load(root: str, live_only: bool, only: str | None = None) -> tuple[
        dict[str, dict[str, Record]], list[str], list[dict[str, str]], list[dict[str, str]]]:
    """Each cascade read ONCE. Returns (records by cascade, skipped names, refusals, escalations).

    A directory `advance.load` refuses is REPORTED, never dropped: a board silently short one
    cascade advertises work as absent that is merely unreadable, which is the exact failure
    `advance.load` dies to prevent.

    ESCALATIONS ARE COLLECTED BEFORE THE LIVENESS FILTER AND ARE NEVER SUBJECT TO IT. Someone is
    waiting on the other end of one, and a cascade being finished is not evidence that nobody is:
    the filter answers "is there work here", which is a different question. The scan is free because
    the records were read to decide the skip.
    """
    loaded: dict[str, dict[str, Record]] = {}
    skipped: list[str] = []
    errors: list[dict[str, str]] = []
    escalations: list[dict[str, str]] = []
    for name in _dirs(root):
        if only is not None and name != only:
            continue
        said = io.StringIO()
        try:
            with contextlib.redirect_stdout(said):
                recs = advance.load(os.path.join(root, name))
        except SystemExit:
            errors.append({"cascade": name, "error": said.getvalue().strip() or "advance.load refused"})
            continue
        escalations.extend(_escalations(name, recs))
        if live_only and _all_terminal(recs):
            skipped.append(name)
            continue
        loaded[name] = recs
    return loaded, skipped, errors, escalations


def _escalations(cascade: str, recs: dict[str, Record]) -> list[dict[str, str]]:
    """Every record whose latest comment is WAITING ON SOMEONE, at that comment.

    ADDRESSED IS ENOUGH; ESCALATION IS NOT REQUIRED. Surfacing only `escalate` made the channel
    one-way: an agent shouting for help appeared, while an ordinary message the orchestrator
    addressed to the developer arrived nowhere he would ever look. A `receiver` IS the claim that
    someone is waiting, and the flag only says how loudly.

    Only the latest such comment per record matters: an answered message is superseded by the
    reply, and showing the whole archive buries the one thing actually waiting.
    """
    out: list[dict[str, str]] = []
    for nid, rec in sorted(recs.items()):
        # APPEND ORDER IS CAUSAL ORDER; `ts` IS NOT. Every comment is appended by node.py, so the
        # array is the one clock every writer shares. Agents choose their own `ts` and round it,
        # which put a reply BEFORE the ask it answered and left the ask open on the board forever.
        comments = [c for c in (rec.get("comments") or []) if isinstance(c, dict)]
        # A REPLY FROM THE PERSON ASKED CLOSES THE ASK. Without this rule a thread could never be
        # cleared: the developer's "do I need to do anything?" pointed at the orchestrator, the
        # orchestrator's "no" pointed back, and both stayed on the board forever.
        # A COMMENT ADDRESSED TO ONESELF IS A WITHDRAWAL. The asker has no other way to take an ask
        # back — the developer answered eleven forks with one sentence, and the asker must be able
        # to clear the other ten without the developer typing on each. The orchestrator may also
        # withdraw ANY ask addressed to the developer: routing what reaches him is the
        # orchestrator's job, and an agent's ask he never needed to see is the orchestrator's to
        # take over.
        # AN UNROUTED ESCALATION IS ADDRESSED TO THE ORCHESTRATOR. Routing is the orchestrator's
        # job, so a flag with no receiver waits on him and his reply closes it; it never reaches the
        # developer's strip on its own.
        open_ask: dict[str, Any] | None = None
        for c in comments:
            author = _principal(c.get("author"))
            receiver = _principal(c.get("receiver"))
            if open_ask is not None and author == (_principal(open_ask.get("receiver")) or "orch"):
                open_ask = None
            if receiver and author == receiver:
                # Addressed to oneself is never an ask; nobody else is waiting.
                if open_ask is not None and (
                        author == _principal(open_ask.get("author"))
                        or (author == "orch" and _principal(open_ask.get("receiver")) == "evan")):
                    open_ask = None
                continue
            if c.get("escalate") or receiver:
                open_ask = c
        if open_ask is None:
            continue
        # `principal` is the receiver after aliasing, so a viewer can fold "not for me" without
        # knowing the three spellings of the developer or the two of the orchestrator.
        out.append({"cascade": cascade, "id": nid, "title": str(rec.get("title") or ""),
                    "receiver": str(open_ask.get("receiver") or ""),
                    "principal": _principal(open_ask.get("receiver")) or "orch",
                    "author": str(open_ask.get("author") or ""),
                    "escalate": "yes" if open_ask.get("escalate") else "no",
                    "body": str(open_ask.get("body") or ""), "ts": str(open_ask.get("ts") or "")})
    return out


# One developer, three spellings in the records. Collapsing them is what lets a reply from any of
# them close an ask addressed to another; the prototype declares this, Hylla will read it from the
# workflow's declared principals.
_PRINCIPAL_ALIAS = {"user": "evan", "dev": "evan", "orchestrator": "orch"}


def _principal(raw: object) -> str:
    name = str(raw or "").strip().lower()
    return _PRINCIPAL_ALIAS.get(name, name)


def board(cascades_root: str, live_only: bool = True) -> dict[str, Any]:
    """Every live cascade's frontier, bucketed exactly as the dispatcher buckets it."""
    t0 = time.perf_counter()
    loaded, skipped, errors, escalated = _load(cascades_root, live_only)
    cascades: list[dict[str, Any]] = []
    for name, recs in loaded.items():
        buckets = advance.classify(recs)
        cascades.append({
            "name": name,
            "total": len(recs),
            "seals_passed": advance.seals_passed(recs),
            "buckets": {b: [_nid(i) for i in items] for b, items in buckets.items() if items},
        })
    escalated.sort(key=lambda e: e["ts"], reverse=True)
    return {
        "cascades": cascades,
        "escalated": escalated,
        # THE ANTI-DRIFT LOCK: columns are the dispatcher's own bucket keys over no records, so a
        # new bucket appears in the viewer the moment `classify` grows one.
        "columns": list(advance.classify({}).keys()),
        "skipped": len(skipped),
        "skipped_cascades": skipped,
        "errors": errors,
        "elapsed_ms": round((time.perf_counter() - t0) * 1000, 1),
    }


def _edges_of(recs: dict[str, Record]) -> Iterable[tuple[str, str, str]]:
    """(source, target, kind). Direction is the FLOW OF WORK in every kind.

    A blocker feeds the node it holds; a parent feeds its children; a twin points at what it grades;
    a successor points at the record it retires.
    """
    for nid, r in sorted(recs.items()):
        for b in r.get("blocked_by") or []:
            if b in recs:
                yield (b, nid, "blocked_by")
        parent = r.get("parent")
        if parent in recs:
            yield (parent, nid, "parent")
        target = r.get("target_id")
        if target and target in recs and str(r.get("kind", "")).startswith("qa"):
            yield (nid, target, "twin_of")
        successor = r.get("superseded_by")
        if successor in recs:
            yield (successor, nid, "supersedes")


def graph(cascades_root: str, cascade: str | None = None,
          limit: int | None = None) -> dict[str, Any]:
    """Nodes plus edges for one cascade, or for the whole tree when none is named.

    `limit` is the caller's, not ours. A cap the reader cannot move is a silent editorial decision
    about what is worth seeing; NODE_LIMIT is only the default when nobody has said.
    """
    t0 = time.perf_counter()
    cap = NODE_LIMIT if limit is None else max(1, int(limit))
    only = None
    if cascade:
        only = os.path.basename(cascade)
        if only != cascade or only.startswith("."):
            return {"nodes": [], "edges": [], "truncated": 0, "truncated_edges": 0,
                    "error": f"refused cascade name {cascade!r}"}
    loaded, _skipped, errors, _escalated = _load(cascades_root, live_only=False, only=only)

    nodes: dict[tuple[str, str], dict[str, Any]] = {}
    edges: list[tuple[str, str, str, str]] = []
    degree: dict[tuple[str, str], int] = {}
    for name, recs in loaded.items():
        bucket_of: dict[str, str] = {}
        for bucket, items in advance.classify(recs).items():
            for item in items:
                bucket_of.setdefault(_nid(item), bucket)
        for nid, r in sorted(recs.items()):
            nodes[(name, nid)] = {
                "id": nid, "cascade": name, "title": str(r.get("title") or ""),
                "kind": str(r.get("kind") or ""),
                "structural_type": str(r.get("structural_type") or ""),
                "status": str(r.get("status") or ""), "bucket": bucket_of.get(nid, ""),
                "risky": bool(r.get("risky")), "degree": 0,
            }
        for source, target, kind in _edges_of(recs):
            edges.append((name, source, target, kind))
            degree[(name, source)] = degree.get((name, source), 0) + 1
            degree[(name, target)] = degree.get((name, target), 0) + 1
    for key, n in nodes.items():
        n["degree"] = degree.get(key, 0)

    # Sizing needs the TRUE degree, so it is counted over every edge and only then capped; the
    # densest nodes survive, because a graph that drops its hubs draws a tree that does not exist.
    dropped_nodes = 0
    if len(nodes) > cap:
        keep = sorted(nodes, key=lambda k: (-nodes[k]["degree"], k[0], k[1]))[:cap]
        dropped_nodes = len(nodes) - cap
        nodes = {k: nodes[k] for k in keep}
    kept = [e for e in edges if (e[0], e[1]) in nodes and (e[0], e[2]) in nodes]
    return {
        "nodes": list(nodes.values()),
        "edges": [{"source": s, "target": t, "kind": k} for _c, s, t, k in kept],
        "truncated": dropped_nodes,
        "truncated_edges": len(edges) - len(kept),
        "limit": cap,
        "default_limit": NODE_LIMIT,
        "cascades": sorted(loaded),
        "errors": errors,
        "elapsed_ms": round((time.perf_counter() - t0) * 1000, 1),
    }


def node(cascades_root: str, cascade: str, nid: str) -> dict[str, Any]:
    """One record as `node.py show` projects it — the field-level authority, not a second reader."""
    name = os.path.basename(cascade or "")
    if not name or name != cascade or name.startswith("."):
        return {"error": f"refused cascade name {cascade!r}"}
    if not nid or os.path.basename(nid) != nid or nid.startswith("."):
        return {"error": f"refused node id {nid!r}"}
    d = os.path.join(cascades_root, name)
    proc = subprocess.run(
        [sys.executable, "-B", NODE_PY, "show", d, "--id", nid,
         "--fields", ",".join(SHOW_FIELDS), "--comments", str(SHOW_COMMENTS)],
        capture_output=True, text=True, cwd=REPO)
    if proc.returncode != 0:
        return {"error": (proc.stdout + proc.stderr).strip()[-400:]}
    try:
        rec = json.loads(proc.stdout)
    except ValueError:
        return {"error": "node.py show did not return JSON"}
    rec.setdefault("cascade", name)
    rec.setdefault("comments", [])
    return rec
