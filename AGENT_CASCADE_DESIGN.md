# Hylla — Agent Cascade Design

Concept source for the cascade workflow hylla runs in MD-only mode. Adapted from upstream design work in Tillsyn and kept local + hylla-flavored so this repo is self-contained while Tillsyn is still being built. When Tillsyn ships its coordination runtime and hylla adopts it, the operational sections below get superseded by runtime enforcement; the conceptual sections stand.

This doc describes **why** the cascade has the shape it does. The **how** (per-drop file lifecycle, phase order, spawn contract) lives in `workflow/drops/WORKFLOW.md`. Project rules live in `CLAUDE.md`. Drop-tree index lives in `PLAN.md`.

---

## 1. Thesis

The cascade is only a *cascade* if every drop decomposes into progressively smaller drops until the work is an **atomic minion** — a droplet a builder model can finish in one shot, touching one file (or a tight cluster of one file + its tests), landing a few blocks of real change.

A flat one-planner-six-units-one-builder-each shape is **not** a cascade. It is a more-expensive, better-structured semi-formal-reasoning loop. The cascade earns its name only when:

1. **Planners call planners.** A level-1 planner writes directives for level-2 planners, which spawn level-3 planners, and so on until the leaves are droplets.
2. **Descent gates on plan-QA.** A level never descends until its own plan-QA twins pass. A bad plan at level 1 is caught before level 2 spawns.
3. **Leaves are focused.** Builder work is droplet-sized — one file + its tests, a few blocks of change. Cheap enough to retry on failure, small enough that a failure doesn't invalidate a whole drop's context.
4. **Failure is local.** A broken droplet invalidates one droplet's worth of context, not a whole drop. The planner above it patches the specific droplet and retries.
5. **Audit is immortal.** Every edit a planner makes to a failed or in-flight droplet is retained. The final droplet at completion may not match its first draft — both must be inspectable.

Granularity is not the goal. **Bounded blast radius + parallel extraction + retry-cheap leaves + reviewable audit trail** are the goals. Granularity is the enabler.

---

## 2. Droplet — The Atomic Unit

A **droplet** is the cascade's atomic build unit. The smallest piece of work assigned to a builder agent.

### 2.1 Shape (Soft Targets)

