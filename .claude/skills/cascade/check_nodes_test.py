"""Negative tests for check_nodes.py — every rule must FIRE, not just exist.

A rule with no test that makes it go RED is not a rule: a checker that computes
a number and only PRINTS it certifies whatever it was pointed at, and a suite
that exercises only the shape the code already handles measures nothing. Each
case mutates a synthesized cascade and asserts the verdict FLIPS.

The fixture is SYNTHESIZED, never a live cascade directory: a planner minting a
required record into one is correct work, and a suite wired to that directory
turns correct work into a red — or a crash — in the only mechanical check that a
plan's cited bytes exist.

    python3 -B .claude/skills/cascade/check_nodes_test.py
"""
import json, pathlib, re, shutil, subprocess, sys, tempfile

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
CHECK = HERE / "check_nodes.py"

# The rglob branch is reachable only by a basename that exists UNDER the repo, so the
# escaping candidate must sit in the tree. The suite mints and removes it: a link some
# tool left behind is state this repository does not control, and a case resting on one
# reddens when that tool cleans up — a verdict about the janitor, not about the rule.
ESCAPE_LINK = "outward_symlink_fixture"

# The one anchor the fixture cites: this suite's own subject, so it moves only when the
# thing under test moves. Anchored on the shebang, which the interpreter pins to line one, so the
# reference cascade carries a REAL anchor_text rather than being exempted from the rule it tests.
FX_BLOCK = {"kind": "code", "ref": ".claude/skills/cascade/check_nodes.py:1",
            "importance": "primary", "label": "the checker under test",
            "anchor_state": "existing", "anchor_text": "#!/usr/bin/env python3"}


# The pointer cases. LIVE_POINTER names a file this repository tracks, so "target exists" is
# decided by the tree rather than by the suite minting its own answer; MISSING_POINTER carries a
# name no tree will ever hold.
MISSING_POINTER = "docs/evidence/POINTER_FIXTURE_THAT_NEVER_EXISTED.txt"
LIVE_POINTER = ".claude/skills/cascade/check_nodes.py"
FINDING = ("Raw capture docs/evidence/POINTER_FIXTURE_THAT_NEVER_EXISTED.txt, 4765 bytes, "
           "sha256 9f2c. VERDICT: SUPPORTED -- re-derived every cited line.")


def pointer_pattern_agrees() -> bool:
    """`node.py` and the checker must call the same shapes a pointer.

    The two files hold their own copy — the checker is standalone by design and importing 99 KB
    of writer to read one constant is the larger coupling. A copy drifts silently, so the
    agreement is asserted rather than assumed: a guard that refuses what the checker ignores
    teaches authors that the checker is wrong.
    """
    pat = re.compile(r"^PATH_ONLY = (re\.compile\(.*\))$", re.M)
    found = {f: pat.search((HERE / f).read_text()) for f in ("node.py", "check_nodes.py")}
    ok = all(found.values()) and len({m.group(1) for m in found.values() if m}) == 1
    print(f"{'ok  ' if ok else 'FAIL'}  [DRIFT] node.py and check_nodes.py share one PATH_ONLY")
    if not ok:
        print("        " + repr({f: m.group(1) if m else None for f, m in found.items()}))
    return ok


def _rec(**kw):
    """A schema-complete record; <kw> overrides. Defaults carry NO file:line prose.

    Every field the checker requires is present so a case's mutation is the only
    difference between the fixture and the verdict it asserts.
    """
    r = {"cascade": "fx", "parent": None, "lens": None, "status": "pending",
         "risky": False, "blocked_by": [], "paths": [], "crates": [],
         "context_blocks": [], "comments": [], "outcome": None, "target_id": None,
         "require_children_complete": False, "unknowns": [], "seams": [],
         "sizing": {"prod_symbols": 0, "prod_loc": 0, "test_loc": 0, "prod_files": 0},
         "validation_plan": ["cargo nextest run -p hylla-model"],
         "acceptance": ["The checker reports the verdict this case names."],
         "title": "fixture node",
         "objective": "A synthesized node for the checker's own suite."}
    r.update(kw)
    return r


def build_fixture(dst):
    """Write the reference cascade: GREEN, all-pending, builders behind a seal.

    One builder per index in the `range(1, 7)` below, so the prose cannot drift from the loop.

    Shapes the cases read off it: PC-P0 is deliberately OUTSIDE the seal's downstream
    set, PC-C1 is inside it, and PC-B1 alone carries a context_block — the multi-hop
    reachability the seal rule must accept and the direct edge it must demand.
    """
    dst.mkdir(parents=True)
    recs = {
        "cascade": _rec(id="PC", structural_type="cascade", kind="plan",
                        title="Fixture cascade root"),
        "PC-SEAL": _rec(id="PC-SEAL", structural_type="confluence", kind="seal",
                        title="Seal: planning closed",
                        blocked_by=["PC-plan-qa-proof", "PC-plan-qa-falsification"]),
        "PC-P0": _rec(id="PC-P0", parent="PC", structural_type="droplet", kind="probe",
                      title="Control probe, ordered before planning closes"),
        "PC-C1": _rec(id="PC-C1", parent="PC", structural_type="confluence",
                      kind="audit", title="Integration confluence",
                      blocked_by=["PC-SEAL", "PC-B1"]),
    }
    for lens in ("proof", "falsification"):
        recs[f"PC-plan-qa-{lens}"] = _rec(
            id=f"PC-plan-qa-{lens}", structural_type="droplet", kind=f"qa-{lens}",
            target_id="PC", qa_phase="plan", title=f"Plan-QA {lens} of the fixture")
        recs[f"PC-B1-build-qa-{lens}"] = _rec(
            id=f"PC-B1-build-qa-{lens}", parent="PC", structural_type="droplet",
            kind=f"qa-{lens}", target_id="PC-B1", qa_phase="build", blocked_by=["PC-B1"],
            title=f"Build-QA {lens} of PC-B1")
    for i in range(1, 7):
        recs[f"PC-B{i}"] = _rec(id=f"PC-B{i}", parent="PC", structural_type="droplet",
                                kind="build", blocked_by=["PC-SEAL"],
                                title=f"Fixture builder {i}")
    recs["PC-B1"]["context_blocks"] = [dict(FX_BLOCK)]
    for name, n in recs.items():
        (dst / f"{name}.json").write_text(json.dumps(n, indent=2))


def run(dst, flags=()) -> tuple[str, str]:
    """Run the checker over <dst>. `flags` go AFTER the directory.

    Trailing, because that is the position a reader reaches for and the position an
    argument parser is likeliest to drop on the floor.
    """
    r = subprocess.run([sys.executable, "-B", str(CHECK), str(dst), *flags],
                       capture_output=True, text=True)
    return ("RED" if r.returncode else "GREEN"), r.stdout


def ensure_seal(dst):
    """Add the planning->building barrier when the cascade holds none.

    Synthesizes only when ABSENT: a second seal trips the exactly-one rule, so the
    guard is itself under test — applied to a cascade that already holds one, this
    must be a no-op.
    """
    parsed = {f: json.loads(f.read_text()) for f in sorted(dst.glob("*.json"))}
    if any(n.get("kind") == "seal" for n in parsed.values()):
        return
    twins = [n["id"] for n in parsed.values() if n.get("qa_phase") == "plan"]
    (dst / "SEAL.json").write_text(json.dumps({
        "id": "SEAL", "cascade": "fx", "structural_type": "confluence",
        "kind": "seal", "title": "Seal: planning closed", "status": "pending",
        "objective": "No builder dispatches before every plan-QA lens closes.",
        "blocked_by": twins, "acceptance": ["Both plan-QA lenses passed."],
        "unknowns": [], "seams": [],
    }, indent=2))


def case(label, expect, mutate, needle=None, absent=None, flags=()):
    """Build the reference cascade, mutate it, assert the verdict.

    `needle` pins WHICH rule fired: a RED that any rule can produce proves
    nothing about the rule the case is named for. `absent` pins which rule did
    NOT fire — a RED is not evidence of a single diagnosis, so one cause
    emitting a second, false problem alongside the true one still reads as a
    pass without it.

    Both accept a sequence as well as one string. Pinning the message alone
    still passes while a NEIGHBOUR rule supplies the RED, so a case that must
    survive its own rule being switched off pairs its message with the problem
    COUNT and asserts nothing else spoke.
    """
    needles = [needle] if isinstance(needle, str) else list(needle or ())
    absents = [absent] if isinstance(absent, str) else list(absent or ())
    with tempfile.TemporaryDirectory() as tmp:
        dst = pathlib.Path(tmp) / "c"
        build_fixture(dst)
        # A raising mutation is this case FAILING, never the module dying: RESULTS is a
        # list literal, so an escaping exception aborts collection and every case below
        # silently stops existing — a crash reads as no suite at all, not a red one.
        try:
            teardown = mutate(dst)
        except Exception as e:
            print(f"FAIL  [{expect:5}] {label}\n        mutation raised: {e!r}")
            return False
        # A fixture minted INSIDE the repo outlives this tempdir, so its removal cannot
        # ride on TemporaryDirectory and must survive the checker failing.
        try:
            got, out = run(dst, flags)
        finally:
            if callable(teardown):
                teardown()
        ok = (got == expect and all(x in out for x in needles)
              and all(x not in out for x in absents))
        print(f"{'ok  ' if ok else 'FAIL'}  [{expect:5}] {label}")
        if not ok:
            print("        " + out.strip().replace("\n", "\n        "))
        return ok


def edit(dst, name, fn):
    f = dst / name
    n = json.loads(f.read_text())
    fn(n)
    f.write_text(json.dumps(n, indent=2))


def complete(name):
    return lambda d: edit(d, name, lambda n: n.__setitem__("status", "complete"))


def second_seal():
    """Add a successor seal beside the fixture's, as DL-313's repair necessarily does.

    Copied from the existing seal so it carries the same structural_type/kind the counting rule
    keys on — a stub differing on either would not be counted and would test nothing.
    """
    def go(d):
        old = json.loads((d / "PC-SEAL.json").read_text())
        new = dict(old, id="PC-SEAL2", status="pending")
        new.pop("outcome", None)
        (d / "PC-SEAL2.json").write_text(json.dumps(new, indent=2))
        # REPOINT every dependent, exactly as `node.py supersede` does. A stub that skipped this
        # left the droplets ordered behind the RETIRED seal, which the transitive-barrier rule
        # correctly called out — the fixture was wrong, not the rule.
        for f in d.glob("*.json"):
            n = json.loads(f.read_text())
            b = n.get("blocked_by") or []
            if "PC-SEAL" in b and n["id"] != "PC-SEAL2":
                n["blocked_by"] = ["PC-SEAL2" if x == "PC-SEAL" else x for x in b]
                f.write_text(json.dumps(n, indent=2))
    return go


def segmented(whole=True, moved=("PC-B2", "PC-B3"), seg_blockers=None, droplet_on="PC-SSEAL",
              outer=False):
    """Split the fixture into a sealed segment PC-SEG beside (or instead of) the whole seal.

    <moved> builders re-parent under PC-SEG and wait on <droplet_on>. <whole>=False retires the
    whole-cascade seal; <outer>=True instead re-scopes it to the cascade ROOT, so two segment seals
    nest and the inner one must win for its own droplets. <seg_blockers> overrides the segment
    seal's edges, which is how a case removes the one edge it is about.
    """
    twins = [f"PC-SEG-plan-qa-{l}" for l in ("proof", "falsification")]

    def go(d):
        recs = [_rec(id="PC-SEG", parent="PC", structural_type="segment", kind="plan",
                     title="A segment stable enough to build")]
        for lens, tid in zip(("proof", "falsification"), twins):
            recs.append(_rec(id=tid, parent="PC", structural_type="droplet", kind=f"qa-{lens}",
                             target_id="PC-SEG", qa_phase="plan",
                             title=f"Plan-QA {lens} of the segment"))
        recs.append(_rec(id="PC-SSEAL", structural_type="confluence", kind="seal",
                         target_id="PC-SEG", title="Segment seal",
                         blocked_by=list(twins if seg_blockers is None else seg_blockers)))
        for r in recs:
            (d / f"{r['id']}.json").write_text(json.dumps(r, indent=2))
        for b in moved:
            edit(d, f"{b}.json", lambda n: (n.__setitem__("parent", "PC-SEG"),
                                            n.__setitem__("blocked_by", [droplet_on])))
        if outer:
            edit(d, "PC-SEAL.json", lambda n: (n.__setitem__("target_id", "PC"),
                                               n.__setitem__("blocked_by",
                                                             n["blocked_by"] + twins)))
        elif whole:
            edit(d, "PC-SEAL.json",
                 lambda n: n.__setitem__("blocked_by", n["blocked_by"] + twins))
        else:
            (d / "PC-SEAL.json").unlink()
    return go


def comment(name, body):
    """Append one comment, as `node.py comment` writes it."""
    return lambda d: edit(d, name, lambda n: n.setdefault("comments", []).append(
        {"author": "planner", "ts": "2026-09-09", "body": body}))


def rerun_stub(dst, base):
    """Mint an ungraded `-r2` beside a lens and re-point the seal, as `node.py rerun` does.

    Copies the lens rather than inventing one, so the successor carries the same target_id and
    qa_phase — the pair the split rule groups on. A stub that drifted on either would be filed
    under a different target and would silence nothing.
    """
    src = json.loads((dst / f"{base}.json").read_text())
    nxt = dict(src, id=f"{base}-r2", status="pending")
    nxt.pop("outcome", None)
    (dst / f"{base}-r2.json").write_text(json.dumps(nxt, indent=2))
    seal = [f for f in dst.glob("*.json")
            if json.loads(f.read_text()).get("kind") == "seal"]
    for f in seal:
        n = json.loads(f.read_text())
        n["blocked_by"] = [f"{base}-r2" if b == base else b for b in n.get("blocked_by") or []]
        f.write_text(json.dumps(n, indent=2))


_SEALING = {"verdict": "supported", "ts": "2026-08-28", "evidence": "fixture: lens ran"}


def passed(name):
    """Close a QA node on a sealing verdict; an outcome-less `complete` is itself RED."""
    return lambda d: edit(d, name, lambda n: (n.__setitem__("status", "complete"),
                                              n.__setitem__("outcome", dict(_SEALING))))


def seal_closed(d):
    """Lift the barrier: its lenses report, then the seal itself closes.

    A seal closed over pending lenses is a distinct RED, so a case that merely needs
    builders unblocked would otherwise assert its verdict off the wrong rule.
    """
    for lens in ("proof", "falsification"):
        passed(f"PC-plan-qa-{lens}.json")(d)
    complete("PC-SEAL.json")(d)


def seams(name, value):
    return lambda d: edit(d, name, lambda n: n.__setitem__("seams", value))


def build_twins(target, blocked):
    """Mint both build-QA twins for <target> by cloning a real twin record."""
    def mutate(d):
        tgt_parent = json.loads((d / f"{target}.json").read_text()).get("parent")
        for lens in ("proof", "falsification"):
            n = json.loads((d / f"PC-plan-qa-{lens}.json").read_text())
            n["id"] = f"{target}-build-qa-{lens}"
            n["target_id"] = target
            n["parent"] = tgt_parent
            n["qa_phase"] = "build"
            n["blocked_by"] = [target] if blocked else []
            # The target below is set `complete`, and DL-213 makes an UNRUN twin over a complete
            # target RED. This fixture is about BLOCKER LEGALITY, so give the twins a verdict —
            # otherwise the case reds for a reason it does not test.
            n["status"] = "complete"
            n["outcome"] = {"verdict": "supported", "ts": "2026-08-28",
                            "evidence": "fixture: twin ran"}
            (d / f"{n['id']}.json").write_text(json.dumps(n, indent=2))
        complete(f"{target}.json")(d)
        # The target sits behind the seal, so completing it alone trips the barrier —
        # a rule this fixture is not about.
        seal_closed(d)
    return mutate


def _share(*targets, path="crates/hylla-model/src/lib.rs"):
    """Give every named record the same `paths` entry, and nothing else.

    A real crate file, because a bare name reads as a directory to the write-scope rule and
    the resulting diagnosis would be about the fixture rather than about the collision.
    """
    def mutate(d):
        for t in targets:
            edit(d, f"{t}.json", lambda n: n.__setitem__("paths", [path]))
    return mutate


def mint_build_twins(dst, target, **overrides):
    """Clone a real twin record into <target>'s build-QA pair; -> the two ids.

    `overrides` deforms the minted record so a case can assert the RECORD is validated,
    not merely that its derived id appears in a blocker list.
    """
    ids = []
    tgt_parent = json.loads((dst / f"{target}.json").read_text()).get("parent")
    for lens in ("proof", "falsification"):
        n = json.loads((dst / f"PC-plan-qa-{lens}.json").read_text())
        n.update({"id": f"{target}-build-qa-{lens}", "target_id": target,
                  "parent": tgt_parent, "qa_phase": "build", "blocked_by": [target]})
        n.update(overrides)
        (dst / f"{n['id']}.json").write_text(json.dumps(n, indent=2))
        ids.append(f"{target}-build-qa-{lens}")
    return ids


def closeout(cover=None, skip=(), **overrides):
    """Mint build-QA twins for every builder, then a closeout naming <cover>.

    `cover=None` names every minted twin; `skip` drops one builder's pair from the
    closeout's blockers while leaving the records on disk, which is the partial shape
    that looks correct.
    """
    def mutate(d):
        builds = sorted(n["id"] for n in map(lambda f: json.loads(f.read_text()),
                                             d.glob("*.json"))
                        if n.get("kind") == "build"
                        and n.get("structural_type") == "droplet")
        minted = []
        for b in builds:
            minted += mint_build_twins(d, b, **(overrides if b == builds[0] else {}))
        named = [t for t in minted if not any(t.startswith(f"{s}-") for s in skip)] \
            if cover is None else list(cover)
        (d / "PC-C9.json").write_text(json.dumps({
            "id": "PC-C9", "cascade": "fx", "structural_type": "confluence",
            "kind": "closeout", "title": "Closeout: the cascade's QA has all returned",
            "status": "pending",
            "objective": "Close the cascade once every build-QA lens has reported.",
            "blocked_by": named, "acceptance": ["Every build-QA lens reported."],
            "unknowns": [], "seams": [],
        }, indent=2))
    return mutate


