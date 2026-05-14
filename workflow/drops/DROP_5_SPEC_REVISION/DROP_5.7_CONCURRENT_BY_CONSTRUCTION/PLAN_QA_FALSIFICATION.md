# DROP_5.7 — Plan-QA Falsification Round 1

**Verdict:** fail

**Reviewer:** go-qa-falsification-agent (opus, cold-read)
**Date:** 2026-05-14
**Round:** 1
**Inputs:**
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/SKETCH.md` (R1)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.7_CONCURRENT_BY_CONSTRUCTION/PLAN.md`
- `SPEC.md` (worktree root; 1391 lines; 12 top-level sections §1-§12)
- `POLYGLOT_GDD_DESIGN_NOTES.md` Part XVII (canonical 5.7 source)
- `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` (§1 row 74; §6 cross-ref discipline)

---

## Summary

Three HIGH-severity CEs (A1 sentinel-coverage gap, A9 hidden-schema-dependency, A_open §12-References-omitted), one MEDIUM CE (A10 ceiling-formula contradiction), one MEDIUM CE (A_open SKETCH content contains workflow-version tokens that would trip §13.46), one LOW CE (A2 internal cross-ref bug), one LOW CE (A3 sentinel-without-A-bullet), one SUSPECTED-LOW (A7 Anthropic-specific model-class names in SPEC).

The HIGH-severity findings cluster around **section renumber correctness**: the SKETCH plans a §7→§12 renumber sweep but (a) miscounts SPEC's top-level section count (says 11, actually 12), (b) silently omits §12 References from the renumber, (c) the sentinel battery §13.41-§13.44 only verifies 2 of 5 header renumbers and catches at most 1-2 of ~14 inbound cross-refs. The hidden schema dependency for `enrichment_ineligible` introduces an unstated dependency on a future drop without acknowledgement. The combination would let the builder silently break inbound cross-refs across §1.1.1, §6.6.1, §8 (TUI consumer), §10 (Cloud auth), §11 (Migration sub-refs), and the §12 → §13 References slot.

Recommend planner R2 absorption for A1 (sentinel sweep), A2 (cross-ref fix), A9 (schema-slot statement), A10 (formula in SPEC content), A_open ×2 (§12-renumber + SKETCH-content cleanup). A7 routes to dev decision.

---

## Per-attack-vector results

### A1 — Renumber-completeness coverage — CONFIRMED, HIGH

Sentinel battery §13.41-§13.44 verifies exactly four cases: (a) `^## 8\. Quality bars` exists; (b) `^## 9\. Consumer contracts` exists; (c) at least one of `§10 migration|§11 deferred|§12 deferred` exists somewhere in SPEC; (d) `[FUTURE §7]` removed from §6.3. That sentinel set is grossly insufficient for the actual renumber sweep.

**Evidence — top-level header renumbers NOT verified:**
- §9 "Cloud + auth boundary" → §10: no sentinel checks `^## 10\. Cloud`.
- §10 "Migration path" → §11: no sentinel checks `^## 11\. Migration`.
- §11 "Deferred / out-of-scope" → §12: no sentinel checks `^## 12\. Deferred`.
- §12 "References" → §13: not even on SKETCH's radar (see open-ended finding below).

**Evidence — inbound cross-refs NOT verified.** Concrete enumeration from SPEC.md sweep (`rg -nE '§(7|8|9|10|11|12)\.[0-9]?'`):

| Line | Current text | After renumber | §13.41-§13.44 catches? |
|---|---|---|---|
| 17 | "§10 migration and §11 deferred" | "§11 migration and §12 deferred" | partial (§13.43 matches `§12 deferred` AFTER renumber — but ALSO matches `§11 deferred` BEFORE renumber; sentinel cannot distinguish) |
| 52 | "see §8 ... carry forward to §8" (×2) | "§9" / "§9" | NO |
| 185 | "§11 deferred rationalization" | "§12 deferred rationalization" | partial (§13.43 catches if pattern present anywhere) |
| 343 | "Roadmap-deferred per §11" | "per §12" | NO |
| 590 | "see §8.4" (Tillsyn consumer) | "see §9.4" | NO |
| 689 | "rebuild + Tillsyn dogfood lands the wiring per §10" | "per §11" | NO |
| 857 | "PDF (per §11.13 — preprocessed ...)" | "§12.13" | NO |
| 873 | "PDF-to-markdown preprocessing (out of SPEC scope; §11.13 deferred)" | "§12.13" | NO |
| 1158 | "the hosted-Hylla HTTP API (greenfield; see §9)" | "see §10" | NO |
| 1169 | "Wails desktop hosted mode: ... §9" | "§10" | NO |
| 1302 | "DROP_13: TUI rebuild on hex boundary + lykta-styling (§8.1)" | "(§9.1)" | NO |
| 1304 | "DROP_15: dogfood Tillsyn integration (§10.6)" | "(§11.6)" | NO |
| 1305 | "DROP_16: hosted API + cloud-auth (§9; greenfield)" | "(§10; greenfield)" | NO |
| 1320 | "roadmap-deferred per §11" | "per §12" | NO |
| 1324 | `## 11. Deferred / out-of-scope` (the header itself) | `## 12. Deferred` | NO |
| 1328-1340 | `§11.1` ... `§11.13` (13 sub-section anchors in the Deferred section header text) | `§12.1` ... `§12.13` | NO |