- **Target**: one source file + its co-located test file. A few blocks of real change. Typically ≤ ~80 LOC net, excluding imports and test setup.
- **Soft ceiling**: ~200 LOC net change and ~3 files. Not a hard wall. The planner uses these as guidance; if a droplet would blow past, the planner should first try to decompose, and if that genuinely doesn't work, mark the droplet with a justification and ask the orchestrator for permission to keep it oversized.
- **Metadata required on every droplet** (declared inline in the drop's `PLAN.md` Planner section):
  - `paths []string` — exact files the droplet writes to
  - `packages []string` — Go packages the droplet compiles under
  - `blocked_by []string` — sibling/ancestor droplets this one waits on
  - `acceptance` — behavior-level assertions, not implementation sketch
  - `state` — `todo` / `in_progress` / `done` / `blocked`

### 2.2 Droplets Are Sub-Package

**Droplets are smaller than a Go package.** A single package (e.g., `internal/ingest`, which may hold many files) holds many droplets. Two droplets targeting different files in the same package share one compile and one `mage checkPkg <pkg>` run.

Today's rule:

- **Droplets**: sub-package, file-scoped or tight-file-cluster-scoped.
- **Planner nodes**: at package level and above (one planner per package is the current baseline).
- **LLM QA** (plan-QA + build-QA): at package level and above. There is no LLM QA below the package.
- **Automated QA** (`mage checkPkg`-class build+test): at package level — one pass covers every droplet that targeted that package.
- **Droplets sharing a package**: serialize with explicit `blocked_by` between them. A package is a single compile unit; parallel builders on the same package would trip over each other's test runs.

### 2.3 Irreducible Droplets

Some droplets cannot be split: a single function signature change rippling through one file, a single SQL migration, a single template edit. The planner marks these with `irreducible: true` in the `Notes` field of the droplet row, and plan-QA validates the claim. Planners default to decompose; irreducibility is the exception, not the escape hatch.

---

## 3. Role & Model Bindings

Starting values for hylla. Configurable later if data justifies tuning.

| Role                     | Model   | Edits Code? | Scope                                          |
|--------------------------|---------|-------------|------------------------------------------------|
| Planner                  | sonnet (opus at L1 if budget allows) | No | Writes directives for children, authors PLAN |
| Plan-QA (proof)          | opus    | No          | Verifies evidence completeness of plan         |
| Plan-QA (falsification)  | opus    | No          | Attacks plan for missed cases / bad blockers   |
| Builder (droplet)        | sonnet  | **Yes**     | Implements one droplet                         |
| Build-QA (proof)         | sonnet (opus if droplet is high-risk) | No | Verifies completed sub-tree against acceptance |
| Build-QA (falsification) | sonnet (opus if droplet is high-risk) | No | Attacks completed sub-tree for integration gaps |

**Rationale**:

- Planning + QA is where judgment concentrates — opus for plan-QA, sonnet (opus by exception) for builders + build-QA. Cost flows to where judgment matters most.
- Builders run sonnet during initial dogfood. If sonnet over-performs and haiku becomes a candidate, we test and promote.

---

## 4. QA Placement

Three QA surfaces. None run at the droplet level.

### 4.1 Package-Level Build+Test (Automated, Not LLM)

Every Go package that received droplet edits runs one `mage checkPkg <pkg>` pass after **all droplets targeting that package** have reported complete. No LLM. No judgment. Pass/fail is deterministic.

- **Pass**: package is green. The enclosing planner node's build-QA (§4.2) runs next.
- **Fail**: enclosing planner node ingests the failure output, identifies which droplet(s) caused it, writes fix directives to those specific droplets, sets them back to `in_progress`. Siblings already green do not re-build. Repeat until the package is green.

### 4.2 Planner-Level Build-QA (LLM, Proof + Falsification)

Once all direct children of a planner node are complete AND their package build+test gates are green (§4.1), the planner node's **build-QA twins** run:

- `build-qa-proof` — verifies the claimed behavior of the completed sub-tree is supported by the actual diff + tests.
- `build-qa-falsification` — attacks the completed sub-tree for integration gaps, contract drift, missing edge-case coverage.

Twins run in parallel. Both must pass before the planner node itself reports complete up to *its* parent.

### 4.3 Plan-QA (On Every Planner Node)

When any planner node is created (at any level), the orch spawns two plan-QA children: `plan-qa-proof` and `plan-qa-falsification`, both opus. Both block on the planner's output (the plan).

- **Before descent.** The planner node cannot spawn its child planners (or child droplets) until both plan-QA twins pass.
- **Parallel within a node.** Proof and falsification run concurrently against the same plan output.

### 4.4 Second Plan-QA Sweep — Global L1 Re-Check

When the plan-building pass reaches the leaves (final droplets written into the tree) AND the total tree depth under any level-1 drop is **≥ 3**, a **second plan-QA pass** runs with full visibility into the constructed tree rooted at that level-1. It checks:

- Blocker graph is acyclic.
- No two sibling droplets share a `paths` or `packages` entry without an explicit `blocked_by`.
- Acceptance criteria at the leaves actually compose into the level-1 drop's stated outcome.
- No orphan droplets (every droplet leads to the drop's outcome).

Threshold is depth ≥ 3 for now. Tunable later.

### 4.5 Why No Droplet-Level LLM QA

Droplets are too small to QA meaningfully in isolation. Correctness at the droplet level is either trivially satisfied against the acceptance criteria or obviously wrong — `mage checkPkg <pkg>` catches the second case. LLM QA at this level pays full cost for near-zero signal. QA moves up to where integration actually happens.

---

## 5. Nesting Model

### 5.1 Convention-Enforced Recursion

In MD-only mode, nesting is enforced by the planner + plan-QA discipline:

- Every planner node at depth `d < max_depth` writes directives for child planners OR for droplets, never both in the same node.
- Every droplet node is a leaf. A droplet never has children.
- Descent at any level gates on that level's plan-QA twins (§4.3).

`workflow/drops/WORKFLOW.md` and `workflow/drops/_TEMPLATE/PLAN.md` encode it. When Tillsyn's coordination runtime ships and hylla adopts it, this becomes runtime-enforced via templates and dispatcher.

### 5.2 Cycle — Down Then Up

The cascade constructs top-down and completes bottom-up.

**Down**: L1 planner → plan-QA pass → spawn L2 planners → each L2 plan-QA pass → spawn L3 planners or droplets → ... until every branch terminates in droplets.

**Up**: droplets complete → package-level build+test green (§4.1) → parent planner's build-QA twins pass (§4.2) → parent planner reports complete to its parent → that parent's build-QA twins pass → ... until the L1 drop's own build-QA passes and the drop reports complete.

### 5.3 Depth Is Driven By Domain, Not A Constant

There is no "cascade must be N levels deep" rule. A trivial drop may stay at depth 2 (drop → droplets, if only one package is touched). A complex feature release may reach depth 5. The rule is: **if a planner node's output contains more than one Go package OR more than one distinct domain concern OR more than ~10 droplets, it must decompose into child planners instead of emitting droplets directly**.

---

## 6. Failure Handling

### 6.1 `failed` Is A Real State

The droplet state model is `todo` / `in_progress` / `done` / `failed` / `blocked`. Failed droplets stay in their position in the tree (not moved, not deleted) so the planner above can edit them in place.

### 6.2 Planner Edits In Place

When a droplet fails and its package build+test goes red:

1. The enclosing planner node (the one whose children contain the failed droplet) re-engages.
2. The planner ingests failure output (from the droplet's latest `BUILDER_WORKLOG.md` round + the package gate output).
3. The planner edits the failed droplet's acceptance, directives, `paths`, or splits it into two droplets.
4. The failed droplet transitions `failed` → `in_progress`; the builder re-runs.
5. Siblings that succeeded stay complete. They do not rerun unless their `paths` or `packages` intersect with the edited droplet — in which case the plan-time `blocked_by` should already have serialized them (§7).

---

## 7. Blocker Failure — Re-QA Invariant

When a node `A` fails and gets edits from its planner, the edits may change the assumptions `A`'s ancestors relied on. After `A` finally completes, the cascade runs mandatory re-QA sweeps.

### 7.1 Ancestor Re-QA (Primary)

Every ancestor planner node from `A`'s parent up to the L1 drop re-runs its **build-QA twins** (both proof + falsification). The twins verify the ancestor's claimed outcome still holds given `A`'s revised behavior.

**Scope**: all the way up to L1. Not pruned at package boundaries — even ancestors that share no `paths`/`packages` with the edited droplet run build-QA re-check, because ancestor planners' **plans** may have been written against `A`'s original output, not just its code.

### 7.2 Dependent Re-QA (Edge Case)

Nodes `D` with `D.blocked_by` including `A` that have already completed re-run their build-QA twins once `A` finally passes.

**This case should be rare.** Under correct `blocked_by` semantics, `D` should not have reached completion while `A` was in `failed` or post-failure-edit states — `D` would have been blocked from starting. The case opens only when:

- `A` initially completed successfully.
- `D` started and ran against `A`'s output.
- `A`'s ancestor re-QA (§7.1) later found `A` incorrect, reopening `A`.
- `A` got edited, completed again with different behavior.

In that narrow window, `D` already used `A`'s old output; `D`'s build-QA twins must re-verify against `A`'s new output.

### 7.3 Parallel Sibling Non-Invalidation

Siblings `B` with no `blocked_by` linkage to `A` — parallel by construction — do not re-run QA when `A` is edited. They share neither paths nor packages with `A` (enforced at plan-QA time, §4.4), so their correctness is independent of `A`'s revised behavior.

### 7.4 Cost Acceptance

Re-QA cost is real. It is the price of in-place planner edits with audit retention instead of throwing away and rebuilding. The cascade accepts the cost because the alternative — full-subtree rebuild on every failure — is strictly more expensive.

---

## 8. Audit Trail

Every edit a planner makes to an in-flight or failed droplet must be retained. The history is inspectable — operators look back at "what was the first draft of this droplet versus what actually shipped."

### 8.1 What Must Be Retained

- Every revision to a droplet's `acceptance`, `paths`, `packages`, `blocked_by`, or directives.
- Every state transition (visible in `git log -- workflow/drops/DROP_N_<NAME>/PLAN.md`).
- Every QA round (durable round-suffix files for plan-QA; durable append-round files for build-QA).
- Every builder round (durable append-round file).

### 8.2 Storage — Git-Tracked MDs

The on-disk audit trail for per-drop work lives under `workflow/drops/DROP_N_<NAME>/`, git-tracked, flowing to `main` via the drop's PR merge.

- **Round-suffix files** (plan-QA): `PLAN_QA_PROOF.md` (round 1) → `PLAN_QA_PROOF_R2.md` (round 2) → `PLAN_QA_PROOF_R3.md` → … One file per round.
- **Append-round files** (builder + build-QA): single file per role, each round appends a `## Droplet N.M — Round K` heading. Plan-phase findings use `## Plan — Round K`.

**Never `git rm`** any of these files. Audit trail integrity is load-bearing. See `workflow/drops/WORKFLOW.md` § "File Lifecycle" for the full table.

### 8.3 `_BLOCKERS.toml` — Sibling Blocker Ledger

Every dir with more than one immediate child (sub-drop or droplet) carries a `_BLOCKERS.toml` file declaring `blocked_by` between those immediate children. Scope is **immediate children only** — cross-level blockers ride on the parent-close-waits-for-child rule.

In MD-only mode, `_BLOCKERS.toml` is a coordination hint — the orchestrator and planner consult it; discipline is human/LLM-enforced. When Tillsyn's runtime dispatcher arrives, the file becomes the one-shot migration source: each `[[blockers]]` row loads into the runtime `blocked_by` field. Migration is two-step — regenerate the TOML from `PLAN.md` (always truth) first, then load.

Format / schema lives in `workflow/drops/WORKFLOW.md` § "`_BLOCKERS.toml` — Sibling Blocker Ledger."

---

## 9. Cascade Tree — Side-By-Side Example

Two level-1 drops under one project. `DROP_0` blocks `DROP_1`. `DROP_0` is a domain-parallel scaffold (no shared packages, no shared paths). `DROP_1` is a sequential feature release (each L3 package consumes the package below via `blocked_by`).

Legend:
- `P` = planner node. Plan-QA twins implicit on every `P`.
- `BQ` = build-QA twins at a planner node.
- `•` = droplet (builder). Package build+test gate implicit per package.
- `═══▶` = cross-drop or intra-drop `blocked_by`.

```
════════════════════════════════════════════════════════════════════════════════
DROP 0 — PLATFORM SCAFFOLD            ║  DROP 1 — FEATURE RELEASE
3 depths, package-parallel            ║  4 depths, package-sequential
                                      ║  blocked_by: DROP 0  (cross-drop, below)
════════════════════════════════════════════════════════════════════════════════

L1  DROP 0  (P + plan-QA)             ║  L1  DROP 1  (P + plan-QA)
     │                                 ║       │
     │                                 ║       L2  feature-strategy
     │                                 ║            (P + plan-QA)
     │                                 ║            plans package order
     │                                 ║            │
     ├─ L2  pkg-logger     ──┐         ║            │
     │   (P + plan-QA)       │         ║            ├─ L3  pkg-domain-entity
     │   │                   │         ║            │   (P + plan-QA)
     │   └─ L3 droplets:     │ parall  ║            │   │
     │      • pkg-scaffold   │ no pkg  ║            │   └─ L4 droplets:
     │      • config-bind    │ overlap ║            │      • entity-struct
     │      • unit-tests     │ no path ║            │      • value-helpers
     │   BQ twins            │ overlap ║            │   BQ twins
     │                       │         ║            │
     ├─ L2  pkg-config     ──┤         ║            ├─ L3  pkg-service-layer
     │   (P + plan-QA)       │         ║            │   (P + plan-QA)
     │   │                   │         ║            │   [blocked_by: pkg-domain-entity]
     │   └─ L3 droplets:     │         ║            │   │
     │      • TOML-parser    │         ║            │   └─ L4 droplets:
     │      • validator      │         ║            │      • core-method-1
     │      • defaults       │         ║            │      • core-method-2
     │   BQ twins            │         ║            │      • bounded-hook
     │                       │         ║            │   BQ twins
     └─ L2  pkg-storage    ──┘         ║            │
         (P + plan-QA)                 ║            └─ L3  pkg-adapter
         │                             ║                (P + plan-QA)
         └─ L3 droplets:               ║                [blocked_by: pkg-service-layer]
            • schema-ddl               ║                │
            • migrations               ║                └─ L4 droplets:
            • conn-pool                ║                   • adapter-in
         BQ twins                      ║                   • adapter-out
                                       ║                BQ twins
  (L1 BQ twins roll up L2s)            ║
                                       ║       (L2 BQ twins roll up L3s)
                                       ║  (L1 BQ twins roll up L2)

             │
             │ ═══[blocks]═══▶  DROP_1
             │
```

### 9.1 Parallelism Read

- **DROP_0** L2 children (`logger`, `config`, `storage`) have **no shared `packages`** and **no shared `paths`**. The orch can spawn their planners in parallel, their droplets in parallel (within package boundaries — one package build gate per L2), and QA twins in parallel.
- **DROP_1** L3 chain (`domain-entity → service-layer → adapter`) is strict `blocked_by`. The orch must serialize. Within each L3, droplets targeting that single package serialize via implicit intra-package `blocked_by` — they share compile (§2.2).

### 9.2 Plan-Time Blocker Rules (validated by plan-QA §4.4)

- Every sibling pair with overlapping `paths` has an explicit `blocked_by` between them.
- Every sibling pair with overlapping `packages` has an explicit `blocked_by` between them.
- No blocker cycles anywhere in the tree.

---

## 10. MD-Only Mode (Today) → Runtime Mode (Future)

### 10.1 MD-Only Mode (Today)

- Hand-apply §2-§7 rules via `workflow/drops/WORKFLOW.md` + `workflow/drops/_TEMPLATE/`.
- Track droplet metadata in `workflow/drops/DROP_N_.../PLAN.md` Planner section rows.
- Plan-QA + build-QA twins are manually-spawned subagents per the orchestrator's per-phase checklist.
- **Parallel spawn today**: the orch spawns non-blocked sibling subagents concurrently via multi-tool-call `Agent` invocations. Blocker graph is authored at plan time and honored at spawn time.
- Failed-droplet audit: orch records every planner edit in the drop's `BUILDER_WORKLOG.md` under a `## Droplet Edits` subsection (or via in-place edits visible in `git log -- DROP_N_<NAME>/PLAN.md`).

### 10.2 Runtime Mode (Future, when hylla adopts Tillsyn's coordination runtime)

When Tillsyn ships its coordination runtime and hylla wires in:

- The runtime template encodes `child_rules` so every planner node automatically spawns its plan-QA twins on creation.
- `paths` / `packages` / `blocked_by` / `acceptance` move from MD rows to first-class action-item fields.
- The dispatcher enforces descent-gates-on-plan-QA (§4.3), bottom-up completion (§5.2), blocker-failure re-QA invariant (§7), and parallel spawn honoring the blocker graph.
- `_BLOCKERS.toml` becomes the one-shot migration source — regenerate from `PLAN.md`, then load.

The MD layer remains the audit trail substrate even after runtime adoption — the runtime indexes it, doesn't replace it.

---

## 11. Metrics (Forward-Looking)

Per-droplet, per-planner-node, per-drop metrics are worth collecting once the cascade has run a handful of drops. Initial catalog:

### 11.1 Per-Droplet

- **Build-green rate** — percentage of droplets that pass `mage checkPkg <pkg>` on first builder attempt.
- **Builder-retry count** — how many times a droplet was re-dispatched after a failed gate.
- **Planner-edit count** — how many times the planner edited the droplet's description/acceptance/paths between attempts.
- **Actual LOC delta** — vs. the soft ~80 LOC target.
- **Actual file count** — vs. the soft ≤3 file ceiling.
- **Builder model + time-to-completion + token cost.**

### 11.2 Per-Planner-Node

- **Plan-QA pass rate** — does the plan survive plan-QA on first shot, or does it need revision?
- **Plan-QA round count** — if plan fails, how many revision cycles until pass?
- **Build-QA pass rate** — does the completed sub-tree survive build-QA?
- **Droplet count per planner** — are planners over-decomposing (too many trivial droplets) or under-decomposing (bloated droplets)?

### 11.3 Per-Drop

- **Total cost** — by model tier.
- **Total time-to-completion.**
- **Re-QA frequency** — how often does §7 ancestor re-QA fire? Signals plan-quality at the top of the tree.
- **Parallelism extraction rate** — actual parallel spawns divided by the theoretical maximum the blocker graph permits.
- **Blocker-cycle detection count** — how many cycles did plan-QA catch before they shipped?
- **Path/package conflict count** — missing `blocked_by` between siblings that share paths or packages.

We are **not** instrumenting this yet. When hylla has accumulated 3+ closed drops, this becomes a refinement target.

---

## 12. Cross-References (Local Only)

- `CLAUDE.md` — project rules, agent bindings, evidence sources, build verification, Go development rules.
- `PLAN.md` — drop-tree index (one row per level_1 drop).
- `workflow/drops/WORKFLOW.md` — per-drop file lifecycle, phase order, agent spawn contract, restart recovery.
- `workflow/drops/_TEMPLATE/` — drop scaffold (PLAN.md, BUILDER_WORKLOG.md, CLOSEOUT.md).
- `REFINEMENTS.md` — drop-aggregated usage findings.
- `HYLLA_FEEDBACK.md` — drop-aggregated Hylla self-use ergonomic / search-quality issues.
