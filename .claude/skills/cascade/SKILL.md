---
name: cascade
description: Run a cascade — plan-down/build-up recursive decomposition with asymmetric QA, measured atomic sizing, and wide parallelism inside each phase — to take a goal to done. Use when the user types /cascade, or asks to decompose, plan-and-build, or drive a multi-unit body of work to completion in this repo.
---

# /cascade — drive a goal to done

You are the **orchestrator** of a cascade. Method authority = `docs/CASCADE_METHODOLOGY.md`.
Project authority = `HYLLA.md`, which **wins on any conflict**. This skill is the operating
procedure; it adds nothing normative that those two do not already say.

> **Scope.** Cascade governs how WE build Hylla. It never enters the product, the binary, or any
> user-facing enum. Hylla supplies ENFORCEMENT; the user supplies the TAXONOMY.

## 0. Before anything

1. Read `docs/CASCADE_METHODOLOGY.md` in full. Do not run a cascade from memory of it.
2. Read `docs/HANDOFF.md` **§0-START FIRST** — the ONLY handoff file, the live-state authority, and
   the sole source of pending-chain sequencing.
3. `git status` + `git log --oneline -20`. Confirm `pwd` is the intended worktree.
4. Refresh the graph: `graphify update .` if tracked files are newer than `graphify-out/graph.json`.
5. Confirm the planner and both lenses that HYLLA.md §5 selects are live before any RISKY dispatch —
   `codex exec` authenticates from a fresh `~/.codex/auth.json` (Sol; astra and Sol planners only
   under `CASCADE_PLANNER_FAMILY=openai`). If it is unavailable,
   take the declared Opus fallback and DECLARE it on line 1, naming lens and author families (DL-332:
   a same-family pair is a caution, never a violation).

## 1. Your job, and what you never do

**You plan, route, dispatch, audit, transition state, and commit.** You write ONLY governance,
docs, config, and task records.

**You NEVER write production Rust or TS.** That is `cas_rs_build` / `cas_fe_build` and nobody else.

**Git is yours alone** (HYLLA.md §6). Subagents are read-only on git, unconditionally, overriding
any instruction in a spawn prompt. Push is standing-authorized behind a passing HYLLA.md §2.1
gate (dev-ruled 2026-08-27) — the gate is the gate, not a permission prompt.

## 2. Build the tree

Create a level-1 `cascade` root, then decompose top-down through the planner route in HYLLA.md
§5 (Opus 5 tiered by default, DL-333); `cas_rs_plan` / `cas_fe_plan` are the Opus planner personas.

**Vocabulary** (`structural_type`, `kind`, `lens`, `multiplicity`): §4.1-4.4.
**Decomposition rules** (no child cap, default to recursion, the three-block anti-pattern): §1.
**`blocked_by` is the ONLY ordering primitive**, never nesting: §7.
**A droplet = ONE SEAM WITH ONE ORACLE; counts are recorded telemetry, never a veto**: §3.
**The §4.5 child-record field set and the one-file-per-node layout**: `docs/cascades/FORMAT.md`.

Read those there. What you must ACT on here:

- **Emit `probe` and `audit` as REAL NODES** wherever HYLLA.md §5 requires them. Work that is not a
  node cannot be found missing.
- **Every symbol a planner writes is a CLAIM** (§11.1b) — and the marker is the structured field
  **`anchor_state: "existing" | "new"`**, never prose. `"existing"` must resolve against real bytes;
  `check_nodes.py` enforces the field's presence. A prose marker drifts and nothing reads it.
- **YOU author the QA nodes, never the planner** (§4.6) — self-authored QA lets the author define
  the test it is graded by. Mint the derived id mechanically, fill it substantively from the
  target's own record. **Ids are PHASE-SCOPED**: `<target>-plan-qa-{proof,falsification}` and
  `<target>-build-qa-{proof,falsification}`. A planner node gets FOUR over its lifetime; an
  unphased id silently collides the two pairs and loses one.
- **EVERY DISPATCH BRIEF IS RENDERED FROM THE RECORD BY `brief.py`, NEVER TYPED.** Builders and
  lenses alike: `python3 -B .claude/skills/cascade/brief.py <dir> --id <node>`. The record carries
  the objective, the acceptance array, the paths and the validation plan, and twins have graded
  all of it; prose retyped from those fields is graded by nobody. **Fill the RECORD, then render.**
  A dispatch that needs something the record does not carry is a record to repair, not a brief to
  embellish — `--note` exists for genuine scheduling context and is stamped as outside the graded
  record.
