"""Tests for apply_repair.py's PAIRING, which is the part a human gets wrong.

Every case here is about which node a block is applied to, or about refusing to apply at all.
The node.py call itself is covered by node_test.py; duplicating it would test the wrong thing.
"""

import json
import importlib.util
import pathlib
import subprocess
import sys
import tempfile

HERE = pathlib.Path(__file__).parent
spec = importlib.util.spec_from_file_location("apply_repair", HERE / "apply_repair.py")
ar = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ar)

FAILURES = []


def check(name, got, want):
    if got == want:
        print(f"ok    {name}")
    else:
        FAILURES.append(name)
        print(f"FAIL  {name}\n        got  {got!r}\n        want {want!r}")


def parse_md(text):
    # Written and CLOSED before parsing. Reading inside the `with` returned an empty list for every
    # case — buffered bytes had not reached disk — which looked exactly like a pairing failure.
    with tempfile.NamedTemporaryFile("w", suffix=".md", delete=False, encoding="utf-8") as fh:
        fh.write(text)
        name = fh.name
    return ar.parse(name)


# --- the two heading shapes a planner actually emits, and the em-dash vs hyphen it may use ---
check("replacement-fields heading pairs its block",
      parse_md('**FR-DI — replacement fields**\n\n```json\n{"title": "x"}\n```\n'),
      [("FR-DI", {"title": "x"})])

check("new-droplet heading pairs its block",
      parse_md('**New droplet FR-DT — full field set**\n\n```json\n{"id": "FR-DT"}\n```\n'),
      [("FR-DT", {"id": "FR-DT"})])

check("a plain hyphen heading pairs too",
      parse_md('**FR-GW - replacement fields**\n\n```json\n{"title": "y"}\n```\n'),
      [("FR-GW", {"title": "y"})])

# An ATX heading whose whole text is an id. Planners emit this shape unprompted, and every block in
# a 14 KB ordering decision was silently skipped as preamble before it was accepted.
check("an ATX heading whose entire text is an id pairs its block",
      parse_md('## DG-2c-SEED\n\n```json\n{"title": "z"}\n```\n'),
      [("DG-2c-SEED", {"title": "z"})])

# The guard on that widening: an ATX heading is a label only when the id is ALL of it. A section
# title captures the next block otherwise, which is the wrong-node defect this tool exists to stop.
# A sizing fence following a record fence under the same heading. Unmarked, this sank four whole
# planner outputs at once; it is unambiguous because no node repair consists of `sizing` alone.
check("a sizing-only fence beside a record does not sink the run",
      parse_md('## GI-B2-1\n\n```json\n{"title": "a"}\n```\n\n'
               '```json\n{"sizing": {"prod_loc": 70}}\n```\n'),
      [("GI-B2-1", {"title": "a"})])

# The guard: `sizing` alongside real fields is a REPAIR carrying sizing, not a sizing block, and
# skipping it would silently drop the fields beside it.
check("a BARE sizing tuple beside a record does not sink the run either",
      parse_md('## CP-A1\n\n```json\n{"title": "a"}\n```\n\n'
               '```json\n{"prod_symbols": 0, "prod_loc": 0, "test_loc": 80, "prod_files": 2}\n```\n'),
      [("CP-A1", {"title": "a"})])

check("an id-keyed sizing block does not sink the run either",
      parse_md('## AP-P2-P0\n\n```json\n{"title": "a"}\n```\n\n'
               '```json\n{"id": "AP-P2-P0", "sizing": {"prod_loc": 0}}\n```\n'),
      [("AP-P2-P0", {"title": "a"})])

# A run of blocks under ONE section heading, each naming itself. The id is the more specific
# statement, so no heading is needed to place it.
check("a self-identifying block needs no heading of its own",
      parse_md('## DISPOSITION\n\n```json\n{"id": "HD-B1", "title": "a"}\n```\n\n'
               '```json\n{"id": "HD-B2", "title": "b"}\n```\n'),
      [("HD-B1", {"id": "HD-B1", "title": "a"}), ("HD-B2", {"id": "HD-B2", "title": "b"})])

