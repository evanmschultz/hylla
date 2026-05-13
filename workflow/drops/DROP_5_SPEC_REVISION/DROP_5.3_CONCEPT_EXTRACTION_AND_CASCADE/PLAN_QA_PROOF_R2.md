## Plan — Round 2

**Reviewer:** go-qa-proof-agent (subagent)
**Date:** 2026-05-13
**Mode:** COMPLETENESS SWEEP per dev directive 2026-05-13 ("DO that with QA following you. Make sure NOTHING is missed!" + "We want our plan files clean and clear. We DON'T want any old or misleading context!")
**Scope:** PLAN R2 (A1-A38) vs SKETCH R3 (§13.1-§13.50 sentinels + §14.1-§14.25 LOCKS) + 5 research streams + 8 dev decisions + plan-QA R1 absorption + 5 surgical updates (POLYGLOT_GDD_DESIGN_NOTES Part XIX REVISED + Part XX NEW; REFINEMENTS DROP_5.3 section; OWNERSHIP_CONTRACT §1 table + §2 slot table; FILE_UPDATE_TRACKER).
**Inputs read:** PLAN R2, SKETCH R3, POLYGLOT_GDD_DESIGN_NOTES (Part IV / XVIII / XIX REVISED + XX NEW), REFINEMENTS DROP_5.3 section, OWNERSHIP_CONTRACT §1 + §2 + §6, FILE_UPDATE_TRACKER, PLAN_QA_PROOF.md (R1), PLAN_QA_FALSIFICATION.md (R1), all 5 RESEARCH/*.md deliverables.

---

## §1. Findings — sentinel-to-A-bullet completeness

Cross-walk every SKETCH R3 §13.X sentinel against the A-bullet that names it. Every sentinel ID must map to ≥1 A-bullet.

| Sentinel | Sentinel intent | A-bullet | Covered? |
|---|---|---|---|
| §13.1 | `algo_provenance=llm-concept-extraction` ≥1 in §4.11 | A1 | yes |
| §13.2 | `human-curated` ≥2 | A2 | yes |
| §13.3 | `enrichment_review_due` ≥3 | A4 (named) | yes |
| §13.4 | 5 enrichment_* sibling predicates each named | A3 | yes |
| §13.5 | `@index(bool)` ≥1 in §4.1.1 | A4 | yes |
| §13.6 | `@index(hash)` ≥7 | A4 | yes |
| §13.7 | §6.3 bottom-up + level/dep/enrich | A5 | yes |
| §13.8 | §6.3 SCC / strongly-connected ≥1 | A7 | yes |
| §13.9 | §6.3 multi-root / independent cascade ≥1 | A6 | yes |
| §13.10 | §6.3 children never re-touch ≥1 | A8 | yes |
| §13.11 | §6.6 ingest-all ≥1 | A10 | yes |
| §13.12 | §6.6 skip-list ≥1 | A10 | yes |
| §13.13 | go.sum/Cargo.lock/node_modules ≥2 | A11 | yes |
| §13.14 | go.mod/requirements.txt/package.json ≥2 | A11 | yes |
| §13.15 | 5 predicate grammar each ≥1 in §6.6.5 | A12 | yes |
| §13.16 | NEW §6.7 heading ≥1 | A13 | yes |
| §13.17 | §6.7 refined-hybrid ≥1 | A14 | yes |
| §13.18 | §6.7 deps_internal ≥1 | A14 | yes |
| §13.19 | §6.7 deps_stdlib ≥1 | A14 | yes |
| §13.20 | §6.7 deps_external ≥1 | A14 | yes |
| §13.21 | §6.7 code-domain edges (contains/depends_on/defines_value_of) ≥3 | A15 | yes |
| §13.22 | §6.7 doc-domain edges (contains/cites/references/links_to) ≥4 | A15 | yes |
| §13.23 | §6.7 concept-domain edges ≥3 | A15 | yes |
| §13.24 | §6.7 `dep_target_kind` ≥1 | A15 | yes |
| §13.25 | §6.7 `is_test_only` ≥1 | A16, A19 | yes |
| §13.26 | §6.7 `is_cross_language` ≥1 | A16, A20, A22 | yes |
| §13.27 | §6.7 DepManifestParser ≥1 | A18 | yes |
| §13.28 | §6.7 StdlibDetector ≥1 | A18 | yes |
| §13.29 | §6.7 `target_id: string @index(hash)` ≥1 | A21 | yes |
| §13.30 | ta-patterns archival — old §6.7 prose removed | A13 | yes |
| §13.31 | doc.* type families ≥10 | A23 | yes |
| §13.32 | `concept.Concept` ≥1 | A23 | yes |
| §13.33 | `paper.Paper`/`paper.Reference` ≥2 | A23 | yes |
| §13.34 | `node_language: string @index(hash)` ≥1 | A24 | yes |
| §13.35 | §4.X cadence mode enum (4 values) ≥4 | A25 | yes |
| §13.36 | `sample_rate` ≥1 | A25 | yes |
| §13.37 | `min_confidence_delta` ≥1 | A25 | yes |
| §13.38 | `§1.2.4.5` ≥1 | A28 | yes |
| §13.39 | `summary_long_only` ≥2 | A28, A29 | yes |
| §13.40 | `concept_extraction_only` ≥2 | A28 | yes |
| §13.41 | §1.1.17 bullet ≥1 | A30 | yes |
| §13.42 | §1.1.17 dep-set language ≥1 | A30 | yes |
| §13.43 | §1.1.17 level-by-level-serial language ≥1 | A30 | yes |
| §13.44 | §1.1.17 forbidden-content ≤2 lines | A31 | yes |
| §13.45 | §6.3 `[FUTURE §1.1.17]` → `§1.1.17` resolved | A9 | yes |
| §13.46 | §1.1.X slot preservation ≥15 | A32 | yes |
| §13.47 | No workflow drop-IDs in diff | A33 | yes |
| §13.48 | No `v2` Hylla-framing in diff | A34 | yes |
| §13.49 | No bare "forthcoming" in diff | A35 (A2 partial) | yes |
| §13.50 | `mage check` exits 0 | A37 | yes |

**Reverse check — A-bullets without a §13.X sentinel hook:** A17 (two-pass dep resolution — narrative-only; no sentinel), A26 (cadence defaults — narrative-only; no sentinel), A27 (§3.1.3 cadence "Shape pending" removal — narrative + grep), A29 (§3.1.3 doc_files "pending" removal — uses §13.39 indirectly), A36 (heading sigil normalization — uses inline grep, not numbered sentinel), A38 (parent_id + tail_symbol retention — narrative; no sentinel).

**Verdict §1:** Sentinel-to-A-bullet mapping is COMPLETE. Every numbered sentinel §13.1-§13.50 maps to ≥1 A-bullet. The 6 sentinel-less A-bullets (A17, A26, A27, A29, A36, A38) all carry inline verification rules — explicit narrative gates that build-QA can attack without a §13.X anchor. No missing-sentinel finding.

---

## §2. Findings — LOCK-to-doc completeness

Cross-walk every SKETCH R3 §14.X LOCK against the doc(s) reflecting it.

| LOCK | Concept | Reflection — PLAN | Reflection — design notes | Reflection — OWNERSHIP_CONTRACT |
|---|---|---|---|---|
| §14.1 | Single droplet | Single droplet `5.3.1` declared; Notes "Single-droplet rationale" | n/a (drop-level) | n/a |
| §14.2 | review_cadence default disabled + startup warning | A26 | Part IX.2 (R2 source); Part XIX/XX silent | n/a |
| §14.3 | enrichment_* flat 5 predicates (NEW R3) | A3, A4 | Part XIX.0 banner CORRECTION + bullet point | §1 row "enrichment_* as 5 sibling top-level @index'd predicates" |
| §14.4 | Merge-cascade children-never-re-touched HARD | A8 | Part IV.3 + XIX (implicit) | (carried across rows) |
| §14.5 | Ingest-all-minus-skip-list | A10, A11 | Part XVIII.1 | §1 row "Ingest-all-minus-binary-skip-list pattern" |
| §14.5.1 | 5-predicate skip-list grammar (Mac fix) | A12 | Part XVIII.2 (does NOT yet name basename_prefix — see §5 below) | §1 row "Skip-list contents" |
| §14.6 | algo_scope entry format defers to 5.6 | A25 inline | n/a | §1 row "Algorithm registry deep detail" (5.6 ownership) |
| §14.7 | Tier-2 always-skip unconditional | A28 | Part I.2.3 | n/a |
| §14.8 | summary_policy.doc_files composes with per_kind | A28 | Part IV.4b | n/a |
| §14.9 | Concept-edges use same canonical-ID | A1 (cross-ref via "§4.10") | Part V.1.4 | §1 row "Concept canonical-ID hybrid" (5.6 ownership) |
| §14.10 | §1.1.17 — 5.3 lands stub; 5.7 owns full clauses | A30, A31 | Part XVII (5.7 scope) | §2 row §1.1.17 |
| §14.11 | No Go code in 5.3 | A37 | n/a | (SKETCH §2.7) |
| §14.12 | Multi-root: N independent cascades | A6 | Part IV.2 | n/a |
| §14.13 | Cyclic deps: SCC-collapse | A7 | Part IV.2 (implicit) | n/a |
| §14.14 | on-write cadence is BACKGROUND | A26 | Part IX.2 | n/a |
| §14.15 | Forward-pointer form is bracket-marker `[FUTURE §X]` | A2, A33, A35 | n/a (cross-doc convention) | §6 cross-ref discipline addendum |
| §14.16 | Dep-tracking refined-hybrid (c') + 3 polyglot corrections | A13, A14, A15, A18, A20 | Part XIX.0 banner block | §1 row "Dep model — refined-hybrid (c')" |
| §14.17 | target_id `string @index(hash)`; NO scheme registry | A21 | Part XIX.0 third bullet ("target_id is `string @index(hash)` — NO scheme registry") | §1 row "Cross-graph + cross-artifact + external-non-ingested target IDs" |
| §14.18 | No language-prefix in IDs | A24, A38 | Part XVIII.4 (multilingual node-level field); Part XIX (implicit) | §1 row "`node_language: string @index(hash)`" |
| §14.19 | KEEP parent_id (containment direction) | A38 | n/a (Stream E body) | §1 row "`parent_id: string @index(hash)` retention" |
| §14.20 | KEEP tail_symbol + per-language derivation | A38 | n/a (Stream E body) | §1 row "`tail_symbol: string @index(term)` retention" |
| §14.21 | ta-as-library path (NOT MCP composition) | A23 (indirect via doc.* stub commit) | Part XX.3 | §1 row "ta-as-library path" |
| §14.22 | doc.* / concept.* / paper.* type families as stubs in 5.3 | A23 | Part XX (architecture-level); Part V (concept-side) | §1 row "doc.* / concept.* / paper.* type families" |
| §14.23 | Shape-enum LLM-classification hybrid (Layer 2) | n/a (per-format adapter scope — NOT 5.3 SPEC) | Part XX.1 | §1 row "Doc-side parsing 3-layer architecture" |
| §14.24 | Hexagonal violation fix is DROP_6+ precondition | n/a (out-of-scope per SKETCH §10) | n/a (REFINEMENTS DROP_5.3 entry) | §1 row "Hexagonal violation fix" |
| §14.25 | Code ID-gen is deterministic but Go-shaped — per-language IDBuilder in DROP_5b | A38 (negative bullet — no SPEC author here) | n/a (REFINEMENTS DROP_5.3 entry) | §1 row "Per-language `IDBuilder` port" |

**Verdict §2:** LOCK-to-doc reflection is COMPLETE. Every §14.X LOCK is reflected in at least one of PLAN R2 / design notes / OWNERSHIP_CONTRACT. LOCKS §14.23-§14.25 are correctly OUT-OF-SCOPE for 5.3 SPEC authoring and live as design-notes Part XX + REFINEMENTS DROP_5.3 entries + OWNERSHIP_CONTRACT cross-sub-drop boundary rows.

**Sub-finding §2.1 [Axis: spec-conformance] [severity: low] — POLYGLOT_GDD_DESIGN_NOTES Part XVIII.2 does NOT name `basename_prefix` predicate.** SKETCH §14.5.1 + PLAN A12 + REFINEMENTS DROP_5.3 do name it (Mac resource fork fix from plan-QA F7). Part XVIII.2 still lists the original 4-predicate-style content groups without explicit `basename_prefix` predicate-name reflection. Build-QA fact-check this against actual SPEC text — the SPEC §6.6.5 must declare 5 predicates per A12 sentinel §13.15. Part XVIII.2 is design-notes (historical input); SPEC text is the contract. NOT a blocker; design-notes can be refreshed in a future sweep. → evidence: POLYGLOT_GDD_DESIGN_NOTES.md lines 1346-1356 (XVIII.2) vs SKETCH §14.5.1 vs PLAN A12. → fix_hint: optional design-notes patch to add Mac-resource-fork `._*` to XVIII.2 OS-junk group; non-blocking.

---

## §3. Findings — research-to-doc completeness

For each of the 5 research streams, verify the key recommendations are reflected in at least one canonical doc (SKETCH R3 / PLAN R2 / OWNERSHIP_CONTRACT / REFINEMENTS / design notes).

### Stream A (DGraph v25 dep-tracking shape)

| Stream A finding | Reflection |
|---|---|
| Current Hylla DOES use @facets (storage.go:515-526, 546-561, 829, 951) — correction from prior schema-file-only reading | SKETCH §7 preamble; design notes XIX.0 banner; OWNERSHIP_CONTRACT §1 row "Dep model" |
| `@facets(eq(...))` FILTER syntax UNKNOWN; retrieve-and-filter-client-side fallback | SKETCH §7.5 + §14.16; PLAN A16 (escalate Path A/B); REFINEMENTS §6 |
| Refined-hybrid (c'): 3-layer (denormalized scalars + typed [uid] @reverse + @facets) | SKETCH §7.1, §14.16; PLAN A14; design notes XIX.0; OWNERSHIP_CONTRACT §1 |
| 3-way universal trichotomy `deps_internal/deps_stdlib/deps_external` REPLACES Hylla's 4-way Go-influenced | SKETCH §7.2, §14.16; PLAN A14; design notes XIX.0 CORRECTION 1; OWNERSHIP_CONTRACT §1 row "dep_kind trichotomy" |
| `code.depends_on_package` collapses to facet `dep_target_kind` | SKETCH §7.3; PLAN A15; design notes XIX.0 CORRECTION 2 |
| NO stringified-JSON relation maps | SKETCH §7.1; design notes XIX.0 CORRECTION 3 |
| `enrichment_metadata` JSON-blob REJECTED — 5 sibling top-level scalars instead | SKETCH §4; PLAN A3, A4; design notes XIX.0 fourth bullet; OWNERSHIP_CONTRACT §1 |
| `target_id: string @index(hash)`; NO scheme registry | SKETCH §7.9, §14.17; PLAN A21; design notes XIX.0 third bullet; OWNERSHIP_CONTRACT §1 |

Reflection coverage: COMPLETE.

### Stream B (doc parsing libs)

| Stream B finding | Reflection |
|---|---|
| Stream B pre-dev-pivot recommendation: goldmark + ta-as-MCP-composition — REJECTED by dev | SKETCH R3 supersession notice; design notes XX header note; FILE_UPDATE_TRACKER major corrections row 2 |
| pdfcpu for general PDF (license pending) | SKETCH §15.22; design notes XX.4 table; REFINEMENTS DROP_5.3 library-license row |
| Academic-PDF parser gap (no pure-Go option) — Layer 2 LLM-shape-classification fallback | SKETCH §15.19; design notes XX.1 (Layer 2) + XX.6; REFINEMENTS DROP_5.3 |
| unioffice REJECTED (commercial metered-key) | SKETCH §15.22; design notes XX.3 dep-license alignment; REFINEMENTS DROP_5.3 |
| Format defer set (`.doc`, `.rst`, `.adoc`, `.org`) | SKETCH §15.20; design notes XX.6; REFINEMENTS DROP_5.3 |

Reflection coverage: COMPLETE.

### Stream C (Hylla audit)

| Stream C finding | Reflection |
|---|---|
| Flagship: hexagonal violation at `next/internal/ports/parser.go:5-13` imports `golang.*` | SKETCH §10 OUT-OF-SCOPE + §14.24; OWNERSHIP_CONTRACT §1 row "Hexagonal violation fix"; REFINEMENTS DROP_5.3 |
| `code.Block` decomp into language-neutral core + per-language extensions | SKETCH §10 OUT-OF-SCOPE; OWNERSHIP_CONTRACT §1 row "code.Block decomposition"; REFINEMENTS DROP_5.3 |
| Per-language IDBuilder (current Go-shaped) | SKETCH §14.25; OWNERSHIP_CONTRACT §1 row "Per-language IDBuilder"; REFINEMENTS DROP_5.3 |
| `code.Comment` first-class node — post-MVP | SKETCH §10 (post-MVP) + §15.17; REFINEMENTS DROP_5.3 |
| CLI 15.8KLOC monolith — post-MVP | SKETCH §15.18 (mentioned in §10); REFINEMENTS DROP_5.3 |
| Tree-sitter grammar dispatch abstraction — DROP_5c/5b precondition scope | REFINEMENTS DROP_5.3; (NOT a new SKETCH LOCK — accepted as part of hexagonal fix scope) |
| Dual-write anti-pattern (JSON map + denormalized list) | Same as Stream A CORRECTION 3 — covered |

Reflection coverage: COMPLETE.

### Stream D (ta polyglot summary)

| Stream D finding | Reflection |
|---|---|
| ta-as-library path (NOT MCP composition) — dev correction | SKETCH §14.21; design notes XX.3; OWNERSHIP_CONTRACT §1 row "ta-as-library path" |
| ta `internal/` → `pkg/` restructure (Stream D §8 plan) | SKETCH §15.23; design notes XX.3; REFINEMENTS DROP_5.3; POLYGLOT_REQUIREMENTS_FOR_TA.md §8 (cross-org) |
| Doc-side 3-layer architecture (ta-shapes / LLM-classification / line-count) | SKETCH §14.23; design notes XX.1 |
| Per-format adapter mapping (md/pdf/docx/txt → `internal/lang/<format>/`) | Design notes XX.4 table; OWNERSHIP_CONTRACT §1 row |
| 22-entry shape-enum lives in POLYGLOT_REQUIREMENTS_FOR_TA.md §4.1 | SKETCH §5.1 footnote; design notes XX.1 (Layer 1) |
| Cross-repo authoring blocked (sandbox gap) | REFINEMENTS DROP_5.3; FILE_UPDATE_TRACKER major corrections row 4 |

Reflection coverage: COMPLETE.

### Stream E (ID-gen + parent_id + tail_symbol)

| Stream E finding | Reflection |
|---|---|
| dev's claim "parent_id isn't in old hylla" — empirically FALSE (schema:19). Containment direction. KEEP. | SKETCH §7.11, §14.19; PLAN A38; OWNERSHIP_CONTRACT §1 row "`parent_id` retention" |
| dev's claim "tail_symbol just derivable, drop field" — substance correct; field exists for `@index(term)` fast token-search. KEEP + per-language derivation in DROP_5b. | SKETCH §14.20; PLAN A38; OWNERSHIP_CONTRACT §1 row "`tail_symbol` retention" |
| ID-gen IS deterministic; input ontology Go-shaped. Per-language IDBuilder lands DROP_5b. | SKETCH §14.25; PLAN A38; REFINEMENTS DROP_5.3 |
| NO language-prefix in IDs (dev decision 2026-05-13) | SKETCH §14.18; PLAN A24, A38; OWNERSHIP_CONTRACT §1 row "`node_language`" |

Reflection coverage: COMPLETE.

**Verdict §3:** Every key research-stream finding is reflected in at least one canonical doc. No research-to-doc gap.

---

## §4. Findings — dev-decision-to-doc completeness

For each of the 8 dev decisions from 2026-05-13, verify reflection.

| Dev decision (2026-05-13) | LOCK | PLAN reflection | OWNERSHIP_CONTRACT row |
|---|---|---|---|
| 1. Refined-hybrid (c') for dep tracking | §14.16 | A13, A14, A15 | row "Dep model — refined-hybrid (c')" |
| 2. enrichment_* as 5 sibling top-level predicates (NOT JSON wrapper) | §14.3 | A3, A4 | row "enrichment_* as 5 sibling top-level @index'd predicates" |
| 3. §6.7 supersede existing ta-patterns; archive to RESEARCH/ta_inspiration_history.md | §14.16 (implicit); SKETCH §7 preamble explicit | A13 | (FILE_UPDATE_TRACKER tracks archive) |
| 4. ta-as-library (NOT MCP composition) | §14.21 | A23 (indirect) | row "ta-as-library path" |
| 5. doc.* / concept.* / paper.* type families as STUBS in 5.3 | §14.22 | A23 | row "doc.* / concept.* / paper.* type families" |
| 6. code.Block decomp DEFERRED to DROP_5b retroactive | n/a (out-of-scope LOCK §14.24/25 family) | A38 (cross-sub-drop boundary in Scope section) | row "`code.Block` decomposition" |
| 7. NO language-prefix in node IDs; node_language as attribute | §14.18 | A24, A38 | row "`node_language`" |
| 8. KEEP parent_id + KEEP tail_symbol + per-language derivation | §14.19, §14.20 | A38 | rows "parent_id retention", "tail_symbol retention" |

**Verdict §4:** Each of the 8 dev decisions has LOCK + PLAN A-bullet (where SPEC text needed) + OWNERSHIP_CONTRACT row coverage. No dev-decision-to-doc gap.

**Cross-axis check — `§6.7 supersede` vs `archive ta-patterns prose`:** SKETCH §7 preamble says "REPLACES existing §6.7 ta-patterns content; archived to `RESEARCH/ta_inspiration_history.md`." PLAN A13 names both removal (sentinel §13.30 `'Patterns from ta worth evaluating'` returns 0) and archive file creation in the same diff. FILE_UPDATE_TRACKER lists `ta_inspiration_history.md` as "pending archive — builder does this during Phase 4". COMPLETE.

---

## §5. Findings — no-stale-content verification

Per dev directive "DON'T want any old or misleading context!", verify no obsoleted R1/R2 framing remains in the 5 surgical updates + SKETCH R3 + PLAN R2.

### §5.1 SKETCH R3 self-consistency

R3 is a clean rewrite per its own header ("R3 clean rewrite — supersedes R2 in full per dev directive 2026-05-13"). Spot checks:

- **"Option B" framing**: appears once in §7 preamble — *"Per Stream A: current Hylla DOES use `@facets` at storage layer ... The pure-'no facets' framing in prior R2 was wrong. Refined-hybrid (c') with three polyglot corrections is the chosen shape."* — this is the CORRECTION naming, not endorsement of Option B. NOT stale; properly framed as the journey.
- **4-way `deps_project/deps_package/deps_third_party/deps_stdlib`**: appears in §7.2 — *"Current Hylla uses 4-way Go-influenced split (`deps_project / deps_package / deps_third_party / deps_stdlib`). 5.3 collapses to 3-way universal trichotomy"* — this is the CORRECTION-1 contrast statement. NOT stale.
- **JSON-wrapper `enrichment_metadata`**: appears in §4 preamble — *"REPLACEMENT from R2's JSON-wrapper proposal."* — explicit supersession framing. NOT stale.
- **MCP-composition for ta**: appears in §14.21 — *"NEW R3 LOCK ... (correcting prior MCP-composition proposal)."* — explicit supersession. NOT stale.
- **Closed scheme registry for target_id**: appears in §14.17 — *"NEW R3 LOCK. Per dev decision 2026-05-13 (correcting prior closed-scheme-set proposal)."* — explicit supersession. NOT stale.

**Verdict §5.1:** SKETCH R3 carries only properly-framed corrections / supersessions. No silent stale framing.

### §5.2 PLAN R2 self-consistency

PLAN R2 header line 12: *"R2 absorption: clean rewrite 2026-05-13; supersedes R1 in full per dev directive. R1 in git history (commit 0d468a4)."* Spot checks:

- A3, A4 carry the 5 sibling top-level predicates directly (no JSON wrapper). NOT stale.
- A14 carries 3-way trichotomy directly (no 4-way). NOT stale.
- A21 carries `string @index(hash)` single predicate + "NO scheme registry" + "open values" / "informational namespace-prefix conventions". NOT stale.
- A30 §1.1.17 stub uses `§7` only — NOT `DROP_5.7` (per SKETCH §11.2 + sentinel §13.47 + LOCK §14.15). Confirmed in A30 text.
- A33 sentinel §13.47 forbids workflow drop-IDs. A30 text uses `§7` only — coheres with A33. NOT stale.

**Verdict §5.2:** PLAN R2 carries only properly-framed corrections / supersessions. No silent stale framing.

### §5.3 POLYGLOT_GDD_DESIGN_NOTES Part XIX REVISED

Part XIX header at line 1416 begins XIX.0 REVISED block: *"The Part XIX content below is the journey; the load-bearing current position is the refined-hybrid (c') summary in this XIX.0 block + DROP_5.3 SKETCH R3 §7."* This frames XIX.1-XIX.12 as the journey, not the current position. The 3 polyglot corrections + 3 additional clarifications + closing journey-vs-canonical statement are explicit. NOT stale framing.

**Sub-finding §5.3.1 [Axis: spec-conformance] [severity: low] — Part XIX.0 fourth bullet has a typo `Part XX(?)`.** Line 1428: *"`enrichment_metadata` JSON-blob shape is REJECTED — see Part XX(?) lock and DROP_5.3 SKETCH R3 §4."* The `(?)` placeholder reads like a TODO marker. The real reference should be to LOCK §14.3 (in SKETCH R3) — Part XX is doc-side architecture, not enrichment_metadata. → evidence: POLYGLOT_GDD_DESIGN_NOTES.md line 1428. → fix_hint: replace `Part XX(?)` with `SKETCH R3 §14.3 LOCK` (the real canonical-current-position pointer). Non-blocker; design-notes typo.

### §5.4 POLYGLOT_GDD_DESIGN_NOTES Part XX NEW

Part XX (lines 1573-1645) is a NEW section authored 2026-05-13. It is wholly new content (no obsoleted R1/R2 framing to carry). XX.3 carries explicit MCP-composition rejection note: *"The MCP-composition path (ta-as-MCP-client) is REJECTED in favor of ta-as-library."* NOT stale.

### §5.5 REFINEMENTS DROP_5.3 section

Lines 43-58 contain DROP_5.3 research findings post-MVP items (12 entries). All entries are forward-looking post-MVP queued items. NOT stale; lives in the correct "Refinement Bullets" section per the file's stated purpose ("Append-only log of usage findings that surfaced during drops but were out of scope for that drop"). NO stale framing.

### §5.6 OWNERSHIP_CONTRACT.md §1 + §2

§1 table: 73+ rows. Targeted spot checks for refined-hybrid (c'), 3-way trichotomy, doc.* type families, target_id, parent_id, tail_symbol, ta-as-library, hexagonal violation fix, code.Block decomp, per-language IDBuilder — all rows present (verified in §2 table above). The `enrichment_metadata` row (line 38) carries explicit "(REPLACES R2's JSON-wrapper proposal)" framing. NOT stale.

§2 slot table: §1.1.17 row updated to *"Concurrent-by-construction invariant — 5.3 lands SLOT + single-paragraph invariant statement stub (per §14.10 REFINED LOCK 2026-05-12); 5.7 owns full falsification clauses + ready-queue scheduler + goroutine pool + back-pressure semantics + execution-model integration"*. Status: *"5.3 stub status: pending build (PLAN R2 A30); 5.7 expansion: reserved at 5.7 build time"*. Properly framed; NOT stale.

§3 line 100: *"(none currently open — multilingual single-doc handling resolved 2026-05-12 to per-language sub-nodes; visibility 3-vs-2 + ingest-mode arg taxonomy resolved by dev simplification simultaneously. All prior open questions closed.)"* + line 102 resolution-history paragraph in parens. Per memory `feedback_plan_docs_living_only` rule "no resolved/historical rollups in PLAN.md / SKETCH.md / design-notes / handoff docs", an OWNERSHIP_CONTRACT.md "open coordination questions resolved" parenthetical is arguably borderline — but it does NOT obscure current state (it explicitly says "none currently open"), and the resolution-history paragraph is a load-bearing record of what's been decided. Acceptable per the document's role as cross-sub-drop contract.

**Verdict §5:** No misleading / stale framing in the 5 surgical updates + SKETCH R3 + PLAN R2. Two minor sub-findings (§2.1 design-notes basename_prefix not in XVIII.2; §5.3.1 Part XIX.0 fourth bullet typo `XX(?)`) are non-blocking refinements.

---

## §6. Findings — plan-QA R1 absorption

Verify each R1 P-finding + F-finding has been addressed in R2 (SKETCH or PLAN).

### Proof R1 findings

| R1 finding | Severity | Address mechanism in R2 |
|---|---|---|
| P1 (A2 cross-ref §4.10 vs §4.1) | medium (already-resolved per R1 reasoning) | Confirmed-resolved — SKETCH R3 §3.3 anchors to §4.10 |
| P2 (A4 DGraph @index on JSON sub-field — UNVERIFIED) | HIGH | **RESOLVED** — SKETCH R3 §14.3 flattens to 5 sibling top-level predicates (Stream A confirmation); A3/A4 carry the flattened design |
| P3 (A26 sentinel §13.36 threshold ≥16 unsatisfiable) | HIGH | **RESOLVED** — A32 sentinel §13.46 now uses threshold ≥15 (14 existing + 1 new §1.1.17) and regex `1[0-7]` includes §1.1.17 |
| P4 (§6.X heading sigil normalization) | HIGH | **RESOLVED** — A36 + SKETCH §11 reservations + Notes "Heading sigil normalization scope (F6 fix)" |
| P5 (A27 skip-list grammar wording / Mac fork) | LOW | **RESOLVED** — A12 now requires 5 predicates each ≥1 (sentinel §13.15); LOCK §14.5.1 added |
| P6 (A28 https URL scheme-form vs artifact-form) | medium | **RESOLVED** — A21 drops scheme registry entirely; HTTPS-with-version becomes informational open-value |
| P7 (A28 reserved scheme open vs closed) | LOW | **RESOLVED** — A21 NO scheme registry; informational namespace-prefix conventions only |
| P8 (A29 §13.50 bracket-marker zeroing brittleness) | LOW | **RESOLVED** — A9 sentinel §13.45 split into two halves: 0 remaining markers AND ≥1 concrete reference (catches mis-replacement) |
| P9 (A26 regex range excludes 17) | HIGH (compound with P3) | **RESOLVED** — see P3 resolution; same fix |

### Falsification R1 confirmed counterexamples

| R1 finding | Severity | Address mechanism in R2 |
|---|---|---|
| F1 (§6.7 slot collision with existing ta-patterns) | CRITICAL | **RESOLVED** — A13 explicit removal of existing §6.7 ta-patterns + archive to `RESEARCH/ta_inspiration_history.md` + new §6.7 dep-tracking header replaces |
| F2 (DGraph @index on JSON sub-field unsupported) | CRITICAL | **RESOLVED** — see P2 resolution; flat 5 predicates per Stream A |
| F3 (A24 sentinel rejects A29's required `DROP_5.7` text) | HIGH | **RESOLVED** — A30 stub text uses `§7` only (no `DROP_5.7` literal); SKETCH §11.2 explicit; sentinel §13.47 forbids workflow drop-IDs |
| F4 (A8 vs A29 — [FUTURE §1.1.17] both required and forbidden) | HIGH | **RESOLVED** — A9 cleanly states `[FUTURE §1.1.17]` → resolved concrete `§1.1.17`; `[FUTURE §7]` markers remain; no contradiction |
| F5 (A26 §13.36 expects ≥16 — current is 14) | HIGH | **RESOLVED** — see P3; A32 uses ≥15 with 1[0-7] regex |
| F6 (Heading-format § prefix inconsistency breaks 14+ sentinels) | CRITICAL | **RESOLVED** — A36 inline normalization; Notes section explicit; sentinel verifies post-diff |
| F7 (Skip-list misses Mac resource forks `._*`) | medium | **RESOLVED** — A12 adds `basename_prefix` predicate (now 5 predicates); LOCK §14.5.1 names Mac-fork fix explicitly |
| F8 (A27 fail-loud compile-time impossible in Go) | medium | **RESOLVED** — A12 explicitly states "`mage test`-time enforcement, not runtime-init" via `TestSkipListNoDuplicates` test |
| F9 (A28 Git SSH URL collision) | narrow | **RESOLVED** — A21 drops scheme registry entirely; fail-loud only on structural malformation (empty / control chars / cross-adapter inconsistency) |
| F10 (§3.1.3 line 238 review_cadence "Shape pending" not updated) | moderate | **RESOLVED** — A27 explicitly directs builder to remove "Shape pending" note + reference §4.X cadence |
| F11 (§1.1.17 stub boundary — dispatch-eligible language crosses 5.7) | refuted (dev-authorized) | UNCHANGED — SKETCH §14.10 REFINED dev-authorized; A30 keeps language |
| F12 (§4.X heading-prefix consistency) | cosmetic | **RESOLVED** — A36 covers §4.X normalization |
| F13 (reserved-scheme list YAGNI / extension) | refuted | UNCHANGED — A21 drops scheme registry; question moot |
| F14 (§6.6.4 doesn't exist; A9 placement unsatisfiable) | HIGH | **RESOLVED** — A10 + Notes "§6.6 sub-heading numbering (F14 fix)" — builder numbers §6.6.1-§6.6.4 then adds §6.6.5 |
| F15 (§13.49 ≤1 too tight; A8+A29 produce 2 lines) | HIGH | **RESOLVED** — A31 sentinel §13.44 now allows ≤2 (§6.3 boundary line + §1.1.17 stub line) |
| F16 (scope-leak summary — no findings beyond F11/F15) | n/a | n/a |
| F17 (single-droplet decomposition) | refuted | UNCHANGED — SKETCH §12 + Notes single-droplet rationale retained |
| F18 (exact_relative_path YAGNI) | refuted | UNCHANGED — kept as forward-compat predicate |
| F19 (@facets filter Context7 unconfirmed) | UNKNOWN | **PARTIALLY ADDRESSED** — A16 directs builder to verify Path A via Context7; Path B fallback declared; SKETCH §7.5 explicit; REFINEMENTS DROP_5.3 entry queued |

**Verdict §6:** R1 absorption is COMPLETE. 12 confirmed counterexamples + 9 P-findings each have an explicit R2 address mechanism. F11/F13/F17/F18 are correctly retained without change (dev-authorized / refuted in R1).

---

## §7. UNKNOWNS

- **U1 — Builder-side Context7 verification of `@facets(eq(...))` filter syntax (SKETCH §7.5 / PLAN A16 Path A vs Path B).** Plan-QA R1 + Stream A both flagged this as UNKNOWN. R2 routes it to build-time with explicit Path-B fallback. Tracked in REFINEMENTS DROP_5.3. NOT a blocker for plan-QA R2 pass.
- **U2 — §4.X slot number assumed §4.14 per SKETCH §16.5; builder rechecks at build time.** Plan correctly routes the slot recheck via Notes "Build-time slot recheck procedures". NOT a blocker.
- **U3 — Cross-language test-dep detection contract assignment to StructuralMapper port.** Plan-QA R1 M2 flagged this; R2 doesn't add it as a finding. Per-language adapter drops own concrete detection; SPEC §6.7.5 declares schema only. Acceptable scope-out.
- **U4 — `POLYGLOT_REQUIREMENTS_FOR_TA.md` cross-repo move to `ta/main/POLYGLOT_REQUIREMENTS.md`.** Dev moves manually. Cross-repo sandbox gap recorded in REFINEMENTS DROP_5.3. NOT a blocker.
- **U5 — Whether `Part XX(?)` typo in POLYGLOT_GDD_DESIGN_NOTES.md line 1428 should be fixed pre-build or absorbed in a future design-notes sweep.** Surfaced in §5.3.1. Non-blocking; orch's call.

---

## §8. Overall verdict

**PASS** — completeness sweep clears Round 2.

Rationale:
- §1 sentinel-to-A-bullet mapping: COMPLETE (50/50 sentinels accounted for; 6 narrative-only A-bullets justified).
- §2 LOCK-to-doc reflection: COMPLETE (25/25 LOCKS reflected across PLAN + design-notes + OWNERSHIP_CONTRACT, with §14.23-§14.25 correctly out-of-scope and tracked in cross-doc rows).
- §3 research-to-doc reflection: COMPLETE (all 5 streams' key recommendations land in canonical docs).
- §4 dev-decision-to-doc reflection: COMPLETE (8/8 dev decisions covered).
- §5 no-stale-content: PASS with 2 non-blocking sub-findings (§2.1 design-notes basename_prefix; §5.3.1 Part XIX.0 `XX(?)` typo).
- §6 R1 absorption: COMPLETE (12 falsification + 9 proof findings each addressed; refuted/dev-authorized findings correctly retained unchanged).

Sub-findings §2.1 + §5.3.1 are advisory refinements to design-notes (not the binding SKETCH/PLAN/OWNERSHIP_CONTRACT contracts). They do not block 5.3 from proceeding to Phase 4 build.

Orch may dispatch builder to SPEC.md amendments (Phase 4) once falsification R2 also clears.

---

## Hylla Feedback

N/A — plan-QA R2 completeness sweep touched non-Go files only (PLAN.md, SKETCH.md, POLYGLOT_GDD_DESIGN_NOTES.md, REFINEMENTS.md, OWNERSHIP_CONTRACT.md, RESEARCH/*.md, PLAN_QA_*.md). Hylla MCP is Go-only today; per memory `feedback_hylla_feedback_rebuild_only` — N/A is the correct entry when no MCP queries were run.