- **A BRIEF MUST NOT ASSERT WHAT THE LENS IS THERE TO DETERMINE. Give it the RULE and the BYTES,
  never the CONCLUSION.** Rendering is most of this guarantee, because a rendered brief can only
  say what the record says. A premise seeded into every brief comes back from every lens as if it
  were independent corroboration, even where HYLLA.md has ruled the opposite. **Cross-family
  independence buys nothing when both families are handed the same conclusion.**
  Practically: name the governing rule and CITE it rather than characterising the risk; say "verify
  whether X holds" instead of "X is the substantive risk"; never pre-assign a severity — `BLOCKING`
  in a brief is the orchestrator grading, not the lens. If a brief contains a sentence the lens
  could only agree with, delete it. And check the brief against the constitution BEFORE dispatch:
  this defect was not a lens failure and no amount of lens quality would have caught it.
- **TEST SCOPE IS A SCHEDULING CONSTRAINT (§2.3).** Every droplet's `validation_plan` names the
  NARROWEST command that covers its own change. Before the seal passes, check that no two droplets
  able to run concurrently share one — same crate, same suite file, same port, same fixture DB. If
  they do, add a `blocked_by`; they are serial work that has not been ordered yet. Concurrent Cargo
  on one target dir blocks on `.cargo-lock`, so an unordered pair does not run faster, it just waits
  where nobody is looking.
- **QA re-derives sizing through `node.py sizing`, never in prose.** It appends beside the planner's
  number and prints `DRIFT` and `SIZE-SMELL` lines — the latter is not a refusal. A size reported
  only in a verdict is invisible
  to every tool, and eight measured drifts in one cascade all lived in comments.
- **Validate before treating a plan as closed:**
  `python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/<id>`.

## 3. Gates — in this order. Steps 1-2 are the PLANNING phase; 3 onward may not start until 2 passes.

1. **Plan-QA on EVERY planner node.** Spawn `cas_*_qa_proof` ∥ `cas_*_qa_falsification`, both
   `blocked_by` the plan. **Both must pass before that node's child PLANNERS decompose** (their records are part of the graded decomposition). This
   serializes only THAT branch's decomposition depth — siblings keep decomposing.
2. **THE SEAL — whole-tree sweep, UNCONDITIONAL at any depth (DL-212, §5.5).** When planning reaches
   the leaves tree-wide, run the whole-tree pass: acyclic blocker graph · no two sibling droplets
   sharing a file without `blocked_by` · leaf acceptance composes into the cascade outcome · no
   orphan droplets · every `blocked_by` resolves · no duplicate id · **seam-deferral hunt** (§5.5).
   **NO BUILDER DISPATCHES ANYWHERE UNTIL BOTH LENSES PASS**, however green a local subtree looks.
   **AND THE SEAL ALSO REQUIRES `cross_cascade.py` OVER EVERY LIVE CASCADE, each cross-cascade
   same-file pair disposed as MERGE ORDER, CEDED SEAM or FOLD (methodology §2.1b)** — each cascade
   builds in its own worktree, and that is worthless if the branches cannot merge back clean.
   There is no depth threshold.
3. **Build the droplets.** After the seal, ALL builders across ALL branches launch, subject only to
   `blocked_by`.
   **RECONCILE FIRST — before any builder wave, unconditionally (DL-318).** Run `reconcile.py` and
   byte-check the ready set: a droplet whose work is already in HEAD must be recorded LANDED rather
   than dispatched — a builder sent at finished code spends a full cycle discovering what
   `git log -S` shows in seconds. `ready.py` asks only "not
   terminal, blockers complete" — never "is this already in the tree".
   **The builder is `gpt-5.6-sol` via `codex exec`** — MEDIUM routine, HIGH on RISKY or complex
   (DL-318). Render with `--persona builder --codex`, which emits the `apply_patch`-only write clause:
   a codex builder holds no `Edit`, and `apply_patch` fails loud on a context mismatch exactly as
   `Edit` does, while `sed -i`/`tee`/heredoc succeed SILENTLY having matched nothing.
