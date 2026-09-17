"""Tests for node.py — the refusals are the product, so each must FIRE.

A writer that accepts everything is a file write with extra steps.

The fixture is SYNTHESIZED, never a live cascade directory. A suite copying one
asserts on state nobody owns: an orchestrator reparenting a twin corpus-wide moves
the record into conformance and reddens the writer's suite, a verdict about the
sweep rather than about node.py. Both operands are minted here and live only in a
tempdir, so nothing under docs/cascades/ is read and nothing survives the run.

    python3 -B .claude/skills/cascade/node_test.py
"""
import ast, contextlib, hashlib, importlib.util, io, itertools, json, pathlib, re, shlex
import subprocess, sys, tempfile, tokenize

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


def digest(dst) -> dict:
    """Per-record content hash, so a drifted byte names the file it drifted in."""
    return {f.name: hashlib.sha256(f.read_bytes()).hexdigest() for f in dst.glob("*.json")}


def case(label, expect, *argv, after=None, pre=None, out_has=None, out_lacks=None,
         mint=(), unchanged=False):
    """<mint> extends the record set the case needs; <unchanged> grades bytes, not fields.

    A refusal that edits a record on its way out answers correctly and is still wrong, and
    the fields a case names cannot see the ones it does not.
    """
    with tempfile.TemporaryDirectory() as tmp:
        dst = pathlib.Path(tmp) / "c"
        build_fixture(dst)
        for nid in mint:
            (dst / f"{nid}.json").write_text(
                json.dumps(_rec(id=nid, title="minted for this case"), indent=2) + "\n")
        # One step or several. A nested sequence is the only way to reach a state that
        # takes more than one verb to build, and a rerun chain is exactly that.
        steps = pre if pre and isinstance(pre[0], (list, tuple)) else ([pre] if pre else [])
        for step in steps:
            prc, pout = run(dst, *step)
            if prc:
                print(f"FAIL  [setup ] {label} — pre-step refused: {pout.strip()[:160]}")
                return False
        # Snapshotted after setup: the state under test is the one the graded call meets.
        was = digest(dst) if unchanged else None
        rc, out = run(dst, *argv)
        got = "REFUSE" if rc else "OK"
        ok = (got == expect and (out_has is None or out_has in out)
              and (out_lacks is None or out_lacks not in out))
        drift = []
        if ok and unchanged:
            now = digest(dst)
            drift = sorted(set(was) ^ set(now)) + sorted(
                k for k in set(was) & set(now) if was[k] != now[k])
            ok = not drift
        if ok and after:
            ok = after(dst)
        print(f"{'ok  ' if ok else 'FAIL'}  [{expect:6}] {label}")
        if not ok:
            if drift:
                print(f"        WROTE THROUGH A REFUSAL: {', '.join(drift)}")
            print("        " + out.strip().replace("\n", "\n        ")[:300])
        return ok


def node(dst, nid):
    return json.loads((dst / f"{nid}.json").read_text())


def block(dst, nid, ref):
    for b in node(dst, nid).get("context_blocks") or []:
        if b.get("ref") == ref:
            return b
    return {}


def under_test():
    """The writer's own module, so a SET-valued contract is read rather than copied.

    A copy of the set here would agree with the writer while covering only the members
    someone remembered to list.
    """
    spec = importlib.util.spec_from_file_location("node_under_test", NODE)
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


def eaten_piece_cases(field) -> list:
    """Every eaten-piece shape for ONE path-shaped field, each paired with its control.

    The pairing is the point: a guard refusing every comma would satisfy the refusals
    alone, so the control that stores all three pieces is what distinguishes a working
    guard from a broken splitter.
    """
    one, two, three = f"{field}-one", f"{field}-two", f"{field}-three"
    pristine = lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")
    return [
        case(f"replace --field {field} refuses an eaten MIDDLE piece, naming the piece "
             "counts, and the record is byte-identical", "REFUSE",
             "replace", "--id", "PC-B1", "--field", field, "--value", f"{one},,{two}",
             out_has="3 comma piece(s), 2 usable", after=pristine),
        case(f"replace --field {field} refuses an eaten TRAILING piece, record "
             "byte-identical", "REFUSE",
             "replace", "--id", "PC-B1", "--field", field, "--value", f"{one},",
             out_has="2 comma piece(s), 1 usable", after=pristine),
        case(f"replace --field {field} refuses an eaten LEADING piece, record "
             "byte-identical", "REFUSE",
             "replace", "--id", "PC-B1", "--field", field, "--value", f",{one}",
             out_has="2 comma piece(s), 1 usable", after=pristine),
        case(f"replace --field {field} refuses a separator-only element BESIDE a real "
             "value — non-blank as a string, nothing as a scope — and the prior scope "
             "SURVIVES", "REFUSE",
             "replace", "--id", "PC-B1", "--field", field, "--value", three, "--value", ",",
             pre=("replace", "--id", "PC-B1", "--field", field, "--value", f"{one},{two}"),
             out_has="3 comma piece(s), 1 usable",
             after=lambda d: node(d, "PC-B1")[field] == [one, two]),
        case(f"replace --field {field} stores every piece when none was eaten", "OK",
             "replace", "--id", "PC-B1", "--field", field,
             "--value", f"{one},{two}", "--value", three,
             after=lambda d: node(d, "PC-B1")[field] == [one, two, three]),
    ]


def path_shaped_piece_cases() -> list:
    """The eaten-piece guard, proven over EVERY member of PATH_SHAPED.

    An enumeration cannot cover the member nobody has added yet, and a set whose
    members are unequally guarded reads as covered while one half is unoracled. An
    empty set is a FAIL rather than zero silent cases, or deleting the set would
    turn the coverage green.
    """
    fields = sorted(under_test().PATH_SHAPED)
    if not fields:
        print(f"FAIL  [{'OK':6}] PATH_SHAPED is empty — these cases would prove nothing")
        return [False]
    return [c for f in fields for c in eaten_piece_cases(f)]


# THE PIECE GRAMMAR, over ARBITRARY STRINGS rather than a character alphabet. Production's
# predicate is `strip` on a WHOLE PIECE, so the eaten set is every string of whitespace and
# that set is infinite: an alphabet of single characters grades ONE spelling class and reads
# as the universe, which is how "space TAB" survived a range that had already closed the
# one-character case. TOTAL here: every code point `strip` removes, over the whole of Unicode
# rather than chr(1)..chr(127), and every eaten/real POSITION pattern up to PIECE_DEPTH.
# SAMPLED, and named rather than implied: run LENGTH — 1, 2 and 3 carry every code point in
# every position, 4 through 16 carry one run each, 29 carries them all, and a run of any
# other length is UNGRADED. Tried: a writer eating whitespace-only pieces of length 18 left
# the suite GREEN, so the boundary is measured, not a cautious guess. Surviving
# pieces are sampled too — a survivor is any string at all — so they are drawn from a pool
# carrying inner and outer whitespace, non-ASCII and punctuation instead of one stem.
# SAMPLED SECOND: how many OCCURRENCES of the carrier flag deliver the value. The range
# below spells every piece into ONE occurrence; `eaten_piece_cases` spells two. THREE OR
# MORE IS UNGRADED, and that is measured rather than cautious — a writer eating blank
# pieces only when `len(vals) >= 3` left the suite GREEN, while the same writer at
# `>= 2` is red.
WHITESPACE = tuple(c for c in map(chr, range(sys.maxunicode + 1)) if c and not c.strip())
PIECE_DEPTH = 4


def _runs(n) -> tuple:
    """<n>-character whitespace runs putting EVERY code point in EVERY position."""
    return tuple("".join(WHITESPACE[(k + j) % len(WHITESPACE)] for j in range(n))
                 for k in range(len(WHITESPACE)))


# "" is the piece a shell ate outright; every other member is a string `strip` empties.
# Lengths 1-3 carry every code point in every position; 4-16 carry one run each; then a run
# of every whitespace code point there is. A run of a length absent from this list is the
# spelling that survives, which is why the docstring below states the lengths rather than
# saying "multi-character".
PIECE_EATEN = (("",) + WHITESPACE + _runs(2) + _runs(3)
               + tuple(_runs(n)[0] for n in range(4, 17)) + ("".join(WHITESPACE),))
# A stored element is whatever `strip` LEAVES, so these carry the shapes that distinguish a
# survivor from its stored form. None may start with "-": argparse would read it as an option.
PIECE_REAL = ("{f}{i}", "a b", "  {f}{i}  ", "ä{i}.rs", "路径/{i}.rs",
              "crates/x-y_{i}/src/lib.rs", "a b{i}", "{f}.{i}", "x" * 40 + "{i}",
              "…{i}")
# Fillers for a generically constructed invocation. A required argument absent from here
# makes its verb UNCONSTRUCTIBLE, which is a FAIL and never a skip: a verb the range cannot
# invoke is a verb the range does not cover, and a silent skip reports that as green.
VERB_FILL = {"cascade": "fx", "structural_type": "droplet", "kind": "build", "title": "t",
             "objective": "o", "ts": "2026-09-01", "verdict": "supported",
             "status": "failed", "author": "orchestrator", "by": "build-qa",
             "on": "PC-B2", "why": "re-derived from the diff",
             "prod_symbols": "1", "prod_loc": "1", "test_loc": "1", "prod_files": "1",
             "repaired": "deleted the second conjunct", "residual": "no lens has re-graded",
             "frm": "synthesized", "to": "SYNTHESIZED", "field": "objective",
             "context_block": "ref=x.rs:1,anchor_state=new",
             "parent": "PC-B1", "by_twin": "PC-B1-plan-qa-falsification",
             "ids": "PC-B2", "reason": "the verdict faulted this child by id",
             "fields": "id,status", "comments": "0"}


_SPELLINGS = {}


def piece_spellings(field) -> list:
    """(<value as typed>, <elements it must store>, ...) for every spelling of the grammar.

    `None` for the elements means the write must be REFUSED. The expectation is DERIVED
    from the grammar here rather than read back from the writer, so the case and the
    writer cannot agree by construction — which is the whole failure mode of asking a
    splitter to confirm its own split. It is `strip`ped here too: an element stored with
    the whitespace still on it is a different string from the one the author typed.

    Which position is eaten is enumerated as a BITMASK, so every arrangement of eaten and
    surviving pieces up to PIECE_DEPTH is minted; the spellings filling those positions
    rotate, so each arrangement is graded against many strings rather than one.
    """
    if field not in _SPELLINGS:
        out = []
        for depth in range(1, PIECE_DEPTH + 1):
            for mask in range(2 ** depth):
                for k in range(len(PIECE_EATEN)):
                    pieces = [
                        PIECE_EATEN[(k + pos) % len(PIECE_EATEN)] if mask >> pos & 1
                        else PIECE_REAL[(k + pos) % len(PIECE_REAL)].format(f=field, i=pos)
                        for pos in range(depth)]
                    kept = [p.strip() for p in pieces if p.strip()]
                    out.append((",".join(pieces), kept if len(kept) == depth else None))
        _SPELLINGS[field] = out
    return _SPELLINGS[field]


def _inproc(mod, dst, *argv):
    """(<exit code>, <output>) from the PRODUCTION parser and command function, in-process.

    The parser and the command body are the real ones, so a mutation to either is visible;
    only the process boundary is dropped. It is dropped because the ranges below mint
    hundreds of calls, and paying a fork for each is exactly the pressure that turns a
    range back into the four-spelling sample it replaced.
    """
    buf = io.StringIO()
    try:
        with contextlib.redirect_stdout(buf), contextlib.redirect_stderr(buf):
            args = mod.p.parse_args([argv[0], str(dst), *argv[1:]])
            args.fn(args)
    except SystemExit as e:
        return int(e.code or 0), buf.getvalue()
    return 0, buf.getvalue()


def _verb_argv(parser, verb, field, value, nid, carrier):
    """A complete invocation of <verb> delivering <value> through <carrier>, or why none.

    Built from the verb's OWN parser: its required arguments are read off the actions
    rather than listed here, so a verb added tomorrow is invoked by the same code that
    invokes the ones present today. The carrier is a CHOICE the caller makes, so an option
    named for neither the field nor `value` is still reachable.
    """
    argv = [verb, "--id", nid]
    for a in parser._actions:
        if not a.option_strings or a is carrier or not a.required or a.dest == "id":
            continue
        if a.dest == "field":
            argv += [a.option_strings[0], field]
        elif a.dest in VERB_FILL:
            argv += [a.option_strings[0], VERB_FILL[a.dest]]
        else:
            return None, f"required --{a.dest} has no filler in VERB_FILL"
    return argv + [carrier.option_strings[0], value], None


CONTROL_PIECES = ["ctl0", "ctl1"]


def _carriers(parser) -> list:
    """Every option of <verb>'s own parser that can take a value.

    A candidate SET rather than a name match: `--scope` writing paths is the same writer as
    `--paths` writing paths, and a discovery keyed on the field's name reports the first as
    a non-writer while it writes.
    """
    return [a for a in parser._actions
            if a.option_strings and a.dest != "id" and a.nargs != 0]


def _writing_verbs(mod, field) -> tuple:
    """(<verb -> (parser, id, carrier)>, <verb -> why it was excluded>) for one field.

    A verb WRITES the field when a valid multi-piece value actually lands in it — asked by
    RUNNING each of the verb's own options as the carrier, never by naming the verbs or the
    option spellings we know about. `set` excludes itself because it refuses the field
    outright; a verb that starts writing paths tomorrow through ANY of its own options
    qualifies the day it does, with no list to update.

    RANGED over: every option of the verb's parser that takes a value, against both a new
    and an existing record id. NOT ranged over, so an exclusion note is a bound and not an
    absence: a value the verb reads from a POSITIONAL argument, from `dir`, from the
    environment, or from a file rather than from one of its own options.
    """
    writers, excluded = {}, {}
    for verb, parser in sorted(mod.sub.choices.items()):
        ran, unfillable = None, None
        for carrier in _carriers(parser):
            for nid in ("PC-NEWV", "PC-B1"):
                argv, reason = _verb_argv(parser, verb, field, ",".join(CONTROL_PIECES),
                                          nid, carrier)
                if argv is None:
                    unfillable = reason
                    break
                with tempfile.TemporaryDirectory() as tmp:
                    dst = pathlib.Path(tmp) / "c"
                    build_fixture(dst)
                    # Probing every option means handing values to arguments that never
                    # meant to receive one — `--body-file` gets a path that is not a file.
                    # A raise is not a write, so it excludes the carrier and is reported as
                    # the reason; a raise while GRADING is still a failure, and this
                    # tolerance does not reach there.
                    try:
                        rc, out = _inproc(under_test(), dst, *argv)
                    except Exception as e:
                        rc, out = 1, f"{type(e).__name__}: {e}"
                    rec = dst / f"{nid}.json"
                    if rc == 0 and rec.exists() \
                            and node(dst, nid).get(field) == CONTROL_PIECES:
                        writers[verb] = (parser, nid, carrier)
                        break
                    ran = (f"control through {carrier.option_strings[0]} refused or stored "
                           f"nothing: {out.strip()[:90]}")
            if verb in writers:
                break
        # A missing filler is UNCONSTRUCTIBLE only when no carrier could build a call at
        # all; where one ran, the honest reason is what running it produced.
        if verb not in writers:
            excluded[verb] = ran or unfillable or "the parser takes no value-carrying option"
    return writers, excluded


