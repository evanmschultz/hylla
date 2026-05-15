# DROP_5.4 — GDD primitives + file-write modes + linter/formatter + never-run-tests

**State:** planning
**Blocked by:** 5.7 (closed 2026-05-14 — file_write_mode semantics anchor to 5.7's §7 execution model)
**Paths (expected):** `SPEC.md` (worktree root; markdown-only amendments)
**Packages (expected):** — (no Go code)
**PLAN.md ref:** `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` → 5.4 row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-14
**Closed:** —

## Scope

Amend `SPEC.md` to land:

- **§1.1.3 GDD primitives expansion** — `file_write_mode` sub-axis names + behaviors. Modes 1 + 2 in MVP; mode 3 explicitly named as planned-future post-dogfood capability (no MVP commitment).
- **NEW §1.1.X "Hylla never runs tests"** hard invariant (slot §1.1.14 per DROP_5 container PLAN.md slot reservation).
- **NEW §6.X linter + formatter responsibility model** — Hylla-owned parse-error detection always; style-lint optional consumer-configurable; formatter 3-tier shipping (Tier A pure-Go bundled / Tier B fetcher / Tier C system).
- **Part VIII mode-3 deferred-plan** captured as forward-pointer (post-dogfood refinement scope).

Source-of-truth inputs:

- `POLYGLOT_GDD_DESIGN_NOTES.md` **Parts VII, VIII** — canonical design content for GDD primitives + file-write modes + linter/formatter responsibility.
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` — 5.4 owns `file_write_mode` semantics (§1.1.3); 5.2 owns the sub-axis NAME in §3.1.3; 5.4 inlines the mode behavior in §1.1.3. NEW §1.1.X "Hylla never runs tests" (slot §1.1.14). NEW §6.X linter/formatter responsibility model.
- `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` — DROP_5 container §1.1.X slot table (§1.1.14 reserved for 5.4).

After 5.4, SPEC has formal GDD primitives + file-write-mode behavior + linter responsibility separation + never-run-tests invariant.

## Planner

<Filled by the planner subagent in Phase 1.>

## Notes

<Optional. Filled by planner.>
