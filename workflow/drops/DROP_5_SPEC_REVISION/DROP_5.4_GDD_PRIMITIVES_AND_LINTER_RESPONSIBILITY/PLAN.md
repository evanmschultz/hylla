# DROP_5.4 — GDD primitives + file-write modes + linter/formatter + never-run-tests

**State:** building (plan accepted 2026-05-14 after plan-QA R1 both pass)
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

**Round:** 1
**Decision:** single droplet (5.4.1) — mirrors DROP_5.1.1 / DROP_5.2.1 / DROP_5.3.1 / DROP_5.7.1 precedent.
**Rationale:** One SPEC.md diff in one builder pass. Three edit sites all in one file: §1.1.3 expansion (append-only, ~20 lines), §1.1.14 new bullet (~3 lines), §6.11 new section with 3 sub-sections + responsibility table (~45 lines). Total ~68 lines net — within atomic-droplet sizing (80-120 LOC cap, though this is markdown not Go). No section renumbering required. Single QA pass can verify all 31 sentinels via the SKETCH §13 battery. Multi-droplet split would fragment naturally cohesive edits without improving QA locality.

### Droplet 5.4.1 — SPEC.md: §1.1.3 expansion + §1.1.14 new invariant + §6.11 linter/formatter model

**State:** done
**Paths:** `SPEC.md`
**Packages:** — (no Go code; markdown-only)
**Blocked by:** (none within 5.4; DROP_5.7 is done — unblocked)

**What the builder does:**

1. **Append §1.1.3 expansion** — locate the existing §1.1.3 bullet (SPEC.md line ~19). After the existing `*Falsifiable: a rebuild MCP surface that lacks the graph_edit + shadow tool families.*` clause, append the file_write_mode mode semantics text verbatim from SKETCH §3.2. Mode 1 (`read-only-graph`, DEFAULT, MVP), mode 2 (`shadow-metadata`, MVP), mode 3 (`hylla-applied` / `hylla-applied-with-tests`, PLANNED FUTURE post-dogfood). Extended falsifiable clause. Part VIII deferred-plan forward-pointer embedded as the "6–12 months estimate" sentence. Existing §1.1.3 text MUST remain unchanged (SKETCH §14.2 LOCK).

2. **Insert §1.1.14 new bullet** — after the §1.1.13 bullet (SPEC.md line ~29). §1.1.14 text verbatim from SKETCH §4.2: "Hylla never runs tests" hard invariant with falsifiable clause naming test runner invocation. Do NOT fill §1.1.15 (reserved for 5.5; SKETCH §14.3 LOCK).

3. **Insert §6.11 new section** — after §6.10 content, immediately before the `---` separator that precedes §7. §6.11 text verbatim from SKETCH §5.2: §6.11.1 Formatters (Tier A/B/C), §6.11.2 Linters (parse-error-always + optional style-lint), §6.11.3 Responsibility boundary summary table. §6.11 opener paragraph MUST contain explicit cross-refs to §1.1.17 and §7 (SKETCH §14.4 LOCK). Do NOT modify §3.1.3 (SKETCH §14.5 LOCK).

4. **Run sentinel battery** — all 31 sentinels from SKETCH §13 must pass. See acceptance criteria below.

**Acceptance criteria (build-QA verifies all):**