def piece_grammar_cases() -> list:
    """The eaten-piece contract over RANGED axes: field, verb, carrier and spelling.

    Fields come from production's PATH_SHAPED, verbs from production's own subparsers,
    carriers from each verb's own value-taking options, spellings from the grammar. A field
    added tomorrow, a verb added tomorrow, an option named for something other than the
    field it writes, and a spelling nobody has thought of are each graded the day they
    exist — the enumerated list of four spellings against one verb could cover none of them.

    A verb that cannot be CONSTRUCTED is a FAIL, not a skip. A verb whose control does not
    write the field is excluded and its reason PRINTED, so an exclusion is visible rather
    than absorbed into a green line.
    """
    mod, out = under_test(), []
    for field in sorted(mod.PATH_SHAPED):
        writers, excluded = _writing_verbs(mod, field)
        for verb, reason in sorted(excluded.items()):
            if "no filler in VERB_FILL" in (reason or ""):
                print(f"FAIL  [{'OK':6}] verb {verb!r} is UNCONSTRUCTIBLE for {field}: "
                      f"{reason} — an uninvokable verb is an unchecked one")
                out.append(False)
            else:
                print(f"note  [{'-':6}] {verb!r} does not write {field}: {reason}")
        if not writers:
            print(f"FAIL  [{'OK':6}] no verb writes {field} — the grammar would prove nothing")
            out.append(False)
        for verb, (parser, nid, carrier) in sorted(writers.items()):
            out.append(_grade_spellings(mod, field, verb, parser, nid, carrier))
    return out


def _grade_spellings(mod, field, verb, parser, nid, carrier) -> bool:
    """Every spelling of the grammar through ONE verb: refused-and-untouched, or stored whole."""
    label = (f"{verb} {carrier.option_strings[0]} -> {field}: every eaten piece in the "
             "grammar REFUSES with the record untouched, every intact one stores whole "
             f"({len(piece_spellings(field))} spellings)")
    bad = []
    with tempfile.TemporaryDirectory() as tmp:
        dst = pathlib.Path(tmp) / "c"
        build_fixture(dst)
        rec = dst / f"{nid}.json"
        for value, want in piece_spellings(field):
            # Reset rather than re-mint: the fixture is rebuilt thousands of times here, and
            # a graded call is only ever judged against the state it met.
            if nid in FIXTURE:
                rec.write_text(pristine_text(nid))
            elif rec.exists():
                rec.unlink()
            was = digest(dst)
            argv, _ = _verb_argv(parser, verb, field, value, nid, carrier)
            rc, out = _inproc(mod, dst, *argv)
            if want is None:
                if rc == 0 or digest(dst) != was:
                    bad.append(f"{value!r} ACCEPTED (rc={rc}) — {out.strip()[:80]}")
            elif rc != 0 or node(dst, nid).get(field) != want:
                bad.append(f"{value!r} did not store {want} (rc={rc}) — {out.strip()[:80]}")
    print(f"{'ok  ' if not bad else 'FAIL'}  [{'REFUSE':6}] {label}")
    for b in bad[:8]:
        print(f"        {b}")
    return not bad


# A cycle of depth N needs N records, so a fixed fixture bounds the deepest case expressible
# and a hop cap set just past that bound stays green. The depth is the parameter, so the chain
# is minted to fit it and the range runs past the fixture's own size.
CYCLE_MAX_DEPTH = 12


def cycle_cases() -> list:
    """Parent-cycle refusal, ranged over depth with the chain minted at the depth graded.

    A hop cap ANYWHERE in the range leaves the cases above it red, which is what makes the
    range a property rather than a sample — and it reaches past the fixture, so a cap sized
    to the fixture has nowhere to hide.

    Minted members carry no parent, so the only edge closing the cycle is the graded one.

    Graded on BYTES: a walk that edits a record and then refuses is a wrong answer that a
    check on the tail's parent alone calls right.
    """
    if CYCLE_MAX_DEPTH <= len(FIXTURE):
        print(f"FAIL  [{'OK':6}] cycle depths stop at the fixture size — a cap one hop "
              "past it would stay green")
        return [False]
    out = []
    for depth in range(2, CYCLE_MAX_DEPTH + 1):
        chain = [f"PC-CY{i}" for i in range(depth)]
        pre = [("set", "--id", chain[i], "--field", "parent", "--value", chain[i + 1])
               for i in range(depth - 1)]
        out.append(case(
            f"a {depth}-NODE cycle is REFUSED, the walk is reported whole, and the tree is "
            "byte-identical", "REFUSE",
            "set", "--id", chain[-1], "--field", "parent", "--value", chain[0],
            mint=chain, pre=pre, unchanged=True,
            out_has="closes a cycle " + " -> ".join([chain[-1]] + chain),
            after=lambda d, tail=chain[-1]: node(d, tail)["parent"] is None))
    return out


# Depth far past anything a fixture can express, so a cap sized to any plausible test
# corpus has nowhere left to hide. It is still a number, which is why the SOURCE scan below
# carries the universal and this one only makes the sample expensive to defeat.
DEEP = 5000
WALK = "_check_parent"
# The shapes a hop cap takes. A counted loop, a `break`, and a comparison against a constant
# — spelled inline or parked in a module-level name — are the ways a walk stops early.
BOUNDING_CALLS = {"range", "islice", "zip", "enumerate"}


# Arithmetic a compile-time cap hides behind. `PARENT_HOPS = 5000 + 1` bounds a walk exactly
# as `5001` does, and a helper reading only `ast.Constant` called the first one not-a-number.
FOLD_OPS = {ast.Add: lambda a, b: a + b, ast.Sub: lambda a, b: a - b,
            ast.Mult: lambda a, b: a * b, ast.Div: lambda a, b: a / b,
            ast.FloorDiv: lambda a, b: a // b, ast.Mod: lambda a, b: a % b,
            ast.Pow: lambda a, b: a ** b, ast.LShift: lambda a, b: a << b,
            ast.RShift: lambda a, b: a >> b}


def _fold(node, env):
    """The number <node> evaluates to before the walk runs, or None when it is not one."""
    if isinstance(node, ast.Constant):
        ok = isinstance(node.value, (int, float)) and not isinstance(node.value, bool)
        return node.value if ok else None
    if isinstance(node, ast.Name):
        return env.get(node.id)
    if isinstance(node, ast.UnaryOp) and isinstance(node.op, (ast.UAdd, ast.USub)):
        v = _fold(node.operand, env)
        return None if v is None else (-v if isinstance(node.op, ast.USub) else v)
    if isinstance(node, ast.BinOp):
        op, lhs, rhs = FOLD_OPS.get(type(node.op)), _fold(node.left, env), _fold(node.right, env)
        if op is None or lhs is None or rhs is None:
            return None
        try:
            v = op(lhs, rhs)
        except (ArithmeticError, ValueError, TypeError):
            return None
        return v if isinstance(v, (int, float)) and not isinstance(v, bool) else None
    return None


def _bindings(target, value) -> list:
    """(<name>, <value node>) pairs one assignment creates, destructuring included.

    `HOPS, STEP = 5001, 1` binds a cap under a name that never stands beside a literal.
    """
    if isinstance(target, (ast.Tuple, ast.List)) and isinstance(value, (ast.Tuple, ast.List)) \
            and len(target.elts) == len(value.elts):
        return [p for t, v in zip(target.elts, value.elts) for p in _bindings(t, v)]
    return [(k.id, value) for k in ast.walk(target) if isinstance(k, ast.Name)]


def _module_numbers(tree) -> set:
    """Names a TOP-LEVEL `Assign` or `AnnAssign` binds to a NUMBER — a cap moved out of
    the function it caps.

    Those two statement forms at `tree.body` are the whole admitted set, and the docstring
    of the scan that consumes this says so: a binding reached any other way — a walrus, a
    loop target, a statement nested inside `if` — is not a form this reads.

    Folded to a fixed point, so a name built from earlier names is reached whatever order
    the file happens to define them in. The first binding of a name wins: a name rebound to
    a second number is still a number, and reading later ones would never settle.
    """
    env, changed = {}, True
    while changed:
        changed = False
        for n in tree.body:
            if isinstance(n, ast.Assign):
                pairs = [p for t in n.targets for p in _bindings(t, n.value)]
            elif isinstance(n, ast.AnnAssign) and n.value is not None:
                pairs = _bindings(n.target, n.value)
            else:
                continue
            for name, value in pairs:
                v = _fold(value, env)
                if v is not None and name not in env:
                    env[name], changed = v, True
    return set(env)


def _call_spellings(tree) -> dict:
    """Local word -> the name it ultimately calls, for imports and module-level aliases.

    `from itertools import islice as sl`, `itertools.islice(...)` and `take = itertools.islice`
    each put a counted walk behind a word BOUNDING_CALLS does not contain.
    """
    out = {}
    for n in ast.walk(tree):
        if isinstance(n, (ast.Import, ast.ImportFrom)):
            for a in n.names:
                out[(a.asname or a.name).split(".")[0]] = a.name.split(".")[-1]
    for n in tree.body:
        b = _binds(n)
        if not b:
            continue
        targets, value = b
        called = value.attr if isinstance(value, ast.Attribute) else getattr(value, "id", None)
        if called is None:
            continue
        for t in targets:
            for k in ast.walk(t):
                if isinstance(k, ast.Name):
                    out.setdefault(k.id, out.get(called, called))
    return out


def ancestry_walk_carries_no_bound() -> bool:
    """THE UNIVERSAL: the ancestry walk carries NO hop cap, so no depth can be the deepest.

    Ranged cases mint chains, and a chain is finite: a cap one hop past the deepest one
    minted stays green forever, which is how a 13-hop bound survived a range that stopped
    at 12. Depth cannot be settled by ANY number of fixtures, so it is settled by reading
    the production walk and refusing the shapes a cap can take.

    ORACLE for the FORMS NAMED HERE, which is what the scan admits rather than the
    category they belong to. "A module-level name holding a number" is a category and is
    false the moment the cap is spelled another way; these are the recognised forms:
      · a `break`;
      · a numeric constant;
      · a name bound by a TOP-LEVEL `ast.Assign` or `ast.AnnAssign` whose value folds to
        a number under FOLD_OPS — over literals, over other names bound the same way, and
        through tuple/list destructuring of equal arity;
      · a call to range/islice/zip/enumerate spelled bare, dotted (`itertools.islice`),
        imported under another name, or aliased by a top-level binding.

    NOT COVERED. The first is TRIED — `(_PARENT_HOPS := 5001)` bound at module level and
    read as the walk's bound left this scan GREEN while the walk accepts a
    5,002-record cycle, and the same cap rewritten `_PARENT_HOPS = 5001` turns it red, so
    the boundary is measured rather than assumed:
      · a name bound by anything that is not a top-level `Assign`/`AnnAssign` — a walrus
        in an expression statement, a `for` or `with ... as` target, or an assignment
        nested inside `if`/`try`, none of which appears in `tree.body` as an admitted form;
      · a cap inside a HELPER the walk calls — only the walk's own body is read;
      · a number reached through an attribute (`limits.HOPS`), which is another module's
        namespace and unreadable from this file's AST;
      · a cap computed at runtime, from a record count, an env var or a config file.
    GUARD, and not more, for that general claim.

    A missing function is a FAIL, never a skip — a renamed walk is unscanned.
    """
    label = f"the {WALK} ancestry walk carries no hop cap production could hide a depth behind"
    tree = ast.parse(NODE.read_text(), filename=str(NODE))
    fns = [f for f in ast.walk(tree) if isinstance(f, ast.FunctionDef) and f.name == WALK]
    numbers, spellings = _module_numbers(tree), _call_spellings(tree)
    bad = []
    if len(fns) != 1:
        bad.append(f"{WALK} is not uniquely present in node.py: {len(fns)} definitions")
    # A subscript index is a POSITION in a tuple, not a hop count, and unpacking a record
    # pair is the walk's ordinary business.
    positions = {id(n.slice) for n in (ast.walk(fns[0]) if len(fns) == 1 else [])
                 if isinstance(n, ast.Subscript)}
    for n in (ast.walk(fns[0]) if len(fns) == 1 else []):
        if id(n) in positions:
            continue
        if isinstance(n, ast.Break):
            bad.append(f"line {n.lineno}: `break` — the walk can stop before the chain does")
        elif isinstance(n, ast.Constant) and isinstance(n.value, (int, float)) \
                and not isinstance(n.value, bool):
            bad.append(f"line {n.lineno}: numeric constant {n.value!r} inside the walk")
        elif isinstance(n, ast.Name) and n.id in numbers:
            bad.append(f"line {n.lineno}: module-level number {n.id!r} reaches the walk")
        elif isinstance(n, ast.Call):
            word = n.func.attr if isinstance(n.func, ast.Attribute) else getattr(n.func, "id", "")
            if spellings.get(word, word) in BOUNDING_CALLS:
                bad.append(f"line {n.lineno}: {word}(...) — a counted walk has a last hop")
    print(f"{'ok  ' if not bad else 'FAIL'}  [{'REFUSE':6}] {label}")
    for b in bad:
        print(f"        BOUNDED WALK: {b}")
    return not bad


def deep_cycle_is_refused_and_a_deep_chain_is_not() -> bool:
    """A cycle DEEP past any fixture refuses, and an equally deep ACYCLIC chain is accepted.

    In-process against a synthesized ancestry, because minting 5000 records through the
    writer is what made the file-backed cases stop at 12. The control is what stops "refuse
    anything deep" from passing: depth is not the offence, the return to the start is.
    """
    label = f"a {DEEP}-hop cycle is REFUSED and a {DEEP}-hop acyclic chain is ACCEPTED"
    mod = under_test()
    chain = [f"N{i}" for i in range(DEEP)]
    recs = {c: (None, {"parent": chain[i + 1] if i + 1 < DEEP else None})
            for i, c in enumerate(chain)}
    recs["NX"] = (None, {"parent": None})
    mod._records = lambda d: recs
    d, buf = pathlib.Path("."), io.StringIO()
    cycled = accepted = None
    with contextlib.redirect_stdout(buf), contextlib.redirect_stderr(buf):
        try:
            mod._check_parent(d, chain[-1], chain[0])
            cycled = "ACCEPTED a cycle"
        except SystemExit:
            cycled = None
        try:
            mod._check_parent(d, "NX", chain[0])
            accepted = None
        except SystemExit:
            accepted = "REFUSED an acyclic chain"
    named = "closes a cycle" in buf.getvalue()
    ok = cycled is None and accepted is None and named
    print(f"{'ok  ' if ok else 'FAIL'}  [{'REFUSE':6}] {label}")
    if not ok:
        print(f"        {cycled or ''} {accepted or ''} walk_reported={named}")
    return ok


# THE CONTRACT AS IT WAS NARROWED. A second copy of the writer's own sets, deliberately:
# a check derived from SETTABLE alone goes GREEN the moment SETTABLE grows, because the
# field it would have graded has moved to the settable side — the mutation is the check's
# own input. Opening create-only `kind` is what wedged four cascades, so growth is a
# decision taken HERE, on a line that reddens until someone takes it.
# `kind` was added deliberately (dev-ruled 2026-09-09) after a batch of twins minted through the
# wrong tool landed as `build` with no sanctioned repair. It is guarded harder than any other
# settable field — `_check_kind_repair` only lets a record move towards what its own id already
# claims — so the pin widening here is paired with six refusal cases below, not merely allowed.
SETTABLE_PIN = {"status", "title", "objective", "risky", "require_children_complete",
                "parent", "kind", "structural_type"}
NULLABLE_PIN = {"parent"}
# One accepted value per settable field, so "refuse everything" cannot satisfy the range
# below. A settable field absent from here FAILS: an ungraded settable field is the half of
# the contract that lets a repair through.
SETTABLE_VALUE = {"status": "in_progress", "title": "t2", "objective": "o2",
                  "risky": "true", "require_children_complete": "true", "parent": "PC",
                  # `kind` accepts only a value the node's own id already licenses. The narrow
                  # fixture does not name a lens, so `plan` is the control that must pass; every
                  # lens value must refuse on it, which the cases below pin.
                  "kind": "plan",
                  # The narrow fixture is a droplet with no children, so widening it
                  # to a segment is the control that must pass.
                  "structural_type": "segment"}
