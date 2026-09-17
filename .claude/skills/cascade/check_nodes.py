#!/usr/bin/env python3
"""Validate a cascade node directory against docs/cascades/FORMAT.md. Fail loud."""
# Annotations lazy, so a PEP 604 union cannot make the module unimportable under the older
# `python3` a bare shebang may pick off PATH — a checker that dies at import validates nothing.
from __future__ import annotations

import json
import re, sys, pathlib, re, functools

REQUIRED = ["id","cascade","structural_type","kind","title","objective","status",
            "blocked_by","acceptance","unknowns"]
PLANNER_FIELDS = ["paths","crates","context_blocks","sizing","validation_plan"]

# Schema lists SOME rule below reads on EVERY record, so a non-list there skips real work
# wherever it appears. `sizing` is absent by design: it is an object, and `outcome` is
# legitimately null while a node is open.
LIST_FIELDS_ALWAYS = ("blocked_by", "acceptance", "unknowns", "context_blocks",
                      "seams", "comments", "sizing_rederived")
# Read only where the droplet scope above requires them, so their type is asserted on exactly
# the records that carry the obligation. A seal spelling "no plan" as null skips nothing:
# there are no commands for the rule to have read.
LIST_FIELDS_PLANNER = ("paths", "crates", "validation_plan")

# The CURRENT lens round is read by the dispatcher's own rule, so a segment seal is held to the
# round a builder's release is actually decided on — a second copy of that rule could disagree.
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from advance import latest as _latest  # noqa: E402

# OPTIONS ARE FLAGS, NEVER ENVIRONMENT. `.claude/hooks/subagent_gate.py` denies an env assignment
# prefixed to an exempt script, so an env-only switch is unreachable to every planner and QA
# persona — exactly the readers a backlog listing is written for.
# An unrecognised option is REFUSED rather than ignored: a typo'd flag silently dropped prints a
# TRUNCATED listing indistinguishable from the complete one.
_args = sys.argv[1:]
ANCHOR_ALL = "--anchor-all" in _args
_unknown = [a for a in _args if a.startswith("-") and a != "--anchor-all"]
_dirs = [a for a in _args if not a.startswith("-")]
if _unknown or len(_dirs) != 1:
    print(f"unknown option {_unknown[0]!r}" if _unknown
          else "usage: check_nodes.py <cascade-dir> [--anchor-all]")
    sys.exit(2)
d = pathlib.Path(_dirs[0])
# ADVISORIES are reported and never gate. Both rules below decide a property that is genuinely
# a judgement — whether a clause names an observable, whether a plan named its falsifier — and a
# judgement wired to an exit code teaches authors to phrase around the checker instead of fixing
# the record. Measured on the real corpus before wiring: the falsifier rule fires on 108 of the
# 112 dispatchable droplets in this tree and the duty lint runs about 70% precision, so either as
# a FAIL would red most directories at once and stop being read.
nodes, problems, advisories = {}, [], []


def guarded(rule, nid, n, sink=None):
    """Run one per-record rule over one record, reporting ANY exception and CARRYING ON.

    Every rule below reads fields a record is free to misspell, and each reads them its own
    way, so the shapes that raise are open-ended and cannot be enumerated. An escaping
    exception kills the process AFTER every other record has been diagnosed and BEFORE any of
    it is printed: no problems= line, no RESULT: token, and a non-zero exit that reads as a
    red suite while reporting nothing at all. The failure is charged to the record and the
    rule that could not read it, so the run keeps speaking for every other record and the
    verdict still prints.
    """
    try:
        rule(nid, n)
    except Exception as e:
        (problems if sink is None else sink).append(
            f"{nid}: {rule.__name__} raised {type(e).__name__}: {e}")


def sweep(rule, sort=False, sink=None):
    """Apply <rule> to every record under `guarded`, in that rule's own iteration order.

    `sort` is not cosmetic: a rule whose report order a test pins must keep the order it
    had, so the choice belongs to the rule rather than to this driver.
    """
    for nid, n in (sorted(nodes.items()) if sort else list(nodes.items())):
        guarded(rule, nid, n, sink)


def rule_intake_qa_binding(nid, n):
    if n.get("kind","").startswith("qa"):
        if not n.get("target_id"):
            problems.append(f"{nid}: QA node without target_id")
        if n.get("qa_phase") not in ("plan","build"):
            problems.append(f"{nid}: QA node qa_phase must be 'plan' or 'build', got {n.get('qa_phase')!r}")
    for cb in n.get("context_blocks") or []:
        st = cb.get("anchor_state")
        if st not in ("existing","new"):
            problems.append(f"{nid}: context_block ref={cb.get('ref')!r} anchor_state must be 'existing' or 'new', got {st!r}")


for f in sorted(d.glob("*.json")):
    # A DOT-PREFIXED FILE IS NOT A RECORD. The supervisor writes `.supervise-status.json` into the
    # cascade dir so a human can look inside a live run; read as a record it reports "no id" and
    # reddens a tree that is fine.
    if f.name.startswith("."):
        continue
    try:
        n = json.loads(f.read_text())
    except Exception as e:
        problems.append(f"{f.name}: INVALID JSON — {e}"); continue
    # VALID JSON IS NOT A RECORD. Every rule below reads the node as a mapping, so a bare null or
    # scalar raises on the first `.get` and the process dies with no problems= line and no RESULT:
    # token — after every other record has already been diagnosed and before any of it is printed.
    # Reported on the offending file, so the run keeps speaking for all the rest.
    if not isinstance(n, dict):
        problems.append(
            f"{f.name}: top-level JSON is {type(n).__name__}, not an object — a record is a "
            f"mapping of fields; nothing here can read this one")
        continue
    nid = n.get("id")
    if not nid:
        problems.append(f"{f.name}: no id"); continue
    if not isinstance(nid, str):
        problems.append(
            f"{f.name}: id is {type(nid).__name__}, not a string — the id is this record's key "
            f"in every lookup, set and ordering below, so a non-string is unorderable against "
            f"the ids that are strings and unhashable when it is a list")
        continue
    stem = f.stem
    if stem != nid and stem != "cascade":
        problems.append(f"{f.name}: filename/id mismatch (id={nid})")
    if nid in nodes:
        problems.append(f"DUPLICATE id {nid}")
    nodes[nid] = n
    for k in REQUIRED:
        if k not in n:
            problems.append(f"{nid}: missing required key '{k}'")
    planner_scoped = (n.get("kind") in ("build","probe")
                      and n.get("structural_type") == "droplet")
    if planner_scoped:
        for k in PLANNER_FIELDS:
            if k not in n:
                problems.append(f"{nid}: droplet missing planner field '{k}'")
    # PRESENCE IS NOT TYPE, and every rule below reads these as `or []`. null, {}, "", false and
    # 0 all collapse to an empty list, so each rule keyed on the field is SKIPPED over a record
    # that validated — fail-open in the direction that looks fine. A str is worse than skipped:
    # it iterates CHARACTERS, and a blocked_by holding one id reports a dangling blocker per
    # letter. A shape that RAISES is caught by the per-record guard and named as an exception,
    # which reports the symptom a rule tripped over rather than the field that is wrong; this
    # rule names the field, so the author reads what to write instead of where it broke.
    #
    # Quarantined to [] after reporting, never before: the problem is on the record, and the
    # remaining rules keep speaking for every OTHER record in the run.
    for k in LIST_FIELDS_ALWAYS + (LIST_FIELDS_PLANNER if planner_scoped else ()):
        if k in n and not isinstance(n[k], list):
            problems.append(
                f"{nid}: '{k}' is {type(n[k]).__name__}, not a list — every rule reading it "
                f"does so as `or []`, so a non-list silently SKIPS them all while the record "
                f"validates. Write [] for none")
            n[k] = []
    # Same quarantine, one level down. The list is typed above while its ENTRIES are not, and the
    # later loops read each as `cb.get`, so a single non-object aborts the sweep verdictless at
    # whichever loop reaches it first. Dropped after reporting, never before: the defect belongs to
    # this record and the anchor rules must keep running over every other block in the tree.
    _cbs = n.get("context_blocks")
    if isinstance(_cbs, list) and not all(isinstance(cb, dict) for cb in _cbs):
        for cb in _cbs:
            if not isinstance(cb, dict):
                problems.append(
                    f"{nid}: context_blocks entry is {type(cb).__name__}, not an object — every "
                    f"anchor rule reads it as a mapping of ref/anchor_state. Write the block, or "
                    f"drop the entry")
        n["context_blocks"] = [cb for cb in _cbs if isinstance(cb, dict)]
    # AN ID FIELD NAMES A RECORD, and the graph rules build sets, sorts and dict lookups keyed
    # by these. A non-string there is unorderable against the ids that ARE strings and
    # unhashable when it is a list, and both failures land in the AGGREGATE passes — the
    # topological drain, the file-ownership map — which no per-record guard covers, because
    # they belong to no record. Reported and dropped, so every other rule still grades this one.
    for _k in ("parent", "target_id"):
        if n.get(_k) is not None and not isinstance(n[_k], str):
            problems.append(
                f"{nid}: '{_k}' is {type(n[_k]).__name__}, not a string — an id field names a "
                f"record, and every lookup and ordering keyed by it is then unorderable or "
                f"unhashable. Write the id, or null")
            n[_k] = None
    if any(not isinstance(_b, str) for _b in n.get("blocked_by") or []):
        problems.append(
            f"{nid}: 'blocked_by' holds a non-string entry — a blocker is an id, and the "
            f"reachability walk keys its frontier by one, so an unhashable entry aborts the "
            f"ordering pass for the whole cascade")
        n["blocked_by"] = [_b for _b in n["blocked_by"] if isinstance(_b, str)]
    guarded(rule_intake_qa_binding, nid, n)

# A path holding no records is not a cascade missing a seal — it is not a cascade. Every rule below
# relates records to each other, so with none present there is nothing for any of them to be about.
# Reported as EMPTY, never bare GREEN: a typo'd path must not read as a healthy cascade.
if not nodes:
    print(f"nodes=0  qa_nodes=0  problems={len(problems)}  advisories=0")
    for p in problems: print("  FAIL:", p)
    print("RESULT:", "RED" if problems else f"EMPTY — no node records in {d}")
    sys.exit(1 if problems else 0)

# blocked_by resolution
def rule_blocked_by_resolves(nid, n):
    for b in n.get("blocked_by") or []:
        if b not in nodes:
            problems.append(f"{nid}: DANGLING blocked_by -> {b}")
sweep(rule_blocked_by_resolves)

# A QA RECORD'S target_id IS ITS ONLY BINDING TO THE THING IT GRADES. Presence was all this
# file asked for, so a fully conforming lens aimed at a node that does not exist counted as
# coverage: the seal blocks on it, every structural rule passes, and the tree reads GREEN while
# the record grades nothing. Measured: an additional plan-QA record targeting NO-SUCH-NODE,
# problems=0. A missing target_id is reported above — reported once, by whichever rule owns it.
def rule_target_id_resolves(nid, n):
    tgt = n.get("target_id")
    if not str(n.get("kind", "")).startswith("qa") or not tgt:
        return
    if tgt not in nodes:
        problems.append(f"{nid}: target_id {tgt!r} RESOLVES TO NO RECORD in this cascade — the "
                        f"lens is bound to nothing, so it grades nothing while the seal and the "
                        f"coverage rules count it as a lens that ran")
sweep(rule_target_id_resolves, sort=True)

# cycles (Kahn). Blockers collapse to a SET: blocked_by is hand- and script-edited, so the same
# id arriving twice is the likeliest slip, and an in-degree counting per OCCURRENCE against a
# drain testing MEMBERSHIP can never reach zero — the node and everything downstream of it read
# as a CYCLE that is not there. That diagnosis names the graph's SHAPE, sending the reader after
# a loop that does not exist. Parallel edges change no reachability, so collapsing them cannot
# hide a real cycle; a self-blocking id survives as an in-degree that still never drains.
def rule_collect_blockers(nid, n):
    blockers[nid] = {b for b in (n.get("blocked_by") or []) if b in nodes}
# Seeded EMPTY for every record before the rule fills it, so a record the guard has to skip
# enters the drain with in-degree zero. A missing key would leave it out of the ordering
# entirely and report a CYCLE that is not there — a diagnosis about the graph's SHAPE, sending
# the reader after a loop while the real defect is one unreadable field.
blockers = {nid: set() for nid in nodes}
sweep(rule_collect_blockers)
indeg = {nid: len(bs) for nid, bs in blockers.items()}
q = [k for k, v in indeg.items() if v == 0]; seen = 0
while q:
    cur = q.pop(); seen += 1
    for nid, bs in blockers.items():
        if cur in bs:
            indeg[nid] -= 1
            if indeg[nid] == 0: q.append(nid)
if seen != len(nodes):
    # NAME THE LOOP. "only N of M ordered" says a cycle exists and nothing about WHERE, and a cycle
    # is repaired by removing ONE edge — so the count alone sends the reader hunting a graph of
    # hundreds. A depth-first walk over the unordered remainder reports the first back-edge it
    # closes, which is an edge someone can actually cut.
    _stuck = {n for n in nodes if indeg[n] > 0}
    _colour, _stack, _loops = {}, [], []

    def _walk(n):
        _colour[n] = 1
        _stack.append(n)
        for b in sorted(blockers[n] & _stuck):
            if _colour.get(b) == 1:
                _loops.append(_stack[_stack.index(b):] + [b])
            elif not _colour.get(b):
                _walk(b)
        _stack.pop()
        _colour[n] = 2

    sys.setrecursionlimit(max(10000, len(nodes) * 8))
    for _n in sorted(_stuck):
        if not _colour.get(_n):
            _walk(_n)
    _named = " · ".join(" -> ".join(c) for c in _loops[:3]) or "none isolated"
    problems.append(
        f"CYCLE: only {seen} of {len(nodes)} nodes topologically ordered. Loops found: {_named}"
        f" — cut ONE edge in the loop with `node.py unblock`")

_TWIN_LENS = re.compile(r"-qa-(proof|falsification)(?:-r\d+)?$")
# Ids whose kind a caller below has already reported on. The sweep at the bottom of this
# section is UNIVERSAL and would otherwise restate their verdict — one cause, two lines.
_lens_kind_reported = set()


def lens_kind_defect(twin, kind):
    """-> why <kind> cannot be the lens <twin>'s id names | None.

    MEMBERSHIP IS NOT CORRESPONDENCE. Accepting either lens kind under either derived id
    lets a proof record occupy the falsification twin's name, so a cascade graded twice by
    the same family satisfies the rule that exists to get two independent ones — the
    measured blind spot the twin requirement is built on.

    Every caller reports a non-None result, so returning one marks <twin> judged.
    """
    if kind not in ("qa-proof", "qa-falsification"):
        _lens_kind_reported.add(twin)
        return f"kind is {kind!r}, not a QA lens"
    m = _TWIN_LENS.search(twin)
    if m and kind != f"qa-{m.group(1)}":
        _lens_kind_reported.add(twin)
        return (f"kind is {kind!r} while its id names the {m.group(1)} lens — a same-family "
                f"stand-in occupies the twin's name, leaving the target graded twice by one "
                f"lens and never by the other")
    return None


def require_twins(nid, phase, why):
    """Assert both QA lenses exist for <nid> at <phase>, targeted and ordered correctly.

    Derived ids exist precisely so a MISSING QA node is detectable by name construction.

    Ordering splits by phase. A plan-QA twin has nothing to wait for — its target's
    record is already on disk when the twin is written, and blocking it there closes
    the builders->twins->root->builders cycle. Build-QA runs against work that does not
    exist yet, so its blocker is what stops the lens dispatching before its target builds.

    `kind` is checked alongside id, target and phase, and must MATCH the lens the id
    names: a record keeping the other three occupies the twin's name whatever it is, so
    nothing else can ever be that twin.
    """
    for lens in ("proof", "falsification"):
        want = f"{nid}-{phase}-qa-{lens}"
        q = nodes.get(want)
        if q is None:
            problems.append(f"{nid}: MISSING {phase}-QA twin '{want}' ({why})")
            continue
        kind_defect = lens_kind_defect(want, q.get("kind"))
        if kind_defect:
            problems.append(f"{want}: {kind_defect}")
        if q.get("target_id") != nid:
            problems.append(f"{want}: target_id must be '{nid}', got {q.get('target_id')!r}")
        if q.get("qa_phase") != phase:
            problems.append(f"{want}: qa_phase must be {phase!r}, got {q.get('qa_phase')!r}")
        blockers = q.get("blocked_by") or []
        if phase == "build":
            if nid not in blockers:
                problems.append(f"{want}: must be blocked_by '{nid}'")
            # EXISTENCE IS NOT EXECUTION. Minting the record satisfied the old rule and
            # nothing ever read the twin, so a build could sit `complete` with both lenses
            # pending forever and the cascade still validated GREEN. Measured: 70 twins
            # accrued that way in one cascade, none forgotten, none run. `complete` on a
            # BUILD node claims the work was verified, so the lens it names must have run.
            #
            # RUN IS A RECORDED VERDICT, NEVER `status == complete`. A twin that REFUTES
            # correctly ends `failed` (DL-212), and reading status alone calls that
            # unrun — the loudest possible false positive, since a refutation is the one
            # verdict that did the most work.
            verdict = (q.get("outcome") or {}).get("verdict")
            if not verdict:
                problems.append(
                    f"{want}: UNRUN (no outcome verdict; status {q.get('status')!r}) while "
                    f"its target {nid!r} is complete — build-QA must RUN, not merely "
                    f"exist (DL-213)")
        # The plan-phase blocker case is NOT handled here. It belongs to the sweep below, which
        # is a strict superset: this loop only ever derives the UNSUFFIXED twin id, so a rerun
        # twin (`-r8`) escapes it entirely. Emitting from both places reported ONE cause TWICE and
        # made "removing the blocker resolves exactly one problem" unsatisfiable — a test that can
        # never pass teaches readers to ignore the suite.

