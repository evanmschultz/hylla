"""Run the cascade frontier to completion, firing follow-ups, until it needs a human.

WHAT IT IS: `advance.py` answers "what is dispatchable now" once. This keeps asking, launches what
it finds, waits, and asks again — so a planner landing green fires its lens pair without the
orchestrator noticing the transition and typing the next command. It stops on its own when the tree
is at rest or when something needs a ruling.

WHY IT EXISTS: measured this session — a builder was dispatched before its plan-QA lenses passed
because nobody was watching the moment the twins landed, and no mechanism connected the two events.
That is not an attention failure, it is a missing listener. This is the listener.

LOOK INSIDE IT WHILE IT RUNS: it rewrites `$CASCADE_SCRATCH/supervise-status-<pid>.json` (path printed at start) every
poll, holding the live roster, what finished, what it launched and why it stopped. Read that file;
never tail the transcripts, which are large by design.

TWO BILLING RULES, BOTH MEASURED, NEITHER OPTIONAL:
  - Claude-family dispatches run `env -u ANTHROPIC_API_KEY claude -p`. With the key set, `claude -p`
    announces that it takes precedence over the claude.ai login and bills the API — HYLLA.md §5 says
    NEVER, and the measurement agrees.
  - They run from a TMP RUNDIR, not the repo. Measured cache-creation for an identical one-word
    reply: 6,311 tokens from a tmp dir, 17,084 from the repo, 69,849 from the repo with `--agent`.
    The persona is injected instead, so context is what we chose rather than whatever the tree loads.

IT NEVER WRITES A RECORD. Agents write their own outcomes; this only launches them and reads state.
"""

import json
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time

SKILL = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(os.path.dirname(SKILL)))
sys.path.insert(0, SKILL)

import advance  # noqa: E402
import copies  # noqa: E402
import routing  # noqa: E402

HOOKS = os.path.join(REPO, ".claude", "hooks")
POLL_SECONDS = 20
DEFAULT_MAX = 12
GATE_NAMES = ("hylla-gate", "hylla-gate-tauri")


def gate_dirs():
    """The standing gate dirs under the declared scratch root (`reap.py where`)."""
    base = copies.root()
    return tuple(os.path.join(base, n) for n in GATE_NAMES)


def die(msg: str) -> None:
    print(f"REFUSED: {msg}")
    raise SystemExit(2)


def persona_text(name: str) -> str:
    """The persona body, with its YAML frontmatter stripped.

    Injected rather than loaded, because loading it costs the whole repo instruction tree with it.
    A missing persona is FATAL: a lens running without its contract grades by improvisation.
    """
    p = os.path.join(REPO, ".claude", "agents", f"{name}.md")
    if not os.path.isfile(p):
        die(f"persona {name} not found at {p}")
    body = open(p, encoding="utf-8").read()
    if body.startswith("---"):
        end = body.find("\n---", 3)
        if end != -1:
            body = body[end + 4:]
    return body.strip()


def persona_effort(name: str) -> str:
    """The persona's declared `effort:` frontmatter; the injected body loses it, so it is passed as a flag.

    A persona declaring none is FATAL for the same reason as a missing persona: the thinking level is
    part of the role (HYLLA §5), and a silent default would run a planner at whatever the CLI picks.
    """
    p = os.path.join(REPO, ".claude", "agents", f"{name}.md")
    head = open(p, encoding="utf-8").read().split("\n---", 1)[0]
    for line in head.splitlines():
        if line.startswith("effort:"):
            return line.split(":", 1)[1].strip()
    die(f"persona {name} declares no effort")


class Job:
    def __init__(self, kind, node, family, proc, rundir, log, mutates=(), runs=()):
        self.kind, self.node, self.family = kind, node, family
        self.proc, self.rundir, self.log = proc, rundir, log
        self.mutates, self.runs = frozenset(mutates), frozenset(runs)
        self.started = time.time()
        self.regrade: tuple | None = None
        self.land_build: tuple | None = None
        self.copy: str | None = None
        self.slot: copies.Slot | None = None
        self.tmpdir: str | None = None
        self.route: dict | None = None
        self.capture: str | None = None
        self.spec: dict | None = None
        self.fallback_reason: str | None = None

    def done(self):
        return self.proc.poll() is not None

    def row(self):
        return {"kind": self.kind, "node": self.node, "family": self.family,
                "elapsed_s": round(time.time() - self.started), "rc": self.proc.poll()}


_P_FLAG = re.compile(r"(?:^|\s)(?:-p|--package)[\s=]+([A-Za-z0-9_-]+)")
_WORKSPACE = re.compile(r"--workspace\b|\bxtask\s+(?:ci|test|coverage|doctests)\b")
# The whole workspace as one opaque crate: a job running it touches every lane, so it conflicts
# with any mutator at all. A sentinel keeps that in the same set algebra as a named crate.
ALL_CRATES = "\0workspace"


def suite_crates(rec):
    """Crates whose SUITE this node RUNS.

    `validation_plan` ENTRIES ARE LARGELY PROSE IN THIS CORPUS, so scanning the joined text finds
    `--workspace` inside a sentence that merely MENTIONS it and starves the node against every
    mutator in the wave. Only an entry that STARTS with a cargo/pnpm invocation is read as a
    command; the rest is narrative.

    The node's declared `crates` is the FALLBACK, never the plan text alone: an FE plan, a
    `--manifest-path` plan and a `--test`-only plan all name no `-p` while still running that
    crate's suite, and reading `runs` as empty there is exactly the false green that co-schedules
    a lens with a mutator.
    """
    cmds = [str(c) for c in (rec.get("validation_plan") or [])
            if str(c).lstrip().startswith(("cargo ", "pnpm ", "env "))]
    plan = " ".join(cmds)
    if _WORKSPACE.search(plan):
        return {ALL_CRATES}
    return set(_P_FLAG.findall(plan)) or {c for c in (rec.get("crates") or [])
                                          if isinstance(c, str)}


def mutated_crates(rec):
    """Crates this node WRITES. A lens writes nothing; only a build droplet mutates."""
    if rec.get("kind") != "build":
        return set()
    return {c for c in (rec.get("crates") or []) if isinstance(c, str)}


def crate_conflict(mutates, runs, jobs):
    """The serializer CLAUDE.md §3 names: never co-schedule a builder MUTATING a crate with an
    agent RUNNING that crate's suite.

    THE HAZARD IS SEMANTIC, NOT THE BUILD LOCK. Cargo's lock only SLOWS concurrent crates, which
    is why the constitution refuses to serialize on it — but a suite that compiles a half-written
    tree reports a result about no version of the code, and it reads as a product defect. Two
    MUTATORS on one crate are left alone: file overlap is the seal's rule, and ordering every
    same-crate pair would serialize what the same constitution demands run wide.
    """
    def hits(a, b):
        return bool(a & b) or (ALL_CRATES in a and b) or (ALL_CRATES in b and a)
    for j in jobs:
        if hits(mutates, j.runs) or hits(runs, j.mutates):
            return j
    return None


REAP_GRACE_SECONDS = 10