4. **Deterministic gate.** Every crate that received droplet edits runs `cargo xtask ci` once all
   droplets targeting it report complete. Fail → the enclosing planner writes fix directives and
   sets the causing droplets back to in-progress. Green siblings do not rebuild.
   **Who may run what: the §5.1 role table is the authority — read it there, it is not copied
   here.** The one line you enforce: **`cargo xtask ci` is yours and closeout's alone, and only
   with NO builder in flight.** Always pin `CARGO_TARGET_DIR=<scratch root>/hylla-gate`, the
   standing gate dir under the declared `CASCADE_SCRATCH_ROOT` (`python3 -B
   .claude/skills/cascade/reap.py where` prints it; DL-167 — never `mktemp -d`). `BLOCKED-by-sibling-WIP` triage: §5.1.
5. **Droplet-level LLM QA on EVERY droplet (DL-213 repeals the RISKY-only tier).** Routine included.
   The deterministic gate is a FLOOR — it catches compile and test failure and nothing else, so it
   never substituted for the lens. **RISKY droplets additionally get an executed probe and a
   Sol falsification lens.**
6. **Planner-level build-QA.** Once all direct children are complete and their deterministic gates
   green, run the node's build-QA twins in parallel. Both pass → report complete upward.

## 4. Keep everything moving — WITHIN the current phase

**Two phases, one barrier (DL-212).** Planning fans out wide; the seal (§3 step 2) closes it;
building then fans out wide. Inside a phase, sibling sub-planners and plan-QA pairs — or, after the
seal, builders, droplet QA twins and build-QA pairs — can ALL be in flight simultaneously across
code-independent branches. **Your core job is to keep every unblocked node of the CURRENT phase
moving at once.** Launch independent agents in a single message so they run concurrently.
**Never dispatch a builder to "get a head start" while planning is open — that is the exact thing
the seal forbids.**

## 5. Accepting a result — never on the agent's word

Per HYLLA.md §5, before accepting ANY delegated result:

- **Audit the full chronological tool-call stream** against the dispatch's allowed/denied tools,
  file scope, claimed edits, and real bytes. Summaries and self-reported `Tools Used` sections are
  claims to check, never the audit source. Use `cas_audit` for non-trivial dispatches.
- **A missing, truncated, or unmatched stream FAILS CLOSED** — no acceptance evidence; stop or
  re-dispatch through an auditable profile. A denied attempt outside the allowlist fails the
  dispatch; a forbidden successful call is an immediate stop and a security finding.
- **Byte-verify.** Missing required edits or tests = it did not happen = re-dispatch.
- **Re-derive every line number** an agent cites. Briefs and graphs drift.
- **Zero graphify-first calls = process violation.**
- **CHECK HOW EVERY FILE WAS WRITTEN, NOT ONLY WHERE IT LANDED.** The effect-level compare proves
  scope; it cannot see method. For a codex builder, list every path its diff created or changed and
  confirm each was written by `apply_patch`: search its `command_execution` items for interpreter
  or redirect writes (`python`/`node` scripts, `tarfile`, `open(... 'w'`, `>`, `tee`, `cp` into the
  repo). A binary file in the diff is itself the red flag — `apply_patch` cannot produce one.
  Measured: nine builders wrote archives through an inline `tarfile` script, landed them in scope,
  and passed an audit that checked only scope and a green re-run.
- **A GREEN RE-RUN IS NOT ACCEPTANCE — prove the test CAN FAIL.** For each build, either the builder
  pasted its falsifier going RED for the reason its clause names, or you mutate a scratch COPY and
  watch it red yourself. Eight builds in that same wave re-ran green for the orchestrator while
  fabricating observations or comparing values to themselves; only the falsification lens caught
  them. Skipping this because the wave is large is exactly when it matters.
- **Audit your own instrument before trusting its verdict.** Count error events by parsed JSON
  `.type`, never by substring — a builder quoting evidence text that mentions `turn.failed` reads as
  an error to `rg`. Confirm the result key you grep for exists in that tool's output — the drivers
  report `setup_errors`, and a check for `validation_errors` reports every clean run as dirty.

**WHICH MODEL RUNS EACH ROLE IS ROUTED, NEVER TYPED (DL-329).** `.claude/skills/cascade/routing.py`
holds HYLLA §5's role table as data — planner Opus (tiered), falsification Sol in both phases, proof
Opus, builder Sol, investigate Opus, each with Opus as the declared fallback — and sets effort from the
record: ROUTINE vs RISKY (`risky: true`, or sizing past the complexity bound). `supervise.py` launches
every role through it. Change a dispatch at call time, never by editing the table:

