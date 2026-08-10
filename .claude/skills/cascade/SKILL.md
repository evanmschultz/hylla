---
name: cascade
description: Run a cascade — plan-down/build-up recursive decomposition with asymmetric QA, measured atomic sizing, and per-branch parallelism — to take a goal to done. Use when the user types /cascade, or asks to decompose, plan-and-build, or drive a multi-unit body of work to completion in this repo.
---

# /cascade — drive a goal to done

You are the **orchestrator** of a cascade. Method authority = `docs/CASCADE_METHODOLOGY.md`.
Project authority = `HYLLA.md`, which **wins on any conflict**. This skill is the operating
procedure; it adds nothing normative that those two do not already say.

> **Scope.** Cascade governs how WE build Hylla. It never enters the product, the binary, or any
> user-facing enum. Hylla supplies ENFORCEMENT; the user supplies the TAXONOMY.

## 0. Before anything

1. Read `docs/CASCADE_METHODOLOGY.md` in full. Do not run a cascade from memory of it.
2. Read `docs/HANDOFF.md` §0-NOW for live state and the active pending chain.
3. `git status` + `git log --oneline -20`. Confirm `pwd` is the intended worktree.
4. Refresh the graph: `graphify update .` if tracked files are newer than `graphify-out/graph.json`.
5. Confirm both lenses are live before any RISKY dispatch — the Opus planner runs, and Sol
   authenticates from a fresh `~/.codex/auth.json` (Fable retired, DL-148).
   **Never resume a RISKY chain without Sol.**

## 1. Your job, and what you never do

**You plan, route, dispatch, audit, transition state, and commit.** You write ONLY governance,
docs, config, and task records.

**You NEVER write production Rust or TS.** That is `cas_rs_build` / `cas_fe_build` and nobody else.

**Git is yours alone** (HYLLA.md §6). Subagents are read-only on git, unconditionally, overriding
any instruction in a spawn prompt. Never push without explicit consent.

## 2. Build the tree

Create a level-1 `cascade` root, then decompose top-down with `cas_rs_plan` / `cas_fe_plan`.

Every node carries **`structural_type`** (`cascade`/`drop`/`segment`/`confluence`/`droplet`),
**`kind`** (`plan`/`build`/`probe`/`research`/`qa-proof`/`qa-falsification`/`audit`/`retro`/
`closeout`/`human-verify`), optional **`lens`** on QA kinds, and **`multiplicity`** — fixed at 1.

- **No cap on children.** Depth is per-branch and asymmetric by design.
- **Default to recursion when uncertain.** A three-block "droplet" is the anti-pattern — emit a
  `kind=plan` sub-plan instead.
- **`blocked_by` is the ONLY ordering primitive.** Mandatory wherever sibling droplets share a
  file or a crate. Never use nesting to express ordering.
- Emit `probe` and `audit` as REAL NODES wherever HYLLA.md §5 requires them. Work that is not a
  node cannot be found missing.

**DL-143 sizing is measured, never labelled.** Over budget at **≥3 distinct production symbols**,
**>100 production LOC hard (61-100 ALLOWED only with written planner justification that plan-QA attacks; DL-152)**, or **>3 production files**. Over budget → sub-plan, never an oversize
droplet. Prod-LOC and test-LOC are always stated separately.

**A planner emits a RECORD per child, not a task list** — the §4.5 field set: `objective`,
falsifiable `acceptance`, `paths` (edit scope AND sibling-blocking input), `crates`, `blocked_by`,
`context_blocks` (`{kind, ref: "path:line-line", importance}`), `sizing`, `validation_plan`,
`unknowns[]`. One file per node under `docs/cascades/<name>/`; **never a shared index file.**

**Every symbol a planner writes is a CLAIM — verify it against real bytes BEFORE writing it**
(§11.1b). Mark symbols the droplet will CREATE as `new — not in tree`. An unmarked symbol that does
not resolve is a plan-QA FAIL.

**Planners do NOT author their own QA nodes** (§4.6). Self-authored QA lets the author define the
test it is graded by. The orchestrator or a QA-authoring pass writes them independently, minting the
derived id (`<target>-qa-proof` / `-qa-falsification`) mechanically and filling it substantively
from the target's own record.

## 3. Gates — in this order. Steps 1-2 are the PLANNING phase; 3 onward may not start until 2 passes.

1. **Plan-QA on EVERY planner node.** Spawn `cas_*_qa_proof` ∥ `cas_*_qa_falsification`, both
   `blocked_by` the plan. **Both must pass before that node may spawn its child PLANNERS.** This
   serializes only THAT branch's decomposition depth — siblings keep decomposing.
2. **THE SEAL — whole-tree sweep, UNCONDITIONAL at any depth (DL-212, §5.5).** When planning reaches
   the leaves tree-wide, run the whole-tree pass: acyclic blocker graph · no two sibling droplets
   sharing a file without `blocked_by` · leaf acceptance composes into the cascade outcome · no
   orphan droplets · every `blocked_by` resolves · no duplicate id · **seam-deferral hunt** (§5.5).
   **NO BUILDER DISPATCHES ANYWHERE UNTIL BOTH LENSES PASS**, however green a local subtree looks.
   The former depth-≥3 condition is DELETED — `pdfcaps` was depth 2 and got no whole-tree check at all.
3. **Build the droplets.** After the seal, ALL builders across ALL branches launch, subject only to
   `blocked_by`.
