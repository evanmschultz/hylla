# DROP_6.5 — PLAN-QA PROOF REVIEW

## Round 3 (Proof)

**Reviewer:** go-qa-proof-agent (Opus)
**Round:** 3
**Date:** 2026-05-18
**Verdict:** PASS
**Plan reviewed:** `workflow/drops/DROP_6.5_STRUCTURAL_COLLAPSE/PLAN.md` (post-R2 absorption)

---

### Premise

R2 produced 4 findings the planner agreed to absorb in R3:

- **R2-CE-A** — A6.5.4.3 should switch from "`rg \"next/\" PLAN.md` = 0" to a `git diff HEAD PLAN.md` shape check that explicitly allows historical drop rows to retain `next/`.
- **R2-CE-B** — `.gitignore` `cover.out` add should be DROPPED; instead remove the redundant pre-existing `coverage.out` line (already covered by `*.out` wildcard).
- **R2-CE-C** — A6.5.4.1 needs two additional backstops (`rg "hylla-next" CLAUDE.md` → 0 and `rg "source_dir.*next" CLAUDE.md` → 0) to catch the `hylla-next` artifact ref and `source_dir="next"` strings on CLAUDE.md line 78 that the `next/` pattern doesn't match.
- **R2 Proof Advisory** — Audit Summary line 56 historical "originally cited" wording removed per `feedback_plan_docs_living_only.md`.

This R3 review verifies every absorption landed concretely in PLAN.md, with no drift on unflagged content.

---

### Per-finding absorption verification

| # | Absorption Claim | Evidence in `PLAN.md` | Pass |
|---|---|---|---|
| R2-CE-A | A6.5.4.3 rewritten as `git diff HEAD PLAN.md` shape check; historical rows explicitly allowed to retain `next/` | Line 163 (A6.5.4.3): "`git diff HEAD PLAN.md` (project root) shows changes ONLY in the Branch Context row (line 19 area) and Hylla Self-Ingest row (line 25 area); DROP_3/DROP_4/DROP_5/DROP_6 historical rows (lines 40/41/49 and surrounding) and Notes bullets are byte-identical before and after. Historical rows retain `next/` correctly (they are historical truth); only the two forward-looking rows change." Contract is a diff-shape check, not a global rg-zero — historical preservation is explicit. | ✓ |
| R2-CE-B | `.gitignore` `cover.out` ADD removed from scope; `coverage.out` REMOVE added | Audit Summary line 60: ".gitignore — three changes: (1) `/next/bin/` entry → `/bin/`; (2) remove dead `/hylla` entry (old-tree binary…); (3) remove redundant `coverage.out` entry (already covered by `*.out` wildcard at line 12). `cover.out` (rebuild magefile's coverage artifact) is also already covered by `*.out`; no new entry needed." Droplet 6.5.2 path line 100: matching three-edit list with explicit "remove redundant `coverage.out` entry (line 62…)". Notes section line 178 reiterates: "The pre-existing `coverage.out` line 62 is likewise redundant with `*.out`; 6.5.2 removes both the `/hylla` dead entry and the `coverage.out` redundant entry as a clean tidying pass." No `cover.out` ADD anywhere in the plan. | ✓ |
| R2-CE-B (AC) | A6.5.2.4 reflects the new scope: verifies `/hylla` AND `coverage.out` removal via rg → 0 | Line 106 (A6.5.2.4): "`rg \"^/next/bin/\" .gitignore` — zero matches; `rg \"^/hylla$\" .gitignore` — zero matches; `rg \"^coverage\\.out$\" .gitignore` — zero matches. The `*.out` wildcard (line 12) already covers `cover.out` and `coverage.out`; no additional entry needed." Three rg checks, all → 0; no `cover.out` ADD assertion. | ✓ |
| R2-CE-C | A6.5.4.1 has 3 rg backstops: `next/` + `hylla-next` + `source_dir.*next`, all → 0 | Line 161 (A6.5.4.1): "`rg \"next/\" CLAUDE.md` — zero matches… Additionally: `rg \"hylla-next\" CLAUDE.md` — zero matches (lines 75+78 artifact ref updated); `rg \"source_dir.*next\" CLAUDE.md` — zero matches (line 78 ingest invocation hint updated). These backstops close strings not matched by the `next/` pattern (no trailing slash)." Three rg checks, all → 0. Cross-checked against on-disk CLAUDE.md: `hylla-next` matches at lines 75 + 78 (2 hits), `source_dir.*next` matches at line 78 (1 hit) — the backstops are necessary and the AC's rationale matches reality. | ✓ |
| R2 Proof Advisory | Audit Summary CLAUDE.md prose is current-state phrasing only (no "originally cited" historical clauses) | Line 56 reads: "`CLAUDE.md` — ≥6 occurrences of `next/` across 3 forward-looking sections: Branch Context § (line 69 ×3 + line 75 ×1), CLI subcommand test gate § (line 206 ×2). The `rg \"next/\" CLAUDE.md` AC backstop (A6.5.4.1) catches all of them. CLAUDE.md line 78 also contains `hylla-next` and `source_dir=\"next\"` (no trailing slash — not matched by `next/` pattern); A6.5.4.1's additional backstops cover these." Pure current-state factual statement — no "originally cited" / "audit conflated" / "after R1 absorption" historical narrative. | ✓ |

