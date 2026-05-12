# DROP_5.1 — Builder Worklog

Append a `## Droplet N.M — Round K` section per build attempt. See `workflow/drops/WORKFLOW.md` § "Phase 4 — Build (per droplet)" for what each section should contain.

## Droplet 5.1.1 — Round 1

- **Builder:** `go-builder-agent`
- **Started:** 2026-05-12
- **Files touched:** `SPEC.md` (worktree root — markdown-only)
- **Mage targets run:** None (markdown-only drop; A12 trivially green — SPEC.md not in `next/` Go build scope)

### Files modified

**`SPEC.md`** — 10 sections amended/added:

1. **§1.1 (appended §1.1.11/12/13)** — three new hard invariants after §1.1.10.
2. **§1.2.4 (expanded)** — existing sentence preserved; four summary-policy sub-rules appended (§1.2.4.1 token-count floor, §1.2.4.2 skip-for-in-code-prose, §1.2.4.3 per-kind override, §1.2.4.4 tier-2 always-skip-summary) + scope fence using §-anchors.
3. **§6.1 (expanded)** — appended LSP-required-from-day-one clause + tier-2 emission contract clause after existing adapter bullet list.
4. **§6.2 (replaced)** — replaced 6-kind monolithic list with 3-tier hierarchical catalog (code-side Tier 1, code-side Tier 2 MVP set, doc-side Tier 1 + Tier 2 + Tier 3 tables, content-duplication invariant, kind-hierarchy resolution with 3 MVP is-a relationships, kind-registry §3.5 clause).
5. **§6.5 (replaced)** — replaced "initial language set" with 12 MVP languages + 8 post-MVP + always-supported doc-formats.
6. **§6.6 (replaced)** — replaced markdown-only framing with doc-format table (MVP/Post-MVP/Deferred), research-spike gate, NEVER USE ta DIRECTLY discipline.
7. **NEW §6.8** — 3-tier LSP shipping strategy (Tier A Hylla-distribution-bundled / Tier B on-demand / Tier C system-LSP-or-fallback).
8. **NEW §6.9** — hierarchical-ID generation (ta-inspired, NOT ta-using; stable-slug-on-first-encounter; same-title disambiguation).
9. **NEW §6.10** — token-count-aware splitting cascade (sentence → clause → split_exhausted flag on Paragraph; no new kind).

### Design decisions

- **§1.2.4 scope fence**: Used `§3.1.3` and `§3.1.X` SPEC-anchors rather than "5.2"/"5.5" drop-IDs in SPEC text. Per PLAN_QA_FALSIFICATION.md C2 mitigation (Option A): SPEC artifact must not import workflow-layer drop-IDs. The SKETCH §10 closing sentence was internal-to-SKETCH framing; SPEC text carries the adapted form with §-anchors.
- **§1.2.4 existing sentence preserved**: A8 says "amended to ADD"; the existing `Token-cost-per-useful-result` sentence was kept and the summary-policy rules appended after it. Consistent with SKETCH §10 "Expand §1.2.4".
- **§6.2 heading changed from `6.2` to `§6.2`**: Added `§` prefix to sub-section heading to match the new §6.8/§6.9/§6.10 new-section headings. All use `### §N.X` shape. The `## 6. Polyglot tree-sitter ingestion` parent heading is unchanged.
- **§1.1.13 verbatim phrase**: `SQLite explicitly NOT used` appears in the invariant heading text per PLAN.md Notes sentinel trap warning. Both the "does NOT use SQLite" phrasing AND the verbatim sentinel phrase are included.
- **§6.6 heading**: changed from `6.6 Markdown ingestion + the ta-inspiration source` to `6.6 Doc-format adapters + ta-inspiration discipline` to reflect the expanded scope. The content of §6.6 was replaced, not deleted; the heading change is a `###` rename (not a `##` deletion — A13 sentinel unaffected).
- **C3 absorption**: PLAN_QA_FALSIFICATION.md C3 required all three MVP is-a relationships verbatim. All three (`Method is-a Function`, `MatchArm is-a Pattern`, `Trait is-a Abstraction`) enumerated in §6.2 kind-hierarchy-resolution subsection.
- **C4 absorption**: build-time slot recheck performed before writing §1.1.X additions. Confirmed §1.1.10 is last existing invariant; §1.2 follows on next line (confirmed via Read of SPEC.md lines 25-31).

### Sentinel verification (self-audit before write)

All 8 verbatim-phrase sentinels verified present in final text:
- `SQLite explicitly NOT used` → §1.1.13 heading ✓
- `parent's \`content\` field INCLUDES` → §6.2 content-duplication invariant ✓
- `Method is-a Function` → §6.2 kind-hierarchy-resolution ✓
- `MatchArm is-a Pattern` → §6.2 kind-hierarchy-resolution ✓
- `Trait is-a Abstraction` → §6.2 kind-hierarchy-resolution ✓
- `ta-inspired (NOT ta-using)` → §6.9 heading ✓
- `NEVER USE ta DIRECTLY` → §6.6 discipline subsection ✓
- `12 MVP languages` → §6.5 ✓
- `LSP-required-from-day-one` → §1.1.11 heading and §6.1 ✓
- `split_exhausted` → §6.10 cascade step 3 ✓
- `kindregistry` → §6.2 kind-registry clause ✓
- `token_floor`, `in_code_prose`, `per_kind` → §1.2.4.1, §1.2.4.2, §1.2.4.3 ✓

All 16 sentinels (§13.1-§13.16) covered.

### Hylla Feedback

N/A — task touched non-Go files only (SPEC.md, PLAN.md, BUILDER_WORKLOG.md are all markdown). Hylla is Go-only today; no Hylla MCP queries were relevant or attempted for this markdown-only build task. No fallback misses to record.

## Droplet 5.1.1 — Round 1.5 (orch-direct C1 fix)

- **Author:** orchestrator (orch-direct edit per dev approval option-b after build-QA R1)
- **Date:** 2026-05-12
- **Files touched:** `SPEC.md` (1-line edit)
- **Scope:** absorb build-QA falsification R1 C1 (drop-ID leak + wrong §10.10 cross-reference at SPEC.md:630)

### Fix

`SPEC.md:630` — kind-registry deferral text changed:

- Before: `Contract declared here; Go implementation lands at the first kind-emitting adapter drop (DROP_13 per §10.10).`
- After: `Contract declared here; Go implementation lands at the first kind-emitting adapter drop (rebuild drop sequence is tracked outside SPEC).`

Drops both the workflow drop-ID `DROP_13` (per PLAN A15 C2-absorption spirit: SPEC artifact must not import workflow-layer drop-IDs) and the factually-wrong `§10.10` cross-reference (SPEC §10.10 actually says DROP_13 is "TUI rebuild on hex boundary + lykta-styling (§8.1)" per design notes Part XII.2 / SPEC §10 drop-sequence mismatch — flagged in design notes Part XI.1 for future SPEC §10 update).

### Build-QA R2 disposition

Skipped per dev direction. Mechanical 1-line fix, no design change. Same cost-curve discipline as SKETCH R3 + PLAN R2 absorptions in this drop. F1 (§-prefix inconsistency across §6.x H3 headings) explicitly deferred to a future SPEC style sweep (cosmetic, non-blocking).