# Planners also emit the sizing COMMAND as JSON. It is a thing to run, not fields to write.
check("a sizing_call fence does not sink the run",
      parse_md('## HC-R2\n\n```json\n{"title": "a"}\n```\n\n'
               '```json\n{"sizing_call": "node.py sizing ... --prod-loc 0"}\n```\n'),
      [("HC-R2", {"title": "a"})])

# Planners keep inventing `sizing*` names. `sizing` is the only writable field with that prefix, so
# the whole family is skippable without chasing each spelling.
check("an unforeseen sizing_* spelling is still skipped",
      parse_md('## SB-A-R3\n\n```json\n{"title": "a"}\n```\n\n'
               '```json\n{"sizing": {"prod_loc": 1}, "sizing_rederived": true}\n```\n'),
      [("SB-A-R3", {"title": "a"})])

# `basis` is the sizing `--why` and rides in the same fence. Without it in the family the fence read
# as a repair for the same id and SILENTLY REPLACED the full record beside it in the mint dict.
check("a sizing fence carrying its basis does not displace the record",
      parse_md('## WA-R3-6E\n\n```json\n{"id": "WA-R3-6E", "title": "a", "paths": ["x.rs"]}\n```\n\n'
               '```json\n{"id": "WA-R3-6E", "sizing": {"test_loc": 260}, "basis": "estimate"}\n```\n'),
      [("WA-R3-6E", {"id": "WA-R3-6E", "title": "a", "paths": ["x.rs"]})]),

check("a block with sizing AND another field is still a repair",
      parse_md('## GI-B2-2\n\n```json\n{"sizing": {"prod_loc": 70}, "title": "b"}\n```\n'),
      [("GI-B2-2", {"sizing": {"prod_loc": 70}, "title": "b"})])

check("a prose ATX heading captures nothing",
      parse_md('## VERDICT ON THE HOT FILE\n\n```json\n{"title": "q"}\n```\n'),
      [])

check("an ATX heading with a trailing clause captures nothing",
      parse_md('## CYCLE - the real one\n\n```json\n{"title": "q"}\n```\n'),
      [])

# --- THE DEFECT THIS TOOL EXISTS TO PREVENT: a block landing on the wrong node. Two headings,
# two blocks, prose between them — each block must take the heading ABOVE it, not the first one. ---
check("consecutive blocks each take their OWN heading",
      parse_md('**FR-A — replacement fields**\n\n```json\n{"title": "a"}\n```\n\n'
               'Some prose about FR-ZZZ that must not capture anything.\n\n'
               '**FR-B — replacement fields**\n\n```json\n{"title": "b"}\n```\n'),
      [("FR-A", {"title": "a"}), ("FR-B", {"title": "b"})])

# A bare id mentioned in a sentence is not a label. Without this the sentence between two blocks
# would silently retarget the second one.
check("an id in prose does not become a heading",
      parse_md('**FR-A — replacement fields**\n\n'
               'FR-B is discussed here but owns no block.\n\n'
               '```json\n{"title": "a"}\n```\n'),
      [("FR-A", {"title": "a"})])

# --- THE ARRAY SHAPE. A planner writes either one object under its heading or an array of objects
# each carrying `id`; both have actually arrived, so rejecting either loses a correct repair. ---
check("an array block splits into one entry per element id",
      parse_md('**FR-RN — replacement fields**\n\n'
               '```json\n[{"id": "FR-RN", "paths": ["a.ts"]}, {"id": "FR-DT", "paths": ["b.ts"]}]\n```\n'),
      [("FR-RN", {"paths": ["a.ts"]}), ("FR-DT", {"paths": ["b.ts"]})])

# The element's own id is the more specific statement, so it wins. Silently preferring the heading
# would apply a block to a node the planner did not name.
check("an element id overrides a disagreeing heading",
      parse_md('**FR-WRONG — replacement fields**\n\n'
               '```json\n[{"id": "FR-RN", "paths": ["a.ts"]}]\n```\n'),
      [("FR-RN", {"paths": ["a.ts"]})])

# --- FAIL CLOSED. An unpaired or unparseable block must stop the run, because a partially applied
# repair reads as a repaired record. Both exit rather than returning. ---
def exits(text):
    try:
        parse_md(text)
    except SystemExit as e:
        return str(e)[:40]
    return "DID NOT EXIT"


