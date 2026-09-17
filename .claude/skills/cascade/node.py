#!/usr/bin/env python3
"""Field-level writer for cascade node records — the ONLY write path.

Agents hold no file-write tool and cannot redirect into docs/cascades/. They call
this, so a field the subcommand does not expose is unreachable rather than merely
forbidden. Stands in for the Hylla MCP + kanban surface until that ships; delete
both this and its hook exemption once Hylla writes its own nodes (RM25).

    node.py create  <dir> --id X --cascade C --parent P --kind plan --title T --objective O [...]
    node.py set     <dir> --id X --field status --value complete
    node.py set     <dir> --id X --field parent --value P   (or --null for none)
    node.py replace <dir> --id X --field acceptance --value "..." [--value "..."]
    node.py comment <dir> --id X --author orchestrator --body "..."
    node.py outcome <dir> --id X --verdict supported --status complete [--evidence E ...]
    node.py block   <dir> --id X --on Y
    node.py unblock <dir> --id X --on Y
    node.py rerun   <dir> --id X-plan-qa-falsification
    node.py sizing  <dir> --id X --by build-qa --prod-symbols 4 ... --why "re-derived from the diff"
"""
import argparse, json, pathlib, re, sys
from typing import NoReturn

# `seal` is required by check_nodes.py on every cascade; omitting it here made the
# only write path unable to create the node the validator demands.
KINDS = {"plan", "build", "probe", "research", "qa-proof", "qa-falsification",
         "audit", "retro", "closeout", "human-verify", "seal"}
STRUCTURAL = {"cascade", "drop", "segment", "confluence", "droplet"}
STATUSES = {"pending", "in_progress", "complete", "failed", "blocked"}
# Terminal states are terminal. Reopening rewrites history the audit trail rests on.
LEGAL_NEXT = {
    "pending": {"in_progress", "blocked", "failed"},
    "in_progress": {"complete", "failed", "blocked"},
    "blocked": {"pending", "in_progress", "failed"},
    "complete": set(),
    "failed": set(),
}
# Fields `set` may touch. sizing/outcome/comments/blocked_by are absent BY DESIGN:
# sizing is planner-authored and re-derived by QA (DL-152), outcome has its own
# transition-checked subcommand, comments is append-only, blocked_by has
# `block`/`unblock` — an ordering edge is the one thing a whole-list write can
# silently drop, so each edge moves one at a time under its own verb.
# `parent` is here because a field that can be WRONG and cannot be CORRECTED makes
# destroying real records the routine repair, which is a worse operation than the
# fault: a QA twin's parent is its TARGET'S parent, since a twin is its target's
# SIBLING, and a twin minted pointing at its target is REDded by the validator with
# no sanctioned way back. It is the only settable field whose bad value corrupts the
# SHAPE of the tree rather than the contents of one node, so it alone carries the
# guards below. sizing stays create-only — it already has an append-beside verb.
SETTABLE = {"status", "title", "objective", "risky", "require_children_complete",
            # `kind` is repairable ONLY through `_check_kind_repair`, which lets a record
            # move towards what its own id already claims and refuses everything else. A
            # wrong kind corrupts the SHAPE of the tree, so the writer is deliberately
            # narrower than the field.
            "parent", "kind", "structural_type"}
# Fields a repair may set to JSON null. A cascade root, and a twin whose target IS the
# root, both legitimately carry none — so a repair path that cannot express ABSENCE
# cannot fix the case that motivated making the field repairable at all. Spelled as its
# own flag rather than a sentinel string, because every sentinel is also a legal node id.
NULLABLE = {"parent"}
# List fields `replace` may rewrite WHOLE. They are what grades a droplet, so a
# create refused mid-draft leaves a record that asserts nothing until they can be
# repaired — and repair means correcting a wrong clause, which appending cannot do.
# blocked_by is excluded: an ordering edge is the one thing a whole-list write can
# silently drop, so it keeps `block`/`unblock`, one edge per verb.
# PATH_SHAPED elements flatten through `_split` exactly as `create` writes them: one field,
# one spelling, or the concurrent-write detector's equality compare goes blind on the very
# scope a refuted lens just repaired. Prose stays verbatim — a separator with no escape
# shreds an author's clause.
PATH_SHAPED = {"paths", "crates"}
# context_blocks is here because `anchor` can add a block or re-point one ref and can never DROP
# one: a context set a lens refutes would otherwise stay in the record beside its own correction.
# Its elements reach the record through `_parse_blocks`, the one place a block's shape is defined,
# so a repair cannot spell a block the other write paths would refuse.
# `unknowns` and `seams` are here for the same reason as `acceptance`: a lens refutes a record by
# naming a residual its `unknowns` does not carry, or a seam its `seams` names wrongly, and an
# obligation nothing can write is an obligation nothing discharges. Thirty-four owed edits stood
# open across one cascade against exactly these two fields.
AMENDABLE = {"acceptance", "validation_plan", "context_blocks",
             "unknowns", "seams"} | PATH_SHAPED
SEALING = {"supported", "sealed", "sealed-pre-fork", "supported-pre-fork"}
# Fields `amend` may swap text inside. `objective` and `title` are here and NOT in AMENDABLE on
# purpose: the whole-value verbs must not rewrite a planner's prose, while an exact substring swap
# carries no judgement and is the only way to correct a citation without retyping the field.
AMEND_TEXT = {"objective", "title", "acceptance", "validation_plan", "unknowns"}


def _split(vals) -> tuple:
    """(<elements to store>, <every piece as typed>) — ONE split, so no count can disagree.

    Comma splitting is safe only because these elements are paths and crate names, which
    the concurrent-write detector compares for EQUALITY — a packed "a.rs,b.rs" never equals
    a sibling's "b.rs" and the detector goes blind. Prose fields must never be split: a
    separator with no escape rewrites the author's text.

    The survivors are a FILTER OF THE PIECES RETURNED BESIDE THEM, never a second
    traversal of the input: a piece the survivors drop is still standing in the list the
    caller counts against, so "eaten" is a difference inside one list rather than a
    disagreement between two computations that a predicate could be taught to hide.
    """
    pieces = [p.strip() for v in vals or [] for p in v.split(",")]
    return [p for p in pieces if p], pieces


def _eaten(what: str, kept: list, pieces: list) -> None:
    """Refuse when a comma piece did not survive the split — EVERY verb, one wording.

    A blank piece is a value a shell ate between two separators, and the element holding
    it is non-blank, so element granularity cannot see it. Shared because a verb that
    accepts a scope the repair verb refuses is the same defect wearing another name: the
    concurrent-write rule compares these elements, and one verb dropping a piece writes a
    narrower scope than was typed while reporting OK.

    Both arguments come out of ONE `_split` call. Handing this the raw values instead
    would put a second split here, and the two could then be filtered apart.
    """
    if len(kept) != len(pieces):
        die(f"`{what}` was handed {len(pieces)} comma piece(s), {len(kept)} usable — the rest "
            "are blank. A blank piece is a value a shell ate between two separators. "
            "Storing the survivors would write a narrower scope than was typed; nothing "
            "was written. Re-issue the whole list with no empty piece")


def die(msg: str) -> NoReturn:
    print(f"REFUSED: {msg}", file=sys.stderr)
    raise SystemExit(2)


# Every symbol, path and line a planner writes is a CLAIM, and `anchor_state` is what marks it
# checkable. The field was previously hardcoded empty here and absent from SETTABLE, so the only
# sanctioned write path COULD NOT EXPRESS IT — which is why six cascades carry zero anchors and why
# a whole segment shipped citing two compiled fallbacks as if they were production hosts.
# FORMAT.md's whole context_block field set, and CLOSED at exactly these: an open set turns a
# typo into a field the checker never reads. `anchor_text` is the only anchor compared against
# real bytes, and a narrower set REFUSES it by name — so the block the checker can actually
# verify is the one block the sanctioned writer cannot write, and a whole-list rewrite carrying
# it is unperformable rather than lossy. node.py STORES; check_nodes.py JUDGES —
# whole-file refs and `new` carrying anchor_text are contradictions the checker owns, not this.
CB_KEYS = {"ref", "anchor_state", "kind", "label", "importance", "anchor_text"}

# The advertised contract DERIVES from the accepted set: a second hand-written list of the same
# keys drifts out of agreement with the parser, and a key the help omits is a key no reader can
# discover. Only the required pair constrains its value; every other CB_KEYS member is optional
# and free-form, so it advertises itself.
CB_GRAMMAR = {"ref": "<path-or-symbol>", "anchor_state": "existing|new"}
CB_HELP = (",".join(f"{k}={v}" for k, v in CB_GRAMMAR.items())
           + "".join(f"[,{k}=]" for k in sorted(CB_KEYS - set(CB_GRAMMAR)))
           + "; repeatable")


def _blocks_from_file(path) -> list:
    """context_blocks as a JSON array, because the spec grammar cannot carry real source text.

    `anchor_text` is supposed to be the BYTE-VERIFIED literal line, and Rust lines contain both
    commas and `=>`. The comma is survivable — a fragment with no `=` continues the previous value
    — but `=>` is not: `inputs } => {` parses as a key named `inputs } ` with value `> {`, which
    invents a field and loses the text. Refusing such an anchor would leave the record UNANCHORED,
    and an unanchored record is one every anchor rule silently skips.
    """
    with open(path, encoding="utf-8") as fh:
        raw = json.load(fh)
    if not isinstance(raw, list):
        die(f"--context-block-file {path!r} must hold a JSON ARRAY of block objects")
    out = []
    for block in raw:
        if not isinstance(block, dict):
            die(f"--context-block-file {path!r} has a non-object element: {block!r}")
        block = {k: str(v).strip() for k, v in block.items() if v not in (None, "")}
        _validate_block(block, path)
        out.append(block)
    return out


def _validate_block(block, where) -> None:
    """The same three checks both routes owe. One copy, so they cannot drift apart."""
    unknown = set(block) - CB_KEYS
    if unknown:
        die(f"context_block has unknown key(s) {sorted(unknown)} in {where!r}")
    if not block.get("ref"):
        die(f"context_block needs a ref in {where!r}")
    if block.get("anchor_state") not in ("existing", "new"):
        die(f"context_block ref={block.get('ref')!r} needs anchor_state=existing|new, "
            f"got {block.get('anchor_state')!r}. 'existing' MUST resolve against real bytes")


def _parse_blocks(specs, path=None) -> list:
    if path:
        if specs:
            die("pass --context-block OR --context-block-file, never both — two sources silently "
                "disagree and nothing would say which one the record carries")
        return _blocks_from_file(path)
    out = []
    for spec in specs or []:
        block, last = {}, None
        for part in spec.split(","):
            # A label is prose and prose contains commas. A fragment with no `=` is therefore a
            # continuation of the previous value, not a malformed field — rejecting it would force
            # every caller to comma-strip exactly the human-readable text the field exists to carry.
            if "=" not in part:
                if last is None:
                    die(f"context_block field {part.strip()!r} is not key=value in {spec!r}")
                block[last] += "," + part
                continue
            k, _, v = part.partition("=")
            last = k.strip()
            block[last] = v.strip()
        block = {k: v.strip() for k, v in block.items()}
        _validate_block(block, spec)
        out.append(block)
    return out


def load(d: pathlib.Path, nid: str):
    f = d / f"{'cascade' if (d / 'cascade.json').exists() and _is_root(d, nid) else nid}.json"
    if not f.exists():
        die(f"no node {nid!r} in {d}")
    return f, json.loads(f.read_text())


def _is_root(d: pathlib.Path, nid: str) -> bool:
    root = d / "cascade.json"
    try:
        return json.loads(root.read_text()).get("id") == nid
    except Exception:
        return False


def save(f: pathlib.Path, n: dict):
    f.write_text(json.dumps(n, indent=2) + "\n")
    print(f"OK {f.name}")


def _acceptance(a):
    """Clauses from repeated `--acceptance`, or from a JSON array via `--acceptance-file`.

    ARGV CANNOT CARRY EVERY CLAUSE. A clause quoting code carries backticks, quotes and `$`, and a
    shell eats them before this process sees them — the measured result is a multi-clause list
    arriving as one mangled string, in a record that stays valid JSON and grades nothing. The file
    route sidesteps the shell entirely, so a clause may contain any character.

    JSON array, not lines: a clause legitimately spans lines, so a line-delimited file would shred
    exactly the long clauses that most need this route.
    """
    path = getattr(a, "acceptance_file", None)
    if not path:
        return [c for c in (a.acceptance or []) if c.strip()]
    if a.acceptance:
        die("pass --acceptance OR --acceptance-file, never both — two sources silently disagree")
    try:
        loaded = json.loads(pathlib.Path(path).read_text())
    except (OSError, json.JSONDecodeError) as exc:
        die(f"--acceptance-file {path}: {exc}")
    if not isinstance(loaded, list) or not all(isinstance(c, str) for c in loaded):
        die(f"--acceptance-file {path}: expected a JSON array of strings")
    kept = [c for c in loaded if c.strip()]
    if not kept:
        die(f"--acceptance-file {path}: no non-empty clause — an empty acceptance grades nothing")
    return kept


