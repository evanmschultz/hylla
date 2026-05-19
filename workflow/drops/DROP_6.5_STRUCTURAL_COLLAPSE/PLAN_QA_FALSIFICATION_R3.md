# DROP_6.5 Plan-QA Falsification — Round 3

## Round 3 (Falsification)

**Reviewer:** go-qa-falsification-agent (opus)
**Date:** 2026-05-18
**Verdict:** PASS (clean) — All 3 R2 CEs (1 MEDIUM + 2 LOW) and the proof advisory absorbed surgically. R3 attack surface (4 absorption-verifications + 2 recursive-CE checks + 1 cascade-vocabulary check) lands either REFUTED or EXHAUSTED with no counterexample found. Plan is ship-ready.

**Reviewer evidence basis:** Direct Reads of the post-R3 `PLAN.md` (drop), `PLAN.md` (project root), `.gitignore`, `CLAUDE.md` lines 65-80 + 200-210, `SPEC.md` lines 210-235 + 1745-1770, R2 falsification certificate + R2 proof advisory. `rg` evidence for current-state counts on `next/`, `hylla-next`, `source_dir`, `hylla_next`/`HYLLA_NEXT` underscore/uppercase variants across CLAUDE.md/PLAN.md/SPEC.md/POLYGLOT_GDD_DESIGN_NOTES.md/AGENT_CASCADE_DESIGN.md/workflow-WORKFLOW.md/AGENTS.md. No Hylla queries (this drop's surface is structural/config/docs; Hylla is Go-only).

---

### Section 0 — SEMI-FORMAL REASONING (orchestrator-facing only; not duplicated below)

(See orchestrator response for full 4-pass Section 0 block. This file carries the finalized certificate per project convention.)

---

### R2 absorption verification (R2 issues × R3 status)

| R2 # | Finding | R3 absorption | Status |
|---|---|---|---|
| **R2-CE-A (MEDIUM)** | AC A6.5.4.3 contradicted narrative (`rg "next/" PLAN.md → 0` would force builder to rewrite historical drop rows 40/41/49) | A6.5.4.3 rewritten as a `git diff HEAD PLAN.md` structured check: "changes ONLY in the Branch Context row (line 19 area) and Hylla Self-Ingest row (line 25 area); DROP_3/DROP_4/DROP_5/DROP_6 historical rows (lines 40/41/49 and surrounding) and Notes bullets are byte-identical before and after. Historical rows retain `next/` correctly (they are historical truth); only the two forward-looking rows change." | **PASS** — adopts R2-CE-A recommendation (b) exactly. Narrative + AC now agree. Yes/no-verifiable via `git diff` byte comparison. |
| **R2-CE-B (LOW)** | CE-6 absorption introduced redundant `cover.out` gitignore entry (already covered by `*.out` line 12) | 6.5.2 `.gitignore` scope rewritten as "three changes: (1) `/next/bin/` entry → `/bin/`; (2) remove dead `/hylla` entry; (3) remove redundant `coverage.out` entry (already covered by `*.out` wildcard at line 12). `cover.out`... is also already covered by `*.out`; no new entry needed." A6.5.2.4 now requires `rg "^coverage\.out$" .gitignore` → zero matches (was: `rg "^cover\.out$" .gitignore` → one match). Notes line 178 acknowledges `*.out` coverage. | **PASS** — adopts R2-CE-B recommendation (a) exactly: removes the proposed redundant add AND tidies the pre-existing `coverage.out` line 62 alongside `/hylla` removal. Aligned with `[[always-lean-clean-consistent]]`. |
| **R2-CE-C (LOW)** | AC A6.5.4.1 missed `hylla-next` (lines 75/78) and `source_dir="next"` (line 78) | A6.5.4.1 extended with two additional backstops: `rg "hylla-next" CLAUDE.md` → 0 (catches lines 75/78); `rg "source_dir.*next" CLAUDE.md` → 0 (catches line 78). Plain-prose phrasing: "These backstops close strings not matched by the `next/` pattern (no trailing slash)." | **PASS** — adopts R2-CE-C recommendation (c) exactly (both backstops). Audit Summary line 56 also updated to flag line 78 explicitly: "CLAUDE.md line 78 also contains `hylla-next` and `source_dir="next"` (no trailing slash — not matched by `next/` pattern); A6.5.4.1's additional backstops cover these." Builder reading the AC alone catches all three string variants. |
| **Proof advisory (LOW)** | Audit Summary line 56 contained historical "originally cited" wording (violated `[[plan-docs-living-only]]`) | Line 56 rewritten as pure current-state: "CLAUDE.md — ≥6 occurrences of `next/` across 3 forward-looking sections: Branch Context § (line 69 ×3 + line 75 ×1), CLI subcommand test gate § (line 206 ×2). The `rg \"next/\" CLAUDE.md` AC backstop (A6.5.4.1) catches all of them. CLAUDE.md line 78 also contains `hylla-next` and `source_dir=\"next\"` (no trailing slash — not matched by `next/` pattern); A6.5.4.1's additional backstops cover these." No "originally cited" or "audit conflated" wording remains. | **PASS** — adopts proof advisory recommendation directly. Forward-looking-only. |

R2 absorption: 4 of 4 issues structurally addressed with the recommended shape in each case. No half-absorptions, no contradiction-introducing edits.

---

### R3-specific attack-surface execution (from orchestrator prompt)

| # | Attack | Result | Reason |
|---|--------|--------|--------|
| 1 | **R2-CE-A absorption — does new A6.5.4.3 actually enforce spec?** | **REFUTED** | New A6.5.4.3 names the changed rows (Branch Context line 19, Hylla Self-Ingest line 25) AND names the untouched rows (DROP_3/4/5/6 historical rows lines 40/41/49 and surrounding + Notes bullets) explicitly. Builder runs `git diff HEAD PLAN.md`, eyeballs that only those two rows changed, the rest is byte-identical. Yes/no-verifiable. No silent-failure surface. Confirmed against on-disk root `PLAN.md`: line 19 = Branch Context paragraph (forward-looking), line 25 = Hylla Self-Ingest first bullet (forward-looking), lines 40/41 = DROP_3/4 historical rows, line 49 = `## Notes` historical bullet about DROP_3 scaffolding. Exact match to AC scope. |
| 2 | **R2-CE-B absorption — `*.out` wildcard scope sanity** | **REFUTED** | `.gitignore` read directly: line 12 = `*.out`. Per gitignore semantics (unanchored pattern, no leading slash), this matches any `.out` file at any depth — including `cover.out`, `coverage.out`, any future `*.out` artifact. The wildcard is intentionally retained: it is the canonical gitignore convention for the Go coverage tool family (comment line 11: "Output of the go coverage tool"). Removing `*.out` would re-introduce risk for any `.out` file Go tooling might create. R3 absorption correctly keeps `*.out` and removes only the redundant explicit `coverage.out` entry. (`cover.out` add was correctly dropped.) No CE here — the absorption logic is sound. |
| 3 | **R2-CE-C absorption — other CLAUDE.md staleness variants (`hylla_next`/`HYLLA_NEXT`/etc.)** | **EXHAUSTED — REFUTED** | `rg "hylla_next\|HYLLA_NEXT" CLAUDE.md PLAN.md SPEC.md` → zero matches across all three forward-looking docs. The only CLAUDE.md staleness variants on the current tree are: `next/` literal (3 lines: 69, 75, 206), `hylla-next` literal (2 lines: 75, 78), `source_dir="next"` (1 line: 78). A6.5.4.1 now covers all three via three separate `rg` backstops. No fourth variant exists on-disk. |
| 4 | **Proof advisory absorption — other historical-rollup wording elsewhere in drop PLAN.md** | **EXHAUSTED — REFUTED** | Read of drop PLAN.md lines 1-183: no other "originally", "previously cited", "was X, now Y", or "R1/R2 found X" wording survives. The only meta-text on absorption history lives in the QA round files (`PLAN_QA_*.md`) where it belongs (git log + QA files = audit trail). Drop PLAN.md `## Planner` § reads as a clean current-state design doc. Compliant with `[[plan-docs-living-only]]`. |
| 5 | **Recursive-CE risk — did R3 surgical edits introduce new asymmetry?** | **REFUTED** | Four R3 edits inspected: (a) A6.5.4.3 rewrite — net cleaner than R2 (narrative + AC now agree); (b) A6.5.4.1 backstop addition — additive, no removal; existing `rg "next/" CLAUDE.md → 0` retained; (c) 6.5.2 .gitignore scope from "add cover.out" to "remove redundant coverage.out" — cleaner end state (one less line in .gitignore, not one more); (d) Audit Summary line 56 rewrite — drop "originally cited" prose, retain factual content with line 78 backstop note. None introduces new asymmetry; each is a pure tightening. |
| 6 | **R3 absorption note check — `[[plan-docs-living-only]]` compliance at top of `## Planner`** | **REFUTED** | drop PLAN.md line 17 = `## Planner`; line 18 = blank; line 19 = `### Audit Summary (Phase 1 evidence)`. No interposed rollup line ("R3 absorbed CE-A/B/C, etc."), no historical wording. Compliant. |
| 7 | **Cascade-vocabulary — droplet states, blocked_by chain, ACs yes/no-verifiable** | **REFUTED** | Droplets 6.5.1/2/3/4 all `state: todo`. Chain `6.5.1 ← 6.5.2 ← 6.5.3 ← 6.5.4` is strict sequential (each one `Blocked by` the prior). ACs: each is `rg <pattern>` zero/N-match check, `ls` directory presence check, `git status` rename verification, or `git diff` structured byte comparison — all yes/no-verifiable. No ACs are `mage check` on a markdown-only droplet (compliant with `[[no-mage-gate-for-markdown-droplets]]`). |

---

### Extended attack-family sweep (defensive)

| # | Attack | Result | Reason |
|---|--------|--------|--------|
| 8 | **Forward-looking docs at root missed (full sweep)** | **REFUTED** | `rg "next/\|hylla-next"` across all worktree-root `.md` files except `workflow/drops/**` and the 7 legacy docs (LEGACY_PLAN.md, AGILE_PLAN.md, ARCHITECTURE.md, COST_TRACKING_PLAN.md, roadmap.md, REFACTOR.md, FINDINGS.md): non-zero only in CLAUDE.md, PLAN.md, SPEC.md. POLYGLOT_GDD_DESIGN_NOTES.md (forward-looking session-start required-reading): zero matches. AGENT_CASCADE_DESIGN.md (forward-looking): zero matches. workflow/drops/WORKFLOW.md (forward-looking): zero matches. AGENTS.md (forward-looking): zero matches. Plan scope (CLAUDE.md + PLAN.md + SPEC.md + README.md + .golangci.yml + .goreleaser.yml + ci.yml) is exhaustive at root .md+config level. |
| 9 | **SPEC.md occurrence count post-R2** | **REFUTED** | `rg -n "next/" SPEC.md` confirms exactly 5 matches: lines 216, 226, 228 (logger port section), 1752, 1757 (Wails desktop wiring). All 5 in 6.5.4 paths scope (lines 145-148). AC A6.5.4.2 backstops `rg "next/" SPEC.md` → 0. |
| 10 | **A6.5.4.6 redundancy with A6.5.4.1/2 (.golangci/.goreleaser stale check)** | **REFUTED** | A6.5.4.6 explicitly targets `.golangci.yml` and `.goreleaser.yml` — files NOT covered by A6.5.4.1 (CLAUDE.md only) or A6.5.4.2 (SPEC.md only). Defensive AC, not redundant. R2 reading confirmed both files have zero `next/`/`hylla-next` matches today; A6.5.4.6 is a no-op-most-of-the-time backstop that catches future drift if either config file picks up a stale path before 6.5.4 lands. Acceptable. |
| 11 | **`.gitignore` `*.out` semantic verification** | **REFUTED** | Per Pro Git documentation (Context7 not invoked; standard gitignore semantics): a pattern without `/` and without `**` matches the basename at any depth. `*.out` matches `cover.out`, `coverage.out`, `next/cover.out`, `next/coverage.out`, etc. The R3 absorption decision to remove the redundant `coverage.out` entry on line 62 (keep `*.out` only) is technically and semantically correct. No false-clean risk. |
| 12 | **Audit Summary line 56 backstops claim** | **REFUTED** | Line 56 claim: "A6.5.4.1's additional backstops cover these" — verified: A6.5.4.1 lists two added backstops (`rg "hylla-next" CLAUDE.md` → 0; `rg "source_dir.*next" CLAUDE.md` → 0). Both catch line 78. `rg "source_dir.*next" CLAUDE.md` returns 2 matches on the current tree (lines 75 + 78); after 6.5.4 absorption both must become 0. AC backstop will catch a builder that updates only line 75 or only line 78. Tight enforcement. |

---

### Diminishing-returns assessment

R3 absorbed all 4 R2 findings (1 MEDIUM + 2 LOW + 1 LOW proof advisory) with surgical, narrative-aligned edits. The seven primary attack vectors from the orchestrator prompt and five defensive sweep attacks all return REFUTED or EXHAUSTED-no-CE. No new asymmetries, no contradiction-introducing edits, no missed staleness variants at root .md/config level.

Per the orchestrator's diminishing-returns directive: this is the clean-PASS shape — no MEDIUM or HIGH CE landed; no LOW CE worth absorbing landed. The remaining surface (a CI underfire flagged in Notes, `next/README.md` content rewrite scope, builder discretion on `cover.out` mv-vs-rm) is fully handled by existing plan text and prior-round absorptions.

---

### Verdict — overall

**PASS (clean).**

All 4 R2 findings absorbed structurally and surgically. R3 attack surface (12 attacks across 7 primary + 5 defensive) lands either REFUTED or EXHAUSTED with no counterexample found. Plan is ship-ready for Phase 4 (build kickoff).

---

## Hylla Feedback

None — this review touched markdown / `.gitignore` / `CLAUDE.md` / `SPEC.md` / root `PLAN.md` content only. No Go source inspection required (R3 absorptions were all non-Go). Hylla is Go-only; standing rule per CLAUDE.md "Non-Go code" routes through Read / Grep / Glob directly. Used `Read` + `rg` (allowed scopes) — both efficient and correct for this surface.
