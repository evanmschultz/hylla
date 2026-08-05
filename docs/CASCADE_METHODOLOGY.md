# CASCADE_METHODOLOGY.md

> **REINSTATED 2026-08-04 (DL-142), deliberately.** This document was deleted by `06b64cd8`
> ("purge Go-era tree and stale docs") on 2026-07-07, and its final committed version at
> `b866b04a` already carried a deprecation banner naming "LEAN + Workflow-driven mode" as its
> successor. That deprecation was regretted; the successor it named is itself now superseded.
> This is a REWRITE of the recovered 585-line Go-era document, not a restoration — Rust
> toolchain, current model policy, graphify-first, and the DL-143…147 rulings applied.
>
> **SCOPE — load-bearing.** Cascade governs how WE build Hylla. It does **NOT** enter the
> product, the binary, or any user-facing enum, and it is never imposed on users. A
> marketplace-optional workflow is the only shipping path contemplated.
> **Hylla supplies ENFORCEMENT; the user supplies the TAXONOMY.**
>
> `HYLLA.md` wins on any conflict with this file.

## 1. The spine — plan down, build up

**Plan top-down, build bottom-up.** Planning starts at the highest level and decomposes
recursively into drops, segments, and finally atomic droplets. Building inverts: the smallest
droplets land first, integration nodes follow once their inputs are green, higher-level
deliverables emerge from underneath.

This is not waterfall. Every level has its own QA, every level can fail and trigger a
wipe-and-replan, and recursion depth is bounded only by atomic sizing.

**No cap on children at any level.** Two children or twenty, whatever the work needs. The only
hard constraint is atomic-droplet sizing (§3). When work exceeds the budget, the planner emits a
`kind=plan` sub-plan child instead of an oversize `build` child, and the sub-plan recurses with
its own planner. **Multi-level decomposition is the norm.** A three-block "droplet" is the
anti-pattern — emit a sub-plan and let a sub-planner decide whether it is really three blocks or
two sub-plans of one to two blocks each. **Default to recursion when uncertain.**

**The tree is ASYMMETRIC by design.** Depth is per-branch, never uniform. A shared type or
helper that several siblings need is emitted as a SHALLOW leaf (often 1–2 blocks), and the deeper
branches that consume it carry `blocked_by` edges to it. Meanwhile an unrelated sibling may
recurse several levels further. Planners decompose to where each branch's atomicity actually
bottoms out. **Cross-branch ordering is ALWAYS `blocked_by` — never artificial nesting, never
forced serialization.**

## 2. Parallelism is per-branch, not per-phase

The descent gate (§5) serializes **one branch's depth**. It never serializes the tree.

Concretely, all of these run concurrently across code-independent branches:

1. Sibling sub-planners dispatch **in parallel** — decomposition fans out across siblings; only
   each branch's own depth waits on that branch's plan-QA.
2. Plan-QA pairs run **in parallel up the tree** — many nodes' proof+falsification twins in
   flight at once across different branches.
3. A node's builders launch **as soon as THAT node's plan-QA is green**, even while a sibling
   subtree is still decomposing. Builds gate per-subtree, never on a global "planning done"
   barrier.
4. Build-QA pairs run in parallel up the tree the same way.
5. Planners, plan-QA, builders, and build-QA can **ALL** be in flight simultaneously.

The only two ordering constraints are `blocked_by` (real code dependency) and the per-node gates.
**The orchestrator's job is to keep every unblocked node of every kind moving at once.**

## 3. Atomic sizing is MEASURED, not labelled

"Small enough for one shot" is operationalized as a COUNT so planners and plan-QA apply the same
test instead of trusting a self-assigned label.

A **code block** is one new/changed top-level production symbol (type, function, method) OR one
cohesive same-purpose edit cluster. A new type, a new helper, and a rewrite of a *different*
function are SEPARATE blocks, never folded under one label.

