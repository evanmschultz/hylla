# DROP_5.2 — Tuple sub-axes expansion (N-axis open registry)

**State:** planning
**Blocked by:** 5.1 (done 2026-05-12; kind taxonomy now defined in SPEC §6.2)
**Paths (expected):** `SPEC.md` (worktree root; markdown-only amendments)
**Packages (expected):** —
**PLAN.md ref:** `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` → 5.2 row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-12
**Closed:** —

## Scope

Amend `SPEC.md` to expand the 5-axis tuple model into an **N-axis open registry** per `POLYGLOT_GDD_DESIGN_NOTES.md` Part XIII. Specifically:

- **§3.1.3 expansion**: tuple model graduates from fixed 5-axis (scope_binding, capability_tier, trust, embedding, ingestion) to **open registry** with named sub-axes under each top-level axis. Backward-compatible — existing 5-axis consumers keep working; new sub-axes are additive.
- **New sub-axes under `scope_binding`**: `kinds_allow` / `kinds_deny` (kind-filter using the 5.1 taxonomy), `language_allow` / `language_deny` (language-filter from the 12 MVP + 8 post-MVP set).
- **New sub-axes under `capability_tier`**: `file_write_mode` (mode 1/2/3 per design notes Part VII.1), `summary_lane` (sync / async / disabled), `summary_policy.{token_floor, in_code_prose, doc_files, per_kind}` (matches §1.2.4 from 5.1), `review_cadence` (on-ingest / periodic / on-demand).
- **New sub-axes under `trust`**: `algo_provenance_allowlist` / `algo_provenance_denylist` (algorithm-registry filter per design notes Part X), `confidence_threshold` (float 0.0-1.0 default 0.0).
- **New §1.1.7** — **kind-filter rule** as hard invariant: every MCP read query carries a tuple; tuple's `kinds_allow/deny` filters results pre-return. Falsifiable: an MCP read query that returns kinds outside the tuple's allow-list, OR an algorithm enrichment that writes a kind on the deny-list.
- **Cross-ref discipline**: SPEC additions reference SPEC §-anchors only — NOT workflow drop-IDs. Same C2 absorption rule as 5.1.

Source-of-truth input: `POLYGLOT_GDD_DESIGN_NOTES.md` Part XIII + tuple references in Parts I.5, II.3, IV.4, VII.

Deferred to later sub-drops within DROP_5 (NOT in 5.2 scope):

- Algorithm registry deep detail (provenance lookup, version semantics) → 5.6.
- Config cascade integration (`[tuples.<id>]` TOML sections + `tuple.algo_provenance_*` defaults from L4 user config) → 5.5.
- Per-tuple test-suite enumeration → out-of-scope (algorithm-registry drop and language-adapter drops will exercise tuple paths).

## Planner

<Filled by the planner subagent in Phase 1. SKETCH.md authored first (Phase 0; mirrors DROP_5.1 pattern); planner then promotes design decisions into droplets.>

## Notes

<Optional. Cross-droplet decisions, library choices made during planning, deferrals to later drops, explicit YAGNI rulings, anything the planner wants reviewers to know but that doesn't belong inside a droplet row.>
