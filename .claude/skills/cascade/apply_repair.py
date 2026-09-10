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
    r"^(?:"
    r"\*\*(?:New droplet\s+)?(?P<id>[A-Z][A-Za-z0-9]*(?:-[A-Za-z0-9]+)*)\s+[—-]\s+"
    r"(?:replacement fields|full field set)\*\*"
    # An ATX heading whose ENTIRE text is a node id. Unambiguous for the same reason as the bold
    # form: the delimiters bound it, so a prose mention cannot reach. A heading carrying anything
    # else — spaces, punctuation, a verdict word — is not a label and falls through to prose.
    r"|#{1,6}\s+(?P<atx>[A-Z][A-Za-z0-9]*(?:-[A-Za-z0-9]+)*)"
    r")\s*$")

# An EXPLICIT marker for a fence that repairs no node. `sizing` is landed by `node.py sizing`,
# which records the basis and prints the drift, so this tool must skip it — but skipping an
# UNMARKED fence would mean guessing, and guessing is what the heading rule exists to stop. A
# planner says so out loud instead.
_NOT_A_NODE = re.compile(r"^\*\*SIZING\b.*\*\*\s*$")

# The counts `node.py sizing` takes. A block built only from these is a sizing tuple however it is
# spelled — wrapped under `sizing`, or bare — and none of them is a writable node field, so reading
# one as a repair could only ever fail.
_SIZING_KEYS = {"prod_symbols", "prod_loc", "test_loc", "prod_files"}
# `basis` is the sizing `--why`, so it rides in the same fence. Leaving it out of the family cost a
# whole planner output: the sizing fence read as a REPAIR for the same id, and because the mint list
# is a dict keyed by id, it SILENTLY REPLACED the full record beside it — which then failed the
# full-field-set check as "partial" while naming a node whose full block was right there.

# Fields node.py rewrites as whole lists, vs. as a single scalar. Anything outside both sets is
# REPORTED AND SKIPPED rather than guessed at: silently dropping a field the planner authored is
# the failure mode this tool exists to remove.
LIST_FIELDS = {"acceptance", "validation_plan", "paths", "crates"}
SCALAR_FIELDS = {"objective", "title"}
EDGE_FIELD = "blocked_by"
SIZING_FIELD = "sizing"
ANCHOR_FIELD = "context_blocks"

# `node.py anchor` takes a comma-separated spec string, not JSON. The keys it accepts, in the order
# it documents them.
_ANCHOR_KEYS = ("ref", "anchor_state", "anchor_text", "importance", "kind", "label")


def anchor_spec(block):
    """One context_block object -> the `key=value,...` string node.py parses.

    A comma or `=` inside a value would split the spec and silently produce a DIFFERENT anchor, so
    a value carrying either is refused rather than escaped: an anchor that does not match the bytes
    it claims to anchor is worse than a missing one, because every anchor rule then skips the
    record while looking like it checked it.
    """
    if "ref" not in block:
        sys.exit(f"context_block has no `ref`: {block!r}")
    parts = []
    for k in _ANCHOR_KEYS:
        if k not in block or block[k] in (None, ""):
            continue
        v = str(block[k])
        if "," in v or "=" in v:
            sys.exit(f"context_block {block['ref']!r} has `{k}` containing a comma or `=`, which "
                     f"the spec grammar cannot carry: {v!r}. Shorten it or drop the key — an "
                     f"anchor split at the wrong place points at bytes it does not describe")
        parts.append(f"{k}={v}")
    return ",".join(parts)