Plus existing sub-section headers in §8.1-§8.6 (Consumer contracts), §9.1-§9.4 (Cloud auth), §10.1-§10.12 (Migration) — every `### 8.X`, `### 9.X`, `### 10.X` header has to renumber and is unverified by sentinels.

**Critical: §13.43 cannot distinguish before-vs-after renumber.** The regex `§10 migration|§11 deferred|§12 deferred` matches line 17's PRE-renumber text "§10 migration and §11 deferred" (matches both alternatives) AND POST-renumber text "§11 migration and §12 deferred" (matches `§12 deferred`). If the builder forgets to renumber line 17 entirely, §13.43 still returns ≥1 → PASS. The sentinel is not load-bearing.

**Verbatim quote (SPEC.md:17, would be broken if not updated):**
> `**§1.1.1 Stdio MCP only.** The rebuild's MCP transport is stdio. HTTP transport is dropped entirely (it lives only in §10 migration and §11 deferred, never as a target capability).`

**Severity:** HIGH (would silently break ~14+ inbound cross-refs).
**Suggested resolution:** planner R2 absorb. SKETCH §4.0 needs an exhaustive inbound-ref table; sentinel battery needs §13.41-§13.44 expanded to verify (a) all 5 (now 6 — see A_open below) top-level header renumbers individually, (b) at least one inbound subsection reference for EACH renumbered section (§8.1, §9.X, §10.X, §11.X, §12.X), (c) a before-renumber NEGATIVE assertion (`grep -cE '^## 7\. Quality bars' SPEC.md` returns 0 — old §7 title MUST no longer be at §7).

### A2 — SKETCH §4.0 cross-ref bug — CONFIRMED, LOW

**Evidence (SKETCH.md:74, verbatim):**
> `All internal SPEC.md cross-references to §7.* / §8.* / §9.* / §10.* / §11.* must be updated to reflect the new numbers. Sentinel §13.5 LOCK and §14.1 verification sentence both enforce this.`

**Problem:** §13.5 is the §1.1.17 clause-(d) sentinel (`awk '/^- \*\*§1\.1\.17\b/.../ ... \(d\).*DB write.*serial'`) — DB-write-serialization check, NOT renumber enforcement. The renumber sentinels are §13.41-§13.44.