# The seal must block on every plan-QA twin, so a twin blocking on its own target closes a
# 2-CYCLE the moment the seal's pair is wired — which is exactly how a whole cascade became
# unorderable. Suffixed rerun twins are covered because this sweeps records, not derived ids.
def rule_plan_twin_has_no_blockers(nid, n):
    if n.get("qa_phase") != "plan" or not str(n.get("kind", "")).startswith("qa"):
        return
    blockers = n.get("blocked_by") or []
    if blockers:
        problems.append(
            f"{nid}: plan-QA twin must carry NO blocked_by, got {blockers!r} — the seal blocks "
            f"on every plan-QA twin, so a twin blocking on its own target makes the seal's pair "
            f"a 2-cycle and the cascade unorderable (DL-236)")
sweep(rule_plan_twin_has_no_blockers, sort=True)

# PLAN-QA: required on every planner node the moment it exists (§5.3). It gates descent, so it
# cannot be deferred — a plan with no plan-QA may not spawn children at all.
def rule_plan_qa_twins(nid, n):
    if n.get("kind") == "plan":
        require_twins(nid, "plan", "METHODOLOGY §5.3")
sweep(rule_plan_qa_twins)

# BUILD-QA: required on planner nodes (§5.2) and on every BUILD droplet (§5.4, DL-213 — the
# RISKY-only tier is repealed). These appear LATER in the node's life than plan-QA, so the
# assertion is tied to `complete`: a node MAY be pending/in_progress without them, and MAY NOT
# be complete with them missing. That is what makes `complete` unclaimable without QA.
#
# Deliberately EXEMPT: qa-*, probe, audit, human-verify, research. Those kinds ARE verification
# or evidence dispatches; requiring twins on them recurses without bottom.
BUILD_QA_KINDS = {"plan", "build"}
def rule_build_qa_twins(nid, n):
    if n.get("kind") not in BUILD_QA_KINDS:
        return
    if n.get("status") != "complete":
        return
    require_twins(nid, "build", "DL-213 — a node cannot be complete without build-QA")
sweep(rule_build_qa_twins)

def twin_defect(want, target):
    """-> why <want> is not a conforming build-QA twin of <target> | None.

    A derived id in a blocker list is a CLAIM, not a record: `require_twins` runs only on
    `complete` targets, so a pending build's twins are otherwise never read at all.
    """
    q = nodes.get(want)
    if q is None:
        return "no such record"
    kind_defect = lens_kind_defect(want, q.get("kind"))
    if kind_defect:
        return kind_defect
    if q.get("target_id") != target:
        return f"target_id is {q.get('target_id')!r}, not {target!r}"
    if q.get("qa_phase") != "build":
        return f"qa_phase is {q.get('qa_phase')!r}, not 'build'"
    return None

# Coverage is UNIVERSAL over the cascade's build droplets: a closeout waiting only on the twins of
# the builds it happens to NAME still races the QA of every build it does not name. Naming the build
# itself as well stays legal — this ADDS to the direct edge, never replaces it. Keyed on kind
# 'closeout' alone; `audit` is a distinct kind and reaching it needs its own ruling.
def rule_closeout_covers_every_build_twin(nid, n):
    if n.get("kind") != "closeout":
        return
    blockers = set(n.get("blocked_by") or [])
    for bid, b in sorted(nodes.items()):
        if b.get("kind") != "build" or b.get("structural_type") != "droplet":
            continue
        # A `failed` droplet is terminal and will never produce a diff, so there is no QA for the
        # closeout to race. Demanding its twins forces an edge onto a node that can never start,
        # which the dead-blocker rule then refuses — the two together make the tree unsatisfiable.
        if b.get("status") == "failed":
            continue
        for lens in ("proof", "falsification"):
            want = f"{bid}-build-qa-{lens}"
            # A refuted twin is superseded by a rerun of the SAME lens, and the closeout must then
            # wait on the RERUN — the terminal original can never start, so demanding it is the
            # dead-blocker trap. Any `-rN` successor satisfies the coverage this rule exists for.
            held = want if want in blockers else next(
                (b for b in blockers if re.fullmatch(re.escape(want) + r"-r\d+", b)), None)
            if held is None:
                problems.append(f"{nid}: closeout must be blocked_by build-QA twin {want!r} — "
                                f"EVERY build droplet in the cascade, not merely the build "
                                f"targets it names, else closeout races the QA it depends on "
                                f"(DL-236). A later '-rN' rerun of the same lens also satisfies "
                                f"this; a refuted original does not, because it can never start")
                continue
            want = held
            why = twin_defect(want, bid)
            if why:
                problems.append(f"{nid}: build-QA twin {want!r} is not conforming — {why}")
sweep(rule_closeout_covers_every_build_twin, sort=True)

# CORRESPONDENCE IS ASSERTED ON EVERY RECORD THAT NAMES A LENS, not only where some other node
# happens to point at one. `require_twins` reaches a twin through a `kind: plan` target or a
# `complete` one, and `twin_defect` through a closeout's blocker list — so a PENDING build
# droplet's twins are reached by neither and a proof record wearing the falsification twin's name
# certifies GREEN. Measured on a real directory. A shape an enforcement surface cannot decide is
# a failure, never a pass, and the id is decidable on its own.
def rule_lens_id_matches_kind(nid, n):
    if not _TWIN_LENS.search(nid) or nid in _lens_kind_reported:
        return
    defect = lens_kind_defect(nid, n.get("kind"))
    if defect:
        problems.append(f"{nid}: {defect}")
sweep(rule_lens_id_matches_kind, sort=True)

# A qa-* node's parent is its target's SIBLING, so a parent that is also a blocker collapses
# the tree edge and the ordering edge into one — a cycle no twin can escape.
def rule_twin_parent_is_not_a_blocker(nid, n):
    if not n.get("kind", "").startswith("qa"):
        return
    p = n.get("parent")
    if p and p in (n.get("blocked_by") or []):
        problems.append(f"{nid}: parent {p!r} also appears in its own blocked_by — "
                        f"`parent` is tree shape ONLY, never ordering (FORMAT.md)")
sweep(rule_twin_parent_is_not_a_blocker)

# A refuting lens marked `complete` unblocks every dependent naming it in blocked_by — seal gone,
# checker green. A refutation is an intermediate round: it belongs in `comments[]` with status
# `pending`, so a later round can close it. `failed` is TERMINAL — a refuting round routed there
# seals the cascade permanently shut, so it is reserved for a genuinely dead node.
SEALING_VERDICTS = {"supported", "sealed", "sealed-pre-fork", "supported-pre-fork"}
def rule_complete_qa_verdict_seals(nid, n):
    if not n.get("kind", "").startswith("qa") or n.get("status") != "complete":
        return
    oc = n.get("outcome")
    if not isinstance(oc, dict) or not oc.get("verdict"):
        problems.append(f"{nid}: QA node is 'complete' with no outcome.verdict — a QA node "
                        f"cannot be complete without a recorded verdict (DL-212)")
        return
    v = str(oc["verdict"]).strip().lower()
    if v not in SEALING_VERDICTS:
        problems.append(f"{nid}: QA node is 'complete' but its verdict {oc['verdict']!r} does not "
                        f"SEAL. Record the refutation in comments[] and leave status 'pending' "
                        f"so a later round can close it — 'complete' here structurally unblocks "
                        f"its dependents, and 'failed' is TERMINAL, for a genuinely dead node "
                        f"only (DL-212). "
                        f"Sealing verdicts: {sorted(SEALING_VERDICTS)}")
sweep(rule_complete_qa_verdict_seals)

# The seal is DL-212's planning->building barrier expressed as an ordering edge instead of prose.
# Recognized by SHAPE, never by id — a name constrains nothing. `kind` is load-bearing alongside
# the blockers: a closeout or audit confluence can carry the same plan-QA blockers while being a
# different barrier, and accepting it launders a cascade that has no seal at all.
#
# Coverage is derived from every `kind: plan` target's EXPECTED twin ids, never from the twin
# records found: an obligation read off the records present shrinks to fit them, so deleting or
# re-kinding a twin also deletes the seal's duty to block it — the missing record the seal exists
# to catch is exactly the one that cannot be caught that way. Records still ADD to the set, so a
# plan-phase lens aimed at a non-plan target keeps its edge; exact lens kinds only, because a kind
# merely SPELLED `qa*` is not a lens and must not be able to satisfy or widen the barrier.
plan_twins = {f"{nid}-plan-qa-{lens}"
              for nid, n in nodes.items() if n.get("kind") == "plan"
              for lens in ("proof", "falsification")}
plan_twins |= {k for k, n in nodes.items()
               if n.get("kind") in ("qa-proof", "qa-falsification")
               and n.get("qa_phase") == "plan"}
seals = []
# Live SEGMENT seals (DL-339): seal id -> the segment root whose subtree it bars.
segment_seals = {}


def _subtree(root):
    """<root> and every record whose parent chain reaches it. Cycle-safe: a parent ring is
    reported by its own rule, and a walk that followed it here would never return."""
    out = set()
    for nid in nodes:
        seen, cur = set(), nid
        while cur and cur not in seen:
            if cur == root:
                out.add(nid)
                break
            seen.add(cur)
            cur = nodes.get(cur, {}).get("parent")
    return out


def _check_segment_seal(nid, n):
    """A segment seal bars ONE subtree, so it owes exactly that subtree's CURRENT plan-QA rounds.

    The CURRENT round, read the way the dispatcher reads it (`advance.latest`), because that is
    the lens whose verdict decides whether the segment is sound; a superseded round graded a
    contract that no longer exists. A FAILED current round is still owed: leaving it out would let
    the seal pass over a refuted planner, and the dead-blocker rule then names the repair.
    Twins OUTSIDE the scope are deliberately not demanded — waiting on them is exactly the
    whole-cascade hold DL-339 lifts.
    """
    root = n.get("target_id")
    if root not in nodes:
        problems.append(f"{nid}: segment seal target_id {root!r} RESOLVES TO NO RECORD — a seal "
                        f"scoped to nothing bars no builder while every builder in the cascade "
                        f"reads as covered")
        return
    if nodes[root].get("superseded_by") in nodes:
        problems.append(f"{nid}: segment seal scopes {root!r}, which is SUPERSEDED by "
                        f"{nodes[root]['superseded_by']!r} — the retired root's subtree moved to "
                        f"its successor, so re-scope the seal there")
        return
    segment_seals[nid] = root
    want = set()
    for m in sorted(_subtree(root)):
        rec = nodes[m]
        if rec.get("kind") not in ("plan", "build") or rec.get("superseded_by") in nodes:
            continue
        for lens in ("proof", "falsification"):
            tid, _t = _latest(nodes, m, lens)
            if tid is None and rec.get("kind") == "plan":
                # EXPECTED, not found: a planner's pair is owed whether or not it was minted, the
                # same principle the whole-cascade coverage below applies.
                tid = f"{m}-plan-qa-{lens}"
            if tid is not None:
                want.add(tid)
    missing = want - set(n.get("blocked_by") or [])
    if missing:
        problems.append(f"{nid}: segment seal over {root!r} must be blocked_by EVERY current-round "
                        f"plan-QA twin in that subtree — missing {sorted(missing)}. A partial "
                        f"seal opens while a lens in its scope is still running")


def rule_seal_blocks_every_plan_twin(nid, n):
    if n.get("structural_type") != "confluence" or n.get("kind") != "seal":
        return
    # A SUPERSEDED seal is history, not a second barrier. DL-313 makes supersede the only exit from
    # a seal that lifted wrongly — `complete` is terminal, so it cannot be reopened — and that
    # necessarily puts two seal RECORDS on disk. Counting both made the repair produce the error it
    # was performing, with no sanctioned way back. The successor must EXIST: a stamp naming nothing
    # would retire the barrier and leave the cascade with none.
    if n.get("superseded_by") in nodes:
        return
    # A SEAL NAMING A target_id BARS ONE SUBTREE (DL-339), and its coverage duty is that subtree's;
    # holding it to the whole-cascade duty would make a segment seal as slow as the seal it splits.
    if n.get("target_id"):
        _check_segment_seal(nid, n)
        _closed_over_open(nid, n)
        return
    # Counted HERE, before any edge check can `continue` past it. Counting at the bottom meant a
    # seal with a missing-twin problem was ALSO reported as not existing — one cause, two errors,
    # and the second one flatly false. A node's identity as the barrier does not depend on whether
    # its edges are complete yet.
    seals.append(nid)
    # A seal waits on the CURRENT round, never a superseded one. A refuting twin ends `failed`
    # and is terminal (DL-212), so keeping it as a blocker would make the seal unliftable — but
    # dropping it unconditionally would let a refutation be discarded rather than answered. The
    # discharge is a REPLACEMENT rerun: `X` superseded by `X-r2`, `X-rN` by `X-r(N+1)`.
    # Status does not decide this. A twin replaced before it ever ran is dead, not running, and a
    # rerun minted against a corrected contract supersedes whatever came before it either way.
    # `re.sub` returns its input UNCHANGED when the pattern does not match, so testing the
    # substitution result against `nodes` asked "does this twin exist" for every UNSUFFIXED twin —
    # trivially true, which classified the whole population as superseded and left the barrier
    # inert. The successor id must be derived only where a round suffix is actually present.
    def _successor(twin: str) -> str:
        m = re.search(r"-r(\d+)$", twin)
        return f"{twin[:m.start()]}-r{int(m.group(1)) + 1}" if m else f"{twin}-r2"

    superseded = {t for t in plan_twins if _successor(t) in nodes}
    # A twin that is ITSELF terminal graded a contract that no longer exists, so it will never run
    # and the seal cannot wait on it. Demanding the edge forces the seal to block on an unstartable
    # node, which the dead-blocker rule then refuses — together they make the tree unsatisfiable.
    dead = {t for t in plan_twins if nodes.get(t, {}).get("status") == "failed"}
    # A TWIN WHOSE TARGET WAS SUPERSEDED IS ANSWERED BY THE SUCCESSOR'S OWN TWINS, and holding the
    # seal on it demands a barrier wait on a contract that no longer exists. This is the same
    # principle the split-verdict rule already applies to the target itself: a supported half on a
    # retired target establishes nothing about its successor. Without it, a DL-292 re-cut leaves the
    # seal permanently unable to satisfy "blocked_by EVERY plan-QA twin" — the old twin cannot be
    # dropped and cannot be honoured.
    dead |= {t for t in plan_twins
             if (nodes.get((nodes.get(t) or {}).get("target_id") or "") or {}).get("superseded_by")
             in nodes}
    missing = plan_twins - superseded - dead - set(n.get("blocked_by") or [])
    if missing:
        problems.append(f"{nid}: seal must be blocked_by EVERY plan-QA twin in its cascade — "
                        f"missing {sorted(missing)}. A partial seal opens while a lens is still "
                        f"running")
        return
    _closed_over_open(nid, n)


def _closed_over_open(nid, n):
    # A CLOSED SEAL OVER OPEN LENSES. Sealing then minting a new sub-plan adds plan-QA twins BEHIND
    # a barrier already marked complete, so the wiring check passes and every builder downstream is
    # released over lenses that never ran. Measured: six such twins under a `complete` seal.
    if n.get("status") == "complete":
        still_open = sorted(b for b in (n.get("blocked_by") or [])
                            if nodes.get(b, {}).get("status") not in ("complete", None)
                            and not nodes.get(b, {}).get("discharged"))
        if still_open:
            problems.append(
                f"{nid}: seal is COMPLETE while {len(still_open)} blocker(s) are not — "
                f"{still_open[:6]}. Reopen it; a lifted seal releases every builder behind it")
sweep(rule_seal_blocks_every_plan_twin)
# ONE SCOPE PER SEGMENT ROOT. Two seals over the same root contain the same droplets twice, and a
# droplet whose barrier depends on which seal a reader picks has no barrier anyone can state.
_roots_sealed = {}
for _s, _r in sorted(segment_seals.items()):
    _roots_sealed.setdefault(_r, []).append(_s)
for _r, _ss in sorted(_roots_sealed.items()):
    if len(_ss) > 1:
        problems.append(f"segment root {_r!r} is scoped by {len(_ss)} live seals {_ss} — every "
                        f"droplet under it would be contained twice. Keep one; supersede the rest")
# Segment seals REPLACE the whole-cascade one where they are declared, so with any present the
# whole-cascade seal becomes optional — the droplets outside every segment are then what it bars,
# and the containment rule below reports any droplet left with no seal at all.
if segment_seals and len(seals) > 1:
    problems.append(f"cascade has {len(seals)} whole-cascade seal nodes beside its segment seals, "
                    f"at most one allowed: a droplet outside every segment must be contained by "
                    f"exactly one scope")
elif not segment_seals and len(seals) != 1:
    problems.append(f"cascade has {len(seals)} seal nodes, exactly one required: a "
                    f"structural_type 'confluence' of kind 'seal' blocked_by every plan-QA twin. "
                    f"Required of EVERY cascade, not only ones already holding build droplets — "
                    f"the barrier is what a builder is ordered behind (DL-236)")

def downstream_of(root):
    """Every node ordered AFTER <root>, walking blocked_by edges forward.

    Its own traversal because the Kahn pass consumes `indeg` in place; borrowing that
    state would trade the acyclicity result for this one.
    """
    after = {}
    for nid, n in nodes.items():
        for b in n.get("blocked_by") or []:
            after.setdefault(b, set()).add(nid)
            # `require_children_complete` makes the parent a JOIN: it cannot finish until every
            # child does, so blocking on the parent orders you after the whole subtree. Without
            # this the file-overlap check reports collisions between a segment and another
            # segment's child that are already strictly ordered, and a real edge gets added to
            # silence a false positive.
            p = nodes.get(b)
            if p is not None and p.get("require_children_complete"):
                for kid, k in nodes.items():
                    if k.get("parent") == b:
                        after.setdefault(kid, set()).add(nid)
    reached, stack = set(), [root]
    while stack:
        for nxt in after.get(stack.pop(), ()):
            if nxt not in reached:
                reached.add(nxt); stack.append(nxt)
    return reached

