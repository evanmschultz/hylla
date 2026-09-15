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

HOOKS = os.path.join(REPO, ".claude", "hooks")
POLL_SECONDS = 20
DEFAULT_MAX = 12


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
    return (f"\n\nREFUTING LENS: {twin_id}. Its full verdict follows; every BLOCKING and MAJOR in it "
            f"is in scope.\n----- BEGIN VERDICT -----\n{body}\n----- END VERDICT -----")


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


def first_leg_waiting(node, job_kind, second_key, running, launched, finished):
    """The serialized pair's first leg is already launched: never launch it again.

    Its twin stays `pending` until the leg lands an outcome, so re-reading "pending" as "not yet
    dispatched" relaunched it every cycle — measured, three concurrent lenses on one twin. If the
    leg is no longer running and still landed nothing, the pair is closed as a reported failure
    rather than offered forever, which would spin a loop that never reaches "at rest".
    """
    if any(j.node == node and j.kind == job_kind for j in running):
        return
    finished.append({"node": node, "kind": job_kind,
                     "result": "first leg ended without landing an outcome; pair not re-offered"})
    launched.add((second_key, node))


def sibling_lens(twin_id):
    """The other lens of the same target and phase, at the same round spelling."""
    if "-qa-proof" in twin_id:
        return twin_id.replace("-qa-proof", "-qa-falsification")
    return twin_id.replace("-qa-falsification", "-qa-proof")


def last_agent_message(jsonl_path):
    """The final agent text in a codex capture; the earlier ones narrate the plan."""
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
    first = text.splitlines()[0] if text else ""
    if "VERDICT: SUPPORTED" not in first:
        return f"not landed: builder first line {first[:80]!r}"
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


def launch_codex(model, brief_path, out_prefix, scratch):
    runner = os.path.join(SKILL, "run_sol.sh")
    return subprocess.Popen([runner, model, "high" if model.startswith("gpt-5") else "medium",
                             brief_path, out_prefix, scratch],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, cwd=REPO,
                            start_new_session=True)


# CODEX EXHAUSTION IS SILENT: `codex exec` exits with a usage-limit event and no work, so a supervisor
# that keeps launching it burns every dispatch. HYLLA §5 declares Opus as the fallback for planning
# and falsification; builders need Edit, which a RunDir lens profile denies, so they are held for an
# orchestrator Agent-tool dispatch rather than launched here.
CODEX_OUT = os.environ.get("CASCADE_CODEX_EXHAUSTED") == "1"

FALLBACK_LENS_NOTE = (
    " DECLARED FALLBACK (HYLLA §5 qa-falsification-FALLBACK): codex exec is unavailable, so this "
    "falsification lens is Opus. State that on your verdict's first line, naming lens family Opus and "
    "the author's family. You hold no Edit: do NOT attempt a falsifier mutation; discriminate "
    "statically and label any such conclusion SUSPECTED, never VERIFIED. Write your verdict with the "
    "Write tool under {scratch}, then land it with node.py outcome --evidence-file on YOUR OWN node "
    "id {twin}.")


def is_fe(node):
    return "-FE" in node or "FE-" in node


def falsification_dispatch(twin_id, node, scratch):
    """(persona_flags, note_suffix, claude_persona) for a falsification leg; persona None means codex."""
    if not CODEX_OUT:
        return ["--persona", "lens", "--codex"], "", None
    return (["--persona", "lens"], FALLBACK_LENS_NOTE.format(scratch=scratch, twin=twin_id),
            "cas_fe_qa_falsification" if is_fe(node) else "cas_rs_qa_falsification")