**Severity:** LOW (internal SKETCH cross-ref bug; doesn't affect builder if they read §14.1 LOCK directly; cosmetic but a planner-quality signal).
**Suggested resolution:** planner R2 — replace `§13.5 LOCK` with `§13.41-§13.44 LOCK`.

### A3 — A-bullet vs sentinel count gap — CONFIRMED, LOW

PLAN A1-A38 (38 bullets) vs SKETCH §13.1-§13.48 (48 sentinels). Mapping analysis:
- A2 covers §13.2-§13.7 (6 sentinels under one A; saves 5)
- A6 covers §13.12-§13.16 (5 sentinels under one A; saves 4)
- A1, A3-A5, A7-A38 are 1:1 — 33 sentinels
- 5 + 4 + 33 = 42 ≠ 48

Difference: 6 sentinels unaccounted. Specifically §13.10 ("§1.1.17 slot still present; not accidentally deleted") has no A-bullet. The other 5 are spread across the A2 / A6 groupings (cosmetic; A2 / A6 are reasonable group-A-bullets).

**Severity:** LOW (housekeeping; the §13.10 sentinel still runs at build-QA and the slot-deletion check is a meaningful safety net).
**Suggested resolution:** planner R2 — add A2a or A_slot anchor pointing at §13.10 for completeness; OR explicitly note in PLAN that §13.10 is a safety-net check without dedicated A-bullet.

### A4 — §1.1.17 ID rename impact — REFUTED

Searched SPEC.md for references to §1.1.17. Found 5 occurrences (lines 31, 505, 569, 827, 987). Only line 31 is the slot definition itself (stub title). The remaining 4 (lines 505, 569, 827, 987) reference §1.1.17 by section NUMBER, not by title. The 5.3 stub title "Bottom-up cascade ORDER is structurally observed" appears exactly once in SPEC (line 31, the stub itself). Replacing with the full Concurrent-by-construction invariant text breaks zero inbound cross-references.

**Verdict:** REFUTED — no counterexample.

### A5 — `[FUTURE §7]` partition coverage — REFUTED

Searched SPEC.md for `[FUTURE §` bracket markers. Found 4:
- Line 505 (§4.11) — `[FUTURE §1.1.17] / [FUTURE §7]` — 5.7 does NOT touch; DROP_5b retroactive
- Line 569 (§4.14) — same pattern — 5.7 does NOT touch; DROP_5b retroactive
- Line 827 (§6.3) — `[FUTURE §7]` — 5.7 RESOLVES to literal `§7` (sentinel §13.44 verifies)
- Line 987 (§6.7 Pass-2) — `[FUTURE §1.1.17] / [FUTURE §7]` — 5.7 does NOT touch; DROP_5b retroactive

Section anchors verified: §4.11 starts at line 488; §4.14 starts at line 540; §6.7 starts at line 904; §6.3 starts at line 810. Each bracket-marker is inside its claimed parent section. SKETCH §14.8 LOCK partition is accurate.

**Verdict:** REFUTED — no counterexample.

### A6 — Single-droplet defensibility — REFUTED

38 A-bullets is a lot, but the sentinel battery partitions cleanly:
- §13.1-§13.10: §1.1.17 invariant text + 6 falsification clauses (10 sentinels)
- §13.11-§13.20: §7 section structure + 5 sub-section headers + key terms (10 sentinels)
- §13.21-§13.30: §7 content verification (10 sentinels)
- §13.31-§13.40: §3.1.3 tuple sub-axis additions (10 sentinels)
- §13.41-§13.44: section renumbering + cross-refs (4 sentinels — UNDER-COVERED per A1)
- §13.45-§13.48: no-drop-ID + green-build discipline (4 sentinels)

QA-failure locality is preserved: if §13.5 fails, builder knows clause (d) is missing; if §13.18 fails, `enrichment_ineligible` is missing from §7.1. The single-droplet decision (SKETCH §8 + §12, PLAN.md) is defensible. SKETCH §8 explicit fallback ("5.7.1a/5.7.1b split may be warranted") gives QA agents a clean escalation path.

**Verdict:** REFUTED — no counterexample.

### A7 — §7.3 DM-LLM model-class naming — SUSPECTED, LOW

**Evidence (SKETCH.md:139, verbatim):**
> `**Cost model:** DM-LLM dispatch counts against the per-tenant LLM-call quota. DM-LLM is a cheap-model role (e.g. haiku-class); per-unit enrichment is the expensive-model role (sonnet/opus-class).`

The SPEC text would contain Anthropic-Claude-specific tier names (`haiku-class`, `sonnet-class`, `opus-class`). Hylla is a polyglot multi-provider system per §2.1 capability axis config. Naming Anthropic-specific tiers as the cost-model reference is provider-coupling.

**Verdict:** SUSPECTED — minor design tension. May be intentional (haiku/sonnet/opus is industry-standard cheap/medium/expensive shorthand). Routes to dev decision.

**Suggested resolution:** dev decision. If kept, leave as illustrative example with "e.g." softening (already present). If changed, paraphrase to "cheaper-model role" / "expensive-model role" without provider-specific tier names.

### A8 — §7.4 multi-form version pinning scope — REFUTED

Part XVII.4 is a single compatibility paragraph. SKETCH §4.5 includes it as one paragraph within §7.4 multi-tenant dispatch. No scope creep — the paragraph is bounded and explicitly cross-refs §3.1.3 `scope_binding.artifact_allow` (a 5.2 deliverable). It does not crowd 5.5's config-cascade territory because the paragraph describes RESOLUTION semantics (already-defined `version_pin` shape), not config STORAGE.

**Verdict:** REFUTED.

### A9 — `enrichment_ineligible` state has no §4.1.1 predicate home — CONFIRMED, HIGH

**Evidence — SKETCH §4.2 (line 91, verbatim):**
> `enrichment_ineligible — node exists as a stub (external artifact, stdlib module, or is_external_non_ingested=true target) and will NEVER receive enrichment. For ORDER purposes, enrichment_ineligible is treated identically to enriched — it satisfies the dep-set constraint without blocking downstream dispatch.`

**Evidence — SPEC.md §4.1.1 (line 365-385):** the enrichment_* predicate registry contains exactly 5 sibling predicates:
```
enrichment_algo_provenance: string @index(hash) .
enrichment_algo_version:    string @index(hash) .
enrichment_review_due:      bool   @index(bool)  .
enrichment_last_reviewed_at: datetime            .
enrichment_review_pass:     int                  .
```

There is no `enrichment_status` predicate. There is no boolean `enrichment_complete` predicate. There is no enum-typed field that carries the value `enriched` or `enrichment_ineligible`.

The 5.3-landed §6.3 (line 819, verbatim) already uses this state implicitly:
> `parent enrichment MUST NOT begin until ALL members of a node's dep-set ... have reached status enriched.`

So 5.3 inherited an implicit-state pattern with no schema slot, and 5.7 EXTENDS that pattern to a second state value (`enrichment_ineligible`) without authoring the schema slot. After 5.7 lands, the SPEC will reference two state values (`enriched`, `enrichment_ineligible`) that have no per-node predicate home.

The §6.7 facet `is_external_non_ingested: bool` (line 978) is on EDGES (dep edges to stub targets), not on NODES. It is not the per-node state slot.

This is a hidden dependency on a future drop (probably 5.5 config-cascade or DROP_8 algorithm registry) that no one has acknowledged. SKETCH §14.2 LOCK celebrates that the resolution is "EXPLICIT: the state is named, queryable, and surfaced" — but it is NOT queryable without a schema slot.

**Severity:** HIGH (silent hidden dependency; the SPEC text will read as authoritative while the schema doesn't actually support the state).

**Suggested resolution:** planner R2 absorb OR dev decision. Three options:
1. Add a 6th predicate to §4.1.1 (`enrichment_status: string @index(hash)` with enum `{ enriched, enrichment_ineligible }`) — owned by 5.7 or routed to a tiny 5.X micro-drop.
2. Reframe `enrichment_ineligible` as a logical view derived from existing predicates (e.g. `is_external_non_ingested=true` AND `enrichment_review_due=false` AND `enrichment_review_pass=0`) — explicitly call this out in SPEC §7.1.
3. Explicitly defer the schema-slot to a later drop, name the future drop, and add a `[FUTURE §X]` bracket marker in §7.1 the same way §6.3 originally bracketed `[FUTURE §7]`.

### A10 — `concurrency_max` ceiling enforcement: silent vs loud — CONFIRMED, MEDIUM

**Evidence — SKETCH §14.3 LOCK (line 397, verbatim):**
> `A per-spawn capability_tier.concurrency_max value NEVER raises the worker pool above the process-wide ceiling. If concurrency_max > process_ceiling, the effective value is min(concurrency_max, process_ceiling). The SPEC text must make this explicit. No silent override.`

**Problem 1: `min(...)` IS silent override.** Per project memory `feedback_fail_loud_always`: "no silent default-coercion is always wrong; surface, error, validate-loudly." If user sets `concurrency_max=200` and `process_ceiling=16`, returning effective value `min(200,16)=16` is silent clamping — no warning, no error, no user-visible signal. The LOCK contradicts itself: claims "No silent override" while specifying a silent-clamp formula.

**Problem 2: SPEC content (§4.3 SKETCH content) does NOT include the formula.** SKETCH §4.3 only states "Process-wide ceiling enforced: a per-spawn `concurrency_max` NEVER raises the pool above the process-wide ceiling." The `min(...)` formula and "no silent override" assertion are in §14.3 LOCK only, not in §4.3 SPEC-content. Builder authoring §7.2 might write "ceiling enforced" without the formula. Sentinel battery does not check that the formula is in SPEC.

**Problem 3: `process_ceiling` value is not defined.** The SKETCH never says what the process ceiling IS. The pool-size formula is `min(NumCPU * 2, 16)` so the implicit ceiling might be 16, or might be unbounded — unclear.

**Severity:** MEDIUM (loud-vs-silent contract violation + missing SPEC content + undefined ceiling).

**Suggested resolution:** planner R2 absorb. SKETCH §4.3 should include explicit SPEC text:
- The `min(concurrency_max, process_ceiling)` formula OR a fail-loud rule (validate-time error when `concurrency_max > process_ceiling`).
- An explicit `process_ceiling` definition or pointer to where it's defined (5.5 config-cascade).
- If `min(...)` is intended, require a structured WARNING-level log entry on each clamp event so it isn't silent.

### A11 — Inherited-input verification — REFUTED

Verified 5 inherited anchors:
- §1.1.17 stub (SPEC.md:31) — full text quoted in SKETCH §3.1; matches.
- §6.3 (SPEC.md:810-832) — bottom-up ORDER + boundary sentence + bracket marker at line 827; matches SKETCH §14.8.
- §6.7 (SPEC.md:904-1015) — refined-hybrid model + `is_external_non_ingested` facet at line 978; matches SKETCH §4.2.
- §4.1.1 (SPEC.md:365-388) — 5 enrichment_* predicates; matches SKETCH §13.18 sentinel expectation.
- §4.2.1 (SPEC.md:399-403) — doc.* / concept.* / paper.* type families; not directly referenced in 5.7 SKETCH.

No drift between SKETCH wording and inherited SPEC anchors.

**Verdict:** REFUTED.

### A12 — Stale-concept axis sweep — REFUTED

Swept SKETCH.md + PLAN.md for:
- v2 / version 2 / next-gen / Hylla 2 / successor — only hit is "tillsyn@v2.1" (an artifact ref EXAMPLE, not Hylla naming). Cleared.
- silent default / coercion / override / fallback / shadow — only hits are SKETCH §14.2 "no silent coercion" (rule statement, not violation) and §14.3 "no silent override" (rule statement — but see A10 for the contradiction with the `min(...)` formula).
- historical / resolved by / previously — only hits are forward-looking deferred-items lists (§9 in SKETCH = "deferred items NOT in 5.7 scope" = the WILL-BE-resolved list). No backward-looking historical-resolution rollups. Cleared.

**Verdict:** REFUTED.

---

## Open-ended findings (outside the A1-A12 scope)

### A_open.1 — §12 References renumber omitted — CONFIRMED, HIGH

**Evidence — SKETCH.md:297 (verbatim):**
> `Before 5.7: SPEC.md has 11 numbered top-level sections (§1 through §7 Quality bars = current §7, then continuing...). After 5.7: 12 numbered top-level sections.`

**Evidence — SPEC.md actual section count (`rg '^## [0-9]+\.' SPEC.md`):**
```
11:## 1. Mission + invariants
56:## 2. Functional inventory — current tree
201:## 3. Rebuild target — concepts as contracts, implementations clean-slate
347:## 4. Cross-artifact graph + concept/category-edge model
578:## 5. Capability axes + dynamic stdio MCP
711:## 6. Polyglot tree-sitter ingestion
1084:## 7. Quality bars
1123:## 8. Consumer contracts
1201:## 9. Cloud + auth boundary
1240:## 10. Migration path (internal continuity only)
1324:## 11. Deferred / out-of-scope
1344:## 12. References
```

**SPEC currently has 12 top-level sections, NOT 11.** §12 "References" exists at line 1344. The SKETCH miscounts. After 5.7's planned renumber sweep:
- SKETCH §4.0 lists 5 renumbers: §7→§8, §8→§9, §9→§10, §10→§11, §11→§12.
- §12 References is NEVER mentioned for renumbering.
- After SKETCH-as-written executes: new §7 Execution Model inserted; current §7-§11 shift up by 1; current §12 References stays at §12. Result: TWO §12 sections (the new "Deferred / out-of-scope" from old §11 AND the existing "References").

**Sentinel battery does not catch this.** No sentinel verifies a §13 References header, or a unique-§12 invariant.

**Verbatim quote — SPEC.md:1344:**
> `## 12. References`

**Severity:** HIGH (planner-arithmetic error; would produce duplicate §12 in SPEC.md OR silent overwrite of References content).

**Suggested resolution:** planner R2 absorb. SKETCH §4.0 + §11 (section-count-impact) + sentinel battery §13.41-§13.43 ALL need:
- Update the section count claim (§11): "Before 5.7: SPEC.md has 12 numbered top-level sections. After 5.7: 13 numbered top-level sections."
- Add §12 → §13 to the SKETCH §4.0 renumber table.
- Add a sentinel `grep -E '^## 13\. References' SPEC.md` returns ≥1.
- Add a sentinel `grep -cE '^## 12\. References' SPEC.md` returns 0 (negative: old §12 References must NOT remain at §12).
- Add a sentinel `grep -cE '^## 12\. Deferred' SPEC.md` returns ≥1 (positive: new §12 IS Deferred, not References).

### A_open.2 — SKETCH content samples contain workflow-version tokens — CONFIRMED, MEDIUM

**Evidence — SKETCH.md:118 (verbatim):**
> `CPU-bound algorithms (embeddings, tree-walks) and LLM-call-bound algorithms (summarization, concept-extraction) may carry per-algo concurrency caps to prevent rate-limit saturation. Default values + per-algo overrides are defined in the algorithm registry (§4.3 + 5.5/5.6 territory). This sub-section declares that per-algo caps EXIST; exact defaults are registry-owned.`

**Evidence — SKETCH.md:114, 155, 156 (verbatim samples):**
> `Per-tenant goroutine slot count from L_3 / L_4 config (5.5 territory). One tenant cannot starve the pool.` (line 114)
>
> `Tenant config isolation: L_3 / L_4 config layers are per-tenant (5.5 territory; §7.4 references).` (line 155)
>
> `Algo registry MAY be shared (5.6 territory) but per-tenant algo_provenance_allowlist (§3.1.3 trust group) controls visible algos.` (line 156)

**Problem:** SKETCH §4.3-§4.5 are the SPEC-content sections the builder copies into §7.2-§7.4. They contain `5.5 territory`, `5.6 territory`, and bare `5.5/5.6` workflow-version tokens. If builder verbatim-copies, the SPEC.md diff will contain those tokens, and sentinel §13.46 (`grep -cE '^\+.*[^§\d]\b5\.[1-7]\b'`) will trip.

The SKETCH does carry §2.9 "No DROP-IDs in SPEC text" + §13.46 sentinel — but the SKETCH content itself violates the discipline. Builder must paraphrase to remove the tokens, and the SKETCH does not give per-paragraph paraphrasing guidance. Risk: builder either trips the sentinel (build-QA fail) or paraphrases differently than planner intended (silent semantic drift).

**Severity:** MEDIUM (builder-workflow friction + sentinel-trip risk).

**Suggested resolution:** planner R2 absorb. SKETCH §4.3-§4.5 SPEC-content sections should be rewritten as drop-in-ready prose with NO `5.X territory` / `5.X` workflow tokens. Acceptable replacements:
- "5.5 territory" → "config-cascade-layer SPEC scope" or "a future config-cascade SPEC-revision drop"
- "5.6 territory" → "a future algorithm-registry SPEC-revision drop"
- Specific routing notes (which drop owns what) stay in SKETCH §9 Deferred-items, NOT in the SPEC-content sections §4.3-§4.5.

---

## Inputs verified (anti-fabrication audit)

Each CE above is backed by a Read tool call this session:
- SPEC.md offset=1, limit=200 (sections §1-§2 + top-level header verification)
- SPEC.md offset=800, limit=200 (§6.3, §6.6, §6.7 verification — bracket markers + dep facets)
- SPEC.md offset=212, limit=60 (§3.1.3 Sub-axis registry table header verification)
- SPEC.md offset=365, limit=40 (§4.1.1 enrichment_* predicate registry)
- SPEC.md offset=1123, limit=120 (§8 / §9 / §10 sub-section anchors)
- SPEC.md offset=1320, limit=71 (§11 / §12 sections + tail)
- SKETCH.md full read (440 lines)
- PLAN.md full read (139 lines)
- POLYGLOT_GDD_DESIGN_NOTES.md offset=1209, limit=125 (Part XVII canonical source)
- OWNERSHIP_CONTRACT.md offset=122, limit=35 (§6 cross-ref discipline)
- OWNERSHIP_CONTRACT.md line 74 spot-check via rg (row 74 stub-deadlock)
- Multiple rg sweeps for cross-ref + bracket-marker + version-token enumeration.

Verbatim quotes ≤2 lines each, source-line cited per CE.

---

## Hylla Feedback

N/A — this round's evidence collection touched only non-Go artifacts (SPEC.md, SKETCH.md, PLAN.md, POLYGLOT_GDD_DESIGN_NOTES.md, OWNERSHIP_CONTRACT.md). Hylla (Go-only ingest) does not apply.
