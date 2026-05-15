# DROP_5.6 — Concept canonical-ID + shadow implementation + algorithm registry deep detail

**State:** planning
**Blocked by:** 5.5 (closed 2026-05-15 — `models.<algo_id>` keypath family + tool-keyed cascade namespace are live in §3.1.X; 5.6 commits the algorithm-registry detail that the cascade stores values for)
**Paths (expected):** `SPEC.md` + `POLYGLOT_GDD_DESIGN_NOTES.md` (worktree root; markdown-only amendments)
**Packages (expected):** — (no Go code in DROP_5)
**PLAN.md ref:** `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` → 5.6 row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-15
**Closed:** —

## Scope

Amend `SPEC.md` to land the three remaining design-notes axes that have not yet absorbed into SPEC:

- **§4.10 hybrid concept canonical-ID** — Hylla-internal slug as primary key + alias table as searchable secondary index + optional `external_refs` field as forward-pointer to ontology grounding (Wikidata / DBPedia / Schema.org / domain-specific ontologies). Concept-node identity remains Hylla-owned; external grounding is consumer-opt-in metadata, not a join key.
- **§4.2 concept-node shape additions** — `slug`, `aliases`, `external_refs` predicate fields land on the concept node alongside existing fields. Schema diff captured against current SPEC concept-node shape.
- **§4.3 algorithm registry deep detail** — `internal/algoregistry/` package shape (interface boundary, registration mechanism, instantiation by `algo_id`), version lifecycle (`algo_id`, `algo_version`, retired-but-replayable invariant), replay semantics (deterministic re-application against stored `algo_metadata`), three concrete `relation_kind` algorithm examples grounded in `POLYGLOT_GDD_DESIGN_NOTES.md` Part X.
- **NEW §-slot for shadow-graph implementation** — DGraph predicate-prefix-per-shadow strategy (e.g. `shadow_alpha.field` vs `shadow_beta.field` discriminator). App-layer overlay fallback for whenever predicate-prefix isolation is impractical. "Validate-at-first-shadow-impl-drop" caveat carried forward as forward-pointer; this drop does NOT yet ship the implementation, only the contract.
- **§1.1.18+** — invariant(s) emerging from 5.6 scope, pinned by planner at SKETCH time per DROP_5 PLAN.md "§1.1.X invariant slot reservation" table.

Source-of-truth inputs:

- `POLYGLOT_GDD_DESIGN_NOTES.md` **Parts V, IX, X** — canonical design content (V = concept canonical-ID hybrid; IX = shadow-graph impl + predicate-prefix recommendation; X = algorithm registry pluggability + replay semantics).
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` — 5.6 owns §4.10 + §4.2 additions + §4.3 algo registry deep detail + shadow-graph §-slot. Cross-cuts to verify during planning: 5.5's `models.<algo_id>` cascade keypath family stores algo registry config; 5.3's §4.11 concept-extraction LLM-driven flow references concept canonical-ID; 5.4's `trust.algo_provenance_allowlist/denylist` tuple sub-axes reference algorithm provenance from this registry.
- `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` — container §1.1.X slot table (§1.1.18+ reserved for 5.6).
- Current `SPEC.md` state post-5.5 close — every cross-reference must be checked against the latest SPEC, not pre-5.X snapshots.

After 5.6 closes: DROP_5 has every design-notes axis absorbed except the 5b retroactive cleanup items tracked in OWNERSHIP_CONTRACT.md. Container-level QA pass follows.

## Planner

<Filled by `go-planning-agent` in Phase 1. Expected shape: single droplet `5.6.1` matching the 5.1.1 / 5.2.1 / 5.3.1 / 5.4.1 / 5.5.1 / 5.7.1 SPEC-amendment precedent, OR a small droplet set if the planner judges concept canonical-ID + shadow + algo registry too divergent to land in one builder round. Planner decides; orchestrator does not pre-bind shape.>

## Notes

<Filled during planning. Expected content: §1.1.X invariant pins, cross-drop reference audit (5.3 §4.11 / 5.4 trust axes / 5.5 cascade keypath), explicit YAGNI rulings (e.g. ontology integration deferred past MVP), deferrals to 5b retroactive or future drops, library choices for algo-registry package shape.>
