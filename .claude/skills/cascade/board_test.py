"""SUPERSEDED: proto/server_test.py and proto/project_test.py cover the prototype board.

Tests for the cascade board: columns come from advance, one write route, the channel carries it.

    python3 -B .claude/skills/cascade/board_test.py
"""
import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import advance  # noqa: E402
import board  # noqa: E402

checks = []

# COLUMNS ARE NOT OURS. A hardcoded column list is how a viewer starts disagreeing with the tree.
checks.append(("every bucket the board can render is a key advance.classify returns",
               set(board.BUCKET_LABEL) == set(advance.classify({}))))
checks.append(("the buckets needing a human are a subset of the columns",
               set(board.ATTENTION) <= set(board.BUCKET_LABEL)))

with tempfile.TemporaryDirectory() as t:
    cdir = pathlib.Path(t) / "docs" / "cascades" / "99-fx"
    cdir.mkdir(parents=True)
    # node.py refuses a body file outside the repo or under /tmp, so the fixture writes inside the repo.
    comment_dir = pathlib.Path(board.COMMENT_DIR) / f"_test_{os.getpid()}"
    inbox = pathlib.Path(t) / "inbox.jsonl"
    saved = (board.CASCADES, board.COMMENT_DIR, board.INBOX, board.ASKS)
    board.CASCADES = str(cdir.parent)
    board.COMMENT_DIR = str(comment_dir)
    board.INBOX = str(inbox)
    board.ASKS = str(comment_dir / "asks.json")
    try:
        subprocess.run([sys.executable, "-B", str(HERE / "node.py"), "create", str(cdir),
                        "--id", "BX", "--cascade", "99-fx", "--structural-type", "droplet",
                        "--kind", "build", "--title", "a droplet", "--objective", "o",
                        "--acceptance", "a"], capture_output=True, text=True, check=True)

        b = board.board(live_only=False)
        names = [c["name"] for c in b["cascades"]]
        checks.append(("the board lists a cascade and counts its records",
                       names == ["99-fx"] and b["cascades"][0]["total"] >= 1))
        checks.append(("every rendered bucket is a real column",
                       set(b["cascades"][0]["buckets"]) <= set(board.BUCKET_LABEL)))

        n = board.node("99-fx", "BX")
        checks.append(("a node renders node.py's own projection, not a hand-picked field list",
                       n.get("record", {}).get("id") == "BX" and "acceptance" in n["record"]))
        checks.append(("a missing node reports the tool's refusal instead of inventing one",
                       "error" in board.node("99-fx", "NOPE")))

        ok, msg = board.comment("99-fx", "BX", "run it — the seal holds", author="evan")
        rec = json.loads((cdir / "BX.json").read_text())
        checks.append(("a comment lands ON THE RECORD through node.py",
                       ok and rec["comments"] and rec["comments"][-1]["body"].startswith("run it")))
        checks.append(("the comment body is written inside the repo, never /tmp scratch",
                       any(p.suffix == ".md" for p in comment_dir.iterdir())))
        line = json.loads(inbox.read_text().splitlines()[-1])
        checks.append(("the channel carries the answer with its node, so context travels with it",
                       (line["kind"], line["dir"], line["id"]) == ("comment", "99-fx", "BX")
                       and line["body"].startswith("run it")))

        # ASKS: what the orchestrator wants looked at, cleared by the answer itself.
        board.add_ask("99-fx", "BX", "capped at r2 — supersede or hold?")
        checks.append(("an ask shows on the board", [a["id"] for a in board.board(live_only=False)["asks"]] == ["BX"]))
        board.comment("99-fx", "BX", "supersede it")
        checks.append(("answering a flagged node clears the flag", board.asks() == []))

        bad, msg2 = board.comment("99-fx", "BX", "   ")
        checks.append(("an empty comment is refused", not bad and "empty" in msg2))
        missing, msg3 = board.comment("99-fx", "NOPE", "hello")
        checks.append(("a comment on a missing node surfaces node.py's refusal verbatim",
                       not missing and "NOPE" in msg3))
        before = len(inbox.read_text().splitlines())
        board.comment("99-fx", "NOPE", "hello")
        checks.append(("a refused comment never reaches the channel",
                       len(inbox.read_text().splitlines()) == before))
    finally:
        board.CASCADES, board.COMMENT_DIR, board.INBOX, board.ASKS = saved
        shutil.rmtree(comment_dir, ignore_errors=True)

# THE PAGE IS SERVED, NOT GENERATED INTO THE TREE: no second copy of the truth on disk.
checks.append(("the page ships no record data and names its own death condition",
               "docs/cascades" not in board.PAGE and "Deleted when Hylla" in board.PAGE))
checks.append(("the only write route the page calls is /comment", board.PAGE.count("method:'POST'") == 1
               and "'/comment'" in board.PAGE))

for name, ok in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}")
ok = all(o for _, o in checks)
print("RESULT:", "PASS" if ok else "FAIL")
raise SystemExit(0 if ok else 1)
