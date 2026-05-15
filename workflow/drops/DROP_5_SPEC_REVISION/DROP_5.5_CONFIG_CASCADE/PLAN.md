# DROP_5.5 — Config cascade + MCP config surface

**State:** planning
**Blocked by:** 5.4 (closed 2026-05-14 — `file_write_mode` semantics live in §1.1.3 / §3.1.3; 5.5 commits cascade storage for tuple knobs)
**Paths (expected):** `SPEC.md` (worktree root; markdown-only amendments)
**Packages (expected):** — (no Go code)
**PLAN.md ref:** `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` → 5.5 row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-14
**Closed:** —

## Scope

Amend `SPEC.md` to land:

- **NEW §3.1.X "Configuration cascade"** — 7-layer L0 compile-time → L6 per-spawn-ephemeral; most-specific wins; TOML-canonical + DGraph-mirror with `version_start/version_end`.
- **NEW §1.1.15** hard invariant — config canonical TOML + git-trackable; DGraph mirror read-only-queryable; SQLite explicitly NOT used (already §1.1.13, but config-specifically restated as an invariant).
- **NEW §5.X MCP config surface** — `hylla.config.show` + `hylla.config.reload` + `shadow.config.isolate`; NO `hylla.config.set` in MVP; future L4.5 runtime-overrides + validation surface scoped as forward-pointer.
- **§3.1.6 graph-registry** confirm `[graphs.<key>]` sections are L3 home (cascade layer pinning).

Source-of-truth inputs:

- `POLYGLOT_GDD_DESIGN_NOTES.md` **Part XIV** — canonical design content for config cascade + MCP config surface.
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` — 5.5 owns L0-L6 cascade + MCP config surface + §1.1.15 invariant. Cross-cuts: 5.4's `file_write_mode` semantics anchor here; 5.7's concurrency tuple sub-axes (concurrency_max / dispatch_priority / tenant_id) store here; `models.<algo_id>` keypath family declared here per OWNERSHIP_CONTRACT row 77; algo registry per-tenant scoping references here from 5.6.
- `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` — DROP_5 container §1.1.X slot table (§1.1.15 reserved for 5.5).

After 5.5, SPEC has formal 7-layer config cascade + canonical-TOML invariant + MCP config surface + `models.<algo_id>` storage commitment + tuple knob storage for 5.4/5.7 additions.

## Planner

<Filled by the planner subagent in Phase 1.>

## Notes

<Optional. Filled by planner.>
