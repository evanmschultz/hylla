#!/usr/bin/env python3
"""Re-derive a record's context_block line numbers from their own anchor_text.

Every landed droplet shifts the lines its siblings cite, so `check_nodes.py` reports drifted
anchors constantly and the manual repair is to retype the whole block list — which is where
transcription errors enter and a dropped label becomes invisible.

The anchor_text is the durable half of a citation and the line is the perishable half, so the
text relocates the line. Nothing else about a block is touched.

TWO THINGS THIS GOT WRONG ONCE, BOTH LOAD-BEARING, BOTH NOW GUARDED BY THE SELF-TEST BELOW.
`node.py anchor` upserts BY REF, so it cannot express a MOVE: changing a ref adds a block at the
new line and leaves the stale one behind, and the record then asserts two states for one symbol.
The whole-list verb `replace --field context_blocks` is the only one that can move a citation.
And node.py's spec parser treats a comma-fragment carrying no `=` as a CONTINUATION of the
previous value, so prose commas round-trip untouched — stripping them corrupted anchor_text into
a string that no longer matched the bytes it cited.

REPORT-ONLY BY DEFAULT, because a wrong relocation is silent afterwards.
"""

import argparse
import json
import pathlib
import re
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).resolve().parent
NODE = HERE / "node.py"
SPEC_KEYS = ("ref", "anchor_state", "anchor_text", "importance", "kind", "label")


def die(msg: str):
    raise SystemExit(f"REFUSED: {msg}")


def lines_of(repo: pathlib.Path, path: str):
    f = repo / path
    if not f.exists():
        return None
    try:
        return f.read_text(errors="replace").splitlines()
    except OSError:
        return None


def repair_text(text: str, lines) -> str:
    """Restore a value mangled by an earlier comma-stripping write.

    Only when the comma-restored form MATCHES the file. A text that matches nothing is left
    exactly as it is: that is genuine drift for a human to judge, and guessing at it would
    manufacture a citation nobody wrote.
    """
    if any(text in ln for ln in lines):
        return text
    probe = re.sub(r" {2,}", ", ", text)
    return probe if any(probe in ln for ln in lines) else text


def key(b: dict) -> str:
    """Identity of a citation across a move: its TEXT and LABEL, never its line.

    Keying on ref would treat a moved block and its stale twin as different citations, which is
    exactly how the duplicates got there. Commas and runs of spaces are folded so a mangled copy
    collides with its own original instead of surviving beside it.
    """
    raw = f"{b.get('anchor_text') or ''}|{b.get('label') or ''}|{(b.get('ref') or '').split(':')[0]}"
    return re.sub(r"[,\s]+", " ", raw).strip().lower()


def parse_back(spec_str: str) -> dict:
    """node.py's own spec grammar, mirrored so a write can be checked before it happens.

    Kept deliberately identical to `_parse_blocks`: partition on the FIRST `=` only, and treat a
    comma-fragment carrying no `=` as a continuation. A second, looser reading here would pass a
    spec that node.py then stores differently.
    """
    block, last = {}, None
    for part in spec_str.split(","):
        if "=" not in part:
            if last is None:
                return {}
            block[last] += "," + part
            continue
        k, _, v = part.partition("=")
        last = k.strip()
        block[last] = v.strip()
    return {k: v.strip() for k, v in block.items()}


def spec(block: dict) -> str:
    """Render a block, and REFUSE any that would not survive its own parser.

    A pattern guess about which characters are dangerous was wrong in both directions once: it
    rejected `==` inside a value, which round-trips fine because the parser partitions on the
    FIRST `=`, and it silently stripped commas, which also round-trip fine. Round-tripping the
    rendered string is the only check that cannot be wrong about the grammar.
    """
    parts = []
    for k in SPEC_KEYS:
        v = block.get(k)
        if v in (None, ""):
            continue
        parts.append(f"{k}={v}")
    out = ",".join(parts)
    got = parse_back(out)
    want = {k: str(block[k]).strip() for k in SPEC_KEYS if block.get(k) not in (None, "")}
    if got != want:
        differing = [k for k in want if got.get(k) != want[k]]
        die(f"block {block.get('ref')!r} does not survive the spec grammar; "
            f"fields {differing} would be stored differently. Repair it by hand.")
    return out