def parse(md_path):
    """Pair every fenced json block with the node id in the heading above it."""
    lines = pathlib.Path(md_path).read_text(encoding="utf-8").splitlines()
    out, pending, cur, inside = [], None, [], False
    # A fence appearing BEFORE the first heading cannot belong to any node — there is no node yet —
    # so it is preamble and is skipped with a notice. A fence after one is genuinely ambiguous: it
    # might belong to the heading above or to nothing, and guessing lands a repair on the wrong
    # record. Only the ambiguous case refuses.
    seen_heading, skip_next = False, False
    for ln in lines:
        m = _HEADING.match(ln.strip())
        if m:
            pending = m.group("id") or m.group("atx")
            seen_heading = True
            continue
        if _NOT_A_NODE.match(ln.strip()):
            pending, skip_next = None, True
            continue
        if ln.strip().startswith("```json"):
            inside, cur = True, []
            continue
        if inside and ln.strip() == "```":
            inside = False
            if skip_next:
                print("SKIP a fence marked SIZING — landed by `node.py sizing`, which records the "
                      "basis and prints the drift this tool would discard")
                skip_next = False
                continue
            if pending is None and not seen_heading:
                print("SKIP a preamble json block before the first heading — it names no node, so "
                      "it is not a repair. `sizing` belongs here; apply it with `node.py sizing`")
                continue
            try:
                obj = json.loads("\n".join(cur))
            except json.JSONDecodeError as e:
                sys.exit(f"block for {pending or 'an unlabelled heading'} does not parse: {e}")
            # A block whose ONLY key is `sizing` cannot be a node repair under any reading, so the
            # marker is not needed to tell them apart. Planners emit this shape unprompted and the
            # unmarked spelling otherwise sinks the whole run beside it.
            _rest = {k for k in obj if k != "id"} if isinstance(obj, dict) else None
            # `sizing` is the ONLY writable field with that prefix, so a block built purely from
            # `sizing*` keys plus the bare counts is a sizing artifact under any spelling a planner
            # invents — `sizing_call`, `sizing_rederived`, the next one. Matching the family beats
            # chasing each name, and cannot swallow a real field.
            if _rest and all(k.startswith("sizing") or k in _SIZING_KEYS or k == "basis"
                             for k in _rest):
                print("SKIP a sizing-only fence — landed by `node.py sizing`, which records the "
                      "basis and prints the drift this tool would discard")
                pending = None
                continue
            # A dict carrying its own `id` names its node outright, so no heading is needed to place
            # it — the same rule the array form already applies, and not a guess. Planners emit long
            # runs of blocks under one section heading.
            if pending is None and isinstance(obj, dict) and "id" in obj:
                pending = obj["id"]
            if pending is None:
                # Name the block's keys: without them the operator cannot find which fence of a
                # 700-line planner output is unlabelled, and the run refuses with nothing to act on.
                _keys = ", ".join(sorted(obj)[:6]) if isinstance(obj, dict) else f"a {type(obj).__name__}"
                sys.exit("a ```json block has no `**<id> — replacement fields**` heading above it "
                         "and follows one that is already used; refusing the whole run rather than "
                         f"guessing whether it repairs that node or none. The block carries: {_keys}")
            # A planner emits either ONE object under its heading, or an ARRAY of objects each
            # carrying its own `id`. Both are natural to write and both have arrived, so accepting
            # only the first shape rejects a correct repair. In the array form the element's own
            # `id` WINS over the heading: it is the more specific statement, and disagreeing with
            # the heading is a real signal rather than something to average away.
            if isinstance(obj, list):
                # An array of NON-objects cannot be a record list under any reading — it is one
                # field's VALUE with no field named, and no amount of care recovers which field.
                # Refusing the whole run over it protects nothing (there is no misidentification to
                # prevent) while discarding every well-formed block beside it, so this one is
                # skipped LOUDLY and the rest apply.
                if obj and not any(isinstance(el, dict) for el in obj):
                    print(f"SKIP a bare value array under {pending} — it names no field, so which "
                          f"field it replaces is unrecoverable. Apply that one by hand")
                    pending = None
                    continue
                for el in obj:
                    # An OBJECT without `id` is different: it could be a record the planner forgot
                    # to key, or a field map. That is a real ambiguity, so it still refuses.
                    if not isinstance(el, dict) or "id" not in el:
                        sys.exit(f"array block under {pending} has an element with no `id`; "
                                 f"refusing rather than assigning it to the heading")
                    fields = {k: v for k, v in el.items() if k != "id"}
                    out.append((el["id"], fields))
            else:
                # `id` WINS over the heading here for the same reason it does in the array form: it
                # is the more specific statement, and a disagreement is signal rather than noise to
                # average away. It also carries a block that sits under a SECTION heading.
                out.append((obj.get("id", pending), obj))
            pending = None
            continue
        if inside:
            cur.append(ln)
    return out


# A full field set is what `mint_spec.py` needs to write a record nobody has to guess at. Anything
# short of this is a PATCH, and patching a node that does not exist would create a hollow record —
# which reads as owned work and is the failure mode `--mint-missing` must not introduce.
MINTABLE = {"id", "title", "objective", "acceptance", "paths"}


def cascade_name(d):
    """The cascade a new record belongs to, read from a SIBLING rather than the directory name.

    The directory name and the `cascade` field have drifted apart before, and a minted record
    carrying the wrong one is invisible to every per-cascade sweep.
    """
    for f in sorted(d.glob("*.json")):
        c = json.loads(f.read_text(encoding="utf-8")).get("cascade")
        if c:
            return c
    return d.name


