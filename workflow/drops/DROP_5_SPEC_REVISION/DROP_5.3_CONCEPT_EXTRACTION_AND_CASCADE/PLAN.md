# DROP_5.3 — Concept extraction LLM-driven + bottom-up cascade ORDER + code-project docs ingest

**State:** planning
**Blocked by:** 5.2 (5.2 in build phase 2026-05-12; 5.3 SKETCH can author in parallel per dev-confirmed 2-at-a-time concurrency; plan/build phase blocks on 5.2 close)
**Paths (expected):** `SPEC.md` (worktree root; markdown-only amendments)
**Packages (expected):** —
**PLAN.md ref:** `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` → 5.3 row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-12
**Closed:** —

## Scope

Amend `SPEC.md` to land concept-extraction LLM-driven semantics + bottom-up topological cascade ORDER + code-project docs as named scopes + re-review cadence per `POLYGLOT_GDD_DESIGN_NOTES.md` Part IV. Specifically:

- **§4.11 reframe** — from "auto-create" framing to LLM-driven concept extraction + periodic re-review cadence. Concepts are emitted by LLM during enrichment, not pattern-matched on AST.
- **§4.1 `algo_metadata` JSON field** — every node carries an `algo_metadata` object pointing to the algorithm registry entry that produced its enrichment. Re-review version dimension (when the algorithm version updates, marked nodes are re-review candidates).
- **§6.3 bottom-up topological cascade ORDER** — explicit invariant: enrichment walks the dep-graph bottom-up (leaves → roots); cascade-walks-ancestors-only invariant (a node's enrichment context includes ONLY its dep-ancestors, never its descendants).
- **§6.6 code-project docs as named scopes** — README.md / CHANGELOG.md / docs/*.md / CONTRIBUTING.md as enrichment scopes within a code project (separate from the code-corpus path; concept-edges may cross between them).
- **NEW §4.X re-review cadence** — consumer-configurable lane registered as a sub-axis (5.2's `capability_tier.review_cadence` keypath; SHAPE defined HERE in 5.3 as the object schema).
- **`summary_policy.doc_files` rule** (§1.2.4.5 NEW) — the rule that 5.2 registered as keypath-pending-rule.

Source-of-truth input: `POLYGLOT_GDD_DESIGN_NOTES.md` **Part IV** (primary) + Part IX.2 (re-review cadence) + Part XVII.6 (cross-ref discipline mandate — 5.3 anchors to forthcoming §1.1.17 / §7 where dispatch/scheduling is described, does NOT define them).

Cross-sub-drop boundaries (per OWNERSHIP_CONTRACT.md §1):

- **Concept-node identity fields** (`slug`, `aliases`, `external_refs`) — OWNED BY 5.6. 5.3 defines the extraction-lane fields (`algo_metadata`, `confidence`, `review_cadence`); 5.6 defines the identity-lane fields.
- **Algorithm registry entry shape** — OWNED BY 5.6. 5.3 defines `algo_metadata` as a POINTER to registry entries; 5.6 defines what the entries themselves look like.
- **Concurrent execution model** — OWNED BY 5.7. 5.3 owns cascade ORDER (the dep-graph traversal direction); 5.7 owns EXECUTION (ready-queue scheduler, goroutine pool, multi-tenant dispatch). When 5.3 SPEC text describes dispatch/scheduling/concurrency paths, it anchors to forthcoming §1.1.17 / §7; it does NOT define them. See OWNERSHIP_CONTRACT.md §6.

Deferred to later sub-drops within DROP_5 (NOT in 5.3 scope):

- Concept canonical-ID hybrid mechanism + slug + alias table + external-ontology grounding → 5.6.
- Algorithm registry deep detail (`internal/algoregistry/` package shape, version lifecycle, replay semantics) → 5.6.
- Concurrent enrichment execution (ready-queue scheduler, goroutine pool sizing, back-pressure) → 5.7.
- Decision-maker LLM pattern for non-code corpora (decision-maker LLM that chunks docs/papers before enrichment dispatch) → 5.7.
- `[concepts.<id>]` config storage layer → 5.5.

## Planner

<Filled by the planner subagent in Phase 1. SKETCH.md authored first (Phase 0; mirrors DROP_5.1 + DROP_5.2 pattern); planner then promotes design decisions into droplets.>

## Notes

<Optional. Cross-droplet decisions, library choices made during planning, deferrals to later drops, explicit YAGNI rulings, anything the planner wants reviewers to know but that doesn't belong inside a droplet row.>

The single-droplet-vs-multi-droplet decision will be made at SKETCH §12 + planner Phase 1, likely single-droplet per DROP_5.1.1 + DROP_5.2.1 precedent.
