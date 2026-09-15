"""Tests for the supervisor's crate-conflict admission — CLAUDE.md §3's named serializer.

The NEGATIVE controls carry the weight here. A guard that defers everything satisfies the rule
and destroys the wide parallelism the same constitution demands, so "disjoint crates run wide"
and "two mutators not serialized" are what keep this honest.

    python3 -B .claude/skills/cascade/supervise_test.py
"""
import pathlib, sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from supervise import suite_crates, mutated_crates, crate_conflict, ALL_CRATES, Job  # noqa: E402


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
    checks.append(("a run on its routed model passes the model check",
                   supervise.run_failure(_J(opus5, _cap({"result": "ok", "modelUsage": {"claude-opus-5": {}}}, "a.claude.json"))) is None))
    checks.append(("a fallback that landed on Opus 4.8 fails the model check",
                   "instead of claude-opus-5" in (supervise.run_failure(_J(opus5, _cap(
                       {"result": "ok", "modelUsage": {"claude-opus-4-8": {}}}, "b.claude.json"))) or "")))
    checks.append(("a stray helper model beside the routed one fails",
                   "also ran" in (supervise.run_failure(_J(opus5, _cap(
                       {"result": "ok", "modelUsage": {"claude-opus-5": {}, "claude-haiku-4-5-20251001": {}}}, "c.claude.json"))) or "")))
    checks.append(("an error result fails",
                   "error result" in (supervise.run_failure(_J(opus5, _cap({"is_error": True, "result": "limit"}, "d.claude.json"))) or "")))
    sol = {"runner": "codex", "model_id": "gpt-5.6-sol", "model": "sol", "effort": "high", "fallback": False}
    checks.append(("a codex capture with an error event fails",
                   "error event" in (supervise.run_failure(_J(sol, _cap('{"type":"turn.failed"}\n', "e.jsonl"))) or "")))
    checks.append(("a codex capture with a report passes",
                   supervise.run_failure(_J(sol, _cap('{"type":"item.completed","item":{"text":"VERDICT: SUPPORTED"}}\n', "f.jsonl"))) is None))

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

for name, ok in checks:
    print(f"{'PASS' if ok else 'FAIL'}  {name}")
ok = all(o for _, o in checks)
print("RESULT:", "PASS" if ok else "FAIL")
# EXIT NON-ZERO ON FAIL. A suite that prints FAIL and exits 0 reads as green to every runner.
raise SystemExit(0 if ok else 1)