NARROW = "PC-NARROW"


def the_contract_was_narrowed_not_opened() -> bool:
    """`set` reaches EXACTLY the pinned fields, and every OTHER key a record carries refuses.

    The refusal half ranges over the keys of a record the PRODUCTION writer minted, not over a
    sample someone listed by hand, so a field added to the record tomorrow is graded the day it
    exists. The acceptance half ranges over SETTABLE itself, because a guard that refused
    every field would satisfy the refusals alone.
    """
    label = "set reaches exactly the pinned fields; every other record key REFUSES"
    mod, bad = under_test(), []
    for name, pin in (("SETTABLE", SETTABLE_PIN), ("NULLABLE", NULLABLE_PIN)):
        live = getattr(mod, name)
        if live != pin:
            bad.append(f"{name} moved: opened {sorted(live - pin)}, "
                       f"closed {sorted(pin - live)} — the contract narrows, never opens")
    with tempfile.TemporaryDirectory() as tmp:
        dst = pathlib.Path(tmp) / "c"
        build_fixture(dst)
        rc, out = run(dst, "create", "--id", NARROW, "--cascade", "fx",
                      "--structural-type", "droplet", "--kind", "build",
                      "--title", "t", "--objective", "o", "--parent", "PC")
        if rc:
            print(f"FAIL  [setup ] {label} — {out.strip()[:160]}")
            return False
        rec = dst / f"{NARROW}.json"
        for key in sorted(node(dst, NARROW)):
            if key in mod.SETTABLE:
                continue
            was = rec.read_text()
            rc, out = run(dst, "set", "--id", NARROW, "--field", key, "--value", "x")
            if rc == 0:
                bad.append(f"`set --field {key}` was ACCEPTED — {out.strip()[:70]}")
            elif rec.read_text() != was:
                bad.append(f"`set --field {key}` refused and still WROTE the record")
        for key in sorted(mod.SETTABLE):
            if key not in SETTABLE_VALUE:
                bad.append(f"settable {key!r} has no control value — an ungraded settable "
                           "field lets a repair through unmeasured")
                continue
            rc, out = run(dst, "set", "--id", NARROW, "--field", key,
                          "--value", SETTABLE_VALUE[key])
            if rc:
                bad.append(f"`set --field {key}` refused a legitimate repair: "
                           f"{out.strip()[:70]}")
    print(f"{'ok  ' if not bad else 'FAIL'}  [{'REFUSE':6}] {label}")
    for b in bad:
        print(f"        CONTRACT: {b}")
    return not bad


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
# This fixture anchors into node.py ITSELF, so editing node.py moves the cited range and this
# constant must move with it — which is the anchor-drift the checker exists to catch, arriving on
# the test's own fixture. Re-derive with `rg -n "def _parse_blocks"` rather than nudging it.
ANCHOR_REF = ".claude/skills/cascade/node.py:170-200"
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
# Absent from CB_KEYS, so only help COMPUTED from the spliced set can carry it.
CB_PROBE_KEY = "cascadeprobekey"


def help_advertises_every_accepted_context_block_key() -> bool:
    """Both --context-block help strings are PRODUCED BY the accepted key set.

    A key the help omits is a key no reader can discover, and the writer REQUIRES two of
    these. EXPECT_CB_HELP IS a second copy of the list, deliberately: it reddens when the
    key set moves and the help does not follow. A literal cannot tell a derivation from a
    correct hand-written list — both match — so the splice settles it. A copy of node.py
    with one extra key added to CB_KEYS must advertise that key; hand-written help cannot.
    """
    label = "both --context-block help strings advertise every accepted key"
    mod = under_test()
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
    lines = NODE.read_text().splitlines(keepends=True)
    at = [i for i, ln in enumerate(lines) if ln.startswith("CB_KEYS")]
    if len(at) != 1:
        ok = False
        detail.append(f"CB_KEYS assignment not uniquely locatable: {len(at)} candidates")
    else:
        lines.insert(at[0] + 1, f"CB_KEYS = CB_KEYS | {{{CB_PROBE_KEY!r}}}\n")
        with tempfile.TemporaryDirectory() as td:
            probe = pathlib.Path(td) / "node.py"
            probe.write_text("".join(lines))
            for verb in ("create", "anchor"):
                r = subprocess.run([sys.executable, "-B", str(probe), verb, "--help"],
                                   capture_output=True, text=True)
                got = "".join((r.stdout + r.stderr).split())
                if f"{CB_PROBE_KEY}=" not in got:
                    ok = False
                    detail.append(f"{verb}: help not derived — spliced key unadvertised")
    print(f"{'ok  ' if ok else 'FAIL'}  [{'OK':6}] {label}")
    if not ok:
        print("        " + "\n        ".join(detail))
    return ok


# The refutation itself. `failed` is terminal, which is what wedges every dependent.
REFUTE = ("outcome", "--id", "PC-plan-qa-falsification", "--verdict", "refuted (3 blocking)",
          "--status", "failed", "--ts", "2026-08-30")
R2 = "PC-plan-qa-falsification-r2"
# What the round-1 repair did to the plan. Distinct from BOTH the twin's own text and the
# fixture default, so neither a copy forward nor the fixture's priming can satisfy the
# regeneration case.
REPAIRED_OBJ = "The plan as the round-1 repair left it, naming the droplet it minted: PC-B4."
REPAIRED_ACC = "PC-B4 exists and the lens grades it."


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


# Listing the cascade directory is how a record is REACHED, so a path that came out of one
# is the handle a second writer needs. Enumeration is the seed; everything derived from it
# carries the taint, because a record path survives being re-bound, unpacked or joined onto.
DIR_ENUM = {"glob", "rglob", "iterdir", "scandir", "listdir"}
# A directory the module minted itself holds nothing a caller can name, so a path enumerated
# out of one addresses no record however record-shaped its filename is.
SCRATCH_MINTS = {"TemporaryDirectory", "NamedTemporaryFile", "TemporaryFile", "mkdtemp",
                 "mkstemp", "gettempdir"}
# The finite side of the contract. Reads can be NAMED; writes cannot, so every verb absent
# from this set counts as a write and a spelling nobody anticipated is REPORTED rather than
# waved past. A false positive here is one line of repair; a false negative is a bypass.
RECORD_READS = {"read_text", "read_bytes", "exists", "is_file", "is_dir", "stat", "resolve",
                "absolute", "with_suffix", "with_name", "joinpath", "relative_to", "as_posix",
                "get", "items", "keys", "values", "index", "count", "copy",
                "split", "rsplit", "join", "strip", "lstrip", "rstrip", "startswith",
                "endswith", "lower", "upper", "format", "encode", "decode", "find",
                "removeprefix", "removesuffix",
                # Container mutation. `pathlib` spells a delete `unlink` and a write
                # `write_text`, so none of these can reach a file.
                "add", "append", "extend", "insert", "update", "discard", "remove",
                "pop", "clear", "sort", "setdefault"} | DIR_ENUM
# Destination-by-argument: the receiver is a module rather than the path, so the taint has to
# be read off the argument that says WHERE the bytes land.
DEST_ARG = {"dump": 1, "copy": 1, "copy2": 1, "copyfile": 1, "copytree": 1, "move": 1,
            "replace": 1, "rename": 1}
# A path's non-callable PROPERTIES. Everything else reached off a record path without being
# called there is a HANDLE to a verb — the write, deferred: `emit = path.write_text` moves
# the verb into a plain name, and the call site then carries no record path for a
# receiver-shaped rule to see. Naming the properties rather than the verbs is what keeps
# this ranging: a verb nobody has heard of is a handle by default.
PATH_PROPS = {"parent", "parents", "anchor"}


def _binds(n):
    """The binding forms unified — they differ in syntax only, and taint follows the value."""
    if isinstance(n, ast.Assign):
        return n.targets, n.value
    if isinstance(n, (ast.AnnAssign, ast.NamedExpr)):
        return [n.target], n.value
    if isinstance(n, (ast.For, ast.AsyncFor, ast.comprehension)):
        return [n.target], n.iter
    if isinstance(n, ast.withitem):
        return ([n.optional_vars] if n.optional_vars else []), n.context_expr
    return None


# A path survives being sorted, keyed, joined and re-wrapped, and NOTHING else: the moment a
# call returns something other than a path, taint must stop, or it follows the bytes into every
# field the module reads and a `.startswith` on a title reports as a second writer.
PATH_PRESERVING = {"Path", "sorted", "list", "tuple", "set", "dict", "reversed", "iter", "next",
                   "items", "values", "get", "copy", "resolve", "absolute", "with_suffix",
                   "with_name", "joinpath", "relative_to", "glob", "rglob", "iterdir"}


# A path's STRING parts are strings: an id sliced out of a filename addresses no file, and
# following it taints every container of ids in the module.
STRING_PARTS = {"stem", "name", "suffix", "suffixes", "parts", "drive", "root"}


def _opaque(n) -> bool:
    """A node whose value cannot still be a record's path."""
    if isinstance(n, ast.Attribute) and n.attr in STRING_PARTS:
        return True
    if not isinstance(n, ast.Call):
        return False
    f = n.func
    name = f.attr if isinstance(f, ast.Attribute) else getattr(f, "id", "")
    return name not in PATH_PRESERVING


def _mentions(expr, names) -> bool:
    """Does <expr> carry one of <names> as a PATH — non-path subtrees pruned."""
    stack = [] if _opaque(expr) else [expr]
    while stack:
        n = stack.pop()
        if isinstance(n, ast.Name) and n.id in names:
            return True
        stack += [k for k in ast.iter_child_nodes(n) if not _opaque(k)]
    return False


def _scopes(tree) -> dict:
    """Every node mapped to its enclosing function, None for module level.

    Names are scoped and the analysis must be too: a `q` holding a resolved path in one
    helper is a different variable from a module-level `q` holding ids, and merging the
    two reports a write that no reachable path can reach.
    """
    owner = {}

    def walk(n, sc):
        owner[n] = sc
        inner = n if isinstance(n, (ast.FunctionDef, ast.AsyncFunctionDef, ast.Lambda)) else sc
        for k in ast.iter_child_nodes(n):
            walk(k, inner)

    walk(tree, None)
    return owner


def _shadowed(scope) -> set:
    """Names <scope> binds itself, and so does NOT read from module level.

    A parameter named for a tempdir shadows a module-level name spelled the same; without
    this the global's origin is read onto the local and a scratch path reports as a record.
    """
    if scope is None:
        return set()
    out = {p.arg for p in scope.args.args + scope.args.kwonlyargs}
    for n in ast.walk(scope):
        b = _binds(n)
        for t in (b[0] if b else []):
            out |= {k.id for k in ast.walk(t) if isinstance(k, ast.Name)}
    return out


def _visible(store, scope, shadow) -> set:
    """Names <scope> can actually read — a shadowed global is unreachable from inside it."""
    return store.get(scope, set()) | (
        store.get(None, set()) - shadow.setdefault(scope, _shadowed(scope)))


def _mints(value) -> bool:
    """Does <value> create a directory this module owns?"""
    return any(isinstance(k, ast.Call)
               and (k.func.attr if isinstance(k.func, ast.Attribute)
                    else getattr(k.func, "id", "")) in SCRATCH_MINTS
               for k in ast.walk(value))


def _enumerates(value, live, cold, modlevel) -> bool:
    """Does <value> list a directory whose origin is a cascade the CALLER named?

    The receiver decides. A directory arriving as a parameter has the caller's origin, not
    one this pass can read, so it seeds nothing here — the argument is carried across at
    the call site instead, where the origin is visible.
    """
    if any(isinstance(k, ast.Attribute) and k.attr == "argv" for k in ast.walk(value)):
        return True
    for k in ast.walk(value):
        if not (isinstance(k, ast.Call) and isinstance(k.func, ast.Attribute)
                and k.func.attr in DIR_ENUM):
            continue
        recv = k.func.value
        if _mentions(recv, cold):
            continue
        if _mentions(recv, live) or (isinstance(recv, ast.Name) and recv.id in modlevel):
            return True
    return False


def _returns_path(expr, rets) -> bool:
    """Is <expr> the value of a helper that hands a record's path back?

    Only the outermost spelling counts: past that the value belongs to whichever call
    consumed it, and following it further taints every container in the module.
    """
    if isinstance(expr, ast.Call) and isinstance(expr.func, ast.Name):
        if expr.func.id in rets:
            return True
        if expr.func.id in PATH_PRESERVING:
            return any(_returns_path(a, rets) for a in expr.args)
    if isinstance(expr, (ast.Tuple, ast.List)):
        return any(_returns_path(e, rets) for e in expr.elts)
    if isinstance(expr, ast.Subscript):
        return _returns_path(expr.value, rets)
    return False


def _flow(tree, owner, seed, block=None) -> tuple:
    """(<scope -> names>, <helpers returning one>) reachable from <seed>, stopped at <block>.

    Arguments cross into a function's parameters, and return values cross back out, or
    hiding the write one call deep would defeat the whole analysis — the parameter's origin
    is the CALL SITE, and every call site IN THIS FILE is scanned by the same pass. Two
    joins and exactly two: POSITIONAL arguments to POSITIONAL parameters BY POSITION, and
    KEYWORD arguments to positional-or-keyword-only parameters BY NAME. A `*args`/`**kwargs`
    parameter takes neither join, and an argument unpacked from `*seq` or `**mapping` names
    no position and no keyword, so neither crosses.

    Nothing crosses a file: each module is parsed alone, so a helper imported from a
    sibling has no call site here to take an origin from.

    A CALLBACK is delivered by the runtime rather than at a call site, so its first
    parameter is marked wherever the callback is handed to a call that also receives a
    tainted value — `map(lambda p: ..., d.glob(...))` reaches a record with no call site
    naming it.
    """
    funcs = {f.name: f for f in ast.walk(tree) if isinstance(f, ast.FunctionDef)}
    for n in ast.walk(tree):
        b = _binds(n)
        if b and isinstance(b[1], ast.Lambda):
            funcs.update({k.id: b[1] for t in b[0] for k in ast.walk(t)
                          if isinstance(k, ast.Name)})
    got, rets, changed, shadow = {}, set(), True, {}
    while changed:
        changed = False

        def mark(scope, names):
            nonlocal changed
            for name in names:
                if name not in got.setdefault(scope, set()):
                    got[scope].add(name)
                    changed = True

        for name, fd in funcs.items():
            if name in rets:
                continue
            live = _visible(got, fd, shadow)
            cold = _visible(block, fd, shadow) if block else set()
            # A lambda's body IS its return, and a lambda handing a record path back is the
            # same evasion as a function doing it.
            values = ([fd.body] if isinstance(fd, ast.Lambda)
                      else [r.value for r in ast.walk(fd) if isinstance(r, ast.Return)
                            and r.value and owner.get(r) is fd])
            for v in values:
                if _mentions(v, cold):
                    continue
                if _mentions(v, live) or _returns_path(v, rets):
                    rets.add(name)
                    changed = True
                    break

        for n in ast.walk(tree):
            sc = owner.get(n)
            live = _visible(got, sc, shadow)
            cold = _visible(block, sc, shadow) if block else set()
            b = _binds(n)
            if b:
                targets, value = b
                if not _mentions(value, cold) and (_mentions(value, live)
                                                   or _returns_path(value, rets)
                                                   or seed(value, live, cold)):
                    mark(sc, [k.id for t in targets for k in ast.walk(t)
                              if isinstance(k, ast.Name)])
            if isinstance(n, ast.Call):
                def carried(arg) -> bool:
                    return (not _mentions(arg, cold)
                            and (_mentions(arg, live) or _returns_path(arg, rets)
                                 or seed(arg, live, cold)))

                if isinstance(n.func, ast.Name) and n.func.id in funcs:
                    fd = funcs[n.func.id]
                    params = [p.arg for p in fd.args.args]
                    mark(fd, [params[i] for i, arg in enumerate(n.args)
                              if i < len(params) and carried(arg)])
                    # Two joins, because a parameter has two ways of being reached and
                    # following only the positional one lets `emit(record_path=p)` past.
                    named = {p.arg for p in fd.args.args + fd.args.kwonlyargs}
                    mark(fd, [k.arg for k in n.keywords
                              if k.arg in named and carried(k.value)])
                if any(carried(a) for a in n.args):
                    for a in n.args + [k.value for k in n.keywords]:
                        cb = funcs.get(a.id) if isinstance(a, ast.Name) else a
                        if isinstance(cb, ast.Lambda) or isinstance(cb, ast.FunctionDef):
                            mark(cb, [p.arg for p in cb.args.args[:1]])
    return got, rets