# A FAILED BLOCKER NEVER CLEARS. `failed` is terminal (DL-212), so a node blocked by one can
# never start — and resolution plus acyclicity, which is all this file checked before, both hold
# for that graph. Measured: a seal blocked_by 17 failed round-1 QA twins, reported GREEN.
# Retain failed records in history; block on their REPLACEMENT reruns instead.
# A COMPLETE NODE WHOSE BLOCKER NEVER RAN. `blocked_by` is the ONLY ordering primitive, so a node
# finishing ahead of it means either the edge was never real or the work landed out of order — and
# both are invisible everywhere else: the blocker graph is acyclic, every id resolves, and each node
# read alone looks fine. Measured: two droplets sat `complete` on a `pending` blocker whose own
# acceptance was still unmet, so the ordering the seal relies on had silently not happened.
_STARTED = ("in_progress", "complete")
def rule_complete_never_precedes_its_blocker(nid, n):
    if n.get("status") not in ("complete",):
        return
    for dep in n.get("blocked_by", []):
        # NOT `d`: that name holds the cascade DIRECTORY, and any rule below that reports where it
        # looked reads it, so rebinding here makes one of them name a record instead of a path.
        _dep = nodes.get(dep)
        if _dep is not None and _dep.get("status") not in _STARTED and _dep.get("status") != "failed":
            ran = "recorded no outcome" if not _dep.get("outcome") else "never passed"
            problems.append(
                f"{nid}: is COMPLETE while blocked_by {dep!r}, which is still "
                f"{_dep.get('status')!r} and {ran} — the edge did not order anything. On a SEAL "
                f"blocker this is the DL-212 barrier: no builder may complete before the seal "
                f"passes")
sweep(rule_complete_never_precedes_its_blocker)


def rule_blocker_is_not_terminal(nid, n):
    # A node that is ITSELF terminal was never going to start, so a dead blocker under it strands
    # nothing. Firing here demands a replacement rerun for work that was correctly abandoned.
    # A DISCHARGED refutation is terminal but SATISFIED: the finding was repaired at bytes past
    # DL-237's cap, where no rerun is available, so blocking on it strands nothing.
    # A COMPLETE node likewise never waits to start: its edge to a failed record is history, and
    # whether it completed out of order is rule_complete_never_precedes_its_blocker's to say.
    if n.get("status") in ("failed", "complete"):
        return
    for dep in n.get("blocked_by", []):
        if dep in nodes and nodes[dep].get("discharged"):
            continue
        # A LENS ON A SUPERSEDED TARGET GRADES A RETIRED CONTRACT: the successor carries its own
        # twins, so this one is history that was never going to run, not a stranded node.
        if (dep == n.get("target_id") and str(n.get("kind", "")).startswith("qa")
                and nodes[dep].get("superseded_by") in nodes):
            continue
        if dep in nodes and nodes[dep].get("status") == "failed":
            problems.append(
                f"{nid}: blocked_by {dep!r}, which is FAILED and therefore terminal — this node "
                f"can never start. Block on the replacement rerun, not the failed record")
sweep(rule_blocker_is_not_terminal)

# A CHILD BLOCKED ON ITS OWN `require_children_complete` PARENT IS A DEADLOCK, and it is invisible
# to the cycle check because the two edges live in DIFFERENT relations: `blocked_by` child->parent,
# completion parent->child. Neither array alone holds a loop. The wedge is total, not local — every
# node downstream of the parent segment is unreachable too, so one such edge can strand a whole
# cascade while every other check reports GREEN.
def rule_child_not_blocked_on_joining_parent(nid, n):
    par = n.get("parent")
    if not par or par not in nodes:
        return
    if par not in (n.get("blocked_by") or []):
        return
    if not nodes[par].get("require_children_complete"):
        return
    problems.append(
        f"{nid}: blocked_by its OWN parent {par!r}, which has require_children_complete — "
        f"DEADLOCK. The parent waits for this child to complete; this child waits for the "
        f"parent to complete. Order against the parent's BLOCKERS, never the parent itself")
sweep(rule_child_not_blocked_on_joining_parent)

# A DROPLET IS ATOMIC AND HAS ZERO CHILDREN (§4.1). Parenting one droplet under another reads as
# decomposition the tree does not have, and ordering already has its own primitive — `blocked_by`.
# The redundant edge is how a droplet silently becomes a planner nobody QA'd as one.
# QA twins are exempt: a twin hangs off the node it grades by design, and that is the ONE
# parent edge onto a droplet that carries meaning rather than smuggled ordering.
# An UNRESOLVED parent is not a missing edge, it is an INVISIBLE one: every tree walk below skips
# what it cannot resolve, so a node naming a parent that does not exist drops out of the shape checks
# entirely and the run still reports GREEN. Measured: ten records named the cascade DIRECTORY where
# the root NODE id was wanted.
def rule_parent_resolves(nid, n):
    parent = n.get("parent")
    if parent and parent not in nodes:
        problems.append(
            f"{nid}: parent {parent!r} resolves to NO node — an unresolved parent is silently "
            f"skipped by every tree check below, so the node vanishes from the shape it should be "
            f"graded against. Name the real parent id, or null when the target is a cascade root")
sweep(rule_parent_resolves)

# A qa twin hangs off its TARGET'S parent, making it the target's SIBLING (FORMAT.md:133-135) —
# null when the target is a cascade root. Parenting the twin ONTO its target instead reads as
# decomposition, and nothing else in this file can see the difference.
def rule_twin_is_its_targets_sibling(nid, n):
    if not n.get("kind", "").startswith("qa"):
        return
    tgt = n.get("target_id")
    if not tgt or tgt not in nodes:
        return
    want = nodes[tgt].get("parent")
    if n.get("parent") != want:
        problems.append(
            f"{nid}: parent is {n.get('parent')!r} but its target {tgt!r} has parent {want!r} — a "
            f"qa twin is its target's SIBLING, never its child (FORMAT.md:133-135)")
sweep(rule_twin_is_its_targets_sibling)

def rule_droplet_has_no_children(nid, n):
    parent = n.get("parent")
    if not parent or parent not in nodes:
        return
    if n.get("kind", "").startswith("qa"):
        return
    if nodes[parent].get("structural_type") == "droplet":
        problems.append(
            f"{nid}: parent {parent!r} is a droplet — a droplet is atomic and MUST have zero "
            f"children (§4.1). Ordering belongs in blocked_by, never in parent")
sweep(rule_droplet_has_no_children)

# A DISPATCHABLE NODE THAT DELEGATES ITS OWN DESIGN. A build droplet whose text still asks someone
# to decide, or leaves an availability question open, hands a planner's job to a builder — who will
# answer it differently from the validation plan that grades them. Measured repeatedly: an objective
# left a profile flag "unknown" while the dispatchable plan already assumed it settled, and another
# kept a ruled-out fork readable as acceptable.
_DELEGATION = (
    "the builder decides", "builder decides", "must not settle alone", "left to a builder",
    "decides the shape", "if nextest cannot", "is an unknown", "to be decided", "tbd",
)
def rule_no_delegated_decision(_nid, _n):
    if _n.get("kind") != "build":
        return
    _text = " ".join([_n.get("objective") or ""] + list(_n.get("acceptance") or [])).lower()
    for _phrase in _DELEGATION:
        # A record that says a question is NOT left to a builder is settling it, not delegating it.
        _at = _text.find(_phrase)
        while _at != -1 and re.search(r"\b(not|never)\s+$", _text[max(0, _at - 14):_at]):
            _at = _text.find(_phrase, _at + 1)
        if _at != -1:
            problems.append(
                f"{_nid}: dispatchable build node still DELEGATES a decision — {_phrase!r}. A "
                f"builder answering it will diverge from the validation plan that grades them; "
                f"settle it in the plan or make the node a sub-plan")
            break
sweep(rule_no_delegated_decision)

# A `paths` ENTRY THAT IS NOT ONE FILE BLINDS THE OVERLAP CHECK BELOW, which compares entries as
# EXACT STRINGS. Two shapes do it, and both were measured on the real corpus:
#
#   COMMA-JOINED — one string holding several paths. The compare then matches only another record
#   that joined the identical set in the identical order, so it effectively never fires. Measured:
#   two droplets concurrently unblocked, both storing a comma-joined string, and `git show --stat`
#   proves both wrote the same file. The checker saw nothing.
#
#   DIRECTORY — matches no sibling's FILE entry, so every file beneath it is unguarded. Flagged
#   only where it claims WRITE scope: a QA record naming a docs directory is declaring what it
#   READS, and a build droplet naming `app/src` is declaring a tree it may rewrite.
def rule_paths_entry_is_one_file(_nid, _n):
    _isqa = str(_n.get("kind", "")).startswith("qa")
    for _p in _n.get("paths") or []:
        if not isinstance(_p, str):
            problems.append(f"{_nid}: paths entry is {type(_p).__name__}, not a string")
            continue
        if "," in _p:
            problems.append(
                f"{_nid}: paths entry {_p!r} holds a COMMA — the overlap check compares entries as "
                f"exact strings, so several paths crammed into one string match no sibling and the "
                f"file-collision rule silently never fires. Split into separate array elements")
        elif not _isqa and "." not in _p.rsplit("/", 1)[-1] and (
                _p.startswith("crates/") or _p.startswith("app/")):
            problems.append(
                f"{_nid}: paths entry {_p!r} is a DIRECTORY claiming write scope — it matches no "
                f"sibling's file entry, so every file beneath it is invisible to the overlap check. "
                f"Name the files this node actually writes")
    # Quarantined AFTER reporting, and here rather than at intake so the diagnosis above stays
    # the one an author reads. A path is the KEY of the ownership map below, which is built
    # across records and belongs to none of them, so a non-string entry survives the per-record
    # guard and takes the whole ordering pass with it.
    if isinstance(_n.get("paths"), list):
        _n["paths"] = [_p for _p in _n["paths"] if isinstance(_p, str)]
sweep(rule_paths_entry_is_one_file, sort=True)

# TWO BUILDERS, ONE FILE, NO ORDER. Sibling droplets sharing a `paths` entry with no blocker
# between them may dispatch CONCURRENTLY onto the same bytes: one overwrites the other, or each
# runs the crate suite while the other is mid-edit and reads a tree neither authored. The seal
# sweep is supposed to catch this, but the seal is an AGENT pass and this is a graph property a
# checker can decide. Only REACHABILITY binds — either direction is a valid ordering.
# `paths` DECLARES WRITE SCOPE, so every droplet carrying one is a writer — an `audit` or
# `probe` droplet that names a file can edit it exactly as a `build` droplet can. Restricting
# this to `kind == "build"` let an audit droplet sharing a file with a build droplet pass
# unflagged. QA twins are handled separately below, against their target's scope.
#
# A SEGMENT counts too. It does not edit anything itself, but its children INHERIT its scope, so
# a segment ordered behind a target without that target's twins puts its future children in the
# same collision. Ancestor/descendant pairs are excluded below — a parent overlapping its own
# child is the normal case, not a contention.
# RESEARCH IS NOT A WRITER. The persona is read-only and its `paths` name what it READS, so counting
# it made every planner that listed its research inputs collide with that research — 367 false pairs
# in one cascade, burying the real ones.
_WRITER_KINDS = ("build", "audit", "probe", "human-verify", "retro", "plan")
_shares = {}


def _ancestors(nid):
    seen, cur = set(), nodes.get(nid, {}).get("parent")
    while cur and cur not in seen:
        seen.add(cur)
        cur = nodes.get(cur, {}).get("parent")
    return seen


def _kin(a, b):
    return b in _ancestors(a) or a in _ancestors(b)


# A COLLISION NEEDS TWO NODES THAT CAN STILL BE DISPATCHED. `complete` is terminal for
# scheduling exactly as `failed` is, so a pair of finished nodes names contention that can
# never happen, and reporting it buries the pairs an author can still act on. The filter is
# PAIRWISE and not a collector skip: a live node sharing a file with a finished one is still
# an unordered writer against bytes it did not author, so that pair stays raised.
def _dispatchable(nid):
    return nodes.get(nid, {}).get("status") not in ("complete", "failed")


def rule_collect_file_owners(_nid, _n):
    if _n.get("kind") not in _WRITER_KINDS:
        return
    if _n.get("structural_type") == "cascade":
        return
    # A `failed` droplet is TERMINAL and will never dispatch, so it cannot contend for a file. It
    # also cannot be ordered against: blocking a live node on a failed one is separately refused as
    # unstartable, and the two rules together make a superseded droplet's file scope unsatisfiable.
    # `blocked` is a human's decision that the node cannot proceed as written; the dispatcher never
    # offers it, so it contends for no file. Counting it made every retired-by-block decomposition
    # collide with the re-cut that replaced it — 44 false collisions in one cascade.
    if _n.get("status") in ("failed", "blocked"):
        return
    for _path in (_n.get("paths") or []):
        _shares.setdefault(_path, []).append(_nid)
sweep(rule_collect_file_owners)
for _path, _owners in sorted(_shares.items()):
    if len(_owners) < 2:
        continue
    for _i, _a in enumerate(sorted(_owners)):
        for _b in sorted(_owners)[_i + 1:]:
            if not _dispatchable(_a) and not _dispatchable(_b):
                continue
            if _b in downstream_of(_a) or _a in downstream_of(_b) or _kin(_a, _b):
                continue
            # THE SEAL ALREADY SEPARATES A PLANNER FROM A BUILDER IN TIME (DL-212): planning
            # COMPLETES tree-wide before any builder dispatches. So a `plan`/`build` pair cannot
            # contend for bytes however their `paths` overlap, and demanding an edge between them
            # is unsatisfiable in the only direction that would help — ordering the PLANNER behind
            # the BUILDER puts it behind the seal, where it can never run. That is the defect a
            # lens found on AP-M in cascade 40, and this rule was pushing every caller toward it.
            # TWO PLANNERS ARE NOT A COLLISION EITHER. A planner writes records, never the file its
            # `paths` names; the bytes are written by the droplets it emits, and those droplets are
            # checked pairwise here once they exist. Demanding a planner-to-planner edge is also
            # forbidden outright (methodology §7.0b: a plan node never blocks a plan node), so the
            # demand could only be met by breaking that rule.
            _kinds = {nodes.get(_a, {}).get("kind"), nodes.get(_b, {}).get("kind")}
            if _kinds in ({"plan", "build"}, {"plan"}):
                continue
            problems.append(
                f"{_a} and {_b}: both build {_path!r} with NO blocker between them — "
                f"they may dispatch concurrently onto the same bytes. Order them, or split "
                f"the file so each owns its own region")

# A NODE'S TWO BUILD-QA TWINS NEED NO ORDER: each lens mutates and runs suites only in its own
# isolated copy (methodology §6.3), so neither observes the other's mutation.

# A builder off the seal's downstream set can dispatch while a plan-QA lens is still open,
# whatever else blocks it. Distance is irrelevant — a builder may inherit the barrier through
# any chain of blockers — so only REACHABILITY binds, never a direct edge.
# Each droplet answers to the seal whose scope CONTAINS it (DL-339): the nearest ancestor that is a
# segment root, else the whole-cascade seal. Nearest wins so a nested segment can seal ahead of the
# segment around it, and a droplet is never contained twice.
_seal_of_root = {r: ss[0] for r, ss in _roots_sealed.items()}
_downstream = {}


def containing_seal(nid):
    seen, cur = set(), nid
    while cur and cur not in seen:
        if cur in _seal_of_root:
            return _seal_of_root[cur]
        seen.add(cur)
        cur = nodes.get(cur, {}).get("parent")
    return seals[0] if len(seals) == 1 else None


def rule_build_is_behind_the_seal(nid, n):
    if n.get("kind") != "build" or n.get("structural_type") != "droplet":
        return
    # A TERMINAL DROPLET CANNOT DISPATCH, so "it may dispatch before planning closes" is FALSE of
    # it and this rule has nothing to protect. The hazard is about SCHEDULING; a `complete` or
    # `failed` droplet's blocker chain is history. Firing here demands that finished work be
    # re-ordered behind a seal minted after it ran — which is either impossible or a lie, and a
    # planner already recorded it as an accepted checker gap rather than adding a meaningless
    # edge to a dead node.
    if n.get("status") in ("complete", "failed") or n.get("superseded_by") in nodes:
        return
    seal = containing_seal(nid)
    if seal is None:
        # With no segment seal the count rule above already named the missing barrier; saying
        # it again per droplet is one cause reported N times.
        if segment_seals:
            problems.append(f"{nid}: build droplet is contained by NO seal scope — it sits under "
                            f"no sealed segment root and the cascade holds no whole-cascade "
                            f"seal, so nothing bars it before planning closes (DL-339)")
        return
    if seal not in _downstream:
        _downstream[seal] = downstream_of(seal)
    if nid not in _downstream[seal]:
        problems.append(f"{nid}: build droplet is not transitively blocked_by the seal "
                        f"{seal!r} — follow its blocked_by chain and the barrier is "
                        f"never reached, so it may dispatch before planning closes (DL-236)")
sweep(rule_build_is_behind_the_seal)

