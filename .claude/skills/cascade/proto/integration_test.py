#!/usr/bin/env python3
"""The whole loop: a record on disk -> board bucket -> graph edge -> a comment back onto the bytes.

Runs against a THROWAWAY cascade in a temp dir. Never live records: the write half of this loop
appends to a real file, and a test that proves the write by reading it back cannot be pointed at
records an orchestrator is grading.
"""
from __future__ import annotations

import hashlib
import importlib
import json
import pathlib
import shutil
import sys
import tempfile
import traceback
from types import ModuleType
from typing import Any, Callable

HERE = pathlib.Path(__file__).resolve().parent
SKILL = HERE.parent
for p in (str(HERE), str(SKILL)):
    if p not in sys.path:
        sys.path.insert(0, p)

TS = "2026-09-15T00:00:00Z"
AUTHOR = "integration_test"


def _import(name: str) -> tuple[ModuleType | None, str]:
    try:
        return importlib.import_module(name), ""
    except Exception as e:  # noqa: BLE001 - a missing peer module is a REPORTED mismatch, not a crash
        return None, f"import {name}: {type(e).__name__}: {e}"


advance, ADVANCE_ERR = _import("advance")
project, PROJECT_ERR = _import("project")
write, WRITE_ERR = _import("write")


def nonempty_json(m: dict) -> str:
    return json.dumps({k: v for k, v in m.items() if v}, sort_keys=True)


# --------------------------------------------------------------------------------------------
# fixture
# --------------------------------------------------------------------------------------------
ROOT_ID = "FIX-ROOT"
RESEARCH_ID = "FIX-D0"
BUILD_ID = "FIX-D1"
CASCADE = "zz-fixture-loop"


def _rec(nid: str, kind: str, structural_type: str, **kw: Any) -> dict:
    rec = {
        "id": nid, "cascade": CASCADE, "parent": None, "created": TS,
        "structural_type": structural_type, "kind": kind, "lens": None,
        "title": f"fixture {nid}", "objective": f"fixture objective for {nid}",
        "status": "pending", "risky": False, "blocked_by": [], "paths": [], "crates": [],
        "acceptance": [], "validation_plan": [], "target_id": None, "qa_phase": None,
        "comments": [],
    }
    rec.update(kw)
    return rec


def build_fixture(root: pathlib.Path) -> pathlib.Path:
    """One planner, its pending twin pair, a research input, and a droplet blocked on that input.

    Shaped so classify fills MORE THAN ONE bucket and leaves one node in NONE of them: a board that
    agreed with an all-empty or all-full classification would pass a single-bucket fixture.
    """
    d = root / CASCADE
    d.mkdir(parents=True)

    records = {
        # The root record lives in cascade.json, which is how node.py resolves a root id.
        "cascade": _rec(ROOT_ID, "plan", "cascade"),
        f"{ROOT_ID}-plan-qa-proof": _rec(
            f"{ROOT_ID}-plan-qa-proof", "qa-proof", "cascade",
            parent=ROOT_ID, target_id=ROOT_ID, qa_phase="plan", lens="proof"),
        f"{ROOT_ID}-plan-qa-falsification": _rec(
            f"{ROOT_ID}-plan-qa-falsification", "qa-falsification", "cascade",
            parent=ROOT_ID, target_id=ROOT_ID, qa_phase="plan", lens="falsification"),
        RESEARCH_ID: _rec(RESEARCH_ID, "research", "droplet", parent=ROOT_ID),
        BUILD_ID: _rec(BUILD_ID, "build", "droplet", parent=ROOT_ID,
                       blocked_by=[RESEARCH_ID]),
    }
    for stem, rec in records.items():
        (d / f"{stem}.json").write_text(json.dumps(rec, indent=2) + "\n", encoding="utf-8")
    return d


def dir_digest(d: pathlib.Path) -> str:
    h = hashlib.sha256()
    for f in sorted(d.rglob("*")):
        if f.is_file():
            h.update(f.relative_to(d).as_posix().encode())
            h.update(f.read_bytes())
    return h.hexdigest()


def read_comments(d: pathlib.Path, stem: str) -> list[dict]:
    return json.loads((d / f"{stem}.json").read_text(encoding="utf-8")).get("comments") or []


def bucket_ids(bucket: Any) -> list[str]:
    """classify() yields tuples whose [0] is the id; board() contracts to bare ids. Normalize both."""
    out = []
    for e in bucket or []:
        out.append(e[0] if isinstance(e, (list, tuple)) else e)
    return sorted(out)


