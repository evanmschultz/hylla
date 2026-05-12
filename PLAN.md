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

## Drop Tree

| ID | Title | State | Blocked by | Directory | Closed |
|---|---|---|---|---|---|
| DROP_1 | MCP service-layer extraction (foundation for stdio + dynamic config + GDD) | planning | — | `workflow/drops/DROP_1_MCP_SERVICE_LAYER/` | — |
| DROP_2 | Hylla SPEC.md (foundational specification for the rebuild on a new branch) | done | — | `workflow/drops/DROP_2_HYLLA_SPEC/` | 2026-05-11 |

## Notes

- The cascade workflow was adopted on `2026-05-09`. Pre-adoption planning lives in `LEGACY_PLAN.md` and the other legacy docs listed above; that material is not migrated into the cascade index — it stays as historical reference.
- The first drop should be small enough to exercise the full Phase 1–7 lifecycle (planner → plan-QA twins → discuss → build → build-QA twins → verify → closeout) without producing too much output to review. Treat it as a workflow shakedown.
