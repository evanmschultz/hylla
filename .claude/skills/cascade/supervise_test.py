"""Tests for the supervisor's crate-conflict admission — CLAUDE.md §3's named serializer.

The NEGATIVE controls carry the weight here. A guard that defers everything satisfies the rule
and destroys the wide parallelism the same constitution demands, so "disjoint crates run wide"
and "two mutators not serialized" are what keep this honest.

    python3 -B .claude/skills/cascade/supervise_test.py
"""
import atexit, os, pathlib, shutil, sys, tempfile

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from supervise import suite_crates, mutated_crates, crate_conflict, ALL_CRATES, Job  # noqa: E402
import reap as reap_mod  # noqa: E402

# Copies, job temp dirs and the gate dir resolve under the declared scratch root: a throwaway,
# initialised one here, so no case reads or writes the machine's real scratch.
_SCRATCH_BOX = tempfile.mkdtemp(prefix="supervise-test-scratch-")
atexit.register(shutil.rmtree, _SCRATCH_BOX, True)
os.environ[reap_mod.SCRATCH_VAR] = _SCRATCH_BOX
os.environ.pop(reap_mod.REQUIRE_MOUNT_VAR, None)
reap_mod.init_root(_SCRATCH_BOX)


class FakeProc:
    def poll(self):
        return None


def job(node, mutates=(), runs=()):
    return Job("x", node, "sol", FakeProc(), None, None, mutates=mutates, runs=runs)


builder = {"kind": "build", "crates": ["hylla-model"],
           "validation_plan": ["cargo nextest run -p hylla-model"]}
lens_target = {"kind": "build", "crates": ["hylla-model"],
               "validation_plan": ["cargo nextest run -p hylla-model"]}
other = {"kind": "build", "crates": ["hylla-search"],
         "validation_plan": ["cargo nextest run -p hylla-search"]}
ws = {"kind": "build", "crates": ["hylla-cli"],
      "validation_plan": ["cargo xtask ci"]}

checks = []

# Parsing
checks.append(("suite_crates -p", suite_crates(builder) == {"hylla-model"}))
checks.append(("suite_crates workspace", suite_crates(ws) == {ALL_CRATES}))
checks.append(("mutated build", mutated_crates(builder) == {"hylla-model"}))
checks.append(("mutated non-build", mutated_crates({"kind": "plan", "crates": ["x"]}) == set()))

# NEGATIVE CONTROL: different crates must NOT be serialized.
checks.append(("disjoint crates run wide",
               crate_conflict({"hylla-model"}, suite_crates(builder),
                              [job("B", runs=suite_crates(other))]) is None))

# FIRING: a builder mutating hylla-model while a lens RUNS hylla-model's suite.
hit = crate_conflict(mutated_crates(builder), suite_crates(builder),
                     [job("LENS", runs=suite_crates(lens_target))])
checks.append(("builder vs running suite DEFERS", hit is not None and hit.node == "LENS"))

# FIRING, other direction: a lens wanting to run while a builder mutates that crate.
hit2 = crate_conflict(set(), suite_crates(lens_target),
                      [job("BUILDER", mutates={"hylla-model"})])
checks.append(("lens vs mutating builder DEFERS", hit2 is not None and hit2.node == "BUILDER"))

# Workspace run conflicts with ANY mutator.
hit3 = crate_conflict(set(), {ALL_CRATES}, [job("BUILDER", mutates={"hylla-search"})])
checks.append(("workspace run vs any mutator DEFERS", hit3 is not None))

# Two MUTATORS on one crate are left alone — the seal's file rule owns that.
checks.append(("two mutators not serialized",
               crate_conflict({"hylla-model"}, set(), [job("B", mutates={"hylla-model"})]) is None))

# --package is the same flag as -p, and a plan using it must not read as "runs nothing".
checks.append(("--package spelling parsed",
               suite_crates({"validation_plan": ["cargo nextest run --package hylla-model"]})
               == {"hylla-model"}))
checks.append(("-p=<crate> spelling parsed",
               suite_crates({"validation_plan": ["cargo nextest run -p=hylla-model"]})
               == {"hylla-model"}))

# A plan naming NO -p still runs its crate's suite. Empty here is the false green that
# co-schedules a lens with a mutator.
checks.append(("plan with no -p falls back to declared crates",
               suite_crates({"validation_plan": ["cargo nextest run --test wire_contract"],
                             "crates": ["hylla-mcp"]}) == {"hylla-mcp"}))

# PROSE MENTIONING --workspace IS NOT A WORKSPACE RUN. Starving a node against every mutator in
# the wave because a sentence contains the word is the measured false positive.
checks.append(("prose mentioning --workspace does not starve",
               suite_crates({"validation_plan":
                             ["Serialize `cargo check --workspace --all-features` across actors"],
                             "crates": ["hylla-cli"]}) == {"hylla-cli"}))
checks.append(("a real workspace command still means ALL",
               suite_crates({"validation_plan": ["cargo check --workspace --all-targets"]})
               == {ALL_CRATES}))

# THE SOL BUILD-QA LENS MUTATES. A proof twin on a sibling node must not run that crate's suite
# beside it.
checks.append(("mutating build-qa lens blocks a sibling suite run",
               crate_conflict(set(), {"hylla-config"},
                              [job("SOL_A", mutates={"hylla-config"})]) is not None))

# REAP TAKES THE WHOLE GROUP. The wrapper is never the agent, so a reap that kills only the pid
# leaves the grandchild — the thing actually writing — alive. The grandchild's pid is the observable.
import os, signal, subprocess, tempfile, time  # noqa: E402
from supervise import reap  # noqa: E402