def _record_paths(tree):
    """(<node -> scope>, <scope -> names holding a record's path>, <helpers returning one>).

    A directory the module MINTED is subtracted first: a suite enumerates its own tempdir
    exactly as the writer enumerates a cascade, and only the destination's origin tells the
    two apart. That subtraction is what lets the suites be scanned like everything else,
    instead of exempted by filename — a naming convention is not a capability, and a writer
    would be free to adopt it.
    """
    owner = _scopes(tree)
    modlevel = {k.id for n in ast.walk(tree) if owner.get(n) is None and _binds(n)
                for t in _binds(n)[0] for k in ast.walk(t) if isinstance(k, ast.Name)}
    scratch, _ = _flow(tree, owner, lambda v, live, cold: _mints(v))
    flow, rets = _flow(tree, owner,
                       lambda v, live, cold: _enumerates(v, live, cold, modlevel),
                       block=scratch)
    return owner, flow, rets


def _read_mode(call, at) -> bool:
    """Can this `open` call only read?

    Direction here is decided by the MODE argument, not by the verb, so a name-based
    read set answers the wrong question and accuses a legitimate reader. Python's
    absent mode is `r`; anything the caller computed is unreadable and counts as a write.
    """
    mode = call.args[at] if len(call.args) > at else None
    for kw in call.keywords:
        if kw.arg == "mode":
            mode = kw.value
    if mode is None:
        return True
    return isinstance(mode, ast.Constant) and set(str(mode.value)) <= set("rbt")


def _record_writes(src: pathlib.Path) -> list:
    """Every site in <src> whose bytes can land on a cascade record.

    THE DESTINATION, NEVER THE PAYLOAD. How the bytes were built is a free choice, so a
    pattern expecting the serialiser inside the write call is walked straight past by a
    local holding the text. Where the bytes land cannot be disguised that cheaply.

    A verb taken off a record path WITHOUT being called there is the same evasion one level
    up: the handle carries the destination and the call site carries nothing. It is graded
    where the handle is TAKEN, so passing it on, storing it in a list, or calling it from
    another scope all land on the same line, and a handle taken and never used costs one
    line of repair rather than a bypass.
    """
    tree = ast.parse(src.read_text(), filename=str(src))
    owner, scoped, rets = _record_paths(tree)
    found, shadow = [], {}
    # A call's result is a destination without ever being a name, so the two ways a record
    # path can be spelled at a write site are asked together.
    def carries(expr, sc) -> bool:
        return _mentions(expr, _visible(scoped, sc, shadow)) or _returns_path(expr, rets)

    for n in ast.walk(tree):
        if not isinstance(n, ast.Call):
            continue
        sc, f = owner.get(n), n.func
        if isinstance(f, ast.Attribute) and carries(f.value, sc):
            if f.attr == "open":
                if not _read_mode(n, 0):
                    found.append((n.lineno, "open(<record path>, write mode)"))
            elif f.attr not in RECORD_READS:
                found.append((n.lineno, f".{f.attr}(...) on a record path"))
        elif isinstance(f, ast.Name) and f.id == "open" and n.args and carries(n.args[0], sc):
            if not _read_mode(n, 1):
                found.append((n.lineno, "open(<record path>, write mode)"))
        elif isinstance(f, ast.Attribute) and f.attr in DEST_ARG:
            i = DEST_ARG[f.attr]
            if len(n.args) > i and carries(n.args[i], sc):
                found.append((n.lineno, f"{f.attr}(..., <record path>)"))
    called = {id(n.func) for n in ast.walk(tree) if isinstance(n, ast.Call)}
    for n in ast.walk(tree):
        if (isinstance(n, ast.Attribute) and id(n) not in called
                and n.attr not in RECORD_READS and n.attr not in PATH_PROPS
                and n.attr not in STRING_PARTS and carries(n.value, owner.get(n))):
            found.append((n.lineno, f".{n.attr} taken as a HANDLE off a record path"))
    return found


def only_node_py_writes_a_record() -> bool:
    """A GUARD: no module beside node.py reaches a record by a spelling this pass follows.

    A second writer is not a second style — it is a record mutated past the settable
    set, past write-once outcomes, past the transition table, past the backtick and
    cycle refusals, with the writer reporting success. An unenforced authority rule
    reads exactly like an enforced one until someone runs the bypass, so the rule is
    asserted here rather than only stated in HYLLA.md.

    GUARD, NOT AN ORACLE, and the distinction is the honest part: a tree holding no second
    writer at all satisfies this line, so green reports only that nothing was found. Static
    taint over Python has no total form — the next spelling is always reachable — so what is
    claimed is the bound below, never absence.

    SCOPE: every `*.py` beside node.py in this directory, suites included — a filename is a
    convention, not a capability. They pass on their own terms, because a fixture minted in
    a tempdir carries no enumerated cascade path.

    FOLLOWED, WITHIN ONE FILE — every module is parsed on its own and nothing crosses
    between them: a directory named on `sys.argv` or enumerated from a module-level name,
    through local names, into the parameters of functions and lambdas DEFINED IN THAT SAME
    FILE from call sites in that same file — POSITIONAL arguments to POSITIONAL parameters
    by position, KEYWORD arguments to positional-or-keyword-only parameters by name —
    returned values, a lambda's body as its return, the
    first parameter of a lambda or named function handed to a call that also receives a
    tainted value, and path-preserving wrappers, to any verb outside RECORD_READS, an
    `open` whose mode can write, a copy/move destination argument, or a verb TAKEN OFF the
    path as a handle without being called there — the alias spelling, which carries the
    destination away from the call site.

    NOT FOLLOWED, so a green line is not read as more than it is. A bullet marked TRIED was
    written as a control and stayed green, so it is a measured hole rather than a cautious one:
      · TRIED — a path handed to a helper IMPORTED from another module: the caller's taint and
        the callee's parameter are in different parses, and joining them needs import resolution
        this pass does not do;
      · TRIED — an argument delivered by UNPACKING: `emit(*pair)` or `emit(**{"record_path": p})`,
        and any `*args`/`**kwargs` parameter that would receive one: the two joins above
        need a position or a literal keyword, and an unpacking supplies neither;
      · a callback delivered other than as a lambda or a bare function name: a
        `functools.partial`, a bound method, an entry pulled out of a list or dict;
      · a path parked on an object or class attribute — names are tracked, attributes are not;
      · a path rebuilt from its own string parts, which is where taint stops by design;
      · a verb chosen at runtime: getattr, eval, exec, importlib, a dispatch table;
      · a cascade directory reaching a function from a config file, an env var, or another
        module, rather than from argv, an enumeration, or a call site scanned here;
      · bytes written by a subprocess or a shell redirect, which
        `.claude/hooks/subagent_gate.py` stops instead;
      · any writer outside this directory.
    """
    label = "no module beside node.py reaches a record by a spelling this pass follows"
    offenders = [f"{src.name}:{line} {how}"
                 for src in sorted(HERE.glob("*.py")) if src.name != NODE.name
                 for line, how in _record_writes(src)]
    ok = not offenders
    print(f"{'ok  ' if ok else 'FAIL'}  [{'REFUSE':6}] {label}")
    for o in offenders:
        print(f"        SECOND WRITER: {o}")
    return ok


# Every suite in this directory, not only this file: the claim being guarded is about a run,
# and a sentence asserting one reads the same whichever suite's prose it sits in.
SELF = [pathlib.Path(__file__).resolve(),
        HERE / "node_guard_test.py", HERE / "check_nodes_test.py"]
# A word may sit on either side of the separator — the "out of" and "of the" spellings — and a
# separator-adjacent pattern misses both while reading as if it covered them.
_PAIR_TOTAL = re.compile(r"\d+\s*(?:\w+\s+)?(?:/|of)\s*(?:\w+\s+)?\d+")


def _comment_runs(src: str) -> list[tuple[int, str]]:
    """Runs of comment lines JOINED, as `(first line, one text)`.

    A wrapped comment is several tokens, so a pair straddling the wrap is invisible to a scan
    that reads one token at a time — and the prose at issue is wrapped, so the wrap is where a
    regression lands rather than an exotic corner. Adjacency is by line NUMBER, so an inline
    comment beside code joins the block under it; the scan may only say NO, and an over-join
    costs a false refusal an author reads, while a split costs a silent miss nothing reports.
    """
    runs: list[list] = []
    prev = -2
    for t in tokenize.generate_tokens(io.StringIO(src).readline):
        if t.type != tokenize.COMMENT:
            continue
        text = t.string.lstrip("#").strip()
        if runs and t.start[0] == prev + 1:
            runs[-1][1] += " " + text
        else:
            runs.append([t.start[0], text])
        prev = t.start[0]
    return [(n, s) for n, s in runs]


def _prose_pair_totals(src: str) -> list[str]:
    """Pair-form numbers in COMMENT and bare-string statements of <src>, as `line: text`.

    Code is deliberately outside the scan: the suite's own total is an expression over the case
    list and must stay writable. Prose is the half nothing re-derives, so it is the half where a
    number becomes a measurement claim no run can contradict.

    Both halves are flattened before the search — comment runs joined, a multi-line string
    collapsed to one line — so the reported line is where the PROSE starts, not where the number
    happens to sit. The wrap must not be a hiding place.
    """
    hits = [f"{n}: {text[:70]}" for n, text in _comment_runs(src) if _PAIR_TOTAL.search(text)]
    for stmt in ast.walk(ast.parse(src)):
        if not (isinstance(stmt, ast.Expr) and isinstance(stmt.value, ast.Constant)
                and isinstance(stmt.value.value, str)):
            continue
        flat = " ".join(stmt.value.value.split())
        if _PAIR_TOTAL.search(flat):
            hits.append(f"{stmt.lineno}: {flat[:70]}")
    return sorted(hits, key=lambda h: int(h.split(":", 1)[0]))


def suite_total_literals_stay_out_of_this_files_own_prose() -> bool:
    """A GUARD on this suite's own comments: no pair-form total in prose.

    The count here moved three times inside one cascade, and each move made a sentence that
    reads as evidence into a false measurement — the number does rhetorical work nothing
    re-checks, while the load-bearing fact is only that the boundary was tried and the suite
    stayed GREEN. The total at the bottom is computed from the case list; prose names none.

    POSITIVE CONTROL, IN-PROCESS, PER BRANCH: the detector reads comments through `tokenize`
    and bare-string statements through `ast`, and those are two independent scans. One control
    covering a single branch leaves the other gutted-and-green, so each is planted alone and
    each must FIRE by itself. The WRAPPED spelling of each is planted beside its flat one: the
    flattening is what makes a straddling pair visible, so a flatten that silently stopped
    working would otherwise read as green.

    BLIND SPOTS — named AS blind spots, never as coverage. Each is a spelling that reaches prose
    unseen: a total spelled in WORDS; a BARE total with no pair form; a U+2044 FRACTION SLASH in
    place of the ASCII one; a bare f-string statement, which is a JoinedStr rather than a Constant
    and so is not a string statement to `ast`; a bare statement built with `+` from string parts,
    which is a BinOp and likewise not a Constant, so its halves are never joined and a pair split
    across the operator is unseen; and a separator carrying MORE THAN ONE word on a
    side — the pattern admits exactly one, so `N tests out of M` reads as covered and is not.
    Strings that are assigned or passed as arguments are outside the population by design, not by
    oversight. A pair split across a WRAP is caught only where the halves are LINE-ADJACENT:
    `_comment_runs` joins by line number, so a blank line or a code line between the halves ends
    the run and the pair is missed. A multi-line string is flattened whole.

    THE WORD-SPELLED COUNT IS NOT MACHINE-CHECKED HERE, AND A REVIEWER OWES IT BY EYE. `all four
    arms refuse`, `these three stay closed`, `the fifth spelling is covered` are the same rot in
    words, and they rot faster, because the case lists they describe are RANGED and a generator
    moves the referent without touching the sentence. A determiner-plus-number-word pattern hits
    innocent prose about branches, fixtures and bullet items far oftener than a stale count, so it
    narrows a reading and may not gate. WHAT TO DO INSTEAD, on any diff that adds or removes a
    case: read the comments bracketing the case list touched, and reject any sentence whose truth
    depends on HOW MANY cases sit above or below it.
        rg -n -i "(all|these|those|the|first|last) (one|two|three|four|five|six)" \
            .claude/skills/cascade
    IT FAILS IN BOTH DIRECTIONS AND THE READER OWES BOTH. Most hits are innocent prose — noise the
    reader discards. The misses are silent, and THIS LIST IS DECLARED, NOT MACHINE-CHECKED: any
    word standing between the determiner and the number (`the last remaining two`, `all but one
    of the four`), any count carried by a determiner or number word the alternation does not
    list, a count carried with NO determiner at all (`three further shapes`), punctuation rather
    than a word between the determiner and the number, and a determiner and a number split by a
    line wrap, by multiple spaces, or by a U+00A0 — none of which the single-line rg sees.
    `-i` is load-bearing: without it a sentence-initial spelling is invisible.

    FALSE POSITIVES are a declared class too, because a guard that fires on innocent prose gets
    disabled: `\\w+` admits DIGITS, so an ordinal beside a count — `step N of the M` — matches
    with no total claimed anywhere in it. The refusal names the line, so the cost is a reword.
    No regex can be total: a number asserting a suite total is a SEMANTIC property.
    """
    label = "no pair-form suite total in this directory's own comment or docstring prose"
    n = "119"  # built, so the control's shape never lands in this file as matchable prose
    branches = {"comment": f'"""fixture"""\n# the run showed {n}/{n} passed\n',
                "wrapped comment": f'"""fixture"""\n# the run showed {n}/\n# {n} passed\n',
                "bare string": f'"""fixture"""\n"the run showed {n} out of {n} passed"\n',
                "wrapped bare string":
                    f'"""fixture"""\n"the run showed {n} out of\\n{n} passed"\n'}
    dead = [b for b, src in branches.items() if not _prose_pair_totals(src)]
    hits = [(f.name, h) for f in SELF for h in _prose_pair_totals(f.read_text())]
    ok = not hits and not dead
    print(f"{'ok  ' if ok else 'FAIL'}  [{'REFUSE':6}] {label}")
    for name, h in hits:
        print(f"        SUITE TOTAL IN PROSE: {name}:{h}")
    for b in dead:
        print(f"        DETECTOR DID NOT FIRE on the planted {b} control — it grades nothing")
    return ok


