"""Tests for node.py — the refusals are the product, so each must FIRE.

A writer that accepts everything is a file write with extra steps.

The fixture is SYNTHESIZED, never a live cascade directory. A suite copying one
asserts on state nobody owns: an orchestrator reparenting a twin corpus-wide moves
the record into conformance and reddens the writer's suite, a verdict about the
sweep rather than about node.py. Both operands are minted here and live only in a
tempdir, so nothing under docs/cascades/ is read and nothing survives the run.

    python3 -B .claude/skills/cascade/node_test.py
"""
import importlib.util, json, pathlib, shlex, subprocess, sys, tempfile

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[2]
NODE, CHECK = HERE / "node.py", HERE / "check_nodes.py"
GATE = REPO / ".claude" / "hooks" / "subagent_gate.py"
# The gate's exemption pins a repo-relative path, so the round-trip must use it.
NODE_REL = ".claude/skills/cascade/node.py"


def _rec(**kw):
    """A schema-complete record; <kw> overrides. Defaults carry NO file:line prose.

    Every key the checker knows is present, so a case's assertion turns on the field
    it names rather than on a neighbouring rule the corpus happens to trip.
    """
    r = {"id": None, "cascade": "fx", "parent": None, "structural_type": "droplet",
         "kind": "build", "lens": None, "title": "fixture node",
         "objective": "A synthesized node for the writer's own suite.",
         "status": "pending", "risky": False, "blocked_by": [], "paths": [],
         "crates": [], "context_blocks": [],
         "acceptance": ["The writer accepts or refuses exactly as this case names."],
         "sizing": {"prod_symbols": 0, "prod_loc": 0, "test_loc": 0, "prod_files": 0},
         "validation_plan": ["run the writer's own suite and read the verdict token"],
         "unknowns": [], "seams": [], "require_children_complete": False,
         "target_id": None, "qa_phase": None, "comments": [], "outcome": None}
    r.update(kw)
    return r


FIXTURE = {
    "cascade": _rec(id="PC", structural_type="cascade", kind="plan",
                    title="Fixture cascade root"),
    "PC-SEAL": _rec(id="PC-SEAL", structural_type="confluence", kind="seal",
                    title="Seal: planning closed",
                    blocked_by=["PC-plan-qa-proof", "PC-plan-qa-falsification"]),
    # THE BLOCKER THE UNBLOCK CASES RETRACT, and the reason this fixture cannot be a live
    # record: check_nodes.py REFUSES a plan-QA twin that carries one, so the corpus is right
    # to hold none and the retraction still needs something to retract.
    "PC-plan-qa-proof": _rec(id="PC-plan-qa-proof", kind="qa-proof", target_id="PC",
                             qa_phase="plan", blocked_by=["PC"],
                             title="Plan-QA proof of the fixture"),
    "PC-plan-qa-falsification": _rec(
        id="PC-plan-qa-falsification", kind="qa-falsification", target_id="PC",
        qa_phase="plan", title="Plan-QA falsification of the fixture"),
    "PC-P0": _rec(id="PC-P0", parent="PC", kind="probe",
                  title="Control probe, ordered before planning closes"),
    "PC-B1": _rec(id="PC-B1", parent="PC", blocked_by=["PC-SEAL", "PC-P0"],
                  title="Fixture builder 1"),
    "PC-B2": _rec(id="PC-B2", parent="PC", blocked_by=["PC-SEAL"],
                  title="Fixture builder 2"),
}


def pristine_text(stem) -> str:
    """The record's bytes as build_fixture laid them down — node.py's own rendering.

    Matching `save()` is what lets a REFUSED case assert byte-identity: any other
    spelling would differ from an accepted write for formatting reasons alone.
    """
    return json.dumps(FIXTURE[stem], indent=2) + "\n"


def build_fixture(dst):
    dst.mkdir(parents=True)
    for stem in FIXTURE:
        (dst / f"{stem}.json").write_text(pristine_text(stem))


def run(dst, *argv):
    r = subprocess.run([sys.executable, "-B", str(NODE), *argv[:1], str(dst), *argv[1:]],
                       capture_output=True, text=True)
    return r.returncode, (r.stdout + r.stderr)


def case(label, expect, *argv, after=None, pre=None, out_has=None, out_lacks=None):
    with tempfile.TemporaryDirectory() as tmp:
        dst = pathlib.Path(tmp) / "c"
        build_fixture(dst)
        # One step or several. A nested sequence is the only way to reach a state that
        # takes more than one verb to build, and a rerun chain is exactly that.
        steps = pre if pre and isinstance(pre[0], (list, tuple)) else ([pre] if pre else [])
        for step in steps:
            prc, pout = run(dst, *step)
            if prc:
                print(f"FAIL  [setup ] {label} — pre-step refused: {pout.strip()[:160]}")
                return False
        rc, out = run(dst, *argv)
        got = "REFUSE" if rc else "OK"
        ok = (got == expect and (out_has is None or out_has in out)
              and (out_lacks is None or out_lacks not in out))
        if ok and after:
            ok = after(dst)
        print(f"{'ok  ' if ok else 'FAIL'}  [{expect:6}] {label}")
        if not ok:
            print("        " + out.strip().replace("\n", "\n        ")[:300])
        return ok


def node(dst, nid):
    return json.loads((dst / f"{nid}.json").read_text())


def block(dst, nid, ref):
    for b in node(dst, nid).get("context_blocks") or []:
        if b.get("ref") == ref:
            return b
    return {}


def accusations(dst) -> set:
    """Every FAIL line the validator emits, or a sentinel if it never finished.

    A set difference is the only way to say 'this problem went and no other came' — the
    reason a fix is graded is precisely that a graph edit can trade one violation for another.
    """
    r = subprocess.run([sys.executable, "-B", str(CHECK), str(dst)],
                       capture_output=True, text=True)
    out = (r.stdout + r.stderr).splitlines()
    if not any(ln.startswith("RESULT:") for ln in out):
        return {"VALIDATOR DID NOT COMPLETE"}
    return {ln.strip() for ln in out if "FAIL:" in ln}


def baseline() -> set:
    with tempfile.TemporaryDirectory() as tmp:
        dst = pathlib.Path(tmp) / "c"
        build_fixture(dst)
        return accusations(dst)


BASELINE = baseline()


def solely_resolved(needle):
    """Exactly the accusation containing <needle> is gone, and nothing new arrived."""
    def check(dst):
        now = accusations(dst)
        gone = BASELINE - now
        return not (now - BASELINE) and len(gone) == 1 and needle in gone.pop()
    return check


