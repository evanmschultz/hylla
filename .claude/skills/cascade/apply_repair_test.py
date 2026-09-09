"""Tests for apply_repair.py's PAIRING, which is the part a human gets wrong.

Every case here is about which node a block is applied to, or about refusing to apply at all.
The node.py call itself is covered by node_test.py; duplicating it would test the wrong thing.
"""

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


check("an unheaded block refuses instead of guessing",
      exits('```json\n{"title": "orphan"}\n```\n')[:19], "a ```json block has")

check("an unparseable block refuses and names the node",
      exits('**FR-A — replacement fields**\n\n```json\n{not json}\n```\n')[:19], "block for FR-A does")

# An array element without `id` has nothing to pair to but the heading, and using the heading would
# apply it to a node the planner never named for it.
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

print()
if FAILURES:
    sys.exit(f"{len(FAILURES)} failed: {FAILURES}")
print("all passed")