# FORMAT.md: unknown keys are a validation error, not a warning.
KNOWN = set(REQUIRED) | set(PLANNER_FIELDS) | {
    # QA appends its measured size here rather than overwriting `sizing`;
    # the disagreement between the two is the drift signal.
    "sizing_rederived",
    # When the node was planned. Without it nothing can ask whether a droplet's work already landed,
    # and the answer arrives inside a builder instead of before one.
    "created",
    # The successor that took this node's duty. DISTINCT FROM `status`: status says how the node
    # ended, this says who carries on. A `complete` node cannot move to `failed`, so without a
    # separate field a supersession leaves no trace and every counting rule still counts the
    # predecessor — which is how superseding a seal produced two live seals.
    "superseded_by",
    # A terminal refutation whose finding was repaired past DL-237's cap, where no rerun exists.
    # Carries the residual, because nothing has re-graded the tree since the repair.
    "discharged",
    "parent","lens","risky","multiplicity","require_children_complete",
    "target_id","qa_phase","comments","outcome","seams",
}

# seams[] entries must carry all three refs (METHODOLOGY §5.5). Empty list is
# legal; a half-specified seam is not — it is the undefined-term failure that
# made the first planner substitute whole-tree rg scans.
# EMPTY ARRAY LEGAL, KEY ABSENT IS AN ERROR (FORMAT.md:126, :129). The distinction is the whole
# point: `[]` is a planner SAYING there are none, absence is a planner never having been asked. The
# loops below iterate `or []`, so absence reads exactly like the empty case and the seam-deferral
# hunt goes undefined while the run reports GREEN.
def rule_seams_and_unknowns_present(nid, n):
    for k in ("seams", "unknowns"):
        if k not in n:
            problems.append(
                f"{nid}: {k!r} KEY IS ABSENT — an empty array is legal and means 'none'; absence "
                f"means the question was never asked, and every check reads the two the same way "
                f"(FORMAT.md:126,:129)")
sweep(rule_seams_and_unknowns_present)


def rule_seam_carries_three_refs(nid, n):
    for s in n.get("seams") or []:
        if not isinstance(s, dict):
            problems.append(
                f"{nid}: seams entry is {type(s).__name__}, not an object — each entry needs "
                f"producer_ref/consumer_ref/wire_ref (FORMAT.md:127-132)")
            continue
        for k in ("producer_ref", "consumer_ref", "wire_ref"):
            if not s.get(k):
                problems.append(f"{nid}: seam missing '{k}' — all three refs "
                                f"are required (got {sorted(s)})")
sweep(rule_seam_carries_three_refs)


def rule_no_unknown_keys(nid, n):
    for k in n:
        if k not in KNOWN:
            problems.append(f"{nid}: UNKNOWN key '{k}' — not in the FORMAT.md schema")
sweep(rule_no_unknown_keys)

# objective + acceptance BIND EXECUTION, so their file:line refs get the same bar as
# context_blocks[].ref. comments[] EXEMPT: append-only audit trail, records withdrawn claims —
# rewriting it to satisfy a checker is what FORMAT.md forbids.
REPO = pathlib.Path(__file__).resolve().parents[3]
# `\b` cannot open on a dot: backtick and `.` are both non-word, so no boundary exists there and
# a hook or skill path under a dot-directory captures one character late and resolves nowhere.
# The HEAD admits leading `../` and a leading `/` because a ref the pattern never CAPTURES is not
# guarded at all — it skips existence, bounds and containment, and CB_REF already catches both
# shapes. The lookbehind is what stops mid-path false starts and must stay exactly this narrow.
# The body class admits `.` and `/` throughout, so an interior `..` matches; containment is
# `_resolve`'s job, because only the RESOLVED target distinguishes an escape from `docs/../x`.
PROSE_REF = re.compile(
    r"(?<![\w./-])((?:/|(?:\.\.?/)+|\.(?=\w))?[A-Za-z0-9_][A-Za-z0-9_./-]*"
    r"\.(?:rs|md|json|py|toml|ya?ml)):(\d+)")

def _nlines(p: pathlib.Path) -> int:
    return len(p.read_text(errors="replace").splitlines())


def _contained(p: pathlib.Path) -> bool:
    """Is <p>'s RESOLVED target inside REPO?

    A path found UNDER the repo still escapes it: a symlink in the tree can point at a
    binary outside it, and `_nlines` will happily count it. Only resolution separates that
    from `docs/../SPEC.md`, which carries `..` and is legitimately inside.

    Decided by filesystem IDENTITY, never by string prefix: this filesystem is
    case-insensitive, so a lowercased absolute root opens the real in-repo file while a
    prefix test calls it an escape. Casefolding is the wrong repair — it would judge an
    OUTSIDE path inside, the direction a prefix test at least fails safe on.

    A path that does not exist is answered by its nearest existing ancestor, so a missing
    repo file reports MISSING while a missing outside file still escapes.
    """
    repo = REPO.stat()
    q = p.resolve()
    for anc in (q, *q.parents):
        try:
            st = anc.stat()
        except OSError:
            continue
        if (st.st_dev, st.st_ino) == (repo.st_dev, repo.st_ino):
            return True
    return False

# VENDORED AND GENERATED TREES ARE NOT CANDIDATES, and excluding them is a CORRECTNESS fix before it
# is a speed one: a bare `FR.json` was reported AMBIGUOUS against two copies inside `app/node_modules`
# that no record could ever be citing, so the finding named the wrong problem. It is also what made
# the checker unrunnable — `rglob` over `node_modules` for a name as common as `lib.rs` pushed one
# cascade past a 120s timeout, and a checker that does not finish is a SILENT SKIP at a pre-dispatch
# gate. Genuine ambiguity survives: `lib.rs` still matches every crate we own.
_PRUNED = {".git", "target", "node_modules", "graphify-out", "test-results",
           "dist", ".venv", "__pycache__", ".pnpm-store"}


@functools.lru_cache(maxsize=None)
def _resolve(name: str) -> tuple[str, object]:
    """-> ('ok', nlines) | ('ambiguous', [cands]) | ('escapes', None) | ('missing', None).

    MEMOIZED on `name`, which is its only input: the same basename is cited by many records, and
    each miss walked the whole tree again.

    A bare basename resolves only by UNIQUE repo match. Ambiguity is a FINDING, not a pass:
    this repo has two `apply.rs` and two `contract.rs`, and t0-eviction is *about* one of them.

    Containment is decided on the RESOLVED target, never by string-matching `..`:
    `docs/../SPEC.md` carries `..` and is legitimately inside, so a textual ban rejects a
    real anchor while `.claude/../../x.md` still reads a file the repo does not own.
    """
    p = REPO / name
    if not _contained(p):
        return "escapes", None
    if p.is_file():
        return "ok", _nlines(p)
    if "/" in name:
        return "missing", None
    cands = [c for c in REPO.rglob(name)
             if c.is_file() and not (_PRUNED & set(c.parts))]
    inside = [c for c in cands if _contained(c)]
    if cands and not inside:
        return "escapes", None
    if len(inside) == 1:
        return "ok", _nlines(inside[0])
    if len(inside) > 1:
        return "ambiguous", sorted(str(c.relative_to(REPO)) for c in inside)[:4]
    return "missing", None

def _token_head(text: str, i: int) -> bool:
    """Does the capture at <i> START a whole prose token?

    A capture glued to a longer run is a PARTIAL path: `/tmp/foo+SPEC.md` yields `SPEC.md`,
    which resolves to the real in-repo file and certifies an OUTSIDE anchor GREEN. A missed
    ref is an unchecked ref; a wrong bind is a false confirmation, so the partial is
    DISCARDED, silently — prose scanning is best-effort and a path-like string the pattern
    cannot parse is not a defect in the record.

    `(` opens the boundary set because a parenthetical citation is prose, not a path prefix.
    """
    return i == 0 or text[i - 1] in " \t\r\n'\"`("


def _token_tail(text: str, j: int) -> bool:
    """Does the capture ENDING at <j> stop at a whole prose token?

    `SPEC.md:999999junk` is not a citation, yet it yields a real file and a line number and
    REDs the record for a stale anchor nobody wrote. Same wrong-bind class as a head
    truncation, same silent DISCARD.

    Only a word character breaks the boundary. `\\d+` is greedy so no digit can follow, and
    trailing punctuation carries real citations — a full stop, a comma, a closing paren, and
    the `:200-204` range style this repository writes constantly — which must stay checked.
    """
    return j >= len(text) or not (text[j].isalnum() or text[j] == "_")


_RANGE_TAIL = re.compile(r"-(\d+)")


def _range_tail(text: str, m: "re.Match") -> "re.Match | None":
    """-> the `-M` closing the citation at <m> | None when the citation names ONE line.

    ONE COPY OF THE RANGE PREDICATE, shared by both rules that read a range. Two copies drift
    apart under any widening of `_RANGE_TAIL`, and one citation is then judged on two different
    windows by the resolution rule and the claim rule.

    A tail failing the token boundary is not a range — `:10-99999junk` is the same wrong-bind
    `_token_tail` already discards, and reading it as a range would red a citation nobody wrote.
    """
    tail = _RANGE_TAIL.match(text, m.end())
    return None if tail is None or not _token_tail(text, tail.end()) else tail


def _range_end(text: str, m: "re.Match") -> int:
    """-> the LAST line the citation at <m> names; its start line when it names one line.

    A RANGE IS TWO LINE NUMBERS AND `PROSE_REF` CAPTURES ONLY THE FIRST. Bounds-checking the
    start alone leaves `x.rs:10-99999` on a 50-line file reported by NO rule: the claim rule
    skips any citation it cannot bound, deferring the whole range to this one.
    """
    tail = _range_tail(text, m)
    return int(m.group(2)) if tail is None else int(tail.group(1))


def rule_prose_refs_resolve(nid, n):
    prose = [("objective", n.get("objective") or "")]
    prose += [("acceptance", a) for a in (n.get("acceptance") or []) if isinstance(a, str)]
    for field, text in prose:
        for ref, line, last in sorted({(m.group(1), int(m.group(2)), _range_end(text, m))
                                       for m in PROSE_REF.finditer(text)
                                       if _token_head(text, m.start())
                                       and _token_tail(text, m.end())}):
            status, info = _resolve(ref)
            if status == "ambiguous":
                cands = info if isinstance(info, list) else []
                problems.append(f"{nid}: {field} cites bare '{ref}:{line}' — AMBIGUOUS, "
                                f"{len(cands)}+ files match ({', '.join(cands)}). Qualify the "
                                f"path; a name that resolves nowhere in particular is unverifiable")
            elif status == "escapes":
                problems.append(f"{nid}: {field} cites '{ref}:{line}' — ESCAPES THE REPOSITORY: "
                                f"its '..' segments resolve outside {REPO.name}/, so whatever it "
                                f"reads is not a repo anchor. Not a missing file — a wrong root")
            elif status == "missing":
                problems.append(f"{nid}: {field} cites '{ref}:{line}' — NO SUCH FILE")
            elif isinstance(info, int) and max(line, last) > info:
                # ONE report for one citation, whichever end is past EOF: a range whose start
                # and end both overrun is one stale anchor, not two.
                shown = f"{ref}:{line}" if last == line else f"{ref}:{line}-{last}"
                problems.append(f"{nid}: {field} cites '{shown}' but that file has only "
                                f"{info} lines — stale prose anchor")
sweep(rule_prose_refs_resolve)

# context_blocks[].ref with anchor_state 'existing' MUST resolve. The block above always claimed
# these got "the same bar" as prose; nothing enforced it, so a ref could point PAST EOF and the gate
# still returned GREEN. Measured 2026-08-12: a seal lane found `MVP_DECISIONS_LOG.md:8062` cited as
# 'existing' in four records against an 8038-line file, plus ten more whose bytes contradicted their
# label. anchor_state 'new' is EXEMPT by definition — it names something the node will CREATE.
# A whole-FILE or whole-DIRECTORY ref is legitimate (a fixture PDF, a dylib, a methodology doc) —
# it is checked for EXISTENCE only. A line ref is additionally bounds-checked. Binary and
# unknown-extension targets are never line-counted.
CB_REF = re.compile(r"^(.+?)(?::(\d+)(?:-(\d+))?)?$")

# `.` never spans a newline and `$` stops at one, so a ref carrying an interior newline matches
# NOTHING and every check keyed on this pattern skips it in silence — the same unverifiable-green
# the ref-less block already proved is worse than a wrong answer.
_REF_SHOWN = 160
# str.strip() knows only the ASCII/Unicode SPACE classes. A zero-width joiner or a BOM is invisible
# in an editor and survives it, so a needle made only of those measures as present bytes and
# certifies whatever range it is pointed at. Spelled as escapes: a literal here is unreadable in
# every editor, which is the property that made these worth screening in the first place.
_INVISIBLE = "".join(map(chr, (0x200B, 0xFEFF, 0x2060)))


def _bare(s: str) -> str:
    """-> <s> with whitespace AND the invisible code points an editor cannot show, stripped."""
    return s.strip().strip(_INVISIBLE).strip()


def _shown(s: str) -> str:
    """-> <s> rendered for a message, capped on the display budget and SAYING it was capped.

    A silent cut reads as the whole value, so its author re-derives against a string the record
    does not carry. `repr` because a ref with a stray space or a control character is otherwise
    indistinguishable from a clean one in the line that reports it.
    """
    return (repr(s) if len(s) <= _REF_SHOWN
            else f"{s[:_REF_SHOWN]!r}+{len(s) - _REF_SHOWN} more chars")


@functools.lru_cache(maxsize=None)
def _basename_hit(name: str):
    """First contained file matching a BARE basename, or None.

    MEMOIZED AND PRUNED, and both halves are load-bearing rather than tuning. Measured on one
    cascade: the un-memoized `rglob` under this call made **716,044 `scandir` syscalls** and cost
    **97 of the run's 130 seconds**, pushing the checker past the 120s ceiling a lens gave it — and a
    checker that does not finish is a SILENT SKIP at a pre-dispatch gate, which is the one failure
    mode worse than a red one. The bare-name path is also the ONLY caller that walks the tree, so
    every citation qualified with a directory pays nothing here.

    Returns None rather than raising: `next()` on an empty generator raised `StopIteration` out of a
    rule, which aborts the whole verdict over one unresolvable citation that another rule already
    reports by name.
    """
    for c in REPO.rglob(name):
        if c.is_file() and not (_PRUNED & set(c.parts)) and _contained(c):
            return c
    return None


def _anchor_miss(name: str, start: int, last: int, want: str) -> str | None:
    """-> what lines <start>-<last> of <name> ACTUALLY say | None when <want> is in them.

    Existence and bounds cannot see MEANING. A ref that resolves and sits in range still
    points at whatever a sibling edit moved under it, which is how four records in one day
    cited code they never touched. `anchor_text` is OPTIONAL: a record that carries none
    keeps exactly the existence+bounds bar, so the field costs no migration.
    """
    p = REPO / name
    if not p.is_file():
        p = _basename_hit(name)
        if p is None:
            return None
    seg = p.read_text(errors="replace").splitlines()[start - 1:last]
    return None if want in "\n".join(seg) else " | ".join(s.strip() for s in seg)[:160]

def _anchor_text_unusable(nid: str, ref: str, cb: dict) -> str | None:
    """-> why cb's anchor_text can never be COMPARED | None when comparable or absent.

    Absent key = no claim, zero migration. Present = the author believes the lines are
    enforced, so any value the comparison silently drops is an anchor nothing checks.
    """
    if "anchor_text" not in cb:
        return None
    at = cb["anchor_text"]
    if not isinstance(at, str):
        return (f"{nid}: context_block cites '{ref}' with anchor_text of type "
                f"{type(at).__name__} — only a str is comparable against the cited lines")
    # Falsiness is narrower than the reason: a lone space is a substring of nearly every
    # range, so it certifies whatever it is pointed at exactly as "" does.
    # Truncated on the same budget the miss message uses: the offending value is unbounded
    # author text, and one long enough to bury every other line drowns the run it is reported in.
    if not _bare(at):
        return (f"{nid}: context_block cites '{ref}' with an EMPTY anchor_text "
                f"({at[:_REF_SHOWN]!r} leaves nothing after stripping) — it matches every range, so "
                f"it enforces nothing. Give it the bytes it must find, or drop the field")
    return None