def seed_rundir(persona):
    """A RunDir seeded the way SPEC §1.1.30/§14.1 says a spawned agent gets one.

    OWN settings.json + OWN lagom-gated MCP config in a short-lived tmp dir — not the caller's
    environment with flags bolted on. Doing it this way is the point: it is the isolation model the
    product owes, exercised on ourselves, so the parts that do not work are found here rather than
    after Hylla ships them.

    THE PERMISSION SET IS A DECLARATION, NOT A CLI ARGUMENT. A RunDir loads none of the repo's
    settings or hooks, so `subagent_gate.py` does not protect this process and pinned authority has
    to be explicit. Read-only git; no `Edit`; `node.py` is the sole record write path and refuses a
    direct `.json` write itself.

    MCP IS NARROWED TO GRAPHIFY AND PAIRED WITH `--strict-mcp-config`. That is the lagom gate: the
    agent gets the one server its contract requires and cannot reach the researcher, and HYLLA §7's
    graphify-first rule becomes SATISFIABLE — without it a lens has no graphify tool at all and
    correctly reports its own result void.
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
            # bypass). The boundary is (1) the persona contract — these are read-only lenses by
            # DL-291, (2) `node.py`, which is the sole record write path and refuses a direct
            # `.json` write itself, and (3) the per-cycle `tree_drift` delta in this file, which
            # OBSERVES what actually landed. The deny list is defence in depth and nothing more.
            "allow": ["Read", "Grep", "Glob", "Write", "Bash",
                      "mcp__graphify", "mcp__graphify__graph_stats", "mcp__graphify__query_graph",
                      "mcp__graphify__get_node", "mcp__graphify__get_neighbors",
                      "mcp__graphify__shortest_path", "mcp__graphify__god_nodes",
                      "mcp__graphify__get_community"]
                     # Research verifies external claims against PRIMARY sources; without the web
                     # it can only restate what the tree already believes.
                     + (["WebFetch", "WebSearch"] if persona == "cas_research" else []),
            "deny": ["Edit", "NotebookEdit"]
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
                     "command": f'python3 -B "{SKILL}/rundir_gate.py"'},
                ]},
            ],
        }
    }
    spath = os.path.join(rundir, "settings.json")
    with open(spath, "w", encoding="utf-8") as fh:
        json.dump(settings, fh, indent=2)

    graph = os.environ.get("GRAPHIFY_GRAPH_JSON",
                           os.path.join(REPO, "graphify-out", "graph.json"))
    mcp = {"mcpServers": {"graphify": {"type": "stdio", "command": "uv",
                                       "args": ["run", "--with", "graphifyy", "--with", "mcp",
                                                "-m", "graphify.serve", graph]}}}
    mpath = os.path.join(rundir, "mcp.json")
    with open(mpath, "w", encoding="utf-8") as fh:
        json.dump(mcp, fh, indent=2)
    return rundir, sysprompt, spath, mpath


def launch_claude(persona, prompt_path, log_path, claim_on=None):
    """Headless Claude in a seeded RunDir, persona injected, inherited credentials stripped.

    `claim_on=(cascade_dir, node_id)` names the record the agent lands its outcome on; it is moved to
    `in_progress` first, so the landing is a legal transition.
    """
    if claim_on:
        err = claim(*claim_on)
        if err:
            print(f"WARN {err}", flush=True)
    rundir, sysprompt, spath, mpath = seed_rundir(persona)
    env = dict(os.environ)
    # BOTH, per the documented precedence: /login ranks LAST, below ANTHROPIC_AUTH_TOKEN and
    # ANTHROPIC_API_KEY, and under `-p` a present key is used with NO approval prompt — silently on
    # API billing. `--bare` is never passed for the same reason: it refuses OAuth outright.
    env.pop("ANTHROPIC_API_KEY", None)
    env.pop("ANTHROPIC_AUTH_TOKEN", None)
    # A PROOF LENS THAT CANNOT RUN THE SUITE IS A READING LENS. DL-291 makes QA read-only on
    # EDITING, not on EXECUTION — running a test mutates nothing. Pin the STANDING gate dir
    # (DL-167: reused, never `mktemp -d`) so a lens running cargo cannot write the workspace
    # `target/` out from under anyone.
    env["CARGO_TARGET_DIR"] = env.get("CASCADE_GATE_DIR", "/private/tmp/hylla-gate")
    log = open(log_path, "w", encoding="utf-8")
    proc = subprocess.Popen(
        ["claude", "-p", open(prompt_path, encoding="utf-8").read(),
         "--model", "opus", "--effort", persona_effort(persona), "--output-format", "json",
         "--append-system-prompt-file", sysprompt,
         "--add-dir", REPO,
         # The RunDir's OWN declaration carries the permission set and the one MCP server this
         # persona is entitled to. `--strict-mcp-config` is the gate: no other MCP configuration is
         # consulted, so the researcher is unreachable by construction rather than by denial.
         "--settings", spath,
         "--mcp-config", mpath,
         "--strict-mcp-config"],
        stdout=log, stderr=subprocess.STDOUT, cwd=rundir, env=env, start_new_session=True)
    return proc, rundir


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
        for item in buckets["capped"]:
            rows.append((d, "capped", item[0], item))
    return rows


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
    # Reported one cycle behind BY CONSTRUCTION: status is written before the dispatch loop runs.
    deferred_last = []

    while True:
        cycle += 1
        rows = plan_work(dirs, only, recs_by_dir)
        halting = [r for r in rows if r[1] in ("capped", "stuck")]
        # KEYED BY (bucket, node), NOT node. A node that was dispatched as `lens_pair` and comes
        # back REFUTED must be offered again as `repair` — that follow-up is the whole reason this
        # loop exists. Keying on node alone marked it done forever and the supervisor reported
        # "nothing actionable" while two fresh refutations sat unrepaired. Measured.
        actionable = [r for r in rows
                      if r[1] in ("lens_pair", "repair", "decompose", "build_qa", "builder",
                                  "investigate")
                      and pending_work(r[1], r[2], r[3], launched)]

        state = {
            "cycle": cycle, "updated": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "running": [j.row() for j in running],
            "launched_total": len(launched), "finished": finished[-25:],
            "actionable_now": [{"bucket": b, "node": n} for _d, b, n, _x in actionable][:40],
            "needs_human": [{"bucket": b, "node": n} for _d, b, n, _x in halting],
            "stop_reason": stop_reason,
            # WHY SOMETHING ACTIONABLE DID NOT LAUNCH. Without this a crate-conflict deferral is
            # indistinguishable from a stall, and the loop looks stuck while it is working.
            "deferred_crate_conflict": deferred_last,
            "tree_drift": sorted(tree_lines() - baseline),
        }
        write_status(status_path, state)

        if stop_reason:
            break
        if not running and not actionable:
            stop_reason = ("nothing running and nothing actionable — "
                           + (f"{len(halting)} item(s) need a human" if halting else "tree at rest"))
            continue
        # THE CYCLE CAP STOPS LAUNCHING, NEVER RUNNING WORK. Breaking with jobs in flight orphans
        # them mid-write — measured: a builder died between its mutation and its restore. So the
        # cap drains: nothing new starts, and the loop exits once the last job reports.
        draining = bool(max_cycles and cycle > max_cycles) or bool(limit_hit)
        if draining and not running:
            stop_reason = (f"USAGE LIMIT: {limit_hit}; drained" if limit_hit
                           else f"reached --max-cycles {max_cycles}; drained")
            continue

        slots = 0 if draining else max_conc - len(running)
        deferred = []
        for d, bucket, node, item in actionable[:max(0, slots)]:
            rel = os.path.relpath(d, REPO) if d.startswith(REPO) else d

            # ADMISSION, BEFORE ANY LAUNCH. A builder MUTATING a crate must never run beside an
            # agent EXECUTING that crate's suite (CLAUDE.md §3). Deferring here rather than
            # ordering it in the plan is deliberate: a `blocked_by` would serialize the pair for
            # the whole cascade, where the hazard lasts only as long as both are in flight.
            # The row stays actionable and is offered again next cycle — nothing is dropped.
            _rec = recs_by_dir[d].get(node, {})
            if bucket == "builder":
                _mut, _runs = mutated_crates(_rec), suite_crates(_rec)
            elif bucket == "build_qa":
                # THE SOL FALSIFICATION LEG IS A WRITER. Its brief orders it to run a falsifier
                # mutation, observe RED and restore — so treating every lens as read-only let a
                # proof twin on a SIBLING node run that crate's suite against a half-mutated tree,
                # which is the incident this guard exists to prevent. `item[2]` is the falsification
                # id, and it is the leg that launches first when set.
                _runs = suite_crates(_rec)
                _mut = set(_rec.get("crates") or []) if item[2] else set()
            elif bucket == "investigate":
                _mut, _runs = set(), suite_crates(_rec)  # a probe may execute the suites it names
            else:
                _mut, _runs = set(), set()  # planners and plan lenses run no suite
            _clash = crate_conflict(_mut, _runs, running)
            if _clash:
                deferred.append({"node": node, "bucket": bucket,
                                 "behind": _clash.node, "behind_kind": _clash.kind})
                continue

            # THE BUILDER BUCKET WAS NEVER DISPATCHABLE. `builder` was absent from the actionable
            # filter, so a cascade whose seal had passed reported "tree at rest" with a droplet
            # sitting ready — the supervisor could plan, lens and grade, and could not BUILD.
            # Family is fixed by ROLE (HYLLA.md §5): the builder is Sol through `codex exec`,
            # rendered `--persona builder --codex`, because a codex builder writes through
            # `apply_patch` and holds no Edit.
            if bucket in ("builder", "repair") and CODEX_OUT and (
                    bucket == "builder" or (_rec.get("kind") == "build" and "-build-qa-" in (item[1] or ""))):
                finished.append({"node": node, "result": "builder held: codex exhausted — dispatch the "
                                 "declared Opus builder fallback through the Agent tool"})
                launched.add((bucket, node))

            elif bucket == "builder":
                bp, err = render_brief(
                    rel, node, ["--persona", "builder", "--codex"], scratch,
                    "Supervised BUILD. Implement this droplet and nothing adjacent. Report BLOCKED "
                    "rather than widening scope to go green — BLOCKED is a high-value return.",
                    tag="build")
                if bp and not dry:
                    job = Job("builder", node, "sol",
                              launch_codex("gpt-5.6-sol", bp,
                                           os.path.join(scratch, f"sup_{node}-b"), scratch),
                              None, None, mutates=_mut, runs=_runs)
                    job.land_build = (d, node, os.path.join(scratch, f"sup_{node}-b.jsonl"), scratch)
                    running.append(job)
                elif err:
                    finished.append({"node": node, "result": f"builder brief failed: {err}"})
                elif dry:
                    print(f"DRY builder    {node}")
                launched.add(("builder", node))

            elif bucket == "investigate":
                # Research, probe, audit and everything-else are Opus by the role table (HYLLA §5);
                # the persona file carries the role, so the brief supplies only the contract.
                persona = advance.INVESTIGATE[_rec.get("kind")]
                bp, err = render_brief(
                    rel, node, ["--persona", "codex"], scratch,
                    f"Supervised {_rec.get('kind').upper()}. YOUR OWN node id is {node}. Answer "
                    f"exactly what this record asks, with evidence. Write your report with the Write "
                    f"tool under {scratch}, then land it on YOUR node only with `node.py outcome "
                    f"--evidence-file`. Create no nodes and edit no other record.",
                    tag="inv")
                if bp and not dry:
                    log = os.path.join(scratch, f"sup_{node}.claude.json")
                    proc, rundir = launch_claude(persona, bp, log, claim_on=(d, node))
                    running.append(Job("investigate", node, "opus", proc, rundir, log,
                                       mutates=set(), runs=suite_crates(_rec)))
                elif err:
                    finished.append({"node": node, "result": f"investigate brief failed: {err}"})
                elif dry:
                    print(f"DRY investigate {node}  ({persona})")
                launched.add(("investigate", node))

            elif bucket == "build_qa":
                # FAMILY IS FIXED BY ROLE, IN BOTH PHASES: falsification OpenAI, proof Anthropic.
                # The author's family does NOT re-route either lens — Sol falsifying a droplet Sol
                # built is correct and is the default. An earlier version routed build-QA
                # falsification to Opus "because Sol built it"; that was an inference from DL-140's
                # blind-spot measurement, not a ruling, and it is repealed.
                #
                # So this pair HAS a writer again (Sol), and the build-phase serializer applies:
                # Sol first, proof twin after, because build-QA runs the crate's suite and a
                # mutation landing mid-run is what nearly produced a false BLOCKING once already.
                _nid, bpid, bfid = item
                fe = "-FE" in node or "FE-" in node
                if bfid and ("build_qa_sol", node) in launched:
                    first_leg_waiting(node, "build-qa-sol", "build_qa_opus", running, launched,
                                      finished)
                elif bfid:
                    flags, suffix, fb = falsification_dispatch(bfid, node, scratch)
                    bp, err = render_brief(
                        rel, node, flags + ["--lens-kind", "qa-falsification",
                                            "--qa-phase", "build"], scratch,
                        (f"Supervised BUILD-QA falsification. YOUR OWN node id is {bfid}. "
                         f"After the three steps your role states, run your falsifier mutation, "
                         f"observe it RED, and restore it." if not fb else
                         f"Supervised BUILD-QA falsification. YOUR OWN node id is {bfid}.") + suffix,
                        tag="bqfals")
                    if bp and not dry and fb:
                        log = os.path.join(scratch, f"sup_{bfid}.claude.json")
                        proc, rundir = launch_claude(fb, bp, log, claim_on=(d, bfid))
                        running.append(Job("build-qa-sol", node, "opus", proc, rundir, log,
                                           mutates=set(), runs=_runs))
                    elif bp and not dry:
                        running.append(Job("build-qa-sol", node, "sol",
                                           launch_codex("gpt-5.6-sol", bp,
                                                        os.path.join(scratch, f"sup_{bfid}"),
                                                        scratch), None, None,
                                           mutates=_mut, runs=_runs))
                    elif err:
                        finished.append({"node": node, "result": f"build-qa sol brief failed: {err}"})
                    elif dry:
                        print(f"DRY build-qa-sol  {node}")
                    launched.add(("build_qa_sol", node))
                elif bpid and ("build_qa_opus", node) not in launched:
                    persona = "cas_fe_qa_proof" if fe else "cas_rs_qa_proof"
                    bp, err = render_brief(
                        rel, node, ["--persona", "lens",
                                    "--lens-kind", "qa-proof",
                                    "--qa-phase", "build"], scratch,
                        f"Supervised BUILD-QA proof. YOUR OWN node id is {bpid}. Write your "
                        f"verdict with the Write tool under {scratch}, then land it with "
                        f"node.py outcome --evidence-file. CARGO_TARGET_DIR is already pinned.",
                        tag="bqproof")
                    if bp and not dry:
                        log = os.path.join(scratch, f"sup_{bpid}.claude.json")
                        proc, rundir = launch_claude(persona, bp, log, claim_on=(d, bpid))
                        running.append(Job("build-qa-opus", node, "opus", proc, rundir, log,
                                           mutates=_mut, runs=_runs))
                    elif err:
                        finished.append({"node": node, "result": f"build-qa opus brief failed: {err}"})
                    elif dry:
                        print(f"DRY build-qa-opus {node}  ({persona})")
                    launched.add(("build_qa_opus", node))
            elif bucket == "lens_pair":
                _nid, pid, fid = item
                # BOTH twins are dispatched, and a node needing only ONE still counts as launched.
                # Marking it either way is load-bearing: `launched` is the only thing stopping the
                # loop re-offering a node forever, so a branch that dispatches nothing and records
                # nothing spins. Measured — the proof-only case did exactly that.
                # SOL FIRST, PROOF TWIN AFTER — never together on one node. Sol reaches the tree
                # through `codex exec` with `-s workspace-write` and its brief tells it to execute
                # falsifier MUTATIONS and restore them; the Opus persona holds no Edit and is
                # read-only by DL-291. So the pair contains exactly one writer, and HYLLA §5's
                # "never co-schedule a mutator with something running that suite" binds the LENSES,
                # not just builders. Measured 2026-09-08: co-scheduled on hylla-config, the proof
                # twin observed four mutations land over six minutes and was one step from a false
                # BLOCKING against correct work.
                #
                # The serialization needs no extra state: while Sol is unfinished its twin is still
                # `pending`, so `fid` stays set and the proof half is skipped. Once Sol lands, `fid`
                # is None on the next cycle and only the proof half remains.
                if fid and ("lens_sol", node) in launched:
                    first_leg_waiting(node, "lens-sol", "lens_opus", running, launched, finished)
                elif fid:
                    flags, suffix, fb = falsification_dispatch(fid, node, scratch)
                    bp, err = render_brief(rel, node,
                                           flags + ["--lens-kind", "qa-falsification",
                                                    "--qa-phase", "plan"], scratch,
                                           f"Supervised dispatch. YOUR OWN node id is {fid}." + suffix,
                                           tag="fals")
                    if bp and not dry and fb:
                        log = os.path.join(scratch, f"sup_{fid}.claude.json")
                        proc, rundir = launch_claude(fb, bp, log, claim_on=(d, fid))
                        running.append(Job("lens-sol", node, "opus", proc, rundir, log))
                    elif bp and not dry:
                        running.append(Job("lens-sol", node, "sol",
                                           launch_codex("gpt-5.6-sol", bp,
                                                        os.path.join(scratch, f"sup_{node}-f"), scratch),
                                           None, None))
                    elif err:
                        finished.append({"node": node, "result": f"sol brief failed: {err}"})
                    elif dry:
                        print(f"DRY lens-sol    {node}")
                    launched.add(("lens_sol", node))
                # PHASE DECIDES WHETHER THE PAIR MUST SERIALIZE. The hazard is a mutator running
                # beside something executing that crate's SUITE — measured on a BUILD droplet, where
                # the proof twin was running `cargo nextest run -p hylla-config` and watched four of
                # Sol's mutations land. At PLAN phase neither twin runs a suite and there is usually
                # no code to mutate yet, so serializing there buys no safety and halves the pair's
                # parallelism. Build-QA keeps the serializer; plan-QA does not need it.
                target_is_build = recs_by_dir[d].get(node, {}).get("kind") == "build"
                # GATED ON `launched` LIKE THE FIRST LEG: when the Sol half ran in an EARLIER
                # supervisor run, `lens_sol` is absent from this run's set, so the pair never
                # counts as fully launched and an ungated proof leg relaunched every cycle.
                if pid and (not fid or not target_is_build) and ("lens_opus", node) not in launched:
                    persona = ("cas_fe_qa_proof" if "-FE" in node or "FE-" in node
                               else "cas_rs_qa_proof")
                    bp, err = render_brief(
                        rel, node, ["--persona", "lens",
                                    "--lens-kind", "qa-proof",
                                    "--qa-phase", "plan"], scratch,
                        f"Supervised dispatch. You are the PLAN-QA PROOF twin. YOUR OWN node id is "
                        f"{pid}. Write your verdict with the Write tool to a file under "
                        f"{scratch}, then land it with node.py outcome --evidence-file. "
                        f"Return only the verdict token, your node id and the evidence path.",
                        tag="proof")
                    if bp and not dry:
                        log = os.path.join(scratch, f"sup_{pid}.claude.json")
                        proc, rundir = launch_claude(persona, bp, log, claim_on=(d, pid))
                        running.append(Job("lens-opus", node, "opus", proc, rundir, log))
                    elif err:
                        finished.append({"node": node, "result": f"opus brief failed: {err}"})
                    elif dry:
                        print(f"DRY lens-opus   {node}  ({persona})")
                    launched.add(("lens_opus", node))
            # A REFUTED BUILD NEEDS CODE FIXED, NOT A RECORD REWRITTEN (methodology §6: a
            # `kind=build` failure respawns the BUILD with findings injected). Routing it to the
            # planner persona sends someone to edit the contract while the defect sits in the
            # bytes — and the planner cannot fix code, so the finding would survive the repair.
            # KEYED ON THE REFUTING LENS'S PHASE, NOT THE TARGET'S KIND: a droplet refuted at
            # PLAN-QA has a defective contract and no code yet, so it goes to the planner below.
            elif bucket == "repair" and _rec.get("kind") == "build" and "-build-qa-" in (item[1] or ""):
                bp, err = render_brief(
                    rel, node, ["--persona", "builder", "--codex"], scratch,
                    "Supervised BUILD REPAIR. A build-QA lens REFUTED this droplet; its finding is "
                    "quoted below. Fix the CODE so the finding no longer holds, inside this "
                    "record's declared paths and nowhere else. Do NOT edit the record. If the "
                    "finding is wrong, say why and report BLOCKED rather than working around it."
                    + refutation_block(recs_by_dir[d], item[1]),
                    tag="buildfix")
                if bp and not dry:
                    job = Job("build-repair", node, "sol",
                              launch_codex("gpt-5.6-sol", bp,
                                           os.path.join(scratch, f"sup_{node}-bf"), scratch),
                              None, None, mutates=_mut, runs=_runs)
                    job.regrade = (d, item[1])
                    running.append(job)
                elif err:
                    finished.append({"node": node, "result": f"build-repair brief failed: {err}"})
                elif dry:
                    print(f"DRY build-repair {node}")
                launched.add((bucket, node))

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
                if CODEX_OUT:
                    note += (" DECLARED FALLBACK (HYLLA §5 planning-FALLBACK): codex exec is unavailable, "
                             "so this planner is Opus; state that on your report's first line.")
                bp, err = render_brief(rel, node, ["--persona", "planner"] + ([] if CODEX_OUT else ["--codex"]),
                                       scratch, note, tag="plan")
                if bp and not dry:
                    if CODEX_OUT:
                        log = os.path.join(scratch, f"sup_{node}.plan.claude.json")
                        proc, rundir = launch_claude("cas_fe_plan" if is_fe(node) else "cas_rs_plan",
                                                     bp, log)
                        job = Job(bucket, node, "opus", proc, rundir, log, mutates=_mut, runs=_runs)
                    else:
                        job = Job(bucket, node, "astra",
                                  launch_codex("gpt-6-astra", bp,
                                               os.path.join(scratch, f"sup_{node}"), scratch),
                                  None, None, mutates=_mut, runs=_runs)
                    if bucket == "repair":
                        job.regrade = (d, item[1])
                    running.append(job)
                    launched.add((bucket, node))
                elif err:
                    finished.append({"node": node, "result": f"brief failed: {err}"})
                    launched.add((bucket, node))
                elif dry:
                    print(f"DRY {bucket:10} {node}")
                    launched.add((bucket, node))

        deferred_last = deferred
        if dry:
            stop_reason = "dry run — nothing launched"
            continue

        time.sleep(POLL_SECONDS)
        still = []
        for j in running:
            if j.done():
                row = {"node": j.node, "kind": j.kind, "rc": j.proc.returncode,
                       "elapsed_s": round(time.time() - j.started)}
                if getattr(j, "land_build", None) and j.proc.returncode == 0:
                    row["landed"] = land_builder_outcome(*j.land_build)
                if getattr(j, "regrade", None) and j.proc.returncode == 0:
                    row["regrade"] = regrade_after_repair(*j.regrade)
                    forget_graded_round(j.node, row["regrade"], launched)
                hit = usage_limit(j.log)
                if hit:
                    row["limit"] = hit
                    limit_hit = limit_hit or hit
                finished.append(row)
                if j.rundir and os.path.isdir(j.rundir):
                    shutil.rmtree(j.rundir, ignore_errors=True)
            else:
                still.append(j)
        running[:] = still

    write_status(status_path, state)
    return state, stop_reason


def supervise(dirs, scratch, status_path, max_conc, only, dry, max_cycles):
    """Run the loop; on SIGTERM/SIGINT reap every job's process group before exiting.

    Without the handler a killed supervisor leaves its codex agents running headless, still
    writing records, with nothing left to observe or audit them.
    """
    jobs = []
    for s in (signal.SIGTERM, signal.SIGINT):
        signal.signal(s, _raise_interrupted)
    try:
        state, stop_reason = _loop(dirs, scratch, status_path, max_conc, only, dry, max_cycles,
                                   jobs)
    except Interrupted as e:
        signal.signal(signal.SIGTERM, signal.SIG_IGN)
        signal.signal(signal.SIGINT, signal.SIG_IGN)
        reaped = reap(jobs)
        print(f"\nINTERRUPTED by {e}: reaped {len(reaped)} job group(s): {', '.join(reaped)}")
        try:
            with open(status_path, encoding="utf-8") as fh:
                state = json.load(fh)
        except (OSError, ValueError):
            state = {}
        state.update({"stop_reason": f"interrupted by {e}", "reaped": reaped, "running": []})
        write_status(status_path, state)
        return 130
    print(f"\nSTOPPED: {stop_reason}")
    print(f"status: {status_path}")
    for h in state["needs_human"]:
        print(f"  NEEDS HUMAN  {h['bucket']:9} {h['node']}")
    return 0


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
    if not dry and not os.path.isdir(scratch):
        die("CASCADE_SCRATCH must name an existing directory (briefs and captures land there)")
    # SCRATCH, NEVER THE CASCADE DIR, AND NEVER A CALLER-NAMED PATH: a status file beside the records
    # is a second writer into the one directory only node.py may write.
    status = os.path.join(scratch or ".", f"supervise-status-{os.getpid()}.json")
    print(f"status: {status}", flush=True)
    raise SystemExit(supervise(argv, scratch, status, maxc, only, dry, cycles))