def prose(name, text):
    """Append a sentence to acceptance — the field that binds execution."""
    return lambda d: edit(d, name, lambda n: n["acceptance"].append(text))


def cited(name, text, ref):
    """Append a prose citation TOGETHER with the whole-file block anchoring it.

    A resolvable citation the record does not anchor is its own RED, so a case about
    resolution must anchor what it cites or it measures two rules at once. Whole-file,
    never a range: a line ref would drag bounds-checking into a fixture about prose.
    """
    return lambda d: (prose(name, text)(d), anchor(name, ref)(d)) and None


def repo_via_symlink(name, line):
    """Cite SPEC.md through a symlink to REPO placed OUTSIDE it.

    Reaches the real in-repo file down a path sharing no string prefix with REPO, which is
    exactly what a prefix containment test gets wrong — without borrowing the filesystem's
    case folding, a property of the checkout rather than of the repository.

    The scratch root is asserted spellable by PROSE_REF: a path the pattern cannot capture is
    never scanned, and the case would then pass on a ref nothing read.
    """
    def mutate(d):
        link = d.parent / "outside-link"
        link.symlink_to(REPO)
        if not re.fullmatch(r"[A-Za-z0-9_./-]+", str(link)):
            raise AssertionError(f"scratch root {link} is unreachable by PROSE_REF")
        cited(name, f"see {link}/SPEC.md:{line}", f"{link}/SPEC.md")(d)
    return mutate


def escaping_candidate(name, ref):
    """Anchor <ref> at a repo-internal symlink pointing at a file OUTSIDE the repo.

    Both operands are the suite's: the link under REPO, and the tempdir it targets. An
    existing link is FATAL rather than reused — a leftover means an earlier run died
    mid-case, and silently adopting it restores exactly the unowned-state coupling this
    fixture exists to remove.

    -> a teardown callable; the link must outlive the checker subprocess.
    """
    def mutate(d):
        outside = pathlib.Path(tempfile.mkdtemp())
        target = outside / "target.txt"
        target.write_text("outside the repository\n" * 5)
        link = HERE / ESCAPE_LINK
        link.symlink_to(target)
        anchor(name, ref)(d)

        def teardown():
            link.unlink(missing_ok=True)
            shutil.rmtree(outside, ignore_errors=True)
        return teardown
    return mutate


_OMIT = object()


def anchor(name, ref, text=_OMIT):
    """Append an anchor_state 'existing' context_block citing <ref>.

    `text` sets the OPTIONAL anchor_text. Only the _OMIT default drops the KEY, so a case
    can inject null and every other unusable value the key is allowed to hold.
    """
    cb = {"kind": "code", "ref": ref, "importance": "supporting",
          "anchor_state": "existing", "label": "fixture"}
    if text is not _OMIT:
        cb["anchor_text"] = text
    return lambda d: edit(d, name, lambda n: n["context_blocks"].append(cb))


FALSIFIER = ("FALSIFIER, must be RUN and go RED: revert the guard and show "
             "the new test fails.")


def every_builder(fn):
    """Apply <fn> to every build droplet — the falsifier rule reads them all."""
    def mutate(d):
        for f in sorted(d.glob("*.json")):
            n = json.loads(f.read_text())
            if n.get("kind") == "build" and n.get("structural_type") == "droplet":
                fn(n)
                f.write_text(json.dumps(n, indent=2))
    return mutate


def acceptance(name, clauses):
    return lambda d: edit(d, name, lambda n: n.__setitem__("acceptance", clauses))


# REAL bytes, because the rule under test opens a crate tree. `EnrichmentStatus` is declared in
# enrichment.rs and re-exported from lib.rs and lives in no other file of hylla-model;
# `SnapshotWindow` spans six, none of them enrichment.rs. Those two spreads are what separate a
# seam from a shared type, so the pair must keep them — a case moving to a symbol whose spread has
# drifted stops testing what it names.
MODEL_SYM = "EnrichmentStatus"
WIDE_SYM = "SnapshotWindow"
MODEL_FILE = "crates/hylla-model/src/node.rs"
SYM_FILES = ("crates/hylla-model/src/enrichment.rs", "crates/hylla-model/src/lib.rs")


def scoped(paths, clause, name="PC-B2.json"):
    """Give <name> a real crate scope and ONE acceptance clause."""
    return lambda d: edit(d, name, lambda n: (n.__setitem__("paths", list(paths)),
                                              n.__setitem__("crates", ["hylla-model"]),
                                              n.__setitem__("acceptance", [clause])))


def block(name, **fields):
    """Append a context_block built field by field.

    `anchor` always supplies a ref and 'existing'; the routes below are exactly the blocks
    that omit or deform one of those, so they cannot be expressed through it.
    """
    cb = {"kind": "code", "importance": "supporting", "label": "fixture", **fields}
    return lambda d: edit(d, name, lambda n: n["context_blocks"].append(cb))


def generated_field_shapes():
    """Every field of one record, replaced in turn by null, a scalar, a list and a dict.

    RANGES over the class instead of sampling it. Each rule reads the record its own way, so
    the shapes that make one RAISE are open-ended, and a case list naming the shapes already
    traced can only ever lock the ones already fixed — the enumeration passes on exactly the
    day a new shape appears. The assertion is the VERDICT LINE rather than any diagnosis:
    what a malformed record must never cost is the run's ability to speak for every OTHER
    record, and a crash exits non-zero, which reads as a red suite that reported nothing.
    """
    shapes = {"null": None, "scalar": 7, "list": [["x"]], "dict": {"k": "v"}}
    bad, fields = [], []
    with tempfile.TemporaryDirectory() as tmp:
        base = pathlib.Path(tmp) / "c"
        build_fixture(base)
        # Two builders own one file and the twins inherit it, so the mutated record reaches
        # the ownership map, the reachability walk and the twin-against-twin pass. Those are
        # AGGREGATE loops: they belong to no single record, so no per-record guard covers
        # them, and a key that is unorderable or unhashable takes the whole run down there.
        for _name in ("PC-B1.json", "PC-B2.json"):
            edit(base, _name,
                 lambda n: n.__setitem__("paths", ["crates/hylla-model/src/ids.rs"]))
        fields = sorted(json.loads((base / "PC-B1.json").read_text()))
        for field in fields:
            for label, value in shapes.items():
                dst = pathlib.Path(tmp) / f"v-{field}-{label}"
                shutil.copytree(base, dst)
                edit(dst, "PC-B1.json", lambda n: n.__setitem__(field, value))
                _got, out = run(dst)
                if "RESULT:" not in out or "problems=" not in out:
                    bad.append(f"{field}={label}")
    ok = not bad
    print(f"{'ok  ' if ok else 'FAIL'}  [RED  ] [SE-B31] every field replaced by "
          f"null/scalar/list/dict still prints a verdict "
          f"({len(fields) * len(shapes)} variants)")
    if bad:
        print("        no verdict for: " + ", ".join(bad))
    return ok


CHECKER = ".claude/skills/cascade/check_nodes.py"
# ONE SENTENCE, ONE VARIABLE. The name it writes sits on line 12 of the checker and not on line
# 10, so the advised and the silent case differ in the citation and in nothing else — a pair whose
# two halves differ in wording as well proves only that something changed.
DRIFTED = ("the schema list PLANNER_FIELDS at " + CHECKER +
           ":{} names the planner fields.")


def drifted(name, lines):
    """Cite the checker at <lines> claiming a name that lives on line 12, anchored whole-file.

    Anchored because an unanchored resolvable citation is its own RED, which would decide the
    verdict for a case about MEANING.
    """
    return cited(name, DRIFTED.format(lines), CHECKER)


DECL_FIXTURE = "prose_decl_fixture.rs"


def decl_cited(name, text):
    """Cite a minted in-repo file whose line 1 reads `pub struct IngestOutput {`.

    MINTED, not borrowed from a crate: a case that cites production code turns an unrelated
    refactor into a red suite, and this case is about the SENTENCE beside the citation, not
    about that file. An existing file is FATAL rather than reused, for the reason
    `escaping_candidate` gives.

    <text> takes the repo-relative path as its one format slot.
    -> a teardown callable; the file must outlive the checker subprocess.
    """
    def mutate(d):
        f = HERE / DECL_FIXTURE
        if f.exists():
            raise AssertionError(f"{f} already exists — a leftover from a dead run")
        f.write_text("pub struct IngestOutput {\n    pub nodes: usize,\n}\n")
        rel = str(f.relative_to(REPO))
        cited(name, text.format(rel), rel)(d)
        return lambda: f.unlink(missing_ok=True)
    return mutate


