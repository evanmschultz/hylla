"""`python3 -B project_test.py` — fixtures only, never the live records."""

from __future__ import annotations

import json
import os
import sys
import tempfile
from typing import Any

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import project  # noqa: E402

import advance  # noqa: E402  — project.py put the skill dir on the path

FAILED: list[str] = []


def check(name: str, ok: bool, detail: str = "") -> None:
    print(f"{'PASS' if ok else 'FAIL'}  {name}{'' if ok else '  <- ' + detail}")
    if not ok:
        FAILED.append(name)


def write(d: str, nid: str, **kw: Any) -> None:
    rec: dict[str, Any] = {"id": nid, "cascade": os.path.basename(d), "kind": "build",
                           "structural_type": "droplet", "status": "pending", "title": nid}
    rec.update(kw)
    with open(os.path.join(d, f"{nid}.json"), "w", encoding="utf-8") as fh:
        json.dump(rec, fh)


def mkdir(root: str, name: str) -> str:
    d = os.path.join(root, name)
    os.makedirs(d)
    return d


def fixtures(root: str) -> None:
    live = mkdir(root, "40-live")
    write(live, "L-root", kind="plan", structural_type="planner", status="pending")
    write(live, "L-root-plan-qa-proof", kind="qa_proof", target_id="L-root", parent="L-root",
          status="pending", lens="proof", qa_phase="plan")
    write(live, "L-root-plan-qa-falsification", kind="qa_falsification", target_id="L-root",
          parent="L-root", status="pending", lens="falsification", qa_phase="plan")

    esc = mkdir(root, "42-esc")
    write(esc, "E-1", comments=[
        {"ts": "2026-01-01T00:00:00Z", "author": "orch", "body": "first", "escalate": True,
         "receiver": "evan"},
        {"ts": "2026-02-01T00:00:00Z", "author": "orch", "body": "second", "escalate": True,
         "receiver": "dev"},
        {"ts": "2026-03-01T00:00:00Z", "author": "orch", "body": "plain"},
    ])
    write(esc, "E-2", comments=[{"ts": "2026-02-02T00:00:00Z", "author": "o", "body": "no flag"}])
    # The orchestrator writing TO the developer: a receiver, no escalation. Half the channel.
    write(esc, "A-1", comments=[
        {"ts": "2026-05-01T00:00:00Z", "author": "orch", "body": "ruling needed on the seal",
         "receiver": "evan"},
    ])
    # Asked, then ANSWERED by the person asked: nothing is waiting on anyone any more.
    write(esc, "R-1", comments=[
        {"ts": "2026-06-01T00:00:00Z", "author": "orch", "body": "do you want this?",
         "receiver": "user"},
        {"ts": "2026-06-02T00:00:00Z", "author": "evan", "body": "yes"},
    ])
    # An agent-chosen clock puts the reply BEFORE the ask; append order says it came after, and
    # append order is the only clock every writer shares.
    write(esc, "R-3", comments=[
        {"ts": "2026-06-05T00:00:00Z", "author": "planner", "body": "orchestrator, apply this",
         "receiver": "orch"},
        {"ts": "2026-06-04T23:00:00Z", "author": "orch", "body": "applied"},
    ])
    # The asker takes it back: a comment addressed to oneself withdraws the open ask.
    write(esc, "R-4", comments=[
        {"ts": "2026-06-06T00:00:00Z", "author": "orch", "body": "evan, rule this", "receiver": "evan"},
        {"ts": "2026-06-06T01:00:00Z", "author": "orch", "body": "withdrawn, ruled by his blanket answer",
         "receiver": "orch"},
    ])
    # The orchestrator takes over an agent's ask to the developer: orch -> orch withdraws it.
    write(esc, "R-5", comments=[
        {"ts": "2026-06-07T00:00:00Z", "author": "cas_rs_plan", "body": "evan, which home?", "receiver": "evan"},
        {"ts": "2026-06-07T01:00:00Z", "author": "orch", "body": "ruled A; not his to answer", "receiver": "orch"},
    ])
    # A planner cannot withdraw on the developer's behalf what another agent asked.
    write(esc, "R-6", comments=[
        {"ts": "2026-06-08T00:00:00Z", "author": "cas_rs_plan", "body": "evan, which home?", "receiver": "evan"},
        {"ts": "2026-06-08T01:00:00Z", "author": "cas_fe_plan", "body": "nothing", "receiver": "cas_fe_plan"},
    ])
    # An unrouted flag waits on the orchestrator and his reply closes it.
    write(esc, "R-7", comments=[
        {"ts": "2026-06-09T00:00:00Z", "author": "builder", "body": "help", "escalate": True},
        {"ts": "2026-06-09T01:00:00Z", "author": "orch", "body": "routed, done"},
    ])
    # Answered WITH a new ask back: the thread flips to the other party rather than closing.
    write(esc, "R-2", comments=[
        {"ts": "2026-06-01T00:00:00Z", "author": "orch", "body": "do you want this?",
         "receiver": "evan"},
        {"ts": "2026-06-02T00:00:00Z", "author": "evan", "body": "what does it cost?",
         "receiver": "orch"},
    ])

    dead = mkdir(root, "43-dead")
    write(dead, "D-1", status="complete")
    write(dead, "D-2", status="failed", comments=[
        {"ts": "2026-04-01T00:00:00Z", "author": "builder", "body": "cannot run the suite",
         "escalate": True, "receiver": "user"},
    ])

    bad = mkdir(root, "44-bad")
    with open(os.path.join(bad, "B-1.json"), "w", encoding="utf-8") as fh:
        fh.write("{not json")

    g = mkdir(root, "50-graph")
    write(g, "G-root", kind="plan", structural_type="planner", status="pending")
    write(g, "G-a", parent="G-root", blocked_by=["G-b"])
    write(g, "G-b", parent="G-root", status="complete", blocked_by=["NOPE"])
    write(g, "G-old", parent="G-root", superseded_by="G-a")
    write(g, "G-a-plan-qa-proof", kind="qa_proof", target_id="G-a", parent="G-a",
          lens="proof", qa_phase="plan")