```
CASCADE_ROUTE="builder=opus,plan_falsification=opus@high" supervise.py …   # environment
supervise.py --route all=opus --route build_falsification=sol …           # argument, wins
CASCADE_CODEX_EXHAUSTED=1 supervise.py …                                  # codex roles → fallback
CASCADE_PLANNER_FAMILY=openai supervise.py …                              # Sol/astra plan instead
supervise.py --fable PG-B7 --fable LI-CORE …                              # name non-root big plans
CASCADE_FABLE="PG-B7,LI-CORE" supervise.py …                              # same, from the environment
CASCADE_FABLE_SHARE=0.1 supervise.py …                                    # tighter big-planner cap
```

**The supervisor resolves the route, not the agent.** It reads `CASCADE_ROUTE` and `--route` in its
own process before launching, then passes the model and effort on the agent's command line. So it
does not matter that agents run headless in a RunDir or a mutation copy; they never read the variable.
Scope follows the shell: `--route` or `VAR=… supervise.py` is one run; `export CASCADE_ROUTE=…` holds
for every run in that shell until you `unset` it.

**Planners scale with the plan, and the expensive model is rare (DL-333).** The normal planner is Opus
5 at medium, one step up for a big-plan candidate (a cascade root, or an objective past 1100 characters)
and one for risky: medium / high / xhigh. **Big plans go to `claude-fable-5-1`** (medium, high on risky),
headless in a RunDir and never through the built-in Agent tool: every cascade root automatically, plus
the candidates YOU name with `--fable ID`. The supervisor lists the rest under `big_plan_candidates` in
its status — **read that list and decide**; nothing on a record predicts plan size except being a root.
`CASCADE_FABLE_SHARE` (default 0.2) caps the big planner's share of a run's planner launches, never
refusing the first. With `CASCADE_PLANNER_FAMILY=openai`, Sol plans tiered and astra takes only big AND
risky plans.

Claude models are pinned by full id, and Fable launches with `--fallback-model claude-opus-5`. A Fable
brief states the code is our own project. Every headless Claude run sets
`CLAUDE_CODE_DISABLE_REFUSAL_FALLBACK=1` — otherwise a refusal-classifier flag silently re-runs the turn
on Opus 4.8 — and pins the CLI's background helper to the run's own model (otherwise Haiku runs
silently). Each run is judged against `modelUsage` and `stop_reason` when it finishes:
- **ok** — exactly the routed model.
- **fell back** — Fable moved to Opus 5 by the CLI: accepted and marked.
- **failed** — a classifier refusal, an error, an unreadable log, no model: a planner, lens or
  investigate run retries ONCE on its declared fallback (the same model where the fallback is the
  primary, keeping a pinned effort); a builder is reported, never retried over its partial edits. No
  retry after an escalation, a usage limit, or once `--max-cycles` is draining.
- **escalate** — ANY model the route never declared, Opus 4.8 included: the node gets a
  `MODEL-ESCALATION` comment, nothing launches after it — no new work and no retry, even of a failure
  in the same poll — running jobs drain, and the supervisor exits 3. **Take it to the developer; do not
  re-run around it.** A usage limit drains the same way, exit 0.

`CASCADE_CODEX_EXHAUSTED` takes `1` or `0` and refuses anything else; a route with no declared effort,
an empty `@`, a role named twice, Fable on any role but planning, an unknown planner family, or a share
outside 0..1 refuses at startup.

A failed run is not a refuted plan: refutation still goes to repair. **A plan that came from a
fallback, ours or the CLI's, is marked `PLANNER-FALLBACK` on its record, and both its plan lenses then
run at xhigh with a brief that re-derives every anchor, edge, sizing figure and falsifier.**

**No trash, and nothing deleted that is not provably ours (DL-331–DL-333).** Supervised lenses and
planners work in SLOTS (`copies.SlotPool`): one fixed path per concurrent job, resynced before each job
so Cargo reuses that path's artifacts, deleted when the run ends — normally, on a signal, or on any
exception. Every agent's `TMPDIR` is a per-job dir deleted when the job ends. Slots, job temp dirs and
the run lock live under the declared scratch root (`CASCADE_SCRATCH_ROOT`, valid only with the marker
`reap.py init-root <path>` writes; the supervisor refuses to start without it). **One supervisor per
scratch root**: it holds `cas-supervisor.lock`, refuses to start while another holds it, and sweeps only slots
at start, never a manual `copies.py make` copy. Anything else that appeared in a temp root during the
run is listed under `tmp_left_for_human` and never deleted — an in-use lane and trash look identical.
Gate-dir sizes are reported against `CASCADE_GATE_BUDGET_GIB` (default 40).