def rule_existing_anchor_resolves(nid, n):
    for cb in n.get("context_blocks") or []:
        if cb.get("anchor_state") != "existing":
            continue
        ref = cb.get("ref")
        if not isinstance(ref, str) or not ref.strip():
            continue
        m = CB_REF.match(ref.strip())
        if m is None:
            problems.append(
                f"{nid}: context_block ref={ref[:_REF_SHOWN]!r} is UNPARSEABLE as "
                f"'path' or 'path:start-end' — an embedded newline is the usual cause. Nothing "
                f"resolves it, so existence, bounds, emptiness and the anchor_text comparison "
                f"all skip it in silence. Put the ref on one line")
            continue
        name, start, end = m.group(1), m.group(2), m.group(3)
        target = REPO / name
        if start is None:
            # whole-file / whole-directory anchor: existence, on a CONTAINED target
            cands = [target] if target.exists() else (
                [c for c in REPO.rglob(name) if ".git" not in c.parts]
                if "/" not in name else [])
            inside = [c for c in cands if _contained(c)]
            if not _contained(target) or (cands and not inside):
                problems.append(f"{nid}: context_block cites '{ref}' — ESCAPES THE REPOSITORY: "
                                f"its '..' segments resolve outside {REPO.name}/, so whatever it "
                                f"reads is not a repo anchor. Not a missing file — a wrong root")
            elif len(inside) != 1:
                problems.append(f"{nid}: context_block cites '{ref}' — NO SUCH PATH")
            if "anchor_text" in cb:
                problems.append(f"{nid}: context_block cites '{ref}' carrying anchor_text — a "
                                f"whole-file/whole-directory ref has no line range to read, so "
                                f"the field is never compared. Cite lines, or drop anchor_text")
            continue
        # THE END ONLY, where the prose rule bounds `max(start, end)`. DECLARED, not aligned: a
        # `ref` is also the READING WINDOW `_anchor_miss` opens below, so start and end carry a
        # second job here that a bounds-driven `max` would silently redefine. The gap the asymmetry
        # leaves is one shape — a REVERSED range whose start alone overruns — which is a malformed
        # ref, not a stale anchor, and belongs to whatever rule diagnoses shape.
        last = int(end) if end else int(start)
        unusable = _anchor_text_unusable(nid, ref, cb)
        if unusable is not None:
            problems.append(unusable)
        status, info = _resolve(name)
        if status == "ambiguous":
            cands = info if isinstance(info, list) else []
            problems.append(f"{nid}: context_block cites bare '{ref}' — AMBIGUOUS, "
                            f"{len(cands)}+ files match ({', '.join(cands)}). Qualify the path")
        elif status == "escapes":
            problems.append(f"{nid}: context_block cites '{ref}' — ESCAPES THE REPOSITORY: its "
                            f"'..' segments resolve outside {REPO.name}/, so whatever it reads "
                            f"is not a repo anchor. Not a missing file — a wrong root")
        elif status == "missing":
            problems.append(f"{nid}: context_block cites '{ref}' — NO SUCH FILE")
        elif isinstance(info, int) and last > info:
            problems.append(f"{nid}: context_block cites '{ref}' but that file has only {info} "
                            f"lines — anchor_state='existing' that does not resolve is a FAIL, "
                            f"never a note (METHODOLOGY §11.1b)")
        elif isinstance(cb.get("anchor_text"), str) and _bare(cb["anchor_text"]):
            # Compare the same stripped bytes the emptiness rule ruled on, or padding an
            # author cannot see reads as a mis-anchored ref and sends them to re-derive a
            # line that was correct. Stripping the NEEDLE can only accept more.
            want = _bare(cb["anchor_text"])
            got = _anchor_miss(name, int(start), last, want)
            if got is not None:
                # The SEARCHED needle, never the raw field: naming bytes the run did not look
                # for sends the author to re-derive against a string that was never compared.
                problems.append(f"{nid}: context_block cites '{ref}' expecting "
                                f"{want[:_REF_SHOWN]!r}, but those lines say {got!r} — the ref "
                                f"resolves and is in range while pointing at code it does not "
                                f"describe. RE-DERIVE the line, or correct the anchor_text")
sweep(rule_existing_anchor_resolves)

# A CONTEXT BLOCK IS A POINTER. With no usable `ref` there is no location to resolve, so every
# check above skips it and the block reaches the end of validation with NOTHING reported — not even
# the missing key. Measured: a block carrying an anchor_text and no ref at all certified GREEN, as
# did one whose ref was three spaces. Unverifiable by construction is worse than wrong: the author
# reads the green as their anchor being enforced.
#
# anchor_state 'new' names bytes the node will CREATE, so an anchor_text on it can never be
# compared against anything. The pair is contradictory rather than merely unused, and the same
# probe found it silent too.
def rule_context_block_has_a_ref(nid, n):
    for cb in n.get("context_blocks") or []:
        ref = cb.get("ref")
        if not isinstance(ref, str) or not ref.strip():
            problems.append(
                f"{nid}: context_block has no usable ref (got {ref!r}) — nothing resolves it to a "
                f"location, so every anchor check skips it silently. Give it 'path' or "
                f"'path:start-end', or drop the block")
        if cb.get("anchor_state") == "new" and "anchor_text" in cb:
            problems.append(
                f"{nid}: context_block ref={ref!r} is anchor_state 'new' yet carries anchor_text — "
                f"a not-yet-written symbol has no bytes to match, so the field is never compared. "
                f"Drop anchor_text, or set anchor_state 'existing' if those lines already exist")
sweep(rule_context_block_has_a_ref)

# A LINE-NUMBERED REF WITH NO anchor_text RESOLVES AND IS IN RANGE WHILE SAYING NOTHING ABOUT WHAT
# IT POINTS AT. Measured over the whole corpus: every anchored ref still resolved and no unanchored
# one did, and the labels reading RE-DERIVE drifted at the same rate as the rest — a convention that
# depends on an author remembering is not a mechanism.
#
# ADVISORY, never a FAIL. The rule would redden most directories the day it shipped, and a rule that
# reds everything at once stops being read; wiring a judgement to an exit code also teaches authors
# to phrase around the checker rather than fix the anchor.
#
# SCOPED TO RECORDS THAT CAN STILL DISPATCH. The rule exists so a builder sent to a citation arrives
# at what the citation claims; a complete or failed node dispatches nobody, so its refs are
# historical record rather than a hazard, and the duty there is unpayable.
#
# A whole-FILE ref is exempt — it has no line range to compare — and anchor_state 'new' names bytes
# that do not exist yet. Both are already REJECTED for carrying an anchor_text, so demanding one
# here would make the two rules contradict each other.
def rule_existing_line_ref_is_anchored(nid, n):
    if n.get("status") in ("complete", "failed"):
        return
    for cb in n.get("context_blocks") or []:
        if cb.get("anchor_state") != "existing" or "anchor_text" in cb:
            continue
        ref = cb.get("ref")
        if not isinstance(ref, str) or not ref.strip():
            continue
        m = CB_REF.match(ref.strip())
        if m is None or m.group(2) is None:
            continue
        # Says only what THIS rule knows. Resolution and bounds are decided by the rule above and
        # this one returns before either, so claiming them here would report one cause on two
        # lines and assert a second thing on a ref that may satisfy neither.
        advisories.append(
            f"{nid}: context_block cites {_shown(ref)} with NO anchor_text — nothing checks the "
            f"cited lines still say what the record read when it cited them. "
            f"Add a short distinctive substring of those lines as `anchor_text`")
sweep(rule_existing_line_ref_is_anchored, sort=True)

# A PROSE CITATION IS BOUNDS-CHECKED AND NEVER MEANING-CHECKED, AND THAT IS WHERE THE DRIFT LIVES.
# Measured against real bytes across two cascades: roughly 194 of 227 file:line citations no longer
# point at what they claim, and about 170 of those sit in prose, invisible to a green run. These
# records are ACTED ON WITHOUT RE-DERIVATION, so a false citation is worse than a missing one — it
# sends a builder somewhere WITH CONFIDENCE, and eight of the drifted names no longer exist at all.
#
# ADVISORY, exit code untouched, on the precedent at the head of this file. ~85% of prose citations
# have drifted, so a FAIL would red every cascade at once and block every seal, and a rule that reds
# everything stops being read.
#
# SCOPED TO objective AND acceptance — the pair that BINDS EXECUTION, and the same pair the
# resolution rule reads. `validation_plan` names commands rather than cited code, and `comments[]`
# is the append-only audit trail whose withdrawn claims are SUPPOSED to stay wrong; neither is in
# scope. SCOPED TO DISPATCHABLE RECORDS for the reason the anchor advisory is: a complete or failed
# node sends nobody anywhere.
#
# RESOLUTION AND BOUNDS REMAIN THE RESOLUTION RULE'S BUSINESS, and a ref failing either is skipped
# here — one cause must not produce two lines. That is also what keeps a deliberately synthetic
# fixture literal quiet: a path that does not exist is a missing path, never a drifted anchor.

# A clause boundary. Without it the search reaches into the sentence next door and binds a name the
# author never put beside this citation, which is a false accusation rather than a missed one.
_SENTENCE = re.compile(r"[.;!?](?=\s)|\n")
# A backticked run, or a bare identifier with an optional `::` path and call parens.
_WORD = re.compile(r"`([^`\n]+)`|([A-Za-z_][A-Za-z0-9_]*(?:::[A-Za-z0-9_]+)*(?:\(\))?)")
# Words that JOIN a name to its citation and assert nothing themselves, so the scan steps over them.
_JOINERS = {"at", "in", "on", "of", "the", "a", "an", "and", "is", "are", "to", "from", "see",
            "line", "lines", "per", "its", "it", "this", "that", "these", "those", "which"}
# Interior camel: every capital past the first opens a run of at least one letter or digit, and the
# leading lookahead demands that SOME capital run reach a lower-case letter. A token whose every run
# is capitals-and-digits is the acronym-plus-tag a backlog item or a cascade id is spelled in —
# `AF7`, `E4C0`, `MV3` — and the file beside it is never going to contain one, so binding it accuses
# a citation whose claim is a TAG. Demanding the lower-case letter of EVERY run instead would
# silence the `U32` of `NonZeroU32` and the `U64` of `AtomicU64`, which are names: one run reaching
# a letter is what separates a name from a tag. `SQLite`, `INSERTs`, `POSTs` and `Default` stay
# English — a capital opening NOTHING is not a run.
_CAMEL = re.compile(r"(?=[A-Za-z0-9]*[A-Z][0-9]*[a-z])[A-Za-z][a-z0-9]*(?:[A-Z][a-z0-9]+)+")
# Whitespace is a phrase, `/` is a path, and a LONE `:` is a `path:line` — none of them a name.
# A doubled `::` is the one colon a name carries, so the lookarounds must stay exactly this narrow.
_NOT_A_NAME = re.compile(r"\s|/|(?<!:):(?!:)")
_JOINER_HOPS = 3


def _code_shaped(run: str) -> bool:
    """Does <run> read as a code NAME rather than as English prose or a path?

    ONE TEST, TAKEN BY EVERY CANDIDATE WHATEVER INTRODUCED IT. A word after a declaration keyword
    and a run inside backticks take it too, or English words and file paths bind as names and the
    rule accuses citations whose own quoted bytes prove them right: `struct opens`, `enum
    docstring`, a backticked `TP-2-A.json:51`, a backticked `now`, and the `rs` of a preceding
    `mod.rs:109` seeding the citation beside it in a comma list.
    """
    if not run or _NOT_A_NAME.search(run):
        return False
    body = run[:-2] if run.endswith("()") else run
    return (run.endswith("()") or "_" in body or "::" in body
            or _CAMEL.fullmatch(body) is not None)


def _named_token(seg: str, backwards: bool) -> str | None:
    """-> the nearest CODE NAME in <seg> | None when the nearest words are ordinary prose.

    An English word is not a claim, or a citation followed by 'claiming a symbol' would assert
    that its lines say 'claiming'.

    THE FALSE-ACCUSATION CLASS THAT REMAINS, and it is why this rule is advisory: an English word
    written in a code SHAPE still binds — a lone `_` or `()` is enough, and a proper noun spelled
    like a type does it too. A record whose citation is byte-correct is then told to re-derive a
    correct line, so an advisory here is a question, never a finding.

    The first non-joiner word DECIDES. Scanning past a word that fails the test would reach a
    name from a different clause of the same sentence.
    """
    toks = list(_WORD.finditer(seg))
    hops = 0
    for k in (range(len(toks) - 1, -1, -1) if backwards else range(len(toks))):
        quoted, bare = toks[k].group(1), toks[k].group(2)
        if quoted is None and bare.lower() in _JOINERS:
            hops += 1
            if hops > _JOINER_HOPS:
                return None
            continue
        run = quoted if quoted is not None else bare
        return run if _code_shaped(run) else None
    return None


def _prose_claim(text: str, i: int, j: int) -> str | None:
    """-> the name the SAME sentence puts beside the citation spanning <i>:<j> | None.

    WHAT THIS RULE CANNOT CATCH, stated because a coverage claim wider than the mechanism stops
    the search for the drift it misses. A citation with NO name beside it — `bounds-checks the
    refs` following a path, the commonest shape in these records — carries no extractable claim
    and is NEVER advised. Neither is a name the author put in an adjacent SENTENCE, a name
    spelled in ordinary words, or a claim about what the lines MEAN rather than which bytes they
    contain. A run holding whitespace, a `/` or a lone `:` is a phrase or a path and is thrown out
    BEFORE any shape is tried, so a backticked `foo_bar/baz.rs` is silent though it carries a `_`.
    Past that gate the shape test is FOUR alternatives — a `_`, a `::`, trailing call parens,
    interior camel — and ANY ONE of them binds, so `HTTP::GET`, `AF7_MAX` and `AF7()` are all names
    here whatever their capitals do. The camel alternative alone binds a token that opens with a
    letter, carries at least one capital past that head run and gives EVERY such capital a run of at
    least one lower-case letter or digit, and lets SOME capital reach a lower-case letter past any
    digits — the leading capital counts, which is why `NonZeroU32` and `AtomicU64` are names. Two
    shapes fall outside it and stay silent: a token whose every capital run is capitals-and-digits,
    `AF7`, `E4C0`, `MV3`, `FE3B`, `HTTP2`, `G12`, and `fpsP95` whose lower-case head run is no
    capital run at all; and a token carrying two ADJACENT capitals PAST ITS HEAD, which `crates/` and
    `app/src` are full of — `ToolUIPart`, `NotAGitRepo`, `encodeURIComponent`, `WebGL2`. A LEADING
    pair is not adjacency here: the head run is allowed to be empty and the second capital opens a run
    of its own, so `BTreeMap` and `IPv4` are names. The rule catches
    drift where a record writes a CODE-SHAPED name next to a line number; it says nothing else,
    and silence certifies nothing.

    LEFT ADJACENCY WINS, because `emit_report at x.rs:12` is the shape authors write; the right
    side is the fallback for `x.rs:12 emit_report`. A citation in backticks has no left neighbour: the
    opening backtick belongs to the citation, not to a name.
    """
    if i == 0 or text[i - 1] != "`":
        seg = text[:i]
        cut = max((mm.end() for mm in _SENTENCE.finditer(seg)), default=0)
        left = _named_token(seg[cut:], backwards=True)
        if left is not None:
            return left
    rest = text[j + 1:] if text[j:j + 1] == "`" else text[j:]
    stop = _SENTENCE.search(rest)
    return _named_token(rest[:stop.start()] if stop else rest, backwards=False)


def rule_prose_ref_matches_its_claim(nid, n):
    """Advise where the cited lines do not carry the code-shaped name written beside them.

    THE `::` TAIL RETRY BELOW ACCEPTS MORE AND CAN NEVER ACCUSE, so it is a hole as well as a
    guard: a `Foo::new()` claim is satisfied by ANY `new()` in range, `Bar::new()` included.
    Missing that drift is the price of not accusing every correctly-qualified citation the
    corpus writes, which is the direction a rule survives.
    """
    if n.get("status") in ("complete", "failed"):
        return
    prose = [("objective", n.get("objective") or "")]
    prose += [("acceptance", a) for a in (n.get("acceptance") or []) if isinstance(a, str)]
    seen = set()
    for field, text in prose:
        for m in PROSE_REF.finditer(text):
            if not _token_head(text, m.start()) or not _token_tail(text, m.end()):
                continue
            name, start = m.group(1), int(m.group(2))
            status, info = _resolve(name)
            if status != "ok" or not isinstance(info, int):
                continue
            # PROSE_REF stops at the first line number, so the `-M` of a range is re-derived here
            # or a `:40-60` citation would be judged on line 40 alone. The tail match itself is
            # needed too: the claim sits AFTER the whole citation, `-60` included.
            tail = _range_tail(text, m)
            last = _range_end(text, m)
            # A CITATION THIS RULE CANNOT BOUND IS SKIPPED WITHOUT A WORD, and two shapes reach no
            # rule's FINDING: an in-bounds REVERSED range, `x.py:50-10`, and a zero line, `x.py:0`.
            # Nothing names a window there, so a name beside one draws no claim advisory. Reading
            # `50-10` as `10-50` would invent a window the author did not write, and the resolution
            # rule sees only what overruns EOF. An overrun is its finding, and one cause is one
            # line. Skipped HERE is not listed everywhere else: `rule_collect_unanchored_citations`
            # reaches both shapes only on a `build` or `plan` record that is not `failed`, and only
            # where no context_block already covers the cited line — `_covers` widens every block
            # span by `_ANCHOR_SLACK` and a whole-file block covers everything, so a `:0` is
            # discharged by any span starting that near the top. Off those records, invisible.
            if start < 1 or last < start or last > info:
                continue
            claim = _prose_claim(text, m.start(), tail.end() if tail else m.end())
            if claim is None:
                continue
            got = _anchor_miss(name, start, last, claim)
            # A QUALIFIED NAME IS THE SAME NAME. `Type::method()` is how a record refers to a
            # method the file declares bare, so a literal compare accuses a correct citation —
            # measured on real records. Retrying the tail can only ACCEPT more, never accuse.
            if got is not None and "::" in claim:
                got = _anchor_miss(name, start, last, claim.rsplit("::", 1)[-1])
            if got is None:
                continue
            ref = f"{name}:{start}" + (f"-{last}" if last != start else "")
            # One sentence may cite the same lines for the same name twice; the drift is one fact.
            if (field, ref, claim) in seen:
                continue
            seen.add((field, ref, claim))
            advisories.append(
                f"{nid}: {field} cites {_shown(ref)} beside {_shown(claim)}, but those lines say "
                f"{got!r} — the citation resolves and sits in range while the name written next "
                f"to it is not in the bytes. RE-DERIVE the line, or correct the name")
sweep(rule_prose_ref_matches_its_claim, sort=True)

# A CITATION NOTHING ANCHORS IS A POINTER NOBODY RE-DERIVES. Every rule above validates
# anchor_state INSIDE context_blocks, so a record whose blocks are EMPTY has nothing to validate
# and passes however many lines its objective and acceptance cite. That vacuum is the mechanism
# behind a false anchor: a cited line resolves and sits in range while pointing at code the record
# never touched, and with no block naming the file nothing in this run re-derives it.
#
# SCOPED TO file:line, the one citation class this file can RESOLVE. A dotted bare word is prose
# far more often than a path, and a rule that cannot tell the two apart is worse than no rule.
# Unresolvable refs are excluded: the prose loop above already reports them, and one cause must
# not produce two lines.
#
# Matched on the RANGE where the anchor carries one. A block naming a file and nothing else claims
# the whole file and discharges every line of it; a block naming `path:N` or `path:N-M` claims those
# lines, and a citation outside them is re-derived by nobody. Measured: one anchor forty lines away
# discharged twelve citations, so file-level matching certified exactly the false anchors the rule
# exists to catch.
_ANCHOR_SHOWN = 8
# A RANGE IS A READING WINDOW, NOT A BOUNDING BOX. Whoever opens `:40-60` reads the lines either
# side of it, and an edit shifting a boundary by one or two must not convert a live anchor into a
# backlog entry. Wide enough to absorb that drift, an order of magnitude narrower than the gap the
# exemplar carried, so it cannot swallow a genuinely wrong anchor.
_ANCHOR_SLACK = 5