def mint_missing(d, cascade, blocks, missing):
    """Create the absent nodes from their FULL field sets, then drop them from the patch list."""
    import tempfile
    full = {nid: obj for nid, obj in blocks if nid in missing}
    short = [nid for nid, obj in full.items() if not MINTABLE <= set(obj) | {"id"}]
    if short:
        sys.exit(f"--mint-missing refuses a PARTIAL block for an absent node: {short}. A patch "
                 f"cannot create a record — the unstated fields would be defaults, and a hollow "
                 f"record reads as owned work. Supply the full field set or mint it deliberately")
    spec = [dict(obj, id=nid) for nid, obj in full.items()]
    with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False, encoding="utf-8") as fh:
        json.dump(spec, fh, ensure_ascii=False)
        path = fh.name
    r = subprocess.run(["python3", "-B", ".claude/skills/cascade/mint_spec.py",
                        str(d), cascade, path], capture_output=True, text=True)
    print((r.stdout + r.stderr).strip())
    if r.returncode != 0:
        sys.exit("mint refused; nothing further applied")
    return [(nid, obj) for nid, obj in blocks if nid not in missing]


def main():
    args = [a for a in sys.argv[1:] if a not in ("--dry-run", "--mint-missing")]
    dry = "--dry-run" in sys.argv
    mint = "--mint-missing" in sys.argv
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
    if missing and not mint:
        sys.exit(f"these ids have no record and would have to be CREATED, not amended: {missing}. "
                 f"Mint them with mint_spec.py, or re-run with --mint-missing")
    if missing:
        # A partial block cannot mint: the missing fields would be filled with whatever `create`
        # defaults to, and a hollow record reads as owned work. Only a FULL field set may create.
        blocks = mint_missing(d, cascade_name(d), blocks, missing)

    cmds = []
    for nid, obj in blocks:
        for field, val in obj.items():
            if field in LIST_FIELDS:
                els = [el if isinstance(el, str) else json.dumps(el, ensure_ascii=False)
                       for el in val]
                # `node.py` refuses a `--value` carrying a backtick, because a SHELL may already
                # have eaten its contents. Nothing here goes through a shell, but the writer cannot
                # see that, and an acceptance clause naming a symbol in backticks is ordinary — so
                # the whole list travels as JSON rather than losing the clause.
                if any("`" in el for el in els):
                    import tempfile
                    with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False,
                                                     encoding="utf-8") as fh:
                        json.dump(els, fh, ensure_ascii=False)
                        vals_path = fh.name
                    cmds.append(["python3", "-B", ".claude/skills/cascade/node.py", "replace",
                                 str(d), "--id", nid, "--field", field,
                                 "--values-json", vals_path])
                    continue
                c = ["python3", "-B", ".claude/skills/cascade/node.py", "replace", str(d),
                     "--id", nid, "--field", field]
                for el in els:
                    c += ["--value", el]
                cmds.append(c)
            elif field in SCALAR_FIELDS:
                cmds.append(["python3", "-B", ".claude/skills/cascade/node.py", "set", str(d),
                             "--id", nid, "--field", field, "--value", str(val)])
            elif field == EDGE_FIELD:
                # A blocked_by block is the FULL array the node should END WITH — that is what the
                # brief asks for and what planners emit. ADDING each element instead left every
                # pre-existing edge in place, so a repair that MOVED an edge produced the union of
                # both graphs. Measured: a supersede sequence whose author had verified acyclicity
                # in memory produced a real cycle, and only 6 of 132 nodes ordered.
                # `block`/`unblock` move one edge at a time BY DESIGN — an ordering edge is the one
                # thing a whole-list write can silently drop — so the difference is computed here
                # and each removal is its own explicit call.
                have = set(json.loads((d / f"{nid}.json").read_text(encoding="utf-8"))
                           .get("blocked_by") or [])
                want = set(val)
                for on in sorted(have - want):
                    cmds.append(["python3", "-B", ".claude/skills/cascade/node.py", "unblock",
                                 str(d), "--id", nid, "--on", on])
                for on in sorted(want - have):
                    cmds.append(["python3", "-B", ".claude/skills/cascade/node.py", "block",
                                 str(d), "--id", nid, "--on", on])
            elif field == ANCHOR_FIELD:
                # `replace` rewrites the whole list, which is what a repair means: the planner
                # re-derived every anchor, and keeping a stale one beside a fresh one leaves two
                # claims about the same bytes with nothing to say which is current.
                # Through a JSON file, never the spec string: real `anchor_text` carries `=>`,
                # which the spec grammar parses into an invented field, and an anchor that does
                # not match the bytes it names is worse than a missing one.
                import tempfile
                with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False,
                                                 encoding="utf-8") as fh:
                    json.dump(val, fh, ensure_ascii=False)
                    blocks_path = fh.name
                cmds.append(["python3", "-B", ".claude/skills/cascade/node.py", "replace", str(d),
                             "--id", nid, "--field", "context_blocks",
                             "--values-json", blocks_path])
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