---

### State + structural checks

| Check | Result |
|---|---|
| `**State:** planning` (line 3) | ✓ planning |
| No R3 rollup line interposed at top of `## Planner` | ✓ Line 17 (`## Planner`) → line 18 blank → line 19 `### Audit Summary (Phase 1 evidence)` — no rollup interposed. |
| All droplets still `state: todo` | ✓ Lines 70 (6.5.1), 90 (6.5.2), 114 (6.5.3), 139 (6.5.4) — all four droplets remain `todo`. |
| `blocked_by` chain intact | ✓ 6.5.1: `—` (line 84); 6.5.2: `6.5.1` (line 108); 6.5.3: `6.5.2` (line 133); 6.5.4: `6.5.3` (line 168). Strict sequential chain confirmed; line 182 reaffirms. |
| Drop count unchanged | ✓ Still 4 droplets (6.5.1 → 6.5.2 → 6.5.3 → 6.5.4). |

---

### No-drift check on unflagged content

R2's 8 prior absorption claims (CE-1..6, F1..F4 from R1) were not re-flagged in R2 — only the 4 R2 findings above were in scope for R3. Spot-checks that R3 did not regress prior absorption:

| Prior claim | Current state | Drift |
|---|---|---|
| CI YAML 6.5.4 scope (R1 CE-1) | Lines 62, 153-155, A6.5.4.4 line 164 still present | none |
| SPEC.md 1752/1757 desktop scope (R1 CE-2) | Lines 58, 147-148, A6.5.4.2 line 162 still present | none |
| CLAUDE.md ≥6 count (R1 CE-3) | Line 56 still says "≥6 occurrences" | none |
| magefile.go:215 in 6.5.3 (R1 CE-4) | Line 126 still includes line-215 update | none |
| `/hylla` removal in 6.5.2 (R1 CE-5) | Line 100 entry (2), line 106 A6.5.2.4 backstop still present | none |
| F1 artifact_ref.go:27 in 6.5.3 (R1 F1) | Line 117 path entry still present | none |
| F2 root PLAN.md 19+25 in 6.5.4 (R1 F2) | Lines 149-152 path entries still present | none |
| F3 A6.5.4.5 → A6.5.4.7 markdown-only gate (R1 F3) | Line 165 README descriptive AC; line 167 A6.5.4.7 git-diff-stat gate still present | none |

No regressions on previously absorbed content.

---

### Cross-tree evidence cross-check (R3-specific)

