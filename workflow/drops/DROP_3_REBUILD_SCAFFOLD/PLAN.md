# DROP_3 — Rebuild scaffolding (first cut of `next/`)

**State:** planning
**Blocked by:** DROP_2 (closed 2026-05-11; SPEC.md is the contract source)
**Paths (expected):** `next/go.mod`, `next/cmd/hylla/`, `next/internal/core/`, `next/magefile.go`
**Packages (expected):** `github.com/evanmschultz/hylla-next` (new module), `.../cmd/hylla`, `.../internal/core`
**PLAN.md ref:** `PLAN.md` → `DROP_3` row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Sketch:** `SKETCH.md` in this dir (authored during Phase 0/1 before planner spawns)
**Started:** 2026-05-12
**Closed:** —

## Scope

First scaffolding drop on the `polyglot-foundation` branch. Establishes the rebuild's minimum tree shape inside `next/`:

- Separate Go module (`github.com/evanmschultz/hylla-next`) with its own `go.mod`. Distinct import paths from the old tree at branch root. Old code never imported by rebuild code.
- Mirrored top-level conventions inside `next/`: `cmd/hylla/`, `internal/core/`, `magefile.go` — only the bones, no concrete adapters.
- SPEC §3.1.1 + §3.1.2 core contracts as Go declarations: `ArtifactRef` + its `version_start` / `version_end` schema window. `StoragePort`, `Logger`, `EnrichmentMode`, and every other port / type are deferred to later drops (see SKETCH §2).
- `mage check` from `next/` passes. `mage build` produces a binary. `next/cmd/hylla --help` prints `"hylla CLI"`.

Deliberately excluded from DROP_3 (each is its own later drop):

- `StoragePort`, `Logger`, `EnrichmentMode`, every other SPEC §2.4 / §2.5 port + service type.
- DGraph storage adapter (real-integration test, schema setup, error wrapping).
- Ingest pipeline (tree-sitter integration, source resolution, structural-vs-enrichment phases).
- TUI (Bubble Tea wiring, screen tree, capability classification).
- MCP server (tools, transport, dynamic config).
- Multi-language tree-sitter ingest beyond Go.
- Any HTTP / WebSocket surface.
- Release-tooling cutover (`.goreleaser.yml` repoint).

DROP_3 is the cascade's first Go-code drop on this branch and acts as the workflow shakedown (per root `PLAN.md` Notes line 27 + this branch's branch-context note). Two droplets, strict chain (`3.1 → 3.2`), ~80-120 LOC net.

See `SKETCH.md` in this directory for the full design sketch — boundary invariants, magefile target list, core-types enumeration, droplet decomposition rationale, acceptance criteria.

## Planner

_(Filled by the planner subagent in Phase 1, after `SKETCH.md` is sketch-QA-cleared. See `workflow/drops/WORKFLOW.md` § "Phase 1 — Plan" for deliverable rules.)_

## Notes

_(Cross-droplet decisions, library choices, deferrals, YAGNI rulings — added by planner / orch during the discuss phase.)_