# Class tags: RB/GA = RED before this rule set, GREEN after. GG = GREEN/GREEN
# control, unaffected by it. Untagged cases below are GG controls.
RESULTS = [
    generated_field_shapes(),
    # --- the reference must be GREEN, or every RED below is meaningless ---
    case("[RB/GA] reference cascade with unblocked plan-QA twins is GREEN",
         "GREEN", lambda _d: None),

    # --- plan-QA twins carry NO blocker; build-QA twins still must ---
    case("[RB/GA] plan-QA twin carrying a blocked_by", "RED",
         lambda d: edit(d, "PC-plan-qa-proof.json",
                        lambda n: n.__setitem__("blocked_by", ["PC"])),
         needle="plan-QA twin must carry NO blocked_by"),
    case("[RB/GA] qa node whose parent is also its blocker", "RED",
         lambda d: edit(d, "PC-plan-qa-falsification.json",
                        lambda n: (n.__setitem__("parent", "PC-P0"),
                                   n.__setitem__("blocked_by", ["PC-P0"]))),
         needle="parent 'PC-P0' also appears in its own blocked_by"),
    case("[GG] build-QA twin with no blocker", "RED",
         build_twins("PC-B1", blocked=False),
         needle="must be blocked_by 'PC-B1'"),
    case("[GG] build-QA twin blocked by its target is legal", "GREEN",
         build_twins("PC-B1", blocked=True)),

    # --- DL-213: `complete` is unclaimable without build-QA twins ---
    case("build droplet complete with no build-QA", "RED", complete("PC-B1.json")),
    case("plan root complete with no build-QA", "RED", complete("cascade.json")),

    # --- §5.3: every kind:plan node needs BOTH plan-QA twins ---
    case("plan-QA twin deleted", "RED",
         lambda d: (d / "PC-plan-qa-proof.json").unlink()),
    case("plan-QA twin mistargeted", "RED",
         lambda d: edit(d, "PC-plan-qa-proof.json",
                        lambda n: n.__setitem__("target_id", "PC-B1"))),
    # AN ORPHAN LENS IS COVERAGE THAT GRADES NOTHING. This record is conforming on every other
    # axis — lens kind matches its id, phase is plan, the seal blocks on it — so it widens the
    # barrier and counts as a lens while its target does not exist. Measured GREEN, problems=0.
    case("[NEW] an additional QA record whose target_id names no node", "RED",
         lambda d: ((d / "NO-SUCH-plan-qa-proof.json").write_text(json.dumps(
             {**json.loads((d / "PC-plan-qa-proof.json").read_text()),
              "id": "NO-SUCH-plan-qa-proof", "target_id": "NO-SUCH"}, indent=2)),
             edit(d, "PC-SEAL.json",
                  lambda n: n.__setitem__(
                      "blocked_by", n["blocked_by"] + ["NO-SUCH-plan-qa-proof"]))),
         needle="NO-SUCH-plan-qa-proof: target_id 'NO-SUCH' RESOLVES TO NO RECORD"),
    # THE GUARD, WHICH MAY ONLY SAY NO: a target that DOES exist must stay green. The rule
    # resolves against the node set, so a mid-decomposition tree with all its records on disk
    # cannot be reddened by it.
    case("[NEW] a QA record whose target_id resolves is untouched", "GREEN",
         lambda d: edit(d, "PC-B1-build-qa-proof.json",
                        lambda n: n.__setitem__("target_id", "PC-B1")),
         absent="RESOLVES TO NO RECORD"),

    # --- the seal: exactly ONE confluence of kind `seal`, blocked by every plan-QA twin ---
    case("[GG] a cascade that already holds a seal gains no second one", "GREEN",
         ensure_seal),
    case("[RB/GA] cascade with no seal node", "RED",
         lambda d: (d / "PC-SEAL.json").unlink(),
         needle="has 0 seal"),
    case("[RB/GA] two seal nodes", "RED",
         lambda d: (d / "SEAL2.json").write_text(json.dumps(
             {**json.loads((d / "PC-SEAL.json").read_text()), "id": "SEAL2"}, indent=2)),
         needle="has 2 seal"),
    case("[RB/GA] a closeout carrying the seal's blockers is not a seal", "RED",
         lambda d: edit(d, "PC-SEAL.json", lambda n: n.__setitem__("kind", "closeout")),
         needle="has 0 seal"),
    case("[RB/GA] seal missing one plan-QA twin", "RED",
         lambda d: edit(d, "PC-SEAL.json",
                        lambda n: n.__setitem__("blocked_by", ["PC-plan-qa-proof"])),
         needle="missing ['PC-plan-qa-falsification']"),
    # A seal is the barrier whether or not its edges are complete, so an incomplete blocker set
    # must produce the missing-twin problem ALONE. Counting the seal only after that check could
    # `continue` past it made one cause emit a second problem asserting the cascade holds no seal
    # while the seal sits in the directory — false, and it sent a reader hunting a missing record.
    case("[RB/GA] seal missing a twin is not ALSO reported as no seal", "RED",
         lambda d: edit(d, "PC-SEAL.json",
                        lambda n: n.__setitem__("blocked_by", ["PC-plan-qa-proof"])),
         needle="missing ['PC-plan-qa-falsification']",
         absent="seal nodes, exactly one required"),
    # A twin keeping its id, target and phase but not its KIND passes as a twin while
    # dropping out of every set keyed on kind — the plan arm of the check `twin_defect`
    # already applies to the build arm.
    case("[RB/GA] plan-QA twin whose kind is not a QA lens", "RED",
         lambda d: edit(d, "PC-plan-qa-proof.json",
                        lambda n: n.__setitem__("kind", "research")),
         needle="PC-plan-qa-proof: kind is 'research', not a QA lens"),
    # SAME-LENS SUBSTITUTION. Both kinds are QA lenses, so a membership test passes a cascade
    # graded twice by one family and never by the other — the blind spot two lenses exist to
    # cover. Measured on a real directory: GREEN, zero problems.
    case("[NEW] a proof record standing in for the falsification twin", "RED",
         lambda d: edit(d, "PC-plan-qa-falsification.json",
                        lambda n: n.__setitem__("kind", "qa-proof")),
         needle="PC-plan-qa-falsification: kind is 'qa-proof' while its id names the "
                "falsification lens"),
    case("[NEW] a falsification record standing in for the proof twin", "RED",
         lambda d: edit(d, "PC-plan-qa-proof.json",
                        lambda n: n.__setitem__("kind", "qa-falsification")),
         needle="PC-plan-qa-proof: kind is 'qa-falsification' while its id names the "
                "proof lens"),
    # Coverage read off the records present cannot detect a missing record: deleting the
    # twins deletes the seal's duty to block them, and the empty seal passes.
    case("[RB/GA] seal coverage survives its plan-QA twins being deleted", "RED",
         lambda d: ([(d / f"PC-plan-qa-{l}.json").unlink()
                     for l in ("proof", "falsification")],
                    edit(d, "PC-SEAL.json", lambda n: n.__setitem__("blocked_by", []))),
         needle="missing ['PC-plan-qa-falsification', 'PC-plan-qa-proof']"),
    case("[RB/GA] seal coverage survives its plan-QA twins being re-kinded", "RED",
         lambda d: ([edit(d, f"PC-plan-qa-{l}.json",
                          lambda n: n.__setitem__("kind", "research"))
                     for l in ("proof", "falsification")],
                    edit(d, "PC-SEAL.json", lambda n: n.__setitem__("blocked_by", []))),
         needle="missing ['PC-plan-qa-falsification', 'PC-plan-qa-proof']"),
    case("[RB/GA] no build droplets and no seal is still RED", "RED",
         lambda d: ((d / "PC-SEAL.json").unlink(),
                    [edit(d, f"PC-B{i}.json",
                          lambda n: n.__setitem__("kind", "research"))
                     for i in range(1, 7)]),
         needle="has 0 seal"),

    # --- every builder must be ordered behind the seal, at any distance ---
    case("[GG] builder two hops from the seal is sealed through another builder",
         "GREEN", lambda d: edit(d, "PC-B3.json",
                                 lambda n: n.__setitem__("blocked_by", ["PC-B1"]))),
    case("[GG] builder sealed through a confluence three hops out", "GREEN",
         lambda d: edit(d, "PC-B6.json",
                        lambda n: n.__setitem__("blocked_by", ["PC-C1"]))),
    case("[RB/GA] builder not reachable from the seal at all", "RED",
         lambda d: edit(d, "PC-B1.json",
                        lambda n: n.__setitem__("blocked_by", ["PC-P0"])),
         needle="PC-B1: build droplet is not transitively blocked_by the seal"),
    # A TERMINAL droplet cannot dispatch, so the scheduling hazard this rule protects against is
    # false of it. Firing there demands that finished work be re-ordered behind a seal minted after
    # it ran. Measured: five droplets that completed on 2026-09-08 and 2026-09-09 behind a COMPLETE seal were
    # reported as barrier violations after a seal supersession two days later.
    case("[RB/GA] a COMPLETE builder off the seal's set is not a scheduling hazard", "RED",
         lambda d: (edit(d, "PC-B1.json",
                         lambda n: n.__setitem__("blocked_by", ["PC-P0"])),
                    complete("PC-B1.json")(d)),
         absent="PC-B1: build droplet is not transitively blocked_by the seal"),

    # --- a closeout waits on the build-QA twins of EVERY build droplet in its cascade ---
    case("[RB/GA] closeout naming zero build-QA twins", "RED",
         closeout(cover=[]),
         needle="closeout must be blocked_by build-QA twin 'PC-B1-build-qa-proof'"),
    case("[RB/GA] closeout naming some but not all build-QA twins", "RED",
         closeout(cover=["PC-B1-build-qa-proof", "PC-B1-build-qa-falsification"]),
         needle="closeout must be blocked_by build-QA twin 'PC-B2-build-qa-proof'"),
    case("[RB/GA] closeout naming every build's twins except one", "RED",
         closeout(skip=["PC-B6"]),
         needle="closeout must be blocked_by build-QA twin 'PC-B6-build-qa-proof'"),
    case("[GG] closeout naming both twins of every build", "GREEN", closeout()),
    case("[GG] closeout naming no twins in a cascade with no build droplets", "GREEN",
         lambda d: ([edit(d, f"PC-B{i}.json",
                          lambda n: n.__setitem__("kind", "research"))
                     for i in range(1, 7)], closeout(cover=[])(d))),

    # --- a named twin is a CLAIM: pending targets never reach require_twins ---
    case("[RB/GA] named twin whose target_id points at the wrong build", "RED",
         closeout(target_id="PC-B2"),
         needle="is not conforming — target_id is 'PC-B2', not 'PC-B1'"),
    case("[RB/GA] named twin whose qa_phase is 'plan'", "RED",
         closeout(qa_phase="plan"),
         needle="is not conforming — qa_phase is 'plan', not 'build'"),
    case("[RB/GA] named twin whose kind is not a QA lens", "RED",
         closeout(kind="research"),
         needle="is not conforming — kind is 'research', not a QA lens"),
    # The build arm reaches records the plan arm never sees: a pending target's twins are read
    # only through the closeout's coverage, so the substitution has to be refused twice.
    case("[NEW] named falsification twin carrying the proof kind", "RED",
         closeout(kind="qa-proof"),
         needle="'PC-B1-build-qa-falsification' is not conforming — kind is 'qa-proof' "
                "while its id names the falsification lens"),
    case("[NEW] named proof twin carrying the falsification kind", "RED",
         closeout(kind="qa-falsification"),
         needle="'PC-B1-build-qa-proof' is not conforming — kind is 'qa-falsification' "
                "while its id names the proof lens"),
    # NEITHER arm reaches a PENDING build's twins: require_twins runs on plan targets and
    # `complete` ones, twin_defect only on a closeout's blockers. With no closeout in the
    # cascade the substitution is read by nothing at all and certifies GREEN.
    case("[NEW] pending build's falsification twin carrying the proof kind, no closeout",
         "RED",
         lambda d: edit(d, "PC-B1-build-qa-falsification.json",
                        lambda n: n.__setitem__("kind", "qa-proof")),
         needle="PC-B1-build-qa-falsification: kind is 'qa-proof' while its id names the "
                "falsification lens"),
    case("[NEW] pending build's proof twin carrying the falsification kind, no closeout",
         "RED",
         lambda d: edit(d, "PC-B1-build-qa-proof.json",
                        lambda n: n.__setitem__("kind", "qa-falsification")),
         needle="PC-B1-build-qa-proof: kind is 'qa-falsification' while its id names the "
                "proof lens"),

    # --- §5.5 seams: all three refs required; empty list legal ---
    case("empty seams[] is legal", "GREEN", seams("PC-B1.json", [])),
    case("complete seam is legal", "GREEN",
         seams("PC-B1.json", [{"producer_ref": "a.rs:1",
                               "consumer_ref": "b.rs:2",
                               "wire_ref": "c.rs:3"}])),
    case("seam missing wire_ref", "RED",
         seams("PC-B1.json", [{"producer_ref": "a.rs:1",
                               "consumer_ref": "b.rs:2"}])),

    # --- DL-212: a FAILED verdict may not be laundered into `complete` ---
    # The seal was prose only: a QA node marked complete while carrying a
    # refuting verdict left its dependents structurally unblocked, and the
    # checker was GREEN through it. Comments do not bound execution.
    # The guard stays; only what it TELLS the caller changed. Routing a refuting
    # round to `failed` seals the cascade shut, so the diagnostic must name
    # comments[]+`pending`, and the needle pins that it does.
    case("[RB/GA] qa node complete with a refuting verdict still REDs, "
         "and routes the refutation to comments[]", "RED",
         lambda d: edit(d, "PC-plan-qa-proof.json",
                        lambda n: (n.__setitem__("status", "complete"),
                                   n.__setitem__("outcome", {
                                       "verdict": "not supported",
                                       "evidence": [], "ts": "2026-08-09"}))),
         needle="Record the refutation in comments[] and leave status 'pending'"),
    case("[GG] qa node complete with a sealing verdict is legal", "GREEN",
         lambda d: edit(d, "PC-plan-qa-proof.json",
                        lambda n: (n.__setitem__("status", "complete"),
                                   n.__setitem__("outcome", {
                                       "verdict": "supported",
                                       "evidence": ["ran it"], "ts": "2026-08-09"})))),
    case("qa node complete with no outcome at all", "RED",
         lambda d: edit(d, "PC-plan-qa-proof.json",
                        lambda n: n.__setitem__("status", "complete"))),

    # --- prose anchors: objective/acceptance bind execution, so they get the
    # structured field's bar. Two round-4 defects hid here — an anchor corrected
    # in context_blocks and left wrong in the sentence above it. ---
    case("prose cites a nonexistent file", "RED",
         prose("PC-B1.json", "see crates/hylla-nope/src/ghost.rs:12")),
    case("prose cites a line past EOF", "RED",
         prose("PC-B1.json", "see crates/hylla-model/src/ids.rs:999999")),
    case("prose cites an ambiguous bare basename", "RED",
         prose("PC-B1.json", "the predicate at apply.rs:1613")),
    case("prose cites a qualified, in-range line", "GREEN",
         cited("PC-B1.json",
               "the predicate at crates/hylla-storage-libsql/src/apply.rs:1613",
               "crates/hylla-storage-libsql/src/apply.rs")),
    # A left boundary wide enough for a dot-directory is also wide enough for `..`,
    # so the escape case is measured beside the cases that motivate the widening.
    case("[RB/GA] prose cites an in-range path under a dot-directory", "GREEN",
         prose("PC-B1.json", "the checker at .claude/skills/cascade/check_nodes.py:1")),
    case("[RR] prose cites a nonexistent dot-directory path", "RED",
         prose("PC-B1.json", "the hook at .claude/hooks/ghost_gate.py:12"),
         needle="'.claude/hooks/ghost_gate.py:12' — NO SUCH FILE"),
    case("[RB/GA] dot-directory path ending a sentence", "GREEN",
         prose("PC-B1.json", "See .claude/skills/cascade/check_nodes.py:1."),),
    case("[RB/GA] dot-directory path behind a markdown bullet", "GREEN",
         prose("PC-B1.json", "- .claude/skills/cascade/check_nodes.py:1")),
    case("[GG] repo-relative './' path stays bounds-checked", "RED",
         prose("PC-B1.json", "see ./docs/CASCADE_METHODOLOGY.md:999999"),
         needle="stale prose anchor"),
    case("[GG] repo-relative './' path in range is legitimate", "GREEN",
         cited("PC-B1.json", "see ./docs/CASCADE_METHODOLOGY.md:880",
               "docs/CASCADE_METHODOLOGY.md")),
    # Out-and-back: `../main/SPEC.md` leaves the repo and returns to it, so it is an
    # ANCHOR, and 999999 is past EOF. It was GREEN only while nothing captured a leading `..`.
    case("[RB/GA] leading '../' resolving back inside is bounds-checked, not exempt", "RED",
         prose("PC-B1.json", f"see ../{REPO.name}/SPEC.md:999999"),
         needle="stale prose anchor"),
    # A shape PROSE_REF never captures skips existence, bounds AND containment. CB_REF
    # captures both of these, so an uncaptured prose head is also a PROSE/CB asymmetry.
    case("[RB/GA] leading '../' escaping the repo is named as an escape", "RED",
         prose("PC-B1.json", "see ../GROUNDING_MOMENTS.md:5"),
         needle="'../GROUNDING_MOMENTS.md:5' — ESCAPES THE REPOSITORY"),
    case("[RB/GA] absolute path outside the repo is named as an escape", "RED",
         prose("PC-B1.json", "see /etc/hosts.md:5"),
         needle="'/etc/hosts.md:5' — ESCAPES THE REPOSITORY"),
    # Both symlink-root cases are CONTROLS against the string-prefix repair ONLY, which calls a
    # real in-repo file an escape whenever the spelling of its root differs from REPO's. NEITHER
    # can witness containment existing: `REPO / <absolute path>` discards the left operand, so
    # with no containment check at all the path is a plain in-range file and both verdicts are
    # unchanged. The case below them is the one that fails when containment is deleted.
    #
    # The differing spelling is a SYMLINK, never a lowercased root: case folding is a property of
    # the checkout's filesystem, so on a case-sensitive one the lowercased path stops resolving
    # and both controls assert the wrong thing. A symlink resolves identically everywhere.
    case("[CTRL-prefix] in-repo file reached through an outside symlink is an anchor, "
         "not an escape",
         "RED", repo_via_symlink("PC-B1.json", 999999), needle="stale prose anchor"),
    case("[CTRL-prefix] in-repo file reached through an outside symlink, in range, is GREEN",
         "GREEN", repo_via_symlink("PC-B1.json", 5)),
    # Identity is the only oracle that can name this: the path opens normally through
    # `REPO / <absolute path>`, in range, on the same case-insensitive route the two
    # controls ride. Delete containment and it certifies an OUTSIDE file GREEN.
    case("[RB/GA] lowercased absolute path OUTSIDE the repo is still an escape", "RED",
         prose("PC-B1.json",
               f"see {str(REPO.parent).lower()}/GROUNDING_MOMENTS.md:5"),
         needle="GROUNDING_MOMENTS.md:5' — ESCAPES THE REPOSITORY"),
    case("[GG] absolute in-repo path in range is GREEN", "GREEN",
         cited("PC-B1.json", f"see {REPO}/SPEC.md:5", "SPEC.md")),
    # A leading `../` is guarded by the regex, but the body class admits `.` and `/`
    # throughout, so an INTERIOR `..` reaches _resolve and read a file outside the repo.
    case("[RB/GA] interior '..' escaping the repo is named as an escape", "RED",
         prose("PC-B1.json", "see .claude/../../GROUNDING_MOMENTS.md:5"),
         needle="'.claude/../../GROUNDING_MOMENTS.md:5' — ESCAPES THE REPOSITORY"),
    case("[GG] interior '..' that stays inside the repo is still an anchor", "GREEN",
         cited("PC-B1.json", "see docs/../SPEC.md:5", "docs/../SPEC.md")),
    # A capture glued to a longer run is a PARTIAL path. Past-EOF is what makes the case
    # discriminating: the RED it used to produce could only come from binding the tail to
    # the real in-repo SPEC.md, so GREEN here is the wrong bind being gone, not absence.
    case("[RB/GA] partial capture off an outside path does not bind the in-repo tail",
         "GREEN", prose("PC-B1.json", "see /tmp/foo+SPEC.md:999999")),
    case("[RB/GA] partial capture naming nothing in the repo is discarded silently",
         "GREEN", prose("PC-B1.json", "see /tmp/foo+ghost_not_in_this_repo.md:5")),
    # The RIGHT edge, mirroring the two above. Past-EOF is again what discriminates: the RED
    # this used to produce could only come from binding a real file out of a string that is
    # not a citation, so GREEN is the wrong bind gone.
    case("[RB/GA] partial capture glued to a trailing word does not bind the in-repo file",
         "GREEN", prose("PC-B1.json", "see SPEC.md:999999junk")),
    case("[RB/GA] right-edge partial naming nothing in the repo is discarded silently",
         "GREEN", prose("PC-B1.json", "see ghost_not_in_this_repo.md:5junk")),
    # GUARDS on that discard: trailing punctuation is prose AROUND a citation, so a
    # right-edge test wide enough to swallow it turns a false RED into a false GREEN.
    # The hyphen is the `:200-204` range style, which over half the live refs use.
    case("[GG] full-stop-terminated ref is still bounds-checked", "RED",
         prose("PC-B1.json", "see SPEC.md:999999."), needle="stale prose anchor"),
    case("[GG] range-style ref with a trailing hyphen is still bounds-checked", "RED",
         prose("PC-B1.json", "see SPEC.md:999999-1000000"), needle="stale prose anchor"),
    # A range is TWO line numbers and PROSE_REF captures only the first, so the whole range is
    # this rule's: the claim rule skips any citation it cannot bound. `problems=1` is the oracle
    # — naming the message alone cannot tell one report from two, and one cause must not produce
    # two lines. The pair below observes ONE operand of `max(start, end)` each: the reversed
    # range is the only shape whose START alone overruns, so without it a bounds test reading the
    # END only passes every case in this suite.
    case("[SE-B34] a range whose END is past EOF is reported by the resolution rule", "RED",
         drifted("PC-B2.json", "10-99999"),
         needle=["problems=1", "stale prose anchor",
                 f"acceptance cites '{CHECKER}:10-99999' but that file has only"],
         absent="the name written next"),
    case("[SE-B35] a REVERSED range whose start alone is past EOF is reported", "RED",
         drifted("PC-B2.json", "99999-10"),
         needle=["problems=1", "stale prose anchor",
                 f"acceptance cites '{CHECKER}:99999-10' but that file has only"],
         absent="the name written next"),
    case("[SE-B34] GUARD a range whose START is past EOF is still reported ONCE", "RED",
         drifted("PC-B2.json", "99999-100000"),
         needle=["problems=1", "stale prose anchor"],
         absent="the name written next"),
    # 24 live refs sit behind a parenthesis; a boundary set without it stops checking them.
    case("[GG] parenthesised ref is still bounds-checked", "RED",
         prose("PC-B1.json",
               "the predicate (crates/hylla-storage-libsql/src/apply.rs:999999)"),
         needle="stale prose anchor"),

    # --- context_block anchors reach the filesystem by two more routes than _resolve's
    # `REPO / name`: the whole-file branch, and the bare-basename rglob every branch shares.
    # An rglob candidate lives under REPO by NAME and may still be a symlink pointing out. ---
    case("[RB/GA] whole-file context_block escaping the repo is named as an escape", "RED",
         anchor("PC-B1.json", ".claude/../../GROUNDING_MOMENTS.md"),
         needle="'.claude/../../GROUNDING_MOMENTS.md' — ESCAPES THE REPOSITORY"),
    case("[RB/GA] bare basename whose only rglob candidate symlinks outside the repo",
         "RED", escaping_candidate("PC-B1.json", f"{ESCAPE_LINK}:5"),
         needle=f"'{ESCAPE_LINK}:5' — ESCAPES THE REPOSITORY"),
    case("[RB/GA] whole-file bare basename is not rescued by the escaping candidate",
         "RED", escaping_candidate("PC-B1.json", ESCAPE_LINK),
         needle=f"'{ESCAPE_LINK}' — ESCAPES THE REPOSITORY"),
    case("[GG] whole-DIRECTORY anchor still resolves", "GREEN",
         anchor("PC-B1.json", ".claude/skills/cascade")),
    case("[GG] whole-file anchor with interior '..' staying inside still resolves",
         "GREEN", anchor("PC-B1.json", "docs/../SPEC.md")),
    case("[GG] whole-file anchor naming nothing is still NO SUCH PATH", "RED",
         anchor("PC-B1.json", "docs/ghost_dir_that_is_not_here"),
         needle="'docs/ghost_dir_that_is_not_here' — NO SUCH PATH"),

    # --- anchor_text: existence and bounds certify a ref that RESOLVES while describing
    # something else. OPTIONAL by construction — every case above appends a block without
    # it and stays on the old verdict, which is the zero-migration property. ---
    case("[RB/GA] anchor_text absent from the cited line", "RED",
         anchor("PC-B1.json", ".claude/skills/cascade/check_nodes.py:1",
                "def _anchor_miss"),
         needle="pointing at code it does not describe"),
    case("[RB/GA] anchor_text present on the cited line", "GREEN",
         anchor("PC-B1.json", ".claude/skills/cascade/check_nodes.py:1",
                "#!/usr/bin/env python3")),
    # Line 2 by language rule: the module docstring is the first statement, under the shebang.
    case("[GG] anchor_text found anywhere in the cited RANGE", "GREEN",
         anchor("PC-B1.json", ".claude/skills/cascade/check_nodes.py:1-2",
                "Validate a cascade node directory")),
    case("[GG] anchor_text absent from the whole cited RANGE", "RED",
         anchor("PC-B1.json", ".claude/skills/cascade/check_nodes.py:1-10",
                "def _anchor_miss"),
         needle="pointing at code it does not describe"),

    # --- an anchor_text the checker CANNOT compare is rejected, never dropped: a ref with
    # no line range has nothing to read, and a value no comparison accepts enforces nothing,
    # while its author believes both are enforced. Absent KEY stays untouched. ---
    case("[RB/GA] whole-FILE ref carrying anchor_text", "RED",
         anchor("PC-B1.json", "SPEC.md", "Storage trait"),
         needle="anchor_text"),
    case("[RB/GA] whole-DIRECTORY ref carrying anchor_text", "RED",
         anchor("PC-B1.json", ".claude/skills/cascade", "check_nodes.py"),
         needle="anchor_text"),
    case("[GG] whole-file ref with NO anchor_text key stays GREEN", "GREEN",
         anchor("PC-B1.json", "SPEC.md")),
    case("[RB/GA] EMPTY anchor_text", "RED",
         anchor("PC-B1.json", ".claude/skills/cascade/check_nodes.py:1", ""),
         needle="EMPTY anchor_text"),
    # Whitespace satisfies the emptiness rationale identically while passing it: a lone
    # space is a substring of nearly every range, so it certifies whatever it is pointed
    # at. The two cases below range over the shapes falsiness cannot see, and each pins
    # the EMPTINESS diagnosis — a tab-only anchor already reddened under the COMPARISON,
    # which reads as a mis-anchored ref and sends its author to re-derive a correct line.
    case("[RB/GA] anchor_text that is a single space", "RED",
         anchor("PC-B1.json", ".claude/skills/cascade/check_nodes.py:1", " "),
         needle="EMPTY anchor_text",
         absent="pointing at code it does not describe"),
    case("[RB/GA] anchor_text that is only a tab and a newline", "RED",
         anchor("PC-B1.json", ".claude/skills/cascade/check_nodes.py:1", "\t\n"),
         needle="EMPTY anchor_text",
         absent="pointing at code it does not describe"),
    # GUARD, paired: stripping must not become an excuse to stop comparing. The GREEN
    # proves a padded anchor still BINDS to its line; the RED beside it proves the
    # comparison still RUNS on the stripped bytes, which a skip would pass.
    case("[RB/GA] padded anchor_text still matches its line", "GREEN",
         anchor("PC-B1.json", ".claude/skills/cascade/check_nodes.py:1",
                "  #!/usr/bin/env python3  ")),
    case("[GG] padded anchor_text absent from its line still fails the compare", "RED",
         anchor("PC-B1.json", ".claude/skills/cascade/check_nodes.py:1",
                "  def _anchor_miss  "),
         needle="pointing at code it does not describe"),
    case("[RB/GA] anchor_text that is an int", "RED",
         anchor("PC-B1.json", ".claude/skills/cascade/check_nodes.py:1", 123),
         needle="anchor_text of type int"),
    case("[RB/GA] anchor_text that is a list", "RED",
         anchor("PC-B1.json", ".claude/skills/cascade/check_nodes.py:1", ["x"]),
         needle="anchor_text of type list"),
    case("[RB/GA] anchor_text that is null", "RED",
         anchor("PC-B1.json", ".claude/skills/cascade/check_nodes.py:1", None),
         needle="anchor_text of type NoneType"),

    # --- THE ADVISORY: a line-numbered 'existing' ref carrying no anchor_text. The verdict must
    # stay GREEN in every direction, because an advisory that moved the exit code would redden
    # most directories at once and stop being read. The reference fixture is the control: its one
    # block IS anchored, so an advisory in the baseline would mean the rule fires on everything. ---
    case("[SE-B27a] the reference fixture emits no unanchored-ref advisory", "GREEN",
         lambda _d: None, absent="with NO anchor_text"),
    case("[SE-B27a] an unanchored existing line ref on a dispatchable record is ADVISED",
         "GREEN",
         anchor("PC-B2.json", ".claude/skills/cascade/check_nodes.py:100"),
         needle=["ADVISORY: PC-B2: context_block cites "
                 "'.claude/skills/cascade/check_nodes.py:100' with NO anchor_text",
                 "RESULT: GREEN"]),
    case("[SE-B27a] a RANGE with no anchor_text is advised too", "GREEN",
         anchor("PC-B2.json", ".claude/skills/cascade/check_nodes.py:100-140"),
         needle="with NO anchor_text"),
    # GUARDS. A whole-file ref has no line range to read and 'new' names bytes that do not exist,
    # and BOTH are already REJECTED for carrying an anchor_text — advising them would make this
    # rule contradict that one.
    case("[SE-B27a] GUARD a whole-file ref with no anchor_text stays SILENT", "GREEN",
         anchor("PC-B2.json", ".claude/skills/cascade/check_nodes.py"),
         absent="with NO anchor_text"),
    case("[SE-B27a] GUARD an anchor_state 'new' line ref stays SILENT", "GREEN",
         block("PC-B2.json", ref="crates/hylla-model/src/ghost.rs:1", anchor_state="new"),
         absent="with NO anchor_text"),
    # A finished node dispatches nobody, so its refs are historical record and the duty is
    # unpayable — `paths` and `context_blocks` are create-only.
    case("[SE-B27a] GUARD a FAILED record is not advised", "GREEN",
         lambda d: (edit(d, "PC-B2.json",
                         lambda n: n.__setitem__("status", "failed")),
                    anchor("PC-B2.json", ".claude/skills/cascade/check_nodes.py:100")(d)),
         absent="with NO anchor_text"),
    # RED for the build-QA-at-complete rule, which is the point: the advisory must be absent even
    # while another rule speaks, so the case pins the diagnosis it wants alongside the one it does not.
    case("[SE-B27a] GUARD a COMPLETE record is not advised", "RED",
         lambda d: (complete("PC-B2.json")(d),
                    anchor("PC-B2.json", ".claude/skills/cascade/check_nodes.py:100")(d)),
         absent="with NO anchor_text"),

    # --- THE PROSE ADVISORY: a citation that resolves and sits in range while the name written
    # beside it is not in those bytes. GREEN in every direction, same reason as the anchor
    # advisory. The pair below is the whole oracle: identical sentence, one line apart. ---
    case("[SE-B28] a prose citation whose lines do NOT carry the name beside it is ADVISED",
         "GREEN", drifted("PC-B2.json", 10),
         needle=[f"ADVISORY: PC-B2: acceptance cites '{CHECKER}:10' beside 'PLANNER_FIELDS'",
                 "RESULT: GREEN"]),
    case("[SE-B28] the same sentence citing the line that DOES carry it stays SILENT", "GREEN",
         drifted("PC-B2.json", 12), absent="beside 'PLANNER_FIELDS'"),
    # A range is a reading window: the name may sit anywhere inside it, so a range that misses it
    # and a range that spans it must part company here too.
    case("[SE-B28] a RANGE that excludes the name is advised on the whole range", "GREEN",
         drifted("PC-B2.json", "9-11"),
         needle=f"acceptance cites '{CHECKER}:9-11' beside 'PLANNER_FIELDS'"),
    case("[SE-B28] a RANGE that spans the name stays SILENT", "GREEN",
         drifted("PC-B2.json", "10-12"), absent="beside 'PLANNER_FIELDS'"),
    # A record refers to a method by its qualified name where the file declares it bare, so a
    # literal compare accuses a correct citation. The RED beside it proves the retry only
    # accepts more: a qualified name whose tail is absent is still advised.
    case("[SE-B28] GUARD a QUALIFIED name is matched on its tail", "GREEN",
         cited("PC-B2.json",
               "the schema list Schema::PLANNER_FIELDS at " + CHECKER +
               ":12 names the planner fields.", CHECKER),
         absent="the name written next"),
    case("[SE-B28] a qualified name whose TAIL is absent is still advised", "GREEN",
         cited("PC-B2.json",
               "the schema list Schema::PLANNER_FIELDS at " + CHECKER +
               ":10 names the planner fields.", CHECKER),
         needle="beside 'Schema::PLANNER_FIELDS'"),
    # WHAT THE RULE CANNOT CATCH, locked so the honesty of the claim is mechanical: an ordinary
    # English word beside a citation is not a name, and a rule that treated it as one would
    # accuse every sentence in the corpus.
    case("[SE-B28] GUARD a citation with no extractable name is NOT advised", "GREEN",
         cited("PC-B2.json",
               "the checker at " + CHECKER + ":10 bounds-checks every ref it can parse.",
               CHECKER),
         absent="the name written next"),
    # Existence belongs to the resolution rule, and one cause must not produce two lines. A
    # fixture literal quoted as INPUT is a path that does not exist, never a drifted anchor.
    case("[SE-B28] GUARD a synthetic nonexistent path is not advised by THIS rule", "RED",
         prose("PC-B2.json", "fn ghost at crates/hylla-nope/src/ghost.rs:12 is a fixture input."),
         needle="NO SUCH FILE", absent="the name written next"),
    case("[SE-B28] GUARD an out-of-bounds citation is reported ONCE, by the bounds rule", "RED",
         drifted("PC-B2.json", 999999),
         needle="stale prose anchor", absent="the name written next"),
    # A finished node dispatches nobody, so its citations are historical record — the same scope
    # ruling the anchor advisory carries, and RED beside GREEN so the guard is not read off a
    # verdict that happens to agree.
    case("[SE-B28] GUARD a FAILED record is not advised", "GREEN",
         lambda d: (edit(d, "PC-B2.json", lambda n: n.__setitem__("status", "failed")),
                    drifted("PC-B2.json", 10)(d)),
         absent="the name written next"),
    case("[SE-B28] GUARD a COMPLETE record is not advised", "RED",
         lambda d: (complete("PC-B2.json")(d), drifted("PC-B2.json", 10)(d)),
         absent="the name written next"),

    # --- THE FALSE ACCUSATION: a citation whose own quoted bytes prove it right. Every candidate
    # takes ONE shape test, so neither a word after a declaration keyword nor a run inside
    # backticks bypasses it. Each silent case is paired with a control differing in ONE word, because
    # a silence proves nothing while the citation, the bounds or the rule might be dead. ---
    case("[SE-B33] a DECL keyword does NOT make an English word a name", "GREEN",
         decl_cited("PC-B2.json",
                    "The IngestOutput struct opens at {}:1 and the field list follows."),
         absent="the name written next"),
    case("[SE-B33] CONTROL the same citation with a code-shaped name still fires", "GREEN",
         decl_cited("PC-B2.json",
                    "The schema list PLANNER_FIELDS at {}:1 names the planner fields."),
         needle="beside 'PLANNER_FIELDS'"),
    # A backticked run exempt from the shape test makes a path a symbol.
    # RED for the resolution rule, which is where a nonexistent path belongs. The quoted basename
    # is deliberately unfindable: a real one resolves by rglob and the case would then rest on a
    # live record this suite does not own.
    case("[SE-B33] a backticked PATH is not a name", "RED",
         cited("PC-B2.json",
               "See " + CHECKER + ":10 `TP-2-Z-ghost.json:51` carries the same claim.", CHECKER),
         needle="NO SUCH FILE", absent="the name written next"),
    case("[SE-B33] CONTROL a backticked SYMBOL beside a wrong line still fires", "GREEN",
         cited("PC-B2.json", "See " + CHECKER + ":10 `PLANNER_FIELDS` is the schema list.",
               CHECKER),
         needle="beside 'PLANNER_FIELDS'"),
    # `_WORD` splits `fusion/mod.rs:109` into `fusion`, `mod`, `rs`, so a declaration-keyword route
    # makes that `rs` the name of whatever citation comes NEXT in the comma list. A citation
    # fragment must never seed the citation after it.
    case("[SE-B33] a preceding citation's `mod.rs` does not seed the next one", "GREEN",
         lambda d: (prose("PC-B2.json", "See crates/hylla-workflow/src/fusion/mod.rs:109, " +
                          CHECKER + ":10 for the seam.")(d),
                    anchor("PC-B2.json", CHECKER)(d),
                    anchor("PC-B2.json", "crates/hylla-workflow/src/fusion/mod.rs")(d)) and None,
         absent="the name written next"),
    # The right-side fallback reads the words AFTER a parenthetical citation, where a proper noun
    # and a pluralised acronym read as camel case. An interior capital must open a lowercase run.
    case("[SE-B33] a camelCase proper noun after a citation is not a name", "GREEN",
         cited("PC-B2.json",
               "The engine is documented (see " + CHECKER + ":10) SQLite is the store.", CHECKER),
         absent="the name written next"),
    case("[SE-B33] CONTROL the right-side fallback still binds a code-shaped name", "GREEN",
         cited("PC-B2.json",
               "The engine is documented (see " + CHECKER + ":10) PLANNER_FIELDS is the store.",
               CHECKER),
         needle="beside 'PLANNER_FIELDS'"),
    # An acronym whose capitals open only DIGITS is a backlog or cascade tag, and the file beside
    # it is never going to contain it — so binding one accuses a citation whose claim is a TAG.
    # The control differs by a single character: the lower-case letter that makes a camel word.
    case("[SE-B35] a capital opening only digits is not a name", "GREEN",
         cited("PC-B2.json", "AF7 at " + CHECKER + ":10 names the deferral.", CHECKER),
         absent="the name written next"),
    case("[SE-B35] CONTROL one lower-case letter after those digits binds it", "GREEN",
         cited("PC-B2.json", "AF7a at " + CHECKER + ":10 names the deferral.", CHECKER),
         needle="beside 'AF7a'"),
    case("[SE-B35] a letter-digit-letter-digit tag is not a name either", "GREEN",
         cited("PC-B2.json", "E4C0 at " + CHECKER + ":10 names the fixture.", CHECKER),
         absent="the name written next"),
    # Two of the four shape disjuncts accept MORE than camel case, so deleting either is SILENT
    # unless a case binds through it alone. Neither name below carries `_` and neither is camel:
    # only the `::` and only the trailing `()` make them names.
    case("[SE-B35] CONTROL a qualified name binds through the `::` disjunct alone", "GREEN",
         cited("PC-B2.json",
               "the entry Cascade::standard at " + CHECKER + ":10 names the cascade.", CHECKER),
         needle="beside 'Cascade::standard'"),
    case("[SE-B35] CONTROL a call binds through the `()` disjunct alone", "GREEN",
         cited("PC-B2.json", "See " + CHECKER + ":10 run() is the entry point.", CHECKER),
         needle="beside 'run()'"),
    # THE ACCEPT SIDE OF THE CAMEL TEST, one case per shape, because a shape no case names is
    # silenced by a one-character narrowing with the suite still green. Each of these carries a
    # capital run that reaches no lower-case letter — `U32`, `U64`, `64`, `7a`, `2` — beside a run
    # that does, which is the whole of what separates a name from a tag.
    case("[SE-B36] a trailing capital-plus-digits run does not unname NonZeroU32", "GREEN",
         cited("PC-B2.json", "NonZeroU32 at " + CHECKER + ":10 names the width.", CHECKER),
         needle="beside 'NonZeroU32'"),
    case("[SE-B36] AtomicU64 is a name", "GREEN",
         cited("PC-B2.json", "AtomicU64 at " + CHECKER + ":10 names the counter.", CHECKER),
         needle="beside 'AtomicU64'"),
    case("[SE-B36] a digit run inside a word does not unname Utf8Error", "GREEN",
         cited("PC-B2.json", "Utf8Error at " + CHECKER + ":10 names the failure.", CHECKER),
         needle="beside 'Utf8Error'"),
    case("[SE-B36] a lower-case initial does not unname xxHash64", "GREEN",
         cited("PC-B2.json", "xxHash64 at " + CHECKER + ":10 names the digest.", CHECKER),
         needle="beside 'xxHash64'"),
    case("[SE-B36] Foo2Bar is a name", "GREEN",
         cited("PC-B2.json", "Foo2Bar at " + CHECKER + ":10 names the adapter.", CHECKER),
         needle="beside 'Foo2Bar'"),
    case("[SE-B36] RunDir is a name", "GREEN",
         cited("PC-B2.json", "RunDir at " + CHECKER + ":10 names the directory.", CHECKER),
         needle="beside 'RunDir'"),
    case("[SE-B36] IngestOutput is a name", "GREEN",
         cited("PC-B2.json", "IngestOutput at " + CHECKER + ":10 names the result.", CHECKER),
         needle="beside 'IngestOutput'"),
    # The silenced class in full: every capital run is capitals-and-digits, so the token is a tag
    # and the cited file is never going to hold it.
    case("[SE-B36] MV3 is a tag", "GREEN",
         cited("PC-B2.json", "MV3 at " + CHECKER + ":10 names the unit.", CHECKER),
         absent="the name written next"),
    case("[SE-B36] FE3B is a tag", "GREEN",
         cited("PC-B2.json", "FE3B at " + CHECKER + ":10 names the unit.", CHECKER),
         absent="the name written next"),
    case("[SE-B36] HTTP2 is a tag", "GREEN",
         cited("PC-B2.json", "HTTP2 at " + CHECKER + ":10 names the protocol.", CHECKER),
         absent="the name written next"),
    case("[SE-B36] G12 is a tag", "GREEN",
         cited("PC-B2.json", "G12 at " + CHECKER + ":10 names the milestone.", CHECKER),
         absent="the name written next"),
    # A LOWER-CASE head run is no capital run, so the demand that SOME capital reach a lower-case
    # letter is the only thing keeping this one silent — every other silence case here carries no
    # lower-case letter at all, and would stay silent with that demand relaxed to any lower-case.
    case("[SE-B37] fpsP95 is a tag: its lower-case head run is no capital run", "GREEN",
         cited("PC-B2.json", "fpsP95 at " + CHECKER + ":10 names the metric.", CHECKER),
         absent="the name written next"),
    # A capital opening NOTHING is not a run, which is what keeps ordinary English out. Both of
    # these satisfy the lower-case demand and must still fail the shape.
    case("[SE-B36] a capitalised English word is not a name", "GREEN",
         cited("PC-B2.json", "Default at " + CHECKER + ":10 names the value.", CHECKER),
         absent="the name written next"),
    case("[SE-B36] a pluralised acronym is not a name", "GREEN",
         cited("PC-B2.json", "INSERTs at " + CHECKER + ":10 name the writes.", CHECKER),
         absent="the name written next"),
    # THE FOUR SHAPE TESTS ARE ALTERNATIVES, so a tag carrying any of the other three IS a name —
    # the docs say so, and a universal nothing executes is where the false one hides.
    case("[SE-B36] a tag carrying `_` binds through the underscore alternative", "GREEN",
         cited("PC-B2.json", "AF7_MAX at " + CHECKER + ":10 names the cap.", CHECKER),
         needle="beside 'AF7_MAX'"),
    case("[SE-B36] a tag carrying call parens binds through them", "GREEN",
         cited("PC-B2.json", "See " + CHECKER + ":10 AF7() is the entry point.", CHECKER),
         needle="beside 'AF7()'"),
    case("[SE-B36] an all-caps qualified name binds through `::`", "GREEN",
         cited("PC-B2.json", "HTTP::GET at " + CHECKER + ":10 names the route.", CHECKER),
         needle="beside 'HTTP::GET'"),

    # --- carried residuals of the anchor_text comparison itself ---
    # The message must name the bytes the run SEARCHED FOR. Naming the raw field sends the author
    # to re-derive against a string that was never compared.
    case("[SE-B27a] the miss message quotes the STRIPPED needle, not the raw field", "RED",
         anchor("PC-B1.json", ".claude/skills/cascade/check_nodes.py:1",
                "  def _anchor_miss  "),
         needle="expecting 'def _anchor_miss'",
         absent="expecting '  def _anchor_miss  '"),
    # Unbounded author text in a diagnosis buries every other line of the run it is reported in.
    case("[SE-B27a] an over-long empty anchor_text is truncated in its own message", "RED",
         anchor("PC-B1.json", ".claude/skills/cascade/check_nodes.py:1", " " * 300),
         needle="EMPTY anchor_text", absent=" " * 161),
    # str.strip() knows nothing about zero-width code points, so a needle made only of those is
    # present bytes to the comparison and certifies whatever range it is pointed at.
    case("[SE-B27a] an anchor_text of only zero-width code points is EMPTY, not a match", "RED",
         anchor("PC-B1.json", ".claude/skills/cascade/check_nodes.py:1",
                "​﻿⁠"),
         needle="EMPTY anchor_text"),
    # A ref carrying an interior newline matches the structured pattern NOWHERE, so existence,
    # bounds, emptiness and the comparison each skip it in silence unless something reports it.
    case("[SE-B27a] a ref with an interior newline is REPORTED, never skipped", "RED",
         anchor("PC-B1.json", ".claude/skills/cascade/check_nodes.py:1\nand more:2",
                "#!/usr/bin/env python3"),
         needle="is UNPARSEABLE as 'path' or 'path:start-end'"),

    # --- the three shapes that reached the END of validation with anchor_text uncompared and
    # nothing reported. A block with no ref is the worst: the MISSING key was silent too. ---
    case("[RB/GA] context_block with NO ref key at all", "RED",
         block("PC-B1.json", anchor_state="existing", anchor_text="def _anchor_miss"),
         needle="context_block has no usable ref (got None)"),
    case("[RB/GA] context_block whose ref is only whitespace", "RED",
         block("PC-B1.json", ref="   ", anchor_state="existing",
               anchor_text="def _anchor_miss"),
         needle="context_block has no usable ref (got '   ')"),
    case("[RB/GA] anchor_state 'new' carrying an anchor_text", "RED",
         block("PC-B1.json", ref="crates/hylla-model/src/ghost.rs:1",
               anchor_state="new", anchor_text="fn not_written_yet"),
         needle="anchor_state 'new' yet carries anchor_text"),
    # anchor_state 'new' is EXEMPT from existence and bounds by definition, and stays so.
    case("[GG] anchor_state 'new' with a ref and no anchor_text stays GREEN", "GREEN",
         block("PC-B1.json", ref="crates/hylla-model/src/ghost.rs:1",
               anchor_state="new")),

    case("comments are EXEMPT — the append-only audit trail is not rewritten "
         "to satisfy a checker", "GREEN",
         lambda d: edit(d, "PC-B1.json", lambda n: n["comments"].append(
             {"ts": "2026-08-09", "author": "orchestrator",
              "body": "withdrawn claim about ghost.rs:99999"}))),

    # --- schema integrity ---
    case("unknown key rejected", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__("bogus", 1))),
    case("required key absent (unknowns) rejected", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: n.pop("unknowns"))),
    case("empty unknowns[] is legal", "GREEN",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__("unknowns", []))),

    # --- PRESENCE IS NOT TYPE. Every consumer reads a schema list as `or []`, so a non-list
    # collapses to empty and each rule keyed on the field is skipped over a record that
    # validated. Measured GREEN with problems=0 on unknowns, acceptance and context_blocks
    # null; each field/value pair at A CRASH IS NOT A RED SUITE below killed the run with NO
    # verdict printed. ---
    *[case(f"[NEW] {field} is null, not a list", "RED",
           lambda d, f=field: edit(d, "PC-B1.json", lambda n: n.__setitem__(f, None)),
           needle=f"PC-B1: '{field}' is NoneType, not a list")
      for field in ("unknowns", "acceptance", "context_blocks", "blocked_by",
                    "seams", "comments", "paths", "crates", "validation_plan")],
    # The container route the anchor rules sit behind: any falsy non-list reads as [].
    *[case(f"[NEW] context_blocks is {val!r}, not a list", "RED",
           lambda d, v=val: edit(d, "PC-B1.json",
                                 lambda n: n.__setitem__("context_blocks", v)),
           needle=f"PC-B1: 'context_blocks' is {type(val).__name__}, not a list")
      for val in ({}, "", False, 0)],
    # A str is ITERABLE, so it is not skipped — it is read one character at a time. The needle
    # pins the type message; `absent` pins that the per-letter nonsense is gone.
    case("[NEW] blocked_by is a bare id string, not a list", "RED",
         lambda d: edit(d, "PC-B1.json",
                        lambda n: n.__setitem__("blocked_by", "PC-SEAL")),
         needle="PC-B1: 'blocked_by' is str, not a list",
         absent="DANGLING blocked_by -> P"),
    case("[NEW] paths is a bare path string, not a list", "RED",
         lambda d: edit(d, "PC-B1.json",
                        lambda n: n.__setitem__("paths", "crates/hylla-model/src/lib.rs")),
         needle="PC-B1: 'paths' is str, not a list",
         absent="both build 'c' with NO blocker"),
    # A CRASH IS NOT A RED SUITE. The mid-run kill named above: no verdict line printed at all
    # while still exiting non-zero — every OTHER record's problems lost.
    # The needle is the summary line, which only a run that REACHED THE END can emit.
    # Nulling blocked_by also strands the builder off the seal, so the count is 2 — the
    # quarantine is what lets that SECOND, unrelated verdict survive at all.
    *[case(f"[NEW] {field}={val!r} reports a verdict instead of crashing", "RED",
           lambda d, f=field, v=val: edit(d, "PC-B1.json",
                                          lambda n: n.__setitem__(f, v)),
           needle=(f"nodes=14  qa_nodes=4  problems={count}", f"PC-B1: '{field}' is"))
      for field, val, count in (("blocked_by", None, 2),
                                ("context_blocks", "SPEC.md:1", 1),
                                ("acceptance", "one string clause", 1))],

    # THE GUARD, WHICH MAY ONLY SAY NO. An empty list is legal everywhere the format says it
    # is, and an ABSENT optional field is untouched — a rule reddening either would red the
    # whole tree, which is the refuting observation this droplet was written against.
    # blocked_by keeps its seal edge: emptying it strands the builder off the barrier, and that
    # neighbour RED would mask whether THIS rule stayed silent.
    case("[NEW] every schema list set to [] at once is still GREEN", "GREEN",
         lambda d: edit(d, "PC-B1.json", lambda n: [
             n.__setitem__(k, []) for k in
             ("acceptance", "unknowns", "context_blocks", "seams",
              "comments", "paths", "crates", "validation_plan")] and None),
         absent="not a list"),
    # `sizing_rederived` is the one list a droplet may simply not have: it is append-only
    # and minted by a measuring lens, so before any lens measures there is nothing to spell.
    # `seams` and `unknowns` are NOT optional — absence there means the question was never
    # asked, which the format distinguishes from an empty array meaning 'none'.
    case("[NEW] an absent sizing_rederived is untouched", "GREEN",
         lambda d: edit(d, "PC-B1.json",
                        lambda n: n.pop("sizing_rederived", None) and None),
         absent=("not a list", "sizing_rederived")),
    # A non-droplet carries no obligation for the planner lists, so their spelling is moot
    # there — 34 live records across four directories spell an absent plan as null, and a rule
    # firing on them reddens directories over a field no rule reads on those records.
    case("[NEW] validation_plan null on a non-droplet is not this rule's business", "GREEN",
         lambda d: edit(d, "PC-SEAL.json",
                        lambda n: n.__setitem__("validation_plan", None)),
         absent="not a list"),
    case("bad anchor_state rejected", "RED",
         lambda d: edit(d, "PC-B1.json",
                        lambda n: n["context_blocks"][0].__setitem__(
                            "anchor_state", "new — not in tree"))),
    # THE NEXT THREE ISOLATE THEIR RULE, AND THE PROBLEM COUNT IS WHAT SAYS SO. Each deformed an
    # EXISTING record, which unbinds every edge naming it, so a neighbour rule supplied the RED and
    # all three stayed red with their own rule switched off — a case that cannot distinguish its
    # rule from its neighbours measures nothing. Executed against a disabled-rule checker copy.
    #
    # Re-kinding a node changes its id, so every blocker naming it dangles and the mismatch is
    # never the only claim. A brand-new record nothing points at carries the mismatch alone.
    case("filename/id mismatch rejected", "RED",
         lambda d: (d / "PC-MISNAMED.json").write_text(json.dumps(
             _rec(id="PC-X1", parent="PC", structural_type="droplet", kind="research",
                  title="Unreferenced record whose filename does not match its id"),
             indent=2)),
         needle=("PC-MISNAMED.json: filename/id mismatch (id=PC-X1)",
                 "problems=1  advisories=")),
    # REPLACING the blocker list also drops the seal edge, so the builder reddens on seal
    # reachability. Appending keeps the barrier and leaves the unresolved id as the only claim.
    case("dangling blocked_by rejected", "RED",
         lambda d: edit(d, "PC-B1.json",
                        lambda n: n.__setitem__("blocked_by", ["PC-SEAL", "PC-NOPE"])),
         needle=("PC-B1: DANGLING blocked_by -> PC-NOPE", "problems=1  advisories=")),
    # Pointing the two builders only at each other strands both off the barrier as well, so the
    # fixture reddens on seal reachability. Keeping PC-SEAL on both leaves the topological pass
    # as the only rule that can speak.
    case("cycle rejected", "RED",
         lambda d: (edit(d, "PC-B1.json",
                         lambda n: n.__setitem__("blocked_by", ["PC-SEAL", "PC-B2"])),
                    edit(d, "PC-B2.json",
                         lambda n: n.__setitem__("blocked_by", ["PC-SEAL", "PC-B1"]))),
         needle=("CYCLE: only", "problems=1  advisories=")),
    # A COUNT IS NOT A DIAGNOSIS. "only N of M ordered" says a loop exists and nothing about where,
    # and a cycle is repaired by cutting ONE edge — so the reader hunts a graph of hundreds. This
    # asserts the loop is NAMED, which is the whole value of the rule.
    case("a cycle NAMES the loop, not just the count", "RED",
         lambda d: (edit(d, "PC-B1.json",
                         lambda n: n.__setitem__("blocked_by", ["PC-SEAL", "PC-B2"])),
                    edit(d, "PC-B2.json",
                         lambda n: n.__setitem__("blocked_by", ["PC-SEAL", "PC-B1"]))),
         needle=("PC-B1 -> PC-B2", "cut ONE edge")),
    # Bulk `node.py block` calls make the same id arriving twice a realistic input, and an
    # in-degree counted per occurrence against a drain testing membership reports the acyclic
    # tree as a CYCLE. GREEN is asserted alongside the absent needle: the seal edge survives the
    # mutation, so nothing else may speak either.
    case("[NEW] a duplicate blocker is not a cycle", "GREEN",
         lambda d: edit(d, "PC-B1.json",
                        lambda n: n.__setitem__("blocked_by", ["PC-SEAL", "PC-SEAL"])),
         absent="CYCLE"),
    # THE GUARD. Collapsing duplicates must not collapse the detection — a fix decrementing per
    # occurrence trades a loud wrong answer for a silent one, and a real loop carrying a duplicate
    # is exactly the input that hides it.
    case("[NEW] a real cycle carrying a duplicate is still a cycle", "RED",
         lambda d: (edit(d, "PC-B1.json",
                         lambda n: n.__setitem__("blocked_by",
                                                 ["PC-SEAL", "PC-B2", "PC-B2"])),
                    edit(d, "PC-B2.json",
                         lambda n: n.__setitem__("blocked_by", ["PC-SEAL", "PC-B1"]))),
         needle=("CYCLE: only", "problems=1  advisories=")),
    case("invalid JSON rejected", "RED",
         lambda d: (d / "PC-B1.json").write_text("{not json")),

    # --- ADVISORIES REPORT AND NEVER GATE. Every case here asserts GREEN alongside its needle:
    # a rule that could flip the verdict would be a FAIL, and the pair proves it does not. ---

    # IT MUST BE ABLE TO FAIL. The reference cascade's droplets run a suite and name no mutation,
    # which is the shape an inert change also satisfies.
    case("[NEW] droplet naming no falsifier is advised, not failed", "GREEN",
         lambda _d: None, needle="PC-B1: validation_plan names no falsifier"),
    case("[NEW] a falsifier in validation_plan clears it", "GREEN",
         every_builder(lambda n: n.__setitem__("validation_plan", [FALSIFIER])),
         absent="names no falsifier"),
    # A falsifier bound to the single clause it grades belongs beside that clause. Reading only
    # validation_plan reported a record carrying two falsifiers as carrying none.
    case("[NEW] a falsifier in ACCEPTANCE clears it too", "GREEN",
         every_builder(lambda n: n.__setitem__("acceptance", [FALSIFIER])),
         absent="names no falsifier"),
    # `validation_plan` is unreachable through the writer's `set`, so a terminal droplet is
    # advised of a duty no one can discharge. RED here is the unrelated dead-blocker rule firing
    # on the twins of the failed node; the needle/absent pair is what this case measures.
    case("[NEW] a failed droplet is exempt while its siblings are still advised", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__("status", "failed")),
         needle="PC-B2: validation_plan names no falsifier",
         absent="PC-B1: validation_plan names no falsifier"),

    # A DUTY-SHAPED CLAUSE CANNOT FAIL. Each clause below is duty-shaped; the suppressor cases
    # sit beside them.
    case("[NEW] duty clause: work declared in scope", "GREEN",
         acceptance("PC-B1.json",
                    ["Caller wiring is in scope, or the declaration cannot reach the writer"]),
         needle="acceptance clause is DUTY-SHAPED"),
    case("[NEW] duty clause: provenance in a record", "GREEN",
         acceptance("PC-B1.json",
                    ["The artifact path and the producing step must be named in the record "
                     "before this dispatches"]),
         needle="acceptance clause is DUTY-SHAPED"),
    case("[NEW] duty clause: a decision named instead of its result", "GREEN",
         acceptance("PC-B1.json", ["Single-use is decided explicitly here"]),
         needle="acceptance clause is DUTY-SHAPED"),
    case("[NEW] duty clause: an inert carrier", "GREEN",
         acceptance("PC-B1.json", ["The struct has the field"]),
         needle="acceptance clause is DUTY-SHAPED"),
    # The suppressor is what makes the lint readable: a scope note attached to a real claim is
    # the majority of the phrase's uses, and flagging those buries the clauses that cannot fail.
    case("[NEW] the same phrase beside an observable is NOT advised", "GREEN",
         acceptance("PC-B1.json",
                    ["Caller wiring is in scope: the new test fails when the caller drops it"]),
         absent="DUTY-SHAPED"),
    case("[NEW] a clause SETTLING the question is not advised", "GREEN",
         acceptance("PC-B1.json", ["The shape is not decided explicitly here; TP-2-B owns it"]),
         absent="DUTY-SHAPED"),
    # Reworded from docs/cascades/14-2026-08-28-temporal-proof/TP-2-A.json:38.
    case("[NEW] an ordinary outcome clause is not advised", "GREEN",
         acceptance("PC-B1.json", ["Two ingests under different declarations write "
                                   "different review_due rows"]),
         absent="DUTY-SHAPED"),

    # A SHREDDED ARRAY. The run is the fingerprint; one terse clause is legitimate.
    case("[NEW] three consecutive fragments read as a shredded clause", "GREEN",
         acceptance("PC-B1.json", ["rg -n 'does not yet", "later droplet", "for now",
                                   "once .* lands' over the file returns ZERO."]),
         needle="consecutive acceptance clauses under 25 characters"),
    case("[NEW] two short clauses are not a shred", "GREEN",
         acceptance("PC-B1.json", ["Cycle-safe.", "Zero production edits.",
                                   "The suite is green and the new case is asserted."]),
         absent="consecutive acceptance clauses"),

    # --- a path with no records at all. Two live directories hold their records under
    # superseded/, which the non-recursive glob deliberately skips; the seal rule fired on
    # them as '0 seal nodes'. EMPTY is reported rather than GREEN so a typo'd path is
    # distinguishable from a healthy cascade. ---
    case("[RB/GA] directory with no node records is EMPTY, not a missing seal", "GREEN",
         lambda d: [f.unlink() for f in d.glob("*.json")],
         needle="EMPTY — no node records in"),
    case("[GG] a lone invalid JSON file is still RED, not EMPTY", "RED",
         lambda d: ([f.unlink() for f in d.glob("*.json")],
                    (d / "PC-B1.json").write_text("{not json")),
         needle="INVALID JSON"),

    # --- ONE MALFORMED RECORD MUST NOT ABANDON THE SWEEP VERDICTLESS. `RESULT: RED` is pinned
    # beside each message because a traceback ALSO exits non-zero: without that needle a crash and
    # a report are the same observation, and the case would pass over the defect it exists to
    # catch. Shapes already reported are locked here too, so they stay that way. ---
    case("[SE-B19] a top-level JSON null is reported, and the sweep still ends", "RED",
         lambda d: (d / "PC-B1.json").write_text("null"),
         needle=["top-level JSON is NoneType", "RESULT: RED"]),
    case("[SE-B19] a top-level JSON scalar is reported, and the sweep still ends", "RED",
         lambda d: (d / "PC-B1.json").write_text("7"),
         needle=["top-level JSON is int", "RESULT: RED"]),
    case("[SE-B19] a null entry inside context_blocks is reported, sweep still ends", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__("context_blocks", [None])),
         needle=["context_blocks entry is NoneType", "RESULT: RED"]),
    case("[SE-B19] blocked_by null is reported, and the sweep still ends", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__("blocked_by", None)),
         needle=["'blocked_by' is NoneType", "RESULT: RED"]),
    case("[SE-B19] acceptance as a bare string is reported, and the sweep still ends", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__("acceptance", "one clause")),
         needle=["'acceptance' is str", "RESULT: RED"]),

    # --- THE SHAPES THE FOUR ABOVE COULD NOT REACH. Each was traced to a DIFFERENT rule's
    # first unguarded read, which is what makes an enumeration the wrong instrument and the
    # generated case above the oracle. They are pinned here so a later rewrite that drops the
    # guard reds by NAME as well as by count. The guard's report is asserted in the shape it
    # promises — record, rule, exception type — because "RED" alone is also what a crash
    # produces. ---
    case("[SE-B31] a non-object comments entry is reported, and the sweep still ends", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__("comments", ["a note"])),
         needle=["PC-B1: rule_owed_field_edits_are_drained raised AttributeError",
                 "RESULT: RED"]),
    case("[SE-B31] a non-object outcome on a build twin is reported, sweep still ends", "RED",
         lambda d: (build_twins("PC-B1", True)(d),
                    edit(d, "PC-B1-build-qa-proof.json",
                         lambda n: n.__setitem__("outcome", ["supported"]))),
         needle=["raised AttributeError", "RESULT: RED"]),
    case("[SE-B31] a non-string paths entry is reported and dropped, sweep still ends", "RED",
         lambda d: (edit(d, "PC-B1.json", lambda n: n.__setitem__("paths", [None])),
                    edit(d, "PC-B2.json", lambda n: n.__setitem__("paths", ["a/b.rs"]))),
         needle=["PC-B1: paths entry is NoneType, not a string", "RESULT: RED"]),
    # UNHASHABLE, not merely mistyped: the ownership map keys on the entry, so this one dies
    # in an aggregate the per-record guard cannot see — the quarantine is what answers it.
    case("[SE-B31] an unhashable paths entry is reported and dropped, sweep still ends", "RED",
         lambda d: (edit(d, "PC-B1.json", lambda n: n.__setitem__("paths", [["a/b.rs"]])),
                    edit(d, "PC-B2.json", lambda n: n.__setitem__("paths", ["a/b.rs"]))),
         needle=["PC-B1: paths entry is list, not a string", "RESULT: RED"]),
    case("[SE-B31] a non-string acceptance entry is reported, and the sweep still ends", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__("acceptance", [None])),
         needle=["PC-B1: rule_no_delegated_decision raised TypeError", "RESULT: RED"]),
    # An id is the key every lookup, set and ORDERING below is built on, so a non-string one
    # is unorderable against the ids that are strings — again in an aggregate.
    case("[SE-B31] a non-string id is reported, and the sweep still ends", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__("id", 7)),
         needle=["PC-B1.json: id is int, not a string", "RESULT: RED"]),
    case("[SE-B31] an unhashable blocked_by entry is reported, and the sweep still ends", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__("blocked_by", [["PC-SEAL"]])),
         needle=["PC-B1: 'blocked_by' holds a non-string entry", "RESULT: RED"]),

    # --- A CITATION NOTHING ANCHORS. Every anchor rule above reads context_blocks, so an EMPTY
    # array had nothing to validate and the record passed however many lines it cited. The
    # controls matter more than the firing case: this rule sees the whole corpus, and one that
    # cannot tell prose from a path would red every directory at once. ---
    case("[SE-B15] a cited file:line with EMPTY context_blocks is RED, naming the citation",
         "RED",
         lambda d: edit(d, "PC-B2.json", lambda n: n.__setitem__(
             "objective", "The predicate at crates/hylla-model/src/ids.rs:10 changes here.")),
         needle=["UNANCHORED CITATIONS in",
                 "PC-B2: objective cites 'crates/hylla-model/src/ids.rs:10'"]),
    case("[SE-B15] the same citation ANCHORED clears it", "GREEN",
         lambda d: (edit(d, "PC-B2.json", lambda n: n.__setitem__(
             "objective", "The predicate at crates/hylla-model/src/ids.rs:10 changes here.")),
             anchor("PC-B2.json", "crates/hylla-model/src/ids.rs:10")(d)),
         absent="UNANCHORED CITATIONS"),
    # A whole-FILE anchor discharges a line citation: the question this rule asks is whether the
    # record points at the file it cites. Whether the LINE sits inside an anchored range is a
    # second question that fails differently, and answering both here would be two oracles.
    case("[SE-B15] a whole-file anchor discharges a line citation", "GREEN",
         cited("PC-B2.json", "see crates/hylla-model/src/ids.rs:10",
               "crates/hylla-model/src/ids.rs"),
         absent="UNANCHORED CITATIONS"),
    # Identity, never string equality: a bare basename and its qualified path are one file, and
    # a compare that misses this demands an anchor the record already carries.
    case("[SE-B15] a bare-basename citation is anchored by its qualified path", "GREEN",
         cited("PC-B2.json", "the checker at check_nodes.py:1",
               ".claude/skills/cascade/check_nodes.py"),
         absent="UNANCHORED CITATIONS"),
    # THE GUARD, AND THE ONE THAT DECIDES WHETHER THE RULE IS USABLE AT ALL. Dotted prose,
    # a clock time and two real filenames carrying no line — none of it is a citation.
    case("[SE-B15] dotted prose that is not a path does not fire", "GREEN",
         lambda d: edit(d, "PC-B3.json", lambda n: n.__setitem__(
             "objective", "Corpus lives in hylla.db, the run began at 10:30, deps grew 2.24x, "
                          "and node.py names check_nodes.py without any line at all.")),
         absent="UNANCHORED CITATIONS"),
    case("[SE-B15] a node citing nothing concrete still passes", "GREEN",
         lambda _d: None, absent="UNANCHORED CITATIONS"),
    # ONE CAUSE, ONE LINE. An unresolvable ref is already the prose rule's RED; counting it here
    # too would report the same defect twice and inflate the backlog with work already named.
    case("[SE-B15] an unresolvable citation is reported once, by the resolution rule", "RED",
         lambda d: edit(d, "PC-B2.json", lambda n: n.__setitem__(
             "objective", "The predicate at crates/hylla-nope/src/ghost.rs:12 changes here.")),
         needle="NO SUCH FILE", absent="UNANCHORED CITATIONS"),
    # A failed droplet can never be re-anchored, so the duty is unpayable — the same exemption
    # the falsifier and crate-reachability rules already apply.
    case("[SE-B15] a failed droplet is exempt", "GREEN",
         lambda d: edit(d, "PC-B4.json", lambda n: (
             n.__setitem__("status", "failed"),
             n.__setitem__("objective",
                           "Cites crates/hylla-model/src/ids.rs:10 and never will be built."))),
         absent="UNANCHORED CITATIONS"),
    # THE ENTRY NAMES WHERE IT LOOKED. The directory is module-level state any rule may rebind,
    # and a rebinding puts a whole node dict where the path belongs. Only a run tripping BOTH
    # rules can see it, so both are tripped here.
    case("[SE-B15] the entry names the DIRECTORY, never a record", "RED",
         lambda d: (complete("PC-C1.json")(d),
                    edit(d, "PC-B2.json", lambda n: n.__setitem__(
                        "objective", "At crates/hylla-model/src/ids.rs:10 it changes."))),
         needle=["is COMPLETE while blocked_by 'PC-SEAL'", "UNANCHORED CITATIONS in /"],
         absent="UNANCHORED CITATIONS in {"),
    # THE BACKLOG IS A NUMBER, NOT A WALL. Per-node problems put thousands of near-identical
    # failures ahead of every other verdict in the run; the counts are what a reader acts on.
    case("[SE-B15] the entry reports per-directory node and citation counts", "RED",
         lambda d: (edit(d, "PC-B2.json", lambda n: n.__setitem__(
             "objective", "At crates/hylla-model/src/ids.rs:10 the predicate changes.")),
             edit(d, "PC-B3.json", lambda n: n.__setitem__(
                 "acceptance", ["docs/CASCADE_METHODOLOGY.md:880 and SPEC.md:5 both hold."]))),
         needle="2 node(s), 3 citation(s)"),
    # TRUNCATION IS EXPLICIT AND ITS REMAINDER COUNTED. A silent cap would hide exactly the
    # size the entry exists to state, and the six-node control is what proves the cap is a cap.
    case("[SE-B15] six firing nodes are listed whole, with no remainder line", "RED",
         every_builder(lambda n: n.__setitem__(
             "objective", "At crates/hylla-model/src/ids.rs:10 the predicate changes.")),
         needle="6 node(s), 6 citation(s)", absent="further node(s) not listed"),
    case("[SE-B15] past the cap the unlisted remainder is counted, never dropped", "RED",
         lambda d: (every_builder(lambda n: n.__setitem__(
             "objective", "At crates/hylla-model/src/ids.rs:10 the predicate changes."))(d),
             [(d / f"PC-B{i}.json").write_text(json.dumps(
                 _rec(id=f"PC-B{i}", parent="PC", structural_type="droplet", kind="build",
                      blocked_by=["PC-SEAL"], title=f"Fixture builder {i}",
                      objective="At crates/hylla-model/src/ids.rs:10 it changes."),
                 indent=2)) for i in range(7, 11)]),
         needle=["10 node(s), 10 citation(s)", "+2 further node(s) not listed"]),

    # --- AN ANCHOR DISCHARGES ONLY WHAT ITS RANGE COVERS. Matching on the FILE let a block 40
    # lines away certify twelve citations nothing re-derives, which is the exemplar the rule was
    # written for. The whole-file route is untouched: it claims the file, so it claims every line
    # of it. ---
    case("[SE-B32] an anchor on the cited file at unrelated lines does NOT discharge", "RED",
         lambda d: (edit(d, "PC-B2.json", lambda n: n.__setitem__(
             "objective", "The gate at .claude/skills/cascade/check_nodes.py:118 moves.")),
             anchor("PC-B2.json", ".claude/skills/cascade/check_nodes.py:40-60")(d)),
         needle=["UNANCHORED CITATIONS in",
                 "PC-B2: objective cites '.claude/skills/cascade/check_nodes.py:118'",
                 "anchored only at 40-60"]),
    case("[SE-B32] moving the anchor to cover the cited line clears it", "GREEN",
         lambda d: (edit(d, "PC-B2.json", lambda n: n.__setitem__(
             "objective", "The gate at .claude/skills/cascade/check_nodes.py:118 moves.")),
             anchor("PC-B2.json", ".claude/skills/cascade/check_nodes.py:100-140")(d)),
         absent="UNANCHORED CITATIONS"),
    case("[SE-B32] a whole-file anchor still discharges any line of that file", "GREEN",
         lambda d: (edit(d, "PC-B2.json", lambda n: n.__setitem__(
             "objective", "The gate at .claude/skills/cascade/check_nodes.py:118 moves.")),
             anchor("PC-B2.json", ".claude/skills/cascade/check_nodes.py")(d)),
         absent="UNANCHORED CITATIONS"),
    # THE SLACK IS A DECLARED CONSTANT, so it is pinned from BOTH sides. Only-inside would pass a
    # rule with no slack at all; only-outside would pass one whose window is arbitrarily wide.
    case("[SE-B32] a citation just inside the declared slack is discharged", "GREEN",
         lambda d: (edit(d, "PC-B2.json", lambda n: n.__setitem__(
             "objective", "The gate at .claude/skills/cascade/check_nodes.py:65 moves.")),
             anchor("PC-B2.json", ".claude/skills/cascade/check_nodes.py:40-60")(d)),
         absent="UNANCHORED CITATIONS"),
    case("[SE-B32] one line past the declared slack fires", "RED",
         lambda d: (edit(d, "PC-B2.json", lambda n: n.__setitem__(
             "objective", "The gate at .claude/skills/cascade/check_nodes.py:66 moves.")),
             anchor("PC-B2.json", ".claude/skills/cascade/check_nodes.py:40-60")(d)),
         needle="PC-B2: objective cites '.claude/skills/cascade/check_nodes.py:66'"),
    # A SINGLE-LINE ANCHOR IS A ONE-LINE RANGE, not a claim on the file — the shape every
    # record that anchors `path:N` carries.
    case("[SE-B32] a single-line anchor does not discharge a distant citation", "RED",
         lambda d: (edit(d, "PC-B2.json", lambda n: n.__setitem__(
             "objective", "The gate at .claude/skills/cascade/check_nodes.py:400 moves.")),
             anchor("PC-B2.json", ".claude/skills/cascade/check_nodes.py:40")(d)),
         needle=["PC-B2: objective cites '.claude/skills/cascade/check_nodes.py:400'",
                 "anchored only at 40"]),
    # The exemption the rule's docstring states: a twin's prose is REGENERATED from its target's,
    # so its citations are the target's citations and the target already owes the anchor.
    case("[SE-B32] a qa- twin's citations are graded through its target, not again here", "GREEN",
         lambda d: edit(d, "PC-B1-build-qa-proof.json", lambda n: n.__setitem__(
             "objective", "Attack the predicate at crates/hylla-model/src/ids.rs:10.")),
         absent="UNANCHORED CITATIONS"),
    # THE COUNTS ARE THE TOTAL. 'Newly fires on' is measurable only while the rule is new, so the
    # word the entry uses is what keeps it meaningful once backfill starts.
    case("[SE-B32] the entry states its counts are the TOTAL", "RED",
         lambda d: edit(d, "PC-B2.json", lambda n: n.__setitem__(
             "objective", "At crates/hylla-model/src/ids.rs:10 the predicate changes.")),
         needle="TOTAL 1 node(s), 1 citation(s)"),
    # THE LISTING MUST BE REACHABLE BY THE READER IT WAS WRITTEN FOR. An env assignment before
    # the exempt script is denied to every subagent, so the hatch is a FLAG.
    case("[SE-B32] --anchor-all lists the nodes the cap hides", "RED",
         lambda d: (every_builder(lambda n: n.__setitem__(
             "objective", "At crates/hylla-model/src/ids.rs:10 the predicate changes."))(d),
             [(d / f"PC-B{i}.json").write_text(json.dumps(
                 _rec(id=f"PC-B{i}", parent="PC", structural_type="droplet", kind="build",
                      blocked_by=["PC-SEAL"], title=f"Fixture builder {i}",
                      objective="At crates/hylla-model/src/ids.rs:10 it changes."),
                 indent=2)) for i in range(7, 11)]),
         needle=["10 node(s), 10 citation(s)", "PC-B9: objective cites"],
         absent="further node(s) not listed", flags=("--anchor-all",)),
    case("[SE-B32] without the flag the same run hides them and names the flag", "RED",
         lambda d: (every_builder(lambda n: n.__setitem__(
             "objective", "At crates/hylla-model/src/ids.rs:10 the predicate changes."))(d),
             [(d / f"PC-B{i}.json").write_text(json.dumps(
                 _rec(id=f"PC-B{i}", parent="PC", structural_type="droplet", kind="build",
                      blocked_by=["PC-SEAL"], title=f"Fixture builder {i}",
                      objective="At crates/hylla-model/src/ids.rs:10 it changes."),
                 indent=2)) for i in range(7, 11)]),
         needle="--anchor-all lists every one", absent="PC-B9: objective cites"),
    # A TYPO'D FLAG MUST NOT READ AS THE FLAG'S ABSENCE: silently ignoring it prints a TRUNCATED
    # listing that looks like the whole one.
    case("[SE-B32] an unknown option is refused, never ignored", "RED",
         lambda _d: None, needle="unknown option '--anchor-al'",
         flags=("--anchor-al",)),

    # --- R1: a withdrawal that reached only the field a lens cited ---
    # The RED and its GREEN control differ in ONE field, the objective, so the verdict cannot be
    # decided by the withdrawal's own presence.
    case("[R1] acceptance withdraws a tier the objective still asserts", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: (
             n["acceptance"].append(
                 "STATED LIMIT, and the earlier UNCONSTRUCTIBLE claim is WITHDRAWN: this is a "
                 "run-time property, NOT a compile-enforced impossibility."),
             n.__setitem__("objective",
                           "The enum carries no branch slot, which is how the parent clause "
                           "becomes unconstructible rather than merely tested."))),
         needle="PC-B1: acceptance/objective WITHDRAWS 'UNCONSTRUCTIBLE' while objective still "
                "asserts it affirmatively"),
    case("[R1] the same withdrawal with no surviving assertion is GREEN", "GREEN",
         lambda d: edit(d, "PC-B1.json", lambda n: (
             n["acceptance"].append(
                 "STATED LIMIT, and the earlier UNCONSTRUCTIBLE claim is WITHDRAWN: this is a "
                 "run-time property, NOT a compile-enforced impossibility."),
             n.__setitem__("objective",
                           "The enum carries no branch slot, re-checked per emitted value."))),
         absent="WITHDRAWS"),
    # The retraction sentence names its own token by construction, and in `X IS GONE` the cue
    # follows the phrase where no lookbehind reaches it. Reporting it would red every honest
    # withdrawal ever written.
    case("[R1] the withdrawal sentence in the objective does not report itself", "GREEN",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__(
             "objective", "RE-CUT: THE PERSISTED ARTIFACT IS GONE, so the delta is a read.")),
         absent="WITHDRAWS"),

    # --- R2: a symbol the record's NAMED sibling will not ship ---
    case("[R2] a record directs a builder at a symbol its named sibling never mentions", "RED",
         lambda d: edit(d, "PC-B2.json", lambda n: n.__setitem__(
             "objective", "On a declared branch call PC-B1 setBinding with both values.")),
         needle="PC-B2: objective directs a builder at 'setBinding' and credits 'PC-B1' with "
                "it, but PC-B1 does not ship it"),
    case("[R2] the same sentence is GREEN once the sibling ships the symbol", "GREEN",
         lambda d: (edit(d, "PC-B2.json", lambda n: n.__setitem__(
             "objective", "On a declared branch call PC-B1 setBinding with both values.")),
             edit(d, "PC-B1.json", lambda n: n["acceptance"].append(
                 "setBinding writes the declared value and reloads it byte-identical."))),
         absent="directs a builder at"),
    # PRESENT ONLY AS A REFUSAL IS WORSE THAN ABSENT: the citing record asserts the exact thing
    # the sibling's acceptance declares falsifiable.
    case("[R2] a symbol every sibling mention REFUSES is reported as forbidden", "RED",
         lambda d: (edit(d, "PC-B2.json", lambda n: n.__setitem__(
             "objective", "PC-B1 artifactId is the field this droplet reads.")),
             edit(d, "PC-B1.json", lambda n: n["acceptance"].append(
                 "GUARD: the diff adds NO artifactId field, because settings.db owns it."))),
         needle="credits 'PC-B1' with it, but PC-B1 explicitly FORBIDS it"),
    # A COMMA ENDS THE ATTRIBUTION. The symbol after it belongs to the next clause; binding it
    # accuses a sibling of failing to ship a name that already exists at HEAD.
    case("[R2] a symbol past a comma is not attributed to the sibling before it", "GREEN",
         lambda d: edit(d, "PC-B2.json", lambda n: n.__setitem__(
             "objective", "Resolve through the PC-B1 resolver, and fall back to "
                          "freshTabCwd unchanged when it refuses.")),
         absent="directs a builder at"),

    # --- R4: who EXECUTES, not who writes (HYLLA.md §11) ---
    case("[R4] a Playwright lane and a cargo build with no blocker between them", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__(
             "validation_plan", ["pnpm exec playwright test tests/e2e/fixture.spec.ts"])),
         needle="PC-B1: a Playwright lane with NO blocker between it and 6 other executing "
                "droplet(s)"),
    # PC-P0 is a probe droplet carrying the same cargo plan and sits OUTSIDE the seal, so the
    # ordering must reach it too — which is the rule's point: reachability binds, not kind.
    case("[R4] the same pair ordered is GREEN", "GREEN",
         lambda d: (edit(d, "PC-B1.json", lambda n: n.__setitem__(
             "validation_plan", ["pnpm exec playwright test tests/e2e/fixture.spec.ts"])),
             every_builder(lambda n: n.__setitem__(
                 "blocked_by", ["PC-SEAL"] if n["id"] == "PC-B1" else ["PC-B1"]))(d),
             edit(d, "PC-P0.json", lambda n: n.__setitem__("blocked_by", ["PC-B1"]))),
         absent="RUN concurrently"),
    # CARGO AGAINST CARGO IS NOT FLAGGED, by ruling: the build lock SLOWS and does not corrupt.
    # The reference cascade is six concurrent cargo droplets and must stay GREEN.
    case("[R4] six concurrent cargo droplets are not a collision", "GREEN",
         lambda _d: None, absent="RUN concurrently"),
    # A MENTION IS NOT AN INVOCATION. Every serializer note in this corpus writes the word, and
    # reading one as a lane pairs Rust droplets against each other.
    case("[R4] a droplet that only NAMES Playwright in a hazard note is not a lane", "GREEN",
         lambda d: edit(d, "PC-B1.json", lambda n: n["validation_plan"].append(
             "SERIALIZER, NAMED: it may not co-run with any Playwright agent.")),
         absent="RUN concurrently"),

    # --- R5: a file the cascade mandates and nobody owns ---
    case("[R5] an acceptance clause names a file in no droplet's paths", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: n["acceptance"].append(
             "The two-transport routing in crates/hylla-model/src/lib.rs answers both legs.")),
         needle="PC-B1: acceptance names 'crates/hylla-model/src/lib.rs', which appears in NO "
                "droplet's `paths`"),
    # OWNED BY A SIBLING, not by the citing record: ownership is a cascade property.
    case("[R5] the same clause is GREEN once a droplet owns the file", "GREEN",
         lambda d: (edit(d, "PC-B1.json", lambda n: n["acceptance"].append(
             "The two-transport routing in crates/hylla-model/src/lib.rs answers both legs.")),
             edit(d, "PC-B2.json", lambda n: n["paths"].append(
                 "crates/hylla-model/src/lib.rs"))),
         absent="appears in NO droplet"),
    # AN ANCHOR IS THE READING RELATION. Precedent and evidence are cited by design and owned by
    # nobody; demanding an owner for each accuses every record that shows its work.
    case("[R5] a file cited as anchored EVIDENCE is not an unowned target", "GREEN",
         cited("PC-B1.json",
               "Modelled on the precedent at crates/hylla-model/src/lib.rs:1, which ships.",
               "crates/hylla-model/src/lib.rs"),
         absent="appears in NO droplet"),

    # --- R6: the canonical field is what a builder reads ---
    case("[R6] sizing disagrees with its latest re-derivation on a dispatchable droplet", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__("sizing_rederived", [
             {"ts": "2026-09-07", "by": "planner", "basis": "fixture",
              "derived": {"prod_symbols": 4, "prod_loc": 48, "test_loc": 80,
                          "prod_files": 1}}])),
         needle="PC-B1: canonical `sizing` disagrees with its LATEST sizing_rederived entry"),
    case("[R6] a re-derivation that AGREES is GREEN", "GREEN",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__("sizing_rederived", [
             {"ts": "2026-09-07", "by": "planner", "basis": "fixture",
              "derived": {"prod_symbols": 0, "prod_loc": 0, "test_loc": 0,
                          "prod_files": 0}}])),
         absent="canonical `sizing` disagrees"),
    # THE APPEND IS BY DESIGN AND THE DISAGREEMENT IS THE DRIFT SIGNAL. On a closed record that
    # history is exactly what the field is for; only a record that can still DISPATCH hands the
    # stale canonical number to a builder as its contract.
    # --- the same-file collision is a SCHEDULING claim, so it needs two schedulable nodes ---
    # The four cases below differ only in WHO IS FINISHED, so the verdict moves on status alone.
    # `_share` is the whole mutation for the live arms; `build_twins` is what makes a droplet
    # `complete` without tripping the twins-required rule, which would supply a foreign RED.
    case("[N45] two live builders sharing a file are flagged", "RED",
         _share("PC-B1", "PC-B2"),
         needle="PC-B1 and PC-B2: both build 'crates/hylla-model/src/lib.rs' with NO blocker"),
    # A BLOCKED builder never dispatches, so it contends for no file with a live one.
    case("[N45] a blocked builder sharing a file with a live one is not flagged", "GREEN",
         lambda d: (_share("PC-B1", "PC-B2")(d),
                    edit(d, "PC-B1.json", lambda n: n.__setitem__("status", "blocked"))),
         absent="PC-B1 and PC-B2: both build 'crates/hylla-model/src/lib.rs' with NO blocker"),
    # ONE FINISHED SIDE IS STILL A COLLISION: the live one can be dispatched onto bytes the
    # finished one already wrote, with nothing ordering it behind that work.
    case("[N45] a finished builder against a live one is still flagged", "RED",
         lambda d: (_share("PC-B1", "PC-B2")(d), build_twins("PC-B1", blocked=True)(d)),
         needle="PC-B1 and PC-B2: both build 'crates/hylla-model/src/lib.rs' with NO blocker"),
    # THE ACCEPT ARM. Neither node can dispatch, so the pair names contention that cannot occur —
    # and an unordered build-QA pair is not a problem either, since each lens mutates its own copy.
    case("[N45] two finished builders are no longer a collision", "GREEN",
         lambda d: (_share("PC-B1", "PC-B2")(d), build_twins("PC-B1", blocked=True)(d),
                    build_twins("PC-B2", blocked=True)(d)),
         absent=("PC-B1 and PC-B2: both build", "two build-QA twins of the SAME target")),
    # Two sibling PLANNERS sharing a path: their droplets are what collide, and §7.0b forbids the
    # planner-to-planner edge this rule would otherwise demand. Two BUILDERS stay raised (above).
    case("two sibling planners sharing a path are not a byte collision", "RED",
         lambda d: (_share("PC-B1", "PC-B2")(d),
                    edit(d, "PC-B1.json", lambda n: n.__setitem__("kind", "plan")),
                    edit(d, "PC-B2.json", lambda n: n.__setitem__("kind", "plan"))),
         absent="PC-B1 and PC-B2: both build"),
    # A RESEARCH node reads the files it names; it cannot contend for their bytes.
    case("a research node sharing a builder's path is not a byte collision", "GREEN",
         lambda d: (_share("PC-B1", "PC-B2")(d),
                    edit(d, "PC-B1.json", lambda n: n.__setitem__("kind", "research"))),
         absent="PC-B1 and PC-B2: both build"),
    # CONTROL: a probe executes, so the same share against a probe stays raised.
    case("a probe sharing a builder's path is still flagged", "RED",
         lambda d: (_share("PC-B1", "PC-B2")(d),
                    edit(d, "PC-B1.json", lambda n: n.__setitem__("kind", "probe"))),
         needle="PC-B1 and PC-B2: both build 'crates/hylla-model/src/lib.rs' with NO blocker"),
    # THE PLAN-TIME GUARD. Every node pending is the state the check was written for, and the
    # reference cascade is exactly that: six builders, no shared path, nothing suppressed.
    case("[N45] an all-pending cascade is untouched", "GREEN",
         lambda _d: None, absent="with NO blocker between them"),
    case("[R6] the same disagreement on a complete droplet is the drift record, not a defect",
         "GREEN",
         lambda d: (build_twins("PC-B1", blocked=True)(d),
                    edit(d, "PC-B1.json", lambda n: n.__setitem__("sizing_rederived", [
                        {"ts": "2026-09-07", "by": "qa", "basis": "fixture",
                         "derived": {"prod_symbols": 4, "prod_loc": 48, "test_loc": 80,
                                     "prod_files": 1}}]))),
         absent="canonical `sizing` disagrees"),

    # --- THE SCOPE ADVISORY: a symbol the acceptance names whose bytes no declared path carries.
    # The fixture rides a REAL crate tree because the rule opens one; a synthesized tree would
    # prove the regex and nothing about the search. `EnrichmentStatus` is declared in
    # crates/hylla-model/src/enrichment.rs and re-exported from lib.rs and appears in no other file
    # of that crate, so a droplet scoped to node.rs reproduces the shape four builders returned
    # BLOCKED on: the symbol's only construction site is a sibling module the record does not
    # carry. GREEN in every direction — the rule never moves an exit code. ---
    case("[CW-N52] a symbol living OUTSIDE the droplet's paths is ADVISED", "GREEN",
         scoped([MODEL_FILE], f"The reader threads {MODEL_SYM} through the summary it writes."),
         needle=[f"ADVISORY: PC-B2: acceptance names '{MODEL_SYM}', which lives in "
                 f"{SYM_FILES[0]}, {SYM_FILES[1]} and in NO file this droplet's `paths` carry",
                 "RESULT: GREEN"]),
    case("[CW-N52] the OBJECTIVE is read on the same terms as the acceptance", "GREEN",
         lambda d: (scoped([MODEL_FILE], "The clause names no symbol at all.")(d),
                    edit(d, "PC-B2.json", lambda n: n.__setitem__(
                        "objective", f"Thread {MODEL_SYM} through the summary it writes."))),
         needle=f"ADVISORY: PC-B2: objective names '{MODEL_SYM}'"),
    # THE GUARD THAT KEEPS THE RULE USABLE, in its two shapes. A record whose paths carry EVERY
    # file the symbol lives in is correct by construction; a record carrying ONE of them can build
    # the seam and the rest are call sites it may leave alone. Firing on either accuses correct
    # work, which is the failure mode that gets advisories skipped wholesale.
    case("[CW-N52] GUARD every file the symbol lives in IS in paths — silent", "GREEN",
         scoped(list(SYM_FILES), f"The reader threads {MODEL_SYM} through the summary."),
         absent=f"names '{MODEL_SYM}'"),
    case("[CW-N52] GUARD owning ONE of the symbol's files is enough", "GREEN",
         scoped([SYM_FILES[0]], f"The reader threads {MODEL_SYM} through the summary."),
         absent=f"names '{MODEL_SYM}'"),
    # A name reaching most of a crate is a shared type, and where it is declared tells a builder
    # nothing about its own scope. `SnapshotWindow` spans six files of hylla-model and none of them
    # is the one owned here, so only the hit-file cap can silence it.
    case("[CW-N52] GUARD a name spread across MANY files is not a seam", "GREEN",
         scoped([SYM_FILES[0]], f"The window {WIDE_SYM} bounds every read the clause names."),
         absent=f"names '{WIDE_SYM}'"),
    # CLAUSE 3. The extraction goes through the SAME shape test as the prose-citation rule, so a
    # run the shared test throws out is invisible here too: a lone `:` makes a `path:line`, never a
    # name, and a second detector written for this rule would have to rediscover that.
    case("[CW-N52] GUARD a run the SHARED shape test rejects raises nothing", "GREEN",
         scoped([MODEL_FILE],
                f"The reader threads `{MODEL_SYM}:Ready` through the summary it writes."),
         absent=f"names '{MODEL_SYM}'"),
    # CLAUSE 4. A terminal node's paths are history: it will never dispatch, so the widening the
    # advisory asks for is an edit nobody can make.
    case("[CW-N52] GUARD a FAILED droplet is not advised", "GREEN",
         lambda d: (scoped([MODEL_FILE], f"The reader threads {MODEL_SYM} through it.")(d),
                    edit(d, "PC-B2.json", lambda n: n.__setitem__("status", "failed"))),
         absent=f"names '{MODEL_SYM}'"),
    # RED for the build-QA-at-complete rule, which is the point: the advisory must stay absent
    # while a neighbour speaks, or the case passes on somebody else's silence.
    case("[CW-N52] GUARD a COMPLETE droplet is not advised", "RED",
         lambda d: (scoped([MODEL_FILE], f"The reader threads {MODEL_SYM} through it.")(d),
                    complete("PC-B2.json")(d)),
         absent=f"names '{MODEL_SYM}'"),

    # --- A SUPERSEDED SEAL IS HISTORY, NOT A SECOND BARRIER. DL-313 makes supersede the only exit
    # from a seal that lifted over unmet blockers, and `complete` is terminal, so the repair
    # necessarily leaves two seal RECORDS on disk. Counting both made the repair produce the very
    # error it was performing. Control first: two seals with NO stamp must still be RED. ---
    case("[SEAL2] two seals with no supersession stamp is RED", "RED",
         second_seal(),
         needle="2 seal nodes"),
    case("[SEAL2] a seal stamped superseded_by an EXISTING node is not counted", "GREEN",
         lambda d: (second_seal()(d),
                    edit(d, "PC-SEAL.json", lambda n: n.__setitem__("superseded_by", "PC-SEAL2"))),
         absent="2 seal nodes"),
    # The successor must EXIST. A stamp naming nothing would retire the barrier and leave the
    # cascade with NO seal — worse than two, and silently so.
    case("[SEAL2] a stamp naming a nonexistent node does NOT retire the seal", "RED",
         lambda d: (second_seal()(d),
                    edit(d, "PC-SEAL.json", lambda n: n.__setitem__("superseded_by", "PC-NOPE"))),
         needle="2 seal nodes"),

    # --- A SEGMENT SEAL BARS ONE SUBTREE (DL-339). A stable segment builds behind its own seal
    # while its siblings are still being planned; the whole-cascade seal would hold it behind them.
    case("[SEG] a segment seal beside the whole seal, each droplet behind its own scope", "GREEN",
         segmented(), absent=["seal nodes", "not transitively blocked_by"]),
    case("[SEG] segment seals alone cover the cascade when they nest to the root", "GREEN",
         segmented(outer=True), absent=["seal nodes", "not transitively blocked_by"]),
    case("[SEG] a segment seal missing an in-scope twin is RED", "RED",
         segmented(seg_blockers=["PC-SEG-plan-qa-proof"]),
         needle="segment seal over 'PC-SEG' must be blocked_by EVERY current-round plan-QA twin "
                "in that subtree — missing ['PC-SEG-plan-qa-falsification']"),
    case("[SEG] a segment seal owes the CURRENT round, not the superseded one", "RED",
         lambda d: (segmented()(d), rerun_stub(d, "PC-SEG-plan-qa-falsification"),
                    edit(d, "PC-SSEAL.json", lambda n: n.__setitem__(
                        "blocked_by", ["PC-SEG-plan-qa-proof", "PC-SEG-plan-qa-falsification"]))),
         needle="missing ['PC-SEG-plan-qa-falsification-r2']"),
    case("[SEG] a segment seal repointed at the current round is GREEN", "GREEN",
         lambda d: (segmented()(d), rerun_stub(d, "PC-SEG-plan-qa-falsification")),
         absent="segment seal over"),
    case("[SEG] a droplet in a segment must reach THAT segment's seal", "RED",
         segmented(droplet_on="PC-SEAL"),
         needle="PC-B2: build droplet is not transitively blocked_by the seal 'PC-SSEAL'"),
    case("[SEG] with only segment seals, a droplet outside every segment is RED", "RED",
         segmented(whole=False),
         needle="PC-B1: build droplet is contained by NO seal scope"),
    case("[SEG] two live seals over one segment root is RED", "RED",
         lambda d: (segmented()(d), (d / "PC-SSEAL2.json").write_text(json.dumps(
             {**json.loads((d / "PC-SSEAL.json").read_text()), "id": "PC-SSEAL2"}, indent=2))),
         needle="segment root 'PC-SEG' is scoped by 2 live seals"),
    case("[SEG] a segment seal whose target resolves to nothing is RED", "RED",
         lambda d: (segmented()(d), edit(d, "PC-SSEAL.json",
                                         lambda n: n.__setitem__("target_id", "PC-NOPE"))),
         needle="segment seal target_id 'PC-NOPE' RESOLVES TO NO RECORD"),
    case("[SEG] two whole-cascade seals beside a segment seal is RED", "RED",
         lambda d: (segmented()(d), (d / "SEAL2.json").write_text(json.dumps(
             {**json.loads((d / "PC-SEAL.json").read_text()), "id": "SEAL2"}, indent=2))),
         needle="2 whole-cascade seal nodes beside its segment seals"),
    case("[SEG] a COMPLETE segment seal over an open in-scope lens is RED", "RED",
         lambda d: (segmented()(d), complete("PC-SSEAL.json")(d)),
         needle="PC-SSEAL: seal is COMPLETE while 2 blocker(s) are not"),

    # --- AN ESCALATION IS NOT CLOSED UNTIL IT IS A NODE. The measured loop: a planner correctly
    # refuses to mint into another planner's scope and writes the gap down; nobody routes it; the
    # next round refutes on the same gap. Fourteen branches hit the two-round cap this way. ---
    case("[ESC] an ESCALATED comment with no routed node is RED", "RED",
         comment("PC-B1.json", "M7 - VERIFIED, UNOWNED, ESCALATED - I did NOT mint into another "
                               "planner's crates. Recommend routing the MCP leg elsewhere."),
         needle="carries no discharge"),
    case("[ESC] DECISION REQUIRED counts as an escalation", "RED",
         comment("PC-B1.json", "DECISION REQUIRED: which layer owns the translation."),
         needle="carries no discharge"),
    # DISCHARGE. Naming a node that EXISTS closes it — the planner's refusal stays cheap and the
    # orchestrator's inaction is what costs.
    case("[ESC] ROUTED TO an existing node discharges it", "GREEN",
         comment("PC-B1.json", "M7 - UNOWNED here. ROUTED TO PC-B2, which now owns the MCP leg."),
         absent="carries no discharge"),
    # `comments` is APPEND-ONLY, so the route can NEVER be written into the comment that raised the
    # escalation. A rule demanding that is undischargeable — it fired on 71 obligations that had
    # just been routed correctly. Discharge therefore has to be node-level.
    case("[ESC] a LATER discharge comment clears an earlier escalation", "GREEN",
         lambda d: (comment("PC-B1.json", "M7 - VERIFIED, UNOWNED, ESCALATED.")(d),
                    comment("PC-B1.json", "ESCALATION DISCHARGED. ROUTED TO PC-B2.")(d)),
         absent="carries no discharge"),
    # The message always offered "or record why the obligation is dropped" while the code accepted
    # only a route to an existing node, so the advertised escape did not exist — and the obligation
    # that NEEDS it is the one no node can carry: a cross-cascade ordering constraint, which node.py
    # refuses to express because a blocker outside the cascade directory is not a blocker.
    case("[ESC] ESCALATION DROPPED discharges when no node can carry it", "GREEN",
         lambda d: (comment("PC-B1.json", "Cross-cascade ordering, UNOWNED here.")(d),
                    comment("PC-B1.json", "ESCALATION DROPPED - node.py refuses a blocker outside "
                                          "this cascade, so a node would assert an ordering "
                                          "nothing enforces. Honoured at the dispatch gate.")(d)),
         absent="carries no discharge"),
    # The marker is the WHOLE shouted phrase. Prose merely discussing a dropped escalation must not
    # discharge one, or the rule is dischargeable by talking about it.
    case("[ESC] prose about dropping does NOT discharge", "RED",
         lambda d: (comment("PC-B1.json", "M7 is UNOWNED.")(d),
                    comment("PC-B1.json", "We could drop this escalation later if it stays quiet.")(d)),
         needle="carries no discharge"),
    # A ROUTE TO SELF IS NOT A ROUTE. A cross-family lens caught this the day the rule shipped:
    # a discharge reading "ROUTED TO HD-C" was written onto HD-C, and the lens observed that it
    # "supplies no ruling" — the obligation had not moved, and the node still carried the fork that
    # raised it. Without this the check is dischargeable by restating the problem.
    case("[ESC] ROUTED TO ITSELF does not discharge", "RED",
         lambda d: (comment("PC-B1.json", "The mcp_seed design fork is UNOWNED.")(d),
                    comment("PC-B1.json", "ESCALATION DISCHARGED. ROUTED TO PC-B1.")(d)),
         needle="carries no discharge"),
    # ...but a self-route BESIDE a real one still discharges, or the fix would punish a comment
    # that routes part of the work onward and keeps the rest.
    case("[ESC] a real route alongside a self-route still discharges", "GREEN",
         lambda d: (comment("PC-B1.json", "M7 is UNOWNED.")(d),
                    comment("PC-B1.json", "ROUTED TO PC-B1 for the guard, ROUTED TO PC-B2 for "
                                          "the transport half.")(d)),
         absent="carries no discharge"),

    # A node id that does not exist is not a routing — it is a sentence. Without this the rule is
    # discharged by typing anything after the phrase.
    case("[ESC] ROUTED TO a nonexistent node does NOT discharge it", "RED",
         comment("PC-B1.json", "M7 - UNOWNED. ROUTED TO PC-NOPE, which owns it."),
         needle="carries no discharge"),

    # --- THE OWED-EDIT DISCHARGE IS NODE-LEVEL, because `comments` is APPEND-ONLY and the marker
    # can never be written into the comment that recorded the obligation. Requiring it there made
    # the rule undischargeable: a correctly applied edit went on firing. ---
    case("[OWED] an owed edit with no marker anywhere is RED", "RED",
         comment("PC-B1.json", "OWED FIELD EDIT: block PC-B1 on PC-B2."),
         needle="OWED non-writable"),
    case("[OWED] a LATER APPLIED BY ORCHESTRATOR comment discharges it", "GREEN",
         lambda d: (comment("PC-B1.json", "OWED FIELD EDIT: block PC-B1 on PC-B2.")(d),
                    comment("PC-B1.json", "APPLIED BY ORCHESTRATOR. The edge is in place.")(d)),
         absent="OWED non-writable"),

    # --- A SUPERSEDED NODE OWES NO ACTION. Superseding is the sanctioned repair for a terminal
    # record, so a rule that keeps demanding work on the predecessor makes the correct repair
    # unable to reach green. Control first: the same obligation on a LIVE node must still fire. ---
    case("[SUP] an owed edit on a LIVE node is RED", "RED",
         comment("PC-B1.json", "OWED FIELD EDIT: add crates/x.rs to paths."),
         needle="OWED non-writable"),
    case("[SUP] an owed edit on a SUPERSEDED node is not demanded", "GREEN",
         lambda d: (comment("PC-B1.json", "OWED FIELD EDIT: add crates/x.rs to paths.")(d),
                    edit(d, "PC-B1.json", lambda n: n.__setitem__("superseded_by", "PC-B2"))),
         absent="OWED non-writable"),
    case("[SUP] an escalation on a SUPERSEDED node is not demanded", "GREEN",
         lambda d: (comment("PC-B1.json", "The transport fork is UNOWNED here.")(d),
                    edit(d, "PC-B1.json", lambda n: n.__setitem__("superseded_by", "PC-B2"))),
         absent="carries no discharge"),
    # A stamp naming a node that does not exist is not a supersession, so the obligation stands.
    case("[SUP] a stamp naming a nonexistent successor still owes the edit", "RED",
         lambda d: (comment("PC-B1.json", "OWED FIELD EDIT: add crates/x.rs to paths.")(d),
                    edit(d, "PC-B1.json", lambda n: n.__setitem__("superseded_by", "PC-GONE"))),
         needle="OWED non-writable"),

    # --- SPLIT VERDICT vs a pair being RE-GRADED. The FIRING control comes first: without it, a
    # rule that never fires would pass the suppression case for the wrong reason. ---
    case("[SPLIT] a sealing proof beside a refuting falsification is RED", "RED",
         lambda d: (passed("PC-plan-qa-proof.json")(d),
                    edit(d, "PC-plan-qa-falsification.json", lambda n: (
                        n.__setitem__("status", "failed"),
                        n.__setitem__("outcome", {"verdict": "refuted", "ts": "2026-09-09",
                                                  "evidence": "fixture: lens refuted"})))),
         needle="SPLIT VERDICT"),
    # A rerun of BOTH halves supersedes the round that disagreed. The pending successors carry no
    # verdict, and an ungraded latest round speaks for neither side — so the stale pair must fall
    # silent. Skipping verdict-less rounds made the successors invisible, which left a repaired
    # plan reported as split by the very pair its reruns replaced, with no move that could clear it.
    case("[SPLIT] a pair whose latest round is ungraded is NOT a split", "GREEN",
         lambda d: (passed("PC-plan-qa-proof.json")(d),
                    edit(d, "PC-plan-qa-falsification.json", lambda n: (
                        n.__setitem__("status", "failed"),
                        n.__setitem__("outcome", {"verdict": "refuted", "ts": "2026-09-09",
                                                  "evidence": "fixture: lens refuted"}))),
                    rerun_stub(d, "PC-plan-qa-proof"),
                    rerun_stub(d, "PC-plan-qa-falsification")),
         absent="SPLIT VERDICT"),
    # A target already RETIRED onto a successor has answered the split — the refutation is what
    # caused the supersession. Reporting it again pins a node red for doing the very repair the
    # rule demands, and the successor carries its own lenses.
    # Expected RED, not GREEN: retiring the fixture root also strands the seal on a failed twin,
    # which is a DIFFERENT rule firing. The assertion is the absent needle — that this rule stops.
    case("[SPLIT] a superseded target does not report its split", "RED",
         lambda d: (passed("PC-plan-qa-proof.json")(d),
                    edit(d, "PC-plan-qa-falsification.json", lambda n: (
                        n.__setitem__("status", "failed"),
                        n.__setitem__("outcome", {"verdict": "refuted", "ts": "2026-09-09",
                                                  "evidence": "fixture: lens refuted"}))),
                    edit(d, "cascade.json", lambda n: (n.__setitem__("status", "failed"),
                                                       n.__setitem__("superseded_by", "PC-B1")))),
         absent="SPLIT VERDICT"),
    # The guard is SUPERSESSION, not merely being failed: a failed target with nowhere for the work
    # to have gone is exactly the state the rule must still report.
    case("[SPLIT] a FAILED target with no successor still reports its split", "RED",
         lambda d: (passed("PC-plan-qa-proof.json")(d),
                    edit(d, "PC-plan-qa-falsification.json", lambda n: (
                        n.__setitem__("status", "failed"),
                        n.__setitem__("outcome", {"verdict": "refuted", "ts": "2026-09-09",
                                                  "evidence": "fixture: lens refuted"}))),
                    edit(d, "cascade.json", lambda n: n.__setitem__("status", "failed"))),
         needle="SPLIT VERDICT"),

    # The SPLIT-VERDICT rule reads the same field, and must, or a discharged refutation still pins
    # its target red — which would make the verb clear the blocker edge and nothing else.
    case("[DISCHARGE] a discharged refutation no longer splits its target's verdict", "GREEN",
         lambda d: (passed("PC-plan-qa-proof.json")(d),
                    edit(d, "PC-plan-qa-falsification.json", lambda n: (
                        n.__setitem__("status", "failed"),
                        n.__setitem__("outcome", {"verdict": "refuted", "ts": "2026-09-09",
                                                  "evidence": "fixture: lens refuted"}),
                        n.__setitem__("discharged", {"by": "orchestrator", "ts": "2026-09-10",
                                                     "repaired": "the clause is deleted",
                                                     "residual": "no lens has re-graded"})))),
         absent="SPLIT VERDICT"),
    # POSITIVE CONTROL on that same rule: without the discharge the split MUST still fire, or the
    # case above proves only that the rule is off.
    case("[DISCHARGE] an undischarged refutation still splits its target's verdict", "RED",
         lambda d: (passed("PC-plan-qa-proof.json")(d),
                    edit(d, "PC-plan-qa-falsification.json", lambda n: (
                        n.__setitem__("status", "failed"),
                        n.__setitem__("outcome", {"verdict": "refuted", "ts": "2026-09-09",
                                                  "evidence": "fixture: lens refuted"})))),
         needle="SPLIT VERDICT"),

    # A DL-292 RE-CUT retires a planner onto a successor, and the old planner's twins go with it.
    # Holding the seal on them makes the barrier unsatisfiable: the edge cannot be dropped (the
    # "EVERY plan-QA twin" rule) and cannot be honoured (the contract no longer exists).
    # RED overall is expected and is not what this case grades: superseding a cascade ROOT trips
    # other rules by design. The verdict here is the ABSENCE of the seal complaint.
    case("[RE-CUT] a twin whose TARGET was superseded no longer holds the seal", "RED",
         lambda d: (edit(d, "cascade.json", lambda n: n.__setitem__("superseded_by", "PC-B2")),
                    edit(d, "PC-SEAL.json", lambda n: n.__setitem__(
                        "blocked_by", ["PC-B1"]))),
         absent="must be blocked_by EVERY plan-QA twin"),
    # POSITIVE CONTROL: with the target NOT superseded, dropping its twins from the seal must still
    # be reported, or the case above proves the rule is off rather than the field being read.
    case("[RE-CUT] dropping a live target's twins from the seal still reports", "RED",
         lambda d: edit(d, "PC-SEAL.json", lambda n: n.__setitem__("blocked_by", ["PC-B1"])),
         needle="must be blocked_by EVERY plan-QA twin"),

    # DISCHARGE. A lens refuted past DL-237's cap and its finding was then repaired at bytes; no
    # rerun exists to grade the repair, so without this the seal blocks on a node that can never
    # start and the orchestrator lifts the seal by hand — the DL-313 breach.
    # The POSITIVE CONTROL comes first: the rule must still fire on an UNdischarged refutation, or
    # the pass below is the rule being off rather than the field being read.
    case("[DISCHARGE] an undischarged terminal lens still strands its seal", "RED",
         lambda d: edit(d, "PC-plan-qa-falsification.json", lambda n: (
             n.__setitem__("status", "failed"),
             n.__setitem__("outcome", {"verdict": "refuted", "ts": "2026-09-09",
                                       "evidence": "fixture: lens refuted"}))),
         needle="is FAILED and therefore terminal"),
    case("[DISCHARGE] a discharged terminal lens no longer strands its seal", "GREEN",
         lambda d: edit(d, "PC-plan-qa-falsification.json", lambda n: (
             n.__setitem__("status", "failed"),
             n.__setitem__("outcome", {"verdict": "refuted", "ts": "2026-09-09",
                                       "evidence": "fixture: lens refuted"}),
             n.__setitem__("discharged", {"by": "orchestrator", "ts": "2026-09-10",
                                          "repaired": "the second conjunct is deleted",
                                          "residual": "no lens has re-graded the tree"}))),
         absent="is FAILED and therefore terminal"),
    # And it must not become a blanket clearance: a COMPLETE seal over a live blocker is still red.
    case("[DISCHARGE] a discharged lens does not clear a seal's OTHER open blocker", "RED",
         lambda d: (edit(d, "PC-plan-qa-falsification.json", lambda n: (
             n.__setitem__("status", "failed"),
             n.__setitem__("outcome", {"verdict": "refuted", "ts": "2026-09-09",
                                       "evidence": "fixture: lens refuted"}),
             n.__setitem__("discharged", {"by": "orchestrator", "ts": "2026-09-10",
                                          "repaired": "the second conjunct is deleted",
                                          "residual": "no lens has re-graded the tree"}))),
                    complete("PC-SEAL.json")(d)),
         needle="seal is COMPLETE while"),
    # A LENS ON A SUPERSEDED TARGET is history the successor's own twins replace. POSITIVE CONTROL
    # first: a failed target with NO successor still strands its twin.
    case("[SUPERSEDED-TARGET] a twin on a failed, unsucceeded target still reports", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: n.__setitem__("status", "failed")),
         needle="PC-B1-build-qa-proof: blocked_by 'PC-B1', which is FAILED"),
    case("[SUPERSEDED-TARGET] a twin on a superseded target is not reported", "RED",
         lambda d: edit(d, "PC-B1.json", lambda n: (n.__setitem__("status", "failed"),
                                                   n.__setitem__("superseded_by", "PC-B2"))),
         absent="PC-B1-build-qa-proof: blocked_by 'PC-B1', which is FAILED"),
    # A COMPLETE NODE WAS NEVER WAITING TO START, so "can never start" is false about it. Its edge to
    # a failed record is history (a finished twin bound to the superseded target it graded), and the
    # ordering defect, if any, is the complete-before-blocker rule's to report — which still fires.
    case("[TERMINAL] a complete node over a failed blocker is not called unstartable", "RED",
         lambda d: (edit(d, "PC-plan-qa-falsification.json", lambda n: (
             n.__setitem__("status", "failed"),
             n.__setitem__("outcome", {"verdict": "refuted", "ts": "2026-09-09",
                                       "evidence": "fixture: lens refuted"}))),
                    complete("PC-SEAL.json")(d)),
         absent="is FAILED and therefore terminal"),

    # --- EVIDENCE IS THE FINDING, NEVER ITS ADDRESS. `node.py` refuses new pointers at the
    # write; this rule is where the ones already landed become visible. The severity split is
    # the whole point: a pointer beside real content is cosmetic, while a pointer that is a
    # record's ONLY evidence and resolves to nothing means the node reads as graded and carries
    # nothing — §5 fails closed, and 58 such nodes are `complete` in this tree.
    case("[POINTER] evidence that is ONLY a dangling path is BLOCKING", "RED",
         lambda d: edit(d, "PC-plan-qa-proof.json", lambda n: (
             n.__setitem__("status", "complete"),
             n.__setitem__("outcome", {"verdict": "supported", "ts": "2026-09-09",
                                       "evidence": [MISSING_POINTER]}))),
         needle=["FAIL: PC-plan-qa-proof: outcome.evidence[0] is a PATH, not a finding",
                 "(target MISSING)",
                 "carries NO evidence under a `complete` verdict"]),
    case("[POINTER] a pointer beside real content is an ADVISORY, not a RED", "GREEN",
         lambda d: edit(d, "PC-plan-qa-proof.json", lambda n: (
             n.__setitem__("status", "complete"),
             n.__setitem__("outcome", {"verdict": "supported", "ts": "2026-09-09",
                                       "evidence": [MISSING_POINTER, FINDING]}))),
         needle="ADVISORY: PC-plan-qa-proof: outcome.evidence[0] is a PATH, not a finding",
         absent="carries NO evidence"),
    case("[POINTER] a sole pointer whose target EXISTS is an ADVISORY", "GREEN",
         lambda d: edit(d, "PC-plan-qa-proof.json", lambda n: (
             n.__setitem__("status", "complete"),
             n.__setitem__("outcome", {"verdict": "supported", "ts": "2026-09-09",
                                       "evidence": [LIVE_POINTER]}))),
         needle="ADVISORY: PC-plan-qa-proof: outcome.evidence[0] is a PATH",
         absent=["(target MISSING)", "carries NO evidence"]),
    # THE FALSE-POSITIVE DIRECTION IS THE EXPENSIVE ONE. 1609 real entries quote a path inside a
    # sentence, and 8116 `context_blocks[].ref` values ARE paths by design — a rule that flagged
    # either would be switched off, which is worse than not having it.
    case("[POINTER] a path quoted inside a finding is not flagged", "GREEN",
         lambda d: edit(d, "PC-plan-qa-proof.json", lambda n: (
             n.__setitem__("status", "complete"),
             n.__setitem__("outcome", {"verdict": "supported", "ts": "2026-09-09",
                                       "evidence": [FINDING]}))),
         absent="is a PATH, not a finding"),
    case("[POINTER] context_blocks[].ref is a code coordinate and is never flagged", "GREEN",
         lambda d: None, absent="is a PATH, not a finding"),
    case("[POINTER] a comment body that is a bare path is reported", "GREEN",
         lambda d: edit(d, "PC-B2.json", lambda n: n.__setitem__(
             "comments", [{"ts": "2026-09-09", "author": "orch", "body": MISSING_POINTER}])),
         needle="ADVISORY: PC-B2: comments[0].body is a PATH, not a finding"),

    pointer_pattern_agrees(),
]

print(f"\n{sum(RESULTS)}/{len(RESULTS)} passed")
sys.exit(0 if all(RESULTS) else 1)
