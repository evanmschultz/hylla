"""Apply a planner's returned repair — markdown with labelled ```json blocks — through node.py.

A repair arrives as ONE graded artifact: a verdict naming each node and the exact replacement
fields beneath it. Retyping those fields into shell commands is where clauses lose their backticks,
where a block gets paired with the wrong node, and where an element is silently dropped. The pairing
is the part a human gets wrong, so it is the part that must be mechanical.

node.py REMAINS THE SOLE WRITER. This reads, pairs, and calls it. A second write path here would
recreate exactly the ungraded layer the render-don't-type rule exists to prevent.

The heading immediately above each block names its node. Both shapes a planner actually emits are
accepted:
    **FR-DI — replacement fields**
    **New droplet FR-DT — full field set**

FAILS CLOSED. An unpaired block, an unparseable block, or a node id that does not exist stops the
whole run BEFORE any write — a half-applied repair reads as a repaired record and is worse than an
untouched one.

Usage: apply_repair.py <cascade-dir> <verdict.md> [--dry-run]
"""

import json
import pathlib
import re
import subprocess
import sys

# A node id is upper-case alnum with dashes. Anchoring to the heading's own delimiters keeps a
# prose id mentioned mid-sentence from being mistaken for a label.
_HEADING = re.compile(
    r"^\*\*(?:New droplet\s+)?(?P<id>[A-Z][A-Za-z0-9]*(?:-[A-Za-z0-9]+)*)\s+[—-]\s+"
    r"(?:replacement fields|full field set)\*\*\s*$")

# Fields node.py rewrites as whole lists, vs. as a single scalar. Anything outside both sets is
# REPORTED AND SKIPPED rather than guessed at: silently dropping a field the planner authored is
# the failure mode this tool exists to remove.
LIST_FIELDS = {"acceptance", "validation_plan", "paths", "crates"}
SCALAR_FIELDS = {"objective", "title"}
EDGE_FIELD = "blocked_by"
SIZING_FIELD = "sizing"


def parse(md_path):
    """Pair every fenced json block with the node id in the heading above it."""
    lines = pathlib.Path(md_path).read_text(encoding="utf-8").splitlines()
    out, pending, cur, inside = [], None, [], False
    for ln in lines:
        m = _HEADING.match(ln.strip())
        if m:
            pending = m.group("id")
            continue
        if ln.strip().startswith("```json"):
            inside, cur = True, []
            continue
        if inside and ln.strip() == "```":
            inside = False
            if pending is None:
                sys.exit("a ```json block has no `**<id> — replacement fields**` heading above it; "
                         "refusing the whole run rather than guessing which node it repairs")
            try:
                obj = json.loads("\n".join(cur))
            except json.JSONDecodeError as e:
                sys.exit(f"block for {pending} does not parse: {e}")
            # A planner emits either ONE object under its heading, or an ARRAY of objects each
            # carrying its own `id`. Both are natural to write and both have arrived, so accepting
            # only the first shape rejects a correct repair. In the array form the element's own
            # `id` WINS over the heading: it is the more specific statement, and disagreeing with
            # the heading is a real signal rather than something to average away.
            if isinstance(obj, list):
                for el in obj:
                    if not isinstance(el, dict) or "id" not in el:
                        sys.exit(f"array block under {pending} has an element with no `id`; "
                                 f"refusing rather than assigning it to the heading")
                    fields = {k: v for k, v in el.items() if k != "id"}
                    out.append((el["id"], fields))
            else:
                out.append((pending, obj))
            pending = None
            continue
        if inside:
            cur.append(ln)
    return out


def main():
    args = [a for a in sys.argv[1:] if a != "--dry-run"]
    dry = "--dry-run" in sys.argv
    if len(args) != 2:
        sys.exit(__doc__.strip().splitlines()[-1])
    cdir, md = args
    d = pathlib.Path(cdir)
    if not d.is_dir():
        sys.exit(f"{d} is not a directory")

    blocks = parse(md)
    if not blocks:
        sys.exit("no labelled json blocks found — nothing to apply, which is a parse failure, "
                 "not an empty repair")

    # VALIDATE ALL BEFORE ANY WRITE. A block naming an absent node means the verdict and the tree
    # disagree, and applying the rest would leave the tree half-repaired against a verdict nobody
    # can now reconstruct.
    missing = [nid for nid, _ in blocks if not (d / f"{nid}.json").exists()]
    if missing:
        sys.exit(f"these ids have no record and would have to be CREATED, not amended: {missing}. "
                 f"Mint them with mint_spec.py first, then re-run")

    cmds = []
    for nid, obj in blocks:
        for field, val in obj.items():
            if field in LIST_FIELDS:
                c = ["python3", "-B", ".claude/skills/cascade/node.py", "replace", str(d),
                     "--id", nid, "--field", field]
                for el in val:
                    c += ["--value", el if isinstance(el, str)
                          else json.dumps(el, ensure_ascii=False)]
                cmds.append(c)
            elif field in SCALAR_FIELDS:
                cmds.append(["python3", "-B", ".claude/skills/cascade/node.py", "set", str(d),
                             "--id", nid, "--field", field, "--value", str(val)])
            elif field == EDGE_FIELD:
                for on in val:
                    cmds.append(["python3", "-B", ".claude/skills/cascade/node.py", "block",
                                 str(d), "--id", nid, "--on", on])
            elif field == SIZING_FIELD:
                print(f"SKIP {nid}.sizing — apply with `node.py sizing --canonical`, which records "
                      f"the basis and prints the drift this tool would discard")
            else:
                print(f"SKIP {nid}.{field} — node.py exposes no writer for it; apply by hand "
                      f"or leave it, but do not assume it landed")

    for c in cmds:
        label = f"{c[c.index('--id') + 1]}.{c[c.index('--field') + 1]}" \
            if "--field" in c else f"{c[c.index('--id') + 1]}.block"
        if dry:
            print(f"DRY {label}")
            continue
        r = subprocess.run(c, capture_output=True, text=True)
        tail = (r.stdout + r.stderr).strip().splitlines()
        print(f"{label}: {tail[-1] if tail else 'NO OUTPUT'}")


if __name__ == "__main__":
    main()