# A fence BEFORE any heading names no node — there is no node yet — so it is preamble and skipped.
# This is where a planner's separate `sizing` array lands, and refusing it would block every headed
# block behind it.
# The guard on accepting a self-identifying block: one with NO id after a consumed heading stays
# ambiguous and must still refuse. Widening the id case must not turn that into a silent landing on
# whichever node happened to come before it.
check("a block with no id after a used heading still refuses",
      exits('## HD-B1\n\n```json\n{"title": "a"}\n```\n\n```json\n{"title": "b"}\n```\n'),
      "a ```json block has no `**<id> — replace")

check("a preamble block before the first heading is skipped, not refused",
      parse_md('```json\n[{"id": "X", "prod_loc": 1}]\n```\n\n'
               '**FR-A — replacement fields**\n\n```json\n{"title": "a"}\n```\n'),
      [("FR-A", {"title": "a"})])

# A planner's `sizing` array lands LAST, after headings, so the preamble rule cannot reach it. An
# explicit marker says "this repairs no node" out loud instead of the tool guessing.
check("a SIZING-marked fence is skipped even after headings",
      parse_md('**FR-A — replacement fields**\n\n```json\n{"title": "a"}\n```\n\n'
               '**SIZING — all droplets**\n\n```json\n[{"id": "FR-A", "prod_loc": 9}]\n```\n'),
      [("FR-A", {"title": "a"})])

check("the marker resets a pending heading rather than shadowing it",
      parse_md('**SIZING**\n\n```json\n[{"id": "X"}]\n```\n\n'
               '**FR-B — replacement fields**\n\n```json\n{"title": "b"}\n```\n'),
      [("FR-B", {"title": "b"})])

# AFTER a heading has been consumed the same block is genuinely ambiguous — it could belong to that
# heading or to nothing — and guessing would land a repair on the wrong record.
check("an unheaded block AFTER a used heading refuses",
      exits('**FR-A — replacement fields**\n\n```json\n{"title": "a"}\n```\n\n'
            '```json\n{"title": "orphan"}\n```\n')[:19], "a ```json block has")

check("an unparseable block refuses and names the node",
      exits('**FR-A — replacement fields**\n\n```json\n{not json}\n```\n')[:19], "block for FR-A does")

# An array element without `id` has nothing to pair to but the heading, and using the heading would
# apply it to a node the planner never named for it.
# A BARE VALUE ARRAY names no field, so which field it replaces is unrecoverable — refusing the
# whole run over it would discard every well-formed block beside it while preventing no
# misidentification, because there is nothing to misidentify.
check("a bare value array is skipped, and its siblings still apply",
      parse_md('**FR-A — replacement fields**\n\n```json\n["one", "two"]\n```\n\n'
               '**FR-B — replacement fields**\n\n```json\n{"title": "b"}\n```\n'),
      [("FR-B", {"title": "b"})])

check("an array element with no id refuses rather than falling back to the heading",
      exits('**FR-RN — replacement fields**\n\n```json\n[{"paths": ["a.ts"]}]\n```\n')[:23],
      "array block under FR-RN")

# --- a fenced block that is not json is ignored: a verdict quotes shell and rust constantly ---
check("a non-json fence is not treated as a block",
      parse_md('**FR-A — replacement fields**\n\n```bash\ncargo test\n```\n\n'
               '```json\n{"title": "a"}\n```\n'),
      [("FR-A", {"title": "a"})])

# --- an absent node id must stop BEFORE any write, not partway through ---
with tempfile.TemporaryDirectory() as td:
    md = pathlib.Path(td) / "v.md"
    md.write_text('**FR-NOPE — replacement fields**\n\n```json\n{"title": "x"}\n```\n',
                  encoding="utf-8")
    r = subprocess.run([sys.executable, "-B", str(HERE / "apply_repair.py"), td, str(md)],
                       capture_output=True, text=True)
    check("an id with no record stops the whole run", r.returncode != 0, True)
    check("...and names the missing id", "FR-NOPE" in (r.stdout + r.stderr), True)

