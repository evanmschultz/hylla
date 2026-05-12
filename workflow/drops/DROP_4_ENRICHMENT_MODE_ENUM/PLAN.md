# DROP_4 — EnrichmentMode enum (SPEC §3.1.5)

**State:** planning
**Blocked by:** DROP_3 (closed 2026-05-12)
**Paths (expected):** `next/internal/core/enrichment_mode.go`, `next/internal/core/enrichment_mode_test.go`
**Packages (expected):** `github.com/evanmschultz/hylla-next/internal/core`
**PLAN.md ref:** `PLAN.md` → `DROP_4` row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-12
**Closed:** —

## Scope

Land the `EnrichmentMode` axis per SPEC §3.1.5 — the three-value enum that names which enrichments an ingest pipeline runs (`structural_only` / `embeddings_only` / `full_enrichment`). Deferred from DROP_3 per its §2.11 / §9.6 YAGNI lock (no ingest pipeline existed yet, so the enum was unreachable). DROP_4 brings it in as a typed string enum in `next/internal/core/` alongside the DROP_3-landed `ArtifactRef` + `Version` types. The rebuild's improvement over the current tree's untyped string constants is type safety at boundary points (config / CLI / MCP param parse). Single-droplet drop; validates the cascade's 1-droplet handling.

## Planner

<Filled by the planner subagent in Phase 1 after SKETCH closes. The planner reads SKETCH.md plus this row and emits droplet 4.1 with paths, package, acceptance, blocked_by. Per droplet shape in `workflow/drops/WORKFLOW.md` § "Phase 1 — Plan".>

## Notes

<Filled during planning. SKETCH.md captures pre-planner locked decisions; planner notes go here.>