def untouched_except_blockers(nid):
    """Every field but blocked_by is byte-identical to the pristine fixture record."""
    def check(dst):
        was = json.loads(pristine_text(nid))
        now = node(dst, nid)
        keys = list(now)
        was.pop("blocked_by")
        now.pop("blocked_by")
        return was == now and keys == list(json.loads(pristine_text(nid)))
    return check


def unaccused(dst, nid):
    """The fixture is RED for reasons that predate the new record; only the record is on trial.

    A whole-directory green would test the fixture, not node.py. Absence of FAIL lines is only
    evidence once the validator is proven to have run to completion, hence the RESULT: guard.
    """
    r = subprocess.run([sys.executable, "-B", str(CHECK), str(dst)],
                       capture_output=True, text=True)
    out = (r.stdout + r.stderr).splitlines()
    ran = any(ln.startswith("RESULT:") for ln in out)
    return ran and not [ln for ln in out if "FAIL:" in ln and nid in ln]


# The clause a planner could not write: every character below is a shell operator
# somewhere, and each one has to arrive in the record unchanged.
METACHAR_CLAUSE = ("run check_nodes.py; assert exit 0 (not 1) | "
                   "rg 'acceptance|validation_plan' shows both fields populated")
METACHAR_STEP = ("python3 -B .claude/skills/cascade/node_test.py; "
                 "expect exit 0 (not 1) | rg 'FAIL|REFUSE' over the output is empty")


# A REAL span of a REAL file, so the checker's anchor_text comparison actually runs against
# bytes. The range is a coordinate into a file that moves — anything inserted above shifts it —
# so it is re-derived whenever node.py changes. anchor_text is what makes a stale range fail
# LOUDLY here rather than resolve against whatever bytes drifted into the numbers.
ANCHOR_REF = ".claude/skills/cascade/node.py:124-150"
ANCHOR_TEXT = "def _parse_blocks"

# The set a refuted lens disowns, and the two blocks that replace it. Both replacement refs are
# REAL, so the validator's resolution rules run on the bytes rather than skipping an unresolvable
# ref and certifying green by silence.
STALE_BLOCKS = ["ref=stale/one.rs:1-4,anchor_state=new,label=first stale",
                "ref=stale/two.rs:1-4,anchor_state=new,label=second stale",
                "ref=stale/three.rs:1-4,anchor_state=new,label=third stale"]
STALE_REFS = ["stale/one.rs:1-4", "stale/two.rs:1-4", "stale/three.rs:1-4"]
ANCHOR_STALE = ("anchor", "--id", "PC-B1",
                *[arg for spec in STALE_BLOCKS for arg in ("--context-block", spec)])
CB_EXISTING = "ref=.claude/skills/cascade/node.py:198-229,anchor_state=existing,kind=code"
CB_NEW = "ref=.claude/skills/cascade/node_test.py:1,anchor_state=new,label=x"
CB_WANT = [{"ref": ".claude/skills/cascade/node.py:198-229",
            "anchor_state": "existing", "kind": "code"},
           {"ref": ".claude/skills/cascade/node_test.py:1",
            "anchor_state": "new", "label": "x"}]


def _gate_allows(cmd: str) -> bool:
    payload = {"hook_event_name": "PreToolUse", "tool_name": "Bash",
               "agent_id": "t", "agent_type": "cas_rs_plan", "cwd": str(REPO),
               "tool_input": {"command": cmd}}
    r = subprocess.run([sys.executable, "-B", str(GATE)], input=json.dumps(payload),
                       capture_output=True, text=True, cwd=str(REPO))
    return not (r.stdout or "").strip()


def metachar_prose_survives_amendment() -> bool:
    """THE ORACLE: prose bearing shell operators round-trips, and both fields amend.

    Runs the REAL producer — a command string the gate rules on and a shell then
    executes — because a direct argv call proves nothing about the two layers that
    actually ate the clause: a quote-blind gate split, and the shell itself.
    """
    label = "metachar prose survives gate + shell + amendment of both fields"
    with tempfile.TemporaryDirectory() as tmp:
        dst = pathlib.Path(tmp) / "c"
        build_fixture(dst)
        q, nid = shlex.quote, "PC-B12"
        cmds = [
            f"python3 -B {NODE_REL} create {q(str(dst))} --id {nid} --cascade pdfcaps"
            f" --structural-type droplet --kind build --title t --objective o"
            f" --acceptance {q(METACHAR_CLAUSE)}",
            f"python3 -B {NODE_REL} replace {q(str(dst))} --id {nid}"
            f" --field acceptance --value {q(METACHAR_CLAUSE)}",
            f"python3 -B {NODE_REL} replace {q(str(dst))} --id {nid}"
            f" --field validation_plan --value {q(METACHAR_STEP)}",
        ]
        for cmd in cmds:
            if not _gate_allows(cmd):
                print(f"FAIL  [gate  ] {label} — gate denied: {cmd[:110]}")
                return False
            r = subprocess.run(cmd, shell=True, cwd=str(REPO),
                               capture_output=True, text=True)
            if r.returncode:
                print(f"FAIL  [write ] {label} — {(r.stdout + r.stderr).strip()[:200]}")
                return False
        rec = node(dst, nid)
        ok = (rec["acceptance"] == [METACHAR_CLAUSE]
              and rec["validation_plan"] == [METACHAR_STEP])
        print(f"{'ok  ' if ok else 'FAIL'}  [{'OK':6}] {label}")
        if not ok:
            print(f"        acceptance={rec['acceptance']!r}")
            print(f"        validation_plan={rec['validation_plan']!r}")
        return ok


def create_and_replace_agree_on_paths() -> bool:
    """Two spellings of one scope blind the concurrent-write rule on the field being repaired.

    That rule compares path elements for EQUALITY, so a `replace` half that does not equal
    the `create` half stops detecting the collision it exists to catch — and it stops on the
    one field a refuted lens just touched.
    """
    label = "create and replace spell the SAME paths array from the same elements"
    elements = ["--value", "a/x.rs,a/y.rs", "--value", "b/z.rs"]
    want = ["a/x.rs", "a/y.rs", "b/z.rs"]
    with tempfile.TemporaryDirectory() as tmp:
        dst = pathlib.Path(tmp) / "c"
        build_fixture(dst)
        made = [("create", "--id", "PC-C1", "--cascade", "fx", "--structural-type",
                 "droplet", "--kind", "build", "--title", "t", "--objective", "o",
                 "--paths", "a/x.rs,a/y.rs", "--paths", "b/z.rs"),
                ("create", "--id", "PC-C2", "--cascade", "fx", "--structural-type",
                 "droplet", "--kind", "build", "--title", "t", "--objective", "o",
                 "--paths", "stale/superseded.rs"),
                ("replace", "--id", "PC-C2", "--field", "paths", *elements)]
        for step in made:
            rc, out = run(dst, *step)
            if rc:
                print(f"FAIL  [OK    ] {label} — {' '.join(step[:4])}: {out.strip()[:200]}")
                return False
        created, replaced = node(dst, "PC-C1")["paths"], node(dst, "PC-C2")["paths"]
        ok = created == want and replaced == want
        print(f"{'ok  ' if ok else 'FAIL'}  [{'OK':6}] {label}")
        if not ok:
            print(f"        create={created!r}\n        replace={replaced!r}")
        return ok


