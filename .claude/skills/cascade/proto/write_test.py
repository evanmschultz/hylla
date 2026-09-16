"""Suite for write.comment — the board's only write path.

THE HOSTILE BODY IS THE POINT. A comment quoting a shell command or a code span is the ordinary
case here, so the suite asserts the bytes land BYTE-IDENTICAL rather than asserting a refusal:
a writer that stores what a shell handed it, having executed the author's backticks, reports OK
and loses the text silently.
"""
from __future__ import annotations

import json
import pathlib
import re
import sys
import tempfile

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import write  # noqa: E402

HOSTILE = (
    "verdict: `advance.classify` returned $(echo pwned) for \"stuck\"\n"
    "second line with 'single' and \"double\" quotes and a $VAR\n"
    "```\nrg -n 'a|b' --no-ignore\n```\n"
)

PASSED: list[str] = []
FAILED: list[str] = []


def check(name: str, cond: bool, detail: str = "") -> None:
    (PASSED if cond else FAILED).append(name)
    print(f"{'ok   ' if cond else 'FAIL '} {name}" + (f"\n        {detail}" if detail else ""))


def fixture(tmp: pathlib.Path, nid: str = "N-1") -> tuple[str, str]:
    """A cascade dir holding one record, shaped as node.py's loader expects."""
    cascade = "99-2026-09-15-board-fixture"
    d = tmp / cascade
    d.mkdir(parents=True, exist_ok=True)
    (d / f"{nid}.json").write_text(json.dumps({
        "id": nid, "cascade": cascade, "parent": None, "structural_type": "droplet",
        "kind": "build", "status": "pending", "title": "fixture", "objective": "fixture",
        "acceptance": [], "comments": [], "outcome": None,
    }, indent=2) + "\n")
    return str(tmp), cascade


def comments(root: str, cascade: str, nid: str = "N-1") -> list[dict]:
    rec = json.loads((pathlib.Path(root) / cascade / f"{nid}.json").read_text())
    return rec.get("comments") or []


with tempfile.TemporaryDirectory() as tmpdir:
    root, cascade = fixture(pathlib.Path(tmpdir))

    ok, msg = write.comment(root, cascade, "N-1", HOSTILE, "orchestrator")
    got = comments(root, cascade)
    check("a hostile body lands VERBATIM: backticks, $(echo pwned), quotes, newlines",
          ok and len(got) == 1 and got[0]["body"] == HOSTILE.rstrip("\n"),
          f"ok={ok} msg={msg!r} stored={got[0]['body'][:60]!r}" if got else f"ok={ok} msg={msg!r}")
    check("no substitution ran: the literal $(echo pwned) survives and 'pwned' alone does not",
          bool(got) and "$(echo pwned)" in got[0]["body"] and "pwned\n" not in got[0]["body"])

    before = len(comments(root, cascade))
    ok_e, msg_e = write.comment(root, cascade, "N-1", "   \n\t ", "orchestrator")
    check("an empty/whitespace body is REFUSED and nothing is written",
          not ok_e and len(comments(root, cascade)) == before,
          f"ok={ok_e} msg={msg_e!r} count {before} -> {len(comments(root, cascade))}")

    ok_m, msg_m = write.comment(root, cascade, "NOPE", "a real finding", "orchestrator")
    check("a missing node surfaces node.py's OWN refusal verbatim",
          not ok_m and msg_m.startswith("REFUSED: no node 'NOPE'"),
          f"ok={ok_m} msg={msg_m!r}")

    ok_r, msg_r = write.comment(root, cascade, "N-1", "needs a ruling on the fork",
                                "qa-falsification", receiver="developer", escalate=True)
    tail = comments(root, cascade)[-1]
    check("receiver and escalate round-trip onto the entry",
          ok_r and tail.get("receiver") == "developer" and tail.get("escalate") is True,
          f"ok={ok_r} msg={msg_r!r} entry={ {k: tail[k] for k in tail if k != 'body'} }")
    check("an ordinary comment carries NEITHER key, so old records and new ones agree",
          "receiver" not in comments(root, cascade)[0]
          and "escalate" not in comments(root, cascade)[0])

    ok_t, _ = write.comment(root, cascade, "N-1", "explicit stamp", "orchestrator",
                            ts="2026-09-15T12:00:00Z")
    check("an explicit ts is stored as given",
          ok_t and comments(root, cascade)[-1]["ts"] == "2026-09-15T12:00:00Z")
    check("a derived ts is ISO 8601 Z",
          bool(re.fullmatch(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z", tail["ts"])),
          f"ts={tail['ts']!r}")

print(f"\n{len(PASSED)}/{len(PASSED) + len(FAILED)} passed")
raise SystemExit(1 if FAILED else 0)
