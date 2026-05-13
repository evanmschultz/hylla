# DROP_5.7 — Concurrent-by-construction invariant + execution model + concurrency tuple sub-axes

**State:** planning
**Blocked by:** 5.3 (5.7's §7 Execution Model anchors to 5.3's §6.3 cascade ORDER; 5.3 must land first per dev-confirmed 2026-05-12 sequencing)
**Paths (expected):** `SPEC.md` (worktree root; markdown-only amendments) + `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` (extend §6 with operation-path enumeration if SKETCH author discovers additional paths)
**Packages (expected):** —
**PLAN.md ref:** `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` → 5.7 row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-12
**Closed:** —

## Scope

Amend `SPEC.md` to land the **concurrent-by-construction** invariant + execution model + multi-tenant dispatch + DB concurrency contract + 3 new tuple sub-axes. This sub-drop is the canonical-source author for ALL concurrency-related SPEC text. Subsequent sub-drops (5.4 / 5.5 / 5.6) and post-DROP_5 drops cross-reference §1.1.17 / §7 — they do NOT duplicate or override.

Source-of-truth inputs:

- `POLYGLOT_GDD_DESIGN_NOTES.md` **Part XVII** — canonical design content (concurrent-by-construction invariant text, execution model section, multi-tenant model, decision-maker LLM pattern, DB concurrency contract, 3 tuple sub-axes, back-ingest forward-pointer). Authored 2026-05-12 by orchestrator after dev-confirmed hybrid pattern.
- `workflow/drops/DROP_5_SPEC_REVISION/RESEARCH_PARALLELIZATION.md` — current Hylla gap analysis (structural fully sequential; enrichment serial-with-correct-dep-ordering; no doc path).
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` — 5.7 owns concurrent-by-construction + execution model + decision-maker LLM + multi-tenant + DB concurrency + 3 tuple sub-axes per §1.

Specifically authors:

- **NEW §1.1.17 invariant — "Concurrent-by-construction"**. Six falsification sub-clauses (a-f from Part XVII.1):
  - (a) first-ingest 100k-LOC > 10min on commodity 16-core
  - (b) incremental 100-file PR > 3min on same hardware
  - (c) level-by-level serial behavior (ready-queue MUST dispatch as soon as deps satisfied, regardless of level)
  - (d) DB write path that serializes writes when batching is safe
  - (e) parallel ingest not ≥ 50× serial baseline (relative invariant for hardware-aging)
  - (f) goroutine holding lock across LLM call, DB call, or network call (locks SHORT + FINE-GRAINED)
- **NEW §7 "Execution Model" section** with 5 sub-sections per Part XVII.2:
  - §7.1 Ready-queue scheduler (dispatch as soon as deps satisfied)
  - §7.2 Goroutine pool sizing + back-pressure (default `min(NumCPU * 2, 16)`; per-tenant cap; per-algo cap)
  - §7.3 Decision-maker LLM pattern for non-code corpora (DM-LLM → unit boundary detection → ready-queue dispatch)
  - §7.4 Multi-tenant dispatch model (per-tenant goroutine quota; weighted-round-robin per `dispatch_priority`; tenant isolation)
  - §7.5 DB concurrency contract (StoragePort impls MUST support concurrent read AND write; batching MUST NOT block reads)
- **§3.1.3 tuple sub-axis additions** (open-registry append per 5.2's §3.3) — **5 sub-axes total per dev-confirmed 2026-05-12 5.3-C8 distribution**:
  - `capability_tier.concurrency_max` (int 1-256; default `min(NumCPU * 2, 16)`)
  - `capability_tier.dispatch_priority` (int 1-100; default 50)
  - `scope_binding.tenant_id` (str; unset = single-tenant CLI mode)
  - `scope_binding.visibility_allow` (list of visibility tags: `public` / `internal` / `unclassified`; default `[public, internal, unclassified]` = open-world; Hylla-org "public-info" use case sets `[public]`)
  - `scope_binding.visibility_deny` (list of visibility tags; default empty)
- **Ingest-mode CLI arg integration** (5.3 owns the arg + heuristic dispatch; 5.7 owns the concurrent classifier execution semantics). Multi-tenant model includes per-tenant ingest-mode overrides + per-tenant known-public/known-internal list overrides.
- **Multi-form version pinning compatibility note** (cross-ref to 5.2's §8.1 artifact_allow + version_pin shape; multi-tenant + multi-artifact + concurrent-resolution coherence).
- **Back-ingest forward-pointer** (XVII.5 — NOT MVP; future capability; tuple shape supports without schema change).
- **Cross-ref discipline mandate confirmation** (XVII.6 — 5.7 SKETCH author extends OWNERSHIP_CONTRACT.md §6 with any additional operation paths discovered during authoring).

Deferred to later sub-drops (NOT in 5.7 scope):

- `[tuples.<id>]` config storage for the 3 new sub-axes (`concurrency_max`, `dispatch_priority`, `tenant_id`) → 5.5 (config cascade layer).
- Per-tenant algo registry scoping (algorithm visibility filtered by tenant) → 5.6 (algo registry deep detail).
- Concept canonical-ID per-tenant scoping → 5.6.
- Read replicas (DGraph cluster leader/follower model) → POST-MVP.
- Back-ingest builder (the future drop that implements back-ingest itself) → POST-MVP (5.7 only writes the forward-pointer).

## Planner

<Filled by the planner subagent in Phase 1. SKETCH.md authored first (Phase 0; mirrors DROP_5.2 pattern); planner then promotes design decisions into droplets.>

## Notes

<Optional. Cross-droplet decisions, library choices made during planning, deferrals to later drops, explicit YAGNI rulings, anything the planner wants reviewers to know but that doesn't belong inside a droplet row.>

The single-droplet-vs-multi-droplet decision will be made at SKETCH §12 + planner Phase 1. Likely single-droplet (one SPEC.md diff in one builder pass, mirroring DROP_5.1.1 + DROP_5.2.1 precedent) but the SPEC additions are substantial (§1.1.17 invariant + §7 Execution Model section with 5 sub-sections + 3 tuple sub-axes + multi-form version pinning note + back-ingest forward-pointer + cross-ref mandate confirmation) — planner may choose multi-droplet split if QA-failure-locality benefits outweigh single-pass coherence.