def _cb_span(ref: str) -> tuple[str, tuple[int, int] | None]:
    """-> (file, (first, last)) | (file, None) for a whole-file ref.

    An unparseable ref is charged to the rule that DIAGNOSES it, so here it degrades to a
    whole-file claim rather than raising — an exception charged to this rule reports a
    citation-coverage failure for a ref whose real defect is its shape.
    """
    m = CB_REF.match(ref.strip())
    if m is None:
        return ref.strip(), None
    name, start, end = m.group(1), m.group(2), m.group(3)
    return name, None if start is None else (int(start), int(end or start))


def _covers(spans: list, line: int) -> bool:
    return any(s is None or s[0] - _ANCHOR_SLACK <= line <= s[1] + _ANCHOR_SLACK for s in spans)


@functools.lru_cache(maxsize=None)
def _cite_key(name: str) -> str:
    """Filesystem identity of <name>, so a bare basename and its qualified path are ONE file.

    A string compare would call `apply.rs` and `crates/.../apply.rs` different files and
    demand an anchor the record already carries.
    """
    p = REPO / name
    if p.is_file():
        return str(p.resolve())
    if "/" not in name:
        c = [x for x in REPO.rglob(name)
             if x.is_file() and ".git" not in x.parts and "target" not in x.parts]
        if len(c) == 1:
            return str(c[0].resolve())
    return name


_backlog, _cites = [], 0


def rule_collect_unanchored_citations(nid, n):
    """Report every objective/acceptance citation no context_block RANGE covers.

    Escape hatch for the listing cap is the `--anchor-all` FLAG, never an environment
    variable: `.claude/hooks/subagent_gate.py` denies an env assignment before an exempt
    script, so an env switch is unreachable to the personas that read the backlog.

    `qa-` twins are EXEMPT, and graded through their targets. A twin's objective and
    acceptance are REGENERATED from the record it grades, citations included, so the
    anchor duty for those bytes is already owed by that record; billing it twice makes a
    correct repair red until two records are edited, and the twin has no scope to anchor
    from. RESIDUAL, stated because it is real: a citation a twin adds of its OWN, in a
    hunt instruction, is checked by nothing here.
    """
    global _cites
    # `plan` and `build` are the kinds whose text BINDS execution. A failed droplet is terminal
    # and can never be re-anchored, so the duty is unpayable there.
    if n.get("kind") not in ("build", "plan") or n.get("status") == "failed":
        return
    anchored: dict[str, list] = {}
    for cb in n.get("context_blocks") or []:
        if not isinstance(cb.get("ref"), str) or not cb["ref"].strip():
            continue
        name, span = _cb_span(cb["ref"])
        anchored.setdefault(_cite_key(name), []).append(span)
    loose = set()
    _prose = [("objective", n.get("objective") or "")]
    _prose += [("acceptance", a) for a in (n.get("acceptance") or []) if isinstance(a, str)]
    for field, text in _prose:
        for m in PROSE_REF.finditer(text):
            if not _token_head(text, m.start()) or not _token_tail(text, m.end()):
                continue
            if _resolve(m.group(1))[0] != "ok":
                continue
            spans = anchored.get(_cite_key(m.group(1)), [])
            if _covers(spans, int(m.group(2))):
                continue
            # The ranges that DO exist are named: without them the author reads a file nobody
            # anchored and adds a duplicate block, repairing the wrong half of the finding.
            near = ", ".join(f"{s[0]}" if s[0] == s[1] else f"{s[0]}-{s[1]}"
                             for s in sorted(spans))
            loose.add((field, f"{m.group(1)}:{m.group(2)}",
                       f" — anchored only at {near}" if near else ""))
    if loose:
        _backlog.append((nid, sorted(loose)))
        _cites += len(loose)
sweep(rule_collect_unanchored_citations, sort=True)

if _backlog:
    # ONE ENTRY PER DIRECTORY, so the backlog is a number a reader acts on. Per-node lines put
    # thousands of near-identical failures in front of every other verdict in the run, and a
    # report nobody reads enforces nothing. Truncation is EXPLICIT and its remainder counted —
    # a silent cap here would hide exactly the size this entry exists to state.
    # TOTAL, never "newly firing": a baseline is measurable only while the rule is new, and the
    # number stops meaning anything the moment backfill starts moving it.
    _show = len(_backlog) if ANCHOR_ALL else _ANCHOR_SHOWN
    _lines = [f"      {nid}: {field} cites '{ref}'{why}"
              for nid, loose in _backlog[:_show] for field, ref, why in loose]
    _rest = len(_backlog) - min(_show, len(_backlog))
    problems.append(
        f"UNANCHORED CITATIONS in {d}: TOTAL {len(_backlog)} node(s), {_cites} citation(s) cite "
        f"bytes NO context_block range covers, so nothing re-derives them and every anchor rule "
        f"skips the record. Anchor each with `node.py anchor`:\n" + "\n".join(_lines)
        + (f"\n      +{_rest} further node(s) not listed — --anchor-all lists every one"
           if _rest else ""))

# A SPLIT VERDICT IS NOT A PASS. Measured: two oracles were closed with proof SUPPORTED and
# falsification REFUTED on the same contract, and an executed mutant later proved both defective —
# the falsification twin had named the exact failure mode first. Asymmetric twins exist so one can
# refute the other; taking the half that agrees discards the instrument.
SEALING_VERDICTS = {"supported", "sealed", "sealed-pre-fork", "supported-pre-fork",
                    "hypothesis-supported", "hypothesis-refuted"}


# Takes no record set: the guard sweeps the module's, so a parameter of the same name would
# shadow it and read as a subset this reports on while the sweep reports on everything.
def check_split_verdicts():
    problems = []
    by_target = {}

    # An UNGRADED round is collected too, carrying an empty verdict. It is not a refutation and
    # not a pass — it is a round IN FLIGHT, and its existence is what says the rounds below it are
    # superseded. Skipping it made a pending rerun invisible, so a repaired plan kept being
    # reported as a split verdict by the very pair its reruns replaced, with no move that could
    # clear it.
    def collect(nid, n):
        if not str(n.get("kind", "")).startswith("qa"):
            return
        verdict = str(((n.get("outcome") or {}).get("verdict") or "")).strip().lower()
        by_target.setdefault((n.get("target_id"), n.get("qa_phase")), []).append(
            (nid, verdict, n.get("status")))
    sweep(collect, sink=problems)
    # Keyed on the STRINGIFIED pair, because a phase or target the schema leaves null is
    # unorderable against the ones that are strings — and this sort runs over the whole
    # cascade, so one such record would abort a verdict every other record has already earned.
    for (tgt, phase), lenses in sorted(by_target.items(),
                                       key=lambda kv: (str(kv[0][0]), str(kv[0][1]))):
        # A refutation is DISCHARGED when a later rerun of the SAME lens seals: the corrected
        # contract was re-graded by a fresh instrument. Without this, every historical refutation
        # would pin its target red forever and the rule would punish doing the work.
        latest = {}
        for nid, v, st in lenses:
            base = re.sub(r"-r\d+$", "", nid)
            rnum = int(m.group(1)) if (m := re.search(r"-r(\d+)$", nid)) else 1
            if rnum >= latest.get(base, (0, None, None))[0]:
                latest[base] = (rnum, v, st, bool((nodes.get(nid) or {}).get("discharged")))
        # A base whose LATEST round carries no verdict is being re-graded RIGHT NOW. It speaks for
        # neither side: counting it as a refuter would pin a target red for having a lens queued,
        # and counting it as a sealer would pass a contract nobody graded.
        current = [(b, v, st, dis) for b, (_, v, st, dis) in latest.items() if v]
        # A DISCHARGED refutation is ANSWERED, by the only route left once DL-237's cap has fired:
        # the finding was repaired at bytes and no third round exists to re-grade it. Counting it as
        # a live refuter pins the target red for work that was DONE — and the discharge carries its
        # own residual saying nothing has re-graded the tree since, so the honesty is not lost.
        refuters = sorted(b for b, v, _, dis in current if v not in SEALING_VERDICTS and not dis)
        sealers = sorted(b for b, v, st, _ in current
                         if v in SEALING_VERDICTS and st != "failed")
        # A TARGET ALREADY RETIRED ONTO A SUCCESSOR HAS ANSWERED THIS. The split is what CAUSED the
        # supersession — the refutation was acted on, not ignored — so reporting it again pins a
        # node red for the very repair the rule exists to demand. The successor carries its own
        # lenses and is graded on its own terms.
        _t = nodes.get(tgt) or {}
        if refuters and sealers and not (_t.get("superseded_by") in nodes):
            problems.append(
                f"{tgt}: SPLIT VERDICT at {phase}-QA — {', '.join(sealers)} stands sealing while "
                f"{', '.join(refuters)} refuted the same contract. One lens refuting IS the "
                f"verdict; the agreeing half is not a pass")
    return problems


# CRATE REACHABILITY. A droplet's acceptance can only be written where its dependencies reach.
# Measured FIVE times in one cascade, every instance caught by a human lens and none by a tool:
# graph shape, budgets and shared-file ordering are all properties of the RECORDS, while
# reachability is a property of Cargo.toml, which nothing here read. A droplet naming a crate it
# does not own and cannot reach is unbuildable, and no amount of review reliably catches it.
@functools.lru_cache(maxsize=None)
def _crate_deps(crate: str) -> frozenset:
    """Direct + dev deps of `crate` from its manifest, plus the crate itself."""
    man = REPO / "crates" / crate / "Cargo.toml"
    if not man.is_file():
        return frozenset()
    deps, in_dep = {crate}, False
    for line in man.read_text(errors="replace").splitlines():
        s = line.strip()
        if s.startswith("["):
            in_dep = "dependencies" in s
            continue
        if in_dep and "=" in s and not s.startswith("#"):
            deps.add(s.split("=", 1)[0].strip().strip('"'))
    return frozenset(deps)


def rule_declared_crates_are_reachable(nid, n):
    if n.get("kind") != "build" or n.get("structural_type") != "droplet":
        return
    # A `failed` droplet is terminal and will never be built, so where its acceptance COULD have
    # been written is moot. Flagging it pressures deletion of a record the method requires stay
    # visible in position — and `paths`/`crates` are create-only, so the flag cannot be cleared
    # any other way. Same reasoning the closeout coverage rule already applies.
    if n.get("status") == "failed":
        return
    owned = {p.split("/")[1] for p in n.get("paths") or []
             if p.startswith("crates/") and len(p.split("/")) > 1}
    if not owned:
        return
    reach = set()
    for c in owned:
        reach |= _crate_deps(c)
    for c in n.get("crates") or []:
        if c.startswith("hylla-") and c not in reach:
            problems.append(
                f"{nid}: declares crate {c!r} but no crate it OWNS a path in "
                f"({', '.join(sorted(owned))}) depends on it — its acceptance cannot be written "
                f"there. Add the manifest to paths, or restate against a reachable surface")
sweep(rule_declared_crates_are_reachable)

qa = []


def rule_count_qa_nodes(nid, n):
    if n.get("kind","").startswith("qa"):
        qa.append(nid)
sweep(rule_count_qa_nodes)
# A PIPE BETWEEN TWO CARGO COMMANDS IS A FALSE-GREEN MACHINE: the shell keeps only the LAST
# exit status, so a red earlier suite reports green. HYLLA §2.1 warns never to read a gate
# through a pipeline; measured, six droplets carried one anyway. A pipe INTO rg/jq/grep is an
# ordinary filter and is left alone.
def rule_no_piped_cargo_commands(nid, n):
    for cmd in n.get("validation_plan") or []:
        if "|" in cmd and cmd.count("cargo") > 1:
            problems.append(
                f"{nid}: validation_plan pipes two cargo commands — the shell keeps only the "
                f"last exit status, so an earlier red suite reports GREEN. Split into separate "
                f"validation_plan entries: {cmd[:90]}")
sweep(rule_no_piped_cargo_commands)

problems.extend(check_split_verdicts())

# IT MUST BE ABLE TO FAIL. The checkable proxy for that rule is that the validation plan NAMES a
# falsifier required to be RUN and to go RED — a mutation that reintroduces the defect and shows
# the new test catches it. Without one, the plan proves only that a suite is green, which an inert
# change also achieves; that is the shape the whole one-oracle rule exists to kill.
#
# Scoped to droplets that can still DISPATCH. A complete or failed droplet cannot be re-planned,
# so flagging it reports a duty nobody can discharge, and `validation_plan` is not reachable
# through the writer's `set` subcommand — the field can only be authored at create time.
_FALSIFIER = re.compile(r"\bfalsifier", re.I)
_GOES_RED = re.compile(r"\bred\b|\bmust fail\b|\bfails?\b", re.I)
def rule_plan_names_a_falsifier(nid, n):
    if n.get("kind") != "build" or n.get("structural_type") != "droplet":
        return
    if n.get("status") in ("complete", "failed"):
        return
    # BOTH fields, because both placements are correct. A falsifier bound to the one clause it
    # grades belongs beside that clause; a falsifier for the droplet as a whole belongs in the
    # plan. Reading only the plan reports a record that carries two falsifiers as carrying none.
    #
    # Both fields reach here as LISTS: this rule selects exactly the droplets whose scope the
    # type quarantine covers, so a bare string is already reported and emptied at intake.
    parts = []
    for field in ("validation_plan", "acceptance"):
        parts.extend(str(c) for c in n.get(field) or [])
    plan = " ".join(parts)
    if _FALSIFIER.search(plan) and _GOES_RED.search(plan):
        return
    # DECLARED-RESIDUAL DISCHARGE (METHODOLOGY §2.9b). Some domains admit no executable
    # observable — normative prose is the worked case: a contradicting sentence carrying none of
    # a scan's tokens evades any recogniser. §2.9b's ruled answer is ONE ORACLE naming the
    # RECOGNISER, the rest demoted to GUARD, and the residual named in `unknowns`. A droplet that
    # did that is CONFORMING, and accusing it of hiding an inert change is the checker asserting a
    # totality the method already refused.
    #
    # Keyed on the DECLARATION, never on a file extension: extension is not the discriminator
    # (docs/MVP_DECISIONS_LOG.md is prose that is genuinely append-only, and a .rs doc-comment
    # droplet is prose living in code), and an extension list is exactly the enumeration §2.9
    # rejects. A node that names its residual has done the work; a node that does not is still
    # advised.
    if any(str(u).strip() for u in n.get("unknowns") or []):
        return
    advisories.append(
        f"{nid}: validation_plan names no falsifier that must be RUN and go RED — a green "
        f"suite is also what an INERT change produces, so nothing here shows the droplet can "
        f"fail. Name the mutation that reintroduces the defect and the test it must break, or "
        f"— if the domain admits no executable observable (METHODOLOGY §2.9b) — name ONE "
        f"recogniser as the oracle, demote the rest to GUARD, and record the residual in "
        f"`unknowns`, which discharges this advisory")
sweep(rule_plan_names_a_falsifier, sort=True)

# A CLAUSE NAMING A DUTY CANNOT FAIL. "X is in scope", "must be named in the record", "decide
# explicitly" all describe work to perform or provenance to record; none of them is an outcome any
# run can contradict, and every one of them shipped and was later refuted.
#
# The discriminator is the SECOND half: a duty phrase in a clause that ALSO carries an observable —
# a cited line, an invocation, a stated pass/fail — is usually a scope note attached to a real
# claim, and suppressing those is what takes this from noise to a signal worth reading.
_DUTY = [
    (re.compile(r"\b(?:is|are|stays|remains) in scope\b", re.I), "scope is not an observable"),
    (re.compile(r"\bmust be named in the\b|\bnamed in the record\b|\bstated in the record\b"
                r"|\bdocumented in the (?:record|report|brief)\b"
                r"|\bjustified in the (?:record|report|droplet report)\b", re.I),
     "provenance in a record is not an outcome"),
    (re.compile(r"\b(?:decide|decides|decided) explicitly\b|\bexplicitly decide[sd]?\b", re.I),
     "names a decision, not its result"),
    (re.compile(r"\bbefore (?:this|it) dispatch(?:es)?\b", re.I), "orders a duty, not a behaviour"),
    (re.compile(r"\b(?:has|have|carries|carry) the field\b", re.I), "an inert change satisfies it"),
    (re.compile(r"\bmust (?:document|record|state|explain|justify|note)\b", re.I),
     "names a duty to perform"),
]
_OBSERVABLE = re.compile(
    r"\.(?:rs|py|toml|json|md|ya?ml):\d|\bcargo \w|\btest\(|\bfails?\b|\bRED\b|\bgreen\b"
    r"|\breturns?\b|\bmust fail\b", re.I)
# A clause SETTLING a question reads like one delegating it; the negation is the whole difference.
_NEGATED = re.compile(r"\b(?:not|never|nor)\s+$", re.I)
def rule_acceptance_clause_is_not_duty_shaped(nid, n):
    for clause in n.get("acceptance") or []:
        if not isinstance(clause, str) or _OBSERVABLE.search(clause):
            continue
        for rx, why in _DUTY:
            m = rx.search(clause)
            if not m or _NEGATED.search(clause[max(0, m.start() - 14):m.start()]):
                continue
            advisories.append(
                f"{nid}: acceptance clause is DUTY-SHAPED — {m.group(0)!r}, {why}. No run can "
                f"contradict it, so it cannot serve as the droplet's oracle. Restate it as an "
                f"outcome something observes: {clause[:90]!r}")
            break