REGEN = HERE / "regen_twins.py"
# The path a defaulting run would pick. The fixture is planted THERE and the bare run is made
# from a tempdir root, so a default that still exists writes into the fixture and is caught.
REGEN_DEFAULT = pathlib.Path("docs/cascades/14-2026-08-28-temporal-proof")
STALE_TWIN = "PC-plan-qa-proof"
CONFORMING_TWIN = "PC-plan-qa-falsification"
CONFORMING_PROOF_TWIN = "PC-build-qa-proof"
STALE_FALS_TWIN = "PC-build-qa-falsification"
DRIFTED_TWIN = "PC-B1-build-qa-proof"


def _regen_binds(stmt, name: str) -> bool:
    """Does <stmt> bind <name> — assignment, loop, with, walrus, import-as, def/class, global?

    A spelling this misses is a rebinding the reader cannot see, and the reader would then
    return a literal the emitter no longer uses while every prefix assertion above stays green.
    Walking the targets is what reaches a tuple unpack and a chained assignment's second name.

    SCOPE IS NOT MODELLED, and the error is deliberately toward refusal: a binding inside a
    function body is a LOCAL and rebinds nothing at module level, but it is counted anyway. The
    caller may only say NO, so an over-count costs a false refusal the author reads and fixes,
    while modelling scope would cost a silent miss nothing reports. `global` is counted for the
    same reason — it declares rather than binds, and the assignment it licenses is counted
    beside it, so the licensed shape refuses on either half alone.

    NOT SEEN, named as misses: a `match` capture pattern; a parameter name; `del`; a name
    rebound through `globals()`, `setattr` or an exec'd string.
    """
    if isinstance(stmt, ast.Assign):
        return any(isinstance(n, ast.Name) and n.id == name
                   for t in stmt.targets for n in ast.walk(t))
    if isinstance(stmt, (ast.AugAssign, ast.AnnAssign, ast.NamedExpr)):
        return getattr(stmt.target, "id", None) == name
    if isinstance(stmt, (ast.For, ast.AsyncFor, ast.comprehension)):
        return any(isinstance(n, ast.Name) and n.id == name for n in ast.walk(stmt.target))
    if isinstance(stmt, ast.withitem):
        return stmt.optional_vars is not None and any(
            isinstance(n, ast.Name) and n.id == name for n in ast.walk(stmt.optional_vars))
    if isinstance(stmt, ast.alias):
        return (stmt.asname or stmt.name.split(".")[0]) == name
    if isinstance(stmt, (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)):
        return stmt.name == name
    if isinstance(stmt, ast.ExceptHandler):
        return stmt.name == name
    return isinstance(stmt, (ast.Global, ast.Nonlocal)) and name in stmt.names


def _regen_const(name: str, src: str = None) -> str:
    """The producer's own literal, read out of its bytes — node.py, which OWNS the preamble.

    Both emitters read it from there: `node.py rerun` mints a twin's brief and regen_twins.py
    refreshes one, so a fixture reading the copy rather than the original would grade a
    contract neither of them emits.

    A hand-copied prefix drifts from the emitter it imitates, and a fixture imitating a shape
    nothing emits grades nothing. A name bound TWICE drifts the same way and quietly — the
    reader takes the first binding, the emitter runs the last — so a second binding is refused
    wherever in the module it sits, at any nesting depth, in every spelling `_regen_binds`
    reaches and no others. A SOLE binding that is not a plain single-name assignment of a
    constant is refused too: `literal_eval` on anything else either raises a bare ValueError
    or, worse, succeeds on a value the emitter computes differently.
    """
    tree = ast.parse(NODE.read_text() if src is None else src)
    hits = [n for n in ast.walk(tree) if _regen_binds(n, name)]
    if len(hits) != 1:
        raise AssertionError(
            f"node.py binds {name} {len(hits)} times; expected exactly 1")
    stmt = hits[0]
    single_name = (isinstance(stmt, ast.Assign) and len(stmt.targets) == 1
                   and isinstance(stmt.targets[0], ast.Name))
    # A preamble COMPOSED from other module constants (`FALS = _FALS_HEAD + _SUBSTANCE + ...`) is
    # still one binding the emitters read; its value is what the imported module computes, which is
    # exactly what `node.py rerun` and regen_twins.py use. Only the single-name shape is required.
    if (single_name and not isinstance(stmt.value, ast.Constant)
            and (src is None or src == NODE.read_text())):
        import importlib.util
        spec = importlib.util.spec_from_file_location("_node_for_regen_const", NODE)
        mod = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(mod)
        return getattr(mod, name)
    plain = single_name and isinstance(stmt.value, ast.Constant)
    if not plain:
        # A withitem and a comprehension carry no lineno, and an AttributeError here would
        # replace the drift report with a suite crash.
        raise AssertionError(
            f"node.py binds {name} by {type(stmt).__name__} at line "
            f"{getattr(stmt, 'lineno', '?')}; expected a plain single-name assignment of a "
            f"constant")
    return ast.literal_eval(stmt.value)


def _regen_fixture(root):
    """One STALE twin per lens; one CONFORMING twin per lens.

    A fixture holding only the stale twins cannot see a predicate that refreshes everything,
    and one holding a stale twin of a single lens cannot see a lens picker collapsed onto that
    lens's constant — the refreshed value would be the one the fixture itself wrote.

    The stale FALSIFICATION twin is handed the PROOF preamble, so its refresh has to REPLACE a
    preamble rather than only fill an empty one, and the preamble read back afterwards is the
    one the twin did NOT go in carrying — the assertion cannot be satisfied by the fixture's
    own priming.

    The stale PROOF twin carries lens NULL, a shape live qa-proof records do carry: a picker
    keyed on lens hands it the falsification preamble, and only a fixture that mints the null
    can see that.

    The DRIFTED twin's acceptance already MATCHES its target while its objective carries the
    other kind's preamble, so an acceptance-only staleness test skips it forever.

    The conforming twins carry the REAL emitted objective — base prefix, then the target's —
    so each ENDS WITH the target's objective without EQUALLING it. Handing one the target's
    objective verbatim, as a bare default does, is satisfied by equality: the suffix compare
    could be narrowed to one and nothing here would move.
    """
    dst = root / REGEN_DEFAULT
    build_fixture(dst)
    (dst / f"{STALE_TWIN}.json").write_text(json.dumps(_rec(
        id=STALE_TWIN, kind="qa-proof", lens=None, target_id="PC", qa_phase="plan",
        blocked_by=["PC"], title="Plan-QA proof of the fixture",
        objective="a superseded contract", acceptance=["a superseded clause"]), indent=2)
        + "\n")
    (dst / f"{DRIFTED_TWIN}.json").write_text(json.dumps(_rec(
        id=DRIFTED_TWIN, kind="qa-proof", lens="proof", target_id="PC-B1", qa_phase="build",
        title="Build-QA proof of a fixture builder",
        objective=f"{_regen_const('FALS')} TARGET OBJECTIVE: "
                  f"{FIXTURE['PC-B1']['objective']}",
        acceptance=FIXTURE["PC-B1"]["acceptance"]), indent=2) + "\n")
    (dst / f"{CONFORMING_TWIN}.json").write_text(json.dumps(_rec(
        id=CONFORMING_TWIN, kind="qa-falsification", lens="falsification", target_id="PC",
        qa_phase="plan", title="Plan-QA falsification of the fixture",
        objective=f"{_regen_const('FALS')} TARGET OBJECTIVE: "
                  f"{FIXTURE['cascade']['objective']}"), indent=2) + "\n")
    (dst / f"{CONFORMING_PROOF_TWIN}.json").write_text(json.dumps(_rec(
        id=CONFORMING_PROOF_TWIN, kind="qa-proof", lens="proof", target_id="PC",
        qa_phase="build", title="Build-QA proof of the fixture",
        objective=f"{_regen_const('PROOF')} TARGET OBJECTIVE: "
                  f"{FIXTURE['cascade']['objective']}"), indent=2) + "\n")
    (dst / f"{STALE_FALS_TWIN}.json").write_text(json.dumps(_rec(
        id=STALE_FALS_TWIN, kind="qa-falsification", lens="falsification", target_id="PC",
        qa_phase="build", title="Build-QA falsification of the fixture",
        objective=f"{_regen_const('PROOF')} TARGET OBJECTIVE: "
                  f"{FIXTURE['cascade']['objective']}",
        acceptance=["a superseded clause"]), indent=2) + "\n")
    return dst


def regen_twins_refuses_a_bare_invocation() -> bool:
    """A wrong-target bulk rewrite is indistinguishable from the intended one once it lands.

    The graded byte set is the whole fixture, not the stale twin: a defaulting run rewrites
    whatever it finds, and the conforming records are where that shows.
    """
    label = "regen_twins with no directory REFUSES, names the argument, and writes nothing"
    with tempfile.TemporaryDirectory() as tmp:
        root = pathlib.Path(tmp)
        dst = _regen_fixture(root)
        was = digest(dst)
        r = subprocess.run([sys.executable, "-B", str(REGEN)], cwd=str(root),
                           capture_output=True, text=True)
        out = (r.stdout + r.stderr).strip()
        now = digest(dst)
        drift = sorted(set(was) ^ set(now)) + sorted(
            k for k in set(was) & set(now) if was[k] != now[k])
        ok = bool(r.returncode) and "cascade directory" in out and not drift
    print(f"{'ok  ' if ok else 'FAIL'}  [{'REFUSE':6}] {label}")
    if not ok:
        if drift:
            print(f"        WROTE THROUGH A REFUSAL: {', '.join(drift)}")
        print(f"        rc={r.returncode}\n        {out[:300]}")
    return ok


def regen_twins_refreshes_the_named_directory() -> bool:
    """THE POSITIVE CONTROL. A refusal that also refuses the intended call proves nothing.

    The conforming twin is graded byte-identical beside the refreshed one: a predicate that
    rewrote every twin would satisfy the refresh assertion alone.

    The refreshed objective's PREAMBLE is graded too, against the producer's own literal. This
    case locks the PROOF direction only: the stale twin it refreshes is a proof twin, so a lens
    picker collapsed onto FALS reddens it by name. The FALS assertion beside it is on a
    CONFORMING twin regen skipped, so it reads back a value the fixture wrote and can only say
    NO to a stray rewrite. The falsification DIRECTION is locked next door, on a stale
    falsification twin.

    THE LENS-KEYING ORACLE. The twin's KIND says qa-proof while its lens is NULL — the live
    shape — so a preamble picked off lens lands on FALS and this case, alone, goes red by name.
    The null is asserted going in: without it the case grades a picker that never had to choose.
    """
    label = "regen_twins given the directory refreshes the stale twin and names the dir"
    with tempfile.TemporaryDirectory() as tmp:
        dst = _regen_fixture(pathlib.Path(tmp))
        keep = "PC-plan-qa-falsification.json"
        was = digest(dst)[keep]
        lens_null = node(dst, STALE_TWIN)["lens"] is None
        r = subprocess.run([sys.executable, "-B", str(REGEN), str(dst)],
                           capture_output=True, text=True)
        out = (r.stdout + r.stderr).strip()
        # The target is the cascade root; its record is filed under its structural stem.
        twin, target = node(dst, STALE_TWIN), node(dst, "cascade")
        fals = node(dst, CONFORMING_TWIN)["objective"]
        ok = (lens_null and not r.returncode and str(dst) in out
              and twin["acceptance"] == target["acceptance"]
              and twin["objective"].endswith(target["objective"])
              and twin["objective"].startswith(_regen_const("PROOF"))
              and fals.startswith(_regen_const("FALS"))
              and "refreshed 3 unrun twins" in out
              and digest(dst)[keep] == was)
    print(f"{'ok  ' if ok else 'FAIL'}  [{'OK':6}] {label}")
    if not ok:
        print(f"        lens_null={lens_null} rc={r.returncode} "
              f"preamble={twin['objective'][:60]!r}\n"
              f"        objective={twin['objective'][-60:]!r}\n"
              f"        {out[:300]}")
    return ok


def regen_twins_leaves_a_prefixed_conforming_twin_alone() -> bool:
    """THE SUFFIX HALF. A conforming twin's objective ENDS WITH the target's, never equals it.

    A predicate narrowed to equality calls this twin stale and rewrites it. The COUNT is the
    discriminator: the rewrite is idempotent, so a regraded twin can land on its own bytes and
    the digest never moves. Byte identity is a guard here — it can only say NO.
    """
    label = "regen_twins leaves a prefixed conforming twin byte-identical and unrefreshed"
    with tempfile.TemporaryDirectory() as tmp:
        dst = _regen_fixture(pathlib.Path(tmp))
        keep = f"{CONFORMING_TWIN}.json"
        was, obj = digest(dst)[keep], node(dst, CONFORMING_TWIN)["objective"]
        # Suffix, NOT equality — the property the case exists to grade must hold going in.
        target_obj = node(dst, "cascade")["objective"]
        distinct = obj.endswith(target_obj) and obj != target_obj
        r = subprocess.run([sys.executable, "-B", str(REGEN), str(dst)],
                           capture_output=True, text=True)
        out = (r.stdout + r.stderr).strip()
        rewritten = digest(dst)[keep] != was
        ok = distinct and not r.returncode and not rewritten \
            and "refreshed 3 unrun twins" in out
    print(f"{'ok  ' if ok else 'FAIL'}  [{'OK':6}] {label}")
    if not ok:
        print(f"        distinct={distinct} rc={r.returncode} rewritten={rewritten}\n"
              f"        {out[:300]}")
    return ok


def regen_twins_leaves_a_conforming_proof_twin_alone() -> bool:
    """THE PROOF LENS'S conformance arm. Skipping is decided per twin, not per lens.

    The refresh case grades a proof twin that IS stale. Without a conforming one beside it, a
    predicate that rewrote proof twins unconditionally regrades a current contract and reports
    the same one refresh.
    """
    label = "regen_twins leaves a conforming PROOF-lens twin byte-identical and unrefreshed"
    with tempfile.TemporaryDirectory() as tmp:
        dst = _regen_fixture(pathlib.Path(tmp))
        keep = f"{CONFORMING_PROOF_TWIN}.json"
        was, obj = digest(dst)[keep], node(dst, CONFORMING_PROOF_TWIN)["objective"]
        target_obj = node(dst, "cascade")["objective"]
        distinct = (obj.startswith(_regen_const("PROOF")) and obj.endswith(target_obj)
                    and obj != target_obj)
        r = subprocess.run([sys.executable, "-B", str(REGEN), str(dst)],
                           capture_output=True, text=True)
        out = (r.stdout + r.stderr).strip()
        rewritten = digest(dst)[keep] != was
        ok = distinct and not r.returncode and not rewritten \
            and "refreshed 3 unrun twins" in out
    print(f"{'ok  ' if ok else 'FAIL'}  [{'OK':6}] {label}")
    if not ok:
        print(f"        distinct={distinct} rc={r.returncode} rewritten={rewritten}\n"
              f"        {out[:300]}")
    return ok