PACKED = ["a/x.rs,a/y.rs,b/z.rs"]
REPEATED = ["a/x.rs", "a/y.rs", "b/z.rs"]


def paths_agree_across_shapes(label, create_shape, replace_shape) -> bool:
    """Pins the whole shape matrix so a LATER divergence between the two writers cannot land
    unnoticed.

    GUARD, never an oracle: one splitter serves both writers, so no combination here can
    fail on current bytes, and the crossed pairs are redundant with the same-shape ones.
    A tripwire on a future split, not evidence of a present defect.
    """
    want = ["a/x.rs", "a/y.rs", "b/z.rs"]
    with tempfile.TemporaryDirectory() as tmp:
        dst = pathlib.Path(tmp) / "c"
        build_fixture(dst)
        create = ["create", "--id", "PC-D1", "--cascade", "fx", "--structural-type",
                  "droplet", "--kind", "build", "--title", "t", "--objective", "o"]
        for element in create_shape:
            create += ["--paths", element]
        stale = ["create", "--id", "PC-D2", "--cascade", "fx", "--structural-type",
                 "droplet", "--kind", "build", "--title", "t", "--objective", "o",
                 "--paths", "stale/superseded.rs"]
        repair = ["replace", "--id", "PC-D2", "--field", "paths"]
        for element in replace_shape:
            repair += ["--value", element]
        for step in (create, stale, repair):
            rc, out = run(dst, *step)
            if rc:
                print(f"FAIL  [OK    ] {label} — {' '.join(step[:4])}: {out.strip()[:200]}")
                return False
        created, replaced = node(dst, "PC-D1")["paths"], node(dst, "PC-D2")["paths"]
        ok = created == want and replaced == want
        print(f"{'ok  ' if ok else 'FAIL'}  [{'OK':6}] {label}")
        if not ok:
            print(f"        create={created!r}\n        replace={replaced!r}")
        return ok


def value_file_flattens_into_a_path_shaped_field() -> bool:
    """The file route is taken precisely when a shell must not touch the scope, so it may
    not be the one route that lands a shape no other route lands.

    A whole-line element stores a packed path the concurrent-write rule can never match,
    and the caller who reached for a file did so to make the write SAFER.
    """
    label = "a --value-file line reaches paths as one element per path"
    want = ["crates/hylla-mcp/src/tools/gdd.rs", "crates/hylla-gdd/src/lib.rs"]
    with tempfile.TemporaryDirectory() as tmp:
        dst = pathlib.Path(tmp) / "c"
        build_fixture(dst)
        src = pathlib.Path(tmp) / "scope.txt"
        src.write_text(",".join(want) + "\n")
        rc, out = run(dst, "replace", "--id", "PC-B1", "--field", "paths",
                      "--value-file", str(src))
        got = node(dst, "PC-B1")["paths"] if not rc else None
        ok = not rc and got == want
        print(f"{'ok  ' if ok else 'FAIL'}  [{'OK':6}] {label}")
        if not ok:
            print(f"        rc={rc} paths={got!r}\n        {out.strip()[:200]}")
        return ok


# The contract as a reader of --help sees it today. Whitespace-free because argparse wraps
# mid-token at any terminal width.
EXPECT_CB_HELP = ("ref=<path-or-symbol>,anchor_state=existing|new"
                  "[,anchor_text=][,importance=][,kind=][,label=];repeatable")


def help_advertises_every_accepted_context_block_key() -> bool:
    """Both sanctioned --context-block flags advertise every key the parser accepts.

    A key the help omits is a key no reader can discover, and the writer REQUIRES two of
    these. The accepted set is read out of the module rather than restated, because a third
    copy of the list is the defect. The literal pins the current contract: help derived from
    CB_KEYS reddens this the moment a key joins the set, with no hand edit to any help string
    — the only thing that separates a derivation from a correct hand-written list.
    """
    label = "both --context-block help strings advertise every accepted key"
    spec = importlib.util.spec_from_file_location("node_under_test", NODE)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    ok, detail = True, []
    for verb in ("create", "anchor"):
        r = subprocess.run([sys.executable, "-B", str(NODE), verb, "--help"],
                           capture_output=True, text=True)
        got = "".join((r.stdout + r.stderr).split())
        missing = sorted(k for k in mod.CB_KEYS if f"{k}=" not in got)
        pinned = EXPECT_CB_HELP in got
        if missing or not pinned:
            ok = False
            detail.append(f"{verb}: unadvertised={missing} contract_intact={pinned}")
    print(f"{'ok  ' if ok else 'FAIL'}  [{'OK':6}] {label}")
    if not ok:
        print("        " + "\n        ".join(detail))
    return ok


# The refutation itself. `failed` is terminal, which is what wedges every dependent.
REFUTE = ("outcome", "--id", "PC-plan-qa-falsification", "--verdict", "refuted (3 blocking)",
          "--status", "failed", "--ts", "2026-08-30")
R2 = "PC-plan-qa-falsification-r2"


def mint_round(rid):
    return ("create", "--id", rid, "--cascade", "fx", "--structural-type", "droplet",
            "--kind", "qa-falsification", "--title", "t", "--objective", "o",
            "--target-id", "PC", "--qa-phase", "plan")


def tree(dst) -> dict:
    return {f.name: f.read_text() for f in dst.glob("*.json")}


def rerun_leaves_the_refutation_byte_identical() -> bool:
    """THE RECORD OF WHAT WAS FOUND SURVIVES. A rerun supersedes; it never edits or deletes.

    Snapshotted after the refutation lands, so the comparison is against the real
    terminal record rather than against the pristine pending one it replaced.
    """
    label = "rerun leaves the refuted record byte-identical and in place"
    with tempfile.TemporaryDirectory() as tmp:
        dst = pathlib.Path(tmp) / "c"
        build_fixture(dst)
        for step in (("block", "--id", "PC-P0", "--on", "PC-plan-qa-falsification"), REFUTE):
            rc, out = run(dst, *step)
            if rc:
                print(f"FAIL  [setup ] {label} — {out.strip()[:160]}")
                return False
        was = (dst / "PC-plan-qa-falsification.json").read_text()
        rc, out = run(dst, "rerun", "--id", "PC-plan-qa-falsification")
        now = (dst / "PC-plan-qa-falsification.json").read_text()
        ok = rc == 0 and now == was and json.loads(now)["status"] == "failed"
        print(f"{'ok  ' if ok else 'FAIL'}  [{'OK':6}] {label}")
        if not ok:
            print("        " + out.strip()[:200])
        return ok