sweep(rule_acceptance_clause_is_not_duty_shaped, sort=True)

# A SHREDDED ACCEPTANCE ARRAY. Splitting a prose field on an unescaped separator explodes one
# clause into bare fragments that read as clauses and assert nothing, in a record that stays valid
# JSON — so the checker counts five obligations where the author wrote one. The writer no longer
# splits, but records are hand-editable, so the detector stays.
#
# A RUN is the fingerprint, never a single short clause: "Cycle-safe." and "cargo xtask ci green."
# are legitimate, and three fragments in a row are not something an author writes.
def rule_acceptance_is_not_shredded(nid, n):
    run_len = 0
    for clause in (n.get("acceptance") or []) + [None]:
        if isinstance(clause, str) and len(clause.strip()) < 25:
            run_len += 1
            continue
        if run_len >= 3:
            advisories.append(
                f"{nid}: {run_len} consecutive acceptance clauses under 25 characters — the "
                f"fingerprint of ONE clause split on an unescaped separator. Bare fragments read "
                f"as obligations and assert nothing; rejoin them into the clause the author wrote")
        run_len = 0
sweep(rule_acceptance_is_not_shredded, sort=True)

# `paths`, `crates`, `blocked_by`, `seams` and `unknowns` have NO node.py writer, so a planner that
# needs one records it as an OWED edit in a comment and the orchestrator applies it by hand. Nothing
# forced that queue to drain: owed edits accumulated silently across rounds, in records that
# otherwise validated clean, because a comment is inert to every other check here.
# Striking one appends APPLIED BY ORCHESTRATOR rather than deleting the text, so the record keeps
# both what was owed and what was done — the advisory clears on that marker, never on a rerun.
def _superseded(n) -> bool:
    """True when a successor exists and has taken this node's duty.

    Any rule that demands ACTION — apply this owed edit, route this escalation — must skip a
    superseded node, because the action belongs to the successor and the predecessor is retained
    only for audit. Without this, superseding a node (the sanctioned repair for a terminal record)
    leaves its obligations demanding work on a record nobody may touch, and the tree can never go
    green no matter how correctly the repair was performed.
    """
    return n.get("superseded_by") in nodes


def rule_owed_field_edits_are_drained(nid, n):
    if _superseded(n):
        return
    # DISCHARGE IS NODE-LEVEL, for the same reason the escalation rule's is: `comments` is
    # APPEND-ONLY, so the marker can NEVER be written into the comment that recorded the obligation.
    # Requiring it there made the rule undischargeable — a correctly applied edit went on firing.
    # The coarseness is deliberate: one marker clears every owed edit on that node, because finer
    # grain needs a comment id the format does not carry, and an undischargeable rule trains readers
    # to ignore it.
    bodies = [c.get("body", "") for c in (n.get("comments") or [])]
    if any("APPLIED BY ORCHESTRATOR" in b for b in bodies):
        return
    owed = sum(1 for b in bodies if "OWED" in b and "FIELD EDIT" in b)
    if owed:
        problems.append(
            f"{nid}: {owed} comment(s) record an OWED non-writable FIELD EDIT. These name a field "
            f"node.py cannot write, so only the orchestrator can apply them and nothing else here "
            f"will notice if it does not. Apply and strike the comment, or say why it is dropped")
sweep(rule_owed_field_edits_are_drained)


# AN ESCALATION IS NOT CLOSED UNTIL IT IS A NODE. Measured across fourteen double-refuted branches:
# round 1 names a gap, the repairing planner CORRECTLY refuses to mint into another planner's scope
# and writes the gap down as ESCALATED or UNOWNED, the orchestrator does not route it, and round 2
# refutes on the same gap — often on text the round-1 repair itself created. The cap then fires on a
# loop that was structurally incapable of converging, and the missing step was never the planner's.
#
# A comment DISCHARGES itself by naming the node that took the work: "ROUTED TO <id>" where the id
# exists. That keeps the planner's correct refusal cheap while making the orchestrator's inaction
# expensive, which is the way round the incentive belongs.
_ESCALATION = ("ESCALATED", "UNOWNED", "DECISION REQUIRED")
_ROUTED = re.compile(r"ROUTED TO ([A-Za-z0-9][A-Za-z0-9-]*)")
# The message has always offered "or record why the obligation is dropped" while the code accepted
# only a route to an existing node — so the advertised escape did not exist, and the one obligation
# that NEEDS it is the one no node can carry: a CROSS-CASCADE ordering constraint, which `node.py`
# refuses to express because a blocker outside the cascade directory is not a blocker. Minting a
# node for it would assert an ordering nothing enforces, which is the worse answer.
# The marker is shouted and unpunctuated so it cannot be written by accident, and the reason sits in
# the same comment for a human. This check cannot grade a reason; making the decision EXPLICIT and
# auditable is the whole of what it can honestly do.
_DROPPED = "ESCALATION DROPPED"


def rule_escalations_are_routed(nid, n):
    # DISCHARGE IS NODE-LEVEL, and it has to be: `comments` is APPEND-ONLY by design, so the route
    # can never be written into the comment that raised the escalation. Requiring that made the
    # rule undischargeable — it fired on 71 obligations that had just been routed correctly.
    # The coarseness is real and deliberate: one discharge comment naming an existing node clears
    # every escalation on that node. Finer grain would need a comment id the format does not carry,
    # and an undischargeable rule is worse than a coarse one, because it trains readers to ignore it.
    # A ROUTE TO SELF IS NOT A ROUTE. Measured the day this rule shipped: a discharge reading
    # `ROUTED TO HD-C` was written onto HD-C, and a cross-family lens caught what the rule did not —
    # *"the final comment merely says ROUTED TO HD-C; it supplies no ruling."* The obligation had
    # not moved anywhere, and the node still carried the unresolved design fork that raised it.
    # Accepting a self-route made the check dischargeable by restating the problem.
    if _superseded(n):
        return
    raised, discharged = [], False
    for c in n.get("comments") or []:
        body = c.get("body", "")
        if [m for m in _ROUTED.findall(body) if m in nodes and m != nid]:
            discharged = True
        if _DROPPED in body:
            discharged = True
        if any(w in body for w in _ESCALATION):
            raised.append(next(w for w in _ESCALATION if w in body))
    if raised and not discharged:
        problems.append(
            f"{nid}: {len(raised)} comment(s) carry {sorted(set(raised))} and this node carries no "
            f"discharge — an obligation a planner correctly refused to mint into another scope, "
            f"which nothing else here will notice going unrouted. Mint the node and add a comment "
            f"saying 'ROUTED TO <id>', or — when no node can carry it, as with a cross-cascade "
            f"ordering constraint — write 'ESCALATION DROPPED' with the reason in the same comment")
sweep(rule_escalations_are_routed, sort=True)

# A WITHDRAWAL THAT REACHED ONLY THE FIELD A LENS CITED. A repair's scope is the union of the
# fields a lens NAMED, so a tier or design retracted in `acceptance` survives affirmatively in
# `title`, `objective` and the context labels — the fields a builder reads FIRST. Measured across
# two segments: three records, and the left-behind field DIFFERED each time, which is what rules
# out "planners neglect prose" and identifies the selector as lens citation.
#
# THE NEEDLE IS THE WHOLE SHOUTED PHRASE, never a word of it. A retraction of "THE PERSISTED
# ARTIFACT" is not a retraction of the word artifact, and a record that goes on resolving an
# artifact LIVE is correct — binding one word would accuse it. Requiring an unbroken ALL-CAPS run
# is what separates a deliberate tier token from incidental prose: this corpus shouts its design
# claims and writes its nouns in lower case.
_WITHDRAWN_CAPS = r"((?:[A-Z][A-Z0-9-]{2,} ){0,4}[A-Z][A-Z0-9-]{4,})"
_WITHDRAWAL = re.compile(
    rf"the earlier +{_WITHDRAWN_CAPS} +(?:claim|wording|guarantee|design|tier|limit) +is +WITHDRAWN"
    rf"|{_WITHDRAWN_CAPS} +IS +(?:GONE|WITHDRAWN|DELETED)"
    rf"|{_WITHDRAWN_CAPS} +is +NOT +a +compile-enforced")
# A phrase whose every word is one of these retracts nothing nameable.
_WITHDRAWN_STOP = {"THE", "THIS", "THAT", "CLAIM", "CLAUSE", "ROUND", "ABOVE", "BELOW",
                   "DROPLET", "RECORD", "NODE", "PLAN", "SEGMENT", "CASCADE", "DESIGN",
                   "WORDING", "GUARANTEE", "LIMIT", "TIER", "FIELD", "HALF", "WHOLE",
                   "EARLIER", "FORMER", "PREVIOUS", "OLD", "ORIGINAL"}
# What makes an occurrence a RE-ASSERTION rather than a restatement of the retraction itself.
# BOTH DIRECTIONS. In `X IS WITHDRAWN` the cue FOLLOWS the phrase, so a lookbehind alone reads
# the retraction as the assertion it exists to detect — measured, twice, on real records.
_RETRACTS = re.compile(
    r"\b(?:not|never|no|nor|withdrawn|gone|deleted|dropped|refuted|false|forbids?|forbidden"
    r"|longer|without|instead|eliminates?|eliminated|removes?|removed|deletes?|kills?|closes?"
    # The NOUN forms too: a record narrating its own retraction writes `FOURTH REFUTATION` as
    # readily as `refuted`, and reading one and not the other is an accident of part of speech.
    r"|replaced|superseded|refutation|removal|deletion|elimination|withdrawal)\b", re.I)
_RETRACTS_BEFORE = re.compile(_RETRACTS.pattern + r"[^.;\n]{0,40}$", re.I)
_RETRACTS_AFTER = re.compile(r"^[^.;\n]{0,60}?" + _RETRACTS.pattern, re.I)


def _withdrawn_phrases(n) -> tuple:
    """-> (phrases this record RETRACTS, the objective spans those retractions occupy).

    The objective is BOTH a source and a target here, so the retraction sentence would
    otherwise report itself: the negation cue sits AFTER the phrase in `X IS GONE`, where no
    lookbehind can reach it. Excluding the matched span is exact and needs no cue at all.
    """
    out, spans = set(), []
    obj = n.get("objective") or ""
    for text in [obj] + [c for c in (n.get("acceptance") or []) if isinstance(c, str)]:
        for m in _WITHDRAWAL.finditer(text):
            # THE IDIOM IS NOT THE TOKEN. `THE EARLIER UNCONSTRUCTIBLE CLAIM` names the
            # retraction; `UNCONSTRUCTIBLE` names the design it retracts, and only the second
            # is a needle a surviving assertion can be searched for.
            words = (m.group(1) or m.group(2) or m.group(3) or "").split()
            while words and words[0] in _WITHDRAWN_STOP:
                words.pop(0)
            while words and words[-1] in _WITHDRAWN_STOP:
                words.pop()
            phrase = " ".join(words)
            if not phrase:
                continue
            out.add(phrase)
            if text is obj:
                spans.append((m.start(), m.end()))
    return out, spans


def rule_withdrawal_is_not_half_applied(nid, n):
    phrases, own = _withdrawn_phrases(n)
    if not phrases:
        return
    fields = [("title", n.get("title") or ""), ("objective", n.get("objective") or "")]
    fields += [("context_blocks[].label", cb.get("label") or "")
               for cb in n.get("context_blocks") or []]
    for phrase in sorted(phrases):
        rx = re.compile(r"\b" + r"\s+".join(map(re.escape, phrase.split())) + r"\b", re.I)
        for field, text in fields:
            for m in rx.finditer(text):
                # The retraction sentence restates its own token by construction; only a
                # SURVIVING affirmative assertion is the defect.
                if (_RETRACTS_BEFORE.search(text[max(0, m.start() - 60):m.start()])
                        or _RETRACTS_AFTER.search(text[m.end():m.end() + 60])):
                    continue
                if field == "objective" and any(a <= m.start() < b for a, b in own):
                    continue
                problems.append(
                    f"{nid}: acceptance/objective WITHDRAWS {phrase!r} while {field} still "
                    f"asserts it affirmatively: {text[max(0, m.start() - 40):m.end() + 40]!r}. "
                    f"A builder reads title and objective FIRST, so a half-applied withdrawal "
                    f"dispatches the design the record retracted. Repair every field, not the "
                    f"one a lens cited")
                return
sweep(rule_withdrawal_is_not_half_applied, sort=True)

# A RECORD DIRECTING A BUILDER AT A SYMBOL ITS NAMED SIBLING WILL NOT SHIP. Measured: two records
# instructed the builder to call `setBinding`, which appears NOWHERE in the sibling credited with
# shipping it, and a third named a field that sibling's acceptance explicitly FORBIDS. The droplet
# as written cannot build, and nothing else here can see it: every id resolves, the graph is
# acyclic, and each record read alone is coherent.
#
# BOUND BY THE SENTENCE, and only where the sibling is NAMED. A symbol somewhere in a record is
# not a claim about a sibling; `SB-A1 setBinding` is. That attribution is what makes this
# mechanical rather than a judgement about what a droplet ought to ship.
# EXPLICIT REFUSAL VERBS ONLY. A plain `not` reaches ordinary description — "it does not make the
# trusted_paths row branch-aware" says what a shipped symbol does NOT do, which is the opposite of
# declining to ship it, and reading that as a prohibition accuses a correct record.
_FORBIDS = re.compile(
    r"\b(?:forbids?|forbidden|refuses?|rejects?|declines?|adds? NO|ships? NO|introduces? NO"
    r"|carries? NO|persists? NO|NO new)\b[^.;\n]{0,30}$", re.I)
_RECORD_WORDS = KNOWN | {"prod_symbols", "prod_loc", "test_loc", "prod_files",
                         "anchor_state", "anchor_text", "structural_type"}
# How far past the sibling's name an attribution can reach. Wide enough for `SB-A1 adds the
# optional artifactId`, narrow enough that the NEXT clause of the same sentence is out of range —
# measured: at 60 a symbol the citing record ships itself, written one clause along from a
# sibling's name, was credited to that sibling.
_ATTRIBUTION_SPAN = 32


def _sibling_ships(sib, sym) -> str | None:
    """-> why <sib> does not ship <sym> | None when it does.

    Reads every field a builder would build FROM. A symbol present only inside a forbidding
    clause is worse than absent: the record it is cited from asserts the exact thing the
    sibling's acceptance declares falsifiable.
    """
    hay = [sib.get("title") or "", sib.get("objective") or ""]
    hay += [c for c in (sib.get("acceptance") or []) if isinstance(c, str)]
    hay += [c for c in (sib.get("validation_plan") or []) if isinstance(c, str)]
    hay += [p for p in (sib.get("paths") or []) if isinstance(p, str)]
    hay += [cb.get("label") or "" for cb in sib.get("context_blocks") or []]
    rx = re.compile(r"\b" + re.escape(sym) + r"\b")
    hits = [(t, m) for t in hay for m in rx.finditer(t)]
    if not hits:
        return "does not ship it — the symbol appears NOWHERE in that record"
    if all(_FORBIDS.search(t[max(0, m.start() - 40):m.start()]) for t, m in hits):
        return "explicitly FORBIDS it — every mention in that record is a refusal"
    return None


def rule_no_symbol_a_named_sibling_refuses(nid, n):
    if str(n.get("kind", "")).startswith("qa"):
        return
    fields = [("objective", n.get("objective") or "")]
    fields += [("context_blocks[].label", cb.get("label") or "")
               for cb in n.get("context_blocks") or []]
    seen = set()
    for field, text in fields:
        for seg in _SENTENCE.split(text):
            # The id boundary must exclude `-`, or `SB` matches inside every `SB-A1` and the
            # cascade root is credited with every symbol any droplet names.
            # BUILD DROPLETS ONLY. A segment or root record summarizes; a symbol absent from a
            # SUMMARY is not a symbol nobody ships, and crediting one accuses every droplet whose
            # sentence happens to name its own parent.
            named = [(k, m.end()) for k in nodes
                     if k != nid and nodes[k].get("kind") == "build"
                     and nodes[k].get("structural_type") == "droplet"
                     for m in [re.search(r"(?<![\w-])" + re.escape(k) + r"(?![\w-])", seg)] if m]
            if not named:
                continue
            for m in _WORD.finditer(seg):
                sym = m.group(1) if m.group(1) is not None else m.group(2)
                # A SCHEMA FIELD IS NOT A PRODUCT SYMBOL. `PT-R10 blocked_by PT-T3` is ordering
                # prose about the records themselves, and reading it as a build instruction
                # accuses every record that writes its own edges out in words.
                if sym in nodes or sym in _RECORD_WORDS or not _code_shaped(sym):
                    continue
                for sib_id, at in named:
                    # ATTRIBUTION IS ADJACENCY. `SB-A1 setBinding` credits SB-A1 with that
                    # symbol; a production name later in the same sentence does not. Without
                    # this window every symbol in a sentence naming a sibling is read as a
                    # claim about it, and the rule accuses the whole corpus.
                    # A COMMA ENDS THE ATTRIBUTION. `SB-A2 resolver, and fall back to
                    # freshTabCwd` names a symbol that already ships at HEAD, in the clause
                    # AFTER the one crediting the sibling; without the cut it read as a claim
                    # about SB-A2. `and` alone must NOT cut — `SB-A5 resolver and the branded
                    # spaceScope constructor` is one attribution and is a true finding.
                    stop = seg.find(",", at)
                    edge = min(at + _ATTRIBUTION_SPAN, stop if stop != -1 else len(seg))
                    if not at <= m.start() <= edge:
                        continue
                    if (sib_id, sym) in seen:
                        continue
                    why = _sibling_ships(nodes[sib_id], sym)
                    if why is None:
                        continue
                    seen.add((sib_id, sym))
                    problems.append(
                        f"{nid}: {field} directs a builder at {sym!r} and credits {sib_id!r} "
                        f"with it, but {sib_id} {why}. The droplet as written CANNOT BUILD: its "
                        f"named write path is a symbol nothing in this cascade produces")