**Budget (DL-143, tighter than the Go-era doc's 80 LOC):**

> A `build` droplet is OVER BUDGET at **≥3 distinct production symbols**, **>60 production LOC**,
> or **>3 production files**. Over budget becomes a `kind=plan` sub-plan, never an oversize
> droplet. Tests are excluded from the symbol count but stated separately.

**Enforcement is what makes this load-bearing:**

- Before emitting a droplet, the planner COUNTS distinct new/changed production symbols and
  estimates diff size.
- **plan-qa-falsification RE-DERIVES the count from the droplet's own spec and FAILS the plan on
  any over-budget droplet.** It never accepts the planner's sizing label on faith.
- **On any plan AMENDMENT it re-measures EVERY droplet, not just the changed one** — a sibling's
  stale budget claim does not survive a plan edit.
- **plan-qa-proof STATES prod-LOC and test-LOC SEPARATELY** (`d3_writer: ~90 prod + ~120 test ✗
  SPLIT`) so the estimate is auditable.
- **"One coherent concern" / "a single cohesive function" / "a non-separable unit" is NOT an
  exception.** A droplet adding a whole new symbol plus its full test suite is almost always over
  budget and splits: symbol + 1–2 happy-path tests as one droplet, edge/table tests as a
  follow-on.

*Why this exists:* twice observed in dogfood — a planner labels a multi-symbol droplet "one
non-separable unit," QA estimates low and accepts the label. A 340–460-LOC batch and a
~150-LOC/4-symbol droplet would both have been caught by a discrete symbol count plus a stated
prod-vs-test breakdown.

## 4. Vocabulary (DL-146)

Three fields. One axis, two modifiers. `role` is DROPPED — it is derivable from `kind`.

### 4.1 `structural_type` — UNIVERSAL across domains

Where a node sits in the flow, independent of what work it is. The metaphor is water, not code,
which is why it transfers to literature and fiction unchanged.

| value | meaning | rule |
|---|---|---|
| `cascade` | the whole level-1 tree of work | MUST be level-1 |
| `drop` | one vertical decomposition step below level-1 | level-2+ |
| `segment` | a parallel stream within a drop | may recurse |
| `confluence` | a merge point where streams rejoin | MUST have non-empty `blocked_by` |
| `droplet` | atomic unit, finishes in one shot | MUST have zero children |

**Levels are zero-indexed and the PROJECT is level 0.** Level 0 is named for vocabulary and
multi-project framing but is **not modeled as a node** — cascades are level-1 roots with no
parent. A confluence is a synthesis chapter as readily as an integration commit.

### 4.2 `kind` — per-domain CLOSED set

Closed *within* a domain (so plan-QA can attack misclassification), extensible *across* domains.
Our code domain:

`plan` · `build` · `probe` · `research` · `qa-proof` · `qa-falsification` · `audit` · `retro` ·
`closeout` · `human-verify`

- `probe` and `audit` are kinds **so plan-QA can attack their ABSENCE.** HYLLA.md §5 requires an
  executed probe on every RISKY unit and a full tool-call audit; work that is not a node cannot
  be found missing.
- `retro` is a cascade-end pass reading the **audit data** — which agents underperformed, how, and
  what the process should change. This is the feedback loop that keeps the methodology improving
  rather than ossifying.
- **DROPPED:** `commit` (illegal twice — §6 makes git orchestrator-only, and DL-140 bans the
  haiku commit agent), `refinement`/`discussion` (`docs/DEFERRED.md` does that job), `design`.
  The Go-era doc's four QA kinds collapse to two.

Other domains swap the set. Literature might use `extract` / `corroborate` / `synthesize`.

### 4.3 `lens` — optional modifier on QA kinds

`a11y` · `visual` · `security` · `perf`. Same agent, different attack angle. This is what the
dropped `role` axis was really encoding on FE nodes.

### 4.4 `multiplicity` + fusion strategy

How many independent attempts a node gets. **FIXED AT 1 for Hylla development.** User-settable in
the product; the field the divergent-agent research track exercises (DL-147). Code wants *the*
correct implementation and has an oracle to check it; creative domains want K candidates and a
fusion step.

## 5. QA placement (DL-143 — hybrid by risk tier)

**The rule, and the reason it is not universal:** code has a **deterministic leaf oracle**
(`cargo xtask ci`). That is the ONLY reason droplet-level LLM QA can be tiered rather than
mandatory.

### 5.1 Deterministic gate (no LLM)

Every crate that received droplet edits runs `cargo xtask ci` after all droplets targeting it
report complete. Pass/fail is deterministic.

- **Pass** → the enclosing planner node's build-QA runs next.
- **Fail** → the enclosing planner ingests the output, identifies the causing droplet(s), writes
  fix directives, sets them back to in-progress. Siblings already green do not rebuild.

### 5.2 Planner-level build-QA (LLM, proof ∥ falsification)

Once all direct children are complete AND their deterministic gates are green, the planner node's
**build-QA twins** run in parallel. Both must pass before the node reports complete upward.

### 5.3 Plan-QA on EVERY planner node

When any planner node is created at any level, two plan-QA children are created:
`qa-proof` and `qa-falsification`, both `blocked_by` the plan.

**Descent gate — per branch, not per tree.** A planner cannot spawn its child planners or
droplets until both its plan-QA twins pass. **This serializes only THAT branch's depth** — sibling
branches decompose, plan-QA, build, and build-QA fully in parallel (§2).

### 5.4 Droplet-level QA — RISKY only

Routine droplets are gated by `cargo xtask ci` alone. **Any droplet flagged RISKY gets its own
proof ∥ falsification pair plus an executed probe**, per HYLLA.md §5.

*Rationale:* dogfood found droplet-level LLM QA pays full cost for near-zero signal — but that
finding depends on the deterministic oracle. Risk-tiering keeps §5's protection exactly where it
was earned.

### 5.5 Second plan-QA sweep — global re-check

When planning reaches the leaves AND tree depth under a cascade is **≥3**, a second plan-QA pass
runs with full visibility into the constructed tree. It checks: blocker graph is acyclic · no two
sibling droplets share a file without an explicit `blocked_by` · leaf acceptance criteria compose
into the cascade's stated outcome · no orphan droplets.

### 5.6 Domain caveat — research cascades INVERT this

Literature/research has **no deterministic leaf oracle**. Every leaf needs grounding
verification, so QA density inverts: the pair sits ON the droplet. See `docs/ARTICLES.md` E1.

## 6. Asymmetric verification — proof ≠ falsification

Two structurally different passes, **not duplicate reviewers**, run in **separate parallel
contexts** so neither inherits parent hindsight.

- **QA Proof** — *"is the claim supported?"* Evidence completeness, reasoning coherence, trace
  coverage. Plan-proof checks decomposition, the parallelization graph, and acceptance
  well-formedness. Build-proof checks acceptance conformance and claim-vs-diff alignment.
- **QA Falsification** — *"can the claim be false?"* Counterexamples, alternate traces, hidden
  dependencies, contract mismatches, YAGNI pressure. Plan-falsification attacks over- and
  under-decomposition, missing/excess `blocked_by`, untestable acceptance, and tree
  misclassification. Build-falsification attacks claim-vs-code drift, silently dropped acceptance
  criteria, and parent-contract mismatch.

Both must PASS. A failed proof OR falsification re-routes: `kind=plan` failures wipe children
atomically and respawn the planner with synthesized failure context; `kind=build` failures respawn
the build with findings injected.

**Cross-family is mandatory on RISKY (DL-140).** Same-family review has a proven blind spot —
2026-08-04, two consecutive Opus QA passes over the same handoff, and round 2 refuted round 1 AND
found a false root cause round 1 had passed over. Sol owns falsification; never run falsification
on the same family as the builder.

## 7. `blocked_by` — the ONLY ordering primitive

Planners set `blocked_by` at creation on every child depending on a sibling. A child cannot start
while anything in its `blocked_by` is incomplete or failed.

**Planners MUST set static `blocked_by` whenever sibling droplets share a file or a crate.**
plan-qa-falsification attacks missing `blocked_by` as a primary risk. This is the fan-out
enabler: it lets the cascade go as wide as the lock graph allows and serialize only where
necessary.

## 8. Failure handling

**`failed` is a first-class state.** Failed nodes stay in position, visible, with ancestors
marked as having a failed descendant.

**Planner edits in place.** The enclosing planner ingests failure output, edits the droplet's
acceptance/directives/scope or splits it in two, and the droplet re-runs. Successful siblings stay
complete.

**Wipe-and-replan** is reserved for plan-level structural defects (orphaned droplets, missing
blockers, wrong decomposition) — children are wiped atomically and the planner respawns with
failure context. Not for droplet-level code failures.

**Parent-children-complete is an always-on invariant.** A parent cannot be complete while any
child is incomplete, failed, or blocked. Recursive, not relaxable.

## 9. Blocker-failure re-QA invariant

When a node `A` fails, gets edited, and finally completes:

- **Ancestor re-QA (primary).** Every ancestor from `A`'s parent to the cascade root re-runs its
  build-QA twins. **Not pruned at crate boundaries** — ancestors' *plans* may have been written
  against `A`'s original output, not just its code.
- **Dependent re-QA (rare edge case).** Completed nodes whose `blocked_by` includes `A` re-run
  their build-QA. Only reachable when `A` completed, `D` ran against it, `A` was later reopened,
  and `A` completed again with different behavior.
- **Parallel siblings do NOT re-run.** Siblings with no `blocked_by` linkage share neither files
  nor crates with `A` (enforced at plan-QA time), so their correctness is independent.

Re-QA costs real tokens. It is the price of in-place edits with audit retention; full-subtree
rebuild on every failure is strictly more expensive.

## 10. Agents and models

Agents carry the `cas_` prefix and live in `main/.claude/agents/` (DL-144). Per-agent `tools:`
allowlists enforce role separation: **planners never edit code; builders never spawn agents; QA
agents read and verify but never edit.**

Model policy is **HYLLA.md §5 and nowhere else** (DL-140, amended by **DL-148** 2026-08-05).
Two changes DL-148 makes that matter here:

- **Fable is retired.** Planning is Opus (high thinking) AND an independent Sol HIGH review —
  still two lenses, never one. Vary THINKING LEVEL, not model family, to match task weight.
- **`sonnet` is authorized for builders — but ONLY under cascade sizing, and that is not a
  loosening, it is a bet on this methodology.** A correct droplet IS 1–2 code blocks (§3), so a
  small model is the right tool. The bet only holds if the sizing holds, which makes the builder's
  **`BLOCKED — OVERSIZE`** flag load-bearing: a droplet exceeding 1–2 blocks must be REFUSED and
  reported, never absorbed. An oversize droplet reaching a builder is a **planner or plan-QA
  defect**, and the flag is how it gets found. A builder that quietly stretches to finish hides
  exactly the failure §3's measured sizing exists to catch. Haiku and luna remain banned outright.

**Isolation deviation, stated honestly (DL-144):** cascade's original isolation rule required
`claude --bare` bundles with zero inherited context. `cas_*` agents ship as built-in agent files,
which **inherit project context by design**. The isolated path lands later as a named unit;
`hylla-harness` already implements it (`adapters/claude.rs`, `spawn.rs` `env_clear()`) but is
wired into nothing, and its `--bare` guarantee rests on a 2026-07-12 prose note against CLI
2.1.207 while we run 2.1.221. That unit must include a real-binary sentinel canary.

## 11. Evidence ordering — GRAPHIFY-FIRST

Per HYLLA.md §7: `graphify query` / `path` / `explain` to LOCATE, then read real bytes. Graph
augments, never replaces bytes. Then rust-analyzer LSP + `rg`/Read; external semantics via primary
pinned-version docs.

**Hylla is the PRODUCT — never the agents' code-understanding tool.** This inverts the Go-era
doc's "Hylla mandate," which predates Hylla being the thing under construction.

Line numbers from any source — graph, handoff, or dispatch brief — are **hints to re-derive, not
facts.** Two dispatches on 2026-08-04 found real line drift in briefings that were otherwise
accurate.

## 12. State, audit, and retro

**Tree state (DL-145):** built-in Task tools drive execution and give the developer a live view;
`docs/cascades/<name>.md` holds the durable node table (kind, structural_type, `blocked_by`,
acceptance), written at plan-close and updated at cascade-close.

**Audit:** HYLLA.md §5's full tool-call audit is mandatory before accepting any delegated result.
Agent summaries and self-reported "Tools Used" sections are claims to CHECK, never the audit
source. Known coverage asymmetry, stated rather than implied: built-in subagents are
hook-capturable (`PreToolUse`/`PostToolUse` fire inside subagents carrying `agent_id`); headless
`claude -p` runs its own hooks in its own process; `codex exec` is outside Claude Code's hook
surface entirely. The latter two are convention-enforced via `--output-format stream-json` into
durable JSONL.

**Retro:** the cascade-end `retro` node reads the audit rows plus the durable plan artifact and
asks which agents underperformed, how, and what should change. **This is why the markdown record
exists — without a durable plan artifact there is nothing to compare the audit against.**

## 13. Provenance

- **Plan-down-build-up spine, asymmetric QA, re-QA invariant, worked example, failure handling** —
  recovered from the Go-era `CASCADE_METHODOLOGY.md` at `b866b04a` (585 lines), which itself
  merged the retired `AGENT_CASCADE_DESIGN.md` (2026-04-18).
- **Section 0 certificate shape** — Ugare & Chandra, *Agentic Code Reasoning* (arXiv 2603.01896,
  Meta, 2026-03-04), with two extensions: Evidence and Unknowns as first-class fields, plus an
  adversarial falsification pass the paper does not include.
- **Measured-not-labelled sizing** — 2026-05-22 dogfood, tightened to 60 LOC by DL-143.
- **Cross-family lensing** — DL-140, 2026-08-04.
- **DL-142…147** — this session's rulings.

The Go-era doc cross-referenced a `WIKI.md § Cascade Vocabulary` that does not exist in this
repo; §4 above is the authored replacement and is canonical here.

## 14. What is NOT yet evidenced

Stated plainly, per HYLLA.md §1 comms rigor:

- The Rust-era progression table (reactive-droplet overhead per cascade) does not exist yet. The
  Go-era five-cascade table is **not** evidence for this toolchain.
- Cross-family lensing rests on ONE incident. `docs/ARTICLES.md` B3 specifies the control arms
  needed before it can be claimed.
- Token cost, wall-clock, subagent failure/retry rates, and escalation rates per cascade are
  **unmeasured**.
- No cascade has yet been run under this document.