def cmd_create(a):
    d = pathlib.Path(a.dir)
    if not d.is_dir():
        die(f"{d} is not a directory — create the cascade dir first")
    if a.kind not in KINDS:
        die(f"kind {a.kind!r} not in {sorted(KINDS)}")
    if a.structural_type not in STRUCTURAL:
        die(f"structural_type {a.structural_type!r} not in {sorted(STRUCTURAL)}")
    f = d / f"{a.id}.json"
    if f.exists():
        die(f"{a.id} already exists — use `set`, never a silent overwrite")
    if a.kind.startswith("qa") and not a.target_id:
        die("a QA node needs --target-id")
    if a.kind.startswith("qa") and a.qa_phase not in ("plan", "build"):
        die("a QA node needs --qa-phase plan|build")
    paths, path_pieces = _split(a.paths)
    crates, crate_pieces = _split(a.crates)
    _eaten("create --paths", paths, path_pieces)
    _eaten("create --crates", crates, crate_pieces)
    _refuse_planning_down_before_green(d, a.parent, a.kind)
    # WITHOUT A CREATION STAMP A RECORD CANNOT BE RECONCILED AGAINST THE TREE. Records left version
    # control, so there is no history to recover the date from, and every other timestamp here only
    # appears once something HAPPENS to the node — a freshly planned droplet had no time anchor at
    # all. `reconcile.py` needs one to ask whether the work already landed; six droplets were
    # dispatched at finished code in a single wave for want of it.
    import datetime as _dt
    n = {
        "id": a.id, "cascade": a.cascade, "parent": a.parent,
        "created": _dt.datetime.now(_dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "structural_type": a.structural_type, "kind": a.kind, "lens": a.lens,
        "title": a.title, "objective": a.objective, "status": "pending",
        "risky": a.risky, "blocked_by": a.blocked_by or [],
        "paths": paths, "crates": crates,
        # ONE `--acceptance` FLAG PER CLAUSE, and no separator character at all. A separator with
        # no escape SHREDS any clause that legitimately contains it: an `rg` alternation and a
        # markdown table row each exploded into bare fragments that read as acceptance clauses and
        # assert nothing, in a record that stays valid JSON. The acceptance array is the only thing
        # standing between a planner and an unfalsifiable droplet, so a writer that silently
        # rewrites it is worse than one that cannot express a list — and repeated flags already
        # express the list exactly.
        "acceptance": _acceptance(a),
        "context_blocks": _parse_blocks(getattr(a, "context_block", None),
                                        getattr(a, "context_block_file", None)),
        "sizing": {"prod_symbols": a.prod_symbols, "prod_loc": a.prod_loc,
                   "test_loc": a.test_loc, "prod_files": a.prod_files},
        "validation_plan": a.validation_plan or [], "unknowns": [], "seams": [],
        "require_children_complete": a.require_children_complete,
        "target_id": a.target_id, "qa_phase": a.qa_phase,
        "comments": [], "outcome": None,
    }
    save(f, n)
    _mint_twins_for(pathlib.Path(a.dir), n)


def _mint_twins_for(d: pathlib.Path, n: dict) -> None:
    """Mint a `plan` or `build` node's two QA twins the moment the node exists.

    A TWIN THAT ARRIVES LATER IS A TWIN THAT CAN BE FORGOTTEN, and it was: the sweeper had to be
    invoked by hand, so a planner's children sat lensless until someone remembered, and a seal
    minted before the sweep does not block on twins that did not exist yet. Deriving them HERE makes
    the obligation structural — a node and its lenses are created by one call or by none.

    The AUTHOR is never the twin's author in any meaningful sense: `twin_contract` derives the
    objective and acceptance from the target's OWN record, so nothing a planner writes can define
    the test it is graded by.

    Twins get no twins — the recursion is cut on `kind`, which is also why `qa-*`, `probe`, `audit`
    and `seal` produce nothing here.
    """
    phase = {"plan": "plan", "build": "build"}.get(str(n.get("kind")))
    if phase is None:
        return
    for kind in sorted(LENS_PREAMBLE):
        lens = "proof" if kind == "qa-proof" else "falsification"
        tid = f"{n['id']}-{phase}-qa-{lens}"
        if (d / f"{tid}.json").exists():
            continue
        obj, acc = twin_contract(kind, n, phase)
        twin = {
            "id": tid, "cascade": n.get("cascade"),
            # A twin is its target's SIBLING, so it carries the TARGET'S parent — not the target,
            # which would make the target's completion wait on its own lens.
            "parent": n.get("parent"),
            "created": n.get("created"),
            "structural_type": "droplet", "kind": kind, "lens": lens,
            "title": f"{phase}-QA {lens} for {n['id']}",
            "objective": obj, "status": "pending", "risky": n.get("risky", False),
            # A BUILD twin waits for its target; a PLAN twin must NOT, because the seal blocks on
            # every plan twin and ordering one behind its target closes a cycle through the barrier.
            "blocked_by": [n["id"]] if phase == "build" else [],
            "paths": [], "crates": [], "acceptance": acc, "context_blocks": [],
            "sizing": {"prod_symbols": 0, "prod_loc": 0, "test_loc": 0, "prod_files": 0},
            "validation_plan": [], "unknowns": [], "seams": [],
            "require_children_complete": False,
            "target_id": n["id"], "qa_phase": phase,
            "comments": [], "outcome": None,
        }
        save(d / f"{tid}.json", twin)
    # THE BUILD PAIR IS NOT ORDERED: each lens mutates only its own copy (methodology §6.3).


def cmd_anchor(a):
    # `--context-block` lost `required=True` when the file route landed, because argparse cannot
    # express "exactly one of these two". With neither, this would write nothing and report
    # success — leaving the record unanchored, which is the very state the file route exists to
    # make reachable.
    if not (a.context_block or getattr(a, "context_block_file", None)):
        die("anchor needs --context-block or --context-block-file; with neither it writes nothing "
            "and reports success, leaving the record unanchored")
    f, n = load(pathlib.Path(a.dir), a.id)
    blocks = n.setdefault("context_blocks", [])
    # Re-anchoring the same ref REPLACES it. Appending a second entry would leave the node asserting
    # two states for one symbol, and a reader has no way to tell which is current — the
    # correction-beside-the-claim defect that keeps recurring across this tree.
    for block in _parse_blocks(a.context_block, getattr(a, "context_block_file", None)):
        blocks[:] = [b for b in blocks if b.get("ref") != block["ref"]] + [block]
    save(f, n)


def _check_parent(d: pathlib.Path, nid: str, new: str) -> None:
    """Refuse a re-parent that leaves a tree no reader can walk.

    An unresolvable parent points the record at nothing: silently absent from the very
    structure it claims a place in.

    Self-parenting is named apart from the cycle it is a case of, so the message a
    caller sees is the mistake they made.

    DEPTH is why an ancestry walk is needed at all: in a two-node cycle every record
    names a parent that exists and is not itself, so each passes inspection alone while
    the pair hangs off no root. The tree judged is the PROSPECTIVE one — the on-disk
    parent of the node being repaired is the value this call replaces.
    """
    recs = _records(d)
    if new == nid:
        die(f"{nid} cannot be its own parent — a node is not its own ancestor")
    if new not in recs:
        die(f"parent {new!r} resolves to no node in {d} — a record parented to nothing "
            f"is unreachable from the root and belongs to no tree")
    chain, seen, cur = [nid], {nid}, new
    while cur is not None:
        chain.append(cur)
        if cur in seen:
            die(f"parent {new!r} closes a cycle {' -> '.join(chain)} — an ancestry that "
                f"returns to its start describes no tree, at any depth")
        seen.add(cur)
        nxt = recs.get(cur, (None, {}))[1].get("parent")
        # A parent already dangling ABOVE this node predates the call and is not what
        # this call is being judged on; the walk stops rather than blaming the caller.
        cur = nxt if nxt in recs else None


def cmd_set(a):
    if a.field not in SETTABLE:
        die(f"field {a.field!r} is not settable here (settable: {sorted(SETTABLE)}). "
            "sizing/outcome/comments/blocked_by have their own rules")
    if a.value is None and not a.null:
        die(f"`set --field {a.field}` needs --value"
            + (" or --null" if a.field in NULLABLE else ""))
    if a.value is not None and a.null:
        die("--value and --null are mutually exclusive")
    if a.null and a.field not in NULLABLE:
        die(f"--null is only legal for {sorted(NULLABLE)}, not {a.field!r}")
    d = pathlib.Path(a.dir)
    f, n = load(d, a.id)
    if a.field == "parent":
        if not a.null:
            _check_parent(d, a.id, a.value)
        n["parent"] = None if a.null else a.value
    elif a.field == "status":
        if a.value not in STATUSES:
            die(f"status {a.value!r} not in {sorted(STATUSES)}")
        cur = n.get("status")
        if a.value != cur and a.value not in LEGAL_NEXT.get(cur, set()):
            die(f"illegal transition {cur} -> {a.value}. Legal: "
                f"{sorted(LEGAL_NEXT.get(cur, set())) or 'none — terminal'}")
        if a.value == "complete" and str(n.get("kind", "")).startswith("qa"):
            oc = n.get("outcome") or {}
            if str(oc.get("verdict", "")).strip().lower() not in SEALING:
                die("a QA node may only be `complete` with a SEALING verdict — "
                    "a refuting lens is `failed` (DL-212). Use `outcome` first")
        n["status"] = a.value
    elif a.field == "kind":
        _check_kind_repair(n, a.value)
        n["kind"] = a.value
    elif a.field == "structural_type":
        _check_structural_repair(pathlib.Path(a.dir), n, a.value)
        n["structural_type"] = a.value
    else:
        n[a.field] = {"true": True, "false": False}.get(str(a.value).lower(), a.value)
    save(f, n)


def _check_structural_repair(d: pathlib.Path, n, new) -> None:
    """`structural_type` is repairable only TOWARDS what the tree already shows.

    Same reasoning as `kind`: create-only because a wrong value corrupts the tree's SHAPE. The
    repair exists because a supersede or a mint can leave a node holding children while typed
    `droplet`, and §4.1 makes a droplet atomic — so the record asserts something the tree
    contradicts, and nothing could fix it.

    THE TREE IS THE AUTHORITY, not the caller: a node WITH children may not become a droplet, and
    that is checked against real records rather than taken on trust. `cascade` is refused in both
    directions — exactly one root exists and re-typing one silently mints or removes it.
    """
    if new not in STRUCTURAL:
        die(f"structural_type {new!r} not in {sorted(STRUCTURAL)}")
    cur = n.get("structural_type")
    if cur == new:
        die(f"{n['id']} is already {new!r} — nothing to repair")
    if "cascade" in (cur, new):
        die("a cascade root's structural_type is not repairable in place — exactly one root "
            "exists, and re-typing one silently mints or removes it. Mint the successor and "
            "`supersede` onto it")
    if (n.get("outcome") or {}).get("verdict"):
        die(f"{n['id']} carries a recorded verdict and keeps the shape it was graded as; "
            f"supersede it instead")
    kids = [f.stem for f in d.glob("*.json")
            if json.loads(f.read_text(encoding="utf-8")).get("parent") == n["id"]]
    if new == "droplet" and kids:
        die(f"{n['id']} has {len(kids)} child(ren) {sorted(kids)[:5]}, so it cannot become a "
            f"'droplet' — a droplet is ATOMIC and must have zero children (METHODOLOGY §4.1). "
            f"Re-parent them first if the droplet shape is what you want")


def _check_kind_repair(n, new) -> None:
    """`kind` is repairable, but ONLY where the id already fixes what it must be.

    Kept create-only for a real reason: a wrong `kind` corrupts the SHAPE of the tree rather than
    the contents of one node — a build droplet minted as a lens grades nothing, a lens minted as a
    droplet dispatches a builder at a contract. Widening the writer is how a wrong kind gets
    written in the first place, so this does not accept an arbitrary new value: for a node whose id
    names a lens, the id DERIVES the only legal kind, and anything else is refused. The repair can
    therefore only ever move a record TOWARDS what its id already claims.

    A node that has been GRADED keeps the kind it was graded as. Re-kinding it would silently
    re-interpret a recorded verdict as a verdict about something else.
    """
    if new not in KINDS:
        die(f"kind {new!r} not in {sorted(KINDS)}")
    cur = n.get("kind")
    if cur == new:
        die(f"{n['id']} is already kind {new!r} — nothing to repair")
    if (n.get("outcome") or {}).get("verdict"):
        die(f"{n['id']} carries a recorded verdict and keeps the kind it was graded as. "
            f"Re-kinding it would reinterpret that verdict as being about something else; "
            f"supersede the node instead")
    if "seal" in (cur, new):
        die("a seal's kind is not repairable in place — it is the barrier every builder is "
            "ordered behind, and changing what it IS mid-flight is the one edit no reader could "
            "detect. Mint a successor and `supersede` onto it")
    # The id is the authority where it speaks. `-plan-qa-proof` / `-build-qa-falsification` and
    # their round suffixes name exactly one legal kind.
    m = LENS_ID.search(n["id"])
    if m:
        want = "qa-proof" if n["id"].rstrip("0123456789").rstrip("-r").endswith("qa-proof") \
            else "qa-falsification"
        if new != want:
            die(f"{n['id']} names a {want!r} lens, so that is the only kind it may take, not "
                f"{new!r}. The id is the authority here")
    elif new.startswith("qa"):
        die(f"{n['id']} does not name a lens — its id must end '-qa-proof' or "
            f"'-qa-falsification', optionally '-rN'. A lens whose id does not say so is "
            f"unreachable to every rule that pairs a twin with its target")


def cmd_amend(a):
    """Swap an EXACT substring inside a text field, changing nothing else.

    THE REPAIR THIS EXISTS FOR IS A CORRECTION THAT CARRIES NO JUDGEMENT: a bare `Cargo.toml:11`
    that must be qualified, a validation-plan sentence a lens quoted verbatim and corrected
    verbatim, a symbol renamed under a citation. The whole-value verbs make an orchestrator RETYPE
    two thousand characters of a planner's prose to change twenty, and a retyped field is where a
    restatement silently replaces a correct rule — the defect this toolchain keeps re-finding.

    EXACT, NEVER A PATTERN. A regex would let one repair reach text nobody inspected, and the point
    of this verb is that the reader can see precisely what changed.

    REFUSES when `--from` is absent (the repair names bytes the record does not carry, so it was
    written against a stale reading) and when `--to` is already present (the repair already landed,
    and applying it twice would corrupt an overlapping span). Reports the occurrence count, because
    a swap that hit three places when the author meant one is a finding.
    """
    f, n = load(pathlib.Path(a.dir), a.id)
    if a.field not in AMEND_TEXT:
        die(f"--field {a.field!r} is not amendable as text; one of {sorted(AMEND_TEXT)}")
    cur = n.get(a.field)
    if a.index is not None:
        if not isinstance(cur, list):
            die(f"{a.field} is not a list, so --index means nothing here")
        if not 0 <= a.index < len(cur):
            die(f"--index {a.index} is outside {a.field}, which holds {len(cur)} element(s)")
        target = cur[a.index]
    else:
        if isinstance(cur, list):
            die(f"{a.field} is a list — name the element with --index, because a swap applied "
                f"across every element is a repair nobody inspected")
        target = cur
    if not isinstance(target, str):
        die(f"{a.field} does not hold text")
    if a.to in target:
        die(f"{a.id}.{a.field} already carries the replacement — this repair has landed, and "
            f"applying it twice would corrupt an overlapping span")
    hits = target.count(a.frm)
    if not hits:
        die(f"{a.id}.{a.field} does not contain the --from text. The repair was written against a "
            f"reading this record does not carry; re-derive it rather than forcing the write")
    new = target.replace(a.frm, a.to)
    if a.index is not None:
        cur[a.index] = new
    else:
        n[a.field] = new
    save(f, n)
    print(f"OK {a.id}.{a.field} — {hits} occurrence(s) swapped, "
          f"{len(target)} -> {len(new)} chars")


def cmd_replace(a):
    """A list a lens refuted must be RETRACTABLE, or its correction lands beside it.

    REPLACE and not append, named in the verb so no call site can be read the other
    way — appending cannot retract a wrong clause, and a record graded against a
    clause its planner disowned is worse than one that grades nothing.

    Emptying is REFUSED: an empty acceptance array is exactly the state this verb
    exists to repair, so reaching it through the repair path is a defect.

    One `--value` per element, no separator character: a separator with no escape
    shreds any clause that legitimately contains it, silently, in a record that
    stays valid JSON. A PATH_SHAPED field is the exception and splits, because it
    must reach the record spelled exactly as `create` spells it.

    A context_blocks element goes through the shared block parser rather than being
    stored as given: a block whose anchor_state a repair could drop is a block the
    checker's fabrication rule can no longer judge, so the refusal that guards it
    must live on this path too, and it can only be the same one.

    A blank element among non-blank ones REFUSES the whole call rather than being
    skipped: a blank is a value a shell ate, the same hazard the backtick guard
    exists to catch, and storing the survivors writes a NARROWER scope than the
    author typed while reporting OK. The counts are named so the caller can see
    which element went missing.

    A blank comma PIECE inside a PATH_SHAPED element refuses on the same ground.
    A separator-only element is non-blank as a string and nothing as a scope, so
    only a count taken AS TYPED, before the split drops it, can see it go missing.
    """
    if a.field not in AMENDABLE:
        die(f"field {a.field!r} is not replaceable here (replaceable: {sorted(AMENDABLE)}). "
            f"Scalars use `set`; ordering edges use `block`/`unblock`")
    supplied = list(a.value or [])
    vals = [v for v in supplied if v.strip()]
    for v in vals:
        if BACKTICK_RUN.search(v):
            die("--value contains a backtick pair; a shell may already have eaten "
                "its contents. Use --value-file.")
    for path in (a.value_file or []):
        supplied.append(path)
        text = pathlib.Path(path).read_text(encoding="utf-8").rstrip("\n")
        if text.strip():
            vals.append(text)
    if len(vals) != len(supplied):
        die(f"`replace --field {a.field}` was handed {len(supplied)} element(s), "
            f"{len(vals)} usable — the rest are blank. Storing the usable ones would write "
            "a narrower scope than was typed; nothing was written. Re-issue the whole list")
    # A JSON array is the only route that survives BOTH hazards at once: a clause quoting code
    # carries backticks argv eats, and a context_block's `anchor_text` carries `=>` the spec
    # grammar mis-parses into an invented field. Both are the exact content these fields exist to
    # hold, so a writer that cannot carry them forces the record to state something weaker than
    # what was authored.
    if getattr(a, "values_json", None):
        if supplied:
            die("pass --value/--value-file OR --values-json, never both — two sources silently "
                "disagree and nothing would say which one the record carries")
        with open(a.values_json, encoding="utf-8") as fh:
            raw = json.load(fh)
        if not isinstance(raw, list):
            die(f"--values-json {a.values_json!r} must hold a JSON ARRAY")
        if a.field == "context_blocks":
            vals = []
            for block in raw:
                if not isinstance(block, dict):
                    die(f"context_blocks --values-json element is not an object: {block!r}")
                block = {k: str(v).strip() for k, v in block.items() if v not in (None, "")}
                _validate_block(block, a.values_json)
                vals.append(block)
        elif a.field == "seams":
            # A seam is an OBJECT carrying three refs, so the stringifying branch below could only
            # ever write a shape the validator rejects — a repair verb that can only produce an
            # invalid record is worse than no verb, because it reports OK.
            vals = []
            for seam in raw:
                if not isinstance(seam, dict):
                    die(f"seams --values-json element is not an object: {seam!r}")
                missing = [k for k in ("producer_ref", "consumer_ref", "wire_ref")
                           if not seam.get(k)]
                if missing:
                    die(f"seams --values-json element is missing {', '.join(missing)}: {seam!r}")
                vals.append({k: str(v).strip() for k, v in seam.items() if v not in (None, "")})
        else:
            vals = [v if isinstance(v, str) else json.dumps(v, ensure_ascii=False) for v in raw]
            vals = [v for v in vals if v.strip()]
            if len(vals) != len(raw):
                die(f"--values-json held {len(raw)} element(s), {len(vals)} usable — the rest are "
                    f"blank. Nothing was written; re-issue the whole list")
    # The string routes cannot express a three-ref object, so they would write a shape the
    # validator rejects while reporting OK. Refusing here names the route that works.
    if a.field == "seams" and not getattr(a, "values_json", None):
        die("`replace --field seams` needs --values-json: a seam is an object carrying "
            "producer_ref, consumer_ref and wire_ref, which --value cannot express")
    pieces = []
    if a.field in PATH_SHAPED and not getattr(a, "values_json", None):
        vals, pieces = _split(vals)
    elif a.field == "context_blocks" and not getattr(a, "values_json", None):
        vals = _parse_blocks(vals)
    if not vals:
        die(f"`replace --field {a.field}` needs at least one non-empty value — "
            "an empty list is the state this verb repairs, never one it may write")
    # EVERY comma piece must survive, THE TRAILING ONE INCLUDED. A trailing comma may be
    # a deliberate habit, but at this boundary it is indistinguishable from `--value "$a,$b"`
    # with $b eaten, and an unset LAST variable is the commonest shape of that accident — so
    # exempting it would exempt the very case the guard exists for. A rule the caller cannot
    # state in one sentence is a rule nobody applies. Refusing a deliberate trailing comma
    # costs one re-issue; accepting it costs a scope narrower than the author typed, reported
    # OK. Only PATH_SHAPED counts pieces: a comma in a clause or a validation step is PROSE
    # and stays one element, so counting there would shred the sentence it was measuring.
    # Only the SPLIT route can lose a piece to a shell. `--values-json` carries each element
    # whole, so `pieces` is legitimately empty there and comparing against it refuses a list that
    # was never split — measured on a 54-path scope the checker itself demanded.
    if a.field in PATH_SHAPED and not getattr(a, "values_json", None):
        _eaten(f"replace --field {a.field}", vals, pieces)
    f, n = load(pathlib.Path(a.dir), a.id)
    n[a.field] = vals
    save(f, n)


def _repo_root(p: pathlib.Path):
    """The worktree containing `p`, or None.

    Walks to a `.git` entry rather than assuming a fixed depth from this file: the skill is run
    from the worktree root and from sibling lanes, and a hardcoded parent count silently accepts
    a path in the wrong tree.
    """
    for d in [p, *p.parents]:
        if (d / ".git").exists():
            return d
    return None


def prose(inline, path, what):
    """Prose that reached us intact, or a hard failure saying which.

    WHY A FILE IS OFFERED AT ALL: an inline value arrives through a shell
    argument, and unescaped backticks there are COMMAND SUBSTITUTION. Bash
    executes them and splices stdout in with exit 0 and no diagnostic, so a
    record quoting code silently loses it and this writer reports OK, having
    faithfully stored what bash handed over. Measured. A file never traverses
    that layer.
    """
    if (inline is None) == (path is None):
        die(f"give exactly one of --{what} or --{what}-file")
    if path is not None:
        p = pathlib.Path(path).resolve()
        # The bytes land on the node, so the file is a TRANSPORT. Its source is still required
        # to be re-readable by whoever checks the record later: a scratchpad path is
        # session-local and gone by the next session, so a body whose only copy lived there can
        # never be compared against what landed.
        root = _repo_root(p)
        if root is None or "/tmp/" in p.as_posix():
            die(f"--{what}-file reads {p}, outside the repository. Write it somewhere inside "
                f"the repository and pass that path to --{what}-file, which reads the BYTES "
                f"onto the node — the file is a transport, not the record.")
        return p.read_text(encoding="utf-8").rstrip("\n")
    if BACKTICK_RUN.search(inline):
        die(f"--{what} contains a backtick pair; a shell may already have "
            f"eaten its contents. Use --{what}-file, which cannot be "
            f"substituted.")
    _refuse_pointer(inline, what)
    return inline


BACKTICK_RUN = re.compile(r"`[^`]*`")

# A single token carrying a slash, optionally `:line` or `:line-line`. No space is admitted, so
# anything with a verb in it is out by construction.
PATH_ONLY = re.compile(r"^[A-Za-z0-9_./~@+-]+/[A-Za-z0-9_./@+-]+(:\d+(-\d+)?)?$")


def _refuse_pointer(value: str, flag: str) -> None:
    """An evidence element is the FINDING, never the address of the finding.

    A path is a promise that a file exists. Measured over this tree: 495 elements were a bare
    path and 175 of those promises were already broken, 58 of them under a `complete` verdict —
    the node reads as graded and carries nothing, which is a §5 fails-closed violation that had
    already landed and that nothing reported. Content cannot dangle.

    NARROW BY CONSTRUCTION, because the false positive is the expensive direction: 1609 real
    entries quote a path inside a sentence and every one must still land. A newline or a fifth
    word clears the entry before the pattern is ever consulted, so only an entry that IS a path,
    or a short `label: path`, can reach the refusal.
    """
    t = value.strip()
    if "\n" in t or len(t.split()) > 4 or not PATH_ONLY.match(t.split(": ")[-1]):
        return
    die(f"--{flag} got {t!r}, which is a PATH, not a finding. Evidence is CONTENT ON THE NODE: "
        f"pass the text itself with --{flag}-file {t.split(': ')[-1]}, which reads the bytes and "
        f"stores them here. If the artifact is a raw capture too large to inline, inline the "
        f"VERDICT TEXT and name the capture inside a sentence that also gives its sha256 and "
        f"byte count — a sentence is content and survives the file; a bare path is an address, "
        f"and 35% of the addresses in this tree point at nothing.")


def _comment_body(a) -> str:
    """The body, from exactly one of three routes.

    STDIN IS EXEMPT FROM THE BACKTICK REFUSAL, and that is the whole reason it exists. The refusal
    guards an ARGV value, where an unescaped backtick is command substitution a shell already ran
    before this process started. A pipe traverses no shell word-splitting, so the bytes arrive as
    written and refusing them would forbid the one route that cannot be eaten — which is why 13 call
    sites were writing a file whose only purpose was carrying text past that guard.
    """
    routes = [a.body is not None, a.body_file is not None, getattr(a, "body_stdin", False)]
    if sum(routes) != 1:
        die("give exactly one of --body, --body-file or --body-stdin")
    if getattr(a, "body_stdin", False):
        piped = sys.stdin.read().rstrip("\n")
        if not piped.strip():
            die("--body-stdin read nothing. A comment that reached this writer empty is a FAILED "
                "run, never a silent append: re-issue it with the text on stdin.")
        return piped
    return prose(a.body, a.body_file, "body")


def cmd_comment(a):
    f, n = load(pathlib.Path(a.dir), a.id)
    entry = {"ts": a.ts, "author": a.author, "body": _comment_body(a)}
    # Absent rather than null when unused: a key present on every comment makes every existing
    # record disagree with every new one, and `escalate: false` reads as a decision nobody made.
    if getattr(a, "receiver", None):
        entry["receiver"] = a.receiver
    if getattr(a, "escalate", False):
        entry["escalate"] = True
    n.setdefault("comments", []).append(entry)
    save(f, n)


def _refuse_close_over_unrun_twin(d: pathlib.Path, nid: str, n: dict, status: str) -> None:
    """A target may not reach `complete` while a lens that grades it has not run.

    `check_nodes.py` already reports this, but it reports it AFTERWARDS, and `complete` is
    terminal — by the time the checker is read the node is frozen with one lens instead of two.
    Refusing at the write is the only point where the answer is still repairable.

    Measured twice in one session: a target closed on its proof twin alone while the
    falsification twin sat pending, once immediately after the orchestrator had named the defect.
    Knowing the rule is plainly not what enforces it.
    """
    if status != "complete" or str(n.get("kind", "")).startswith("qa"):
        return
    unrun = []
    for f in sorted(d.glob("*.json")):
        try:
            t = json.loads(f.read_text())
        except json.JSONDecodeError:
            # A record that cannot be read cannot be cleared, and closing over it would be
            # exactly the silent pass this guard exists to refuse.
            die(f"{f.name} is not valid JSON — cannot prove {nid} is fully graded")
        if t.get("target_id") != nid or not str(t.get("kind", "")).startswith("qa"):
            continue
        if not (t.get("outcome") or {}).get("verdict"):
            unrun.append(t.get("id"))
    if unrun:
        die(f"{nid} cannot close: its lens {sorted(unrun)} has no verdict. `complete` is "
            f"terminal, so closing now freezes this node with one lens instead of two (DL-213). "
            f"Run the lens, or supersede the twin with `rerun` if it is dead.")


def _load_kind(d: pathlib.Path, nid: str) -> str:
    p = d / f"{nid}.json"
    if not p.exists():
        return ""
    try:
        return json.loads(p.read_text()).get("kind") or ""
    except json.JSONDecodeError:
        return ""


def _refuse_terminal_with_live_dependents(d: pathlib.Path, nid: str, status: str) -> None:
    """`failed` is terminal, so a live node still blocked_by this one can NEVER start.

    `rerun` handles the twin case by minting a successor and re-pointing dependents. A DROPLET
    superseded by differently-named successors has no such verb, so the re-point is manual — and
    a manual re-point is done from memory, which is how one dependent gets missed while its
    siblings are moved.

    Measured 2026-09-08: DG-2 was retired as superseded, DG-5 and DG-6 were re-pointed onto the
    successors, and DG-3 was not. It sat permanently unstartable and nothing said so until the
    whole tree was swept. The `blocked` status is a fine holding state; only TERMINAL failure
    strands a dependent.
    """
    if status != "failed":
        return
    # A QA TWIN IS EXEMPT, and the exemption is the whole reason `rerun` exists: refuting is
    # `failed` FIRST and re-pointing SECOND, so a guard applied here would forbid step one of
    # the sanctioned sequence. `rerun` moves every dependent onto the replacement itself.
    # Only a DROPLET has no such verb, which is where the manual re-point gets missed.
    if str(_load_kind(d, nid)).startswith("qa"):
        return
    stranded = []
    for f in sorted(d.glob("*.json")):
        try:
            t = json.loads(f.read_text())
        except json.JSONDecodeError:
            die(f"{f.name} is not valid JSON — cannot prove {nid} strands nobody")
        if t.get("status") in ("complete", "failed"):
            continue
        if nid in (t.get("blocked_by") or []):
            stranded.append(t.get("id"))
    if stranded:
        die(f"{nid} cannot go `failed`: {sorted(stranded)} are still blocked_by it and `failed` "
            f"is terminal, so they could never start. Re-point them onto the successor first "
            f"(`node.py unblock <dep> --on {nid}` then `node.py block <dep> --on <successor>`), "
            f"or use `rerun` if this is a QA twin.")


def cmd_outcome(a):
    f, n = load(pathlib.Path(a.dir), a.id)
    if n.get("outcome"):
        die(f"{a.id} already has an outcome — outcomes are written once")
    cur = n.get("status")
    if a.status not in LEGAL_NEXT.get(cur, set()) and a.status != cur:
        die(f"illegal transition {cur} -> {a.status}")
    if str(n.get("kind", "")).startswith("qa") and a.status == "complete" \
            and a.verdict.strip().lower() not in SEALING:
        die("refuting verdict cannot be `complete` — use --status failed (DL-212)")
    _refuse_close_over_unrun_twin(pathlib.Path(a.dir), a.id, n, a.status)
    _refuse_terminal_with_live_dependents(pathlib.Path(a.dir), a.id, a.status)
    evidence = list(a.evidence or [])
    for item in evidence:
        if BACKTICK_RUN.search(item):
            die("--evidence contains a backtick pair; a shell may already "
                "have eaten its contents. Use --evidence-file or --evidence-stdin.")
        _refuse_pointer(item, "evidence")
    for path in (a.evidence_file or []):
        evidence.append(
            pathlib.Path(path).read_text(encoding="utf-8").rstrip("\n"))
    # STDIN so the GRADING AGENT lands its own verdict. A lens holds no file-write tool and
    # its verdict is full of backticked `file:line`, so the inline route eats them and the
    # file route needs a file it cannot create — between them they force a human relay, and
    # a relay is where a finding gets summarized into something its author did not say.
    # A pipe traverses no shell word-splitting, so the bytes arrive as written.
    if getattr(a, "evidence_stdin", False):
        piped = sys.stdin.read().rstrip("\n")
        if not piped.strip():
            die("--evidence-stdin read nothing. A verdict that reached this writer empty is "
                "a FAILED run, never a silent pass: re-run the lens and pipe its text.")
        # The same field reached by a third route, so the same refusal. A route left open
        # re-creates the defect the other two now refuse.
        _refuse_pointer(piped, "evidence-stdin")
        evidence.append(piped)
    n["outcome"] = {"verdict": a.verdict, "evidence": evidence, "ts": a.ts}
    n["status"] = a.status
    save(f, n)


def cmd_show(a):
    """Read a record WITHOUT reading its file — the only read path agents need.

    WHY A READ VERB EXISTS AT ALL: a lens must see the contract it grades and the findings
    already recorded against it, and without this it reaches for `jq` or reads the whole
    file. A record carrying a long comment archive then costs the lens most of its context
    before it has looked at one byte of source, and what it does read arrives shaped by
    whatever query it improvised. Both failures are invisible in the verdict.

    COMMENTS ARE TAIL-FIRST AND BOUNDED, because the useful ones are the recent ones and an
    unbounded dump is the context bloat this verb exists to stop. `--comments 0` omits them.
    """
    _, n = load(pathlib.Path(a.dir), a.id)
    fields = a.fields.split(",") if a.fields else [
        "id", "kind", "structural_type", "status", "parent", "blocked_by", "title",
        "objective", "acceptance", "validation_plan", "paths", "crates", "unknowns",
        "seams", "context_blocks", "sizing", "outcome", "superseded_by"]
    out = {k: n[k] for k in fields if k in n}
    comments = n.get("comments") or []
    if a.comments:
        out["comments"] = comments[-a.comments:]
    out["comments_total"] = len(comments)
    print(json.dumps(out, indent=2, ensure_ascii=False))


def cmd_prune(a):
    """Retire the children a refuting lens FAULTED, and only those.

    A refuted planner usually leaves real work standing beside the wrong work. Killing the
    whole subtree throws away contracts the lens never faulted and makes the next planner
    start from nothing; keeping all of it leaves the tree advertising work that must not
    happen, which is worse than clutter — a builder can be dispatched at it.

    So the caller names the ids, and every id must be traceable to the refutation: this verb
    REQUIRES the twin whose verdict justifies the retirement, refuses a twin that did not
    refute, and writes that twin's id into each child it retires. A retirement nobody can
    trace back to a finding is indistinguishable from losing work by accident.
    """
    d = pathlib.Path(a.dir)
    _, twin = load(d, a.by_twin)
    if not str(twin.get("kind", "")).startswith("qa"):
        die(f"--by-twin {a.by_twin} is kind {twin.get('kind')!r}, not a QA lens. Only a lens "
            f"verdict justifies retiring planned work.")
    verdict = ((twin.get("outcome") or {}).get("verdict") or "").strip().lower()
    if verdict in SEALING or not verdict:
        die(f"--by-twin {a.by_twin} carries verdict {verdict!r}. Pruning is justified by a "
            f"REFUTATION; a passing or ungraded lens retires nothing.")
    # PLAN-QA ONLY. A build-QA refutation means an agent RAN and its work needs FIXING, and the
    # record of what it did is the only account of that attempt: the diff it justified, the
    # tests it ran, the findings against it. Retiring on a build-QA verdict would delete the
    # history of work that happened, which is not cleanup — it is losing the thing a repair
    # round needs to read. Only a PLAN that was refuted before anything ran may be pruned.
    phase = (twin.get("qa_phase") or "").strip().lower()
    if phase != "plan" and "-plan-qa-" not in a.by_twin:
        die(f"--by-twin {a.by_twin} is a {phase or 'build'}-phase lens. PRUNING IS PLAN-QA ONLY: "
            f"a build-QA refutation means an agent ran and its work needs repair, and its record "
            f"is the only account of that attempt. Repair it, supersede it, or discharge it — "
            f"never prune it.")
    # A faulted child never travels alone: `create` mints its QA PAIR, and those twins
    # `blocked_by` it. Retiring the child alone is refused by the live-dependents guard, and
    # retiring it while they stand leaves two graded-looking nodes pointing at retired work —
    # the clutter that makes a tree advertise effort nobody should spend. So the UNIT of
    # pruning is the child PLUS its own twins.
    doomed = {}
    for nid in a.ids:
        f, n = load(d, nid)
        if n.get("parent") != a.parent:
            die(f"{nid} has parent {n.get('parent')!r}, not {a.parent!r}. This verb prunes a "
                f"named planner's own children so a wrong id cannot reach across the tree.")
        if n.get("status") in ("complete", "failed"):
            die(f"{nid} is already {n.get('status')!r} — terminal, so pruning it would rewrite "
                f"history rather than retire live work.")
        # NOTHING MAY HAVE FIRED. `pending` plus no outcome is the whole test: the moment an
        # agent starts, the node is the record of an attempt, and an attempt is repaired or
        # superseded, never deleted. `in_progress` is a running agent whose output would be
        # orphaned mid-flight.
        if n.get("status") != "pending" or n.get("outcome"):
            die(f"{nid} is {n.get('status')!r}"
                f"{' with an outcome' if n.get('outcome') else ''} — an agent has FIRED on it. "
                f"Pruning deletes only work that never started; a started node is repaired, "
                f"superseded or discharged so its attempt stays readable.")
        doomed[nid] = (f, n)
        # DESCEND. A faulted child may itself be a SUB-PLANNER that decomposed before its
        # parent was refuted, so the wrong plan can have grandchildren and their QA pairs
        # hanging off it. Taking only the named child leaves those attached to a retired
        # parent: live-looking work nobody owns, which still blocks the seal and still reads
        # as effort someone must spend. The unit is the SUBTREE.
        frontier = [nid]
        while frontier:
            cur = frontier.pop()
            for p in sorted(d.glob("*.json")):
                t = json.loads(p.read_text(encoding="utf-8"))
                if t.get("parent") != cur or t.get("id") in doomed:
                    continue
                if t.get("status") != "pending" or t.get("outcome"):
                    die(f"{t.get('id')}, a descendant of {nid}, is {t.get('status')!r}"
                        f"{' with an outcome' if t.get('outcome') else ''} — an agent has FIRED "
                        f"inside this subtree. Prune retires only work that never started; "
                        f"repair or supersede instead so that attempt stays readable.")
                doomed[t["id"]] = (p, t)
                frontier.append(t["id"])
        # Every doomed node's OWN QA pair goes with it, at every depth. A pair left behind
        # targets a retired node: it can never be graded, and it still blocks the seal — the
        # orphan this verb exists to prevent.
        for target_id in list(doomed):
            for p in sorted(d.glob("*.json")):
                t = json.loads(p.read_text(encoding="utf-8"))
                if t.get("target_id") != target_id or t.get("id") in doomed:
                    continue
                # A twin that RAN is evidence about that node, and evidence outlives the plan
                # it graded. Its presence also proves the node was worked, so the node itself
                # should already have been refused — this is the second lock on one door.
                if t.get("outcome") or t.get("status") != "pending":
                    die(f"{target_id}'s lens {t.get('id')} is {t.get('status')!r}"
                        f"{' and carries a verdict' if t.get('outcome') else ''}. A graded or "
                        f"running lens is the record of work done; prune retires only pairs "
                        f"whose agents never fired.")
                doomed[t["id"]] = (p, t)
    # Anything OUTSIDE the doomed set that waits on a doomed node would be stranded behind a
    # terminal blocker, so the edge is cut here and the cut is recorded. The seal is the usual
    # holder: it blocks on every twin, including the twins of work now being retired.
    released = []
    for p in sorted(d.glob("*.json")):
        t = json.loads(p.read_text(encoding="utf-8"))
        if t.get("id") in doomed:
            continue
        edges = [b for b in (t.get("blocked_by") or []) if b in doomed]
        if not edges:
            continue
        t["blocked_by"] = [b for b in t["blocked_by"] if b not in doomed]
        t.setdefault("comments", []).append({
            "ts": a.ts, "author": "cascade-prune",
            "body": f"Released from {', '.join(sorted(edges))}: that work was RETIRED as faulted "
                    f"under {a.by_twin}'s refutation of {a.parent}. A terminal blocker can never "
                    f"start, so leaving the edge would strand this node forever."})
        save(p, t)
        released.append(t["id"])
    retired = []
    for nid, (f, n) in doomed.items():
        n["status"] = "failed"
        n.setdefault("comments", []).append({
            "ts": a.ts, "author": "cascade-prune",
            "body": f"RETIRED as faulted work. {a.by_twin} refuted {a.parent}, and this node "
                    f"belongs to a child the verdict named as wrong. Siblings the verdict did "
                    f"NOT fault stay live so the replacement planner does not restart from "
                    f"nothing. Reason recorded by the orchestrator: {a.reason}"})
        save(f, n)
        retired.append(nid)
    print(f"retired {len(retired)} node(s) of {a.parent} — the faulted children and their own "
          f"QA pairs: {', '.join(sorted(retired))}")
    if released:
        print(f"released {len(released)} node(s) that waited on them: {', '.join(sorted(released))}")
    print(f"justified by {a.by_twin} (verdict {verdict}); every sibling it did not fault is "
          f"untouched and still available to the replacement planner")


def _size_smells(a) -> list:
    """Sizes worth a second look -> human-readable strings.

    Kept as thresholds because a number is where scrutiny is cheapest to trigger, and kept
    OUT of the exit path because measurement that vetoes stops being measurement.
    """
    out = []
    if a.prod_symbols >= 3:
        out.append(f"prod_symbols {a.prod_symbols}")
    if a.prod_loc > 60:
        out.append(f"prod_loc {a.prod_loc}")
    if a.prod_files > 3:
        out.append(f"prod_files {a.prod_files}")
    return out


def cmd_sizing(a):
    """Record a RE-DERIVED size beside the planner's, never over it.

    DL-152 makes the planner author the size and QA re-derive it. Overwriting
    would erase the disagreement, and the disagreement is the signal: measured
    repeatedly, a node recorded 3 production symbols and shipped 4. Appending
    keeps both numbers visible so drift is detectable rather than silently
    corrected.
    """
    f, n = load(pathlib.Path(a.dir), a.id)
    claimed = n.get("sizing") or {}
    derived = {"prod_symbols": a.prod_symbols, "prod_loc": a.prod_loc,
               "test_loc": a.test_loc, "prod_files": a.prod_files}
    drift = {k: (claimed.get(k), v) for k, v in derived.items() if claimed.get(k) != v}
    n.setdefault("sizing_rederived", []).append(
        {"ts": a.ts, "by": a.by, "basis": prose(a.why, a.why_file, "why"),
         "derived": derived,
         "drift": {k: {"recorded": c, "measured": m} for k, (c, m) in drift.items()}})
    # A REPLAN re-authors the contract, so the planner's number IS the canonical one and leaving
    # the superseded figure in `sizing` hands the builder a contract nobody now stands behind.
    # Ordinary QA re-derivation still only appends: erasing the disagreement erases the signal.
    if a.canonical:
        n["sizing"] = derived
    save(f, n)
    for k, (c, m) in sorted(drift.items()):
        print(f"DRIFT {k}: recorded {c} -> measured {m}")
    # A count is TELEMETRY: it never decides whether the droplet splits. What a large number buys
    # is SCRUTINY — the planner owes an explicit single oracle and a QA lens attacks whether one
    # observable really serves the whole acceptance array. Splitting to satisfy an arithmetic
    # threshold produced a half that could not build and a half that could not fail, which is why
    # the thresholds survive here only as a place to look.
    for s in _size_smells(a):
        print(f"SIZE-SMELL {s} — not a refusal. NAME THE SINGLE ORACLE explicitly; "
              f"plan-QA attacks whether one falsifier covers every acceptance clause")


def cmd_retwin(a):
    """Fill a QA twin's DERIVED identity fields from its own id and its target's record.

    `target_id`, `qa_phase`, `lens` and `parent` are not judgement calls — the id fixes the first
    three and the target fixes the fourth (a twin is its target's SIBLING). A twin minted through
    the wrong tool lands without them and every rule that pairs a twin to its target goes blind,
    while the record still reads as a real lens.

    TAKES NO VALUES ON PURPOSE. Every field is COMPUTED, so there is nothing here to supply
    wrongly — which is the whole reason this is a separate verb rather than four more entries in
    SETTABLE. It only ever writes a field that is MISSING or already correct; a twin whose stored
    value DISAGREES with its id is a different fault and is refused rather than overwritten.
    """
    d = pathlib.Path(a.dir)
    f, n = load(d, a.id)
    if n.get("kind") not in ("qa-proof", "qa-falsification"):
        die(f"{a.id} is kind {n.get('kind')!r}, not a QA lens — `retwin` repairs a twin's derived "
            f"identity, and a non-lens has none. Repair `kind` first if the id names a lens")
    m = LENS_ID.search(a.id)
    if not m:
        die(f"{a.id} does not name a lens — the id must end '-qa-proof' or '-qa-falsification', "
            f"optionally '-rN'. Nothing here can be derived from an id that does not say what it is")
    base = ROUND.sub("", a.id)
    for suffix in ("-plan-qa-proof", "-plan-qa-falsification",
                   "-build-qa-proof", "-build-qa-falsification"):
        if base.endswith(suffix):
            target, phase = base[: -len(suffix)], suffix.split("-")[1]
            break
    else:
        die(f"{a.id} does not carry a '-plan-qa-*' or '-build-qa-*' suffix, so its target and "
            f"phase are not derivable")
    if not (d / f"{target}.json").exists() and not _is_root(d, target):
        die(f"{a.id} derives target {target!r}, which has no record — a twin pointing at nothing "
            f"grades nothing")
    tgt = load(d, target)[1] if (d / f"{target}.json").exists() else {}
    want = {"target_id": target, "qa_phase": phase,
            "lens": "proof" if n["kind"] == "qa-proof" else "falsification",
            "parent": tgt.get("parent")}
    conflicts = {k: (n.get(k), v) for k, v in want.items()
                 if n.get(k) not in (None, "", v)}
    if conflicts:
        die(f"{a.id} stores values that DISAGREE with what its id derives: "
            + "; ".join(f"{k} is {have!r}, id says {vant!r}" for k, (have, vant) in conflicts.items())
            + ". A disagreement is a different fault from a missing field and is not overwritten "
              "here — decide which is right, then supersede or re-mint")
    filled = [k for k, v in want.items() if n.get(k) in (None, "") and v is not None]
    for k in filled:
        n[k] = want[k]
    save(f, n)
    print(f"OK {a.id}: filled {filled or 'nothing — already complete'}")


def cmd_block(a):
    """Add ONE ordering edge, and refuse when it is already there.

    A duplicate blocker is BORN HERE. The validator collapses blockers to a set so an
    existing one no longer reports a false cycle, but tolerating a malformed record on
    read is not the same as declining to mint it.

    A silent collapse is the wrong remedy: the caller that wrote one edge twice holds a
    wrong model of the graph, and absorbing it teaches that caller nothing, so a bulk
    re-add keeps aiming at edges it thinks are missing. Refusing says which pair is
    already ordered.
    """
    d = pathlib.Path(a.dir)
    f, n = load(d, a.id)
    if not (d / f"{a.on}.json").exists() and not _is_root(d, a.on):
        die(f"blocker {a.on!r} does not exist — dangling blocked_by is a validation error")
    if a.on == a.id:
        die("a node cannot block itself")
    blockers = n.setdefault("blocked_by", [])
    if a.on in blockers:
        die(f"{a.id} is already blocked_by {a.on!r} — an existing edge is refused, never "
            f"silently collapsed. Current blocked_by: {blockers}")
    loop = _blocker_path(d, a.on, a.id)
    if loop:
        die(f"{a.id} blocked_by {a.on!r} closes a CYCLE: {' -> '.join([a.id] + loop)}. A node "
            f"on a blocker loop can never start, and check_nodes only reports it after the "
            f"write. Nothing was written; cut the loop elsewhere or order the pair the other way")
    blockers.append(a.on)
    save(f, n)


def _blocker_path(d: pathlib.Path, start: str, goal: str):
    """-> the blocked_by chain from <start> to <goal>, both inclusive, or None.

    An edge `goal blocked_by start` closes a cycle exactly when <goal> is already reachable from
    <start> along blocked_by. Asking only about the NEW edge, rather than draining the whole
    graph as check_nodes does, keeps a tree that already holds an unrelated loop repairable —
    a whole-graph drain would refuse every edge in it, including the ones that cut the loop.
    Blockers collapse to a set for the same reason the checker's drain does: a duplicate edge
    changes no reachability.
    """
    graph = {nid: {b for b in (n.get("blocked_by") or []) if isinstance(b, str)}
             for nid, (_f, n) in _records(d).items()}
    prev, stack = {start: None}, [start]
    while stack:
        cur = stack.pop()
        if cur == goal:
            path = []
            while cur is not None:
                path.append(cur)
                cur = prev[cur]
            return path[::-1]
        for nxt in sorted(graph.get(cur, ())):
            if nxt not in prev:
                prev[nxt] = cur
                stack.append(nxt)
    return None


def cmd_unblock(a):
    """Drop ONE ordering edge, and refuse when it was never there.

    A blocker that cannot be retracted makes the ordering graph append-only, and an
    append-only DAG has no legal move out of a cycle: the plan-QA twins that must shed
    their blockers to admit a seal are exactly the nodes on it.

    Absence is a REFUSAL, never a no-op — a mistyped id would otherwise report OK while
    the edge it was aimed at survives.
    """
    f, n = load(pathlib.Path(a.dir), a.id)
    blockers = n.get("blocked_by") or []
    if a.on not in blockers:
        die(f"{a.id} is not blocked_by {a.on!r} — nothing to remove. "
            f"Current blocked_by: {blockers}")
    n["blocked_by"] = [b for b in blockers if b != a.on]
    save(f, n)


ROUND = re.compile(r"-r(\d+)$")
LENS_ID = re.compile(r"-qa-(proof|falsification)(?:-r\d+)?$")

# The cap is MECHANICAL because advisory did not hold: a quarter of the chains ran past it and
# the longest reached twelve. A third round is not more grading — it is the same lens re-reading
# a contract that keeps failing, which is a defect in the docs, the checker or the brief rather
# than in the plan under it. NO OVERRIDE FLAG EXISTS: the exit is a different verb (supersede or
# re-cut), so a flag would only restore the advisory rule one keystroke away, and an override
# recorded in the very node it mints is audited by whoever already chose to bypass it.
MAX_ROUND = 2

# The lens instructions half of a twin's graded contract. regen_twins.py IMPORTS these rather
# than holding its own: two copies are two contracts, and a twin refreshed in bulk would grade
# a different plan from one minted by `rerun` with nothing reporting the split. Importing a
# constant is not a write, so regen_twins.py still reaches the RECORD only through this
# module's verbs.
# DL-316's bar is spelled out in BOTH preambles rather than shared through a name, because a guard
# test requires each to be a plain constant — and because the defect it closes was exactly a
# constraint that reached one lens of a pair and not the other.
_SUBSTANCE = ("DL-316 — ONLY SUBSTANCE BLOCKS. A BLOCKING must name a defect that would make the "
              "CODE wrong, an acceptance no test can fail, a falsifier that cannot discriminate, "
              "or a claim the codebase does not support. A gap in the RECORD'S OWN SHAPE — absent "
              "or wrong sizing, empty unknowns, a wrong flag, a missing anchor — is MAJOR: report "
              "it, it is owed, but it does NOT hold the seal. What a record SAYS about itself "
              "(rationale, bookkeeping, ledger prose) is MAJOR; only a false claim an ORACLE "
              "DEPENDS ON can block. "
              "DL-237 — A PLAN LENS BLOCKS ONLY ON A DEFECT THE PLAN CAUSES, and only within five "
              "questions: anchors resolve; sizing is honest against real bytes; acceptance is "
              "falsifiable; ordering is sound and acyclic; composition covers the parent's "
              "acceptance. Anything else is MAJOR at most. "
              "WHEN THE ORACLE TARGETS CODE THAT DOES NOT EXIST YET (its test selects 0, or the "
              "symbol is new), 'a builder could write a conformant but wrong implementation' is "
              "MAJOR and becomes a mandatory build-QA falsifier — never BLOCKING: build-QA owns that "
              "class, against real code. "
              "A same-seam check that can only refuse is a GUARD and owes no falsifier of its own; "
              "if you believe it needs one, report SPLIT, not BLOCKING. "
              "A domain with no total executable form ends at ONE named recogniser plus a stated "
              "residual (methodology 2.9b); do not block on the residual. ")
# THE CLOSING QUESTION IS THE PHASE. A plan lens grades a contract nobody has executed; a build
# lens grades code that exists. Handing the build lens the hypothetical re-grades the plan and
# leaves the diff ungraded, which is the whole defect this split exists to close.
_ASK_PLAN = ("Ask: if this were left exactly as it is and a builder ran, would the resulting code "
             "be wrong, or would the test grading it be unable to fail? Yes is BLOCKING; no is "
             "MAJOR.")
_ASK_BUILD = ("Ask: is the code that EXISTS wrong, did planned work not land, or is the suite "
              "that grades it unable to fail? Yes is BLOCKING; no is MAJOR.")

_PROOF_HEAD = ("Re-derive the target's claims against real bytes. Every cited path, symbol and "
               "line must resolve; every acceptance clause must be traceable to something that "
               "actually runs. Line numbers in the record are HINTS to re-derive, never facts. "
               "Use rg -n, never rg -r — the latter consumes the next token as a REPLACEMENT "
               "string and has produced three false findings. "
               "ALTERNATIVE HYPOTHESIS CHECK, and your verdict is INCOMPLETE without it: before "
               "returning SUPPORTED, state what evidence would exist if the OPPOSITE conclusion "
               "were true — what you searched for, what you found with file:line, and whether "
               "that REFUTES or SUPPORTS. A search that finds nothing is a real answer; an "
               "absent section is not. ")
_FALS_HEAD = ("Attack to REFUTE. Hunt: an acceptance clause no test can fail; a vacuous shape "
              "(declared-value readback, substring containment, or an expectation derived from "
              "the value under test); a prescribed mutation that never reaches the assertion it "
              "grades; a clause describing an outcome no test can observe; a fabricated path or "
              "symbol; acceptance clauses no SINGLE observable serves, which is two droplets "
              "wearing one id; acceptance an INERT change satisfies; a droplet that cannot build "
              "and lint clean alone; a crate whose acceptance names an unreachable surface. "
              "Re-derive the measured counts and REPORT them, but never refute on a count alone. ")

PROOF = _PROOF_HEAD + _SUBSTANCE + _ASK_PLAN
FALS = _FALS_HEAD + _SUBSTANCE + _ASK_PLAN

# WHAT A BUILD LENS OWES BEYOND ITS PLAN COUNTERPART, and it is the whole job: the builder has
# already claimed green, and a lens that only re-reads the record grades the claim with the claim.
BUILD_COMMON = (
    "THE BUILDER'S GREEN IS A CLAIM, NEVER EVIDENCE. Three things, in this order, and the third "
    "is not optional. (1) READ `git diff` for this droplet's `paths` and reconcile every hunk "
    "against what the record PLANNED: work that was planned and is absent did not happen, and "
    "work outside the declared scope is unplanned work nobody graded. (2) Hunt what planning and "
    "plan-QA MISSED — you are reading real code they only described. (3) RUN the validation_plan "
    "verbatim, plus `cargo fmt --check`, clippy, AND THE FULL `cargo nextest run -p <crate> "
    "--all-features` over every touched crate — a new module can break an existing crate-wide test "
    "the focused command never selects — and PASTE the output you watched. A green you did not "
    "watch is not evidence. Only when all three hold do you "
    "return SUPPORTED. "
)
BUILD_PROOF = BUILD_COMMON + _PROOF_HEAD + _SUBSTANCE + _ASK_BUILD
BUILD_FALS = BUILD_COMMON + _FALS_HEAD + _SUBSTANCE + _ASK_BUILD
LENS_PREAMBLE = {"qa-proof": PROOF, "qa-falsification": FALS}
BUILD_PREAMBLE = {"qa-proof": BUILD_PROOF, "qa-falsification": BUILD_FALS}
# DERIVED, never listed twice: a kind this writer accepts as a lens but cannot build a contract
# for would mint a twin with no brief.
QA_KINDS = set(LENS_PREAMBLE)


def twin_contract(kind: str, target: dict, phase: str = "plan") -> tuple:
    """The objective and acceptance a QA twin of <kind> MUST carry for <target> AS IT STANDS.

    A twin authored at mint time and never refreshed grades the plan as it was, not as it is:
    everything a repair MINTED is invisible to the brief that exists to grade it. The target's
    record is the single source, so a brief cannot disagree with the work it grades.
    """
    if kind not in LENS_PREAMBLE:
        die(f"kind {kind!r} is not a QA lens {sorted(LENS_PREAMBLE)} — there is no contract "
            f"to derive")
    obj = target.get("objective")
    if not obj:
        die(f"target {target.get('id')!r} carries no objective — a lens's brief is derived "
            f"from it, and a twin minted without one grades nothing")
    acc = target.get("acceptance") or ["(target declared none - that is itself a finding)"]
    table = BUILD_PREAMBLE if phase == "build" else LENS_PREAMBLE
    return f"{table[kind]} TARGET OBJECTIVE: {obj}", list(acc)


def _records(d: pathlib.Path) -> dict:
    """Every record in <dir> as id -> (file, node).

    A whole-tree read is the point: the re-point below has to reach nodes the caller
    never names, and those are exactly the ones a human forgets.
    """
    out = {}
    for f in sorted(d.glob("*.json")):
        # Not a record: the supervisor's `.supervise-status.json` lives here so a human can watch a
        # live run, and a dot-prefixed name is the convention that keeps it out of the tree.
        if f.name.startswith("."):
            continue
        try:
            n = json.loads(f.read_text())
        except json.JSONDecodeError as e:
            die(f"{f.name} is not valid JSON ({e}) — a tree that cannot be read whole "
                f"cannot be re-pointed whole")
        nid = n.get("id")
        if not nid:
            die(f"{f.name} carries no id — a tree that cannot be keyed cannot be re-pointed")
        if nid in out:
            die(f"id {nid!r} is in both {out[nid][0].name} and {f.name}")
        out[nid] = (f, n)
    return out


def _refuse_planning_down_before_green(d: pathlib.Path, parent: str, kind: str) -> None:
    """A SUB-PLANNER may not decompose until the planner above it is green at plan-QA.

    THE GATE THIS ENFORCES is methodology §3 step 1: both lenses pass before that node's child
    planners run. Unenforced, a sub-planner builds a subtree under a contract still being graded,
    and a refutation then lands on work minted against a contract nobody stands behind.

    THE GATE IS ON RECURSION, NOT ON OUTPUT. A planner's own children — droplets AND sub-planner
    records — ARE its decomposition, the thing its plan-QA grades, so they are minted freely.
    Refusing sub-planner records until the grade deadlocks: the lenses grade a decomposition that
    cannot exist, refute it for missing owners, and cap. Measured on six cascade roots at once.
    What waits for the grade is a sub-planner gaining children of its own.

    SATISFIED means both twins of the CURRENT round passed, or a terminal refutation was
    discharged — that verb exists precisely because a repaired finding must be able to satisfy
    a gate it once held shut.
    """
    if kind.startswith("qa") or not parent:
        return
    def rec_file(nid):
        return d / f"{'cascade' if (d / 'cascade.json').exists() and _is_root(d, nid) else nid}.json"

    pf = rec_file(parent)
    if not pf.exists():
        return  # the missing-parent refusal belongs to _check_parent, which says it better
    sub = json.loads(pf.read_text(encoding="utf-8"))
    grand = sub.get("parent")
    gf = rec_file(grand) if grand else None
    if sub.get("kind") != "plan" or not gf or not gf.exists():
        return
    g = json.loads(gf.read_text(encoding="utf-8"))
    if g.get("kind") != "plan" or g.get("status") == "complete" or g.get("superseded_by"):
        return
    parent = grand
    rounds = {}
    for lens in ("proof", "falsification"):
        best, best_n = None, -1
        for p in d.glob(f"{parent}-plan-qa-{lens}*.json"):
            m = re.search(r"-r(\d+)\.json$", p.name)
            n = int(m.group(1)) if m else 1
            if n > best_n:
                best, best_n = p, n
        rounds[lens] = best
    for lens, p in rounds.items():
        if p is None:
            die(f"{parent} has no plan-QA {lens} lens, so its contract is ungraded and it may "
                f"not plan down another level yet (methodology §3 step 1). Mint the pair, run "
                f"both, and decompose once they pass.")
        t = json.loads(p.read_text(encoding="utf-8"))
        verdict = ((t.get("outcome") or {}).get("verdict") or "").strip().lower()
        if t.get("discharged"):
            continue
        if t.get("status") != "complete" or verdict not in SEALING:
            die(f"{parent}'s {lens} lens {t.get('id')} is {t.get('status')!r}"
                f"{f' / {verdict}' if verdict else ' and ungraded'} — A SUB-PLANNER MAY NOT DECOMPOSE "
                f"BEFORE THE LEVEL ABOVE IT IS GREEN (methodology §3 step 1). Children minted now "
                f"would hang off a contract that may be refuted. Wait for {parent}'s grade, or "
                f"repair and rerun its lens first. {parent}'s own children, sub-planner records "
                f"included, are not gated — they are the decomposition its lenses grade.")


def cmd_discharge(a):
    """Record that a TERMINAL refuted lens's finding has been repaired, so a seal may count it.

    THE DEAD END THIS EXISTS FOR. A lens refutes at round two, the DL-237 cap fires, and the
    finding is then FIXED. `rerun` refuses — no third round. `supersede` refuses — QA lenses are
    superseded by rerun, not onto a successor. Re-cutting the target is what DL-292 offers, but a
    re-cut whose acceptance differs only by the repaired clause is the rename-through-the-back-door
    DL-292 itself forbids. So a repaired refutation stayed permanently terminal and its seal could
    never open honestly. Measured three times before this verb existed; the orchestrator lifted one
    seal over an unmet blocker instead, which is the DL-313 breach.

    WHAT IT IS NOT. Not a way to disagree with a lens, and not available before the cap: while a
    round remains, `rerun` is the answer, because a fresh grade beats an assertion that the fix
    worked. The refutation stays on disk at `failed` — the record of what was found is why the
    repair exists.

    THE RESIDUAL IS MANDATORY because it is the honest part: nothing has re-graded the tree since
    the repair, and a discharge that does not say so is a false clearance.
    """
    f, n = load(pathlib.Path(a.dir), a.id)
    if str(n.get("kind", "")) not in QA_KINDS:
        die(f"{a.id} is kind {n.get('kind')!r} — discharge is for a QA lens only. A build or plan "
            f"node with a repaired defect is re-opened or superseded, never discharged")
    if n.get("status") != "failed":
        die(f"{a.id} is {n.get('status')!r}, not 'failed' — discharge answers a REFUTED terminal "
            f"lens. A live lens is graded, not discharged")
    if n.get("discharged"):
        die(f"{a.id} is already discharged — like an outcome, this is written once")
    base = re.sub(r"-r\d+$", "", a.id)
    if not (pathlib.Path(a.dir) / f"{base}-r2.json").exists() and a.id == base:
        die(f"{a.id} has a round left: `rerun` it. Discharge is the answer only once DL-237's cap "
            f"has fired, because a fresh grade beats an assertion that the repair worked")
    n["discharged"] = {"by": a.by, "ts": a.ts, "repaired": a.repaired, "residual": a.residual}
    save(f, n)
    print(f"OK {a.id} discharged — the seal may now count it satisfied. RESIDUAL ON RECORD: "
          f"{a.residual}")


def cmd_rerun(a):
    """Supersede a REFUTED twin with its next round and move every dependent onto it.

    `failed` is terminal (DL-212), so a node left blocked_by a refuted twin can never
    start — and a seal blocks on every plan-QA twin, so one refutation wedges the whole
    cascade. The replacement is what a dependent waits on; the refutation stays on disk
    because the record of what was found is the reason the rerun exists.

    VALIDATE-ALL-BEFORE-ANY-WRITE: a half-moved dependent set is a graph no reader can
    interpret, and it is silent — worse than the wedge it was trying to clear.
    """
    d = pathlib.Path(a.dir)
    if not d.is_dir():
        die(f"{d} is not a directory")
    recs = _records(d)
    if a.id not in recs:
        die(f"no node {a.id!r} in {d}")
    _, old = recs[a.id]

    # `complete` is admitted BECAUSE IT IS TERMINAL. The old refusal sent the caller to "amend in
    # place", which `complete` forbids — `set --field status` answers "Legal: none — terminal" — so
    # it named a repair nobody could perform. The case that reaches here is a SPLIT VERDICT: one
    # lens refuted while its twin stands sealing, and the standing half graded a contract the
    # repair has since replaced. Its verdict is about bytes that no longer exist, and leaving it
    # sealing lets the repaired plan inherit a pass nobody gave it.
    if old.get("status") not in ("failed", "complete"):
        die(f"{a.id} is {old.get('status')!r} — a rerun supersedes a TERMINAL round. A twin that "
            f"is still pending or in_progress is amended in place, never replaced")
    if old.get("kind") not in QA_KINDS:
        die(f"{a.id} is kind {old.get('kind')!r}, not a QA lens {sorted(QA_KINDS)} — only a "
            f"lens has rounds. A failed droplet is re-planned, never re-suffixed")
    if not LENS_ID.search(a.id):
        die(f"{a.id} does not name a lens — the id must end '-qa-proof' or "
            f"'-qa-falsification', optionally '-rN'. The round chain is derived from the id")

    base = ROUND.sub("", a.id)
    family = re.compile(re.escape(base) + r"(?:-r(\d+))?$")
    # The highest round WINS even when the caller names an older one: a gap in the chain
    # breaks the successor walk that decides which twin a seal is still waiting on.
    rounds = [int(m.group(1) or 1) for k in recs if (m := family.fullmatch(k))]
    nxt = max(rounds) + 1
    # Scanned, never taken from the named id: naming round 1 while -r2 is on disk still asks
    # for a third round, and that spelling is how the cap was walked past by hand.
    # PLAN-QA ONLY. DL-237 and DL-292 both rule on plan rounds, and a ceiling applied to a phase
    # they never reached would be this writer legislating rather than enforcing — the precise
    # drift those rulings exist to catch. Build-QA carries no ratified cap, which is a different
    # and undecided thing, not a licence.
    if old.get("qa_phase") == "plan" and nxt > MAX_ROUND:
        die(f"refusing to mint {base}-r{nxt}: plan-QA is capped at {MAX_ROUND} rounds (DL-237) "
            f"and round {max(rounds)} of {base} already exists. The cap FIRING is the finding "
            f"(DL-292): a lens that refutes twice is reporting a SYSTEMIC defect, not a plan "
            f"that needs a third reading. EXIT: audit the two refutations for the shared cause "
            f"— misleading docs, a checker that accuses wrongly, or a brief that points the "
            f"lens at the wrong contract — record that audit, then SUPERSEDE the target or "
            f"RE-CUT it. There is no override flag; a third round is not the answer")
    new_id = f"{base}-r{nxt}"
    if new_id in recs:
        die(f"{new_id} already exists — refusing to overwrite a round")

    # THE BRIEF IS THE INSTRUMENT. Carrying the superseded round's objective and acceptance
    # forward points round N+1 at the plan round N's repair already replaced, so the lens
    # cannot see the droplets that repair minted and reports clean over them.
    tgt = recs.get(old.get("target_id"), (None, None))[1]
    if tgt is None:
        die(f"{a.id} names target_id {old.get('target_id')!r}, which is no record in {d} — "
            f"the replacement's brief is derived from the target, and one copied from a "
            f"superseded round grades a plan that no longer exists")

    new = dict(old)
    new["id"] = new_id
    new["status"] = "pending"
    new["comments"] = []
    new["outcome"] = None
    new.pop("sizing_rederived", None)
    new["objective"], new["acceptance"] = twin_contract(
        old.get("kind"), tgt, old.get("qa_phase") or "plan")
    # A plan lens waits on nothing — its target is already on disk, and an edge back to it
    # makes the seal's own pair a 2-cycle. A build lens is the opposite: the edge to its
    # target is what stops the lens dispatching before the work exists.
    dropped = []
    if old.get("qa_phase") == "plan":
        dropped = list(old.get("blocked_by") or [])
        new["blocked_by"] = []
    else:
        carried = list(old.get("blocked_by") or [])
        stale = [b for b in carried if recs.get(b, (None, {}))[1].get("status") == "failed"]
        if stale:
            die(f"{a.id} is blocked_by failed record(s) {stale} — rerun those first, or the "
                f"replacement inherits a blocker that can never clear")
        new["blocked_by"] = carried

    # Every holder, in one pass, before a byte is written.
    moves = []
    for nid, (f, n) in sorted(recs.items()):
        blockers = n.get("blocked_by") or []
        if a.id not in blockers:
            continue
        if new_id in blockers:
            die(f"{nid} is already blocked_by {new_id!r} while still blocked_by {a.id!r} — "
                f"refusing to collapse two edges the caller wrote separately")
        # A COMPLETE NODE'S BLOCKER EDGE IS HISTORY, NOT SCHEDULING — the rule `supersede` already
        # encodes. Repointing a complete seal onto a pending round makes it read as complete over an
        # ungraded blocker, a breach that never happened.
        if n.get("status") == "complete":
            continue
        moves.append((nid, f, n, [new_id if b == a.id else b for b in blockers]))

    (d / f"{new_id}.json").write_text(json.dumps(new, indent=2) + "\n")
    print(f"OK {new_id}.json — supersedes {a.id} (left in place, {old.get('status')})")
    for name in dropped:
        print(f"DROPPED blocked_by {name!r} — a plan-QA twin carries none")
    for nid, f, n, blockers in moves:
        n["blocked_by"] = blockers
        f.write_text(json.dumps(n, indent=2) + "\n")
        print(f"REPOINTED {nid}: blocked_by {a.id} -> {new_id}")
    if not moves:
        print(f"NOTE no node was blocked_by {a.id} — nothing to re-point")


AUDIT_AUTHOR = "cas_audit"


def _refuse_capped_supersede_without_audit(recs: dict, nid: str, old: dict) -> None:
    """A planner or seal refuted at the cap is superseded only after the root-cause audit landed.

    The cap exists to stop the same contract circling on plan-QA, and superseding straight onto a
    fresh round-1 pair restarts that circle under a new id — the audit is what turns a cap into a
    change of the SYSTEM rather than of the id. The evidence is read where DL-292 puts it, on the
    cascade root, so it cannot be satisfied by a note on the record being retired.

    The id is matched as a whole TOKEN: a longer sibling id contains a shorter one, so a substring
    test lets an audit of `X-A2` clear the supersession of `X-A`.
    """
    if old.get("kind") not in ("plan", "seal"):
        return
    capped = re.compile(rf"^{re.escape(nid)}-plan-qa-(?:proof|falsification)-r(\d+)$")
    refuted = sorted(t for t, (_f, n) in recs.items()
                     if (m := capped.match(t)) and int(m.group(1)) >= MAX_ROUND
                     and n.get("status") == "failed")
    if not refuted:
        return
    roots = [n for _f, n in recs.values()
             if n.get("structural_type") == "cascade" and not n.get("superseded_by")]
    if not roots:
        roots = [n for _f, n in recs.values() if n.get("parent") is None]
    named = re.compile(rf"(?<![\w-]){re.escape(nid)}(?![\w-])")
    for root in roots:
        for c in root.get("comments") or []:
            if (isinstance(c, dict) and c.get("author") == AUDIT_AUTHOR
                    and isinstance(c.get("body"), str) and named.search(c["body"])):
                return
    die(f"{nid} was refuted at the DL-237 cap ({', '.join(refuted)}), and DL-292/DL-338 require a "
        f"ROOT-CAUSE AUDIT before any successor is minted. Missing: a comment by author "
        f"{AUDIT_AUTHOR!r} on the cascade root "
        f"({', '.join(sorted(str(r.get('id')) for r in roots)) or 'none found'}) whose body names "
        f"{nid}. Superseding without it restarts the circle the cap exists to stop; nothing was "
        f"written")


def cmd_supersede(a) -> None:
    """Retire a node onto a NAMED successor, moving every dependent in one pass.

    `rerun` is the QA-lens form of this and mints its own id from the round chain. A DROPLET, a
    PLAN or a SEAL has no round chain, so its replacement is a DIFFERENT id the caller chooses —
    which is why `rerun` refuses non-QA kinds and why this verb exists rather than widening it.

    DL-292 rules the exit from `failed`: audit, fix the systemic cause or ask, then supersede. It
    names the tooling that makes `failed` a terminal sink a DEFECT, and requires the supersede path
    reach every node kind. The 2026-09-08 round-accounting ruling adds the other half — a
    materially repaired plan is superseded to a NEW id with fresh round-1 twins, because grading
    new bytes against the old plan's round budget is what fires the DL-237 cap spuriously.

    SUPERSEDING IS NOT REOPENING. The predecessor stays on disk at `failed`, visible for audit,
    and stops participating in scheduling. Reopening in place would erase that it ever failed,
    which is the audit trail every acceptance decision rests on.

    ORDER IS THE WHOLE POINT, and it is why doing this by hand is a defect: dependents move FIRST,
    then the predecessor retires. `_refuse_terminal_with_live_dependents` rejects the reverse, so a
    hand-rolled sequence that retires first simply fails — after some writes have already landed.
    Here it is one validate-all-before-any-write pass.
    """
    d = pathlib.Path(a.dir)
    if not d.is_dir():
        die(f"{d} is not a directory")
    recs = _records(d)
    if a.id not in recs:
        die(f"no node {a.id!r} in {d}")
    if a.onto not in recs:
        die(f"--onto {a.onto!r} is no record in {d} — the successor must EXIST before anything is "
            f"re-pointed at it, or every dependent lands on a dangling id")
    if a.onto == a.id:
        die(f"--onto {a.onto!r} is the node itself")

    _, old = recs[a.id]
    _, new = recs[a.onto]
    if str(old.get("kind", "")).startswith("qa"):
        die(f"{a.id} is a QA lens — use `rerun`, which derives the next round from the id chain "
            f"and refreshes the twin contract from the target as it stands")
    if new.get("status") in ("complete", "failed"):
        die(f"--onto {a.onto!r} is {new.get('status')!r} and terminal — a successor must be able "
            f"to run, or the dependents move from one dead blocker to another")
    _refuse_capped_supersede_without_audit(recs, a.id, old)

    # Validate every move before writing any of them.
    moves = []
    for nid, (f, n) in sorted(recs.items()):
        if nid == a.id:
            continue
        blockers = n.get("blocked_by") or []
        if a.id not in blockers:
            continue
        if a.onto in blockers:
            die(f"{nid} is already blocked_by {a.onto!r} while still blocked_by {a.id!r} — "
                f"refusing to collapse two edges the caller wrote separately")
        # THE SUCCESSOR MUST NOT INHERIT AN EDGE ON ITSELF. A revision typically depends on the
        # record it replaces, so repointing that edge blindly writes `X blocked_by X` — a node that
        # can never start and a cycle no reader spots. Measured: one supersede sequence left twenty
        # self-edges and only 6 of 132 nodes topologically ordered.
        # A QA TWIN'S EDGE TO ITS OWN TARGET IS NOT AN ORDERING EDGE TO REPOINT — it is the binding
        # that makes the twin grade that node. `target_id` names what it grades, and the checker
        # enforces "must be blocked_by <target>", so moving this edge leaves the twin waiting on a
        # record it does not grade while its own target sits ungraded. Measured: superseding one
        # COMPLETE droplet moved both its twins onto the successor and closed a three-node CYCLE
        # through them, taking 39 nodes out of the topological order.
        if n.get("target_id") == a.id:
            continue
        # A COMPLETE NODE'S BLOCKER EDGE IS HISTORY, NOT SCHEDULING. It already waited, and what it
        # waited on is a fact about the past. Repointing it asserts the node completed behind a
        # record that did not exist at the time — and when the successor is still `pending`, that
        # reads as a DL-212 breach the checker duly reports. Measured: five droplets in one cascade
        # completed on 2026-09-08/09 behind a seal that was COMPLETE, then a seal supersession on
        # 2026-09-10 moved their edges onto the pending successor. The tree then showed a barrier
        # violation that never happened, and both an orchestrator and a proof lens believed it.
        if n.get("status") == "complete":
            continue
        repointed = [a.onto if b == a.id else b for b in blockers]
        if nid == a.onto:
            repointed = [b for b in repointed if b != a.onto]
        moves.append((nid, f, n, repointed))

    # CHILDREN MOVE TOO. Re-pointing only `blocked_by` leaves the successor an EMPTY JOIN: it
    # carries `require_children_complete` while no record names it as parent, so it can complete
    # with every child still pending and release everything behind it. Measured — three fresh
    # lenses refuted three superseded plans on exactly this, independently, the first time the
    # verb was used at scale. A successor that took the duty must also take the children, or the
    # duty it took is unenforceable.
    adopted = [(nid, f, n) for nid, (f, n) in sorted(recs.items())
               if nid not in (a.id, a.onto) and n.get("parent") == a.id]

    cur = old.get("status")
    if cur not in ("failed", "complete") and "failed" not in LEGAL_NEXT.get(cur, set()):
        die(f"{a.id} is {cur!r} and cannot reach 'failed'. Legal: "
            f"{sorted(LEGAL_NEXT.get(cur, set())) or 'none — terminal'}")

    for nid, f, n, blockers in moves:
        n["blocked_by"] = blockers
        f.write_text(json.dumps(n, indent=2) + "\n")
        # THE MESSAGE MUST MATCH THE BYTES. On the successor itself the edge is DROPPED rather than
        # repointed, and announcing a repoint there tells an auditor reading this output that an edge
        # exists which does not — the same class of defect as a silent write, inverted.
        if nid == a.onto:
            print(f"DROPPED {nid}: blocked_by {a.id} — a successor does not wait on what it replaces")
        else:
            print(f"REPOINTED {nid}: blocked_by {a.id} -> {a.onto}")
    if not moves:
        print(f"NOTE no node was blocked_by {a.id} — nothing to re-point")
    for nid, f, n in adopted:
        n["parent"] = a.onto
        f.write_text(json.dumps(n, indent=2) + "\n")
        print(f"ADOPTED {nid}: parent {a.id} -> {a.onto}")
    if not adopted:
        print(f"NOTE no node had parent {a.id} — nothing to adopt")

    # `superseded_by` IS STAMPED UNCONDITIONALLY, and that is the point of this block.
    # A `complete` predecessor cannot move to `failed` — complete is terminal — so the old code
    # printed a note and wrote NOTHING, leaving the supersession invisible on the record. Every
    # rule that counts nodes then still counted it: superseding a SEAL produced two live seals and
    # a cascade the validator called unorderable, with no sanctioned way back.
    # Status and supersession are DIFFERENT FACTS. Status says how this node ended; `superseded_by`
    # says a successor took its duty. Only the first is a transition, so only the first is gated.
    f, n = recs[a.id]
    n["superseded_by"] = a.onto
    moved = cur not in ("failed", "complete")
    if moved:
        n["status"] = "failed"
    f.write_text(json.dumps(n, indent=2) + "\n")
    if moved:
        print(f"OK {a.id} -> failed, superseded_by {a.onto} (left in place for audit)")
    else:
        print(f"OK {a.id} stays {cur!r} — terminal, so only superseded_by {a.onto} was stamped")


p = argparse.ArgumentParser(prog="node.py", description=__doc__)
sub = p.add_subparsers(dest="cmd", required=True)


def common(sp):
    sp.add_argument("dir")
    sp.add_argument("--id", required=True)
    return sp


c = common(sub.add_parser("create"))
c.add_argument("--cascade", required=True)
c.add_argument("--parent", default=None)
c.add_argument("--structural-type", dest="structural_type", required=True)
c.add_argument("--kind", required=True)
c.add_argument("--title", required=True)
c.add_argument("--objective", required=True)
c.add_argument("--lens", default=None)
c.add_argument("--risky", action="store_true")
c.add_argument("--blocked-by", dest="blocked_by", action="append")
c.add_argument("--paths", action="append")
c.add_argument("--crates", action="append")
c.add_argument("--acceptance", action="append",
               help="ONE clause; repeat the flag per clause. Stored verbatim, never split")
c.add_argument("--acceptance-file", dest="acceptance_file", default=None,
               help="JSON array of clause strings. Use when a clause carries backticks, quotes or $ "
                    "that a shell would eat before argv is built")
c.add_argument("--validation-plan", dest="validation_plan", action="append")
c.add_argument("--target-id", dest="target_id", default=None)
c.add_argument("--qa-phase", dest="qa_phase", default=None)
c.add_argument("--prod-symbols", dest="prod_symbols", type=int, default=0)
c.add_argument("--prod-loc", dest="prod_loc", type=int, default=0)
c.add_argument("--test-loc", dest="test_loc", type=int, default=0)
c.add_argument("--prod-files", dest="prod_files", type=int, default=0)
c.add_argument("--require-children-complete", dest="require_children_complete",
               action="store_true")
c.add_argument("--context-block", dest="context_block", action="append", help=CB_HELP)
c.add_argument("--context-block-file", dest="context_block_file", default=None,
               help="one file holding a JSON ARRAY of block objects. Use this when `anchor_text` carries real source: the spec grammar loses a line containing `=>`, and an anchor that does not match its bytes is worse than none")
c.set_defaults(fn=cmd_create)

# Anchors are DISCOVERED, not known up front: a planner learns a cited symbol moved while it is
# still drafting, and a QA lens resolves anchors after the node exists. Create-only would push both
# back to hand-editing JSON, which is how the field came to be empty everywhere.
t = common(sub.add_parser("retwin"))
t.set_defaults(fn=cmd_retwin)

k = common(sub.add_parser("anchor"))
k.add_argument("--context-block-file", dest="context_block_file", default=None,
               help="one file holding a JSON ARRAY of block objects. Use this when `anchor_text` carries real source: the spec grammar loses a line containing `=>`, and an anchor that does not match its bytes is worse than none")
k.add_argument("--context-block", dest="context_block", action="append",
               help=CB_HELP)
k.set_defaults(fn=cmd_anchor)

s = common(sub.add_parser("set"))
s.add_argument("--field", required=True)
s.add_argument("--value")
s.add_argument("--null", action="store_true",
               help=f"write JSON null; only {sorted(NULLABLE)} may carry none. A flag "
                    "and not a sentinel value, because every sentinel string is also a "
                    "legal node id")
s.set_defaults(fn=cmd_set)

am = common(sub.add_parser("amend"))
am.add_argument("--field", required=True, help=f"one of {sorted(AMEND_TEXT)}")
am.add_argument("--index", type=int, default=None,
                help="which element, when the field is a list. REQUIRED there: a swap applied "
                     "across every element is a repair nobody inspected")
am.add_argument("--from", dest="frm", required=True,
                help="the EXACT text to replace. Never a pattern — the reader must be able to see "
                     "precisely what changed. Refused when the record does not carry it")
am.add_argument("--to", required=True,
                help="the exact replacement. Refused when the field already carries it, because "
                     "the repair has landed and re-applying would corrupt an overlapping span")
am.set_defaults(fn=cmd_amend)

r = common(sub.add_parser("replace"))
r.add_argument("--field", required=True,
               help=f"one of {sorted(AMENDABLE)}; the whole list is rewritten")
r.add_argument("--value", action="append",
               help="ONE element; repeat the flag per element. Prose is stored verbatim; "
                    f"{sorted(PATH_SHAPED)} also comma-split, as `create` does; a "
                    "context_blocks element is one --context-block spec string")
r.add_argument("--values-json", dest="values_json", default=None,
               help="one file holding a JSON ARRAY that becomes the WHOLE list. The only route that carries a clause with backticks or a context_block whose anchor_text contains `=>`; mutually exclusive with --value/--value-file")
r.add_argument("--value-file", dest="value_file", action="append",
               help="one file, no shell substitution; a PATH_SHAPED field still comma-splits it")
r.set_defaults(fn=cmd_replace)

m = common(sub.add_parser("comment"))
m.add_argument("--author", required=True)
m.add_argument("--body", default=None)
m.add_argument("--body-file", dest="body_file", default=None)
m.add_argument("--body-stdin", dest="body_stdin", action="store_true",
               help="read the body from stdin, so an agent lands its own words with no "
                    "intermediate file and no shell substitution to escape")
m.add_argument("--receiver", default=None,
               help="who the comment is addressed to; stored on the entry when given")
m.add_argument("--escalate", action="store_true",
               help="mark the entry as an escalation awaiting an answer")
m.add_argument("--ts", required=True)
m.set_defaults(fn=cmd_comment)

o = common(sub.add_parser("outcome"))
o.add_argument("--verdict", required=True)
o.add_argument("--status", required=True)
o.add_argument("--ts", required=True)
o.add_argument("--evidence", action="append")
o.add_argument("--evidence-file", dest="evidence_file", action="append")
o.add_argument("--evidence-stdin", dest="evidence_stdin", action="store_true",
               help="read the verdict text from stdin, so the grading agent lands its own "
                    "words with no intermediate file and no shell substitution")
o.set_defaults(fn=cmd_outcome)

sh = common(sub.add_parser("show"))
sh.add_argument("--fields", help="comma-separated field names; default is the contract set")
sh.add_argument("--comments", type=int, default=3,
                help="how many trailing comments to include (0 for none); the total is always "
                     "reported so a reader knows what was withheld")
sh.set_defaults(fn=cmd_show)

# NOT `common`: this verb acts on a SET of children, so a single `--id` would read as the
# thing being pruned and invite pruning the parent itself. `--parent` plus `--ids` says which
# is which at every call site.
pr = sub.add_parser("prune")
pr.add_argument("dir")
pr.add_argument("--parent", required=True, help="the refuted planner whose children these are")
pr.add_argument("--by-twin", dest="by_twin", required=True,
                help="the QA twin whose REFUTING verdict justifies the retirement")
pr.add_argument("--ids", nargs="+", required=True, help="the faulted children, and only those")
pr.add_argument("--reason", required=True)
pr.add_argument("--ts", required=True)
pr.set_defaults(fn=cmd_prune)

z = common(sub.add_parser("sizing"))
z.add_argument("--prod-symbols", dest="prod_symbols", type=int, required=True)
z.add_argument("--prod-loc", dest="prod_loc", type=int, required=True)
z.add_argument("--test-loc", dest="test_loc", type=int, required=True)
z.add_argument("--prod-files", dest="prod_files", type=int, required=True)
z.add_argument("--by", required=True)
z.add_argument("--why", default=None)
z.add_argument("--why-file", dest="why_file", default=None)
z.add_argument("--ts", required=True)
z.add_argument("--canonical", action="store_true",
               help="ALSO overwrite `sizing`. For a REPLAN only, where the planner re-authored the "
                    "contract and the old figure is what a builder would otherwise be handed. QA "
                    "re-derivation must NOT pass this: the drift between the two numbers is the signal")
z.set_defaults(fn=cmd_sizing)

b = common(sub.add_parser("block"))
b.add_argument("--on", required=True)
b.set_defaults(fn=cmd_block)

u = common(sub.add_parser("unblock"))
u.add_argument("--on", required=True)
u.set_defaults(fn=cmd_unblock)

common(sub.add_parser("rerun")).set_defaults(fn=cmd_rerun)
dc = common(sub.add_parser("discharge"))
dc.add_argument("--by", required=True, help="who verified the repair")
dc.add_argument("--ts", required=True)
dc.add_argument("--repaired", required=True,
                help="WHAT was fixed, in bytes a reader can check — not 'addressed'")
dc.add_argument("--residual", required=True,
                help="what is STILL unverified. Mandatory: nothing has re-graded the tree since "
                     "the repair, and a discharge that omits that is a false clearance")
dc.set_defaults(fn=cmd_discharge)
sp = common(sub.add_parser("supersede"))
sp.add_argument("--onto", required=True,
                help="the successor id, which must already EXIST and be non-terminal. Every "
                     "dependent moves onto it, then this node retires to `failed`, visible for "
                     "audit. QA lenses use `rerun` instead — it derives its own id from the "
                     "round chain.")
sp.set_defaults(fn=cmd_supersede)

if __name__ == "__main__":
    args = p.parse_args()
    args.fn(args)