# --------------------------------------------------------------------------------------------
# harness
# --------------------------------------------------------------------------------------------
RESULTS: list[tuple[str, bool, str]] = []


def check(name: str, fn: Callable[[], str]) -> None:
    try:
        detail = fn()
        RESULTS.append((name, True, detail))
        print(f"PASS  {name}" + (f"  — {detail}" if detail else ""))
    except AssertionError as e:
        RESULTS.append((name, False, str(e)))
        print(f"FAIL  {name}\n      {e}")
    except Exception as e:  # noqa: BLE001 - a peer-module mismatch must be REPORTED, never swallowed
        tb = traceback.format_exc(limit=4).strip().replace("\n", "\n      ")
        RESULTS.append((name, False, f"{type(e).__name__}: {e}"))
        print(f"FAIL  {name}  (MISMATCH against the contract)\n      {tb}")


HOSTILE = (
    "backticks `ls -la` and `date`\n"
    "substitution $(echo pwned) and ${HOME} and $PWD\n"
    "quotes 'single' \"double\" and a backslash \\ and a pipe | and ; semicolon\n"
    "trailing unicode — and a tab\there"
)


def main() -> int:
    root = pathlib.Path(tempfile.mkdtemp(prefix="cascade-proto-loop-"))
    try:
        d = build_fixture(root)
        recs = {}
        for f in sorted(d.glob("*.json")):
            r = json.loads(f.read_text(encoding="utf-8"))
            recs[r["id"]] = r

        if ADVANCE_ERR:
            print(f"FAIL  advance import — {ADVANCE_ERR}")
            print("RESULT: FAIL")
            return 1
        expected = advance.classify(recs)

        # ---- 1. board() places every node in the bucket classify chose -------------------
        def c1() -> str:
            assert project is not None, f"project module unavailable: {PROJECT_ERR}"
            b = project.board(str(root))
            assert isinstance(b, dict), f"board() returned {type(b).__name__}, not dict"
            for key in ("cascades", "escalated", "columns"):
                assert key in b, f"board() has no {key!r}; keys={sorted(b)}"
            assert list(b["columns"]) == list(expected.keys()), (
                f"columns must be advance.classify's keys in order.\n"
                f"      classify: {list(expected.keys())}\n"
                f"      board:    {list(b['columns'])}")
            mine = [c for c in b["cascades"] if c.get("name") == CASCADE]
            assert mine, (
                f"fixture cascade {CASCADE!r} absent from board(live_only=True). "
                f"present: {[c.get('name') for c in b['cascades']]}")
            raw = mine[0].get("buckets") or {}
            want = {k: bucket_ids(v) for k, v in expected.items()}
            # An empty column may be elided or present; the contract pins the CONTENTS, and
            # `columns` (asserted above) is what fixes the column set.
            got = {k: bucket_ids(raw.get(k)) for k in want}
            stray = sorted(set(raw) - set(want))
            assert not stray, f"board() invented bucket(s) {stray} that classify does not return"
            nonempty = {k: v for k, v in want.items() if v}
            assert len(nonempty) >= 2, (
                f"fixture is vacuous — classify filled {len(nonempty)} bucket(s): {nonempty}")
            diff = {k: (want.get(k), got.get(k))
                    for k in sorted(set(want) | set(got)) if want.get(k) != got.get(k)}
            assert got == want, (
                "bucket mismatch, per key (classify, board):\n      "
                + "\n      ".join(f"{k}: classify={a!r} board={b!r}" for k, (a, b) in diff.items()))
            assert mine[0].get("total") == len(recs), (
                f"total={mine[0].get('total')}, fixture holds {len(recs)} records")
            # A node classify placed NOWHERE must appear in no bucket, or the board invents work.
            placed = {i for v in got.values() for i in v}
            assert BUILD_ID not in placed, (
                f"{BUILD_ID} is blocked on {RESEARCH_ID} and owes nothing; board placed it in "
                f"{[k for k, v in got.items() if BUILD_ID in v]}")
            return f"buckets agree: {nonempty_json(nonempty)}"

        check("1 board() bucket == advance.classify bucket", c1)

        # ---- 2. graph() emits the node and its edges, with blocked_by direction pinned ----
        def c2() -> str:
            assert project is not None, f"project module unavailable: {PROJECT_ERR}"
            g = project.graph(str(root), CASCADE)
            assert isinstance(g, dict) and "nodes" in g and "edges" in g, (
                f"graph() shape wrong: {type(g).__name__} keys={sorted(g) if isinstance(g, dict) else '-'}")
            ids = {n["id"] for n in g["nodes"]}
            missing = {ROOT_ID, RESEARCH_ID, BUILD_ID} - ids
            assert not missing, f"graph() omitted {sorted(missing)}; emitted {sorted(ids)}"
            nd = {n["id"]: n for n in g["nodes"]}
            for field in ("cascade", "title", "kind", "structural_type", "status", "bucket",
                          "risky", "degree"):
                assert field in nd[BUILD_ID], (
                    f"graph node missing {field!r}; has {sorted(nd[BUILD_ID])}")
            legal = {"blocked_by", "parent", "twin_of", "supersedes"}
            bad = {e["kind"] for e in g["edges"]} - legal
            assert not bad, f"undeclared edge kind(s) {sorted(bad)}; contract allows {sorted(legal)}"

            # DIRECTION IS THE ASSERTION. A reversed edge still renders a graph, and the whole
            # point of the pinned direction is that the arrow says which node unblocks which.
            blk = [e for e in g["edges"] if e["kind"] == "blocked_by"
                   and {e["source"], e["target"]} == {RESEARCH_ID, BUILD_ID}]
            assert blk, (
                f"no blocked_by edge between {RESEARCH_ID} and {BUILD_ID}; edges="
                f"{[(e['kind'], e['source'], e['target']) for e in g['edges']]}")
            assert blk[0]["source"] == RESEARCH_ID and blk[0]["target"] == BUILD_ID, (
                f"blocked_by REVERSED: got {blk[0]['source']} -> {blk[0]['target']}, contract is "
                f"blocker -> blocked, i.e. {RESEARCH_ID} -> {BUILD_ID}")

            # The contract pins direction for blocked_by ONLY, so parent is asserted on endpoints
            # and kind; the observed direction is reported rather than graded.
            par = [e for e in g["edges"] if e["kind"] == "parent"
                   and {e["source"], e["target"]} == {ROOT_ID, BUILD_ID}]
            assert par, (
                f"no parent edge between {ROOT_ID} and {BUILD_ID}; edges="
                f"{[(e['kind'], e['source'], e['target']) for e in g['edges']]}")
            return (f"blocked_by {RESEARCH_ID}->{BUILD_ID}; "
                    f"parent observed {par[0]['source']}->{par[0]['target']}")

        check("2 graph() emits node + blocked_by direction", c2)

        # ---- 3. write.comment() lands on the record JSON, proven by reading the bytes -----
        def c3() -> str:
            assert write is not None, f"write module unavailable: {WRITE_ERR}"
            before = len(read_comments(d, BUILD_ID))
            ok, msg = write.comment(str(root), CASCADE, BUILD_ID, "plain body one",
                                    AUTHOR, ts=TS)
            assert ok, f"write.comment returned ok=False: {msg}"
            after = read_comments(d, BUILD_ID)
            assert len(after) == before + 1, (
                f"return said OK but the file holds {len(after)} comments, was {before}. "
                f"message={msg!r}")
            assert after[-1]["body"] == "plain body one", f"body on disk={after[-1]['body']!r}"
            assert after[-1]["author"] == AUTHOR, f"author on disk={after[-1].get('author')!r}"
            assert after[-1].get("ts") == TS, f"ts on disk={after[-1].get('ts')!r}"
            return "comment present in the record bytes"

        check("3 comment lands on the record JSON (read back from disk)", c3)

        # ---- 4. a hostile body survives VERBATIM ------------------------------------------
        def c4() -> str:
            assert write is not None, f"write module unavailable: {WRITE_ERR}"
            before = len(read_comments(d, BUILD_ID))
            ok, msg = write.comment(str(root), CASCADE, BUILD_ID, HOSTILE, AUTHOR, ts=TS)
            assert ok, (
                f"write.comment REFUSED the hostile body: {msg}\n"
                f"      the argv+stdin design exists so this body needs no escaping")
            after = read_comments(d, BUILD_ID)
            assert len(after) == before + 1, (
                f"return said OK but the record gained no comment ({before} -> {len(after)})")
            got = after[-1]["body"]
            assert got == HOSTILE, (
                "body was MANGLED in transit — the stdin design failed.\n"
                f"      sent: {HOSTILE!r}\n"
                f"      got:  {got!r}")
            raw = (d / f"{BUILD_ID}.json").read_text(encoding="utf-8")
            assert "$(echo pwned)" in json.loads(raw)["comments"][-1]["body"], (
                "the substitution did not arrive literally — a shell ate it")
            return f"{len(HOSTILE)} bytes byte-identical, $(…) and backticks unexecuted"

        check("4 backticks/$()/quotes/newlines survive verbatim", c4)

        # ---- 5. an escalate comment reaches board()['escalated'] --------------------------
        def c5() -> str:
            assert write is not None, f"write module unavailable: {WRITE_ERR}"
            assert project is not None, f"project module unavailable: {PROJECT_ERR}"
            body = "needs a ruling: `which arm` wins?"
            before = len(read_comments(d, RESEARCH_ID))
            ok, msg = write.comment(str(root), CASCADE, RESEARCH_ID, body, AUTHOR,
                                    receiver="orchestrator", escalate=True, ts=TS)
            assert ok, f"escalate comment refused: {msg}"
            cs = read_comments(d, RESEARCH_ID)
            assert len(cs) == before + 1, (
                f"return said OK but the record gained no comment ({before} -> {len(cs)})")
            c = cs[-1]
            assert c.get("receiver") == "orchestrator", (
                f"receiver not on the record: comment={c!r}")
            assert c.get("escalate") is True, f"escalate not on the record: comment={c!r}"
            esc = [e for e in project.board(str(root))["escalated"]
                   if e.get("cascade") == CASCADE and e.get("id") == RESEARCH_ID]
            assert esc, (
                f"board() did not report the escalation. escalated="
                f"{project.board(str(root))['escalated']}")
            assert esc[0].get("receiver") == "orchestrator", f"escalated entry={esc[0]!r}"
            assert esc[0].get("body") == body, (
                f"escalated body altered\n      sent: {body!r}\n      got:  {esc[0].get('body')!r}")
            for field in ("title", "ts"):
                assert field in esc[0], f"escalated entry missing {field!r}: {esc[0]!r}"
            return "receiver+escalate on the record and surfaced by board()"

        check("5 escalate sets receiver/escalate and board() reports it", c5)

        # ---- 6. a comment on a missing node is refused, nothing written -------------------
        def c6() -> str:
            assert write is not None, f"write module unavailable: {WRITE_ERR}"
            missing = "FIX-NO-SUCH-NODE"
            before = dir_digest(d)
            ok, msg = write.comment(str(root), CASCADE, missing, "body", AUTHOR, ts=TS)
            assert ok is False, f"write.comment accepted a comment on {missing}: {msg!r}"
            assert dir_digest(d) == before, "the fixture changed on a refused write"
            assert not (d / f"{missing}.json").exists(), f"{missing}.json was created"
            assert missing in msg, (
                f"the refusal does not name the node — node.py's own message must come back "
                f"verbatim. got: {msg!r}")
            assert "no node" in msg, (
                f"node.py's message is `no node <id> in <dir>`; the returned message looks "
                f"rewritten: {msg!r}")
            return f"refused verbatim: {msg.strip().splitlines()[0][:90]!r}"

        check("6 missing node refused, nothing written, message verbatim", c6)

        # ---- 7. an empty body is refused ---------------------------------------------------
        def c7() -> str:
            assert write is not None, f"write module unavailable: {WRITE_ERR}"
            before = dir_digest(d)
            for empty in ("", "   ", "\n\t \n"):
                ok, msg = write.comment(str(root), CASCADE, BUILD_ID, empty, AUTHOR, ts=TS)
                assert ok is False, f"empty body {empty!r} accepted: {msg!r}"
                assert msg.strip(), f"refusal of {empty!r} carried no message"
            assert dir_digest(d) == before, "the fixture changed on a refused empty write"
            return "empty, spaces and whitespace-only all refused"

        check("7 empty body refused", c7)

        failed = [n for n, ok, _ in RESULTS if not ok]
        print()
        print(f"RESULT: {'FAIL' if failed else 'PASS'}"
              + (f"  ({len(failed)}/{len(RESULTS)} checks failed: {', '.join(failed)})" if failed else ""))
        return 1 if failed else 0
    finally:
        shutil.rmtree(root, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
