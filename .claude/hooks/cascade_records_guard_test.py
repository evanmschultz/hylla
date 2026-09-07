#!/usr/bin/env python3
"""Deny-vs-print tests for the cascade records guard.

These lock the SPLIT, which is the whole design. The two directions cost
differently: denying a legitimately mid-flight tree hard-stops the only actor
permitted to commit and gets the hook switched off; allowing an always-wrong
record is the defect the hook exists to catch. Every fixture is built in a
throwaway directory, so nothing here touches a real index or a live record.
"""

from __future__ import annotations

import json
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))

import cascade_records_guard as guard  # noqa: E402

DROPLET = {
    "cascade": "tc",
    "structural_type": "droplet",
    "kind": "build",
    "title": "throwaway",
    "objective": "fixture",
    "status": "planned",
    "blocked_by": [],
    "acceptance": ["a"],
    "unknowns": [],
    "paths": ["nowhere.py"],
    "crates": [],
    "context_blocks": [],
    "sizing": {},
    "validation_plan": ["none"],
    "seams": [],
}


def _cascade(root: Path, name: str, records: dict[str, object]) -> list[str]:
    """Write <records> as `docs/cascades/<name>/` and return their staged paths."""
    directory = root / "docs" / "cascades" / name
    directory.mkdir(parents=True, exist_ok=True)
    staged = []
    for stem, body in records.items():
        text = body if isinstance(body, str) else json.dumps(body)
        (directory / f"{stem}.json").write_text(text)
        staged.append(f"docs/cascades/{name}/{stem}.json")
    return staged


def _node(**overrides: object) -> dict:
    return {**DROPLET, **overrides}


def _cases(root: Path) -> list[tuple[str, int, str | None, list[str]]]:
    """(label, expected exit, substring the output must carry, staged paths)."""
    midflight = _cascade(root, "midflight", {"D1": _node(id="D1")})
    dup = _cascade(root, "dup", {"D1": _node(id="D1"), "D2": _node(id="D1")})
    dangling = _cascade(root, "dangling", {"D1": _node(id="D1", blocked_by=["NOPE"])})
    # THE SPLIT THIS FIX EXISTS FOR. Both trees carry the identical checker FAIL;
    # only the presence of the replacement record separates them.
    capped = _cascade(root, "capped", {
        "D1": _node(id="D1", status="failed"),
        "D2": _node(id="D2", blocked_by=["D1"]),
    })
    stale = _cascade(root, "stale", {
        "D1": _node(id="D1", status="failed"),
        "D1-r2": _node(id="D1-r2"),
        "D2": _node(id="D2", blocked_by=["D1"]),
    })
    # The round-suffixed chain: `-rN` is superseded by `-r(N+1)`, never by `-r2`.
    # A cascade stopped at the two-round plan-QA cap is exactly the left case.
    capped_round = _cascade(root, "cappedround", {
        "D1-r2": _node(id="D1-r2", status="failed"),
        "D2": _node(id="D2", blocked_by=["D1-r2"]),
    })
    stale_round = _cascade(root, "staleround", {
        "D1-r2": _node(id="D1-r2", status="failed"),
        "D1-r3": _node(id="D1-r3"),
        "D2": _node(id="D2", blocked_by=["D1-r2"]),
    })
    broken = _cascade(root, "broken", {"D1": "{not json"})
    return [
        # PRINT-WIDE: a tree with no seal and no plan-QA twins is what every
        # cascade looks like while it is being built.
        ("mid-flight tree is allowed", guard.ALLOW, "RESULT: RED", midflight),
        ("mid-flight tree is reported", guard.ALLOW, "nodes=", midflight),
        # DENY-NARROW: the four that no phase makes legitimate.
        ("duplicate id denies", guard.DENY, "DUPLICATE id D1", dup),
        ("duplicate id is named as such", guard.DENY, "a duplicate node id", dup),
        ("dangling blocker denies", guard.DENY, "DANGLING blocked_by -> NOPE", dangling),
        ("unreadable record denies", guard.DENY, "INVALID JSON", broken),
        # TERMINAL, ARM ONE: nothing supersedes the dead record, so the cascade is
        # capped or awaiting a decision. Allowed, and said out loud.
        ("unsuperseded terminal is allowed", guard.ALLOW, "terminal blocker allowed", capped),
        ("unsuperseded terminal names the dead record", guard.ALLOW,
         "D2 names D1, and nothing supersedes it (D1-r2 does not exist)", capped),
        ("unsuperseded -rN terminal is allowed", guard.ALLOW,
         "D2 names D1-r2, and nothing supersedes it (D1-r3 does not exist)", capped_round),
        # TERMINAL, ARM TWO: the replacement is on disk and the holder still points
        # at the dead record — a repoint that was missed or hand-rolled.
        ("superseded terminal denies", guard.DENY,
         "D2 still names D1, which is terminal and already superseded by D1-r2", stale),
        ("superseded -rN terminal denies", guard.DENY,
         "D2 still names D1-r2, which is terminal and already superseded by D1-r3", stale_round),
        # GUARD: a commit touching no cascade record pays nothing at all.
        ("no staged paths is silent", guard.ALLOW, None, []),
        ("non-cascade paths are silent", guard.ALLOW, None,
         ["crates/hylla-model/src/edge.rs", "docs/HANDOFF.md"]),
        ("cascades root file is not a cascade", guard.ALLOW, None,
         ["docs/cascades/FORMAT.md"]),
    ]