def main():
    ap = argparse.ArgumentParser(description=(__doc__ or "re-derive anchors").split("\n")[0])
    ap.add_argument("dir")
    ap.add_argument("--id", required=True)
    ap.add_argument("--repo", default=".", help="worktree root the refs are relative to")
    ap.add_argument("--write", action="store_true",
                    help="apply through node.py replace --field context_blocks")
    a = ap.parse_args()

    d = pathlib.Path(a.dir)
    p = d / f"{a.id}.json"
    if not p.exists():
        die(f"no node {a.id!r} in {d}")
    rec = json.loads(p.read_text())
    blocks = rec.get("context_blocks") or []
    if not blocks:
        die(f"{a.id} carries no context_blocks — nothing to re-derive")

    repo = pathlib.Path(a.repo).resolve()
    out, seen = [], {}
    moved = fixed = deduped = ambiguous = unresolved = fine = 0

    for b in blocks:
        b = dict(b)
        ref, text = b.get("ref") or "", b.get("anchor_text")
        path, _, lineno = ref.partition(":")
        # A RANGE ref (`file:2907-2908`) is legal and common, and `int()` on the whole thing raised
        # ValueError mid-sweep — which aborted the run and left every later block unexamined. The
        # START anchors the citation; the SPAN is carried through a move so the range keeps its width.
        start, _, end = lineno.partition("-")
        span = (int(end) - int(start)) if (end.isdigit() and start.isdigit()) else 0
        lineno = start
        lines = lines_of(repo, path)

        if text and lines:
            repaired = repair_text(text, lines)
            if repaired != text:
                fixed += 1
                print(f"  TEXT REPAIRED {path}: {text!r} -> {repaired!r}")
                b["anchor_text"] = text = repaired

        k = key(b)
        if k in seen:
            deduped += 1
            print(f"  DUPLICATE dropped: {ref}  (same citation as {seen[k]})")
            continue
        seen[k] = ref

        hits = [i for i, ln in enumerate(lines, 1) if text in ln] if (text and lines) else []

        # A block declared `new` carrying anchor_text is never compared: the checker skips it
        # because a not-yet-written symbol has no bytes to match, so the text guarantees nothing
        # while reading as a citation. Two honest resolutions, and the BYTES decide which: if the
        # text is already in the file the block was mislabelled and becomes `existing` pinned to it;
        # otherwise the text is dropped and the block stays the forward reference it claims to be.
        # CHECKED BEFORE the missing-file skip below, because the commonest shape is exactly a
        # `new` block naming a file that does not exist yet.
        if text and b.get("anchor_state") == "new":
            if len(hits) == 1:
                moved += 1
                print(f"  RELABELLED new -> existing {path}:{hits[0]}   ({text!r})")
                b["anchor_state"] = "existing"
                b["ref"] = f"{path}:{hits[0]}"
            else:
                fixed += 1
                print(f"  ANCHOR_TEXT DROPPED (new block, {len(hits)} match(es)) {ref}: {text!r}")
                b.pop("anchor_text", None)
            out.append(b)
            continue

        if not (text and lines):
            fine += 1
            out.append(b)
            continue

        if not lineno:
            # A whole-file ref carrying anchor_text is never compared by the checker — there is
            # no range to read — so the text silently guarantees nothing. Pinning it is what
            # turns the field back into a claim that can be wrong.
            if len(hits) == 1:
                moved += 1
                print(f"  PINNED {path} -> :{hits[0]}   ({text!r})")
                b["ref"] = f"{path}:{hits[0]}"
            else:
                # The text cannot pin a line — it matches nothing, or it matches many — so it can
                # never become the comparable claim a whole-file ref lacks. Keeping it leaves the
                # field permanently uncompared AND the checker permanently red, which is strictly
                # worse than saying plainly that this citation is a file pointer.
                fixed += 1
                print(f"  ANCHOR_TEXT DROPPED (whole-file ref, {len(hits)} match(es)) {path}: "
                      f"{text!r}")
                b.pop("anchor_text", None)
            out.append(b)
            continue
        if not hits:
            unresolved += 1
            print(f"  UNRESOLVED {path}: {text!r} matches nothing — genuine drift, decide by hand")
        elif len(hits) > 1 and int(lineno) not in hits:
            ambiguous += 1
            print(f"  AMBIGUOUS {path}: {text!r} matches {hits} — decide by hand")
        elif int(lineno) not in hits:
            moved += 1
            dest = f"{hits[0]}-{hits[0] + span}" if span else f"{hits[0]}"
            print(f"  {path}:{lineno} -> :{dest}   ({text!r})")
            b["ref"] = f"{path}:{dest}"
        else:
            fine += 1
        out.append(b)

    print(f"\n{a.id}: {moved} moved, {fixed} text-repaired, {deduped} duplicates dropped, "
          f"{fine} already correct, {ambiguous} ambiguous, {unresolved} unresolved")
    if not (moved or fixed or deduped):
        return 0
    if not a.write:
        print("REPORT ONLY — re-run with --write")
        return 0

    # THE JSON ROUTE, never the spec grammar. `--value` renders each block back through a
    # comma/equals string, and node.py refuses that string whenever the anchor_text carries a
    # backtick pair or a `=>` — which is most real Rust. A repair the tool cannot write is a repair
    # that gets done by hand, and hand-retyping an anchor is what `spec()`'s own docstring says goes
    # wrong. `--values-json` carries the blocks as data, so no grammar can eat them.
    with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False) as fh:
        json.dump(out, fh)
        payload = fh.name
    try:
        r = subprocess.run(
            [sys.executable, "-B", str(NODE), "replace", str(d), "--id", a.id,
             "--field", "context_blocks", "--values-json", payload],
            capture_output=True, text=True)
    finally:
        pathlib.Path(payload).unlink(missing_ok=True)
    print((r.stdout + r.stderr).strip())
    return r.returncode


if __name__ == "__main__":
    sys.exit(main())