An unknown role, model or effort REFUSES. A routed fallback states its model family on line 1.
**Every lens is issued its own mutation copy** (`copies.py`, methodology §6.3); for a manual Agent-tool
lens run `python3 -B .claude/skills/cascade/copies.py make <label>` first, name the path in the note,
and `copies.py remove <path>` after. Codex agents are reached through `run_sol.sh`, which is the
authority for the flag set — read it there rather than from a copy here.

**RENDER THE BRIEF, NEVER WRITE ONE.** `brief.py` emits the dispatch text from the record's own
bytes — objective, acceptance, validation_plan, paths, context_blocks — plus fixed boilerplate.
The record is graded by twins; a hand-authored brief is not, so retyping it inserts an UNGRADED
layer between the graded artifact and the work, and that layer drifts. It is also where a brief
acquires a sentence the lens can only agree with, which has already produced three convergent
false findings from one seeded premise.
The ONLY per-dispatch judgement is `--note`, stamped `ORCHESTRATOR NOTE — not part of the graded
record` so a reader can always separate it. **If a note restates acceptance, the record is wrong
and the record is what to fix** — the generator surfaces exactly that disagreement, because an
objective and an acceptance array that describe different work render side by side.

**`-c sandbox_workspace_write.network_access=true` IS MANDATORY ON EVERY SOL DISPATCH (DL-248).**
Without it the sandbox DENIES binding a local port, so every suite that stands up a fixture HTTP
server or needs a provider route reports a FALSE RED. **Measured:** a Sol run reported the workspace
suite with failures; the identical command on the identical tree outside the sandbox reported that
same suite fully green. Every failure was a sandbox artifact, and the orchestrator recorded two wrong
causes before re-running it. **The figures live in `docs/MVP_DECISIONS_LOG.md` DL-248** — an
append-only record, where a dated measurement stays checkable instead of rotting against a suite that
grows. **Executed accept-vs-control probe:** without the flag a
`socket.bind(('127.0.0.1', 0))` returns `PermissionError: [Errno 1] Operation not permitted`; with it,
`BOUND_OK`. `--strict-config` ACCEPTS the key, which is what proves it real rather than ignored.
The key is `network_access`, NOT loopback-only — it grants general egress to Sol's shell commands,
which already hold workspace write on the real tree, and `subagent_gate.py` does not apply to codex.
That cost was accepted deliberately in DL-248: a false RED from the lens that owns falsification is
the most expensive wrong answer this process produces.
**A SOL-REPORTED TEST RED IS STILL RE-RUN LOCALLY BEFORE IT IS REPEATED.** The flag removes one
cause of divergence; it does not make Sol's environment equal to yours.

**`-s workspace-write --add-dir <scratch root>/hylla-gate` IS LOAD-BEARING — without it Sol CANNOT RUN
CARGO AT ALL.** Sol executes under its own OS sandbox, whose writable root is the workspace; the
standing gate dir is outside it, so every cargo command dies on `EPERM` opening
`.cargo-build-lock` — including when nothing holds the lock, which makes it read like contention and
sends you hunting a phantom. **Measured twice in one session before the flags were found**: both runs
fell back to DERIVING their findings, and one worked around it by executing an already-built test
binary. Both sets of findings held when re-run — so the lens was never the problem, the sandbox was.
**Verified by executed probe at `codex-cli 0.150.1`:** with these flags a write to the gate dir
succeeds and `cargo nextest run -p hylla-model` runs its cases and reports them all passing.
`--add-dir` grants write alongside the workspace; `-C/--cd` is a DIFFERENT flag (it moves the working
root) — do not reach for it here.

**EXECUTED end-to-end at `codex-cli 0.147.0` (DL-209); re-derive flags against the installed CLI.**
`--ignore-user-config` is the isolation win — without it Sol inherits ALL of
`~/.codex/config.toml` (model, plugins, `[projects]` trust, every other MCP server); auth still
resolves from `CODEX_HOME`. `--ephemeral` persists no session files. `--strict-config` hard-fails on
an invalid config, which is fail-loud per §1. `project_doc_max_bytes=0` stops discovered `AGENTS.md`
files loading.