def regen_twins_refreshes_a_stale_falsification_twin_to_the_FALSIFICATION_preamble() -> bool:
    """THE FALSIFICATION DIRECTION. A lens picker collapsed onto PROOF reddens here.

    The twin goes in carrying the PROOF preamble — the other kind's instructions — so the
    preamble read back is the one it did NOT arrive with, and the producer's bytes, not this
    fixture, are what the expectation is derived from. Its sibling case locks the opposite
    collapse.
    """
    label = ("regen_twins refreshes a stale FALSIFICATION twin with the falsification "
             "preamble, never the proof one")
    with tempfile.TemporaryDirectory() as tmp:
        dst = _regen_fixture(pathlib.Path(tmp))
        proof, fals = _regen_const("PROOF"), _regen_const("FALS")
        # The graded drift must exist going in, or the refresh is asserted against nothing.
        was = node(dst, STALE_FALS_TWIN)["objective"]
        primed = was.startswith(proof)
        r = subprocess.run([sys.executable, "-B", str(REGEN), str(dst)],
                           capture_output=True, text=True)
        out = (r.stdout + r.stderr).strip()
        twin, target = node(dst, STALE_FALS_TWIN), node(dst, "cascade")
        obj = twin["objective"]
        ok = (primed and not r.returncode
              and obj.startswith(fals) and not obj.startswith(proof)
              and obj.endswith(target["objective"])
              and twin["acceptance"] == target["acceptance"])
    print(f"{'ok  ' if ok else 'FAIL'}  [{'OK':6}] {label}")
    if not ok:
        print(f"        primed={primed} rc={r.returncode} preamble={obj[:60]!r}\n"
              f"        {out[:300]}")
    return ok


REBINDINGS = {
    "plain rebinding": '\nPROOF = PROOF + " extra"\n',
    "augmented assignment": '\nPROOF += " extra"\n',
    "annotated assignment": '\nPROOF: str = " extra"\n',
    "tuple unpack": '\nPROOF, OTHER = " extra", 1\n',
    "chained assignment": '\nOTHER = PROOF = " extra"\n',
}


def regen_const_refuses_a_twice_bound_literal() -> bool:
    """A second module-level binding makes every prefix assertion above a guess.

    The reader takes the first binding; the emitter runs the last. Nothing else in the suite can
    see that gap, because both sides would still agree on a value neither of them emits.

    Every SPELLING is graded, not the one an author happens to reach for: a reader matching only
    `Assign` reports one binding for `PROOF += x` and returns the pre-append literal.
    """
    label = "_regen_const reads a singly-bound literal and REFUSES a twice-bound one"
    src = NODE.read_text()
    reads = _regen_const("PROOF", src)
    missed, why = [], ""
    for how, tail in REBINDINGS.items():
        try:
            _regen_const("PROOF", src + tail)
            missed.append(f"{how}: accepted")
        except AssertionError as e:
            why = str(e)
            if "binds PROOF 2 times" not in why:
                missed.append(f"{how}: {why}")
    ok = bool(reads) and not missed
    print(f"{'ok  ' if ok else 'FAIL'}  [{'REFUSE':6}] {label}")
    for m in missed:
        print(f"        REBINDING UNSEEN: {m}")
    if not ok:
        print(f"        read={reads[:40]!r}")
    return ok


NESTED_REBINDINGS = {
    "under an if": '\nif True:\n    PROOF += " extra"\n',
    "a loop target": '\nfor PROOF in (" extra",):\n    pass\n',
    "a with target": '\nimport contextlib\n'
                     'with contextlib.nullcontext(" extra") as PROOF:\n    pass\n',
    "a walrus in a test": '\nif (PROOF := " extra"):\n    pass\n',
    "an import-as": '\nimport json as PROOF\n',
    "a def": '\ndef PROOF():\n    pass\n',
    "a class": '\nclass PROOF:\n    pass\n',
    "a global plus its assignment": '\ndef f():\n    global PROOF\n    PROOF = " extra"\n',
    "a comprehension target": '\n_ = [PROOF for PROOF in (" extra",)]\n',
    "an except-as target": '\ntry:\n    pass\nexcept ValueError as PROOF:\n    pass\n',
}


def regen_const_refuses_a_rebinding_below_the_top_level() -> bool:
    """A rebinding ONE BRANCH DEEP is the same drift as a top-level one, and easier to write.

    A reader iterating the module's top-level statements reports ONE binding for a module that
    ends `if True: PROOF += " extra"`, returns the pre-append literal, and every prefix
    assertion above it stays green while the producer emits something else. The nesting is not
    exotic: a feature flag, a platform branch, a lazy import are all one indent deep.

    The COUNT is graded, not the mere refusal: a reader that found the outer binding and
    stopped would still refuse for the sole-shape reason, and that refusal names nothing about
    the second binding. Any count above one is accepted — `global PROOF` plus the assignment it
    licenses is two bindings of one intent, and collapsing them would model scope the reader
    deliberately does not model.
    """
    label = "_regen_const REFUSES a rebinding nested below the top level, naming the count"
    src = NODE.read_text()
    missed = []
    for how, tail in NESTED_REBINDINGS.items():
        try:
            _regen_const("PROOF", src + tail)
            missed.append(f"{how}: accepted")
        except AssertionError as e:
            found = re.search(r"binds PROOF (\d+) times", str(e))
            if not found or int(found.group(1)) < 2:
                missed.append(f"{how}: {e}")
    ok = not missed
    print(f"{'ok  ' if ok else 'FAIL'}  [{'REFUSE':6}] {label}")
    for m in missed:
        print(f"        NESTED REBINDING UNSEEN: {m}")
    return ok


def regen_const_refuses_a_sole_binding_that_is_not_a_plain_constant() -> bool:
    """A sole binding the reader cannot evaluate must FAIL LOUD, naming the shape it found.

    `literal_eval` on a computed value raises a bare ValueError with no mention of the producer
    or the name, which reads as a suite crash rather than a drift report.
    """
    label = "_regen_const REFUSES a sole binding that is not a plain constant assignment"
    shapes = {"AnnAssign": 'PROOF: str = "x"\n', "Assign": 'PROOF = "a" + "b"\n',
              "Assign-tuple": 'PROOF, OTHER = "x", 1\n'}
    missed = []
    for want, src in shapes.items():
        try:
            _regen_const("PROOF", src)
            missed.append(f"{want}: accepted")
        except AssertionError as e:
            if want.split("-")[0] not in str(e) or "PROOF" not in str(e):
                missed.append(f"{want}: message does not name the shape — {e}")
        except Exception as e:  # noqa: BLE001 — a bare ValueError is the defect being graded
            missed.append(f"{want}: raised {type(e).__name__}, not a named AssertionError")
    ok = not missed
    print(f"{'ok  ' if ok else 'FAIL'}  [{'REFUSE':6}] {label}")
    for m in missed:
        print(f"        UNGRADED SHAPE: {m}")
    return ok


def regen_twins_refreshes_a_preamble_drifted_twin_whose_acceptance_matches() -> bool:
    """STALENESS IS TWO PROPERTIES. An acceptance-only compare skips this twin forever.

    Its acceptance already equals its target's, so the only thing wrong with it is the preamble
    — the other kind's instructions — and a run that grades acceptance alone prints success over
    a twin graded by the wrong lens's brief.
    """
    label = "regen_twins refreshes a twin whose acceptance matches but whose preamble drifted"
    with tempfile.TemporaryDirectory() as tmp:
        dst = _regen_fixture(pathlib.Path(tmp))
        proof, fals = _regen_const("PROOF"), _regen_const("FALS")
        was, target = node(dst, DRIFTED_TWIN), node(dst, "PC-B1")
        # Only the preamble may be wrong going in, or a matching acceptance is not what is graded.
        primed = was["objective"].startswith(fals) and was["acceptance"] == target["acceptance"]
        r = subprocess.run([sys.executable, "-B", str(REGEN), str(dst)],
                           capture_output=True, text=True)
        out = (r.stdout + r.stderr).strip()
        obj = node(dst, DRIFTED_TWIN)["objective"]
        ok = (primed and not r.returncode and obj.startswith(proof)
              and obj.endswith(target["objective"]))
    print(f"{'ok  ' if ok else 'FAIL'}  [{'OK':6}] {label}")
    if not ok:
        print(f"        primed={primed} rc={r.returncode} preamble={obj[:60]!r}\n"
              f"        {out[:300]}")
    return ok


def capped_supersede(label, expect, comments=(), twin="PC-CAP-plan-qa-falsification-r2",
                     kind="plan", out_has=None):
    """Supersede PC-CAP onto PC-CAP2 with <twin> refuted; <comments> land on the root first.

    The records are written whole rather than minted through `create`, because the state under
    test — a lens failed at round two — takes a rerun chain `create` cannot reach in one step, and
    the gate reads only what is on disk.
    """
    with tempfile.TemporaryDirectory() as tmp:
        dst = pathlib.Path(tmp) / "c"
        build_fixture(dst)
        extra = [_rec(id="PC-CAP", parent="PC", kind=kind, structural_type="segment"),
                 _rec(id="PC-CAP2", parent="PC", kind=kind, structural_type="segment"),
                 _rec(id=twin, kind="qa-falsification", target_id="PC-CAP", qa_phase="plan",
                      parent="PC", status="failed",
                      outcome={"verdict": "refuted", "ts": "2026-09-17"})]
        for r in extra:
            (dst / f"{r['id']}.json").write_text(json.dumps(r, indent=2) + "\n")
        for author, body in comments:
            rc, out = run(dst, "comment", "--id", "PC", "--author", author, "--body", body,
                          "--ts", "2026-09-17")
            if rc:
                print(f"FAIL  [setup ] {label} — comment refused: {out.strip()[:160]}")
                return False
        was = digest(dst)
        rc, out = run(dst, "supersede", "--id", "PC-CAP", "--onto", "PC-CAP2")
        got = "REFUSE" if rc else "OK"
        ok = got == expect and (out_has is None or out_has in out)
        if ok and expect == "REFUSE":
            ok = digest(dst) == was
        if ok and expect == "OK":
            ok = node(dst, "PC-CAP").get("superseded_by") == "PC-CAP2"
        print(f"{'ok  ' if ok else 'FAIL'}  [{expect:6}] {label}")
        if not ok:
            print("        " + out.strip().replace("\n", "\n        ")[:300])
        return ok


def _json_file(payload):
    """A durable JSON file for a `--values-json` case. Not deleted: the case names it by path and
    the runner reads it after this returns, so a context-managed temp would be gone by then."""
    fh = tempfile.NamedTemporaryFile("w", suffix=".json", delete=False, encoding="utf-8")
    json.dump(payload, fh)
    fh.close()
    return pathlib.Path(fh.name)


