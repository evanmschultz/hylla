# DROP_5b — DROP_5 retroactive cleanup sweep (markdown-only)

**State:** planning
**Blocked by:** 5.6 (closed 2026-05-15)
**Paths (expected):** `SPEC.md` (worktree root; markdown-only amendments) + `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` (planner-permitted edits to mark stale rows + strike obsolete cross-refs as part of Phase 1 cleanup audit)
**Packages (expected):** — (no Go code in 5b; Go-code retroactive routed to DROP_5c)
**PLAN.md ref:** `workflow/drops/DROP_5_SPEC_REVISION/PLAN.md` → 5b row
**Workflow:** `workflow/drops/WORKFLOW.md`
**Cascade concept:** `AGENT_CASCADE_DESIGN.md`
**Started:** 2026-05-15
**Closed:** —

## Scope

Audit + absorb the `DROP_5b retroactive` rows in `OWNERSHIP_CONTRACT.md` §1 that accumulated during 5.1-5.7 sub-drops. Planner Phase 1 has TWO conjoined responsibilities:

1. **Cleanup audit pass (FIRST)** — for EACH of the 12 markdown `DROP_5b retroactive` rows in OWNERSHIP_CONTRACT.md (rows 51, 52, 57, 58, 67, 71, 72, 73, 75, 78, 79, 80), classify status:
   - **(a) ALREADY LANDED** — verify against current SPEC.md by `rg`/`Read`; mark row stale in OWNERSHIP_CONTRACT and STRIKE from 5b scope. Example: row 51 `node_language` is at SPEC.md:513 in §4.2.1 universal predicate set via 5.3 — verify whether the §4.2 obligation is satisfied by §4.2.1 inheritance AND whether the §6.5 catalog obligation is still pending.
   - **(b) PARTIALLY LANDED** — note which sub-obligation still owes work; include only that piece in 5b scope.
   - **(c) STILL NEEDED** — include full obligation in 5b scope.

2. **Decompose still-needed items into droplets (SECOND)** — respecting SPEC.md single-file serialization. Per `PARALLELIZATION_QA_FALSIFICATION.md` CE-5: builders must run SEQUENTIAL AND re-anchor against current SPEC.md before each Edit, because prior builders' line-number citations in OWNERSHIP_CONTRACT shift as edits land. Droplets may group by SPEC §-section for logical clarity but all 5b droplets share SPEC.md → all carry explicit `blocked_by` to the prior droplet.

**Per dev decision 2026-05-15**:
- **Option K** — `node_language` predicate name is RETAINED (one universal field for both code and human language values). If row 51 audit finds remaining work, planner may recommend a SPEC.md:513 prose sharpen to disambiguate code-vs-human language values inline. NO rename to `code_language` or split into separate predicates.
- **Row 70 (hexagonal violation fix) is OUT OF 5b SCOPE** — routed to DROP_5c (separate Go-code retroactive sub-drop). Planner does NOT include row 70 in 5b droplet decomposition.
- **Planner-permitted edits to OWNERSHIP_CONTRACT.md** as part of cleanup audit (mark stale rows, strike obsolete cross-refs). This is an exception to the usual "planner edits PLAN.md only" rule, scoped to this cleanup sub-drop.

**Source-of-truth inputs**:
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` §1 — all 13 `DROP_5b retroactive` rows (12 in 5b scope; row 70 → 5c).
- `workflow/drops/DROP_5_SPEC_REVISION/PARALLELIZATION_QA_PROOF.md` + `PARALLELIZATION_QA_FALSIFICATION.md` — finds the exact 13-row count + the audit-pass requirement.
- `REFINEMENTS.md` DROP_5.1 / 5.3 / 5.7 entries flagging retroactive obligations (cross-reference; many overlap with OWNERSHIP_CONTRACT rows).
- Current `SPEC.md` state post-5.6 close — every audit verdict must reference CURRENT SPEC, not pre-5.X snapshots.

After 5b closes: only DROP_5c (Go-code retroactive) + DROP_5 container-level QA pass remain before DROP_5 closes.

## Planner

<Filled by `go-planning-agent` in Phase 1. Expected deliverable shape:
1. Audit table: 12 rows × {row#, SPEC anchor, current state verification result, verdict (LANDED / PARTIAL / STILL NEEDED), action (strike / include sub-scope / include full), evidence file:line citation}.
2. Droplet decomposition for still-needed items: each droplet with paths, packages (—), acceptance criteria, blocked_by chain (sequential due to SPEC.md single-file).
3. Notes section: cleanup-pass-only items (rows stricken with rationale); cross-cut references; §6.5 amendment status if owed.>

## Notes

<Filled during planning. Expected content: per-row audit verdict + evidence, §1.1.X invariant pins if any, cross-drop reference audit, explicit YAGNI rulings, library choices unchanged (markdown-only).>