**TWO INTERACTIONS THAT KILL THE RUN — both measured, do not re-introduce:**
1. **Do NOT pass `-c mcp_servers.hylla_researcher.enabled=false` with these flags.** Under
   `--ignore-user-config` the user config is not loaded, so that `-c` MINTS a new
   `mcp_servers.hylla_researcher` table holding only `enabled` — no `command`, no transport —
   and `--strict-config` rejects it: `Error loading config.toml: invalid transport`. **Zero output,
   exit 0, silent empty result file.** The override is also unnecessary: `--ignore-user-config`
   already excludes every user-declared MCP server.
2. **`--skip-git-repo-check` is REQUIRED alongside `--ignore-user-config`**, because the ignored
   config is where `[projects]` trust lives. Without it: `Not inside a trusted directory and
   --skip-git-repo-check was not specified.`

**A THIRD KILLER: THE PROVIDER'S CYBERSECURITY FILTER, and it is silent in stderr.** A falsification
prompt that asks Sol to ENUMERATE ATTACK ROUTES against one of our own guardrails is refused —
measured 2026-08-26 on the `subagent_gate.py` allow-list droplet, twice, cut off mid-run at the same
point. `stderr` says only `Reading additional input from stdin...`; the real cause is in the JSONL as
`{"type":"error"}` and `{"type":"turn.failed"}` carrying *"This content was flagged for possible
cybersecurity risk."* **Always read those two event types before diagnosing a truncated run** —
`rc` and line count alone look identical to a timeout.

**THE FIX IS FRAMING, NOT A FLAG.** Ask the lens to VERIFY THAT A PROPERTY STILL HOLDS rather than to
BREAK IT: "confirm resolved-path equality still holds for each new entry, and that a same-named file
elsewhere is still refused" gets the same coverage as an attack enumeration and runs. Describe the
target as what it is — a workflow guardrail for our own automation, not a security product — because
an unexplained "gate" plus attack vocabulary is what trips the classifier.
*Falsifiable: a defensively-framed prompt on the same droplet also returning `turn.failed`.*

**NEVER add `--ignore-rules`** — it disables execpolicy `.rules`, i.e. it REMOVES a restriction; it
is not a context lever.
**Pin `CARGO_TARGET_DIR` on every Sol dispatch** or DL-167 recurs through the lens (a Sol run
already minted an unauthorized 3.7 GB dir).
**A Sol run that exits 0 with an EMPTY jsonl is a FAILED run, never a PASS** — always check
`wc -l` on the output and read stderr before interpreting silence.

**Extracting the verdict — the schema is NOT what you would guess.** `.item.item_type` is `null`;
text items are identified by `.item.type`, and the findings are in the LAST `agent_message` (the
earlier ones are the model narrating its plan). Verified against a real capture,
`docs/evidence/T0_PLAN_SOL_FALSIFICATION.jsonl`:

```
jq -rs 'map(select(.type=="item.completed") | .item | select(has("text")) | .text) | last' <out>.jsonl
```

**Do NOT reach for `| tail -n +5`.** It appears to work — it did on the capture above — but it skips
LINES, not MESSAGES, and only landed on the verdict because each of the four preamble messages
happened to be exactly one line. Executed counter-example: with a single two-line preamble it leaks
a preamble message, and with a longer one it TRUNCATES THE VERDICT'S OPENING FINDINGS. `-s` + `last`
is exact by construction.

Check `wc -l` first — 80+ lines means it ran; a 0-exit EMPTY file is a FAILED run, never a PASS.

**LAND THE VERDICT MECHANICALLY. NEVER RETYPE IT.**

```
python3 -B .claude/skills/cascade/sol_record.py --dir docs/cascades/<name> \
  --id <the QA twin node id> --jsonl <capture>.jsonl
```

**There is no evidence PATH to pass.** The verdict text is inlined on the node, and the capture is
named on it in a sentence carrying the capture's byte count and sha256 — a sentence cannot dangle,
so a reclaimed or moved capture leaves a record that still says what the stream was and what it
hashed to. `--evidence` is refused: it recorded an address and created its target after the node
write, so a failure between the two left a record pointing at a file that never appeared.