class RealJob(Job):
    def __init__(self, node, proc):
        super().__init__("x", node, "sol", proc, None, None)


def alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False


def grandchild_job(node, pidfile, session):
    proc = subprocess.Popen(["/bin/sh", "-c", f"sleep 300 & echo $! > {pidfile}; wait"],
                            start_new_session=session, stdin=subprocess.DEVNULL,
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    for _ in range(50):
        if os.path.exists(pidfile) and open(pidfile).read().strip():
            break
        time.sleep(0.1)
    return RealJob(node, proc), int(open(pidfile).read().strip())


with tempfile.TemporaryDirectory() as tmp:
    target, target_gc = grandchild_job("TARGET", os.path.join(tmp, "t.pid"), True)
    bystander, bystander_gc = grandchild_job("BYSTANDER", os.path.join(tmp, "b.pid"), True)
    reaped = reap([target], grace=2)
    time.sleep(0.3)
    checks.append(("reap kills the grandchild, not just the wrapper",
                   reaped == ["TARGET"] and not alive(target_gc)))
    # NEGATIVE CONTROL: a reap that killed everything would pass the check above.
    checks.append(("reap leaves an unlisted job's group alone", alive(bystander_gc)))
    checks.append(("reap skips a finished job", reap([target], grace=1) == []))
    os.killpg(bystander.proc.pid, signal.SIGKILL)
    bystander.proc.wait()
    # A red run leaves the target's grandchild behind; the suite must not leak it either way.
    if alive(target_gc):
        os.kill(target_gc, signal.SIGKILL)

from supervise import reap_leftovers  # noqa: E402

# A FINISHED LEADER CAN LEAVE ITS GROUP BEHIND: the orphan must die before the slot is reused.
with tempfile.TemporaryDirectory() as tmp:
    pf = os.path.join(tmp, "o.pid")
    leader = subprocess.Popen(["/bin/sh", "-c", f"sleep 300 & echo $! > {pf}"],
                              start_new_session=True, stdin=subprocess.DEVNULL,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    leader.wait()
    for _ in range(50):
        if os.path.exists(pf) and open(pf).read().strip():
            break
        time.sleep(0.1)
    orphan = int(open(pf).read().strip())
    _, keep_gc = grandchild_job("KEEP", os.path.join(tmp, "k.pid"), True)
    # POSITIVE CONTROL: the orphan outlived its exited leader, so there is something to reap.
    checks.append(("a finished leader leaves its background child running", alive(orphan)))
    emptied = reap_leftovers(leader.pid, grace=2)
    time.sleep(0.2)
    checks.append(("reap_leftovers kills a finished job's orphaned group",
                   emptied and not alive(orphan)))
    checks.append(("reap_leftovers leaves another group alone", alive(keep_gc)))
    checks.append(("reap_leftovers on an empty group reports empty", reap_leftovers(leader.pid, grace=1)))
    for p in (orphan, keep_gc):
        if alive(p):
            os.kill(p, signal.SIGKILL)

# A REPAIR BRIEF CARRIES THE WHOLE REFUTATION. The BLOCKING lines sit after the lens preamble, so
# the observable is a marker placed past any plausible prefix cut.
from supervise import refutation_block, sibling_lens  # noqa: E402

long_verdict = "VERDICT: REFUTED\n" + ("preamble line\n" * 400) + "BLOCKING 1 - the tail marker"
blk = refutation_block({"T-plan-qa-proof": {"outcome": {"evidence": [long_verdict]}}},
                       "T-plan-qa-proof")
checks.append(("repair brief carries the refuting lens id", "REFUTING LENS: T-plan-qa-proof" in blk))
checks.append(("repair brief carries the verdict tail, untruncated",
               "BLOCKING 1 - the tail marker" in blk))
checks.append(("missing evidence is said, never silently blank",
               "recorded no evidence" in refutation_block({}, "X-plan-qa-proof")))
checks.append(("sibling of a proof round-2 lens",
               sibling_lens("A-plan-qa-proof-r2") == "A-plan-qa-falsification-r2"))
checks.append(("sibling of a falsification lens",
               sibling_lens("A-build-qa-falsification") == "A-build-qa-proof"))

# A MINTED NEXT ROUND IS OFFERED AGAIN; a refused one is not.
from supervise import forget_graded_round  # noqa: E402

keys = {("lens_sol", "PB"), ("lens_opus", "PB"), ("repair", "PB"), ("lens_sol", "OTHER")}
forget_graded_round("PB", ["PB-plan-qa-proof: OK REPOINTED PB-SEAL"], keys)
checks.append(("minted round releases that node's keys only", keys == {("lens_sol", "OTHER")}))
capped = {("lens_sol", "PB"), ("repair", "PB")}
forget_graded_round("PB", ["PB-plan-qa-proof-r2: REFUSED refusing to mint"], capped)
checks.append(("refused rerun keeps the keys", capped == {("lens_sol", "PB"), ("repair", "PB")}))

# A HALF THAT RAN IN AN EARLIER RUN IS NOT OWED; a launched proof leg is not owed again.
from supervise import pending_work  # noqa: E402

checks.append(("proof-only row owed until its proof leg launches",
               pending_work("lens_pair", "N", ("N", "N-plan-qa-proof", None), set())))
checks.append(("proof-only row not owed once proof launched, sol key absent",
               not pending_work("lens_pair", "N", ("N", "N-plan-qa-proof", None),
                                {("lens_opus", "N")})))
checks.append(("pair with both halves pending owed until both launched",
               pending_work("lens_pair", "N", ("N", "p", "f"), {("lens_sol", "N")})))

# A BUILDER REPORT IS LANDED ONLY WHEN IT SAYS SUPPORTED; the last agent message is the report.
from supervise import last_agent_message, land_builder_outcome  # noqa: E402

with tempfile.TemporaryDirectory() as tmp:
    cap = os.path.join(tmp, "cap.jsonl")
    with open(cap, "w") as fh:
        fh.write('{"type":"item.completed","item":{"type":"agent_message","text":"planning"}}\n')
        fh.write('{"type":"item.completed","item":{"type":"agent_message","text":"VERDICT: BLOCKED\\nwhy"}}\n')
    checks.append(("last agent message is the report", last_agent_message(cap).startswith("VERDICT: BLOCKED")))
    checks.append(("a BLOCKED builder report is never landed",
                   land_builder_outcome(tmp, "N", cap, tmp).startswith("not landed")))
    checks.append(("an empty capture is never landed",
                   land_builder_outcome(tmp, "N", os.path.join(tmp, "missing.jsonl"), tmp)
                   .startswith("not landed")))

# ROUTED DISPATCH: brief shape and persona follow the routed runner; every lens gets a mutation copy.
import json  # noqa: E402
import supervise  # noqa: E402

checks.append(("codex lens brief carries --codex and its lens kind and phase",
               supervise.brief_flags("build_falsification", "codex")
               == ["--persona", "lens", "--codex", "--lens-kind", "qa-falsification", "--qa-phase", "build"]))
checks.append(("claude proof brief carries no --codex",
               supervise.brief_flags("plan_proof", "claude")
               == ["--persona", "lens", "--lens-kind", "qa-proof", "--qa-phase", "plan"]))
checks.append(("builder and planner briefs follow the runner",
               supervise.brief_flags("builder", "claude") == ["--persona", "builder"]
               and supervise.brief_flags("planner", "codex") == ["--persona", "planner", "--codex"]))
checks.append(("claude personas by role and domain",
               supervise.claude_persona("builder", "CE-FE-X", {}) == "cas_fe_build"
               and supervise.claude_persona("plan_falsification", "R", {}) == "cas_rs_qa_falsification"
               and supervise.claude_persona("investigate", "R", {"kind": "probe"}) == "cas_probe"))
fb_route = {"model": "opus", "effort": "high", "fallback": True}
lens_note = supervise.route_note("build_falsification", fb_route, "X-build-qa-falsification", "/scratch", "/tmp/cas-copy-x")
checks.append(("a fallback lens note declares its route and its mutation copy",
               "DECLARED ROUTE" in lens_note and "/tmp/cas-copy-x" in lens_note
               and "X-build-qa-falsification" in lens_note and "NEVER edit the live repository" in lens_note))
checks.append(("a primary-routed build with no copy adds nothing",
               supervise.route_note("builder", {"model": "sol", "effort": "medium", "fallback": False}, "B", "/s", None) == ""))
checks.append(("a planner copy note tells it records go through node.py, not a verdict",
               "records go through node.py" in supervise.route_note("planner", fb_route, "P", "/s", "/tmp/cas-copy-p")))

# RUNDIR PROFILE: a builder may Edit; a lens may Edit only when a copy was issued; the gate env is seeded.
for profile, copy, expect_edit in (("builder", None, True), ("lens", "/tmp/cas-copy-y", True), ("lens", None, False)):
    rd, _sp, spath, _mp = supervise.seed_rundir("cas_rs_qa_proof", profile=profile, copy=copy)
    settings = json.loads(pathlib.Path(spath).read_text())
    hook = settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"]
    checks.append((f"rundir {profile} copy={bool(copy)}: Edit {'allowed' if expect_edit else 'denied'} and profile seeded",
                   ("Edit" not in settings["permissions"]["deny"]) == expect_edit
                   # Under `-p` an unlisted tool is refused with no prompt: allowed means LISTED.
                   and ("Edit" in settings["permissions"]["allow"]) == expect_edit
                   and f"CASCADE_GATE_PROFILE={profile}" in hook and f'CASCADE_GATE_COPY="{copy or ""}"' in hook))
    supervise.shutil.rmtree(rd, ignore_errors=True)

# A DRY DISPATCH RESOLVES THE ROUTE AND NEVER MINTS A COPY.
supervise.ROUTES.clear()
supervise.ROUTES.update(supervise.routing.parse_spec("builder=opus"))
with tempfile.TemporaryDirectory() as _t:
    before = set(os.listdir(supervise.copies.root()))
    res = supervise.dispatch_role("builder", d=_t, rel=_t, node="NOPE", rec={"risky": True}, own_id="NOPE",
                                  note="n", tag="t", scratch=_t, dry=True)
    checks.append(("dry dispatch mints no mutation copy",
                   not {x for x in set(os.listdir(supervise.copies.root())) - before if x.startswith("cas-copy-")}))
    checks.append(("dry dispatch of a missing node reports the brief refusal", bool(res.err) and res.job is None))
supervise.ROUTES.clear()

# MODEL CHECK: a run that did not run on its routed model is a failed route, not a result.
class _J:
    def __init__(self, route, capture):
        self.route, self.capture = route, capture


opus5 = {"runner": "claude", "model_id": "claude-opus-5", "model": "opus", "effort": "high", "fallback": True}
with tempfile.TemporaryDirectory() as _t:
    def _cap(obj, name):
        p = os.path.join(_t, name)
        pathlib.Path(p).write_text(json.dumps(obj) if not isinstance(obj, str) else obj)
        return p
    ro = supervise.run_outcome
    fable = supervise.routing.resolve("planner", {"risky": True, "structural_type": "cascade"}, environ={}, big=True)
    checks.append(("a run on its routed model is ok",
                   ro(_J(opus5, _cap({"result": "ok", "modelUsage": {"claude-opus-5": {}}}, "a.claude.json"))) == ("ok", None)))
    checks.append(("an Opus 5 run that landed on Opus 4.8 escalates",
                   ro(_J(opus5, _cap({"result": "ok", "modelUsage": {"claude-opus-4-8": {}}}, "b.claude.json")))[0] == "escalate"))
    checks.append(("a Fable run the CLI moved to Opus 4.8 escalates, never retries",
                   ro(_J(fable, _cap({"result": "ok", "modelUsage": {"claude-opus-4-8": {}}}, "b2.claude.json")))[0] == "escalate"))
    checks.append(("a Fable run the CLI moved to Opus 5 is accepted as fell_back",
                   ro(_J(fable, _cap({"result": "ok", "modelUsage": {"claude-opus-5": {}}}, "b3.claude.json")))[0] == "fell_back"))
    checks.append(("a Fable run that finished on Fable is ok",
                   ro(_J(fable, _cap({"result": "ok", "modelUsage": {"claude-fable-5-1": {}}}, "b4.claude.json"))) == ("ok", None)))
    checks.append(("an Opus 5 route may not land on its own Opus 5 fallback's sibling, Fable",
                   ro(_J(opus5, _cap({"result": "ok", "modelUsage": {"claude-fable-5-1": {}}}, "b5.claude.json")))[0] == "escalate"))
    checks.append(("a stray helper model beside the routed one escalates",
                   ro(_J(opus5, _cap({"result": "ok", "modelUsage": {"claude-opus-5": {}, "claude-haiku-4-5-20251001": {}}},
                                     "c.claude.json")))[0] == "escalate"))
    checks.append(("an error result on no model is a failed run, retried",
                   ro(_J(opus5, _cap({"is_error": True, "result": "limit"}, "d.claude.json")))[0] == "failed"))
    checks.append(("an empty usage report is a failed run",
                   ro(_J(opus5, _cap({"result": "ok", "modelUsage": {}}, "d2.claude.json")))[0] == "failed"))
    sol = {"runner": "codex", "model_id": "gpt-5.6-sol", "model": "sol", "effort": "high", "fallback": False}
    checks.append(("a codex capture with an error event fails",
                   ro(_J(sol, _cap('{"type":"turn.failed"}\n', "e.jsonl")))[0] == "failed"))
    checks.append(("a codex capture with a report is ok",
                   ro(_J(sol, _cap('{"type":"item.completed","item":{"text":"VERDICT: SUPPORTED"}}\n', "f.jsonl"))) == ("ok", None)))

    # FALLBACK MARKER: written on the planner record, then read back as heightened scrutiny.
    _cd = pathlib.Path(_t) / "fx2"
    _cd.mkdir()
    subprocess.run([sys.executable, "-B", str(pathlib.Path(supervise.SKILL) / "node.py"), "create", str(_cd),
                    "--id", "PL", "--cascade", "fx2", "--structural-type", "segment", "--kind", "plan",
                    "--title", "t", "--objective", "o", "--acceptance", "a"], capture_output=True, text=True, check=True)
    err = supervise.mark_planner_fallback(str(_cd), "PL", opus5, "claude-fable-5-1 returned an error result")
    rec_pl = json.loads((_cd / "PL.json").read_text())
    checks.append(("the fallback marker lands on the planner record naming the model and the reason",
                   err is None and supervise.planner_fell_back(rec_pl)
                   and any("claude-opus-5" in c["body"] and "fable" in c["body"] for c in rec_pl["comments"])))
    checks.append(("a record without the marker is not treated as a fallback plan", not supervise.planner_fell_back({"comments": []})))
    supervise.ROUTES.clear()
    dry_lens = supervise.dispatch_role("plan_falsification", d=str(_cd), rel=str(_cd), node="PL", rec=rec_pl,
                                       own_id="PL-plan-qa-falsification", note="n", tag="t", scratch=_t, dry=True)
    checks.append(("a fallback plan's lens is routed at xhigh", "@xhigh" in (dry_lens.dry or "")))

# HELPER MODEL PIN: the headless environment strips credentials and pins the helper to the run's model.
_env = supervise.claude_env("claude-fable-5-1", base={"ANTHROPIC_API_KEY": "k", "PATH": "/bin"})
checks.append(("claude env strips the API key and pins the helper model to the run's model",
               "ANTHROPIC_API_KEY" not in _env and _env["ANTHROPIC_DEFAULT_HAIKU_MODEL"] == "claude-fable-5-1"
               and _env["ANTHROPIC_SMALL_FAST_MODEL"] == "claude-fable-5-1"))
checks.append(("claude env pins CARGO_TARGET_DIR to the standing gate dir under the declared scratch root",
               _env["CARGO_TARGET_DIR"] == os.path.join(os.path.realpath(_SCRATCH_BOX), "hylla-gate")
               and supervise.claude_env("m", base={"CASCADE_GATE_DIR": "/g"})["CARGO_TARGET_DIR"] == "/g"))
with tempfile.TemporaryDirectory() as _unmarked:
    _saved_root = os.environ[reap_mod.SCRATCH_VAR]
    os.environ[reap_mod.SCRATCH_VAR] = _unmarked
    try:
        try:
            supervise.supervise([_unmarked], _unmarked, os.path.join(_unmarked, "s.json"), 1, set(), True, 1)
            _code = None
        except SystemExit as e:
            _code = e.code
    finally:
        os.environ[reap_mod.SCRATCH_VAR] = _saved_root
    checks.append(("the supervisor refuses an unmarked scratch root before starting anything",
                   _code == 2 and not os.path.exists(os.path.join(_unmarked, "s.json"))))

# A HEADLESS CLAUDE LOG YIELDS ITS REPORT THE SAME WAY A CODEX CAPTURE DOES.
with tempfile.TemporaryDirectory() as _t:
    _cl = os.path.join(_t, "x.claude.json")
    pathlib.Path(_cl).write_text(json.dumps({"result": "VERDICT: SUPPORTED\nbuilt"}))
    checks.append(("claude builder log is read as the report", last_agent_message(_cl).startswith("VERDICT: SUPPORTED")))

# CLAIM: a pending node an agent will land on moves to in_progress; anything else is untouched.
import json, subprocess, tempfile  # noqa: E401,E402

with tempfile.TemporaryDirectory() as _t:
    _cd = pathlib.Path(_t) / "fx"
    _cd.mkdir()
    subprocess.run([sys.executable, "-B", str(pathlib.Path(supervise.SKILL) / "node.py"), "create", str(_cd),
                    "--id", "RQ", "--cascade", "fx", "--structural-type", "droplet", "--kind", "research",
                    "--title", "t", "--objective", "o", "--acceptance", "a"],
                   capture_output=True, text=True, check=True)
    _first = supervise.claim(str(_cd), "RQ")
    _after = json.loads((_cd / "RQ.json").read_text())["status"]
    _second = supervise.claim(str(_cd), "RQ")
    checks.append(("claim moves a pending node to in_progress", _first is None and _after == "in_progress"))
    checks.append(("claim leaves a non-pending node alone",
                   _second is None and json.loads((_cd / "RQ.json").read_text())["status"] == "in_progress"))
    checks.append(("claim on a missing node reports, never raises", "cannot read" in (supervise.claim(str(_cd), "NOPE") or "")))

# EVERY PERSONA A HEADLESS RUN CAN LAUNCH DECLARES ITS THINKING LEVEL.
_personas = sorted(p.stem for p in (pathlib.Path(supervise.REPO) / ".claude" / "agents").glob("cas_*.md"))
checks.append(("every cas_* persona declares an effort the CLI accepts",
               bool(_personas) and all(supervise.persona_effort(p) in ("low", "medium", "high", "xhigh", "max")
                                       for p in _personas)))
checks.append(("planners and lenses think high, builders low",
               supervise.persona_effort("cas_rs_plan") == "high"
               and supervise.persona_effort("cas_rs_qa_falsification") == "high"
               and supervise.persona_effort("cas_rs_build") == "low"))

# A HEADLESS RUN THAT DIED ON THE ACCOUNT LIMIT IS RECOGNISED; a normal error or success is not.
with tempfile.TemporaryDirectory() as _t:
    def _log(obj):
        p = pathlib.Path(_t) / f"l{len(list(pathlib.Path(_t).iterdir()))}.json"
        p.write_text(json.dumps(obj))
        return str(p)
    checks.append(("session-limit death is recognised",
                   "session limit" in (supervise.usage_limit(_log(
                       {"is_error": True, "result": "You've hit your session limit · resets 6:30pm"})) or "")))
    checks.append(("a successful run naming a limit in its text is not a limit death",
                   supervise.usage_limit(_log({"is_error": False, "result": "the rate limit guard holds"})) is None))
    checks.append(("an ordinary error is not a limit death",
                   supervise.usage_limit(_log({"is_error": True, "result": "tool call failed"})) is None))
    checks.append(("a missing or unreadable log is not a limit death",
                   supervise.usage_limit(None) is None and supervise.usage_limit(str(pathlib.Path(_t) / "nope")) is None))

# THE LOOP: an undeclared model drains the run for the developer, a CLI fallback to Opus 5 marks the
# plan, and every slot a job held is back in the pool when the loop ends.
class _Proc:
    returncode = 0

    def poll(self):
        return 0


def _drive(usage, role="planner", route=None, first=None):
    """`first`: {node: result json} dispatched together in cycle 1, instead of the single N."""
    marks, rows_seen = [], {"n": 0}
    saved = {k: getattr(supervise, k) for k in ("plan_work", "dispatch_role", "mark_model_escalation",
                                               "mark_planner_fallback", "tree_lines", "POLL_SECONDS", "SLOT_POOL")}
    with tempfile.TemporaryDirectory() as t:
        base = os.path.join(t, "tmp")
        os.mkdir(base)
        src = pathlib.Path(t) / "repo"
        (src / "a").mkdir(parents=True)
        (src / "a" / "f.rs").write_text("x\n")
        cap = os.path.join(t, "run.claude.json")
        pathlib.Path(cap).write_text(json.dumps({"result": "done", "modelUsage": {m: {} for m in usage}}))

        # N is offered first; M only once N has finished, so M launching means the loop kept going.
        caps = {}
        for node, result in (first or {}).items():
            caps[node] = os.path.join(t, f"{node}.claude.json")
            pathlib.Path(caps[node]).write_text(json.dumps(result))
        firsts = list(first or {"N": None})

        def plan_work(dirs, only, recs_by_dir):
            recs_by_dir[t] = {n: {"id": n} for n in firsts + ["M"]}
            rows_seen["n"] += 1
            return ([(t, "decompose", n, (n,)) for n in firsts] if rows_seen["n"] == 1
                    else [(t, "decompose", "M", ("M",))])

        def dispatch_role(*args, **kw):
            role_ = args[0] if args else kw.pop("role")
            marks.append(("dispatched", kw["node"]) + (("retry",) if kw.get("force_route") else ()))
            slot = supervise.SLOT_POOL.acquire()
            j = supervise.Job(role_, kw["node"], "fable", _Proc(), None, caps.get(kw["node"]))
            j.route = kw.get("force_route") or route
            j.capture, j.slot, j.copy = caps.get(kw["node"], cap), slot, slot.path
            j.spec = {k: v for k, v in dict(kw, role=role_).items() if k not in ("force_route", "dry")}
            return supervise.Launch(job=j)

        supervise.plan_work = plan_work
        supervise.dispatch_role = dispatch_role
        supervise.mark_model_escalation = lambda d, n, r, why: marks.append(("escalation", n, why))
        supervise.mark_planner_fallback = lambda d, n, r, why: marks.append(("fallback", n, r["model_id"]))
        supervise.tree_lines = lambda: set()
        supervise.POLL_SECONDS = 0
        supervise.SLOT_POOL = supervise.copies.SlotPool(2, src=str(src), base=base)
        try:
            state, stop = supervise._loop([t], t, os.path.join(t, "status.json"), 2, set(), False, 5, [])
            free = list(supervise.SLOT_POOL.free)
            closed = supervise.SLOT_POOL.close() and not os.listdir(base)
        finally:
            for k, v in saved.items():
                setattr(supervise, k, v)
    return state, stop, marks, free, closed


_fable = supervise.routing.resolve("planner", {"risky": True, "structural_type": "cascade"}, environ={}, big=True)
assert _fable["model"] == "fable"
_state, _stop, _marks, _free, _closed = _drive(["claude-opus-4-8"], route=_fable)
checks.append(("an Opus 4.8 substitution marks the node and launches nothing after it",
               "MODEL ESCALATION" in (_stop or "") and _state["model_escalation"]
               and [m[:2] for m in _marks] == [("dispatched", "N"), ("escalation", "N")]))
checks.append(("the escalated job's slot is back in the pool and close leaves nothing", _free == [0, 1] and _closed))
_state, _stop, _marks, _free, _closed = _drive(["claude-opus-5"], route=_fable)
checks.append(("a CLI fallback to Opus 5 keeps the run going and marks the plan PLANNER-FALLBACK on Opus 5",
               "MODEL ESCALATION" not in (_stop or "") and ("fallback", "N", "claude-opus-5") in _marks
               and ("dispatched", "M") in _marks))
_state, _stop, _marks, _free, _closed = _drive(["claude-fable-5-1"], route=_fable)
checks.append(("a clean Fable run marks nothing", not [m for m in _marks if m[0] != "dispatched"]))

# SAME POLL: a failed run listed BEFORE an escalating one is not retried, whatever the job order.
_fail = {"is_error": True, "result": "API error 529 overloaded", "modelUsage": {}}
_state, _stop, _marks, _free, _closed = _drive([], route=_fable, first={
    "A": _fail, "N": {"result": "x", "modelUsage": {"claude-opus-4-8": {}}}})
checks.append(("a failure beside an escalation in the same poll is never retried, and nothing launches after",
               "MODEL ESCALATION" in (_stop or "") and not [m for m in _marks if "retry" in m]
               and ("dispatched", "M") not in _marks))
# A USAGE LIMIT DRAINS: the failed run it killed is not retried into the same limit.
_state, _stop, _marks, _free, _closed = _drive([], route=_fable, first={
    "L": {"is_error": True, "result": "Claude AI usage limit reached", "modelUsage": {}}})
checks.append(("a run killed by a usage limit is not retried and the loop drains",
               "USAGE LIMIT" in (_stop or "") and not [m for m in _marks if "retry" in m]))
# AN ORDINARY FAILURE RETRIES ONCE, AND THE RETRY IS NEVER RETRIED.
_state, _stop, _marks, _free, _closed = _drive([], route=_fable, first={"A": _fail})
checks.append(("an ordinary failure retries exactly once", _marks.count(("dispatched", "A", "retry")) == 1))

# A RETRY IS TRACKED THE MOMENT IT LAUNCHES: an exception later in the same poll still finds it to reap.
_saved2 = {k: getattr(supervise, k) for k in ("plan_work", "dispatch_role", "regrade_after_repair", "tree_lines",
                                              "POLL_SECONDS", "SLOT_POOL")}
with tempfile.TemporaryDirectory() as _t:
    _base = os.path.join(_t, "tmp")
    os.mkdir(_base)
    (pathlib.Path(_t) / "repo").mkdir()
    _fcap = os.path.join(_t, "A.claude.json")
    pathlib.Path(_fcap).write_text(json.dumps(_fail))
    _okcap = os.path.join(_t, "B.claude.json")
    pathlib.Path(_okcap).write_text(json.dumps({"result": "x", "modelUsage": {"claude-fable-5-1": {}}}))
    _seen = {"n": 0}

    def _pw(dirs, only, recs_by_dir):
        recs_by_dir[_t] = {"A": {}, "B": {}}
        _seen["n"] += 1
        return [(_t, "decompose", "A", ("A",)), (_t, "decompose", "B", ("B",))] if _seen["n"] == 1 else []

    def _dr(*args, **kw):
        role_ = args[0] if args else kw.pop("role")
        j = supervise.Job(role_, kw["node"], "fable", _Proc() if not kw.get("force_route") else type("P", (), {"poll": lambda s: None, "returncode": None})(), None, None)
        j.route = kw.get("force_route") or _fable
        j.capture = _fcap if kw["node"] == "A" else _okcap
        j.spec = {k: v for k, v in dict(kw, role=role_).items() if k not in ("force_route", "dry")}
        if kw["node"] == "B":
            j.regrade = ("d", "x")
        return supervise.Launch(job=j)

    def _boom2(*a):
        raise RuntimeError("landing failed")
    supervise.plan_work, supervise.dispatch_role, supervise.regrade_after_repair = _pw, _dr, _boom2
    supervise.tree_lines, supervise.POLL_SECONDS = (lambda: set()), 0
    supervise.SLOT_POOL = supervise.copies.SlotPool(2, src=os.path.join(_t, "repo"), base=_base)
    _jobs = []
    try:
        try:
            supervise._loop([_t], _t, os.path.join(_t, "s.json"), 2, set(), False, 5, _jobs)
        except RuntimeError:
            pass
        checks.append(("a retry launched before an exception in the same poll is in the reapable job list",
                       any(j.node == "A" and j.route.get("retry") for j in _jobs)))
    finally:
        for k, v in _saved2.items():
            setattr(supervise, k, v)

# BIG-PLANNER CHOICE: roots and named nodes want it; the share cap never refuses the first, then holds.
_saved3 = (set(supervise.BIG_NODES), dict(supervise.PLANNER_LAUNCHES))
supervise.BIG_NODES.clear()
supervise.BIG_NODES.add("NAMED")
supervise.PLANNER_LAUNCHES.update(all=0, big=0)
checks.append(("a non-root, unnamed planner never gets the big planner", supervise.choose_big("X", {})[0] is False))
checks.append(("the first root of a run gets the big planner", supervise.choose_big("R", {"structural_type": "cascade"}) == (True, None)))
supervise.PLANNER_LAUNCHES.update(all=1, big=1)
_second = supervise.choose_big("R2", {"structural_type": "cascade"})
checks.append(("a second big plan beyond the 20% share is capped with a stated reason", _second[0] is False and "capped" in (_second[1] or "")))
supervise.PLANNER_LAUNCHES.update(all=9, big=1)
checks.append(("a named non-root planner gets the big planner while the share allows it", supervise.choose_big("NAMED", {}) == (True, None)))
supervise.BIG_NODES.clear()
supervise.BIG_NODES.update(_saved3[0])
supervise.PLANNER_LAUNCHES.update(_saved3[1])
# A SPAWN THAT FAILS LEAVES NOTHING: its slot is back in the pool and its temp dir is gone; a repair never
# asks for the big planner; an explicit planner=fable route spends no share.
_saved4 = {k: getattr(supervise, k) for k in ("render_brief", "launch_codex", "SLOT_POOL", "claim", "ROUTES")}
with tempfile.TemporaryDirectory() as _t:
    _b = os.path.join(_t, "tmp")
    os.mkdir(_b)
    (pathlib.Path(_t) / "repo").mkdir()
    _orig_root2 = supervise.copies.root
    supervise.copies.root = lambda: _b
    supervise.SLOT_POOL = supervise.copies.SlotPool(1, src=os.path.join(_t, "repo"), base=_b)
    supervise.render_brief = lambda *a, **k: (os.path.join(_t, "brief.txt"), None)
    supervise.claim = lambda *a, **k: None

    def _no_spawn(*a, **k):
        raise OSError("codex not on PATH")
    supervise.launch_codex = _no_spawn
    try:
        _r = supervise.dispatch_role("plan_falsification", d=_t, rel=_t, node="N", rec={}, own_id="N-plan-qa-falsification",
                                     note="n", tag="t", scratch=_t, dry=False)
        checks.append(("a failed spawn returns an error, releases its slot and removes its temp dir",
                       bool(_r.err) and "spawn failed" in _r.err and supervise.SLOT_POOL.free == [0]
                       and not [e for e in os.listdir(_b) if e.startswith("cas-jobtmp-")]))
        supervise.SLOT_POOL.close()
    finally:
        supervise.copies.root = _orig_root2
        for k, v in _saved4.items():
            setattr(supervise, k, v)
# BIG-PLANNER RATIONING, through dispatch_role itself (dry, so nothing launches).
_saved5 = {k: getattr(supervise, k) for k in ("render_brief",)}
supervise.render_brief = lambda *a, **k: ("/dev/null", None)
_saved5b = (set(supervise.BIG_NODES), dict(supervise.PLANNER_LAUNCHES), dict(supervise.ROUTES))
try:
    supervise.PLANNER_LAUNCHES.update(all=0, big=0)
    _root_rec = {"structural_type": "cascade"}
    _rep = supervise.dispatch_role("planner", d="d", rel="d", node="R", rec=_root_rec, own_id="R", note="n", tag="t",
                                   scratch="/tmp", dry=True, allow_big=False)
    checks.append(("a repair of a root never asks for the big planner", "opus@" in (_rep.dry or "")))
    _dec = supervise.dispatch_role("planner", d="d", rel="d", node="R", rec=_root_rec, own_id="R", note="n", tag="t",
                                   scratch="/tmp", dry=True)
    checks.append(("a decompose of a root asks for the big planner", "fable@" in (_dec.dry or "")))
    _oa = dict(supervise.os.environ)
    supervise.os.environ["CASCADE_PLANNER_FAMILY"] = "openai"
    try:
        _oar = supervise.dispatch_role("planner", d="d", rel="d", node="R", rec=_root_rec, own_id="R", note="n", tag="t",
                                       scratch="/tmp", dry=True)
    finally:
        supervise.os.environ.clear()
        supervise.os.environ.update(_oa)
    checks.append(("an openai big plan that is not risky stays on Sol and says why", "sol@" in (_oar.dry or "") and "RISKY" in (_oar.dry or "")))
    supervise.ROUTES.clear()
    supervise.ROUTES.update(supervise.routing.parse_spec("planner=fable"))
    _called = []
    _orig_choose = supervise.choose_big
    supervise.choose_big = lambda *a: (_called.append(a) or (True, None))
    try:
        supervise.dispatch_role("planner", d="d", rel="d", node="X", rec={}, own_id="X", note="n", tag="t", scratch="/tmp", dry=True)
    finally:
        supervise.choose_big = _orig_choose
    checks.append(("an explicit planner route is never rationed: the big-planner choice is not consulted", _called == []))
finally:
    supervise.render_brief = _saved5["render_brief"]
    supervise.BIG_NODES.clear()
    supervise.BIG_NODES.update(_saved5b[0])
    supervise.PLANNER_LAUNCHES.update(_saved5b[1])
    supervise.ROUTES.clear()
    supervise.ROUTES.update(_saved5b[2])
_pinned = supervise.routing.resolve("planner", {"structural_type": "cascade", "risky": True},
                                    routes=supervise.routing.parse_spec("planner=fable@low"), environ={})
checks.append(("a pin chosen for Fable does not carry to the Opus retry, which takes the planner's tier",
               supervise.routing.fallback_of("planner", _pinned)["effort"] == "xhigh"))

# REFUSAL: a classifier refusal is a failed run, retried on the declared fallback; the refusal fallback is off.
with tempfile.TemporaryDirectory() as _t:
    _rc = os.path.join(_t, "r.claude.json")
    pathlib.Path(_rc).write_text(json.dumps({"result": "", "stop_reason": "refusal", "modelUsage": {"claude-fable-5-1": {}}}))
    checks.append(("a classifier refusal is a failed run, not ok", supervise.run_outcome(_J(_fable, _rc))[0] == "failed"))
checks.append(("every headless Claude run disables the silent refusal fallback",
               supervise.claude_env("claude-fable-5-1", base={})["CLAUDE_CODE_DISABLE_REFUSAL_FALLBACK"] == "1"))
checks.append(("a Fable brief states the code is our own project",
               supervise.OWN_PROJECT_NOTE in supervise.route_note("planner", _fable, "X", "/tmp", None)
               and supervise.OWN_PROJECT_NOTE not in supervise.route_note("planner", dict(_fable, model="opus"), "X", "/tmp", None)))

# THE CLI FALLBACK FLAG: Fable carries --fallback-model claude-opus-5; Opus 5 carries none.
_fa = supervise.claude_argv("p", _fable["model_id"], "high", "s", "st", "m", cli_fallback_id=_fable["cli_fallback_id"])
_op = supervise.claude_argv("p", "claude-opus-5", "high", "s", "st", "m", cli_fallback_id=None)
checks.append(("a Fable launch passes --fallback-model claude-opus-5 and an Opus launch passes none",
               _fa[_fa.index("--fallback-model") + 1] == "claude-opus-5" and "--fallback-model" not in _op))

# ANY EXIT FROM THE LOOP CLEANS UP: an exception reaps, deletes slots, releases the run lock, re-raises.
_saved = {"plan_work": supervise.plan_work}
with tempfile.TemporaryDirectory() as _t:
    def _boom(dirs, only, recs_by_dir):
        raise ValueError("unparsable record")
    supervise.plan_work = _boom
    _orig_root = supervise.copies.root
    supervise.copies.root = lambda: _t
    try:
        _raised = False
        try:
            supervise.supervise([_t], _t, os.path.join(_t, "s.json"), 2, set(), False, 1)
        except ValueError:
            _raised = True
        _relock = supervise.copies.RunLock(base=_t)
        checks.append(("an exception in the loop is re-raised after cleanup, the lock released and status written",
                       _raised and _relock.acquire() and "ValueError" in json.loads(pathlib.Path(_t, "s.json").read_text())["stop_reason"]))
        _relock.release()
    finally:
        supervise.plan_work = _saved["plan_work"]
        supervise.copies.root = _orig_root

# SLOT EXHAUSTION STARTS NO PROCESS, so the node stays offered and launches once a slot frees.
_saved3 = {k: getattr(supervise, k) for k in ("plan_work", "dispatch_role", "tree_lines", "POLL_SECONDS")}
_offers = []
with tempfile.TemporaryDirectory() as _t:
    def _pw3(dirs, only, recs_by_dir):
        recs_by_dir[_t] = {"S": {"id": "S"}}
        return [] if ("S", "job") in _offers else [(_t, "decompose", "S", ("S",))]

    def _dr3(*args, **kw):
        if not _offers:
            _offers.append(("S", "exhausted"))
            return supervise.Launch(err=f"mutation slot failed: {supervise.copies.SLOT_EXHAUSTED}")
        _offers.append(("S", "job"))
        return supervise.Launch()

    supervise.plan_work, supervise.dispatch_role = _pw3, _dr3
    supervise.tree_lines, supervise.POLL_SECONDS = (lambda: set()), 0
    try:
        supervise._loop([_t], _t, os.path.join(_t, "status.json"), 2, set(), False, 4, [])
    finally:
        for k, v in _saved3.items():
            setattr(supervise, k, v)
checks.append(("a dispatch refused for slot exhaustion is offered again and launches on a later cycle",
               _offers == [("S", "exhausted"), ("S", "job")]))

for name, ok in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}")
ok = all(o for _, o in checks)
print("RESULT:", "PASS" if ok else "FAIL")
# EXIT NON-ZERO ON FAIL. A suite that prints FAIL and exits 0 reads as green to every runner.
raise SystemExit(0 if ok else 1)
