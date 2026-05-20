# Hylla — Drop Plan (Cascade Index)

This file is the **drop-container index** for hylla's cascade workflow. Each row below is one level_1 drop; the actual planning, building, and QA artifacts for a drop live under `workflow/drops/DROP_N_<NAME>/`.

- Per-drop lifecycle: `workflow/drops/WORKFLOW.md`
- Cascade concept source: `AGENT_CASCADE_DESIGN.md`
- Project rules: `CLAUDE.md`
- Legacy planning content (pre-cascade): `LEGACY_PLAN.md`, `AGILE_PLAN.md`, `ARCHITECTURE.md`, `COST_TRACKING_PLAN.md`, `roadmap.md`, `REFACTOR.md`, `FINDINGS.md`. **Read-only reference**, not authoritative for ongoing work.

## How To Use This File

- Add one row per level_1 drop **before** Phase 1 starts.
- Update the `state` after a drop closes (`docs(drop-N): closeout, advance plan` commit).
- Do **not** edit drop rows mid-build. Drop-internal state lives in `workflow/drops/DROP_N_<NAME>/PLAN.md`, not here.
- Cross-drop ordering goes in the `Blocked by` column — same semantics as droplet `blocked_by` inside a drop's `PLAN.md`.

## Branch Context — polyglot-foundation

This worktree is on the **`polyglot-foundation`** branch — the Hylla rebuild's working trunk. The rebuild is the only tree; Go source lives at worktree root (`cmd/`, `internal/`, `magefile.go`). The old tree has been removed (DROP_6.5, 2026-05-18).

**Required session-start reading for any rebuild drop from DROP_5 onward**: `POLYGLOT_GDD_DESIGN_NOTES.md` at worktree root. This doc is the **canonical cross-drop design input** for the rebuild — locks 3-tier kind catalog, polyglot block kinds, LSP-required + Hylla-distribution-bundles-LSPs invariant, doc-format adapters, summary-policy rules, concept canonical-ID hybrid, shadow-graph DGraph-predicate-prefix recommendation, algorithm registry pluggability, configuration cascade, Logger port shape (slog-backed), and a 33-drop sequencing roadmap to MVP RELEASE. Every rebuild SKETCH cites the relevant Part(s) before authoring. Deferred items across the cascade are tracked in Parts XI.1 (still-open, rebuild-drop scope) + XI.2 (new opens) + XV.6+XV.9 (Logger deferrals) + per-drop CLOSEOUT.md + REFINEMENTS.md.

**Hylla artifacts in play:**

- `github.com/evanmschultz/hylla@polyglot-foundation` — the rebuild artifact, ingested from the worktree root. Subagent queries about rebuild code go here.
- `github.com/evanmschultz/hylla@main` — the old-tree reference artifact, ingested from `main/`. Subagent queries when the SPEC, prior design decisions, or the old surface need consultation go here.

**Drop state on this branch:**

- DROP_1 (MCP service-layer extraction on `main`) does **not** apply to the rebuild. It stays open on `main` only; this branch ignores it.
- DROP_2 (SPEC authoring) is closed on `main` and inherited here at branch point. The closed-out `SPEC.md` is the contract source for every rebuild drop.
- DROP_3 onward — the rebuild proper. DROP_3 is the first scaffolding drop (see `SPEC.md §10.9-§10.12`).

## Drop Tree

| ID | Title | State | Blocked by | Directory | Closed |
|---|---|---|---|---|---|
| DROP_1 | MCP service-layer extraction (foundation for stdio + dynamic config + GDD) | planning | — | `workflow/drops/DROP_1_MCP_SERVICE_LAYER/` | — |
| DROP_2 | Hylla SPEC.md (foundational specification for the rebuild on a new branch) | done | — | `workflow/drops/DROP_2_HYLLA_SPEC/` | 2026-05-11 |
| DROP_3 | Rebuild scaffolding — first cut of `next/` (core types + skeleton tree) | done | DROP_2 | `workflow/drops/DROP_3_REBUILD_SCAFFOLD/` | 2026-05-12 |
| DROP_4 | EnrichmentMode enum (SPEC §3.1.5) — small follow-up shakedown drop in `next/internal/core/` | done | DROP_3 | `workflow/drops/DROP_4_ENRICHMENT_MODE_ENUM/` | 2026-05-12 |
| DROP_5 | SPEC revision absorbing POLYGLOT_GDD_DESIGN_NOTES.md — container drop with 7 sequential sub-drops (5.1-5.7; 5.7 inserted per dev-confirmed 2026-05-12 hybrid concurrent-by-construction pattern) + 5b retroactive cleanup + 5c hex-violation fix + final container QA | done | DROP_4 | `workflow/drops/DROP_5_SPEC_REVISION/` | 2026-05-16 |
| DROP_6 | Logger port (stdlib `log/slog`-backed) — `ports.Logger` interface + LoggerConfig + slog adapter + NoOp adapter + FakeLogger; 4 droplets (6.1 interface, 6.2 fake, 6.3 slog adapter, 6.4 noop adapter); per POLYGLOT XII.2 + SPEC §1.1.19 / §2.4 / §2.9 | done | DROP_5 | `workflow/drops/DROP_6_LOGGER_PORT/` | 2026-05-16 |
| DROP_6.5 | Structural collapse — eliminate dual-tree by moving `next/` to root + renaming module `hylla-next` → `hylla`; 5 droplets (6.5.1 delete old tree, 6.5.2 git mv next/, 6.5.2.5 nuke old-tree resources/, 6.5.3 module rename + first mage check PASS, 6.5.4 forward-doc updates + ci.yml option a) | done | DROP_6 | `workflow/drops/DROP_6.5_STRUCTURAL_COLLAPSE/` | 2026-05-18 |
| DROP_7 | StoragePort interface (no implementation; sets contract for DGraph adapter) — SPEC §2.10 author + `internal/ports/storage.go` interface + DTOs + FakeStorage + tests; 3 droplets (7.0 SPEC author, 7.1 interface + DTOs, 7.2 fake + tests); 4 plan-QA rounds (R1 9 CEs → R2 5 CEs → R3 3 CEs → R4 absorbed); 2 build-QA rounds (R1 6 CEs → R2 fully absorbed at 100% coverage); per POLYGLOT XII.2 + SPEC §2.10 | done | DROP_6.5 | `workflow/drops/DROP_7_STORAGE_PORT/` | 2026-05-20 |

## Notes

- The cascade workflow was adopted on `2026-05-09`. Pre-adoption planning lives in `LEGACY_PLAN.md` and the other legacy docs listed above; that material is not migrated into the cascade index — it stays as historical reference.
- The first drop should be small enough to exercise the full Phase 1–7 lifecycle (planner → plan-QA twins → discuss → build → build-QA twins → verify → closeout) without producing too much output to review. Treat it as a workflow shakedown.
- DROP_3 scaffolding (this branch's first build drop) is itself the cascade's first Go-code drop after the SPEC. Sketch + planner work happens before any code goes in `next/`.