Sol runs read-only because it grades a tree it must not be able to edit, which strands its verdict
in a JSONL. An orchestrator who retypes it becomes a stenographer, and every finding lands in the
scarcest context in the wave. `sol_record.py` copies the verdict text verbatim and sets the outcome,
so no step exists where a summary can drift from what the lens said. It FAILS CLOSED and writes
nothing on an empty capture, a provider-flagged run, or a first line carrying no `VERDICT:` token —
a run that produced no verdict must never become a silent PASS.

`codex exec` DOES take `-s workspace-write`, so Sol could write its own outcome directly. It is not
given that today: the hook that confines Claude-family subagents does not apply to codex, so
workspace-write would hand an unconfined process write access to the whole tree to save one
deterministic script. Choose that deliberately, never by default.

**⚠ `-s workspace-write` IS ALREADY GRANTED ON EVERY SOL DISPATCH — IT HAS TO BE, OR CARGO CANNOT
RUN AT ALL — SO "NOT GIVEN THAT TODAY" IS ENFORCED ONLY BY THE PROMPT. STATE IT IN EVERY BRIEF:**

> **DO NOT WRITE, CREATE OR MODIFY ANY FILE UNDER `docs/`.** Your verdict is returned as TEXT and
> landed by a separate deterministic step. Writing a record yourself corrupts the state machine that
> consumes it. Write access exists for cargo artifacts and for falsifier mutations you restore.

