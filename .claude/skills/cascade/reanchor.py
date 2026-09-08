#!/usr/bin/env python3
"""Re-derive a record's context_block line numbers from their own anchor_text.

Every landed droplet shifts the lines its siblings cite, so `check_nodes.py` reports drifted
anchors constantly and the orchestrator's only repair is to retype the whole block list through
`node.py anchor`, which rewrites it wholesale. Retyping nineteen blocks to fix two numbers is
where transcription errors enter, and a dropped label is invisible afterwards.

The anchor_text is the durable half of the citation and the line is the perishable half, so the
text is what relocates the line. Nothing else about a block is touched.

REPORT-ONLY BY DEFAULT. --write goes through `node.py anchor`, never by writing the record here:
that writer owns the field set, the backtick guard and the transition table, and reaching around
it to fix a record destroys the property that makes the rule worth having.
"""

import argparse
import json
import pathlib
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
NODE = HERE / "node.py"

# Order matters only for readability of the emitted spec; node.py parses by key.
SPEC_KEYS = ("ref", "anchor_state", "anchor_text", "importance", "kind", "label")


def locate(repo: pathlib.Path, path: str, needle: str):
    """Every 1-indexed line whose text contains `needle`.

    ALL of them, never just the first: a needle matching many lines cannot be relocated
    unambiguously, and silently taking the first would move a citation to a line nobody chose.
    """
    f = repo / path
    if not f.exists():
        return None
    try:
        lines = f.read_text(errors="replace").splitlines()
    except OSError:
        return None
    return [i for i, ln in enumerate(lines, 1) if needle in ln]


def spec(block: dict) -> str:
    parts = []
    for k in SPEC_KEYS:
        v = block.get(k)
        if v in (None, ""):
            continue
        # A comma inside a value would split the spec into a key node.py cannot parse.
        parts.append(f"{k}={str(v).replace(',', ' ')}")
    return ",".join(parts)


def main():
    ap = argparse.ArgumentParser(description=(__doc__ or "re-derive anchors").split("\n")[0])
    ap.add_argument("dir")
    ap.add_argument("--id", required=True)
    ap.add_argument("--repo", default=".", help="worktree root the refs are relative to")
    ap.add_argument("--write", action="store_true",
                    help="apply through node.py anchor. Omit and nothing is written, which is "
                         "the safe default because a wrong relocation is silent afterwards.")
    a = ap.parse_args()

    d = pathlib.Path(a.dir)
    p = d / f"{a.id}.json"
    if not p.exists():
        raise SystemExit(f"REFUSED: no node {a.id!r} in {d}")
    rec = json.loads(p.read_text())
    blocks = rec.get("context_blocks") or []
    if not blocks:
        raise SystemExit(f"REFUSED: {a.id} carries no context_blocks — nothing to re-derive")

    repo = pathlib.Path(a.repo).resolve()
    moved = ambiguous = missing = fine = pathless = 0
    for b in blocks:
        ref, text = b.get("ref") or "", b.get("anchor_text")
        path, _, lineno = ref.partition(":")
        if not text:
            # No durable half, so nothing can relocate it. Reported, never guessed at.
            pathless += 1
            print(f"  NO ANCHOR_TEXT, left as-is: {ref}")
            continue
        if not lineno:
            fine += 1
            continue
        hits = locate(repo, path, text)
        if hits is None:
            missing += 1
            print(f"  FILE GONE: {path} — the citation cannot be re-derived, decide it by hand")
            continue
        if not hits:
            missing += 1
            print(f"  TEXT GONE from {path}: {text!r} — the anchor no longer describes anything")
            continue
        if len(hits) > 1 and int(lineno) not in hits:
            # Ambiguous AND currently wrong: any choice here is a guess with a number on it.
            ambiguous += 1
            print(f"  AMBIGUOUS {path}: {text!r} matches lines {hits} — decide by hand")
            continue
        want = int(lineno) if int(lineno) in hits else hits[0]
        if want != int(lineno):
            moved += 1
            print(f"  {path}:{lineno} -> :{want}   ({text!r})")
            b["ref"] = f"{path}:{want}"
        else:
            fine += 1

    print(f"\n{a.id}: {moved} moved, {fine} already correct, {ambiguous} ambiguous, "
          f"{missing} unresolvable, {pathless} without anchor_text")
    if not moved:
        return 0
    if not a.write:
        print("REPORT ONLY — re-run with --write to apply through node.py anchor")
        return 0

    args = []
    for b in blocks:
        args += ["--context-block", spec(b)]
    r = subprocess.run([sys.executable, "-B", str(NODE), "anchor", str(d), "--id", a.id, *args],
                       capture_output=True, text=True)
    print((r.stdout + r.stderr).strip())
    return r.returncode


if __name__ == "__main__":
    sys.exit(main())