# --- context_blocks are JSON in a verdict and a comma-separated spec string to node.py. The keys
# come out in the documented order, and absent or empty keys are omitted rather than sent blank. ---
check("an anchor renders in the documented key order",
      ar.anchor_spec({"label": "L", "ref": "a.rs:1", "anchor_state": "existing",
                      "anchor_text": "fn x()", "kind": "code", "importance": "critical"}),
      "ref=a.rs:1,anchor_state=existing,anchor_text=fn x(),importance=critical,kind=code,label=L")

check("empty and absent keys are omitted, not sent blank",
      ar.anchor_spec({"ref": "a.rs:1", "anchor_state": "new", "anchor_text": "", "label": None}),
      "ref=a.rs:1,anchor_state=new")

# A comma or `=` inside a value splits the spec and produces a DIFFERENT anchor. Refusing beats
# escaping: an anchor pointing at bytes it does not describe makes every anchor rule skip the
# record while appearing to have checked it.
def anchor_exits(block):
    try:
        ar.anchor_spec(block)
    except SystemExit as e:
        return str(e)
    return "DID NOT EXIT"


check("a value containing a comma refuses",
      "cannot carry" in anchor_exits({"ref": "a.rs:1", "label": "one, two"}), True)
check("a value containing an equals refuses",
      "cannot carry" in anchor_exits({"ref": "a.rs:1", "label": "x = y"}), True)
check("a block with no ref refuses",
      "no `ref`" in anchor_exits({"anchor_state": "new"}), True)

# --- `blocked_by` is the FULL array the node should END WITH. Adding each element instead left
# every pre-existing edge in place, so a repair that MOVED an edge produced the union of both
# graphs — a supersede sequence verified acyclic by its author then produced a real cycle. ---
with tempfile.TemporaryDirectory() as td:
    dst = pathlib.Path(td)
    (dst / "N1.json").write_text(json.dumps({"id": "N1", "blocked_by": ["OLD", "KEEP"]}))
    md = dst / "v.md"
    md.write_text('**N1 — replacement fields**\n\n```json\n{"blocked_by": ["KEEP", "NEW"]}\n```\n',
                  encoding="utf-8")
    r = subprocess.run([sys.executable, "-B", str(HERE / "apply_repair.py"), str(dst), str(md),
                        "--dry-run"], capture_output=True, text=True)
    out = r.stdout + r.stderr
    check("a blocked_by repair REMOVES an edge the new array omits", "N1.block" in out, True)
    # The dry-run prints one label per command; the removal and the addition are separate calls
    # because block/unblock move one edge at a time by design.
    check("...and issues two commands, not one", out.count("DRY N1.block"), 2)

# --- --mint-missing may CREATE, but only from a full field set. A patch for an absent node would
# fill the unstated fields with defaults, and a hollow record reads as owned work. ---
with tempfile.TemporaryDirectory() as td:
    md = pathlib.Path(td) / "v.md"
    md.write_text('**New droplet FR-NEW — full field set**\n\n'
                  '```json\n{"id": "FR-NEW", "paths": ["a.rs"]}\n```\n', encoding="utf-8")
    r = subprocess.run([sys.executable, "-B", str(HERE / "apply_repair.py"), td, str(md),
                        "--mint-missing"], capture_output=True, text=True)
    out = r.stdout + r.stderr
    check("--mint-missing refuses a PARTIAL block for an absent node", r.returncode != 0, True)
    check("...and says why a patch cannot create", "hollow record" in out, True)

with tempfile.TemporaryDirectory() as td:
    md = pathlib.Path(td) / "v.md"
    md.write_text('**FR-NOPE — replacement fields**\n\n```json\n{"title": "x"}\n```\n',
                  encoding="utf-8")
    r = subprocess.run([sys.executable, "-B", str(HERE / "apply_repair.py"), td, str(md)],
                       capture_output=True, text=True)
    check("without --mint-missing an absent node still stops the run", r.returncode != 0, True)
    check("...and names the flag that would allow it",
          "--mint-missing" in (r.stdout + r.stderr), True)

print()
if FAILURES:
    sys.exit(f"{len(FAILURES)} failed: {FAILURES}")
print("all passed")