**MEASURED 2026-09-01, and the damage was unrecoverable.** A falsification lens wrote its own
`*-build-qa-falsification.json` with `status: complete` and `verdict: refuted`. `sol_record.py` would
have written `refuted`/**`failed`** — terminal but RERUNNABLE. `complete` is terminal and FROZEN:
`set --field status` answers *"illegal transition complete -> failed. Legal: none — terminal"* and
`rerun` answers *"is 'complete', not 'failed'"*. **A QA twin that is `complete` also structurally
UNBLOCKS ITS DEPENDENTS**, so a refutation recorded that way opens the gate it exists to hold shut —
`check_nodes.py` catches the state but nothing can repair it. The only exit is minting a fresh round
under the same base id and letting the latest-round collapse discharge the frozen one.
**Do not hand-edit the JSON to tidy this** — records are writable only through `node.py`, and
reaching around that rule to fix a record destroys the property that makes the rule worth having.

**THE PROHIBITION IS NOT LENS-ONLY. IT BINDS BUILDERS TOO.** Claude-family builders reach `node.py`
through plain `Bash`, so the hook that confines them does not stop this either: a builder that runs
`node.py set`/`outcome` on its own target grades itself before either DL-213 twin has run, and
`complete` is terminal, so the node is frozen as self-certified.
**So put the clause in EVERY subagent brief, builder and lens alike, and say WHY:**

> **DO NOT WRITE, CREATE OR MODIFY ANY FILE UNDER `docs/` — INCLUDING VIA `node.py`.** Report your
> result as TEXT. **You do not record your own outcome and you do not set your own status**: a node
> that grades itself has no independent lens, and `complete` is terminal so the mistake cannot be
> undone.

**WHY THE BUILDER CASE IS WORSE THAN IT LOOKS.** A self-`complete`d BUILD node is what DL-213 exists
to prevent: build-QA must RUN, not merely exist, and `complete` is exactly the status that tells the
graph the droplet is done. `check_nodes.py` does catch it — it reports each twin `UNRUN … while its
target is complete` — so the state is VISIBLE, but visibility is not repair.

Keep the raw JSONL as a durable artifact outside model context; promote it into `docs/evidence/`
when it backs an accepted verdict. **The promotion is provenance, never the record** — the accepted
verdict already lives on the node as text, beside the capture's name, byte count and sha256, so a
promotion that never happens costs no evidence. The `cas_*_qa_falsification`
personas are the declared Opus FALLBACK for falsification (DL-332: falsification is OpenAI in both
phases), taken when codex is unavailable (exit 143 / `CODEX_EXHAUSTED`). `supervise.py` launches them
headless in a RunDir (`claude -p` with the API-key variables stripped, never `--bare`); a manual
dispatch uses the built-in Agent tool. Record lens and author families on line 1 — a same-family pair
is a caution for the reader, never a routing rule.

**Builder model, effort and write tools: HYLLA.md §5** (DL-318 — Sol via `codex exec`, MEDIUM
routine, HIGH on RISKY or complex, `apply_patch` only; the declared fallback is Opus LOW routine,
MEDIUM on RISKY).
The builder does NOT author its own size measurement — the planner sets it, plan-QA and build-QA
re-derive it. Treat a builder `BLOCKED` on the one-oracle rules — acceptance no single observable
serves, acceptance an inert change satisfies, cannot build and pass `clippy -D warnings` alone — as
a **planner/plan-QA defect to fix**, never as a builder failure to route around. Re-plan the
droplet; do not force it through.

**Before concluding a model cannot do a job, exhaust flags, settings, and prompt structure**
(dev-ruled 2026-08-07). Writing off a model without searching the configuration space proves
nothing — and matters doubly for fusion, where it discards an arm of a comparison.

## 6. Failure handling

**Authority: §8 (failure states, droplet vs plan-level) and §9 (the blocker-failure re-QA
invariant). Read them there.** `failed` is first-class: failed nodes stay visible in position with
ancestors marked — never delete a node to make a tree look clean.

**THE REPAIR ROUND IS THE MOST DEFECTIVE PHASE IN THIS METHOD — authority is §9.1, and these four
steps are YOURS, not a planner's.** Measured across three cascades: 74%, then 79-82%, then **100%**
of round-2 BLOCKING findings landed on text the round-1 REPAIR created or half-applied. Before you
dispatch a repair, and again before you re-grade:

1. **RECONCILE THE TWO VERDICTS FIRST.** Proof and falsification land in separate arrays and nothing
   compares them, so a round can close with one lens's false SUPPORTED cancelling the other's true
   BLOCKING. Enumerate every oppositely-asserted claim, adjudicate AT BYTES, record it. Both
   contradictions measured so far had one shape: **a lens sampling one call path and asserting a
   universal.**
2. **REQUIRE THE REPAIR TO RANGE OVER EVERY FIELD, not the field the lens quoted** — `title`,
   `objective`, `acceptance`, `validation_plan`, every `context_blocks[].label`, in that record AND
   every record naming the same symbol. State this in the repair brief.
3. **A REPAIR-MINTED DROPLET GETS ITS OWN LENS ROUND** against a brief that knows it exists. It is
   new material, and the two defect classes no checker can catch — byte-false PREMISES — landed on
   exactly these droplets both times.
4. **RE-DERIVE CROSS-SEGMENT EDGES FROM THE TREE AFTER EVERY REPAIR, never from a planner's edge
   list** — a concurrently-repairing sibling can mint a droplet the list predates, and you inherit
   the gap silently.

**AND CHECK THE `-rN` BRIEF BEFORE DISPATCHING IT.** A rerun twin that carries the failed twin's
`objective` and `acceptance` grades against a brief that does not know what the repair changed.
**Read the minted `-rN` record and confirm its brief describes the CURRENT tree** — the tool is not
your oracle for this.

## 7. Close

1. `cas_closeout` per coherent unit — intent match, clean tree, real `cargo xtask ci` re-run,
   commit-message draft, follow-ups.
2. **You** commit. Conventional `type(scope): message`, subject line only, ≤~72 chars.
3. `graphify update .` after EVERY commit.
4. One full quiet-tree gate at the end of the coherent code wave — see
   `HYLLA.md` §2.1 for the exact pre-push recipe. Then push (standing-authorized) and
   pin CI to that exact SHA.
5. `cas_retro` at cascade close — reads audit rows plus the durable node records and proposes
   method deltas.
6. **Persist node records on EVERY transition** — status change, comment, outcome — not only at
   plan-close and cascade-close, or live failure history vanishes. The closes are validation
   CHECKPOINTS, not the write points. Layout and schema: `docs/cascades/FORMAT.md`. Validate with
   `python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/<name>`. Without the records,
   retro has nothing to compare the audit against.
   **Five `.md` node tables remain LEGACY-IN-PLACE** (`cg-rename`, `d2-5`, `d2-alpha`, `emb2`,
   `self-loop-guard`); `t0-eviction`'s `.md` is a pointer. Convert one only when you next touch it — never in a
   sweep.

## 8. Stop conditions

Stop and ask the developer for: a design fork the docs cannot resolve · a hard blocker · a
destructive or outward-facing action outside the approved flow · a QA verdict needing a human
ruling. **WF-4 G12 is a mandatory stop and major handoff — never auto-advance past it.**