R = [
    # --- `rerun`: a refuted twin is terminal, so every dependent is stranded until it is
    # moved onto the replacement. The move is the step a human forgets. ---
    case("rerun re-points EVERY dependent, not only the seal", "OK",
         "rerun", "--id", "PC-plan-qa-falsification",
         pre=[("block", "--id", "PC-P0", "--on", "PC-plan-qa-falsification"), REFUTE],
         out_has="REPOINTED PC-SEAL",
         after=lambda d: node(d, "PC-SEAL")["blocked_by"] == ["PC-plan-qa-proof", R2]
         and node(d, "PC-P0")["blocked_by"] == [R2]),
    # A COMPLETE dependent already waited; its edge is history. Repointing it onto a pending round
    # makes it read as complete over an ungraded blocker — a breach that never happened.
    case("rerun leaves a COMPLETE dependent's blocker edge untouched", "OK",
         "rerun", "--id", "PC-plan-qa-falsification",
         pre=[("block", "--id", "PC-P0", "--on", "PC-plan-qa-falsification"),
              ("set", "--id", "PC-P0", "--field", "status", "--value", "in_progress"),
              ("set", "--id", "PC-P0", "--field", "status", "--value", "complete"), REFUTE],
         out_lacks="REPOINTED PC-P0",
         after=lambda d: "PC-plan-qa-falsification" in node(d, "PC-P0")["blocked_by"]
         and R2 not in node(d, "PC-P0")["blocked_by"]
         and node(d, "PC-SEAL")["blocked_by"] == ["PC-plan-qa-proof", R2]),
    case("the replacement carries target, lens, kind, phase and parent", "OK",
         "rerun", "--id", "PC-plan-qa-falsification", pre=[REFUTE],
         after=lambda d: [node(d, R2)[k] for k in
                          ("kind", "target_id", "qa_phase", "parent", "cascade")]
         == [FIXTURE["PC-plan-qa-falsification"][k] for k in
             ("kind", "target_id", "qa_phase", "parent", "cascade")]),
    # THE BRIEF IS THE INSTRUMENT, and the round-1 repair is what moved the plan out from under
    # it. The target's contract is CHANGED between the refutation and the rerun, so a
    # replacement that copies its predecessor forward carries neither new string and an
    # implementation regenerating only one of the two fields fails on the other. Both new values
    # differ from the fixture default as well, so the fixture's own priming cannot satisfy this.
    case("the replacement's brief is REGENERATED from the target's CURRENT record", "OK",
         "rerun", "--id", "PC-plan-qa-falsification",
         pre=[REFUTE,
              ("set", "--id", "PC", "--field", "objective", "--value", REPAIRED_OBJ),
              ("replace", "--id", "PC", "--field", "acceptance", "--value", REPAIRED_ACC)],
         after=lambda d: (node(d, R2)["acceptance"] == [REPAIRED_ACC]
                          and node(d, R2)["objective"]
                          == f"{_regen_const('FALS')} TARGET OBJECTIVE: {REPAIRED_OBJ}"
                          # The superseded round keeps its own brief: the replacement is
                          # derived, never a rewrite of the record that was refuted.
                          and node(d, "PC-plan-qa-falsification")["acceptance"]
                          == FIXTURE["PC-plan-qa-falsification"]["acceptance"])),
    # A lens refutes a record by naming a residual its `unknowns` does not carry, or a seam its
    # `seams` names wrongly. While these were create-only that obligation could be recorded and
    # never discharged — thirty-four stood open across one cascade against exactly these fields.
    case("unknowns is REPLACEABLE, so a refuted residual can be discharged", "OK",
         "replace", "--id", "PC-B1", "--field", "unknowns",
         "--value", "the pdfium page-count ceiling is unmeasured above 10k pages",
         after=lambda d: node(d, "PC-B1")["unknowns"]
         == ["the pdfium page-count ceiling is unmeasured above 10k pages"]),
    # `--values-json` carries each element whole, so the eaten-piece guard has nothing to measure
    # and must not fire. It did: a 54-path scope the checker itself demanded was refused with
    # "handed 0 comma piece(s), 54 usable", which is the guard comparing against a split that
    # never ran.
    case("a PATH_SHAPED field accepts --values-json without the split guard firing", "OK",
         "replace", "--id", "PC-B1", "--field", "paths",
         "--values-json", str(_json_file(["crates/a/src/lib.rs", "crates/b/src/lib.rs"])),
         after=lambda d: node(d, "PC-B1")["paths"]
         == ["crates/a/src/lib.rs", "crates/b/src/lib.rs"]),
    # A seam is an OBJECT carrying three refs. Writing it as a string produces a record the
    # validator rejects, so the string route must refuse rather than report OK.
    case("seams is REPLACEABLE through --values-json, as objects", "OK",
         "replace", "--id", "PC-B1", "--field", "seams",
         "--values-json", str(_json_file([{"producer_ref": "a.rs:1", "consumer_ref": "b.rs:2",
                                           "wire_ref": "c.rs:3"}])),
         after=lambda d: node(d, "PC-B1")["seams"]
         == [{"producer_ref": "a.rs:1", "consumer_ref": "b.rs:2", "wire_ref": "c.rs:3"}]),
    case("seams through --value is REFUSED, naming the route that works", "REFUSE",
         "replace", "--id", "PC-B1", "--field", "seams", "--value", "hylla-doc/pdfium",
         out_has="needs --values-json"),
    case("a seam missing a ref is REFUSED, not written", "REFUSE",
         "replace", "--id", "PC-B1", "--field", "seams",
         "--values-json", str(_json_file([{"producer_ref": "a.rs:1"}])),
         out_has="missing consumer_ref, wire_ref"),
    # A twin whose target is not in the directory cannot have a brief DERIVED, and carrying the
    # superseded one forward is the defect this seam exists to close — so the refusal is the
    # only remaining answer, and it writes nothing on its way out.
    case("a rerun whose target is no record in the directory is REFUSED", "REFUSE",
         "rerun", "--id", "PCX-plan-qa-proof", unchanged=True, out_has="is no record in",
         pre=[("create", "--id", "PCX-plan-qa-proof", "--cascade", "fx", "--structural-type",
               "droplet", "--kind", "qa-proof", "--title", "t", "--objective", "o",
               "--target-id", "PC-GHOST", "--qa-phase", "plan"),
              ("outcome", "--id", "PCX-plan-qa-proof", "--verdict", "refuted",
               "--status", "failed", "--ts", "2026-08-30")]),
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
    # THE CAP IS MECHANICAL. Advisory lost: a quarter of the chains ran past two rounds and the
    # longest reached twelve. POSITIVE CONTROL first — a bare refusal that blocked every rerun
    # would satisfy the ceiling case below while wedging every cascade that legitimately needs
    # its second round.
    case("the SECOND round still mints — the cap refuses the third, not every rerun", "OK",
         "rerun", "--id", "PC-plan-qa-falsification", pre=[REFUTE],
         after=lambda d: (d / f"{R2}.json").exists()),
    case("a THIRD round is REFUSED", "REFUSE",
         "rerun", "--id", R2, unchanged=True,
         pre=[mint_round(R2), ("outcome", "--id", R2, "--verdict", "refuted",
                               "--status", "failed", "--ts", "2026-08-30")],
         out_has="refusing to mint PC-plan-qa-falsification-r3"),
    # A BARE REFUSAL REPRODUCES THE WEDGE SOMEWHERE NEW. The operator is stuck unless the
    # message names what to do instead, so the DL-292 exit is part of the behaviour.
    case("the cap refusal names the DL-292 audit-then-supersede exit", "REFUSE",
         "rerun", "--id", R2,
         pre=[mint_round(R2), ("outcome", "--id", R2, "--verdict", "refuted",
                               "--status", "failed", "--ts", "2026-08-30")],
         out_has="DL-292", out_lacks="Traceback"),
    # THE CAP IS PLAN-QA's. DL-237 and DL-292 rule on plan rounds only, so a ceiling reaching
    # build-QA extends a ruling to a phase it never covered. Without this case the narrowing is
    # indistinguishable from its own absence and a re-widened predicate ships silently.
    case("a BUILD-QA lens is NOT capped — its third round still mints", "OK",
         "rerun", "--id", "PC-B1-build-qa-proof-r2",
         pre=[("create", "--id", "PC-B1-build-qa-proof", "--cascade", "fx",
               "--structural-type", "droplet", "--kind", "qa-proof", "--title", "t",
               "--objective", "o", "--target-id", "PC-B1", "--qa-phase", "build"),
              ("create", "--id", "PC-B1-build-qa-proof-r2", "--cascade", "fx",
               "--structural-type", "droplet", "--kind", "qa-proof", "--title", "t",
               "--objective", "o", "--target-id", "PC-B1", "--qa-phase", "build"),
              ("outcome", "--id", "PC-B1-build-qa-proof-r2", "--verdict", "refuted",
               "--status", "failed", "--ts", "2026-08-30")],
         after=lambda d: (d / "PC-B1-build-qa-proof-r3.json").exists()),
    # THE SUFFIX IS SCANNED, NEVER ASSUMED — and the cap is decided by the SCAN, not by the id
    # the caller typed. Naming round 1 while -r2 is on disk still asks for a third round; a
    # ceiling read off the named id would mint one here.
    case("naming an OLDER round is still capped by the scanned max", "REFUSE",
         "rerun", "--id", "PC-plan-qa-falsification", unchanged=True,
         pre=[mint_round(R2), REFUTE],
         out_has="-r3"),
    # A NON-TERMINAL twin is still refused: it can be amended in place, so replacing it would
    # discard a round nobody has finished grading.
    case("rerun of a twin that is still pending is REFUSED", "REFUSE",
         "rerun", "--id", "PC-plan-qa-falsification",
         out_has="amended in place"),
    # A `complete` twin is admitted BECAUSE it is terminal. This is the SPLIT VERDICT case: its
    # sibling refuted, the plan was repaired, and its pass is over bytes that no longer exist —
    # while `set --field status` cannot touch it, so "amend in place" is not a repair anyone can
    # perform. Refusing here left the cascade wedged with no sanctioned move.
    case("rerun of a COMPLETE twin is allowed — terminal cannot be amended in place", "OK",
         "rerun", "--id", "PC-plan-qa-proof",
         pre=[("set", "--id", "PC-plan-qa-proof", "--field", "status", "--value", "in_progress"),
              ("outcome", "--id", "PC-plan-qa-proof", "--verdict", "supported",
               "--status", "complete", "--ts", "2026-09-09")],
         after=lambda d: node(d, "PC-plan-qa-proof")["status"] == "complete"
         and (d / "PC-plan-qa-proof-r2.json").exists()),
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

    # --- A blank comma PIECE is an eaten value one level down, invisible at element
    # granularity because the element it sits in is non-blank. Every shape refuses, the
    # trailing one included — an unset LAST variable is the commonest
    # spelling of the accident, so exempting it would exempt the case worth guarding.
    # The cases RANGE over PATH_SHAPED because the acceptance names a set: a member left
    # unoracled takes the whole set's coverage on trust. ---
    *path_shaped_piece_cases(),
    # The spellings above are a SAMPLE. These range over the grammar itself, and over every
    # verb production lets write the field, so a spelling nobody has written yet, and a
    # second verb, are covered before either exists.
    *piece_grammar_cases(),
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
    # PC-B2 rather than PC-P0: the subject here is WRITE-ONCE, and PC-P0 has a live dependent,
    # so terminally failing it is refused before the second write can be attempted. Using a
    # node nothing waits on keeps the assertion about the property it names.
    case("outcome is written once", "REFUSE",
         "outcome", "--id", "PC-B2", "--verdict", "supported", "--status", "failed",
         "--ts", "2026-08-09", "--evidence", "x",
         pre=("outcome", "--id", "PC-B2", "--verdict", "first",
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
    # --- `sizing` is the contract a builder reads, so a REPLAN must be able to rewrite it. The
    # default must stay append-only: QA erasing the disagreement erases the signal DL-152 exists
    # for. These two cases are each other's control — same verb, opposite effect on `sizing`. ---
    case("without --canonical, `sizing` is left alone", "OK",
         "sizing", "--id", "PC-B1", "--prod-symbols", "4", "--prod-loc", "44",
         "--test-loc", "88", "--prod-files", "2", "--by", "build-qa",
         "--why", "re-derived from the diff", "--ts", "2026-09-09",
         after=lambda d: node(d, "PC-B1")["sizing"]["prod_symbols"] == 0
         and node(d, "PC-B1")["sizing_rederived"][-1]["derived"]["prod_symbols"] == 4),
    case("--canonical rewrites `sizing` AND still appends the entry", "OK",
         "sizing", "--id", "PC-B1", "--prod-symbols", "5", "--prod-loc", "150",
         "--test-loc", "350", "--prod-files", "1", "--by", "planner-astra", "--canonical",
         "--why", "replan re-authored the contract", "--ts", "2026-09-09",
         after=lambda d: node(d, "PC-B1")["sizing"]
         == {"prod_symbols": 5, "prod_loc": 150, "test_loc": 350, "prod_files": 1}
         and node(d, "PC-B1")["sizing_rederived"][-1]["by"] == "planner-astra"),

    # --- `structural_type` REPAIR. Same shape as `kind`: create-only because a wrong value
    # corrupts the tree, repairable only towards what the TREE already shows. A supersede left
    # `SB-A-v2` typed `droplet` while holding 33 adopted children, and §4.1 makes a droplet
    # atomic — the record asserted something the tree contradicted, with no way to fix it. ---
    case("a droplet holding children REFUSES staying a droplet's shape", "REFUSE",
         "set", "--id", "PC-B1", "--field", "structural_type", "--value", "droplet",
         pre=[("set", "--id", "PC-B1", "--field", "structural_type", "--value", "segment"),
              ("create", "--id", "PC-KID", "--cascade", "fx", "--parent", "PC-B1",
               "--structural-type", "droplet", "--kind", "build", "--title", "kid",
               "--objective", "a child", "--acceptance", "placeholder")],
         out_has="must have zero children"),
    # THE TREE IS THE AUTHORITY, not the caller — the child count is read from real records.
    case("a childless droplet may widen to a segment", "OK",
         "set", "--id", "PC-B1", "--field", "structural_type", "--value", "segment",
         after=lambda d: node(d, "PC-B1")["structural_type"] == "segment"),
    case("a cascade root's structural_type REFUSES repair in place", "REFUSE",
         "set", "--id", "PC", "--field", "structural_type", "--value", "segment",
         out_has="not repairable in place"),

    # --- SUPERSEDE ADOPTS THE CHILDREN. Re-pointing only `blocked_by` leaves the successor an
    # EMPTY JOIN — `require_children_complete` with nothing naming it as parent — so it completes
    # vacuously and releases everything behind it. Three lenses refuted three superseded plans on
    # exactly this, independently, the first time the verb ran at scale. ---
    case("supersede moves the predecessor's CHILDREN to the successor", "OK",
         "supersede", "--id", "PC-B1", "--onto", "PC-B2",
         pre=[("create", "--id", "PC-CHILD", "--cascade", "fx", "--parent", "PC-B1",
               "--structural-type", "droplet", "--kind", "build", "--title", "a child",
               "--objective", "child of the node being superseded",
               "--acceptance", "placeholder")],
         out_has="ADOPTED PC-CHILD",
         after=lambda d: node(d, "PC-CHILD")["parent"] == "PC-B2"),
    # A REVISION USUALLY DEPENDS ON WHAT IT REPLACES, so repointing that edge blindly writes
    # `X blocked_by X` — a node that can never start, inside a cycle no reader spots. One sequence
    # left twenty such self-edges and stalled the topological order at a handful of nodes.
    case("supersede does not leave the successor blocked by itself", "OK",
         "supersede", "--id", "PC-B1", "--onto", "PC-B2",
         pre=[("block", "--id", "PC-B2", "--on", "PC-B1")],
         after=lambda d: "PC-B2" not in (node(d, "PC-B2").get("blocked_by") or [])),
    # AND IT MUST SAY SO. The suppression was correct while the message still announced a REPOINT,
    # so an auditor reading the output recorded an edge the bytes do not carry — a silent write
    # inverted, and just as wrong.
    case("supersede reports the successor's edge as DROPPED, not repointed", "OK",
         "supersede", "--id", "PC-B1", "--onto", "PC-B2",
         pre=[("block", "--id", "PC-B2", "--on", "PC-B1")],
         out_has="DROPPED PC-B2",
         out_lacks="REPOINTED PC-B2"),

    # A TWIN'S EDGE TO ITS OWN TARGET IS THE BINDING THAT MAKES IT GRADE THAT NODE, not an ordering
    # edge. Repointing it leaves the twin waiting on a record it does not grade, its target ungraded,
    # and — measured on a real supersede — a three-node cycle that took 39 nodes out of the order.
    # The target is CREATED here rather than taken from the fixture, because `create` is what mints
    # the twins whose binding this case is about.
    case("supersede leaves a QA twin bound to the target it grades", "OK",
         "supersede", "--id", "PC-SUP", "--onto", "PC-B2",
         pre=[("create", "--id", "PC-SUP", "--cascade", "fx", "--parent", "PC",
               "--structural-type", "droplet", "--kind", "build", "--title", "supersede target",
               "--objective", "a droplet whose twins must stay bound when it is superseded",
               "--acceptance", "placeholder")],
         after=lambda d: node(d, "PC-SUP-build-qa-proof")["blocked_by"] == ["PC-SUP"]
         and node(d, "PC-SUP-build-qa-falsification")["blocked_by"] == ["PC-SUP"]),

    # A COMPLETE NODE'S BLOCKER EDGE IS HISTORY. Repointing it asserts the node completed behind a
    # record that did not exist then — and against a `pending` successor that reads as a DL-212
    # breach the checker reports. Measured: five droplets showed a barrier violation that never
    # happened, and an orchestrator and a proof lens both believed the tree over the timestamps.
    case("supersede does not rewrite a COMPLETE node's blocker history", "OK",
         "supersede", "--id", "PC-B1", "--onto", "PC-B2",
         # PC-B1 already waits on PC-P0 in the fixture, so that edge goes first: the reverse edge
         # this case needs would otherwise close a loop, which `block` refuses.
         pre=[("unblock", "--id", "PC-B1", "--on", "PC-P0"),
              ("block", "--id", "PC-P0", "--on", "PC-B1"),
              ("set", "--id", "PC-P0", "--field", "status", "--value", "in_progress"),
              ("outcome", "--id", "PC-P0", "--verdict", "supported", "--status", "complete",
               "--ts", "2026-09-10", "--evidence", "completed behind the original blocker")],
         after=lambda d: "PC-B1" in node(d, "PC-P0")["blocked_by"]
         and "PC-B2" not in node(d, "PC-P0")["blocked_by"]),

    # The successor must not adopt ITSELF if it happened to be a child of the predecessor.
    case("supersede does not make the successor its own parent", "OK",
         "supersede", "--id", "PC-B1", "--onto", "PC-B2",
         pre=[("set", "--id", "PC-B2", "--field", "parent", "--value", "PC-B1")],
         after=lambda d: node(d, "PC-B2")["parent"] != "PC-B2"),

    # --- THE CAP FIRES AN AUDIT BEFORE ANY SUCCESSOR (DL-292, DL-338). Superseding a capped
    # planner straight onto a fresh lens pair restarts the circle under a new id. ---
    capped_supersede("a planner refuted at round 2 REFUSES supersede with no audit on the root",
                     "REFUSE", out_has="ROOT-CAUSE AUDIT"),
    capped_supersede("a cas_audit comment on the root naming the planner admits the supersede",
                     "OK", comments=[("cas_audit", "Root cause for PC-CAP: brief drift. "
                                      "Recommend supersede with a repaired contract.")]),
    capped_supersede("an audit naming only a LONGER sibling id does not clear the planner",
                     "REFUSE", comments=[("cas_audit", "Root cause for PC-CAP2 only.")],
                     out_has="ROOT-CAUSE AUDIT"),
    capped_supersede("a comment naming the planner by any author but cas_audit does not clear it",
                     "REFUSE", comments=[("orchestrator", "PC-CAP audited, supersede it.")],
                     out_has="ROOT-CAUSE AUDIT"),
    capped_supersede("a seal refuted at round 2 is gated the same way", "REFUSE", kind="seal",
                     out_has="ROOT-CAUSE AUDIT"),
    # CONTROLS: the gate is the cap's, so round one and non-planner kinds pass untouched.
    capped_supersede("a planner refuted only at round 1 supersedes without an audit", "OK",
                     twin="PC-CAP-plan-qa-falsification"),
    capped_supersede("a build droplet with a failed round-2 lens is not audit-gated", "OK",
                     kind="build"),

    # --- A BLOCKER LOOP IS REFUSED AT THE WRITE. A node on one can never start, and the checker
    # only reports it after the record already holds the edge. ---
    case("a block that closes a two-node cycle is REFUSED and the tree is byte-identical",
         "REFUSE", "block", "--id", "PC", "--on", "PC-plan-qa-proof",
         out_has="closes a CYCLE: PC -> PC-plan-qa-proof -> PC", unchanged=True),
    case("a block that closes a longer cycle names the whole loop", "REFUSE",
         "block", "--id", "PC-P0", "--on", "PC-B2",
         pre=[("block", "--id", "PC-B2", "--on", "PC-B1")],
         out_has="closes a CYCLE: PC-P0 -> PC-B2 -> PC-B1 -> PC-P0", unchanged=True),
    case("the same edge with no path back is accepted — the control", "OK",
         "block", "--id", "PC-P0", "--on", "PC-B2",
         after=lambda d: node(d, "PC-P0")["blocked_by"] == ["PC-B2"]),

    # --- `kind` REPAIR. Opened deliberately after a batch of twins was minted through the wrong
    # tool and landed as `build`; `kind` is not otherwise settable because a wrong value corrupts
    # the SHAPE of the tree. The verb is therefore narrower than the field: a record may only move
    # TOWARDS what its own id already claims. ---
    # The broken state is minted through `create`, NOT through `set` — the guard refuses to put a
    # lens id into `build`, so the verb cannot even produce the fault it repairs. That is the
    # correct asymmetry and it is why the real records came from a mis-chosen mint tool.
    case("a lens id minted as `build` may be repaired to the kind its id names", "OK",
         "set", "--id", "PC-X-plan-qa-proof", "--field", "kind", "--value", "qa-proof",
         pre=[("create", "--id", "PC-X-plan-qa-proof", "--cascade", "fx", "--structural-type",
               "droplet", "--kind", "build", "--title", "mis-minted twin",
               "--objective", "minted through the wrong tool", "--acceptance", "placeholder")],
         after=lambda d: node(d, "PC-X-plan-qa-proof")["kind"] == "qa-proof"),
    # THE ID IS THE AUTHORITY. Repairing a proof id INTO a falsification kind would produce a twin
    # every pairing rule reads one way and the id reads the other.
    case("a proof id REFUSES the falsification kind", "REFUSE",
         "set", "--id", "PC-plan-qa-proof", "--field", "kind", "--value", "qa-falsification",
         out_has="id is the authority"),
    case("a non-lens id REFUSES a lens kind", "REFUSE",
         "set", "--id", "PC-B1", "--field", "kind", "--value", "qa-proof",
         out_has="does not name a lens"),
    # A GRADED node keeps the kind it was graded as: re-kinding would reinterpret a recorded
    # verdict as a verdict about something else.
    case("a node carrying a verdict REFUSES a kind repair", "REFUSE",
         "set", "--id", "PC-B1", "--field", "kind", "--value", "probe",
         pre=[("outcome", "--id", "PC-B1", "--verdict", "abandoned", "--status", "failed",
               "--ts", "2026-09-09")],
         out_has="keeps the kind it was graded as"),
    # The seal is the barrier every builder is ordered behind; changing what it IS mid-flight is
    # the one edit no reader could detect.
    case("a seal REFUSES a kind repair in place", "REFUSE",
         "set", "--id", "PC-SEAL", "--field", "kind", "--value", "plan",
         out_has="not repairable in place"),
    case("repairing kind to what it already is REFUSES", "REFUSE",
         "set", "--id", "PC-B1", "--field", "kind", "--value", "build",
         out_has="nothing to repair"),

    # --- `retwin` fills a twin's DERIVED identity. It takes no values: target_id, qa_phase, lens
    # and parent all follow from the id and the target, so there is nothing to supply wrongly. ---
    case("retwin fills the derived identity a mis-minted twin lacks", "OK",
         "retwin", "--id", "PC-Y-plan-qa-falsification",
         # The target is a `probe` SO THAT NO TWIN IS AUTO-MINTED FOR IT: `create` on a `plan` or
         # `build` node now mints both lenses itself, and the mis-minted twin this case exists to
         # repair could not then be created at all — `create` refuses a duplicate id.
         pre=[("create", "--id", "PC-Y", "--cascade", "fx", "--parent", "PC",
               "--structural-type", "droplet", "--kind", "probe", "--title", "the target",
               "--objective", "a target the twin can point at", "--acceptance", "placeholder"),
              ("create", "--id", "PC-Y-plan-qa-falsification", "--cascade", "fx",
               "--structural-type", "droplet", "--kind", "build", "--title", "mis-minted",
               "--objective", "minted through the wrong tool", "--acceptance", "placeholder"),
              ("set", "--id", "PC-Y-plan-qa-falsification", "--field", "kind",
               "--value", "qa-falsification")],
         after=lambda d: node(d, "PC-Y-plan-qa-falsification")["target_id"] == "PC-Y"
         and node(d, "PC-Y-plan-qa-falsification")["qa_phase"] == "plan"
         and node(d, "PC-Y-plan-qa-falsification")["lens"] == "falsification"),
    # --- AUTO-MINT. A node and its lenses are created by one call or by none. The obligation used
    # to depend on someone remembering to run the sweeper, so a planner's children sat lensless and
    # a seal minted before the sweep did not block on twins that did not yet exist. ---
    case("create mints both lenses for a plan node, with derived identity", "OK",
         "create", "--id", "PC-AM", "--cascade", "fx", "--parent", "PC",
         "--structural-type", "segment", "--kind", "plan", "--title", "auto-mint target",
         "--objective", "a planner node whose lenses must exist the moment it does",
         "--acceptance", "placeholder",
         after=lambda d: all(
             node(d, f"PC-AM-plan-qa-{lens}")["target_id"] == "PC-AM"
             and node(d, f"PC-AM-plan-qa-{lens}")["qa_phase"] == "plan"
             and node(d, f"PC-AM-plan-qa-{lens}")["lens"] == lens
             # A twin is its target's SIBLING, so it carries the TARGET'S parent.
             and node(d, f"PC-AM-plan-qa-{lens}")["parent"] == "PC"
             # A PLAN twin takes NO edge to its target: the seal blocks on every plan twin, so
             # ordering one behind its target closes a cycle through the barrier.
             and node(d, f"PC-AM-plan-qa-{lens}")["blocked_by"] == []
             for lens in ("proof", "falsification"))),
    # --- DESCENT GATE. A planner's sub-planner RECORDS are its graded decomposition; what waits for
    # the grade is a sub-planner gaining children. ---
    case("a sub-planner under an UNGRADED parent refuses children", "REFUSE",
         "create", "--id", "PC-SUBKID", "--cascade", "fx", "--parent", "PC-SUB",
         "--structural-type", "droplet", "--kind", "build", "--title", "grandchild",
         "--objective", "a child of a sub-planner whose parent is ungraded",
         "--acceptance", "placeholder",
         pre=[("create", "--id", "PC-SUB", "--cascade", "fx", "--parent", "PC",
               "--structural-type", "segment", "--kind", "plan", "--title", "sub-planner",
               "--objective", "a sub-planner minted before its parent's grade",
               "--acceptance", "placeholder")],
         out_has="MAY NOT DECOMPOSE", out_lacks="Traceback"),
    case("a sub-planner under a GREEN parent may decompose", "OK",
         "create", "--id", "PC-SUBKID", "--cascade", "fx", "--parent", "PC-SUB",
         "--structural-type", "droplet", "--kind", "build", "--title", "grandchild",
         "--objective", "a child of a sub-planner whose parent passed plan-QA",
         "--acceptance", "placeholder",
         pre=[("create", "--id", "PC-SUB", "--cascade", "fx", "--parent", "PC",
               "--structural-type", "segment", "--kind", "plan", "--title", "sub-planner",
               "--objective", "a sub-planner minted before its parent's grade",
               "--acceptance", "placeholder"),
              ("set", "--id", "PC-plan-qa-proof", "--field", "status", "--value", "in_progress"),
              ("outcome", "--id", "PC-plan-qa-proof", "--verdict", "supported",
               "--status", "complete", "--ts", "2026-09-14"),
              ("set", "--id", "PC-plan-qa-falsification", "--field", "status",
               "--value", "in_progress"),
              ("outcome", "--id", "PC-plan-qa-falsification", "--verdict", "supported",
               "--status", "complete", "--ts", "2026-09-14")],
         after=lambda d: node(d, "PC-SUBKID")["parent"] == "PC-SUB"),
    # The BUILD phase orders the pair, because the falsification lens executes mutations against the
    # same tree the proof lens observes.
    case("create blocks a build node's pair on the target only, unordered between themselves", "OK",
         "create", "--id", "PC-AB", "--cascade", "fx", "--parent", "PC",
         "--structural-type", "droplet", "--kind", "build", "--title", "auto-mint build target",
         "--objective", "a build droplet whose lenses must exist the moment it does",
         "--acceptance", "placeholder",
         after=lambda d: node(d, "PC-AB-build-qa-proof")["blocked_by"] == ["PC-AB"]
         and node(d, "PC-AB-build-qa-falsification")["blocked_by"] == ["PC-AB"]),
    # A LENS GETS NO LENS. Without the kind cut this recurses until the ids stop being legal.
    case("create mints no twin for a QA node", "OK",
         "create", "--id", "PC-B2-build-qa-proof", "--cascade", "fx",
         "--structural-type", "droplet", "--kind", "qa-proof", "--target-id", "PC-B2",
         "--qa-phase", "build", "--title", "a lens", "--objective", "grades PC-B2",
         "--acceptance", "placeholder",
         after=lambda d: not (d / "PC-B2-build-qa-proof-build-qa-proof.json").exists()),

    # --- `amend` swaps an EXACT substring, so a citation is corrected without retyping the field.
    # Retyping is where a restatement silently replaces a correct rule. ---
    case("amend swaps an exact substring in a scalar field", "OK",
         "amend", "--id", "PC-B1", "--field", "objective",
         "--from", "synthesized", "--to", "SYNTHESIZED",
         after=lambda d: "SYNTHESIZED" in node(d, "PC-B1")["objective"]),
    # ABSENT `--from` means the repair was written against a reading the record does not carry.
    # Forcing it through would write text nobody derived.
    case("amend REFUSES text the record does not carry", "REFUSE",
         "amend", "--id", "PC-B1", "--field", "objective",
         "--from", "a string this fixture never contains", "--to", "x",
         out_has="does not contain the --from text"),
    # ALREADY PRESENT means the repair landed; re-applying could corrupt an overlapping span.
    case("amend REFUSES a repair that already landed", "REFUSE",
         "amend", "--id", "PC-B1", "--field", "objective",
         "--from", "synthesized", "--to", "suite",
         out_has="already carries the replacement"),
    # A LIST WITHOUT --index would swap across every element at once, which is a repair nobody
    # inspected — the exact carelessness this verb exists to replace.
    case("amend REFUSES a list field with no --index", "REFUSE",
         "amend", "--id", "PC-B1", "--field", "acceptance", "--from", "e", "--to", "E",
         out_has="name the element with --index"),
    # A field outside the text set is refused rather than silently coerced.
    case("amend REFUSES a field it does not govern", "REFUSE",
         "amend", "--id", "PC-B1", "--field", "status", "--from", "pending", "--to", "complete",
         out_has="not amendable as text"),

    # A twin pointing at nothing grades nothing, so a target with no record refuses.
    case("retwin REFUSES when the derived target has no record", "REFUSE",
         "retwin", "--id", "PC-NOSUCH-plan-qa-proof",
         pre=[("create", "--id", "PC-NOSUCH-plan-qa-proof", "--cascade", "fx",
               "--structural-type", "droplet", "--kind", "build", "--title", "orphan twin",
               "--objective", "points at nothing", "--acceptance", "placeholder"),
              ("set", "--id", "PC-NOSUCH-plan-qa-proof", "--field", "kind",
               "--value", "qa-proof")],
         out_has="grades nothing"),
    # A STORED value that disagrees with the id is a different fault from a missing one, and
    # silently overwriting it would erase whichever of the two was right.
    case("retwin REFUSES a stored value that disagrees with the id", "REFUSE",
         "retwin", "--id", "PC-plan-qa-proof",
         pre=[("set", "--id", "PC-plan-qa-proof", "--field", "parent", "--value", "PC-B1")],
         out_has="DISAGREE"),
    case("retwin REFUSES a node that is not a lens", "REFUSE",
         "retwin", "--id", "PC-B1", out_has="not a QA lens"),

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

    # --- the context_block key set is FORMAT.md's, not a subset of it. A narrower set REFUSES
    # anchor_text by name and leaves the record untouched, so nothing is lost quietly — what is
    # lost is the write path: a record needing anchor_text had to be hand-written outside it, and
    # a rewrite of a set containing one is unperformable. anchor_text is the strongest anchor a
    # block has, the only one compared against real bytes. ---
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
    # no other verb can reach. ---
    case("a twin parented at its target is re-parented onto the target's parent", "OK",
         "set", "--id", "PC-B1-build-qa-proof", "--field", "parent", "--value", "PC",
         pre=("create", "--id", "PC-B1-build-qa-proof", "--cascade", "fx",
              "--structural-type", "droplet", "--kind", "qa-proof", "--title", "t",
              "--objective", "o", "--target-id", "PC-B1", "--qa-phase", "build",
              "--parent", "PC-B1"),
         after=lambda d: node(d, "PC-B1-build-qa-proof")["parent"] == "PC"),
    # ABSENCE MUST BE EXPRESSIBLE: a cascade root, and a twin whose target IS the root, both
    # legitimately carry no parent, so a repair path that cannot write none cannot reach them.
    # Any node exercises the spelling; this one is an ordinary build fixture.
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
    # THE CASE A SELF-CHECK CANNOT SEE. Every record names a parent that exists and is not
    # itself, so each passes inspection alone while the ring hangs off no root. The claim is
    # ANY depth, so the depths are ranged over rather than picked.
    *cycle_cases(),
    # The minted chains above are a SAMPLE, and every sample has a deepest member. The
    # universal is read off production instead, with one very deep executed pair beside it.
    ancestry_walk_carries_no_bound(),
    deep_cycle_is_refused_and_a_deep_chain_is_not(),
    # A guard refusing EVERY re-parent satisfies every refusal above, however many stand
    # there, so the ordinary move up the tree is asserted beside them as the control.
    case("re-parenting onto a real sibling is accepted", "OK",
         "set", "--id", "PC-B2", "--field", "parent", "--value", "PC-B1",
         after=lambda d: node(d, "PC-B2")["parent"] == "PC-B1"),

    # --- THE CONTRACT WAS NARROWED, NOT OPENED. The fields below stay create-only. ---
    case("seams is still not settable", "REFUSE",
         "set", "--id", "PC-B1", "--field", "seams", "--value", "[]",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),
    case("unknowns is still not settable", "REFUSE",
         "set", "--id", "PC-B1", "--field", "unknowns", "--value", "[]",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),
    case("sizing is still not settable — it has an append-beside verb", "REFUSE",
         "set", "--id", "PC-B1", "--field", "sizing", "--value", "{}",
         after=lambda d: (d / "PC-B1.json").read_text() == pristine_text("PC-B1")),
    # The cases above are a SAMPLE of the closed side. The set itself is pinned and the
    # closed side is derived from a real record's keys, so a create-only field added later,
    # and the opening of an existing one, are both graded without being listed.
    the_contract_was_narrowed_not_opened(),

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
    only_node_py_writes_a_record(),
    suite_total_literals_stay_out_of_this_files_own_prose(),
    regen_twins_refuses_a_bare_invocation(),
    regen_twins_refreshes_the_named_directory(),
    regen_twins_leaves_a_prefixed_conforming_twin_alone(),
    regen_twins_leaves_a_conforming_proof_twin_alone(),
    regen_twins_refreshes_a_stale_falsification_twin_to_the_FALSIFICATION_preamble(),
    regen_twins_refreshes_a_preamble_drifted_twin_whose_acceptance_matches(),
    regen_const_refuses_a_twice_bound_literal(),
    regen_const_refuses_a_rebinding_below_the_top_level(),
    regen_const_refuses_a_sole_binding_that_is_not_a_plain_constant(),
]

print(f"\n{sum(R)}/{len(R)} passed")
sys.exit(0 if all(R) else 1)