def rerun_refusal_leaves_the_tree_byte_identical() -> bool:
    """A PARTIAL RE-POINT IS WORSE THAN NONE: half the dependents moved, silently.

    Every refusal is checked against the WHOLE directory, not the named record — the
    re-point writes files the caller never names, so that is where a leak would land.
    """
    label = "every rerun refusal leaves the whole tree byte-identical"
    refusals = [
        ("rerun", "--id", "PC-plan-qa-falsification"),   # still pending, not refuted
        ("rerun", "--id", "PC-B1"),                      # not a lens at all
        ("rerun", "--id", "PC-NOPE"),                    # no such record
    ]
    ok = True
    for argv in refusals:
        with tempfile.TemporaryDirectory() as tmp:
            dst = pathlib.Path(tmp) / "c"
            build_fixture(dst)
            was = tree(dst)
            rc, out = run(dst, *argv)
            if rc == 0 or tree(dst) != was:
                print(f"FAIL  [REFUSE] {label} — {argv[-1]}: rc={rc}")
                print("        " + out.strip()[:200])
                ok = False
    print(f"{'ok  ' if ok else 'FAIL'}  [{'REFUSE':6}] {label}")
    return ok


R = [
    # --- `rerun`: a refuted twin is terminal, so every dependent is stranded until it is
    # moved onto the replacement. The move is the step a human forgets. ---
    case("rerun re-points EVERY dependent, not only the seal", "OK",
         "rerun", "--id", "PC-plan-qa-falsification",
         pre=[("block", "--id", "PC-P0", "--on", "PC-plan-qa-falsification"), REFUTE],
         out_has="REPOINTED PC-SEAL",
         after=lambda d: node(d, "PC-SEAL")["blocked_by"] == ["PC-plan-qa-proof", R2]
         and node(d, "PC-P0")["blocked_by"] == [R2]),
    case("the replacement carries target, lens, kind, phase, parent and objective", "OK",
         "rerun", "--id", "PC-plan-qa-falsification", pre=[REFUTE],
         after=lambda d: [node(d, R2)[k] for k in
                          ("kind", "target_id", "qa_phase", "parent", "objective", "cascade")]
         == [FIXTURE["PC-plan-qa-falsification"][k] for k in
             ("kind", "target_id", "qa_phase", "parent", "objective", "cascade")]),
    case("the replacement starts pending with no outcome and no comments", "OK",
         "rerun", "--id", "PC-plan-qa-falsification", pre=[REFUTE],
         after=lambda d: (node(d, R2)["status"], node(d, R2)["outcome"],
                          node(d, R2)["comments"]) == ("pending", None, [])),
    # THE 2-CYCLE. A plan twin blocking on its own target makes the seal's pair unorderable,
    # so the edge is dropped and NAMED rather than carried forward.
    case("a plan-QA replacement carries NO blocked_by", "OK",
         "rerun", "--id", "PC-plan-qa-falsification",
         pre=[("block", "--id", "PC-plan-qa-falsification", "--on", "PC"), REFUTE],
         out_has="DROPPED blocked_by 'PC'",
         after=lambda d: node(d, R2)["blocked_by"] == []),
    # The build lens is the opposite case: without the edge to its target it dispatches
    # before the work exists.
    case("a build-QA replacement KEEPS the edge to its target", "OK",
         "rerun", "--id", "PC-B1-build-qa-proof",
         pre=[("create", "--id", "PC-B1-build-qa-proof", "--cascade", "fx",
               "--structural-type", "droplet", "--kind", "qa-proof", "--title", "t",
               "--objective", "o", "--target-id", "PC-B1", "--qa-phase", "build",
               "--blocked-by", "PC-B1"),
              ("outcome", "--id", "PC-B1-build-qa-proof", "--verdict", "refuted",
               "--status", "failed", "--ts", "2026-08-30")],
         after=lambda d: node(d, "PC-B1-build-qa-proof-r2")["blocked_by"] == ["PC-B1"]),
    # THE SUFFIX IS SCANNED, NEVER ASSUMED. A gap in the chain breaks the successor walk
    # that decides which round a seal is still waiting on.
    case("the round suffix increments past -r3 to -r4", "OK",
         "rerun", "--id", "PC-plan-qa-falsification-r3",
         pre=[mint_round(R2), mint_round("PC-plan-qa-falsification-r3"),
              ("outcome", "--id", "PC-plan-qa-falsification-r3", "--verdict", "refuted",
               "--status", "failed", "--ts", "2026-08-30")],
         after=lambda d: (d / "PC-plan-qa-falsification-r4.json").exists()),
    # Naming a stale round still mints the NEXT unused one, so the chain stays contiguous.
    case("naming an older round still mints max+1, never a duplicate", "OK",
         "rerun", "--id", "PC-plan-qa-falsification",
         pre=[mint_round(R2), mint_round("PC-plan-qa-falsification-r3"), REFUTE],
         after=lambda d: (d / "PC-plan-qa-falsification-r4.json").exists()),
    case("rerun of a node that is not failed is REFUSED", "REFUSE",
         "rerun", "--id", "PC-plan-qa-falsification",
         out_has="not 'failed'"),
    case("rerun of a failed BUILD droplet is REFUSED — only a lens has rounds", "REFUSE",
         "rerun", "--id", "PC-B1",
         pre=[("outcome", "--id", "PC-B1", "--verdict", "abandoned", "--status", "failed",
               "--ts", "2026-08-30")],
         out_has="not a QA lens"),
    case("the replacement is a record the VALIDATOR accepts", "OK",
         "rerun", "--id", "PC-plan-qa-falsification", pre=[REFUTE],
         after=lambda d: unaccused(d, R2)),

    rerun_leaves_the_refutation_byte_identical(),
    rerun_refusal_leaves_the_tree_byte_identical(),

    # --- status transitions are a state machine, not a free field ---
    case("pending -> in_progress", "OK",
         "set", "--id", "PC-B1", "--field", "status", "--value", "in_progress",
         after=lambda d: node(d, "PC-B1")["status"] == "in_progress"),
    case("pending -> complete is illegal (skips in_progress)", "REFUSE",
         "set", "--id", "PC-B1", "--field", "status", "--value", "complete"),
    case("bogus status refused", "REFUSE",
         "set", "--id", "PC-B1", "--field", "status", "--value", "done"),

    # --- the fields the tool does not expose are UNREACHABLE, not merely denied ---
    case("sizing is not settable (DL-152: builder never authors it)", "REFUSE",
         "set", "--id", "PC-B1", "--field", "sizing", "--value", "x"),
    case("comments not settable — append-only via `comment`", "REFUSE",
         "set", "--id", "PC-B1", "--field", "comments", "--value", "[]"),
    case("outcome not settable — has its own transition-checked path", "REFUSE",
         "set", "--id", "PC-B1", "--field", "outcome", "--value", "{}"),
    case("blocked_by not settable — has `block`, which checks existence", "REFUSE",
         "set", "--id", "PC-B1", "--field", "blocked_by", "--value", "[]"),

    # --- `replace` rewrites a list WHOLE. Its refusals are what keep the verb from
    # becoming a general field writer, and what keep an ordering edge on its own verb. ---
    case("replace refuses blocked_by — an edge moves one at a time", "REFUSE",
         "replace", "--id", "PC-B1", "--field", "blocked_by", "--value", "PC-B2"),
    case("replace refuses sizing — planner authors it, QA re-derives it", "REFUSE",
         "replace", "--id", "PC-B1", "--field", "sizing", "--value", "x"),
    case("replace refuses status — a scalar belongs to `set`", "REFUSE",
         "replace", "--id", "PC-B1", "--field", "status", "--value", "complete"),
    case("replace with no value refuses — emptying is the defect it repairs", "REFUSE",
         "replace", "--id", "PC-B1", "--field", "acceptance"),
    case("replace refuses a blank-only value", "REFUSE",
         "replace", "--id", "PC-B1", "--field", "acceptance", "--value", "   "),
    case("replace rewrites the whole list, dropping what was there", "OK",
         "replace", "--id", "PC-B1", "--field", "acceptance",
         "--value", "only clause now",
         after=lambda d: node(d, "PC-B1")["acceptance"] == ["only clause now"]),
    case("replace refuses a backticked value — a shell may have eaten it", "REFUSE",
         "replace", "--id", "PC-B1", "--field", "acceptance",
         "--value", f"names {chr(96)}apply{chr(96)} literally"),

    # --- a REFUTED file scope is corrected in the array the concurrent-write rule reads,
    # never only in prose beside it. paths and crates are path-shaped, so they flatten like
    # `create`; prose stays whole, because a separator with no escape shreds a clause. ---
    case("replace rewrites crates, flattening exactly as create does", "OK",
         "replace", "--id", "PC-B1", "--field", "crates",
         "--value", "hylla-model,hylla-storage", "--value", "hylla-mcp",
         after=lambda d: node(d, "PC-B1")["crates"] ==
         ["hylla-model", "hylla-storage", "hylla-mcp"]),
    case("replace --field paths with no value still refuses — a truncated line "
         "cannot blank a scope", "REFUSE",
         "replace", "--id", "PC-B1", "--field", "paths",
         out_has="an empty list is the state this verb repairs"),
    case("a comma-bearing acceptance clause is still ONE clause after replace", "OK",
         "replace", "--id", "PC-B1", "--field", "acceptance",
         "--value", "returns zero, and the run exits 0",
         after=lambda d: node(d, "PC-B1")["acceptance"] ==
         ["returns zero, and the run exits 0"]),
    # A separator alone flattens to nothing, so the emptying check only sees the truth
    # once the split has already run. Reading the exit code alone would pass over a
    # scope blanked on the way to the refusal.
    case("replace --field paths with a separator-only value refuses and the scope "
         "SURVIVES", "REFUSE",
         "replace", "--id", "PC-B1", "--field", "paths", "--value", ",",
         pre=("replace", "--id", "PC-B1", "--field", "paths", "--value", "a/x.rs,a/y.rs"),
         out_has="an empty list is the state this verb repairs",
         after=lambda d: node(d, "PC-B1")["paths"] == ["a/x.rs", "a/y.rs"]),
    case("a comma-bearing validation step is still ONE step after replace", "OK",
         "replace", "--id", "PC-B1", "--field", "validation_plan",
         "--value", "run the suite, read the token, and expect 0 failures",
         after=lambda d: node(d, "PC-B1")["validation_plan"] ==
         ["run the suite, read the token, and expect 0 failures"]),

    # --- A blank beside a non-blank is a value the shell ate before this writer saw it.
    # Keeping the survivors writes a scope narrower than the one typed and reports OK, so
    # the whole call refuses and the record stays as it was. Each element kind reaches the
    # record by its own route, so each is proven separately, and each refusal is paired
    # with the same list minus the blank — a guard that refused everything would satisfy
    # the refusal cases alone. ---
    case("replace --field paths refuses a blank beside a real path, naming the counts, "
         "and the record is byte-identical", "REFUSE",
         "replace", "--id", "PC-B1", "--field", "paths",
         "--value", "a/x.rs", "--value", "",
         out_has="2 element(s), 1 usable",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),
    case("replace --field paths writes the same list once the blank is gone", "OK",
         "replace", "--id", "PC-B1", "--field", "paths",
         "--value", "a/x.rs", "--value", "a/y.rs",
         after=lambda d: node(d, "PC-B1")["paths"] == ["a/x.rs", "a/y.rs"]),
    case("replace --field acceptance refuses a blank beside a real clause and the "
         "record is byte-identical", "REFUSE",
         "replace", "--id", "PC-B1", "--field", "acceptance",
         "--value", "the run exits 0", "--value", "   ",
         out_has="2 element(s), 1 usable",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),
    case("replace --field acceptance writes both clauses once the blank is gone", "OK",
         "replace", "--id", "PC-B1", "--field", "acceptance",
         "--value", "the run exits 0", "--value", "the record is unchanged",
         after=lambda d: node(d, "PC-B1")["acceptance"] ==
         ["the run exits 0", "the record is unchanged"]),
    case("replace --field context_blocks refuses a blank beside a real block and the "
         "record is byte-identical", "REFUSE",
         "replace", "--id", "PC-B1", "--field", "context_blocks",
         "--value", CB_EXISTING, "--value", "",
         out_has="2 element(s), 1 usable",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),
    case("replace --field context_blocks writes both blocks once the blank is gone", "OK",
         "replace", "--id", "PC-B1", "--field", "context_blocks",
         "--value", CB_EXISTING, "--value", CB_NEW,
         after=lambda d: node(d, "PC-B1")["context_blocks"] == CB_WANT),
    case("replace --field paths still refuses a wholly blank value, record byte-identical",
         "REFUSE",
         "replace", "--id", "PC-B1", "--field", "paths", "--value", "  ",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),

    # --- A blank comma PIECE is the same eaten value one level down: the element it sits
    # in is non-blank, so the element count cannot see it, and the split drops it. Every
    # shape refuses, the trailing one included — an unset LAST variable is the commonest
    # spelling of the accident, so exempting it would exempt the case worth guarding. Each
    # refusal is paired with a control that stores every piece, or a guard refusing all
    # commas would satisfy the refusals alone. A separator-only element ALONE flattens to
    # nothing and is refused by the emptying guard above; PAIRED with a real path it does
    # not, which is the shape that escaped. ---
    case("replace --field paths refuses an eaten MIDDLE piece, naming the piece counts, "
         "and the record is byte-identical", "REFUSE",
         "replace", "--id", "PC-B1", "--field", "paths", "--value", "a/x.rs,,b/y.rs",
         out_has="3 comma piece(s), 2 usable",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),
    case("replace --field paths refuses an eaten TRAILING piece, record byte-identical",
         "REFUSE",
         "replace", "--id", "PC-B1", "--field", "paths", "--value", "a/x.rs,",
         out_has="2 comma piece(s), 1 usable",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),
    case("replace --field paths refuses an eaten LEADING piece, record byte-identical",
         "REFUSE",
         "replace", "--id", "PC-B1", "--field", "paths", "--value", ",a/x.rs",
         out_has="2 comma piece(s), 1 usable",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),
    case("replace --field paths refuses a separator-only element BESIDE a real path — "
         "non-blank as a string, nothing as a scope — and the prior scope SURVIVES",
         "REFUSE",
         "replace", "--id", "PC-B1", "--field", "paths", "--value", "a/z.rs", "--value", ",",
         pre=("replace", "--id", "PC-B1", "--field", "paths", "--value", "a/x.rs,a/y.rs"),
         out_has="3 comma piece(s), 1 usable",
         after=lambda d: node(d, "PC-B1")["paths"] == ["a/x.rs", "a/y.rs"]),
    case("replace --field paths stores every piece when none was eaten", "OK",
         "replace", "--id", "PC-B1", "--field", "paths",
         "--value", "a/x.rs,b/y.rs", "--value", "c/z.rs",
         after=lambda d: node(d, "PC-B1")["paths"] == ["a/x.rs", "b/y.rs", "c/z.rs"]),
    # The property a piece-counting fix applied to every field would destroy: a doubled
    # comma in PROSE is punctuation, not an eaten value, and the clause stays one element.
    case("a DOUBLED comma in an acceptance clause is punctuation and the clause stays "
         "whole", "OK",
         "replace", "--id", "PC-B1", "--field", "acceptance",
         "--value", "exits 0, and,, oddly, stores nothing",
         after=lambda d: node(d, "PC-B1")["acceptance"] ==
         ["exits 0, and,, oddly, stores nothing"]),

    # --- comments are append-only BY CONSTRUCTION ---
    case("comment appends and preserves prior entries", "OK",
         "comment", "--id", "PC-B1", "--author", "orchestrator",
         "--body", "second", "--ts", "2026-08-09",
         after=lambda d: node(d, "PC-B1")["comments"][-1]["body"] == "second"),

    # --- DL-212: a refuting verdict cannot be laundered into `complete` ---
    case("refuting verdict + complete refused", "REFUSE",
         "outcome", "--id", "PC-plan-qa-proof", "--verdict", "not supported",
         "--status", "complete", "--ts", "2026-08-09"),
    case("refuting verdict + failed allowed", "OK",
         "outcome", "--id", "PC-plan-qa-proof", "--verdict", "refuted (3)",
         "--status", "failed", "--ts", "2026-08-09",
         after=lambda d: node(d, "PC-plan-qa-proof")["status"] == "failed"),
    case("outcome is written once", "REFUSE",
         "outcome", "--id", "PC-P0", "--verdict", "supported", "--status", "failed",
         "--ts", "2026-08-09", "--evidence", "x",
         pre=("outcome", "--id", "PC-P0", "--verdict", "first",
              "--status", "failed", "--ts", "2026-08-09")),

    # --- blockers must resolve; the checker's dangling rule enforced at WRITE time ---
    case("blocking on a nonexistent node refused", "REFUSE",
         "block", "--id", "PC-B1", "--on", "PC-NOPE"),
    case("self-block refused", "REFUSE",
         "block", "--id", "PC-B1", "--on", "PC-B1"),
    case("legitimate block accepted", "OK",
         "block", "--id", "PC-B1", "--on", "PC-B2",
         after=lambda d: "PC-B2" in node(d, "PC-B1")["blocked_by"]),
    # A duplicate is minted HERE, and the validator's set-collapse only stops it becoming a
    # false cycle downstream. Silently absorbing it would leave the caller that wrote the
    # same edge twice believing the edge was missing, so it keeps writing it.
    case("re-blocking an EXISTING edge is REFUSED, never silently collapsed", "REFUSE",
         "block", "--id", "PC-B1", "--on", "PC-P0",
         out_has="PC-B1 is already blocked_by 'PC-P0'",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),
    # Removing an edge and re-adding it is an ordering REPAIR. Reading the re-add as a
    # duplicate would make the graph append-only in practice, which is the state `unblock`
    # exists to escape.
    case("unblock then block re-adds the edge — repair stays possible", "OK",
         "block", "--id", "PC-B1", "--on", "PC-P0",
         pre=("unblock", "--id", "PC-B1", "--on", "PC-P0"),
         after=lambda d: node(d, "PC-B1")["blocked_by"] == ["PC-SEAL", "PC-P0"]),

    # --- an ordering edge must be RETRACTABLE. Append-only ordering has no legal move out of
    # a cycle, and the plan-QA twins whose blockers close it are exactly the nodes that must
    # shed one before a seal can be admitted (DL-236). ---
    case("removing a plan-QA twin's blocker resolves THAT problem and adds none", "OK",
         "unblock", "--id", "PC-plan-qa-proof", "--on", "PC",
         after=solely_resolved("PC-plan-qa-proof: plan-QA twin must carry NO blocked_by")),
    case("unblock leaves every other field byte-identical", "OK",
         "unblock", "--id", "PC-plan-qa-proof", "--on", "PC",
         after=untouched_except_blockers("PC-plan-qa-proof")),
    case("unblocking an edge that is not there is REFUSED, never a silent no-op", "REFUSE",
         "unblock", "--id", "PC-plan-qa-proof", "--on", "PC-B2",
         out_has="is not blocked_by"),
    case("unblock on an empty blocked_by is refused too", "REFUSE",
         "unblock", "--id", "PC-P0", "--on", "PC-B2"),
    case("unblock removes only the named edge", "OK",
         "unblock", "--id", "PC-B1", "--on", "PC-B2",
         pre=("block", "--id", "PC-B1", "--on", "PC-B2"),
         after=lambda d: node(d, "PC-B1")["blocked_by"] ==
         FIXTURE["PC-B1"]["blocked_by"]),

    # --- create ---
    case("create refuses an existing id (no silent overwrite)", "REFUSE",
         "create", "--id", "PC-B1", "--cascade", "pdfcaps", "--structural-type",
         "droplet", "--kind", "build", "--title", "t", "--objective", "o"),
    case("create refuses a bogus kind", "REFUSE",
         "create", "--id", "PC-NEW", "--cascade", "pdfcaps", "--structural-type",
         "droplet", "--kind", "wishful", "--title", "t", "--objective", "o"),
    case("QA node without target_id refused", "REFUSE",
         "create", "--id", "PC-NEW-qa-proof", "--cascade", "pdfcaps",
         "--structural-type", "droplet", "--kind", "qa-proof",
         "--title", "t", "--objective", "o", "--qa-phase", "plan"),
    # --- SIZE IS TELEMETRY. A count that vetoes stops being a measurement, and the one remedy a
    # threshold offered produced a half that could not build and a half that could not fail. The
    # number still buys SCRUTINY, so the smell is printed and the write proceeds. ---
    case("a size far past every old threshold is RECORDED, not refused", "OK",
         "sizing", "--id", "PC-B1", "--prod-symbols", "9", "--prod-loc", "480",
         "--test-loc", "600", "--prod-files", "7", "--by", "build-qa",
         "--why", "re-derived from the diff", "--ts", "2026-08-29",
         out_has="SIZE-SMELL prod_symbols 9",
         after=lambda d: node(d, "PC-B1")["sizing_rederived"][-1]["derived"]
         ["prod_symbols"] == 9),
    case("a small size prints no smell", "OK",
         "sizing", "--id", "PC-B1", "--prod-symbols", "1", "--prod-loc", "20",
         "--test-loc", "40", "--prod-files", "1", "--by", "build-qa",
         "--why", "re-derived from the diff", "--ts", "2026-08-29",
         out_lacks="SIZE-SMELL"),
    # Drift is the whole reason QA re-derives; the smell must not gate it either way.
    case("drift is reported beside a smell, never instead of the write", "OK",
         "sizing", "--id", "PC-B1", "--prod-symbols", "9", "--prod-loc", "480",
         "--test-loc", "600", "--prod-files", "7", "--by", "build-qa",
         "--why", "re-derived from the diff", "--ts", "2026-08-29",
         out_has="DRIFT prod_symbols"),

    # --- a prose field reaches the record VERBATIM. A separator with no escape shreds any clause
    # that legitimately contains it, and the wreckage is valid JSON: bare fragments that read as
    # acceptance clauses and assert nothing. Measured on an `rg` alternation and a markdown row. ---
    case("a pipe-bearing acceptance clause survives as ONE clause", "OK",
         "create", "--id", "PC-B10", "--cascade", "pdfcaps", "--structural-type",
         "droplet", "--kind", "build", "--title", "t", "--objective", "o",
         "--acceptance", "rg -n 'does not yet|for now|will be' over the file returns ZERO.",
         after=lambda d: node(d, "PC-B10")["acceptance"] ==
         ["rg -n 'does not yet|for now|will be' over the file returns ZERO."]),
    case("repeated --acceptance still yields one element per flag", "OK",
         "create", "--id", "PC-B11", "--cascade", "pdfcaps", "--structural-type",
         "droplet", "--kind", "build", "--title", "t", "--objective", "o",
         "--acceptance", "first clause", "--acceptance", "second clause",
         after=lambda d: node(d, "PC-B11")["acceptance"] ==
         ["first clause", "second clause"]),

    case("create emits a record the VALIDATOR accepts", "OK",
         "create", "--id", "PC-B9", "--cascade", "pdfcaps", "--structural-type",
         "droplet", "--kind", "build", "--title", "t",
         "--objective", "o", "--blocked-by", "PC-B1",
         after=lambda d: unaccused(d, "PC-B9")),

    # --- the context_block key set is FORMAT.md's, not a subset of it. A field the only
    # sanctioned writer cannot express is a field every record carrying it was hand-written to
    # get, and a whole-list rewrite through such a parser drops it silently. anchor_text is the
    # strongest anchor a block has — it is the only one compared against real bytes. ---
    case("anchor stores anchor_text and importance verbatim", "OK",
         "anchor", "--id", "PC-B1", "--context-block",
         f"ref={ANCHOR_REF},anchor_state=existing,anchor_text={ANCHOR_TEXT},"
         "importance=primary",
         after=lambda d: block(d, "PC-B1", ANCHOR_REF).get("anchor_text") == ANCHOR_TEXT
         and block(d, "PC-B1", ANCHOR_REF).get("importance") == "primary"),
    # An open key set turns a typo into a field: the record still validates and the anchor the
    # author believed they wrote is not there.
    case("an unrecognised context_block key is REFUSED, and named", "REFUSE",
         "anchor", "--id", "PC-B1", "--context-block",
         f"ref={ANCHOR_REF},anchor_state=existing,anchour_text=whatever",
         out_has="anchour_text"),
    case("a context_block with no anchor_state is REFUSED", "REFUSE",
         "anchor", "--id", "PC-B1", "--context-block",
         f"ref={ANCHOR_REF},anchor_text={ANCHOR_TEXT}",
         out_has="anchor_state=existing|new"),
    case("a context_block anchor_state outside existing|new is REFUSED", "REFUSE",
         "anchor", "--id", "PC-B1", "--context-block",
         f"ref={ANCHOR_REF},anchor_state=planned,importance=primary",
         out_has="anchor_state=existing|new"),
    # The stored shape is the one FORMAT describes, judged by the checker that reads the cited
    # bytes — not by node.py agreeing with itself about what it just wrote.
    case("the VALIDATOR accepts the anchor_text block node.py wrote", "OK",
         "anchor", "--id", "PC-B1", "--context-block",
         f"ref={ANCHOR_REF},anchor_state=existing,anchor_text={ANCHOR_TEXT},"
         "importance=primary,kind=code,label=the parser under test",
         after=lambda d: unaccused(d, "PC-B1")),

    # --- context_blocks is the one planner-authored set with no retraction: `anchor` adds a
    # block or re-points one ref, so a context set a lens refutes stays in the record beside its
    # correction. It rewrites through the parser `create` and `anchor` already use, which is what
    # keeps anchor_state on every element a repair writes — the field the checker's fabrication
    # rule reads, and therefore the one a repair must not be able to drop. ---
    case("replace rewrites the WHOLE context_blocks set, each element keeping the "
         "anchor_state it was supplied with", "OK",
         "replace", "--id", "PC-B1", "--field", "context_blocks",
         "--value", CB_EXISTING, "--value", CB_NEW,
         pre=ANCHOR_STALE,
         after=lambda d: node(d, "PC-B1")["context_blocks"] == CB_WANT),
    case("replace refuses a context_block with no anchor_state, naming the ref, and the "
         "prior set SURVIVES", "REFUSE",
         "replace", "--id", "PC-B1", "--field", "context_blocks",
         "--value", "ref=.claude/skills/cascade/node.py:198-229",
         pre=ANCHOR_STALE,
         out_has="anchor_state=existing|new",
         after=lambda d: [b["ref"] for b in node(d, "PC-B1")["context_blocks"]]
         == STALE_REFS),
    case("replace refuses emptying context_blocks — a blanked set asserts nothing", "REFUSE",
         "replace", "--id", "PC-B1", "--field", "context_blocks",
         pre=ANCHOR_STALE,
         out_has="an empty list is the state this verb repairs",
         after=lambda d: [b["ref"] for b in node(d, "PC-B1")["context_blocks"]]
         == STALE_REFS),
    case("replace refuses a backticked context_block — a shell may have eaten it", "REFUSE",
         "replace", "--id", "PC-B1", "--field", "context_blocks",
         "--value", f"ref=x.rs:1,anchor_state=new,label={chr(96)}apply{chr(96)}"),
    # The stored shape is judged by the checker that reads the cited bytes, never by node.py
    # agreeing with itself about what it wrote.
    case("the VALIDATOR accepts the context_blocks that replace wrote", "OK",
         "replace", "--id", "PC-B1", "--field", "context_blocks",
         "--value", CB_EXISTING, "--value", CB_NEW,
         after=lambda d: unaccused(d, "PC-B1")),

    # --- `parent` is REPAIRABLE, and the repair carries guards no other settable field
    # needs: a bad value here corrupts the SHAPE of the tree rather than the contents of one
    # node. The motivating shape is a QA twin parented at its TARGET instead of at the
    # TARGET'S parent — a twin is its target's SIBLING — which the validator REDs and which
    # was otherwise repairable only by destroying the record. ---
    case("a twin parented at its target is re-parented onto the target's parent", "OK",
         "set", "--id", "PC-B1-build-qa-proof", "--field", "parent", "--value", "PC",
         pre=("create", "--id", "PC-B1-build-qa-proof", "--cascade", "fx",
              "--structural-type", "droplet", "--kind", "qa-proof", "--title", "t",
              "--objective", "o", "--target-id", "PC-B1", "--qa-phase", "build",
              "--parent", "PC-B1"),
         after=lambda d: node(d, "PC-B1-build-qa-proof")["parent"] == "PC"),
    # NULL IS THE CASE THE RULING EXISTS FOR: a twin whose target is the cascade root has no
    # parent at all, so a repair path that cannot express absence cannot fix it.
    case("a node can be set to NO parent, spelled --null", "OK",
         "set", "--id", "PC-B1", "--field", "parent", "--null",
         after=lambda d: node(d, "PC-B1")["parent"] is None),
    case("--null is refused on a field that may never carry none", "REFUSE",
         "set", "--id", "PC-B1", "--field", "status", "--null",
         out_has="only legal for",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),
    case("--value and --null together are refused — the intent is unreadable", "REFUSE",
         "set", "--id", "PC-B1", "--field", "parent", "--value", "PC", "--null",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),
    case("a parent naming no node in the directory is REFUSED and the record is "
         "byte-identical", "REFUSE",
         "set", "--id", "PC-B1", "--field", "parent", "--value", "PC-NOPE",
         out_has="resolves to no node",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),
    case("a node made its OWN parent is REFUSED and the record is byte-identical", "REFUSE",
         "set", "--id", "PC-B1", "--field", "parent", "--value", "PC-B1",
         out_has="cannot be its own parent",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),
    # THE CASE A SELF-CHECK CANNOT SEE. Both records name a parent that exists and is not
    # themselves, so each passes inspection alone while the pair hangs off no root.
    case("a TWO-NODE cycle is REFUSED and the record is byte-identical", "REFUSE",
         "set", "--id", "PC-B2", "--field", "parent", "--value", "PC-B1",
         pre=("set", "--id", "PC-B1", "--field", "parent", "--value", "PC-B2"),
         out_has="closes a cycle",
         after=lambda d: (d / "PC-B2.json").read_text() == pristine_text("PC-B2")),
    case("a THREE-NODE cycle is REFUSED and the record is byte-identical", "REFUSE",
         "set", "--id", "PC-P0", "--field", "parent", "--value", "PC-B1",
         pre=[("set", "--id", "PC-B1", "--field", "parent", "--value", "PC-B2"),
              ("set", "--id", "PC-B2", "--field", "parent", "--value", "PC-P0")],
         out_has="closes a cycle",
         after=lambda d: (d / "PC-P0.json").read_text() == pristine_text("PC-P0")),
    # A guard refusing every re-parent would satisfy all five refusals above, so the
    # ordinary move up the tree is asserted beside them.
    case("re-parenting onto a real sibling is accepted", "OK",
         "set", "--id", "PC-B2", "--field", "parent", "--value", "PC-B1",
         after=lambda d: node(d, "PC-B2")["parent"] == "PC-B1"),

    # --- THE CONTRACT WAS NARROWED, NOT OPENED. These three stay create-only. ---
    case("seams is still not settable", "REFUSE",
         "set", "--id", "PC-B1", "--field", "seams", "--value", "[]",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),
    case("unknowns is still not settable", "REFUSE",
         "set", "--id", "PC-B1", "--field", "unknowns", "--value", "[]",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),
    case("sizing is still not settable — it has an append-beside verb", "REFUSE",
         "set", "--id", "PC-B1", "--field", "sizing", "--value", "{}",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),

    metachar_prose_survives_amendment(),
    create_and_replace_agree_on_paths(),
    paths_agree_across_shapes(
        "packed create, packed replace spell ONE array", PACKED, PACKED),
    paths_agree_across_shapes(
        "packed create, repeated replace spell ONE array", PACKED, REPEATED),
    paths_agree_across_shapes(
        "repeated create, packed replace spell ONE array", REPEATED, PACKED),
    paths_agree_across_shapes(
        "repeated create, repeated replace spell ONE array", REPEATED, REPEATED),
    value_file_flattens_into_a_path_shaped_field(),
    help_advertises_every_accepted_context_block_key(),
]

print(f"\n{sum(R)}/{len(R)} passed")
sys.exit(0 if all(R) else 1)