def run(root: str) -> None:
    b = project.board(root)

    check("columns are advance.classify's own keys",
          set(b["columns"]) == set(advance.classify({})),
          f"{sorted(b['columns'])} vs {sorted(advance.classify({}))}")

    names = [c["name"] for c in b["cascades"]]
    check("live_only skips the all-terminal cascade", "43-dead" not in names, str(names))
    check("the skip is reported, not silent",
          b["skipped"] == 1 and b["skipped_cascades"] == ["43-dead"], json.dumps(b["skipped_cascades"]))
    check("an unreadable cascade is reported, not dropped",
          [e["cascade"] for e in b["errors"]] == ["44-bad"] and "44-bad" in b["errors"][0]["error"],
          json.dumps(b["errors"]))

    allb = project.board(root, live_only=False)
    check("live_only=False keeps the terminal cascade",
          "43-dead" in [c["name"] for c in allb["cascades"]] and allb["skipped"] == 0,
          str([c["name"] for c in allb["cascades"]]))

    live = next(c for c in b["cascades"] if c["name"] == "40-live")
    check("buckets are node-id lists straight from classify",
          live["buckets"].get("decompose") == ["L-root"], json.dumps(live["buckets"]))
    check("every bucketed id exists in its cascade",
          all(set(ids) <= {"L-root", "L-root-plan-qa-proof", "L-root-plan-qa-falsification"}
              for ids in live["buckets"].values()), json.dumps(live["buckets"]))
    check("total counts every record in the cascade", live["total"] == 3, str(live["total"]))

    esc = b["escalated"]
    check("waiting-on carries flagged AND addressed records, never a plain comment",
          sorted(e["id"] for e in esc) == ["A-1", "D-2", "E-1", "R-2", "R-6"], json.dumps(esc))
    check("a reply from the person asked CLOSES the ask (user/evan are one principal)",
          not any(e["id"] == "R-1" for e in esc), json.dumps([e["id"] for e in esc]))
    check("append order beats an agent-chosen ts: a later reply with an EARLIER ts still closes",
          not any(e["id"] == "R-3" for e in esc), json.dumps([e["id"] for e in esc]))
    check("a comment addressed to oneself WITHDRAWS the asker's open ask",
          not any(e["id"] == "R-4" for e in esc), json.dumps([e["id"] for e in esc]))
    check("orch -> orch withdraws an agent's ask addressed to the developer",
          not any(e["id"] == "R-5" for e in esc), json.dumps([e["id"] for e in esc]))
    check("an unrouted flag is the orchestrator's and his reply closes it",
          not any(e["id"] == "R-7" for e in esc), json.dumps([e["id"] for e in esc]))
    check("an unrouted flag carries principal orch, never the developer",
          all(e["principal"] == "orch" for e in esc if e["receiver"] == ""), json.dumps(esc))
    check("a third party addressing itself withdraws nothing",
          any(e["id"] == "R-6" and e["principal"] == "evan" for e in esc), json.dumps([e["id"] for e in esc]))
    r2 = next((e for e in esc if e["id"] == "R-2"), None)
    check("a reply that asks back flips the thread to the other party",
          r2 is not None and r2["receiver"] == "orch" and r2["author"] == "evan", json.dumps(r2))
    # The orchestrator answering the developer carries a receiver and no flag. Requiring the flag
    # made that message arrive nowhere he would look, which is half the channel missing.
    hit = next((e for e in esc if e["id"] == "A-1"), None)
    check("an ADDRESSED comment surfaces without an escalate flag",
          hit is not None and hit["receiver"] == "evan" and hit["escalate"] == "no"
          and hit["author"] == "orch", json.dumps(hit))
    e1 = next((e for e in esc if e["id"] == "E-1"), None)
    check("escalated reports the MOST RECENT escalation on a record",
          e1 is not None and e1["body"] == "second" and e1["receiver"] == "dev"
          and e1["ts"] == "2026-02-01T00:00:00Z", json.dumps(e1))
    check("escalations are newest first across cascades",
          [e["ts"] for e in esc] == sorted((e["ts"] for e in esc), reverse=True),
          json.dumps([e["ts"] for e in esc]))
    # Someone is waiting on the other end of an escalation. "Is there work here" and "is anyone
    # waiting on me" are different questions, and the liveness filter only answers the first.
    check("an escalation in a SKIPPED cascade still surfaces",
          "43-dead" in b["skipped_cascades"]
          and any(e["cascade"] == "43-dead" for e in b["escalated"]),
          f"skipped={b['skipped_cascades']} escalated={[e['cascade'] for e in b['escalated']]}")

    g = project.graph(root, "50-graph")
    got = {(e["source"], e["target"], e["kind"]) for e in g["edges"]}
    want = {("G-b", "G-a", "blocked_by"), ("G-root", "G-a", "parent"),
            ("G-root", "G-b", "parent"), ("G-root", "G-old", "parent"),
            ("G-a", "G-a-plan-qa-proof", "parent"), ("G-a-plan-qa-proof", "G-a", "twin_of"),
            ("G-a", "G-old", "supersedes")}
    check("blocked_by points FROM the blocker TO the blocked node",
          ("G-b", "G-a", "blocked_by") in got, str(sorted(got)))
    check("every edge kind is produced exactly once", got == want,
          f"missing={sorted(want - got)} extra={sorted(got - want)}")
    check("an edge to an absent record is not emitted",
          not any(e["source"] == "NOPE" or e["target"] == "NOPE" for e in g["edges"]))
    check("edge kinds are the four the contract names",
          {e["kind"] for e in g["edges"]} <= {"blocked_by", "parent", "twin_of", "supersedes"})

    deg = {n["id"]: n["degree"] for n in g["nodes"]}
    touching = sum(1 for e in got if "G-a" in (e[0], e[1]))
    check("degree is the node's total edge count", deg.get("G-a") == touching == 5, json.dumps(deg))
    check("graph scoped to one cascade returns only that cascade",
          {n["cascade"] for n in g["nodes"]} == {"50-graph"}, str(sorted(deg)))
    check("an untruncated graph reports zero truncation",
          g["truncated"] == 0 and g["truncated_edges"] == 0, json.dumps(g["truncated"]))
    check("a node carries the bucket its record is classified into",
          all("bucket" in n for n in g["nodes"]) and isinstance(deg.get("G-root"), int))

    limit = project.NODE_LIMIT
    try:
        project.NODE_LIMIT = 2
        small = project.graph(root, "50-graph")
        check("the cap is DECLARED and the truncation REPORTED",
              len(small["nodes"]) == 2 and small["truncated"] == 3 and small["limit"] == 2,
              json.dumps({"n": len(small["nodes"]), "t": small["truncated"]}))
        check("edges dropped by the cap are reported too", small["truncated_edges"] > 0,
              str(small["truncated_edges"]))
        check("the cap keeps the densest nodes",
              {n["id"] for n in small["nodes"]} == {"G-a", "G-root"},
              str(sorted(n["id"] for n in small["nodes"])))
    finally:
        project.NODE_LIMIT = limit

    whole = project.graph(root)
    check("an unscoped graph spans every cascade it could read",
          set(whole["cascades"]) == {"40-live", "42-esc", "43-dead", "50-graph"},
          str(whole["cascades"]))

    rec = project.node(root, "50-graph", "G-a")
    check("node() returns the record through node.py show",
          rec.get("id") == "G-a" and rec.get("kind") == "build" and "error" not in rec,
          json.dumps(rec)[:200])
    check("node() always carries comments", isinstance(rec.get("comments"), list), json.dumps(rec)[:200])

    with_comments = project.node(root, "42-esc", "E-1")
    check("node() carries the comment archive",
          len(with_comments.get("comments") or []) == 3
          and with_comments["comments"][-1]["body"] == "plain",
          json.dumps(with_comments.get("comments"))[:200])

    missing = project.node(root, "50-graph", "NOPE")
    check("a missing node returns node.py's own refusal verbatim",
          "NOPE" in missing.get("error", "") and len(missing) == 1, json.dumps(missing))

    for bad_cascade in ("../43-dead", "/etc", "50-graph/.."):
        r = project.node(root, bad_cascade, "G-a")
        check(f"node() refuses cascade {bad_cascade!r}", "error" in r, json.dumps(r)[:160])
    check("node() refuses a traversing id", "error" in project.node(root, "50-graph", "../B-1"))
    check("graph() refuses a traversing cascade name",
          "error" in project.graph(root, "../50-graph"))

    check("board holds no live-record state", project.board(root)["cascades"] == b["cascades"])


def main() -> int:
    with tempfile.TemporaryDirectory() as root:
        fixtures(root)
        run(root)
    print(f"RESULT: {'FAIL' if FAILED else 'PASS'}"
          + (f" ({len(FAILED)}: {', '.join(FAILED)})" if FAILED else ""))
    return 1 if FAILED else 0


if __name__ == "__main__":
    raise SystemExit(main())