def main() -> int:
    failures: list[str] = []
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        cases = _cases(root)
        for label, want_code, want_text, staged in cases:
            code, text = guard.evaluate(str(root), staged)
            if code != want_code:
                failures.append(f"{label}: exit {code}, want {want_code}\n{text}")
            elif want_text is None:
                if text:
                    failures.append(f"{label}: expected silence, got:\n{text}")
            elif want_text not in text:
                failures.append(f"{label}: output missing {want_text!r}:\n{text}")

        # A checker that cannot run must ALLOW and say why: denying on a cause
        # this hook cannot name would stop committing and report a false reason.
        real, guard.CHECKER = guard.CHECKER, root / "no" / "such" / "checker.py"
        try:
            code, text = guard.evaluate(str(root), ["docs/cascades/midflight/D1.json"])
            if code != guard.ALLOW or "checker not found" not in text:
                failures.append(f"missing checker must allow and name it: exit {code}\n{text}")
        finally:
            guard.CHECKER = real

        # THE DENY TABLE MATCHES PROSE. A reworded checker message would demote a
        # DENY to a print silently, so a class matching nothing must not look like
        # a clean tree. Both directions of the coupling are exercised.
        live = guard.evaluate(str(root), ["docs/cascades/capped/D1.json"])[1]
        if "DEAD DENY PATTERN" in live or "is gone from" in live:
            failures.append(f"deny table reports drift against the real checker:\n{live}")

        real_classes, guard.DENY_CLASSES = guard.DENY_CLASSES, (
            (guard.re.compile(r"NO SUCH MESSAGE"), "invented", "NO SUCH MESSAGE"),)
        try:
            text = guard.evaluate(str(root), ["docs/cascades/capped/D1.json"])[1]
            if "DEAD DENY PATTERN 'NO SUCH MESSAGE'" not in text:
                failures.append(f"a pattern matching no known shape must be named:\n{text}")
            if "'NO SUCH MESSAGE' is gone from check_nodes.py" not in text:
                failures.append(f"a literal absent from the checker must be named:\n{text}")
        finally:
            guard.DENY_CLASSES = real_classes

    total = len(cases) + 4
    if failures:
        for line in failures:
            print(line)
        print(f"FAIL {len(failures)}/{total}")
        return 1
    print(f"PASS {total}/{total}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