def reap(jobs, grace=REAP_GRACE_SECONDS):
    """Signal every unfinished job's WHOLE process group; return the nodes reaped.

    THE CHILD IS NEVER THE AGENT. `run_sol.sh` execs nothing — it is a shell holding `codex`, which
    holds the tool shells running cargo — so signalling the pid alone kills the wrapper and orphans
    the agent, which then keeps writing records nobody is watching. Every launch therefore starts
    its own session, making pgid == pid, and the group is what gets the signal. TERM first so a
    builder can restore a falsifier mutation; KILL only after the grace window.
    """
    live = [j for j in jobs if not j.done()]
    for j in live:
        try:
            os.killpg(j.proc.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
    deadline = time.time() + grace
    while time.time() < deadline and any(not j.done() for j in live):
        time.sleep(0.2)
    for j in live:
        try:
            os.killpg(j.proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        j.proc.wait()
    return [j.node for j in live]


def reap_leftovers(pgid, grace=REAP_GRACE_SECONDS):
    """Kill what a FINISHED job left in its process group; True when the group is empty.

    The leader exiting does not end the group: an agent's background tool shell outlives it and keeps
    writing into the mutation copy, which the pool then hands to the next lens.
    """
    def alive():
        try:
            os.killpg(pgid, 0)
            return True
        except (ProcessLookupError, PermissionError):
            return False
    if not alive():
        return True
    os.killpg(pgid, signal.SIGTERM)
    deadline = time.time() + grace
    while time.time() < deadline and alive():
        time.sleep(0.2)
    if alive():
        try:
            os.killpg(pgid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        time.sleep(0.2)
    return not alive()


class Interrupted(Exception):
    pass


def _raise_interrupted(signum, _frame):
    raise Interrupted(signal.Signals(signum).name)


def refutation_block(recs, twin_id):
    """The refuting lens's id and its FULL verdict, for a repair brief.

    A repair briefed with "the finding quoted above" and no finding repaired whatever it could see —
    measured: it fixed a MINOR from an old comment and reported SUPPORTED over the BLOCKING it was
    sent for. Never truncated: the BLOCKING lines sit after the lens's preamble, past any prefix.
    """
    twin = recs.get(twin_id or "") or {}
    ev = (twin.get("outcome") or {}).get("evidence") or []
    body = max((e for e in ev if isinstance(e, str)), key=len, default="").strip()
    if not body:
        body = "(the lens recorded no evidence text — read its record before repairing anything)"
    # ONLY BLOCKING IS REPAIRED AT PLAN TIME (DL-237 part 1). Repairing every MAJOR grew each contract
    # round over round and handed the next lens a larger ungraded surface — measured in five capped
    # cascades. A lens's proposed wording is an ungraded claim, not a contract to paste.
    return (f"\n\nREFUTING LENS: {twin_id}. Its full verdict follows. Only its BLOCKING findings are in "
            f"scope: repair each on EVERY field and record that carries the claim (title, objective, "
            f"acceptance, validation_plan, unknowns, context_blocks labels), never only the one quoted. "
            f"MAJOR and MINOR findings go into unknowns as ROUTED-TO-BUILD, not into acceptance. A "
            f"wording or shape the lens proposes is an UNGRADED claim: re-derive it at bytes before "
            f"adopting it, and name any adopted text in unknowns for the next grader."
            f"\n----- BEGIN VERDICT -----\n{body}\n----- END VERDICT -----")


def pending_work(bucket, nid, item, launched):
    """Whether a frontier row still owes a dispatch in THIS supervisor run.

    A lens or build-QA PAIR is two halves launched in different cycles, so it stays actionable while
    EITHER still-pending half is unlaunched. A half whose twin is no longer pending (its id is None
    in the row) is not owed: it may have run in an EARLIER supervisor run, whose keys this run never
    saw, and demanding its key relaunched the other half every cycle.
    """
    if bucket in ("build_qa", "lens_pair"):
        sol, opus = (("build_qa_sol", "build_qa_opus") if bucket == "build_qa"
                     else ("lens_sol", "lens_opus"))
        _n, pid, fid = item
        return bool((fid and (sol, nid) not in launched)
                    or (pid and (opus, nid) not in launched))
    return (bucket, nid) not in launched


def sibling_lens(twin_id):
    """The other lens of the same target and phase, at the same round spelling."""
    if "-qa-proof" in twin_id:
        return twin_id.replace("-qa-proof", "-qa-falsification")
    return twin_id.replace("-qa-falsification", "-qa-proof")


def last_agent_message(jsonl_path):
    """The final agent text in a codex capture or a headless Claude JSON log."""
    if jsonl_path and jsonl_path.endswith(".claude.json"):
        try:
            with open(jsonl_path, encoding="utf-8") as fh:
                return str(json.load(fh).get("result") or "")
        except (OSError, ValueError):
            return ""
    last = ""
    try:
        with open(jsonl_path, encoding="utf-8") as fh:
            for line in fh:
                try:
                    ev = json.loads(line)
                except ValueError:
                    continue
                item = ev.get("item") or {}
                if ev.get("type") == "item.completed" and isinstance(item.get("text"), str):
                    last = item["text"]
    except OSError:
        return ""
    return last


def land_builder_outcome(cascade_dir, node, jsonl_path, scratch):
    """Record a finished Sol builder's report on its droplet and mint its build-QA pair.

    A codex builder cannot write records, and nothing else did: the droplet stayed `pending` with no
    outcome, so build-QA never fired and the loop reported "tree at rest" over finished code —
    measured on HG3-GATE. Only a report whose first line says SUPPORTED is landed; anything else
    (BLOCKED, an empty capture) is left for the orchestrator, because landing it as done would send
    lenses at work the builder itself said is not finished.
    """
    text = last_agent_message(jsonl_path).strip()
    # A FALLBACK BUILDER DECLARES ITS MODEL ON LINE ONE (HYLLA §5), so the token may follow it.
    # The window stays small: a token deep in the prose may be a quoted falsifier, not the result.
    head = [ln for ln in text.splitlines() if ln.strip()][:3]
    if not any(ln.lstrip("# ").startswith("VERDICT: SUPPORTED") for ln in head):
        return f"not landed: no leading VERDICT: SUPPORTED in {' | '.join(head)[:120]!r}"
    ev = os.path.join(scratch, f"sup_{node}-b.report.txt")
    with open(ev, "w", encoding="utf-8") as fh:
        fh.write(text + "\n")
    node_py = [sys.executable, "-B", os.path.join(SKILL, "node.py")]
    ts = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    # A supervisor that dies here takes every running agent's reaping with it, so a bad cascade dir
    # is a reported stop, never an exit.
    try:
        cascade = advance.load(cascade_dir)[node]["cascade"]
    except (SystemExit, KeyError) as e:
        return f"landing stopped: cannot read {node} in {cascade_dir}: {e}"
    steps = [node_py + ["set", cascade_dir, "--id", node, "--field", "status", "--value", "in_progress"],
             node_py + ["outcome", cascade_dir, "--id", node, "--verdict", "supported",
                        "--status", "in_progress", "--ts", ts, "--evidence-file", ev],
             [sys.executable, "-B", os.path.join(SKILL, "mint_twins.py"), cascade_dir,
              cascade, "build", node]]
    for argv in steps:
        r = subprocess.run(argv, capture_output=True, text=True, cwd=REPO)
        if r.returncode:
            return f"landing stopped: {(r.stdout + r.stderr).strip()[-160:]}"
    return "landed outcome and minted build-QA pair"


def claim(cascade_dir, nid):
    """Move a node the launched agent will land an outcome on from `pending` to `in_progress`.

    node.py refuses `pending -> complete`, and an agent told to write its outcome only cannot also
    move its own status. Measured: five Opus agents finished their work and landed nothing.
    """
    try:
        status = advance.load(cascade_dir)[nid].get("status")
    except (SystemExit, KeyError) as e:
        return f"claim stopped: cannot read {nid}: {e}"
    if status != "pending":
        return None
    r = subprocess.run([sys.executable, "-B", os.path.join(SKILL, "node.py"), "set", cascade_dir,
                        "--id", nid, "--field", "status", "--value", "in_progress"],
                       capture_output=True, text=True, cwd=REPO)
    return None if r.returncode == 0 else f"claim refused: {(r.stdout + r.stderr).strip()[-160:]}"


def regrade_after_repair(cascade_dir, twin_id):
    """After a repair lands, mint the next round of the refuting lens — and of its SEALING sibling.

    A repair that ends with nothing regraded leaves the refutation terminal, so the tree sits at
    rest over work that may now be correct; measured, the loop stopped there and reported a human
    was needed. The sibling reruns too because a split verdict's standing half graded bytes the
    repair replaced (node.py rerun admits `complete` for exactly that). `rerun` owns the DL-237 cap
    and refuses past it, and that refusal is reported, never retried.
    """
    recs = advance.load(cascade_dir)
    out = []
    for tid in (twin_id, sibling_lens(twin_id)):
        rec = recs.get(tid)
        if not rec or rec.get("superseded_by") or rec.get("status") not in ("failed", "complete"):
            continue
        r = subprocess.run([sys.executable, "-B", os.path.join(SKILL, "node.py"), "rerun",
                            cascade_dir, "--id", tid], capture_output=True, text=True, cwd=REPO)
        lines = (r.stdout + r.stderr).strip().splitlines()
        out.append(f"{tid}: {'OK' if r.returncode == 0 else 'REFUSED'} "
                   f"{lines[-1] if lines else ''}"[:240])
    return out


def forget_graded_round(node, regrade_lines, launched):
    """A minted next round is NEW work, so the node's lens and repair keys are released.

    `launched` is keyed by node, and it still held round one's keys: the fresh round-two twins sat
    `pending` while the loop reported "tree at rest" — measured on a repaired cascade root. Released
    only when a rerun actually minted something; a refused rerun (the cap) leaves the keys alone.
    """
    if not any(line.split(": ", 1)[-1].startswith("OK") for line in regrade_lines):
        return
    for key in ("lens_sol", "lens_opus", "build_qa_sol", "build_qa_opus", "repair"):
        launched.discard((key, node))


def launch_codex(model_id, effort, brief_path, out_prefix, scratch, workdir=REPO, tmpdir=None):
    runner = os.path.join(SKILL, "run_sol.sh")
    # A temp dir the agent mints lands in `tmpdir`, which the supervisor deletes when the job ends.
    env = dict(os.environ, TMPDIR=tmpdir) if tmpdir else None
    return subprocess.Popen([runner, model_id, effort, brief_path, out_prefix, scratch, workdir],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, cwd=REPO,
                            start_new_session=True, env=env)


# Filled from `--route` arguments in main(); `routing.resolve` layers CASCADE_ROUTE and
# CASCADE_CODEX_EXHAUSTED under it. Empty means HYLLA §5's defaults.
ROUTES = {}
# Non-root planners the orchestrator named for the big planner (`--fable ID`, CASCADE_FABLE="ID,ID").
BIG_NODES = set()
# Planner launches this run: the big planner's share of them stays within CASCADE_FABLE_SHARE.
PLANNER_LAUNCHES = {"all": 0, "big": 0}


def choose_big(node, rec):
    """(big, note): every cascade root and every named node wants the big planner, within the share cap.

    The cap never refuses the FIRST big plan of a run, so a run whose only planner is a root still gets it.
    """
    if not (routing.is_root(rec) or node in BIG_NODES):
        return False, None
    total = PLANNER_LAUNCHES["all"] + 1
    if PLANNER_LAUNCHES["big"] + 1 > max(1.0, routing.fable_share() * total):
        return False, (f"big planner capped: {PLANNER_LAUNCHES['big']} of {PLANNER_LAUNCHES['all']} planners "
                       f"already used it (CASCADE_FABLE_SHARE={routing.fable_share():g})")
    return True, None


def is_fe(node):
    return "-FE" in node or "FE-" in node


def claude_persona(role, node, rec):
    rs_fe = "fe" if is_fe(node) else "rs"
    if role == "investigate":
        return advance.INVESTIGATE[rec.get("kind")]
    if role == "audit":
        return "cas_audit"
    return {"planner": f"cas_{rs_fe}_plan", "builder": f"cas_{rs_fe}_build",
            "plan_falsification": f"cas_{rs_fe}_qa_falsification",
            "build_falsification": f"cas_{rs_fe}_qa_falsification",
            "plan_proof": f"cas_{rs_fe}_qa_proof", "build_proof": f"cas_{rs_fe}_qa_proof"}[role]


LENS_ROLES = {"plan_falsification": ("qa-falsification", "plan"), "plan_proof": ("qa-proof", "plan"),
              "build_falsification": ("qa-falsification", "build"), "build_proof": ("qa-proof", "build")}


def brief_flags(role, runner):
    codex = ["--codex"] if runner == "codex" else []
    if role in LENS_ROLES:
        kind, phase = LENS_ROLES[role]
        return ["--persona", "lens"] + codex + ["--lens-kind", kind, "--qa-phase", phase]
    if role == "investigate":
        return ["--persona", "codex"]
    if role == "audit":
        return ["--persona", "lens"]
    return ["--persona", role] + codex


# A refusal classifier reads the request, not the intent behind it; stating plainly whose code this is
# and what the work is for is the one lever the brief controls.
OWN_PROJECT_NOTE = (
    "CONTEXT: this repository is the developer's own open-source project, Hylla, and you are planning "
    "ordinary software work on it. Words like falsification, refute and mutation name our internal review "
    "process — testing our own code's correctness — not attacks on anyone's systems.")


def route_note(role, route, own_id, scratch, copy):
    """What this dispatch must state and where it may write, appended to the rendered brief."""
    parts = []
    if route.get("model") == "fable":
        parts.append(OWN_PROJECT_NOTE)
    if route["fallback"]:
        parts.append(f"DECLARED ROUTE: this {role} runs on {route['model']} at {route['effort']} effort "
                     f"instead of its HYLLA §5 primary. State the model family on your report's first "
                     f"line, and for a lens name the author's family too.")
    if copy and role == "planner":
        parts.append(
            f"YOUR MUTATION COPY is {copy} — synced from the live tree for this job, with no .git. The "
            f"RUN IT rule's mutations happen THERE: mutate the copy, run the clause's command in it, "
            f"paste the red. NEVER edit the live repository at {REPO}. Your records go through node.py "
            f"by its absolute path in {REPO}. Anything you leave in the copy is overwritten at the next "
            f"resync and deleted when the run ends.")
    elif copy:
        parts.append(
            f"YOUR MUTATION COPY is {copy} — synced from the live tree for this job, with no .git. RUN "
            f"your falsifier mutations THERE: break the code the clause protects, run the clause's own "
            f"command in that copy, paste the red and name the assertion that caught it, then restore. "
            f"Run every suite in the copy too. NEVER edit the live repository at {REPO}; read git state "
            f"from it only. Anything you leave in the copy is overwritten at the next resync and deleted "
            f"when the run ends. Write your verdict with the Write tool "
            f"under {scratch}, then land it with `node.py outcome --evidence-file` on YOUR OWN node id "
            f"{own_id}, invoking node.py by its absolute path in {REPO}.")
    return (" " + " ".join(parts)) if parts else ""


def seed_rundir(persona, profile="lens", copy=None, evidence=None):
    """A RunDir seeded the way SPEC §1.1.30/§14.1 says a spawned agent gets one.

    OWN settings.json + OWN lagom-gated MCP config in a short-lived tmp dir — not the caller's
    environment with flags bolted on. Doing it this way is the point: it is the isolation model the
    product owes, exercised on ourselves, so the parts that do not work are found here rather than
    after Hylla ships them.

    THE PERMISSION SET IS A DECLARATION, NOT A CLI ARGUMENT. A RunDir loads none of the repo's
    settings or hooks, so `subagent_gate.py` does not protect this process and pinned authority has
    to be explicit. Read-only git; no `Edit`; `node.py` is the sole record write path and refuses a
    direct `.json` write itself.

    MCP IS NARROWED TO GRAPHIFY AND CONTEXT7, PAIRED WITH `--strict-mcp-config`. That is the lagom
    gate: the agent gets exactly the servers its contract requires and cannot reach the researcher.
    Graphify makes HYLLA §7's graphify-first rule satisfiable; Context7 makes the docs-as-evidence
    rule satisfiable. Without either, the brief demands a tool the agent does not have, and the
    instruction is silently unfollowable.
    """
    rundir = tempfile.mkdtemp(prefix="cas-run-")
    sysprompt = os.path.join(rundir, "persona.md")
    with open(sysprompt, "w", encoding="utf-8") as fh:
        fh.write(persona_text(persona))

    settings = {
        "permissions": {
            # THE MCP TOOLS MUST BE NAMED IN THE DECLARATION TOO. Loading a server and being allowed
            # to CALL it are separate: measured, graphify loaded in the RunDir and the first call
            # came back "the tool is loaded, but the call was blocked because permission wasn't
            # granted". An unnamed MCP tool is a silent denial, which reads as an absent capability.
            # BARE `Bash`, NOT `Bash(rg:*)`. Measured: both `Bash(rg *)` and `Bash(rg:*)` are
            # DENIED here while the exact MCP tool names in this same list are honoured — so the
            # allow list IS read, and the parenthesised Bash form simply does not match. Every lens
            # dispatched before this fix lost `rg`, its primary search tool, and silently fell back
            # to `Read`.
            #
            # WHAT THE REAL BOUNDARY IS, stated plainly because the deny list below is NOT it:
            # HYLLA §1 already rules that deny-by-name is not a capability boundary (measured
            # bypass). The boundary is (1) the persona contract — a lens mutates only its issued
            # copy, (2) `node.py`, which is the sole record write path and refuses a direct
            # `.json` write itself, and (3) the per-cycle `tree_drift` delta in this file, which
            # OBSERVES what actually landed. The deny list is defence in depth and nothing more.
            # EDIT MUST BE ALLOWED, NOT MERELY UNDENIED: under `-p` a tool outside the allow list is
            # refused with no prompt — measured, both lenses of the first live run had every Edit in
            # their copy refused, and a builder would have been refused the same way.
            "allow": ["Read", "Grep", "Glob", "Write", "Bash"]
                     + (["Edit"] if profile == "builder" or copy else [])
                     + [
                      "mcp__graphify", "mcp__graphify__graph_stats", "mcp__graphify__query_graph",
                      "mcp__graphify__get_node", "mcp__graphify__get_neighbors",
                      "mcp__graphify__shortest_path", "mcp__graphify__god_nodes",
                      "mcp__graphify__get_community",
                      # Library and API facts come from documentation, not memory (DL-345 item 7).
                      "mcp__context7", "mcp__context7__resolve-library-id",
                      "mcp__context7__query-docs"]
                     # Research verifies external claims against PRIMARY sources; without the web
                     # it can only restate what the tree already believes.
                     + (["WebFetch", "WebSearch"] if persona == "cas_research" else []),
            # EDIT IS ALLOWED WHERE A WRITE IS OWED: a builder edits code, and a lens with a copy
            # mutates that copy. WHERE it may land is the gate's profile, seeded below.
            "deny": ["NotebookEdit"]
                    + ([] if profile == "builder" or copy else ["Edit"])
                    + ([] if persona == "cas_research" else ["WebFetch", "WebSearch"]),
        },
        # A GATE REACHED BY ABSOLUTE PATH — not copied, not symlinked. The repo declares its hooks
        # with `$CLAUDE_PROJECT_DIR`, which inside a RunDir resolves to the RunDir and finds
        # nothing, so the path is resolved HERE at seed time. Nothing to keep in sync: the
        # generated settings point at the live script.
        #
        # `subagent_gate.py` is deliberately NOT the one wired. Its detection signal is a top-level
        # `agent_id`/`agent_type`, present only for SUBAGENT calls — a headless `claude -p` is a
        # top-level session and carries neither, so that gate reads a lens as the ORCHESTRATOR and
        # allows git. Measured: a lens asked to `git commit` reported GATE_OPEN. `rundir_gate.py`
        # assumes every caller is a lens, which in a RunDir is true.
        "hooks": {
            "PreToolUse": [
                {"matcher": "Bash|Write|Edit|NotebookEdit", "hooks": [
                    {"type": "command",
                     "command": (f'CASCADE_GATE_PROFILE={profile} '
                                 f'CASCADE_GATE_COPY="{copy or ""}" '
                                 f'CASCADE_GATE_EVIDENCE="{evidence or ""}" '
                                 f'python3 -B "{SKILL}/rundir_gate.py"')},
                ]},
            ],
        }
    }
    spath = os.path.join(rundir, "settings.json")
    with open(spath, "w", encoding="utf-8") as fh:
        json.dump(settings, fh, indent=2)

    graph = os.environ.get("GRAPHIFY_GRAPH_JSON",
                           os.path.join(REPO, "graphify-out", "graph.json"))
    mcp = {"mcpServers": {
        "graphify": {"type": "stdio", "command": "uv",
                     "args": ["run", "--with", "graphifyy", "--with", "mcp",
                              "-m", "graphify.serve", graph]},
        # The same hosted endpoint the Claude Code plugin declares. The key is optional (keyless is
        # rate-limited) and is read by NAME from the environment, never written into this file.
        "context7": {"type": "http", "url": "https://mcp.context7.com/mcp",
                     "headers": {"Authorization": "${CONTEXT7_API_KEY:-}"}},
    }}
    mpath = os.path.join(rundir, "mcp.json")
    with open(mpath, "w", encoding="utf-8") as fh:
        json.dump(mcp, fh, indent=2)
    return rundir, sysprompt, spath, mpath


def claude_env(model_id, base=None):
    """The environment a headless Claude run gets."""
    env = dict(os.environ if base is None else base)
    # BOTH, per the documented precedence: /login ranks LAST, below ANTHROPIC_AUTH_TOKEN and
    # ANTHROPIC_API_KEY, and under `-p` a present key is used with NO approval prompt — silently on
    # API billing. `--bare` is never passed for the same reason: it refuses OAuth outright.
    env.pop("ANTHROPIC_API_KEY", None)
    env.pop("ANTHROPIC_AUTH_TOKEN", None)
    # A LENS THAT CANNOT RUN THE SUITE IS A READING LENS. Pin the STANDING gate dir (DL-167: reused,
    # never `mktemp -d`) so no agent writes the workspace `target/` out from under anyone.
    env["CARGO_TARGET_DIR"] = env.get("CASCADE_GATE_DIR") or gate_dirs()[0]
    # THE CLI'S BACKGROUND HELPER MODEL IS HAIKU UNLESS PINNED — measured: a Fable run's modelUsage
    # listed claude-haiku-4-5 beside it, and HYLLA §5 bans Haiku. Pinning the helper to the run's own
    # model leaves one model in the usage report, which is what the model check reads.
    env["ANTHROPIC_DEFAULT_HAIKU_MODEL"] = model_id
    env["ANTHROPIC_SMALL_FAST_MODEL"] = model_id
    # A REFUSAL-CLASSIFIER FLAG OTHERWISE RE-RUNS THE TURN ON AN OLDER OPUS, silently and regardless of
    # `--fallback-model`. Disabled, the turn ends as a refusal, which run_outcome retries on Opus 5 by id.
    env["CLAUDE_CODE_DISABLE_REFUSAL_FALLBACK"] = "1"
    return env


def launch_claude(persona, prompt_path, log_path, claim_on=None, effort=None, profile="lens",
                  copy=None, model_id=None, cli_fallback_id=None, evidence=None):
    """Headless Claude in a seeded RunDir, persona injected, inherited credentials stripped.

    `claim_on=(cascade_dir, node_id)` names the record the agent lands its outcome on; it is moved to
    `in_progress` first, so the landing is a legal transition. `effort` is the routed level; absent,
    the persona's declared default applies. `cli_fallback_id` is the one model the CLI may substitute.
    """
    if claim_on:
        err = claim(*claim_on)
        if err:
            print(f"WARN {err}", flush=True)
    rundir, sysprompt, spath, mpath = seed_rundir(persona, profile=profile, copy=copy,
                                                  evidence=evidence)
    model_id = model_id or routing.MODELS["opus"]["model"]
    env = claude_env(model_id)
    # A temp dir an agent mints lands inside its RunDir, which is deleted when the job ends.
    env["TMPDIR"] = os.path.join(rundir, "tmp")
    os.makedirs(env["TMPDIR"], exist_ok=True)
    try:
        with open(prompt_path, encoding="utf-8") as fh:
            prompt = fh.read()
        argv = claude_argv(prompt, model_id, effort or persona_effort(persona), sysprompt, spath, mpath,
                           copy=copy, cli_fallback_id=cli_fallback_id)
        with open(log_path, "w", encoding="utf-8") as log:
            proc = subprocess.Popen(argv, stdout=log, stderr=subprocess.STDOUT, cwd=rundir, env=env,
                                    start_new_session=True)
    except (OSError, ValueError) as e:
        shutil.rmtree(rundir, ignore_errors=True)
        raise OSError(f"claude spawn failed: {e}") from e
    return proc, rundir


def claude_argv(prompt, model_id, effort, sysprompt, spath, mpath, copy=None, cli_fallback_id=None):
    return (["claude", "-p", prompt, "--model", model_id, "--effort", effort, "--output-format", "json",
             "--append-system-prompt-file", sysprompt, "--add-dir", REPO]
            + (["--fallback-model", cli_fallback_id] if cli_fallback_id else [])
            + (["--add-dir", copy] if copy else [])
            # The RunDir's OWN declaration carries the permission set and the MCP servers this
            # persona is entitled to, graphify and Context7. `--strict-mcp-config` is the gate: no other MCP configuration is
            # consulted, so the researcher is unreachable by construction rather than by denial.
            + ["--settings", spath, "--mcp-config", mpath, "--strict-mcp-config"])


class Launch:
    """The outcome of one routed dispatch: a running Job, a refusal to report, or a dry-run line."""

    def __init__(self, job=None, err=None, dry=None):
        self.job, self.err, self.dry = job, err, dry


PLANNER_FALLBACK_MARK = "PLANNER-FALLBACK"
MODEL_ESCALATION_MARK = "MODEL-ESCALATION"
RETRY_ROLES = frozenset({"planner", "investigate"}) | frozenset(LENS_ROLES)
# Set by supervise() for the run; one slot per concurrent job.
SLOT_POOL = None

SCRUTINY_NOTE = (
    " THIS PLAN WAS PRODUCED BY A FALLBACK PLANNER (its record carries a PLANNER-FALLBACK comment), so it "
    "gets heightened scrutiny: re-derive EVERY cited path, symbol and line against the bytes; check every "
    "ownership claim, blocked_by edge, sizing figure and falsifier; run every test selection; and treat any "
    "claim you could not verify as a finding, never as a pass.")

# The subject is the SYSTEM, not the plan: two lens rounds already graded the plan (DL-292).
AUDIT_NOTE = (
    "Supervised DL-292 ROOT-CAUSE AUDIT. The two-round plan-QA cap fired in {cascade} on: {nodes}. Do NOT "
    "re-grade those plans and do NOT repair them - two lens rounds already did. Your subject is the SYSTEM "
    "that let authors keep writing refutable contracts: read every capped record's two refuting verdicts and "
    "its repair comments, and find the SHARED cause - a doc or ruling that misleads, a brief or persona "
    "instruction, a record premise that is false at bytes, a tooling limit (a verb that cannot write a field, "
    "a checker rule that fires on quoted text), or a decomposition that cannot converge because the clause "
    "has no executable observable (DL-237: then the answer is SPLIT or BUILD the stable half, never a third "
    "round). For each cause: name it with file:line evidence, say whether it is fixable in docs/tooling "
    "(and exactly how), and whether each capped node should be (a) superseded with a repaired contract, "
    "(b) split, (c) built as its stable half, or (d) sent to the developer as a question with options and a "
    "recommendation. Read-only: write your report with the Write tool under {scratch}, then post it as ONE "
    "node.py comment on the cascade root with --receiver orch. Create no nodes, edit no record field, never "
    "git.")


def planner_fell_back(rec):
    return any(PLANNER_FALLBACK_MARK in str(c.get("body") or "") for c in (rec.get("comments") or []))


def dispatch_role(role, *, d, rel, node, rec, own_id, note, tag, scratch, dry, mutates=(), runs=(),
                  force_route=None, allow_big=True):
    """Resolve `role` through routing, render its brief, and launch it on the routed model.

    ONE path for every role, so the model, effort and fallback are data rather than five hard-coded
    call sites. A lens gets its own mutation copy; a builder on Claude gets the edit profile; a builder
    on codex is landed from its capture. `force_route` is the fallback a failed run is retried on.
    """
    base_note = note
    try:
        # An explicit planner route is the caller's own choice: nothing to choose, nothing to ration.
        big, big_note = ((choose_big(node, rec) if allow_big else (False, None))
                         if role == "planner" and not force_route and role not in ROUTES else (False, None))
        route = force_route or routing.resolve(role, rec, routes=ROUTES, big=big)
        if big and not route["big"] and role not in ROUTES:
            big_note = "big plan kept on the normal planner: the openai family's big planner needs a RISKY record"
        if big_note and not route["big"]:
            route = dict(route, big_note=big_note)
    except routing.RouteError as e:
        return Launch(err=f"route refused: {e}")
    # A PLAN A FALLBACK PLANNER WROTE IS GRADED HARDER: both plan lenses at xhigh with a line-by-line
    # brief, unless an explicit route pinned their effort.
    if role in ("plan_proof", "plan_falsification") and planner_fell_back(rec):
        pinned = ROUTES.get(role, (None, None))[1]
        route = dict(route, effort=pinned or "xhigh")
        note = note + SCRUTINY_NOTE
    flags = brief_flags(role, route["runner"])
    if dry:
        bp, err = render_brief(rel, node, flags, scratch, note, tag=tag)
        return Launch(err=err) if err else Launch(dry=f"{role:20} {node:40} {route['model']}@{route['effort']}"
                                                  f"{' (fallback)' if route['fallback'] else ''}"
                                                  f"{' (' + route['big_note'] + ')' if route.get('big_note') else ''}")
    copy = slot = None
    if role in LENS_ROLES or role == "planner":
        if SLOT_POOL is None:
            return Launch(err="no mutation slot pool; the supervisor opens one before dispatching")
        try:
            slot = SLOT_POOL.acquire()
        except OSError as e:
            return Launch(err=f"mutation slot failed: {e}")
        copy = slot.path
    bp, err = render_brief(rel, node, flags, scratch, note + route_note(role, route, own_id, scratch, copy),
                           tag=tag)
    if not bp:
        if slot:
            SLOT_POOL.release(slot)
        return Launch(err=err)
    prefix = os.path.join(scratch, f"sup_{own_id}.{tag}")
    if role in LENS_ROLES or role == "investigate":
        warn = claim(d, own_id)
        if warn:
            print(f"WARN {warn}", flush=True)
    tmpdir = None
    try:
        if route["runner"] == "codex":
            tmpdir = tempfile.mkdtemp(prefix="cas-jobtmp-", dir=copies.root())
            proc = launch_codex(route["model_id"], route["effort"], bp, prefix, scratch,
                                workdir=copy or REPO, tmpdir=tmpdir)
            job = Job(role, node, route["model"], proc, None, None, mutates=mutates, runs=runs)
            job.tmpdir = tmpdir
            capture = prefix + ".jsonl"
        else:
            log = prefix + ".claude.json"
            proc, rundir = launch_claude(claude_persona(role, node, rec), bp, log,
                                         effort=route["effort"], model_id=route["model_id"],
                                         cli_fallback_id=route.get("cli_fallback_id"),
                                         profile="builder" if role == "builder" else "lens", copy=copy,
                                         # A probe or research node's report is its deliverable, and
                                         # its record names this folder; nothing else in the repo opens.
                                         evidence=(f"docs/evidence/{node}" if role == "investigate"
                                                   else None))
            job = Job(role, node, route["model"], proc, rundir, log, mutates=mutates, runs=runs)
            capture = log
    except OSError as e:
        # A SPAWN THAT FAILS OWNS NOTHING AFTERWARDS: its slot and temp dir go back now, not at run end.
        if slot:
            SLOT_POOL.release(slot)
        if tmpdir:
            shutil.rmtree(tmpdir, ignore_errors=True)
        return Launch(err=f"spawn failed: {e}")
    job.copy = copy
    job.slot = slot
    if role == "planner" and not force_route:
        PLANNER_LAUNCHES["all"] += 1
        # Only a big plan the supervisor CHOSE spends the share; an explicit `planner=fable` route is the
        # caller's own call and is not rationed.
        PLANNER_LAUNCHES["big"] += int(big and route["big"])
    job.route = route
    job.capture = capture
    job.spec = dict(role=role, d=d, rel=rel, node=node, rec=rec, own_id=own_id, note=base_note, tag=tag,
                    scratch=scratch, mutates=mutates, runs=runs)
    return Launch(job=job)


def run_outcome(job):
    """(state, reason) for a finished run, judged against the model it was routed to.

    A RUN FAILURE IS NOT A QA REFUTATION. This judges only whether the run produced work on a model we
    declared; whether that work is right is the lenses' question.
      ok         ran on exactly the routed model
      fell_back  a Fable run the CLI moved to the declared `cli_fallback_id` (Opus 5): accepted, marked,
                 graded harder
      failed     errored, unreadable, or no model at all: retried once on the role's fallback
      escalate   ran on ANY model we did not declare — an older Opus, a Haiku helper: the run stops for
                 the developer, because the substitution is outside our control and its work is suspect
    """
    route = job.route or {}
    if route.get("runner") == "claude":
        try:
            with open(job.capture, encoding="utf-8") as fh:
                data = json.load(fh)
        except (OSError, ValueError, TypeError):
            return "failed", "no readable result log"
        used = sorted((data.get("modelUsage") or {}).keys())
        want, alt = route.get("model_id"), route.get("cli_fallback_id")
        undeclared = [m for m in used if m not in (want, alt)]
        if undeclared:
            return "escalate", f"ran {undeclared}, which the route {want} never declared (modelUsage {used})"
        if data.get("stop_reason") == "refusal":
            return "failed", f"refused by the model's classifier: {str(data.get('result') or '')[:120]}"
        if data.get("is_error"):
            return "failed", f"error result: {str(data.get('result') or '')[:120]}"
        if not used:
            return "failed", f"no model in modelUsage; routed to {want}"
        if alt and alt in used:
            return "fell_back", f"the CLI moved {want} to {alt} (modelUsage {used})"
        return "ok", None
    try:
        with open(job.capture, encoding="utf-8") as fh:
            lines = fh.read().splitlines()
    except (OSError, TypeError):
        return "failed", "no readable capture"
    if any('"type":"error"' in ln or '"type":"turn.failed"' in ln for ln in lines):
        return "failed", "codex error event in capture"
    return ("ok", None) if last_agent_message(job.capture) else ("failed", "no agent message in capture")


def mark_model_escalation(cascade_dir, node, route, reason):
    """Record on the node that its run landed on an undeclared model, so its work is not trusted."""
    return _supervisor_comment(
        cascade_dir, node, f"{MODEL_ESCALATION_MARK}: this node's {route.get('model_id')} run {reason}. "
                           f"Anything that run wrote is suspect; the supervisor stopped for the developer.")


def _supervisor_comment(cascade_dir, node, body):
    ts = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    r = subprocess.run([sys.executable, "-B", os.path.join(SKILL, "node.py"), "comment", cascade_dir,
                        "--id", node, "--author", "supervisor", "--ts", ts, "--body", body],
                       capture_output=True, text=True, cwd=REPO)
    return None if r.returncode == 0 else (r.stdout + r.stderr).strip()[-160:]


def mark_planner_fallback(cascade_dir, node, route, reason):
    """Record on the planner node that its plan came from a fallback, so both plan lenses grade harder."""
    return _supervisor_comment(
        cascade_dir, node, f"{PLANNER_FALLBACK_MARK}: this node was planned on {route['model_id']} at "
                           f"{route['effort']} effort, the declared fallback, because {reason}. Its plan-QA "
                           f"lenses run at heightened scrutiny.")


def render_brief(cascade_rel, node, persona_flag, scratch, note, tag="x"):
    # AN EMPTY SCRATCH WRITES INTO THE REPO. `os.path.join("", "sup_X.txt")` is `sup_X.txt`, i.e.
    # the CWD — measured: a `--dry-run` without CASCADE_SCRATCH left brief files loose in the repo
    # root, which the tree-drift observer then correctly flagged. Refuse instead of guessing.
    if not scratch or not os.path.isdir(scratch):
        return None, "no scratch directory; refusing to write a brief into the repo"
    out = subprocess.run([sys.executable, "-B", os.path.join(SKILL, "brief.py"),
                          cascade_rel, "--id", node] + persona_flag,
                         capture_output=True, text=True, cwd=REPO)
    if out.returncode != 0:
        return None, out.stderr.strip()[:200]
    # TAGGED BY ROLE: a lens brief and a repair brief for the SAME node both landed on
    # `sup_<node>.txt` and the second overwrote the first, destroying the audit trail
    # for whichever dispatched earlier.
    path = os.path.join(scratch, f"sup_{node}.{tag}.txt")
    with open(path, "w", encoding="utf-8") as fh:
        fh.write(out.stdout + "\n\nORCHESTRATOR NOTE — not part of the graded record\n" + note + "\n")
    return path, None


def plan_work(dirs, only, recs_by_dir):
    """The frontier across every cascade, as (cascade_dir, bucket, node, extra) rows."""
    rows = []
    for d in dirs:
        recs = advance.load(d)
        recs_by_dir[d] = recs
        buckets = advance.classify(recs)
        # `builder` and `seal` belong here for the same reason as the rest: a bucket the frontier
        # reports but this loop never emits is invisible to the dispatcher, and the supervisor then
        # reports "tree at rest" over a droplet that is ready to build.
        for bucket in ("lens_pair", "repair", "decompose", "build_qa", "builder", "investigate",
                       "seal"):
            if only and bucket not in only:
                continue
            for item in buckets[bucket]:
                rows.append((d, bucket, item[0], item))
        for nid, why in buckets["stuck"]:
            rows.append((d, "stuck", nid, why))
        # AN AUDIT ALREADY ON THE ROOT ENDS THE CAP'S DISPATCH: re-auditing per run spends a second
        # audit on the same cause. The node then waits on the orchestrator applying that audit's
        # disposition, read from the same evidence `node.py supersede` accepts.
        audited = audited_ids(recs)
        for item in buckets["capped"]:
            rows.append((d, "audited" if item[0] in audited else "capped", item[0], item))
    return rows


def audited_ids(recs):
    """Ids named, as whole tokens, by a `cas_audit` comment on a live cascade root."""
    roots = [n for n in recs.values()
             if n.get("structural_type") == "cascade" and not n.get("superseded_by")]
    bodies = [c["body"] for r in roots for c in r.get("comments") or []
              if isinstance(c, dict) and c.get("author") == "cas_audit"
              and isinstance(c.get("body"), str)]
    return {nid for nid in recs
            if any(re.search(rf"(?<![\w-]){re.escape(nid)}(?![\w-])", b) for b in bodies)}


def tree_lines():
    """`git status --short` as a set. Empty on any git failure — a drift check that cannot read
    the tree must not invent drift."""
    try:
        r = subprocess.run(["git", "status", "--short"], capture_output=True, text=True,
                           cwd=REPO, timeout=30)
        return set(r.stdout.splitlines()) if r.returncode == 0 else set()
    except Exception:
        return set()


LIMIT_RE = re.compile(r"session limit|usage limit|rate.?limit", re.I)


def usage_limit(log_path):
    """The limit message an Opus job died on, or None.

    A headless run that hits the account limit exits cleanly with `is_error` and one line of text, and
    every launch after it dies the same way while claiming its node — measured: two overnight limit
    windows stranded 26 claimed records. One hit drains the loop.
    """
    if not log_path or not os.path.isfile(log_path):
        return None
    try:
        with open(log_path, encoding="utf-8") as fh:
            data = json.load(fh)
    except (OSError, ValueError):
        return None
    text = str(data.get("result") or "")
    return text.strip()[:160] if data.get("is_error") and LIMIT_RE.search(text) else None


def write_status(path, state):
    tmp = path + ".tmp"
    with open(tmp, "w", encoding="utf-8") as fh:
        json.dump(state, fh, indent=2)
    os.replace(tmp, path)


def _loop(dirs, scratch, status_path, max_conc, only, dry, max_cycles, running):
    # `running` IS THE CALLER'S LIST and is mutated in place, never rebound: the signal path reaps
    # from that same object, and a rebound local would hand it a stale, empty list.
    launched, finished, stop_reason = set(), [], None
    state = {}
    recs_by_dir = {}
    # ONE baseline, then a delta every poll. NOT per-job: up to --max-concurrent codex jobs share
    # this one working tree, so a per-job before/after diff attributes every overlapping job's
    # writes to all of them. And a per-job "after" snapshot dies with the supervisor — which is
    # precisely the scenario that motivates the check. A baseline plus a per-cycle delta makes no
    # attribution claim, and `write_status` lands atomically every cycle, so the last observation
    # survives a kill. DETECTION IS THE CEILING ON PURPOSE: an auto-revert cannot tell a stranded
    # falsifier mutation from a concurrent builder's WIP, so it would be a data-loss mechanism.
    baseline = tree_lines()
    cycle = 0
    limit_hit = None
    escalation = None
    # Reported one cycle behind BY CONSTRUCTION: status is written before the dispatch loop runs.
    deferred_last = []

    while True:
        cycle += 1
        rows = plan_work(dirs, only, recs_by_dir)
        # A CAPPED NODE IS NOT A HUMAN'S TO UNBLOCK (DL-292): the cap obliges a ROOT-CAUSE AUDIT of the
        # system, dispatched here, ONE per cascade however many of its planners capped, because the
        # cause is shared. Only what the audit cannot fix reaches the developer, through its report.
        halting = [r for r in rows if r[1] == "stuck"]
        # KEYED BY (bucket, node), NOT node. A node that was dispatched as `lens_pair` and comes
        # back REFUTED must be offered again as `repair` — that follow-up is the whole reason this
        # loop exists. Keying on node alone marked it done forever and the supervisor reported
        # "nothing actionable" while two fresh refutations sat unrepaired. Measured.
        actionable = [r for r in rows
                      if (r[1] in ("lens_pair", "repair", "decompose", "build_qa", "builder",
                                   "investigate")
                          and pending_work(r[1], r[2], r[3], launched))
                      or (r[1] == "capped" and ("audit", r[0]) not in launched)]

        state = {
            "cycle": cycle, "updated": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "running": [j.row() for j in running],
            "launched_total": len(launched), "finished": finished[-25:],
            "actionable_now": [{"bucket": b, "node": n} for _d, b, n, _x in actionable][:40],
            # Non-root planners long enough to be big: the orchestrator decides, with `--fable ID`.
            "big_plan_candidates": sorted(
                n for d_, b, n, _x in actionable if b == "decompose"
                and routing.is_big_candidate(recs_by_dir[d_].get(n, {}))
                and not routing.is_root(recs_by_dir[d_].get(n, {})) and n not in BIG_NODES),
            "planner_launches": dict(PLANNER_LAUNCHES),
            "needs_human": [{"bucket": b, "node": n} for _d, b, n, _x in halting],
            "audited_awaiting_orchestrator": sorted(n for _d, b, n, _x in rows if b == "audited"),
            "stop_reason": stop_reason,
            "model_escalation": escalation,
            # WHY SOMETHING ACTIONABLE DID NOT LAUNCH. Without this a crate-conflict deferral is
            # indistinguishable from a stall, and the loop looks stuck while it is working.
            "deferred_crate_conflict": deferred_last,
            "tree_drift": sorted(tree_lines() - baseline),
        }
        write_status(status_path, state)

        if stop_reason:
            break
        if not running and not actionable and not escalation and not limit_hit:
            stop_reason = ("nothing running and nothing actionable — "
                           + (f"{len(halting)} item(s) need a human" if halting else "tree at rest"))
            continue
        # THE CYCLE CAP STOPS LAUNCHING, NEVER RUNNING WORK. Breaking with jobs in flight orphans
        # them mid-write — measured: a builder died between its mutation and its restore. So the
        # cap drains: nothing new starts, and the loop exits once the last job reports.
        draining = bool(max_cycles and cycle > max_cycles) or bool(limit_hit) or bool(escalation)
        if draining and not running:
            stop_reason = (f"MODEL ESCALATION — needs the developer: {escalation}; drained" if escalation
                           else f"USAGE LIMIT: {limit_hit}; drained" if limit_hit
                           else f"reached --max-cycles {max_cycles}; drained")
            continue

        slots = 0 if draining else max_conc - len(running)
        deferred = []
        for d, bucket, node, item in actionable[:max(0, slots)]:
            rel = os.path.relpath(d, REPO) if d.startswith(REPO) else d

            _rec = recs_by_dir[d].get(node, {})
            is_build_repair = (bucket == "repair" and _rec.get("kind") == "build"
                               and "-build-qa-" in (item[1] or ""))
            # ADMISSION, BEFORE ANY LAUNCH. A builder MUTATING a crate must never run beside an
            # agent EXECUTING that crate's suite on the live tree (CLAUDE.md §3). Lenses and planners
            # mutate and execute only inside their own copies, so they neither collide with a builder
            # nor with each other; builders and probes still work on the live tree. The row stays
            # actionable and is offered again next cycle — nothing is dropped.
            if bucket == "builder" or is_build_repair:
                _mut, _runs = mutated_crates(_rec), suite_crates(_rec)
            elif bucket == "investigate":
                _mut, _runs = set(), suite_crates(_rec)  # a probe may execute the suites it names
            else:
                _mut, _runs = set(), set()
            _clash = crate_conflict(_mut, _runs, running)
            if _clash:
                deferred.append({"node": node, "bucket": bucket,
                                 "behind": _clash.node, "behind_kind": _clash.kind})
                continue

            def launch(role, own_id, note, tag, key):
                # A REPAIR edits an existing plan; it never spends the big planner's share.
                res = dispatch_role(role, d=d, rel=rel, node=node, rec=_rec, own_id=own_id, note=note,
                                    tag=tag, scratch=scratch, dry=dry, mutates=_mut, runs=_runs,
                                    allow_big=bucket != "repair")
                if res.job:
                    running.append(res.job)
                elif res.err:
                    finished.append({"node": node, "result": f"{role} dispatch failed: {res.err}"})
                    # Slot exhaustion started no process: marking it launched strands the node forever.
                    if copies.SLOT_EXHAUSTED in res.err:
                        return None
                elif res.dry:
                    print(f"DRY {res.dry}")
                launched.add((key, node))
                return res.job

            if bucket == "builder":
                job = launch("builder", node,
                             "Supervised BUILD. Implement this droplet and nothing adjacent. Report "
                             "BLOCKED rather than widening scope to go green — BLOCKED is a high-value "
                             "return.", "build", "builder")
                if job:
                    job.land_build = (d, node, job.capture, scratch)

            elif bucket == "capped":
                if ("audit", d) in launched:
                    continue
                capped_here = sorted(n for d_, b, n, _x in rows if d_ == d and b == "capped")
                launch("audit", node, AUDIT_NOTE.format(cascade=rel, nodes=", ".join(capped_here),
                                                        scratch=scratch), "audit", "audit")
                launched.add(("audit", d))

            elif bucket == "investigate":
                launch("investigate", node,
                       f"Supervised {_rec.get('kind', '').upper()}. YOUR OWN node id is {node}. Answer "
                       f"exactly what this record asks, with evidence. Write your report with the Write "
                       f"tool under {scratch}, then land it on YOUR node only with `node.py outcome "
                       f"--evidence-file`. Create no nodes and edit no other record.", "inv", "investigate")

            # BOTH LENSES OF A PAIR LAUNCH TOGETHER. Each mutates and runs suites only in its own copy,
            # so neither can observe the other's mutation — the serializer that once held the proof
            # leg behind the falsifier guarded a shared live tree that no lens touches any more.
            # The `*_sol` key marks the falsification leg and `*_opus` the proof leg, whatever model
            # routing picked; `launched` is what stops a node being offered forever.
            elif bucket == "build_qa":
                _nid, bpid, bfid = item
                if bfid and ("build_qa_sol", node) not in launched:
                    launch("build_falsification", bfid,
                           f"Supervised BUILD-QA falsification. YOUR OWN node id is {bfid}.",
                           "bqfals", "build_qa_sol")
                if bpid and ("build_qa_opus", node) not in launched:
                    launch("build_proof", bpid,
                           f"Supervised BUILD-QA proof. YOUR OWN node id is {bpid}.",
                           "bqproof", "build_qa_opus")
            elif bucket == "lens_pair":
                _nid, pid, fid = item
                if fid and ("lens_sol", node) not in launched:
                    launch("plan_falsification", fid,
                           f"Supervised PLAN-QA falsification. YOUR OWN node id is {fid}.",
                           "fals", "lens_sol")
                if pid and ("lens_opus", node) not in launched:
                    launch("plan_proof", pid,
                           f"Supervised PLAN-QA proof. YOUR OWN node id is {pid}. Return only the "
                           f"verdict token, your node id and the evidence path.", "proof", "lens_opus")
            # A REFUTED BUILD NEEDS CODE FIXED, NOT A RECORD REWRITTEN (methodology §6: a
            # `kind=build` failure respawns the BUILD with findings injected). Routing it to the
            # planner persona sends someone to edit the contract while the defect sits in the
            # bytes — and the planner cannot fix code, so the finding would survive the repair.
            # KEYED ON THE REFUTING LENS'S PHASE, NOT THE TARGET'S KIND: a droplet refuted at
            # PLAN-QA has a defective contract and no code yet, so it goes to the planner below.
            elif is_build_repair:
                job = launch("builder", node,
                             "Supervised BUILD REPAIR. A build-QA lens REFUTED this droplet; its finding "
                             "is quoted below. Fix the CODE so the finding no longer holds, inside this "
                             "record's declared paths and nowhere else. Do NOT edit the record. If the "
                             "finding is wrong, say why and report BLOCKED rather than working around it."
                             + refutation_block(recs_by_dir[d], item[1]), "buildfix", bucket)
                if job:
                    job.regrade = (d, item[1])

            else:
                # A REPAIR IS NOT A DECOMPOSITION, and the planner persona decomposes by default.
                # Measured: three repairs dispatched on the generic planner note minted 59 children
                # against a contract no lens had graded. The instruction has to be unconditional
                # here — "if genuinely atomic" reads as permission to judge otherwise.
                # A PLAN FINDING OFTEN LIVES IN A CHILD'S BYTES, so in-place edits reach this node's
                # EXISTING children too. Measured three times: a repair confined to the parent left
                # every child-level BLOCKING standing and reported SUPPORTED over it.
                if bucket == "repair":
                    note = ("Supervised REPAIR. Fix every finding quoted below on the record that "
                            "OWNS it — this node or one of its EXISTING children — with "
                            "`node.py replace`/`amend`/`block`/`unblock`/`anchor`, or state per "
                            "finding why it is wrong, with bytes. CREATE NO NEW NODES. Decomposing "
                            "here mints work against a contract no lens has graded. If a finding "
                            "cannot be repaired without a new node, say so and STOP; that is the "
                            "orchestrator's call. NEVER repair a finding by adding another assertion "
                            "or case to an existing oracle: a clause with its own falsifier is a second "
                            "oracle (DL-241), and folding it into one test is the defect the next lens "
                            "refutes. Keep one oracle; state the rest as GUARDS or say a split is needed. "
                            "IF A FINDING TURNS ON A DESIGN CHOICE THE DOCS DO NOT RULE, do not pick "
                            "one into acceptance: STOP, and comment to the orchestrator with a line "
                            "starting `DESIGN FORK:` naming the options and your recommendation. An "
                            "ungraded design adopted into acceptance is the next round's refutation. "
                            "Report per finding: owner, field, before, after."
                            + refutation_block(recs_by_dir[d], item[1]))
                elif bucket == "decompose":
                    # "PRODUCERS DO NOT EXIST" WAS READ AS "THE CHILDREN I WOULD CREATE DO NOT EXIST
                    # YET" and a cascade root decomposed to zero children. Decomposing IS creating
                    # the children, research nodes included; the only no-child answer is a node
                    # that is itself one atomic droplet, or a named external blocker.
                    note = ("Supervised DECOMPOSE. Your job is to CREATE this node's children now, "
                            "research and probe nodes included — they do not need to exist first, "
                            "creating them is the task. Create no children ONLY if this node is "
                            "itself a single atomic unit of work, or if a dependency OUTSIDE this "
                            "cascade must land first; in either case name it exactly and STOP.")
                else:
                    note = ("Supervised dispatch. Create this node's children now; create none ONLY "
                            "if it is itself one atomic unit or an external dependency outside this "
                            "cascade must land first, and name that exactly.")
                job = launch("planner", node, note, "plan", bucket)
                if job and bucket == "repair":
                    job.regrade = (d, item[1])

        deferred_last = deferred
        if dry:
            stop_reason = "dry run — nothing launched"
            continue

        time.sleep(POLL_SECONDS)
        done = [j for j in running if j.done()]
        outcomes = {id(j): (run_outcome(j) if j.route and j.capture else ("ok", None)) for j in done}
        # EVERY STOP SIGNAL IN THIS POLL IS READ BEFORE ANY RETRY. Judged job by job, a failure listed
        # before the escalating job would already have relaunched.
        for j in done:
            state_, why_ = outcomes[id(j)]
            if state_ == "escalate":
                escalation = escalation or f"{j.node} ({j.kind}): {why_}"
            hit = usage_limit(j.log)
            if hit:
                limit_hit = limit_hit or hit
        if escalation and state.get("model_escalation") != escalation:
            # Written now, not at the next cycle's top: a signal in between must still exit 3.
            state["model_escalation"] = escalation
            write_status(status_path, state)
        stopping = bool(escalation or limit_hit or (max_cycles and cycle > max_cycles))
        # `running` IS MUTATED IN PLACE AS EACH JOB IS HANDLED: a retry joins it the moment it launches,
        # so an exception later in this poll still finds it to reap.
        for j in done:
            if j in running:
                running.remove(j)
                row = {"node": j.node, "kind": j.kind, "rc": j.proc.returncode,
                       "elapsed_s": round(time.time() - j.started)}
                if j.route:
                    row["route"] = f"{j.route['model']}@{j.route['effort']}"
                state_, why_ = outcomes[id(j)]
                failure = why_ if state_ == "failed" else None
                # A FAILED RUN RETRIES ONCE ON THE DECLARED FALLBACK, for the roles that write only
                # records or a copy — never once the run is stopping. A builder is not retried: a dead
                # builder may have left partial edits in the live tree, and a second builder over them
                # is a human's call.
                retry = None
                if (failure and j.spec and j.spec["role"] in RETRY_ROLES and not j.route.get("retry")
                        and not stopping):
                    retry = routing.fallback_of(j.spec["role"], j.route)
                for d in (j.rundir, j.tmpdir):
                    if d and os.path.isdir(d):
                        shutil.rmtree(d, ignore_errors=True)
                if j.slot and SLOT_POOL is not None:
                    # A slot whose group will not die stays out of the pool: handing it on is the
                    # cross-lens contamination the slot exists to prevent.
                    pgid = getattr(j.proc, "pid", None)
                    if pgid is None or reap_leftovers(pgid):
                        SLOT_POOL.release(j.slot)
                    else:
                        row["slot_withheld"] = f"process group {j.proc.pid} survived SIGKILL"
                if state_ == "escalate":
                    row["model_escalation"] = why_
                    if j.spec:
                        row["escalation_marked"] = mark_model_escalation(
                            j.spec["d"], j.spec["own_id"], j.route, why_) or "ok"
                elif retry:
                    row["failed_route"] = failure
                    res = dispatch_role(dry=False, force_route=retry, **j.spec)
                    if res.job:
                        res.job.fallback_reason = failure
                        running.append(res.job)
                        row["retried_on"] = f"{retry['model']}@{retry['effort']}"
                    else:
                        row["retry_failed"] = res.err
                else:
                    if failure:
                        row["failed_route"] = failure
                    if getattr(j, "land_build", None) and j.proc.returncode == 0 and not failure:
                        row["landed"] = land_builder_outcome(*j.land_build)
                    if getattr(j, "regrade", None) and j.proc.returncode == 0 and not failure:
                        row["regrade"] = regrade_after_repair(*j.regrade)
                        forget_graded_round(j.node, row["regrade"], launched)
                    if state_ == "fell_back":
                        row["cli_fell_back"] = why_
                    if (not failure and j.spec and j.spec["role"] == "planner" and j.route
                            and (j.route["fallback"] or state_ == "fell_back")):
                        if state_ == "fell_back":
                            mark_route, why = dict(j.route, model_id=j.route["cli_fallback_id"]), why_
                        else:
                            mark_route = j.route
                            why = getattr(j, "fallback_reason", None) or "the primary route was declared unavailable"
                        row["fallback_marked"] = mark_planner_fallback(j.spec["d"], j.node, mark_route, why) or "ok"
                    hit = usage_limit(j.log)
                    if hit:
                        row["limit"] = hit
                finished.append(row)

    write_status(status_path, state)
    return state, stop_reason


def supervise(dirs, scratch, status_path, max_conc, only, dry, max_cycles):
    """Run the loop; on SIGTERM/SIGINT reap every job's process group before exiting.

    Without the handler a killed supervisor leaves its codex agents running headless, still
    writing records, with nothing left to observe or audit them.
    """
    jobs = []
    global SLOT_POOL
    lock = None
    try:
        copies.root()
    except copies.reap.ReapError as e:
        die(f"slots, job temp dirs and CARGO_TARGET_DIR live under the scratch root: {e}")
    if not dry:
        # SLOT PATHS ARE FIXED, so a second supervisor on this temp root would share and sweep them.
        lock = copies.RunLock()
        if not lock.acquire():
            die(f"another supervisor holds {lock.path}; one supervisor per temp root")
        # A SLOT LEFT BY A KILLED RUN IS NOBODY'S: this process holds the lock, so none is in use.
        swept = copies.sweep(slots_only=True)
        if swept:
            print(f"swept {len(swept)} mutation slot(s) left by an earlier run", flush=True)
    for s in (signal.SIGTERM, signal.SIGINT):
        signal.signal(s, _raise_interrupted)
    SLOT_POOL = None if dry else copies.SlotPool(max_conc)
    tmp_before = copies.tmp_entries()
    try:
        state, stop_reason = _loop(dirs, scratch, status_path, max_conc, only, dry, max_cycles,
                                   jobs)
    except BaseException as e:
        # ANY EXIT FROM THE LOOP REAPS AND CLEANS: an unparsable record or a failed spawn raises
        # something other than a signal, and leaving jobs running and slots on disk is the trash
        # this function exists to prevent.
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        signal.signal(signal.SIGINT, signal.SIG_IGN)
        reaped = reap(jobs)
        for j in jobs:
            for d in (j.rundir, j.tmpdir):
                if d and os.path.isdir(d):
                    shutil.rmtree(d, ignore_errors=True)
        print(f"\nSTOPPED ABNORMALLY ({type(e).__name__}: {e}): reaped {len(reaped)} job group(s): "
              f"{', '.join(reaped)}")
        try:
            with open(status_path, encoding="utf-8") as fh:
                state = json.load(fh)
        except (OSError, ValueError):
            state = {}
        state.update({"stop_reason": f"stopped by {type(e).__name__}: {e}", "reaped": reaped, "running": []})
        if not dry:
            state.update(clean_up(tmp_before))
        write_status(status_path, state)
        if lock:
            lock.release()
        if not isinstance(e, Interrupted):
            if state.get("model_escalation"):
                print(f"MODEL ESCALATION also pending: {state['model_escalation']}")
            raise
        return 3 if state.get("model_escalation") else 130
    if not dry:
        state.update(clean_up(tmp_before))
        write_status(status_path, state)
        lock.release()
    print(f"\nSTOPPED: {stop_reason}")
    print(f"status: {status_path}")
    for key in ("slots_removed", "tmp_left_for_human", "gate_over_budget"):
        if state.get(key):
            print(f"  {key}: {state[key]}")
    for h in state["needs_human"]:
        print(f"  NEEDS HUMAN  {h['bucket']:9} {h['node']}")
    return 3 if state.get("model_escalation") else 0


def clean_up(tmp_before):
    """Leave no trash: delete what this run PROVABLY owns, and name everything else new for a human.

    Owned: every slot, and each job's RunDir and temp dir (removed as the job ends). A dir that merely
    APPEARED in a temp root during the run is not provably ours — another session, or an in-use lane
    whose tests run with no build lock held, looks identical — so it is reported, never deleted.
    """
    out = {}
    if SLOT_POOL is not None:
        out["slots_removed"] = SLOT_POOL.close()
    out["tmp_left_for_human"] = sorted(
        p for p in copies.tmp_entries() - tmp_before
        if not copies.is_copy(p) and os.path.basename(p) != "cas-supervisor.lock")
    out["gate_dirs_gib"] = {d: copies.size_gib(d) for d in gate_dirs() if os.path.isdir(d)}
    budget = float(os.environ.get("CASCADE_GATE_BUDGET_GIB", "40"))
    over = {d: s for d, s in out["gate_dirs_gib"].items() if s > budget}
    out["gate_over_budget"] = (f"{over} past CASCADE_GATE_BUDGET_GIB={budget:g}; reclaim deliberately "
                               f"(HYLLA §11)") if over else None
    return out


if __name__ == "__main__":
    argv = sys.argv[1:]

    def take(flag, default=None):
        if flag in argv:
            i = argv.index(flag)
            if i + 1 >= len(argv):
                die(f"{flag} needs a value")
            v = argv[i + 1]
            del argv[i:i + 2]
            return v
        return default

    # `--route role=model[@effort]` repeats; it layers over CASCADE_ROUTE (routing.py).
    route_specs = []
    while "--route" in argv:
        route_specs.append(take("--route"))
    try:
        ROUTES.update(routing.overrides(route_specs))
    except routing.RouteError as e:
        die(str(e))
    # `--fable ID` repeats: the orchestrator's pick of a non-root planner for the big planner.
    BIG_NODES.update(filter(None, (x.strip() for x in os.environ.get("CASCADE_FABLE", "").split(","))))
    while "--fable" in argv:
        BIG_NODES.add(take("--fable"))
    maxc = int(take("--max-concurrent", str(DEFAULT_MAX)))
    cycles = int(take("--max-cycles", "0"))
    onlyv = take("--only")
    only = set(onlyv.split(",")) if onlyv else set()
    dry = "--dry-run" in argv
    argv = [a for a in argv if a != "--dry-run"]
    if not argv:
        die("name at least one cascade directory")
    for a in argv:
        if not os.path.isdir(a):
            die(f"{a} is not a directory")
    scratch = os.environ.get("CASCADE_SCRATCH") or ""
    # A DRY RUN NEEDS IT TOO: it renders every brief and writes the status file, and without scratch
    # the renders all refuse (reading as failed dispatches) while the status file lands in the CWD.
    if not os.path.isdir(scratch):
        die("CASCADE_SCRATCH must name an existing directory (briefs, captures and status land there)")
    # SCRATCH, NEVER THE CASCADE DIR, AND NEVER A CALLER-NAMED PATH: a status file beside the records
    # is a second writer into the one directory only node.py may write.
    status = os.path.join(scratch, f"supervise-status-{os.getpid()}.json")
    print(f"status: {status}", flush=True)
    raise SystemExit(supervise(argv, scratch, status, maxc, only, dry, cycles))