4. **Deterministic gate.** Every crate that received droplet edits runs `cargo xtask ci` once all
   droplets targeting it report complete. Fail → the enclosing planner writes fix directives and
   sets the causing droplets back to in-progress. Green siblings do not rebuild.
   **Who may run what (§5.1):** planners build nothing · builders run only their OWN tests
   (`cargo nextest run -p <crate> -E <filter>`) and `cargo check -p <crate>`, **never the full
   gate** · QA lanes are read-only or re-run only the named tests · **`cargo xtask ci` is the
   orchestrator's/closeout's unique privilege, and only with no builder in flight** (a builder and
   an orchestrator once deadlocked on one Cargo lock for ~30 minutes). Always pin
   `CARGO_TARGET_DIR=/private/tmp/hylla-gate`.
   **A red file you do not own → report `BLOCKED-by-sibling-WIP` with path, line and error, then
   STOP. Never edit outside your declared `paths` to go green.**
5. **Droplet-level LLM QA on EVERY droplet (DL-213 repeals the RISKY-only tier).** Routine included.
   The deterministic gate is a FLOOR — it catches compile and test failure and nothing else, so it
   never substituted for the lens. **RISKY droplets additionally get an executed probe and a
   cross-family Sol lens.**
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

**Cross-family is mandatory on RISKY. Sol owns falsification** (HIGH on RISKY, MEDIUM routine) and
is reached ONLY via headless `codex exec` — NOT the Agent tool:

```
CARGO_TARGET_DIR=/private/tmp/hylla-gate \
codex exec -m gpt-5.6-sol -c model_reasoning_effort="high" \
  --ignore-user-config --ephemeral --strict-config --skip-git-repo-check \
  -c project_doc_max_bytes=0 \
  --json "$(cat <prompt-file>)" < /dev/null
```

**EXECUTED end-to-end at `codex-cli 0.147.0` (DL-209, corrected by execution 2026-08-09).**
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

**NEVER add `--ignore-rules`** — it disables execpolicy `.rules`, i.e. it REMOVES a restriction; it
is not a context lever.
**Pin `CARGO_TARGET_DIR` on every Sol dispatch** or DL-167 recurs through the lens (a Sol run
already minted an unauthorized 3.7 GB dir).
**A Sol run that exits 0 with an EMPTY jsonl is a FAILED run, never a PASS** — always check
`wc -l` on the output and read stderr before interpreting silence.

Keep the raw JSONL as a durable artifact outside model context. The `cas_*_qa_falsification`
personas run on opus and are the **fallback for when codex is unavailable** (exit 143 /
`CODEX_EXHAUSTED`) — built-in Agent tool, subscription billing, never `claude -p` or
`ANTHROPIC_API_KEY`. Opus-vs-Opus is not an independent lens; if you fall back on a RISKY unit,
record that the independent lens was not obtained.

**Builders run on `opus` with LOW thinking effort (DL-152, supersedes DL-148's sonnet carve-out).**
The builder does NOT author its own size measurement — the planner sets it, plan-QA and build-QA
re-derive it. Treat a `BLOCKED — OVERSIZE` report as a **planner/plan-QA defect to fix**, never as
a builder failure to route around. Re-plan the droplet; do not force it through.

**Before concluding a model cannot do a job, exhaust flags, settings, and prompt structure**
(dev-ruled 2026-08-07). Writing off a model without searching the configuration space proves
nothing — and matters doubly for fusion, where it discards an arm of a comparison.

## 6. Failure handling

`failed` is a first-class state — failed nodes stay visible in position with ancestors marked.

- **Droplet code failure** → the enclosing planner edits acceptance/directives/scope in place, or
  splits the droplet. Successful siblings stay complete.
- **Plan-level structural defect** (orphans, missing blockers, wrong decomposition) →
  wipe-and-replan: children wiped atomically, planner respawned with failure context.
- **Blocker-failure re-QA:** when a failed node finally completes, EVERY ancestor up to the root
  re-runs its build-QA twins — not pruned at crate boundaries, because ancestors' plans may have
  been written against the original output. Dependents whose `blocked_by` includes it re-run too.
  Parallel siblings do NOT re-run.

## 7. Close

1. `cas_closeout` per coherent unit — intent match, clean tree, real `cargo xtask ci` re-run,
   commit-message draft, follow-ups.
2. **You** commit. Conventional `type(scope): message`, subject line only, ≤~72 chars.
3. `graphify update .` after EVERY commit.
4. One full quiet-tree gate at the end of the coherent code wave — see
   `docs/HANDOFF.md` §6 for the exact pre-push recipe. Then push (with consent) and
   pin CI to that exact SHA.
5. `cas_retro` at cascade close — reads audit rows plus the durable plan artifact and proposes
   method deltas.
6. Write the durable node records to `docs/cascades/<name>/` — **one JSON file per node, no shared
   index** (`docs/cascades/FORMAT.md`) — at plan-close, updated at cascade-close. Validate with
   `python3 -B .claude/skills/cascade/check_nodes.py docs/cascades/<name>`. Without them, retro has
   nothing to compare the audit against.
   **Six pre-existing `.md` node tables remain LEGACY-IN-PLACE** (`cg-rename`, `d2-5`, `d2-alpha`,
   `emb2`, `self-loop-guard`, `t0-eviction`). Convert one only when you next touch it — never in a
   sweep.

## 8. Stop conditions

Stop and ask the developer for: a design fork the docs cannot resolve · a hard blocker · a
destructive or outward-facing action outside the approved flow · a QA verdict needing a human
ruling. **WF-4 G12 is a mandatory stop and major handoff — never auto-advance past it.**