sweep(rule_no_symbol_a_named_sibling_refuses, sort=True)

# THE COLLISION CHECK MUST ASK WHO *EXECUTES* A FILE, NOT ONLY WHO WRITES IT — HYLLA.md §11 records
# this verbatim as a known gotcha, and `rule_collect_file_owners` above is blind to it because the
# colliding droplets write DIFFERENT files. `app/playwright.config.ts` boots its webServer with
# `cargo run -p hylla-fe-api --features devserver --bin devserver` and sets no CARGO_TARGET_DIR, so
# a Playwright lane SELF-BUILDS the whole path-dep closure and any concurrent cargo agent takes the
# package-cache lock. The spec then TIMES OUT, presenting as a viewport-specific FE defect rather
# than a scheduling one — a false red nobody attributes correctly.
#
# CARGO AGAINST CARGO IS DELIBERATELY NOT FLAGGED. CLAUDE.md rules the build lock only SLOWS
# concurrent crates and is therefore NOT a reason to serialize, so flagging every concurrent cargo
# pair would contradict the constitution AND red every Rust cascade at once. Playwright is the
# arm that actually FAILS rather than waits: it holds one port, one corpus and a timeout.
# AN INVOCATION, NEVER A MENTION. Every serializer note in this corpus writes the word
# `Playwright`, so a bare-word match reads a droplet's own correct hazard note as a lane it runs
# and pairs Rust droplets against each other. The command word is what schedules.
_PLAYWRIGHT = re.compile(r"playwright test\b|pnpm (?:exec )?playwright|\btest:e2e\b", re.I)
_CARGO = re.compile(r"\bcargo (?:nextest|test|check|build|run|clippy|xtask|fmt)\b")


def _invokes(n):
    plan = " ".join(str(c) for c in (n.get("validation_plan") or []))
    return bool(_PLAYWRIGHT.search(plan)), bool(_CARGO.search(plan))


_executors = {}


def rule_collect_executors(nid, n):
    if n.get("structural_type") != "droplet" or n.get("status") in ("complete", "failed"):
        return
    pw, cargo = _invokes(n)
    if pw or cargo:
        _executors[nid] = (pw, cargo)
sweep(rule_collect_executors)
# ONE ENTRY PER LANE, not one per pair. A Playwright droplet unordered against N cargo droplets
# is ONE missing ordering decision, and emitting N lines for it buries every other verdict in the
# run — measured on the real corpus, the per-pair shape produced 956 lines across 8 cascades and
# 326 in one. Same reasoning, and the same explicit cap, as the unanchored-citation entry above.
_COLLIDE_SHOWN = 6
_collisions = {}
for _a in sorted(_executors):
    if not _executors[_a][0]:
        continue
    _after = downstream_of(_a)
    _with = sorted(b for b in _executors
                   if b != _a and b not in _after and _a not in downstream_of(b))
    if _with:
        _collisions[_a] = _with
for _a, _with in sorted(_collisions.items()):
    _rest = len(_with) - _COLLIDE_SHOWN
    problems.append(
        f"{_a}: a Playwright lane with NO blocker between it and {len(_with)} other executing "
        f"droplet(s) — {_with[:_COLLIDE_SHOWN]}"
        + (f" +{_rest} more" if _rest > 0 else "")
        + f". playwright.config.ts starts its webServer with `cargo run` and pins no "
          f"CARGO_TARGET_DIR, so a concurrent build takes the package-cache lock and a second "
          f"lane takes the same port and corpus. The Playwright side does not WAIT, it TIMES "
          f"OUT, and that reads as a product defect rather than a scheduling one. They write "
          f"different files, so the file-overlap rule cannot see this. Order the lane")

# A FILE AN ACCEPTANCE OR OBJECTIVE NAMES THAT NO DROPLET OWNS. The clause mandates behaviour in
# bytes nobody is scoped to write, so the droplet either edits an undeclared file or the behaviour
# ships with no production caller — and the file-overlap rule cannot see either, because a file in
# no `paths` array is in no ownership map. Measured: `app/src/lib/hylla/client.ts` carried the
# two-transport routing two clauses mandated, and appeared in ZERO paths arrays.
#
# BARE PATHS ONLY. `path:12` is an ANCHOR — evidence the record read — and demanding ownership of
# every cited line would red every record that cites its own precedent. A path written without a
# line number is a claim about a FILE, which is what an owner is needed for.
_BARE_SRC = re.compile(
    r"(?<![\w./-])((?:app|crates|xtask)/[A-Za-z0-9_./-]*\.(?:rs|ts|tsx|py|toml))(?![\w:])")
_owned_paths = {p for n in nodes.values() for p in (n.get("paths") or [])
                if isinstance(p, str)}


def _anchored_files() -> set:
    """-> every file this cascade READS: context_block refs, plus `path:line` citations.

    AN ANCHOR IS THE READING RELATION, AND OWNERSHIP IS THE WRITING ONE. Precedent, evidence
    and the file a droplet re-derives against are all cited by design and owned by nobody;
    demanding an owner for each accuses every record that shows its work. What is left after
    this exclusion is a file the cascade names, never anchors, and nobody is scoped to
    write — which is the shape that ships a clause with no production caller.

    This is an AGGREGATE pass belonging to no record, so no per-record guard covers it: a
    non-string `objective` raises here and takes the whole run's verdict with it.
    """
    out = set()
    for n in nodes.values():
        for cb in n.get("context_blocks") or []:
            ref = cb.get("ref")
            if isinstance(ref, str) and ref.strip():
                out.add(_cb_span(ref)[0])
        texts = [c for c in (n.get("acceptance") or []) if isinstance(c, str)]
        if isinstance(n.get("objective"), str):
            texts.append(n["objective"])
        for t in texts:
            for m in PROSE_REF.finditer(t):
                out.add(m.group(1))
    return out


_anchored = _anchored_files()


def rule_named_file_has_an_owner(nid, n):
    if n.get("kind") not in ("build", "plan") or n.get("status") in ("complete", "failed"):
        return
    texts = [("objective", n.get("objective") or "")]
    texts += [("acceptance", c) for c in (n.get("acceptance") or []) if isinstance(c, str)]
    for field, text in texts:
        for path in sorted({m.group(1) for m in _BARE_SRC.finditer(text)}):
            if path in _owned_paths or path in _anchored or not (REPO / path).is_file():
                continue
            problems.append(
                f"{nid}: {field} names {path!r}, which appears in NO droplet's `paths` in this "
                f"cascade — the behaviour it mandates lives in bytes nobody is scoped to write. "
                f"The builder either edits an undeclared file or ships it with no caller. Give "
                f"the file an owner, or declare it a residual with a named owner")
sweep(rule_named_file_has_an_owner, sort=True)

# A SYMBOL WHOSE BYTES THE DROPLET IS NOT SCOPED TO EDIT. The acceptance names a symbol, that
# symbol's definition or call sites live in a file absent from `paths`, and the droplet therefore
# cannot build and lint alone: it must either edit an undeclared file or ship an inert change.
# Measured, four builders returned BLOCKED with zero bytes on exactly this shape, every one of them
# correct, and no rule here could see it — `rule_named_file_has_an_owner` reads paths WRITTEN IN
# PROSE, `rule_no_symbol_a_named_sibling_refuses` reads other RECORDS. Neither opens a crate tree.
#
# ADVISORY, NEVER A FAIL, AND THE HIT-FILE CAP IS WHAT KEEPS IT READABLE. A droplet legitimately
# names types it does not own, so a rule firing on every reference would redden every correct record
# and train the reader to skip advisories — the state this checker was in before its false-positive
# families were cut. A name reaching MANY files is a shared type and carries no scoping signal at
# all; a name reaching one or two is a seam, which is the shape every real BLOCKED had.
_MAX_HIT_FILES = 3
# `src` and `tests` only. A crate's `benches`, `examples` and generated `target` bytes are not where
# an acceptance clause is written, and indexing them buys hits nobody can act on.
_SRC_SUBTREES = ("src", "tests")


def _referenced_names(n) -> list:
    """-> (field, name) for every CODE-SHAPED run in <n>'s objective and acceptance.

    `_code_shaped` is SHARED with the prose-citation rule rather than restated. Two notions of
    "code-shaped name" drift apart and then disagree about the same record, and the reader has no
    way to tell which one spoke.

    Trailing call parens are stripped because a source tree spells the declaration bare, so a
    literal `foo()` search finds the call sites and misses the definition it is really about.
    """
    out, seen = [], set()
    fields = [("objective", n.get("objective") or "")]
    fields += [("acceptance", c) for c in (n.get("acceptance") or []) if isinstance(c, str)]
    for field, text in fields:
        for m in _WORD.finditer(text):
            run = m.group(1) if m.group(1) is not None else m.group(2)
            if not _code_shaped(run):
                continue
            name = run[:-2] if run.endswith("()") else run
            # A record id or a schema field is prose ABOUT the cascade, not a product symbol.
            if not name or name in nodes or name in _RECORD_WORDS or name in seen:
                continue
            seen.add(name)
            out.append((field, name))
    return out


@functools.lru_cache(maxsize=None)
def _crate_files(crate: str) -> tuple:
    root = REPO / "crates" / crate
    return tuple(str(f.relative_to(REPO))
                 for sub in _SRC_SUBTREES if (root / sub).is_dir()
                 for f in sorted((root / sub).rglob("*.rs")))


def _scan_crates(crates, names) -> dict:
    """-> crate -> name -> the files under that crate carrying <name> as a whole word.

    ONE alternation pass per FILE, never one pass per name, and once for the whole directory rather
    than once per record. The population is every `.rs` file of every crate the cascade declares, so
    a per-name or per-record scan turns a checker run into minutes over bytes that never changed.

    Longest alternative first, so a qualified `Foo::bar` binds ahead of the bare `Foo` it opens with
    — otherwise the shorter name consumes the site and the qualified one reads as absent.
    """
    if not crates or not names:
        return {}
    rx = re.compile(r"(?<![A-Za-z0-9_])(?:"
                    + "|".join(re.escape(s) for s in sorted(names, key=len, reverse=True))
                    + r")(?![A-Za-z0-9_])")
    hits = {}
    for crate in crates:
        per = hits.setdefault(crate, {})
        for rel in _crate_files(crate):
            for m in rx.finditer((REPO / rel).read_text(errors="replace")):
                per.setdefault(m.group(0), set()).add(rel)
    return hits


_symbol_refs = {}


def rule_collect_symbol_refs(nid, n):
    # A terminal node's `paths` are history: it will never dispatch, so naming a file it cannot
    # carry asks for an edit nobody can make. Same reasoning the collision check already applies.
    if n.get("kind") != "build" or n.get("structural_type") != "droplet" or not _dispatchable(nid):
        return
    owned = {p for p in n.get("paths") or [] if isinstance(p, str)}
    crates = [c for c in n.get("crates") or [] if isinstance(c, str)]
    if not owned or not crates:
        return
    refs = _referenced_names(n)
    if refs:
        _symbol_refs[nid] = (refs, crates, owned)
sweep(rule_collect_symbol_refs)

_hits = _scan_crates(sorted({c for _r, cs, _o in _symbol_refs.values() for c in cs}),
                     {nm for refs, _c, _o in _symbol_refs.values() for _f, nm in refs})
for _nid in sorted(_symbol_refs):
    _refs, _crates, _owned = _symbol_refs[_nid]
    for _field, _name in _refs:
        _files = set()
        for _c in _crates:
            _files |= _hits.get(_c, {}).get(_name, set())
        if not _files or len(_files) > _MAX_HIT_FILES:
            continue
        # OWNING ONE HIT FILE ANSWERS THE WHOLE QUESTION. A droplet whose `paths` carry any file
        # holding the symbol can build the seam; the remaining hits are call sites it is free to
        # leave alone, and advising them accuses correct records — measured, that shape alone was
        # half the volume. Every real BLOCKED owned ZERO of its symbol's files, which is why it
        # could not build.
        if _files & _owned:
            continue
        advisories.append(
            f"{_nid}: {_field} names {_name!r}, which lives in {', '.join(sorted(_files))} and in "
            f"NO file this droplet's `paths` carry. If the acceptance needs those bytes the droplet "
            f"cannot build alone; add the file to `paths` or restate the clause against a surface "
            f"it owns. If the symbol is only REFERENCED, reading this advisory answers it")

# THE CANONICAL `sizing` IS WHAT A BUILDER READS, AND A RE-DERIVATION APPENDS BESIDE IT RATHER
# THAN INTO IT. The append is BY DESIGN — the disagreement is the drift signal — so a HISTORICAL
# disagreement on a closed record is exactly what the field is for and is not flagged here. What
# is flagged is a disagreement on a record that can still DISPATCH: there the stale canonical
# number is about to be handed to a builder as the contract, while the measured one sits two
# fields below it. `node.py sizing` is the writer that reconciles them.
def rule_sizing_matches_its_latest_rederivation(nid, n):
    if n.get("structural_type") != "droplet" or n.get("status") in ("complete", "failed"):
        return
    rows = [r for r in (n.get("sizing_rederived") or []) if isinstance(r, dict)]
    sizing = n.get("sizing")
    if not rows or not isinstance(sizing, dict):
        return
    derived = rows[-1].get("derived")
    if not isinstance(derived, dict):
        return
    off = sorted(f"{k}: sizing {sizing.get(k)!r} vs re-derived {v!r}"
                 for k, v in derived.items() if k in sizing and sizing[k] != v)
    if off:
        problems.append(
            f"{nid}: canonical `sizing` disagrees with its LATEST sizing_rederived entry "
            f"({'; '.join(off)}) on a record that can still dispatch. A builder reads `sizing`, "
            f"so the stale number IS the contract it receives. Write the measured counts through "
            f"`node.py sizing`; the historical entry stays as the drift record")
sweep(rule_sizing_matches_its_latest_rederivation, sort=True)

# EVIDENCE IS THE FINDING, NEVER ITS ADDRESS. `node.py` refuses new pointers at the write; this
# is where the ones already landed become visible. A path is a promise that a file exists, and
# measured over this tree 175 of 495 such promises were already broken — 58 of them under a
# `complete` verdict, so the node reads as graded while carrying nothing, which is §5's
# fails-closed condition already landed and unreported.
# THE PATTERN IS A COPY OF `node.py`'s AND MUST STAY BYTE-IDENTICAL — `check_nodes_test.py` asserts
# it. A guard refusing what this rule ignores teaches authors the checker is the one that is wrong.
PATH_ONLY = re.compile(r"^[A-Za-z0-9_./~@+-]+/[A-Za-z0-9_./@+-]+(:\d+(-\d+)?)?$")
_LINE_SUFFIX = re.compile(r":\d+(-\d+)?$")


def _is_pointer(value) -> bool:
    """The WHOLE value is an address. Narrow by construction: a newline or a fifth word clears
    it before the pattern is consulted, which is what keeps the 1609 entries that QUOTE a path
    inside a finding out of this rule."""
    if not isinstance(value, str):
        return False
    t = value.strip()
    return not ("\n" in t or len(t.split()) > 4 or not PATH_ONLY.match(t.split(": ")[-1]))


def _pointer_target(value: str) -> str:
    return _LINE_SUFFIX.sub("", value.strip().split(": ")[-1])


# SCOPED TO `outcome.evidence` AND `comments[].body`. `context_blocks[].ref` is a code coordinate
# and IS a path by design — 8116 of them — so scanning it would bury every true hit and the rule
# would be switched off, which is worse than not having it.
def rule_evidence_is_a_finding_not_an_address(nid, n):
    ev = (n.get("outcome") or {}).get("evidence")
    items = [ev] if isinstance(ev, str) else (ev if isinstance(ev, list) else [])
    ptrs = [(i, e) for i, e in enumerate(items) if _is_pointer(e)]
    gone = [(i, e) for i, e in ptrs if not (REPO / _pointer_target(e)).exists()]
    # BLOCKING only where the record is left holding NOTHING: every element is an address and
    # every address resolves to nothing. A pointer beside real content is cosmetic, and a pointer
    # whose target survives is still recoverable.
    blocking = bool(items) and len(gone) == len(items)
    for i, e in ptrs:
        line = (f"{nid}: outcome.evidence[{i}] is a PATH, not a finding: {e!r}"
                + ("  (target MISSING)" if (i, e) in gone else ""))
        (problems if blocking else advisories).append(line)
    if blocking:
        problems.append(
            f"{nid}: outcome.evidence is ENTIRELY pointers and every target is missing — this "
            f"record carries NO evidence under a `{n.get('status')}` verdict (HYLLA §5 fails "
            f"closed). Re-run the lens, or land the verdict text itself with "
            f"`node.py outcome --evidence-file`")
    for i, c in enumerate(n.get("comments") or []):
        if isinstance(c, dict) and _is_pointer(c.get("body")):
            b = c["body"]
            advisories.append(
                f"{nid}: comments[{i}].body is a PATH, not a finding: {b!r}"
                + ("  (target MISSING)" if not (REPO / _pointer_target(b)).exists() else ""))
sweep(rule_evidence_is_a_finding_not_an_address, sort=True)

print(f"nodes={len(nodes)}  qa_nodes={len(qa)}  problems={len(problems)}  "
      f"advisories={len(advisories)}")
for p in problems: print("  FAIL:", p)
for a in advisories: print("  ADVISORY:", a)
print("RESULT:", "GREEN" if not problems else "RED")
sys.exit(1 if problems else 0)
