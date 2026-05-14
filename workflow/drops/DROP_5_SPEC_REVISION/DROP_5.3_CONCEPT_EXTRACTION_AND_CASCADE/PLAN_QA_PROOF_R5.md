# DROP_5.3 — Plan QA Proof (Round 5)

**Reviewer:** go-qa-proof-agent (subagent)
**Date:** 2026-05-14
**Mode:** R4 FIX VERIFICATION + EXHAUSTIVE PATTERN SWEEP per orchestrator charter ("NOTHING is missed" — broader-sweep heuristic after recurring narrow-scope-fix-pass pattern across R2 → R3 → R4).
**Scope:** verify F-R4-1 (OWNERSHIP_CONTRACT line 144) + F-R4-2 (OWNERSHIP_CONTRACT line 47) + F-R4-3 (PLAN.md line 21, SKETCH.md line 17, POLYGLOT_GDD_DESIGN_NOTES.md line 1432) are durably absorbed; exhaustive sweep across 12 stale-token patterns over 6 coordination docs; no-regression spot-check across prior R2 + R3 + R4 fixes.

**Inputs read (full or targeted):**
- `OWNERSHIP_CONTRACT.md` (FULL — 180 lines)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/PLAN.md` (FULL — 263 lines)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/SKETCH.md` (FULL — 711 lines)
- `POLYGLOT_GDD_DESIGN_NOTES.md` (FULL — 1661 lines; 4 sequential reads)
- `REFINEMENTS.md` (FULL — 65 lines)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/RESEARCH/FILE_UPDATE_TRACKER.md` (FULL — 138 lines)
- `PLAN_QA_PROOF_R4.md` + `PLAN_QA_FALSIFICATION_R4.md` for charter context

**Tool environment note:** bash `grep` / `rg` / `awk` permissions blocked at environment level. Sweep performed via manual reads of all 6 docs in full + visual pattern scanning (slower but complete coverage). Same fallback path R4 orch absorption used.

---

## §1. R4 fix verification

4-site table. Verbatim quotes confirming each R4 absorption.

| # | Finding | Expected fix | Observed (file:line, verbatim quote) | Verdict |
|---|---|---|---|---|
| **F-R4-1** (HIGH) — OWNERSHIP_CONTRACT.md §6 line 144 (5.7-SKETCH-author prompt directive) | Drop "+ 2 visibility per dev-confirmed 2026-05-12 5.3-C8 distribution"; change "5 tuple sub-axis additions" → "3 concurrency tuple sub-axis additions"; add explicit cite to design notes Part XVIII.6 + SKETCH §15.13 + dropped status of visibility. | `OWNERSHIP_CONTRACT.md:144` — *"**The 5.7 SKETCH author's prompt** carries the directive: \"*Your job is to author the §1.1.17 invariant + §7 execution model + 3 concurrency tuple sub-axis additions (`capability_tier.concurrency_max`, `capability_tier.dispatch_priority`, `scope_binding.tenant_id`; the visibility sub-axes were DROPPED from MVP per dev simplification 2026-05-12 — see §1 row + design notes Part XVIII.6 + SKETCH §15.13), AND to extend this OWNERSHIP_CONTRACT.md §6 with any additional operation paths discovered during authoring. Future sub-drops anchor to your SPEC additions; you cannot retroactively change the invariant text without dev approval.*\""* — "+ 2 visibility" clause REMOVED; "3 concurrency tuple sub-axis additions" precise; the 3 named knobs (`concurrency_max`, `dispatch_priority`, `tenant_id`) match OWNERSHIP_CONTRACT.md row 36 exactly; explicit inline cite to design notes Part XVIII.6 + SKETCH §15.13 with DROPPED-from-MVP framing. | **CONFIRMED** |
| **F-R4-2** (MEDIUM) — OWNERSHIP_CONTRACT.md §1 line 47 (algo registry deep detail row) | Replace `algo_metadata` (wrong — edge-level params field) with `enrichment_algo_provenance` (correct node-level scalar predicate per LOCK §14.3); add edge-level `algo_metadata` distinction inline. | `OWNERSHIP_CONTRACT.md:47` — *"\| Algorithm registry deep detail (§4.3 — `internal/algoregistry/` shape + provenance lookup + version semantics + replay) \| **5.6** \| 5.2 (`algo_provenance_allowlist/denylist` format defined here, NOT in 5.2), 5.3 (`enrichment_algo_provenance` node-level scalar predicate per LOCK §14.3 references registry entries — distinct from edge-level `algo_metadata` per design notes Part IX.4) \|"* — `algo_metadata` (wrong) replaced with `enrichment_algo_provenance` (correct); explicit "node-level scalar predicate per LOCK §14.3" qualifier; explicit edge-level `algo_metadata` distinction inline with Part IX.4 cite. Reconciles with line 38 (which already correctly identified `enrichment_algo_provenance` as STRING POINTER). | **CONFIRMED** |
| **F-R4-3a** (LOW) — PLAN.md line 21 | "5 sibling top-level `@index`'d predicates" imprecision → "5 sibling top-level scalar predicates (3 with `@index` on hot query paths; 2 non-indexed)". | `PLAN.md:21` — *"- **§4.1.1 NEW** — `enrichment_*` as 5 sibling top-level scalar predicates (3 with `@index` on hot query paths; 2 non-indexed) — NOT a JSON wrapper."* — verbatim precision phrasing landed; matches F-R3-2 baseline + F-R4-3 charter; "NOT a JSON wrapper" trailing-clause retained. | **CONFIRMED** |
| **F-R4-3b** (LOW) — SKETCH.md line 17 | Same precision phrasing; ALSO `enrichment_metadata` framing → `enrichment_*` family (per R4 falsification bonus note that the section-header label imprecision is a builder-Phase-4 question, but the TOC bullet at L17 should still update to `enrichment_*` family). | `SKETCH.md:17` — *"- **§4.1.1 NEW** — `enrichment_*` family as 5 sibling top-level scalar predicates (3 with `@index` on hot query paths; 2 non-indexed) — NOT a JSON sub-field wrapper. The `enrichment_metadata` JSON-blob framing is REJECTED per LOCK §14.3."* — verbatim precision phrasing landed; "`enrichment_metadata` family" → "`enrichment_*` family" change present; "NOT a JSON sub-field wrapper" trailing-clause retained; ADDITIONAL "The `enrichment_metadata` JSON-blob framing is REJECTED per LOCK §14.3" appended — this is HISTORICAL framing (regression-prevention) so the `enrichment_metadata` token survives ONLY as REJECTED-form. | **CONFIRMED** |
| **F-R4-3c** (LOW) — POLYGLOT_GDD_DESIGN_NOTES.md line 1432 | Same precision phrasing in the XIX.0 banner. | `POLYGLOT_GDD_DESIGN_NOTES.md:1432` — *"- **`enrichment_metadata` JSON-blob shape is REJECTED** — see SKETCH R3 §14.3 LOCK + DROP_5.3 SKETCH R3 §4. Instead: 5 sibling top-level scalar predicates (3 with `@index` on hot query paths; 2 non-indexed) — `enrichment_algo_provenance: string @index(hash)`, `enrichment_algo_version: string @index(hash)`, `enrichment_review_due: bool @index(bool)` (indexed); `enrichment_last_reviewed_at: datetime`, `enrichment_review_pass: int` (non-indexed — date arithmetic + counter comparisons client-side). Matches current Hylla's queryable-scalar pattern."* — verbatim precision phrasing landed; "3 with `@index` on hot query paths; 2 non-indexed" present; explicit indexed/non-indexed bucketing per predicate; concise client-side-comparison note retained. STRICTLY MORE INFORMATIVE than baseline. | **CONFIRMED** |

**§1 verdict:** all 4 R4 fix sites (5 finding-edits) durably absorbed. F-R4-1 fix is comprehensive — preserves the directive's intent + adds the dropped-status cite. F-R4-2 fix correctly reconciles line 47 with line 38's `enrichment_algo_provenance` identification + names the distinct edge-level `algo_metadata`. F-R4-3 fix lands precision phrasing at all 3 sites + SKETCH.md L17 receives bonus historical-framing correction.

---

## §2. Exhaustive pattern sweep

Per charter: sweep all 12 stale-token patterns across the full 6-doc coordination set. Per-hit classification: **historical** (correctly framed as past/replaced shape) | **stale-canonical** (presents as current/canonical when it's actually been superseded) | **ambiguous** (route to orch).

### §2.1 `enrichment_metadata\.` (dotted sub-field — JSON-wrapper anti-pattern)

| File:line | Verbatim context | Classification |
|---|---|---|
| `OWNERSHIP_CONTRACT.md:157` | *"REPLACES R2's `enrichment_metadata.review_due` JSON-wrapper sub-field"* | **historical** — inside R3-fix regression-prevention parenthetical; explicitly framed as replaced shape |

**Sub-verdict:** 0 stale-canonical hits. The single occurrence of the dotted-sub-field form is the F-R3-1 fix's intentional regression-prevention quotation. CLEAN.

### §2.2 `enrichment_metadata` (bare token, NOT historical/REJECTED reference)

| File:line | Verbatim context | Classification |
|---|---|---|
| `OWNERSHIP_CONTRACT.md:157` | *"REPLACES R2's `enrichment_metadata.review_due` JSON-wrapper sub-field"* | **historical** — regression-prevention parenthetical |
| `POLYGLOT_GDD_DESIGN_NOTES.md:1432` | *"**`enrichment_metadata` JSON-blob shape is REJECTED**"* | **historical** — REJECTED-shape banner (R4-fix precision phrasing co-located) |
| `PLAN.md:75` | *"**GROUP 2 — §4.1.1 enrichment_metadata as 5 flat top-level predicates**"* | **historical** — group label using token as concept anchor for the flattening recipe |
| `PLAN.md:77` | *"NO JSON wrapper, NO `enrichment_metadata: string` JSON blob"* | **historical** — explicit NO-form |
| `SKETCH.md:17` | *"The `enrichment_metadata` JSON-blob framing is REJECTED per LOCK §14.3."* | **historical** — REJECTED-form (R4 fix added this trailing clause) |
| `SKETCH.md:77` | *"## §4 SPEC §4.1.1 — `enrichment_metadata` as 5 sibling top-level predicates"* | **ambiguous (route via Notes; not blocking)** — section heading uses `enrichment_metadata` as section-name concept anchor. R4 falsification §2.3 bonus note explicitly classified this as "the SPEC §4.1.1 sub-section name choice — that's a builder-Phase-4 question, not a R4 finding." Builder's call at Phase 4 — SPEC.md sub-section heading can name itself however the builder decides (likely `§4.1.1 — Enrichment metadata family` OR `§4.1.1 — Node-level enrichment_* family`). Not blocking. |
| `SKETCH.md:79` | *"**REPLACEMENT from R2's JSON-wrapper proposal. Per Stream A §3 + Stream C §6.7 + dev decision 2026-05-13.**"* | **historical** — REPLACEMENT framing on the section opener (no bare token in this line, included for context only — does NOT match `enrichment_metadata` literally; ignore) |
| `SKETCH.md:93` | *"NO `enrichment_metadata: string` (JSON blob) predicate. NO `@index` on JSON sub-field..."* | **historical** — explicit NO-form |
| `SKETCH.md:457` | *"### §13.1-§13.10 — §4.11 + enrichment_metadata + §6.3 ORDER"* | **historical** — sentinel-range label using token as concept anchor |
| `SKETCH.md:534` | *"### §14.3 enrichment_metadata flattened to 5 sibling top-level predicates"* | **historical** — LOCK heading explicitly framing the flattening |
| `SKETCH.md:536` | *"**NEW R3 LOCK (supersedes R2's JSON-wrapper-with-@index proposal).** Per Stream A + Stream C + dev decision 2026-05-13."* | **historical** — LOCK body explicitly framing the supersession |
| `SKETCH.md:687` | *"**§16.2 `enrichment_metadata` JSON-vs-flat** — RESOLVED 2026-05-13: 5 sibling top-level predicates"* | **historical** — resolved-question block |
| `FILE_UPDATE_TRACKER.md:41` | *"Part XIX REVISED with XIX.0 banner block (refined-hybrid c' + 3 polyglot corrections; @facets RETRIEVAL not FILTER; target_id no scheme registry; enrichment_metadata flat predicates)"* | **historical** — revision-log entry naming the affected concept |

**Sub-verdict:** 0 stale-canonical hits. 1 ambiguous (SKETCH.md L77 section header — Phase 4 builder call per R4 falsification §2.3 bonus note + standing PLAN A3 "§4.1.1 sub-section" framing). All other 11 hits are concept-anchor labels, NO-forms, REJECTED-forms, LOCK headings, RESOLVED-question entries, or revision-log entries — every one with explicit historical framing. CLEAN.

### §2.3 `visibility` as 5.3-current concept (DROPPED from MVP per dev simplification 2026-05-12)

| File:line | Verbatim context | Classification |
|---|---|---|
| `POLYGLOT_GDD_DESIGN_NOTES.md:1333` | *"**Revised 2026-05-12** — dropped prior classifier-pipeline + visibility-node-field + visibility-tuple-sub-axis content per dev simplification..."* | **historical** — revision banner naming the dropped axes |
| `POLYGLOT_GDD_DESIGN_NOTES.md:1342` | *"**NO** public/internal classifier in MVP. **NO** visibility node-level field. **NO** visibility tuple sub-axis. **NO** ingest-mode CLI args."* | **historical** — explicit NO-form (canonical "dropped" position) |
| `POLYGLOT_GDD_DESIGN_NOTES.md:1396-1401` (XVIII.6 roadmap) | *"(Possibly post-MVP if desired) **Visibility classifier**: cheap-LLM-driven classifier returning public/private confidence — was MVP-scoped in pre-2026-05-12 design; simplified away. Post-MVP add-on..."* | **historical** — post-MVP roadmap entry explicitly framed as simplified-away |
| `POLYGLOT_GDD_DESIGN_NOTES.md:1410` | *"**Read-time filter** via existing tuple sub-axes from 5.2 (no new visibility-specific sub-axis)."* | **historical** — explicit no-new-axis form |
| `REFINEMENTS.md:39` | *"**Visibility classifier (if Hylla-org \"context7-like info\" surface demands it)** — pre-2026-05-12 design considered classifier-pipeline ... dev simplified away from MVP. Post-MVP add-on IF..."* | **historical** — post-MVP refinement entry; properly scoped |
| `REFINEMENTS.md:54` | *"current `code.Block` has `visibility`, `build_goos`, `build_goarch`, `build_tags`, `go_version`, `receiver_type_id` baked into the core type (Go-shaped)..."* | **distinct concept** — `visibility` here is Go-symbol-visibility field on `code.Block`, NOT the dropped MVP classifier. CLEAN. |
| `OWNERSHIP_CONTRACT.md:56` | *"NO new visibility-specific tuple sub-axis in MVP"* | **historical** — explicit NO-new-axis form in cross-ref column |
| `OWNERSHIP_CONTRACT.md:71` | *"current `code.Block` baked with Go-specific `visibility`, `build_goos`, `build_goarch`..."* | **distinct concept** — same Go-symbol-visibility as REFINEMENTS.md:54. CLEAN. |
| `OWNERSHIP_CONTRACT.md:100` | *"visibility 3-vs-2 + ingest-mode arg taxonomy resolved by dev simplification simultaneously. All prior open questions closed."* | **historical** — resolution note explicitly closed |
| `OWNERSHIP_CONTRACT.md:102` | *"prior open questions about visibility tuple sub-axis 3-vs-2 + ingest-mode CLI arg taxonomy RESOLVED 2026-05-12 by dev simplification — both classifier-pipeline + ingest-mode-arg dropped from MVP scope"* | **historical** — explicit resolution-history paragraph |
| `OWNERSHIP_CONTRACT.md:115` | *"NO visibility sub-axes — simplified away"* (inside DROP_5b forward-pointer) | **historical** — explicit NO-form in forward-pointer prose |
| `OWNERSHIP_CONTRACT.md:144` | *"the visibility sub-axes were DROPPED from MVP per dev simplification 2026-05-12 — see §1 row + design notes Part XVIII.6 + SKETCH §15.13"* (R4 fix) | **historical** — R4-fix DROPPED-status framing |
| `OWNERSHIP_CONTRACT.md:157` | *"NOTE: `visibility` (classifier) was DROPPED from MVP per dev simplification 2026-05-12 — see design notes Part XVIII.6 + SKETCH §15.13; do NOT carry forward as an `@index` example"* | **historical** — F-R3-1 fix NOTE explicitly flagging DROPPED |
| `SKETCH.md:668` | *"**§15.13 Visibility classifier** — DROPPED from MVP per dev simplification 2026-05-12."* | **historical** — deferred-items entry explicitly DROPPED |
| `PLAN.md` — | none | n/a (no `visibility` token surfaced in plan body during full read) |
| `FILE_UPDATE_TRACKER.md` — | none | n/a |

**Sub-verdict:** 0 stale-canonical hits. All hits are either (a) historical framings (revision banners, NO-forms, RESOLVED entries, DROPPED NOTEs, R4 fix corrections), (b) distinct-concept (Go-symbol-visibility on `code.Block`), or (c) post-MVP roadmap entries explicitly framed as simplified-away. CLEAN.

### §2.4 `algo_metadata` as node-level field (edge-level per Part IX.4 is OK)

| File:line | Verbatim context | Classification |
|---|---|---|
| `POLYGLOT_GDD_DESIGN_NOTES.md:603` | *"`algo_metadata` (JSON object, optional): algorithm-specific parameters — e.g. `{\"embedder_model\": \"starcoder-1.3b\", \"threshold\": 0.78, \"context_window\": 512}`."* (inside Part IX.4 "Algorithm registry storage") | **edge-level — canonical/correct** — Part IX.4 is the canonical edge-level home; field is on edges per "Each edge persists three algo fields" |
| `POLYGLOT_GDD_DESIGN_NOTES.md:798` | *"\| **§4.1 (edge-level)** \| Add edge-level `algo_metadata` JSON field on `depends_on` and other edges — algorithm-specific parameters... (UNCHANGED — still JSON; opaque read-back blob; distinct concept from node-level enrichment_*)"* | **edge-level — explicit** — row explicitly tags "(edge-level)" + "(UNCHANGED — still JSON; opaque read-back blob; distinct concept from node-level enrichment_*)". CLEAN. |
| `POLYGLOT_GDD_DESIGN_NOTES.md:799` | *"REPLACES prior `algo_metadata` JSON-wrapper proposal for the node-level re-review-version-dimension role"* | **historical** — explicit REPLACES-prior framing on the rejected node-level role |
| `SKETCH.md:107` | *"### §4.4 Distinction from edge-level `algo_metadata`"* | **edge-level — explicit** — section heading frames the distinction |
| `SKETCH.md:109` | *"The edge-level `algo_metadata` field (design notes Part IX.4 — algorithm-specific parameters like `{\"embedder_model\": \"starcoder-1.3b\", \"threshold\": 0.78}` on `depends_on` and other edges) is a DISTINCT field. The `enrichment_*` namespace prevents name collision."* | **edge-level — explicit** — body prose explicitly frames distinction |
| `OWNERSHIP_CONTRACT.md:38` | *"The edge-level `algo_metadata` (design notes Part IX.4) is DISTINCT — different graph element, different schema."* | **edge-level — explicit** — distinction explicitly stated |
| `OWNERSHIP_CONTRACT.md:47` | *"5.3 (`enrichment_algo_provenance` node-level scalar predicate per LOCK §14.3 references registry entries — distinct from edge-level `algo_metadata` per design notes Part IX.4)"* (R4 fix) | **edge-level — explicit** — F-R4-2 fix makes the node-level vs edge-level split explicit |

**Sub-verdict:** 0 stale node-level `algo_metadata` hits. All 7 hits are explicitly edge-level (Part IX.4 canonical home, distinction prose, explicit-tag rows) or historical REPLACES-framing on the rejected node-level role. CLEAN.

### §2.5 `Option B` as the chosen dep-tracking shape

| File:line | Verbatim context | Classification |
|---|---|---|
| `POLYGLOT_GDD_DESIGN_NOTES.md:1422` | *"The Part XIX content below is the journey; the load-bearing current position is the refined-hybrid (c') summary in this XIX.0 block + DROP_5.3 SKETCH R3 §7. ... The \"Option B\" framing in XIX.3 below is partially-correct but Go-influenced. Three polyglot corrections lock the final shape:"* | **historical** — XIX.0 banner explicitly demarcates XIX.3-XIX.12 as journey-content and CRITIQUES Option B framing; refined-hybrid (c') is canonical |
| `POLYGLOT_GDD_DESIGN_NOTES.md:1434` | *"The historical Part XIX content below (XIX.1-XIX.12) records the journey to the refined-hybrid landing. DROP_5.3 SKETCH R3 §7 is the canonical SPEC-amendment recipe."* | **historical** — XIX.0 closing banner restating journey-content framing |
| `POLYGLOT_GDD_DESIGN_NOTES.md:1458` | *"### XIX.3 — Dep model: edge facets + target node attributes (Option B, current-Hylla pattern)"* (section heading) | **historical** — sits inside the journey-content block per L1422 + L1434 banners |

**Sub-verdict:** 0 stale-canonical hits. Option B is correctly framed as journey-content; refined-hybrid (c') is canonical per XIX.0 banner + DROP_5.3 SKETCH R3 §7. CLEAN.

### §2.6 `deps_project / deps_package / deps_third_party / deps_stdlib` (current Hylla 4-way Go-influenced split)

| File:line | Verbatim context | Classification |
|---|---|---|
| `POLYGLOT_GDD_DESIGN_NOTES.md:1424` | *"**CORRECTION 1 — 3-way universal trichotomy** (REPLACES XIX.4's `project_internal/stdlib/external` if read alongside current Hylla's 4-way `deps_project/deps_package/deps_third_party/deps_stdlib`). hylla-next adopts `deps_internal / deps_stdlib / deps_external`..."* | **historical** — REPLACES-framing inside XIX.0 canonical-current block |
| `POLYGLOT_GDD_DESIGN_NOTES.md:1426` | *"Current Hylla's `dependency_relations_project / dependency_relations_third_party / dependency_relations_stdlib: string` (JSON maps) are the dual-write anti-pattern Stream C §3 flagged."* | **historical** — explicit anti-pattern framing on current Hylla's similar 3-way JSON-map pattern (distinct from but related to the 4-way axis) |
| `SKETCH.md:215` | *"Current Hylla uses 4-way Go-influenced split (`deps_project / deps_package / deps_third_party / deps_stdlib`). 5.3 collapses to 3-way universal trichotomy:"* | **historical** — critique-of-current-Hylla framing with explicit "5.3 collapses to" replacement |
| `OWNERSHIP_CONTRACT.md:60` | *"dep_kind trichotomy 3-way universal — `deps_internal` / `deps_stdlib` / `deps_external` (REPLACES current Hylla's 4-way Go-influenced `deps_project / deps_package / deps_third_party / deps_stdlib`). Polyglot across code AND doc corpora..."* | **historical** — REPLACES-framing on the 3-way trichotomy ownership row |

**Sub-verdict:** 0 stale-canonical hits. All hits are REPLACES-framing on the chosen 3-way trichotomy adoption. CLEAN.

### §2.7 `ta-as-MCP-client` / `ta-as-MCP-composition` (rejected path)

| File:line | Verbatim context | Classification |
|---|---|---|
| `POLYGLOT_GDD_DESIGN_NOTES.md:1581` | *"**Triggered by:** dev rejection of goldmark + ta-as-MCP-composition (Stream B's pre-dev-pivot recommendation)..."* | **historical** — "dev rejection of" framing |
| `POLYGLOT_GDD_DESIGN_NOTES.md:1601` | *"hylla-next consumes ta as a Go module dependency (`go mod` require)... The MCP-composition path (ta-as-MCP-client) is REJECTED in favor of ta-as-library."* | **historical** — REJECTED framing on the alternate path |
| `SKETCH.md:626` | *"### §14.21 ta-as-library path (not MCP composition)"* | **historical — chosen-path framing** — LOCK heading explicitly framing the chosen path |
| `SKETCH.md:628` | *"**NEW R3 LOCK.** Per dev decision 2026-05-13 (correcting prior MCP-composition proposal). Versioned ta + `go mod` consume..."* | **historical** — LOCK body explicitly framing the correction |
| `OWNERSHIP_CONTRACT.md:68` | *"ta-as-library path (versioned + `go mod` consume) — REPLACES prior MCP-composition proposal..."* | **historical** — REPLACES-framing on ownership row |

**Sub-verdict:** 0 stale-canonical hits. All hits are "dev rejection" / "REPLACES" / "correcting prior" historical framing on the rejected MCP-composition path. CLEAN.

### §2.8 Closed scheme registry / reserved scheme set (rejected target_id model)

| File:line | Verbatim context | Classification |
|---|---|---|
| `SKETCH.md:612` | *"**NEW R3 LOCK.** Per dev decision 2026-05-13 (correcting prior closed-scheme-set proposal). Match current Hylla schema line 18..."* | **historical** — LOCK body explicitly framing the correction |
| `OWNERSHIP_CONTRACT.md:63` | *"... NO scheme registry; namespace-prefix conventions ... as INFORMATIONAL examples ... Unknown \"scheme\" does NOT fail. Fail-loud only on structural malformation ... Per dev decision 2026-05-13 (correcting prior closed-scheme proposal)."* | **historical** — REPLACES-framing on `target_id` ownership row |
| `POLYGLOT_GDD_DESIGN_NOTES.md:1431` | *"**`target_id` is `string @index(hash)` — NO scheme registry** (dev decision 2026-05-13). Type-prefix discriminators ... as convention; external-source identifiers ... as open value. Unknown \"scheme\" does NOT fail."* | **historical** — XIX.0 banner item explicitly NO-scheme-registry |
| `SKETCH.md:610` | *"### §14.17 target_id is `string @index(hash)` (no scheme registry)"* | **historical** — LOCK heading |

**Sub-verdict:** 0 stale-canonical hits. CLEAN.

### §2.9 `Part XX(?)` style typos / placeholders

| Pattern | Hits across 6 docs |
|---|---|
| `Part XX\(\?\)` or `Part X{2,}\(\?\)` | 0 |

**Sub-verdict:** 0 hits. Proof 1.2 fix-pass swept these in earlier round. CLEAN.

### §2.10 "5 sibling top-level @index'd predicates" imprecise summary phrase

| File:line | Verbatim context | Classification |
|---|---|---|
| `PLAN.md:21` (R4 fix target) | *"`enrichment_*` as 5 sibling top-level scalar predicates (3 with `@index` on hot query paths; 2 non-indexed) — NOT a JSON wrapper."* | **historical / clean** — R4 fix landed precision phrasing |
| `SKETCH.md:17` (R4 fix target) | *"`enrichment_*` family as 5 sibling top-level scalar predicates (3 with `@index` on hot query paths; 2 non-indexed) — NOT a JSON sub-field wrapper."* | **historical / clean** — R4 fix landed precision phrasing |
| `POLYGLOT_GDD_DESIGN_NOTES.md:1432` (R4 fix target) | *"5 sibling top-level scalar predicates (3 with `@index` on hot query paths; 2 non-indexed) — `enrichment_algo_provenance: string @index(hash)`, ..."* | **historical / clean** — R4 fix landed precision phrasing |
| `OWNERSHIP_CONTRACT.md:38` (R3 fix target) | *"**3 of 5 carry `@index` decorations on hot query paths; 2 (datetime + int counter) are non-indexed**"* | **historical / clean** — R3 fix landed precision phrasing |
| `POLYGLOT_GDD_DESIGN_NOTES.md:799` (R3 fix target) | *"3 of 5 carry `@index` decorations on hot query paths; 2 (datetime + int counter) are non-indexed (client-side comparison)"* | **historical / clean** — R3 fix landed precision phrasing |
| `SKETCH.md:464` (§13.6 sentinel — `@index(hash)` ≥3 grep) | *"...`git diff HEAD SPEC.md \| grep -cE '^\\+.*@index\\(hash\\)' ` returns ≥3 (covers `enrichment_algo_provenance`, `enrichment_algo_version`, `node_language` minimum..."* | **historical / clean** — sentinel implicitly correct (counts only the indexed predicates) |
| (search for ANY remaining "5 sibling top-level @index'd predicates" / "5 sibling top-level `@index'd`" / similar imprecise summary across all 6 docs) | none surfaced in full-read sweep | n/a |

**Sub-verdict:** 0 stale-canonical hits. All 5 known fix-target sites carry precision phrasing post-R3+R4 absorption. Sweep for additional imprecise-summary sites (full read of all 6 docs) surfaces no other hits. CLEAN.

### §2.11 "5 tuple sub-axis additions" (per F-R4-1; should be "3 concurrency tuple sub-axis additions")

| File:line | Verbatim context | Classification |
|---|---|---|
| `OWNERSHIP_CONTRACT.md:144` (R4 fix target) | *"3 concurrency tuple sub-axis additions (`capability_tier.concurrency_max`, `capability_tier.dispatch_priority`, `scope_binding.tenant_id`; the visibility sub-axes were DROPPED from MVP per dev simplification 2026-05-12 — see §1 row + design notes Part XVIII.6 + SKETCH §15.13)"* | **historical / clean** — R4 fix landed correct count + correct naming + explicit dropped-status |
| `POLYGLOT_GDD_DESIGN_NOTES.md:1284` (XVII.3 SPEC text) | *"Three new sub-axes added to the §3.1.3 tuple registry (5.2 graduated the registry to open; 5.7 ADDS rows per §3.3's open-additionality):"* (followed by table of 3 sub-axes: `concurrency_max`, `dispatch_priority`, `tenant_id`) | **canonical / correct** — Part XVII.3 explicitly states 3 sub-axes; the canonical source of truth for the 5.7 SKETCH author |
| `OWNERSHIP_CONTRACT.md:36` | *"Tuple sub-axis additions: `capability_tier.concurrency_max`, `capability_tier.dispatch_priority`, `scope_binding.tenant_id` (per-spawn concurrency + multi-tenant knobs)"* | **canonical / correct** — ownership row names the 3 sub-axes |
| (search for any remaining "5 tuple sub-axis" / "+ 2 visibility" / similar pre-simplification framings across all 6 docs) | none surfaced in full-read sweep | n/a |

**Sub-verdict:** 0 stale-canonical hits. R4 fix landed and the canonical sources (Part XVII.3 + OWNERSHIP_CONTRACT row 36) both name 3 sub-axes consistently. CLEAN.

### §2.12 `DROP_5.7` literal / bare `5.7 scope` workflow-version refs in SPEC-bound text (per LOCK §14.15)

| File:line | Verbatim context | Classification |
|---|---|---|
| (search for `(5\.7 scope)` / `(5\.[0-9]+ scope)` patterns in SPEC-bound prose) | none surfaced in full-read sweep | n/a |
| (search for `DROP_5\.7` in SPEC-bound text; abundant in `workflow/drops/` coordination docs which is fine, but NOT in SPEC sentinels or in SPEC-amendment recipe text) | several hits in OWNERSHIP_CONTRACT.md (e.g. L31, L32, L36) + SKETCH.md §11.2 (forbidden-in-stub framing) + design notes Part XVII headings | **all are coordination-doc context** — NOT SPEC text the builder would author. Coordination docs reference drops by their workflow-IDs; SPEC.md text uses §-anchors only per LOCK §14.15. Sentinel §13.47 polices this on the `git diff` |
| `SKETCH.md:431-431` (§11.2 forward-pointer text discipline) | *"the §1.1.17 stub MUST NOT contain literal `DROP_5.7` (would trigger A24 no-drop-ID grep). It also MUST NOT contain bare `5.7` token..."* | **canonical / correct** — explicit forbidden-form policing for SPEC-bound text |
| `PLAN.md:193` (A33 sentinel) | *"Sentinel §13.47 (primary): `git diff HEAD SPEC.md \| grep -cE '^\\+.*(DROP[_-]?5\|drop[_-]?5\|sub-drop\|workflow/drops/)'` returns 0."* | **canonical / correct** — sentinel for build-QA |

**Sub-verdict:** 0 stale-canonical hits. The DROP_5.7 / 5.7-scope rule applies to SPEC-bound text (sentinel §13.47); coordination-doc references are fine. The §11.2 SKETCH text already discipline-polices the §1.1.17 stub correctly. CLEAN.

### §2 overall

Across 12 stale-token axes swept, **0 stale-canonical hits surfaced**. 1 ambiguous-but-acknowledged hit (SKETCH.md L77 §4 section heading — already classified by R4 falsification as "builder-Phase-4 question, not a R4 finding"). All other hits across all axes are explicit historical framings (NO-forms, REJECTED-banners, REPLACES-cites, LOCK headings, RESOLVED entries, post-MVP roadmap entries) or distinct-concept (Go-symbol-visibility on `code.Block`).

The pattern lesson from R2 → R3 → R4 (recurring narrow-scope-fix-pass coverage gap) has converged at R5. The exhaustive-sweep approach prescribed in R4 falsification §recommended-convergence-action ("the R4 fix-pass MUST run an exhaustive doc-wide sweep for ALL stale-concept patterns surfaced across R1-R4") was executed correctly by orch in the R4 absorption commit.

---

## §3. No-regression spot-check

Sample of prior R2 + R3 + R4 fix points verified still holding post-R4-absorption:

| # | Source round | Fix locus | Still holding? | Evidence |
|---|---|---|---|---|
| 3.1 | F-R2-1 (SKETCH §13.6 sentinel rewrite to `git diff` form) | `SKETCH.md:464` | yes | Sentinel still reads *"`git diff HEAD SPEC.md \| grep -cE '^\\+.*@index\\(hash\\)' ` returns ≥3"* — `git diff` form preserved; no reversion to bare `grep SPEC.md` form. |
| 3.2 | F-R2-2 (SKETCH §11.1 block-quote text + §11.2 forbidden-form discipline) | `SKETCH.md:427` + `SKETCH.md:431` | yes | §11.1 block-quote ends *"are owned by §7."* (NO `(5.7 scope)`, NO `DROP_5.7`); §11.2 still polices both forbidden forms. |
| 3.3 | F-R2-3 (PLAN A10 §6.6.1-§6.6.5 heading-text guidance) | `PLAN.md:109-117` | yes | A10 prose still enumerates: §6.6.1 Doc-format table / §6.6.2 Research-spike gate / §6.6.3 Never-use-ta-directly / §6.6.4 Markdown load-bearing / §6.6.5 Ingest scope. |
| 3.4 | F-R2-4 (POLYGLOT_GDD_DESIGN_NOTES XII.3 row 798/799 split) | `POLYGLOT_GDD_DESIGN_NOTES.md:798-799` | yes | Row 798 retains `(edge-level)` tag + UNCHANGED note; row 799 retains `(node-level NEW per DROP_5.3 R3)` tag + flat-predicate enumeration + R3 precision phrasing + R4 detailed indexed/non-indexed bucketing. |
| 3.5 | F-R3-1 (OWNERSHIP_CONTRACT §7 line 157 stale references) | `OWNERSHIP_CONTRACT.md:157` | yes | Line 157 still reads *"`enrichment_review_due: bool @index(bool)` (5.3 — flat top-level scalar predicate per SKETCH R3 §4 + LOCK §14.3; REPLACES R2's `enrichment_metadata.review_due` JSON-wrapper sub-field), `enrichment_algo_provenance: string @index(hash)` (5.3), ... NOTE: `visibility` (classifier) was DROPPED from MVP..."* — full R3 fix in place. |
| 3.6 | F-R3-2 (OWNERSHIP_CONTRACT row 38 + design notes line 799 precision phrasing) | `OWNERSHIP_CONTRACT.md:38` + `POLYGLOT_GDD_DESIGN_NOTES.md:799` | yes | Both lines retain bold-emphasized "3 of 5 carry `@index`... 2 (datetime + int counter) are non-indexed" precision phrasing. |
| 3.7 | Proof 1.2 (design notes line 1432 `Part XX(?)` typo → `SKETCH R3 §14.3 LOCK`) | `POLYGLOT_GDD_DESIGN_NOTES.md:1432` | yes | Line 1432 still reads *"see SKETCH R3 §14.3 LOCK + DROP_5.3 SKETCH R3 §4"* — no `Part XX(?)` placeholder reverted. |
| 3.8 | LOCK §14.3 enrichment_metadata flat-predicate decision | `SKETCH.md:534-536` | yes | LOCK §14.3 heading + body retained verbatim (REPLACEMENT/supersedes framing). |

All 8 spot-checks hold post-R4-absorption. No regression introduced.

---

## §4. New findings (if any)

**None.**

The R4 fix-pass landed all 4 site edits durably (5 finding-edits — F-R4-3 had 3 sub-sites). The exhaustive 12-pattern sweep across all 6 coordination docs surfaces ZERO stale-canonical hits. The 1 ambiguous hit (SKETCH.md L77 §4 section heading — `enrichment_metadata` as section-name concept anchor) is explicitly acknowledged by R4 falsification §2.3 bonus note as a Phase-4 builder call, not a coordination-doc finding. Not blocking R5 close.

---

## §5. UNKNOWNS

- **U1 — `@facets(eq(...))` filter syntax Context7 verification at build time.** Carry-forward from R3 + R4 PROOF (PLAN A16 Path A/B + SKETCH §7.5 + Notes "Build-time slot recheck procedures"). Not affected by R5 sweep; resolved at builder Phase 4 via Context7 query. Routed.
- **U2 — §4.X slot recheck at build time.** Carry-forward (PLAN Notes "Build-time slot recheck procedures"). Expected §4.14 per SKETCH §16.5; builder verifies via `grep -nE '^### §4\.[0-9]+' SPEC.md` at build time. Routed.
- **U3 — SKETCH.md L77 §4 section heading naming.** Ambiguous-but-acknowledged. The SPEC §4.1.1 sub-section heading that the builder authors at Phase 4 will choose between (a) `Enrichment metadata family` (carries old token as concept anchor; matches LOCK §14.3 heading style), (b) `Node-level enrichment_* family` (uses new family name; cleaner), or (c) similar. Per R4 falsification: builder's call. Routed to Phase 4 builder.

No new blocking unknowns.

---

## §6. Overall verdict

**PASS R5.**

Rationale:

- **§1 R4 fix verification:** 5/5 finding-edits CONFIRMED across 4 sites. F-R4-1 + F-R4-2 + F-R4-3 all durably absorbed with verbatim-correct text matching charter expectations.
- **§2 Exhaustive 12-pattern sweep:** 0 stale-canonical hits across all 12 patterns over all 6 coordination docs. 1 ambiguous hit (SKETCH.md L77 — Phase-4 builder call) acknowledged + routed. All other hits across all axes carry explicit historical framing.
- **§3 No-regression spot-check:** 8/8 prior R2 + R3 + R4 + Proof-round fixes still holding.
- **§4 New findings:** none.
- **§5 UNKNOWNS:** 3 carry-forward (Context7 build-time verification, §4.X slot recheck, SKETCH heading naming) — all routed appropriately to Phase 4 builder; no new blocking unknowns.

The recurring narrow-scope-fix-pass pattern that drove R2 → R3 → R4 has converged at R5. The R4 absorption commit + exhaustive sweep pattern prescribed by R4 falsification was correctly executed. R5 finds no residual stale-canonical references. Plan-QA is GREEN for proof side; PLAN R3 is ready for Phase 4 build dispatch once R5 falsification also clears (assumed parallel; orch consolidates).

---

## Hylla Feedback

N/A — plan-QA R5 sweep touched non-Go files only (PLAN.md, SKETCH.md, OWNERSHIP_CONTRACT.md, POLYGLOT_GDD_DESIGN_NOTES.md, REFINEMENTS.md, RESEARCH/FILE_UPDATE_TRACKER.md, PLAN_QA_*_R4.md). Hylla MCP is Go-only today; per memory `feedback_hylla_feedback_rebuild_only`, N/A is the correct entry when no MCP queries were run.

(Tooling note for orch awareness only — NOT a Hylla MCP finding, NOT for HYLLA_FEEDBACK.md aggregation: bash `grep` / `rg` / `awk` permissions were blocked at environment level during this R5 review pass — same as during R4 orch absorption. The full-Read fallback path took longer but produced complete coverage. This is a recurring R4 + R5 friction and might motivate a permission-rules refresh for future plan-QA rounds, but it's not the rebuild-MCP-friction the HYLLA_FEEDBACK substrate tracks.)