- A1. `grep -cE '§1\.1\.3.*file_write_mode|file_write_mode.*sub-axis' SPEC.md` returns ≥1. (SKETCH §13.1)
- A2. `grep -cE 'read-only-graph.*DEFAULT.*MVP|DEFAULT.*MVP.*read-only-graph' SPEC.md` returns ≥1. (SKETCH §13.2)
- A3. `grep -cE 'shadow-metadata.*MVP|MVP.*shadow-metadata' SPEC.md` returns ≥1. (SKETCH §13.3)
- A4. `grep -cE 'hylla-applied.*PLANNED FUTURE|PLANNED FUTURE.*hylla-applied|planned.future.*post-dogfood' SPEC.md` returns ≥1. (SKETCH §13.4)
- A5. `grep -cE 'hylla-applied-with-tests' SPEC.md` returns ≥1. (SKETCH §13.5)
- A6. `grep -cE '§1\.1\.14' SPEC.md` returns ≥1. (SKETCH §13.6)
- A7. `grep -cE 'never runs tests|MUST NOT run tests' SPEC.md` returns ≥1. (SKETCH §13.7)
- A8. `grep -A 5 '§1\.1\.14' SPEC.md | grep -cE 'test runner|test binar'` returns ≥1. (SKETCH §13.8)
- A9. `grep -cE '^### §6\.11' SPEC.md` returns ≥1. (SKETCH §13.9)
- A10. `grep -cE 'Tier A.*pure-Go|pure-Go.*bundled|gofumpt' SPEC.md` returns ≥1. (SKETCH §13.10)
- A11. `grep -cE 'Tier B.*fetcher|prettier.*ruff|ruff.*prettier' SPEC.md` returns ≥1. (SKETCH §13.11)
- A12. `grep -cE 'Tier C.*system.*formatter|system-formatter-if-present' SPEC.md` returns ≥1. (SKETCH §13.12)
- A13. `grep -cE 'needs-formatting|needs.formatting' SPEC.md` returns ≥1. (SKETCH §13.13)
- A14. `grep -cE 'parse-error detection.*always|always.*parse-error detection' SPEC.md` returns ≥1. (SKETCH §13.14)
- A15. `grep -cE 'rolled back|auto-rolled-back|automatically rolled back' SPEC.md` returns ≥1. (SKETCH §13.15)
- A16. `grep -cE 'style lint.*optional|optional.*consumer-configurable' SPEC.md` returns ≥1. (SKETCH §13.16)
- A17. `grep -cE 'golangci-lint|eslint.*ruff|clippy' SPEC.md` returns ≥1. (SKETCH §13.17)
- A18. `grep -B 2 -A 20 '^### §6\.11' SPEC.md | grep -cE '§1\.1\.17'` returns ≥1. (SKETCH §13.29)
- A19. `grep -B 2 -A 20 '^### §6\.11' SPEC.md | grep -cE '§7\b'` returns ≥1. (SKETCH §13.30)
- A20. `grep -cE '§6\.11' SPEC.md` returns ≥1. (SKETCH §13.19)
- A21. `grep -cE 'Part VIII|post-dogfood|6.*12 months' SPEC.md` returns ≥1. (SKETCH §13.20)
- A22. `grep -cE '^### §6\.12|^### §6\.13' SPEC.md` returns 0 (no spurious sections). (SKETCH §13.21)
- A23. `grep -cE 'DROP_5\.4|workflow/drops.*5\.4' SPEC.md` returns 0. (SKETCH §13.23)
- A24. `grep -cE '\bHylla v2\b|\bHylla 2\b|next-gen Hylla' SPEC.md` returns 0. (SKETCH §13.24)
- A25. `grep -cE 'ObjectCall|ObjectMode|ObjectResult|NoObjectGeneratedError|NewAgentTool' SPEC.md` returns 0. (SKETCH §13.25)
- A26. `grep -cE '^- \*\*§1\.1\.13' SPEC.md` returns ≥1 (§1.1.13 not accidentally deleted). (SKETCH §13.26)
- A27. `grep -cE '^### §6\.10' SPEC.md` returns ≥1 (§6.10 not overwritten). (SKETCH §13.27)
- A28. `grep -cE '^- \*\*§1\.1\.14' SPEC.md` returns ≥1 (§1.1.14 bullet present with bold anchor). (SKETCH §13.6 extended)
- A29. `grep -cE '^- \*\*§1\.1\.15' SPEC.md` returns 0 (§1.1.15 NOT yet filled — reserved for 5.5). (SKETCH §14.3 LOCK)
- A30. Existing §1.1.3 text intact: `grep -cE 'GDD primitives are core' SPEC.md` returns ≥1. (SKETCH §14.2 LOCK)
- A31. `mage check` from `next/` exits 0. (SKETCH §13.31)

**Mage verification target:** `mage check` from `next/` (markdown-only amendments; trivially green; verifies no accidental Go file edits).

## Notes

**Single-droplet decision:** confirmed. 5.4's content is ~68 lines of markdown across three SPEC.md insertion points. No renumbering. No multi-file edits (SPEC.md only). The 31-sentinel battery covers all acceptance criteria. QA failure locality is preserved — any sentinel failure points to a specific edit.

**§1.1.14 style note:** the invariant bullet must follow the §1.1.13 style exactly — bold `**§1.1.14 <title>.**` followed by the invariant statement, ending with `*Falsifiable: <clause>.*`.

**§6.11 opener cross-ref location:** the §6.11.17/§7 cross-ref text is placed in the OPENING PARAGRAPH of §6.11 (before §6.11.1), not in sub-section bodies individually. This satisfies OWNERSHIP_CONTRACT §6 mandate in one sentence that governs the entire section.

**Open routes to orchestrator:**
1. Whether "shells out to linter" requires a new OWNERSHIP_CONTRACT.md §6 operation-path row (currently not added — §6.11 cross-refs §1.1.17/§7 regardless).
2. Whether `hylla-applied-with-tests` needs to be added to §3.1.3 enum (5.2-owned table) or only appears in §1.1.3 expansion text.
3. After 5.4 lands, the §3.1.3 `file_write_mode` row note "mode semantics defined in §1.1.3 by a forthcoming GDD-primitives SPEC-revision drop" becomes stale — orch may want to update this note in DROP_5b as a mechanical edit.