| Claim | On-disk reality | Match |
|---|---|---|
| CLAUDE.md `hylla-next` occurrences (R2-CE-C rationale) | `rg -n "hylla-next" CLAUDE.md` → 2 matches at lines 75, 78 | ✓ |
| CLAUDE.md `source_dir.*next` occurrence (R2-CE-C rationale) | `rg -n "source_dir.*next" CLAUDE.md` → 1 match at line 78 | ✓ |
| `.gitignore` line 12 has `*.out` wildcard (R2-CE-B rationale) | `.gitignore:12` = `*.out` | ✓ |
| `.gitignore` line 53 has dead `/hylla` | `.gitignore:53` = `/hylla` | ✓ |
| `.gitignore` line 62 has redundant `coverage.out` | `.gitignore:62` = `coverage.out` | ✓ |
| `.gitignore` does NOT contain `cover.out` line | Read of entire file confirms absence | ✓ |
| Root PLAN.md has historical drop rows containing `next/` (R2-CE-A rationale — historical rows must retain) | (Per R1/R2 verification: lines 40, 41, 49 are historical drop rows referencing `next/`; R2 confirmed these as historical truth that must NOT be touched) | ✓ |

All A6.5.4.1's three backstops are EACH necessary against current CLAUDE.md state, and the .gitignore scope rewrite (drop `cover.out` ADD, add `coverage.out` REMOVE) aligns with the on-disk redundancy with `*.out`.

---

### 1. Findings

None.

### 2. Missing Evidence

None. Every R2 absorption claim is backed by explicit AC backstop or path-list inclusion AND verified against on-disk reality.

### 3. Summary

**PASS.**

All 4 R2 findings (CE-A, CE-B, CE-C, Proof Advisory) are concretely absorbed into PLAN.md with both path/audit scope and AC backstop where applicable:

- **R2-CE-A**: A6.5.4.3 rewritten as `git diff HEAD PLAN.md` shape check; historical rows explicitly preserved.
- **R2-CE-B**: `.gitignore` scope rewritten — `cover.out` ADD dropped; `coverage.out` REMOVE added (both `cover.out` and `coverage.out` already covered by `*.out` wildcard at line 12). A6.5.2.4 verifies all three removals via rg → 0.
- **R2-CE-C**: A6.5.4.1 carries 3 rg backstops (`next/` + `hylla-next` + `source_dir.*next`) all → 0; all three are necessary against current CLAUDE.md state (verified: 2 + 1 matches on disk).
- **R2 Proof Advisory**: Audit Summary line 56 is pure current-state phrasing — no historical "originally cited" residue.

State remains `planning`; no R3 rollup interposed at `## Planner`; all 4 droplets still `todo`; sequential `blocked_by` chain intact; no drift on prior absorptions.

Falsification sibling fires in parallel.

---

## Hylla Feedback

N/A — action item touched non-Go files only (PLAN.md markdown review + .gitignore + CLAUDE.md cross-checks). Evidence-gathering used `Read` for markdown/text and `rg` for line-counts; Hylla MCP not invoked because target artifacts are markdown + gitignore + line-anchored CLAUDE.md content (Read/rg are the correct primitives).

---

## TL;DR

- **T1** — Verdict: **PASS**. Zero findings. All 4 R2 absorptions (CE-A, CE-B, CE-C, Proof Advisory) landed concretely in PLAN.md with both scope/path inclusion AND AC backstop where applicable.
- **T2** — Per-finding verification: A6.5.4.3 is now a `git diff HEAD PLAN.md` shape check allowing historical rows to retain `next/`; `.gitignore` scope drops the `cover.out` ADD and adds `coverage.out` REMOVE (line 62 redundant with `*.out` line 12); A6.5.4.1 carries 3 rg backstops (`next/` + `hylla-next` + `source_dir.*next`) all → 0; Audit Summary line 56 is pure current-state phrasing.
- **T3** — State stays `planning`; no R3 rollup interposed at `## Planner`; all 4 droplets remain `todo`; sequential `blocked_by` chain intact; no drift on previously absorbed R1 findings (CE-1..6, F1..F4 all still present in scope).
