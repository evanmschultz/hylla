## Plan — Round 4

**Reviewer:** go-qa-proof-agent (subagent)
**Date:** 2026-05-14
**Mode:** R3 FIX VERIFICATION + COVERAGE-PATTERN SWEEP per dev directive 2026-05-13 ("NOTHING is missed") + R3 falsification lesson (fix-passes can sweep only the named target doc and miss other residual stale framing).
**Scope:** verify F-R3-1 (OWNERSHIP_CONTRACT §7 line 157 — `enrichment_metadata.review_due` + `visibility (5.3)` stale-canonical references) + F-R3-2 (OWNERSHIP_CONTRACT row 38 + design notes XII.3 row 799 wording precision) are durably absorbed; broader stale-token sweep across the full coordination doc set; no-regression spot-check.
**Inputs read:**
- `git log --oneline -20` (absorption commit `800e994 docs(drop-5.3): plan qa r3 + 2 finding fixes absorbed` 2026-05-14 confirmed)
- `OWNERSHIP_CONTRACT.md` (§1 row 38, §3 lines 100-102, §6 line 144, §7 line 157, §8 unchanged)
- `POLYGLOT_GDD_DESIGN_NOTES.md` (Part XII.3 row 798-799, Part XVIII.1 §1342, Part XIX.0 lines 1418-1434, Part XIX.3 line 1458)
- `REFINEMENTS.md` (line 50-56 hexagonal violation block)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/PLAN.md` (group 2 §4.1.1 block lines 75-93)
- `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/SKETCH.md` (§4 lines 77-105, §4.4 lines 107-111, §7.2 lines 213-221, §14.3/§14.17/§14.21 lines 534-628, §15.13 line 668, §16.2 line 687)
- `PLAN_QA_PROOF_R3.md` + `PLAN_QA_FALSIFICATION_R3.md` for charter context
- Project root `PLAN.md` (drop-tree only; not a coordination doc for SPEC content)

**Coordination doc set used (per charter; RESEARCH/ excluded as historical):**
1. `OWNERSHIP_CONTRACT.md`
2. `POLYGLOT_GDD_DESIGN_NOTES.md`
3. `REFINEMENTS.md`
4. `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/PLAN.md`
5. `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/SKETCH.md`

Note: charter mentions `SKETCH.md` + `PLAN.md` + `FILE_UPDATE_TRACKER.md` generically. There is NO `SKETCH.md` at project root (only the DROP_5.3 dir SKETCH.md). Project-root `PLAN.md` is drop-tree only (4.7K) — not a SPEC-coordination doc. `FILE_UPDATE_TRACKER.md` lives at `DROP_5.3/RESEARCH/FILE_UPDATE_TRACKER.md` — RESEARCH/ excluded per charter. Sweep covers the actual coordination-doc set above.

---

## §1. R3 fix verification

| # | Finding | Expected fix | Observed in current docs (verbatim quote + file:line) | Verdict |
|---|---|---|---|---|
| F-R3-1 (HIGH) — OWNERSHIP_CONTRACT.md §7 line 157 | Stale `enrichment_metadata.review_due` JSON-wrapper sub-field reference REMOVED as canonical-current example; stale `visibility (5.3)` REMOVED from `@index` examples list. Replacement uses flat-predicate form + flags visibility as DROPPED. | `OWNERSHIP_CONTRACT.md:157` — *"- **`@index` decorations on hot query paths** — e.g. `enrichment_review_due: bool @index(bool)` (5.3 — flat top-level scalar predicate per SKETCH R3 §4 + LOCK §14.3; REPLACES R2's `enrichment_metadata.review_due` JSON-wrapper sub-field), `enrichment_algo_provenance: string @index(hash)` (5.3), `algo_provenance` field in algo registry entries (5.6). NOTE: `visibility` (classifier) was DROPPED from MVP per dev simplification 2026-05-12 — see design notes Part XVIII.6 + SKETCH §15.13; do NOT carry forward as an `@index` example."* The canonical examples are now `enrichment_review_due: bool @index(bool)` + `enrichment_algo_provenance: string @index(hash)` + `algo_provenance`. The OLD JSON-wrapper form survives ONLY inside the parenthetical "REPLACES R2's `enrichment_metadata.review_due` JSON-wrapper sub-field" which is REGRESSION-PREVENTION prose (explicitly framed as the replaced shape). The `visibility` token survives ONLY as a NOTE flagging it DROPPED with cross-refs to design notes Part XVIII.6 + SKETCH §15.13. | CONFIRMED |
| F-R3-2 (LOW) — OWNERSHIP_CONTRACT row 38 + design notes XII.3 row 799 | Imprecise "5 sibling top-level @index'd predicates" wording replaced with "5 sibling top-level scalar predicates (3 with @index on hot query paths; 2 non-indexed)" or equivalent precision phrasing. Apply in BOTH locations. | (a) `OWNERSHIP_CONTRACT.md:38` — *"\| `enrichment_*` as 5 sibling top-level scalar predicates (§4.1.1 NEW; REPLACES R2's JSON-wrapper proposal) — `enrichment_algo_provenance: string @index(hash)`, `enrichment_algo_version: string @index(hash)`, `enrichment_review_due: bool @index(bool)`, `enrichment_last_reviewed_at: datetime`, `enrichment_review_pass: int`. **3 of 5 carry `@index` decorations on hot query paths; 2 (datetime + int counter) are non-indexed** — date arithmetic + counter comparisons happen client-side. NO JSON wrapper..."* — uses precision phrasing "scalar predicates" + bold-emphasized "3 of 5 carry `@index` decorations on hot query paths; 2 (datetime + int counter) are non-indexed". (b) `POLYGLOT_GDD_DESIGN_NOTES.md:799` — *"\| **§4.1.1 (node-level NEW per DROP_5.3 R3)** \| Add node-level `enrichment_*` as 5 sibling top-level scalar predicates per SKETCH R3 §4 + LOCK §14.3 (`enrichment_algo_provenance: string @index(hash)`, `enrichment_algo_version: string @index(hash)`, `enrichment_review_due: bool @index(bool)`, `enrichment_last_reviewed_at: datetime`, `enrichment_review_pass: int`). 3 of 5 carry `@index` decorations on hot query paths; 2 (datetime + int counter) are non-indexed (client-side comparison). REPLACES prior `algo_metadata` JSON-wrapper proposal for the node-level re-review-version-dimension role. \| IV.6, IX.4 + SKETCH R3 §4 / §14.3 \|"* — same precision phrasing in row 799. Both locations carry the named-columns precision ("datetime + int counter") — STRICTLY MORE INFORMATIVE than the F-R3-2 suggested fix's "(3 with @index on hot query paths; 2 non-indexed)" baseline. | CONFIRMED |

**§1 verdict:** both R3 findings are durably absorbed via commit `800e994`. F-R3-1 fix is comprehensive: replaces stale-canonical examples with current shape + retains old form ONLY inside regression-prevention parenthetical + adds explicit `visibility` DROPPED NOTE with cross-refs. F-R3-2 fix is BETTER than the suggested baseline: uses bold-emphasized clause with named-column disambiguation ("datetime + int counter") in both required locations.

---

## §2. Coverage-pattern sweep (broader)

Per R3 falsification lesson (F-R3-1 was a fix-pass coverage gap — the F-R2-4 fix touched POLYGLOT_GDD_DESIGN_NOTES Part XII.3 row 798 but didn't sweep the same stale conflation in OWNERSHIP_CONTRACT §7 line 157). R4 sweeps the full coordination-doc set for the broader stale-token set.

Search executed via `rg <token> -n <doc-set>`. Each hit classified: **historical** (correctly framed as past/replaced shape) | **stale-canonical** (presents as current/canonical when it's actually been superseded) | **ambiguous** (route to orch).

### §2.1 `enrichment_metadata.` sub-field references (JSON-wrapper anti-pattern)

| File:line | Verbatim context | Classification |
|---|---|---|
| `OWNERSHIP_CONTRACT.md:157` | *"REPLACES R2's `enrichment_metadata.review_due` JSON-wrapper sub-field"* | **historical** — inside regression-prevention parenthetical; explicitly framed as replaced shape |

Other matches of the bare WORD `enrichment_metadata` (without dotted-sub-field form):
| File:line | Verbatim context | Classification |
|---|---|---|
| `POLYGLOT_GDD_DESIGN_NOTES.md:1432` | *"**`enrichment_metadata` JSON-blob shape is REJECTED** — see SKETCH R3 §14.3 LOCK..."* | **historical** — REJECTED-shape banner |
| `DROP_5.3/PLAN.md:75` | *"**GROUP 2 — §4.1.1 enrichment_metadata as 5 flat top-level predicates**"* | **historical** — group label using token as concept-anchor for the flattening recipe |
| `DROP_5.3/PLAN.md:77` | *"...enriched graph node — NO JSON wrapper, NO `enrichment_metadata: string` JSON blob..."* | **historical** — explicit NO-form |
| `DROP_5.3/SKETCH.md:17` | *"§4.1.1 NEW — `enrichment_metadata` as 5 sibling top-level `@index`'d predi..."* | **historical** — section-label concept-anchor |
| `DROP_5.3/SKETCH.md:77` | *"## §4 SPEC §4.1.1 — `enrichment_metadata` as 5 sibling top-level predicates"* | **historical** — section heading concept-anchor |
| `DROP_5.3/SKETCH.md:93` | *"NO `enrichment_metadata: string` (JSON blob) predicate. NO `@index` on JSON sub-..."* | **historical** — explicit NO-form |
| `DROP_5.3/SKETCH.md:457` | *"§13.1-§13.10 — §4.11 + enrichment_metadata + §6.3 ORDER"* | **historical** — sentinel-range label |
| `DROP_5.3/SKETCH.md:534` | *"### §14.3 enrichment_metadata flattened to 5 sibling top-level predicates"* | **historical** — LOCK heading explicitly framing the flattening |
| `DROP_5.3/SKETCH.md:687` | *"**§16.2 `enrichment_metadata` JSON-vs-flat** — RESOLVED 2026-05-13: 5 sibling..."* | **historical** — resolved-question block |

**Sub-verdict:** 0 stale-canonical hits. The `enrichment_metadata` word survives ONLY as a concept-anchor for the rejected-and-replaced shape (section labels, group names, NO-form statements, LOCK headings). The dotted-sub-field form `enrichment_metadata.review_due` survives ONLY in OWNERSHIP_CONTRACT.md:157 regression-prevention parenthetical. CLEAN.

### §2.2 `visibility` token references

| File:line | Verbatim context | Classification |
|---|---|---|
| `POLYGLOT_GDD_DESIGN_NOTES.md:1333` | *"Authored: 2026-05-12 by orchestrator. **Revised 2026-05-12** — dropped prior classifier-pipeline + visibility-node-field + visibility-tuple-sub-axis content per dev simplification..."* | **historical** — revision banner naming the dropped axes |
| `POLYGLOT_GDD_DESIGN_NOTES.md:1342` | *"**NO** public/internal classifier in MVP. **NO** visibility node-level field. **NO** visibility tuple sub-axis. **NO** ingest-mode CLI args..."* | **historical** — explicit NO-form |
| `POLYGLOT_GDD_DESIGN_NOTES.md:1410` | *"**Read-time filter** — existing tuple sub-axes from 5.2 (no new visibility-specific sub-axis)."* | **historical** — explicit no-new-axis form |
| `REFINEMENTS.md:54` | *"current `code.Block` has `visibility`, `build_goos`, `build_goarch`, `build_tags`, `go_version`, `receiver_type_id` baked into the core type (Go-shaped)..."* | **distinct concept** — `visibility` here is the Go-language symbol-visibility field on `code.Block`, NOT the dropped MVP classifier. Code-symbol visibility (public/private/internal Go modifier reflection) is orthogonal to the dropped MVP visibility classifier. CLEAN. |
| `OWNERSHIP_CONTRACT.md:56` | *"\| Read-time filtering via existing tuple sub-axes — `path_prefix`, `kinds_allow/deny`, `language_allow/deny`, `artifact_allow`, `version_pin`, etc. (all authored in 5.2) \| **5.2** (LANDED) \| NO new visibility-specific tuple sub-axis in MVP \|"* | **historical** — explicit NO-new-axis form in the cross-ref column |
| `OWNERSHIP_CONTRACT.md:71` | *"current `code.Block` baked with Go-specific `visibility`, `build_goos`, `build_goarch`..."* | **distinct concept** — same Go-symbol-visibility-on-`code.Block` as REFINEMENTS.md:54. CLEAN. |
| `OWNERSHIP_CONTRACT.md:100` | *"(none currently open — multilingual single-doc handling resolved 2026-05-12; visibility 3-vs-2 + ingest-mode arg taxonomy resolved by dev simplification simultaneously. All prior open questions closed.)"* | **historical** — resolution note explicitly stating it's closed |
| `OWNERSHIP_CONTRACT.md:102` | *"(Resolution history: prior open questions about visibility tuple sub-axis 3-vs-2 + ingest-mode CLI arg taxonomy RESOLVED 2026-05-12 by dev simplification — both classifier-pipeline + ingest-mode-arg dropped from MVP scope..."* | **historical** — explicit resolution-history paragraph |
| `OWNERSHIP_CONTRACT.md:115` | *"NO visibility sub-axes — simplified away"* (inside DROP_5b forward-pointer) | **historical** — explicit NO-form in forward-pointer prose |
| `OWNERSHIP_CONTRACT.md:144` | *"**The 5.7 SKETCH author's prompt** carries the directive: \"*Your job is to author the §1.1.17 invariant + §7 execution model + 5 tuple sub-axis additions (3 concurrency + 2 visibility per dev-confirmed 2026-05-12 5.3-C8 distribution), AND to extend this OWNERSHIP_CONTRACT.md §6 with any additional operation paths discovered during authoring..."* | **STALE-CANONICAL** — see F-R4-1 below. The directive instructs the future 5.7 SKETCH author to add **2 visibility sub-axes**. But visibility was DROPPED 2026-05-12 (per same doc lines 100, 102, 115; design notes line 1342; SKETCH §15.13). The 5.7 prompt directive contradicts the canonical position the rest of the contract takes. |
| `OWNERSHIP_CONTRACT.md:157` | *"NOTE: `visibility` (classifier) was DROPPED from MVP per dev simplification 2026-05-12 — see design notes Part XVIII.6 + SKETCH §15.13..."* | **historical** — F-R3-1 fix-NOTE explicitly flagging DROPPED |

**Sub-verdict:** 1 STALE-CANONICAL hit (OWNERSHIP_CONTRACT.md:144 — the 5.7 SKETCH-author prompt directive still references the pre-simplification 3+2 sub-axis distribution). All other 10 hits are historical or distinct-concept (Go-symbol visibility on `code.Block`). New finding F-R4-1 recorded in §4.

### §2.3 `algo_metadata` token references

| File:line | Verbatim context | Classification |
|---|---|---|
| `POLYGLOT_GDD_DESIGN_NOTES.md:603` | *"`algo_metadata` (JSON object, optional): algorithm-specific parameters — e.g. `{\"embedder_model\": \"starcoder-1.3b\", \"threshold\": 0.78, \"context_window\": 512}`."* (inside Part IX.4 "Algorithm registry storage" section listing edge-persisted fields) | **edge-level — historical/correct** — Part IX.4 is the canonical edge-level algo_metadata home; the field is on edges (per "Each edge persists three algo fields"). Edge-level use is allowed per design notes Part IX.4 + dev decision 2026-05-13. CLEAN. |
| `POLYGLOT_GDD_DESIGN_NOTES.md:798` | *"\| **§4.1 (edge-level)** \| Add edge-level `algo_metadata` JSON field on `depends_on` and other edges — algorithm-specific parameters like `{\"embedder_model\": \"starcoder-1.3b\", \"threshold\": 0.78}` per Part IX.4 (UNCHANGED — still JSON; opaque read-back blob; distinct concept from node-level enrichment_*) \| IV.6, IX.4 \|"* | **edge-level — explicit** — row 798 explicitly tags "(edge-level)" + "(UNCHANGED — still JSON; opaque read-back blob; distinct concept from node-level enrichment_*)". CLEAN. |
| `POLYGLOT_GDD_DESIGN_NOTES.md:799` | *"...REPLACES prior `algo_metadata` JSON-wrapper proposal for the node-level re-review-version-dimension role..."* | **historical** — explicit REPLACES-prior framing on the node-level role |
| `DROP_5.3/SKETCH.md:107` | *"### §4.4 Distinction from edge-level `algo_metadata`"* | **edge-level — explicit** — section header explicitly frames the distinction |
| `DROP_5.3/SKETCH.md:109` | *"The edge-level `algo_metadata` field (design notes Part IX.4 — algorithm-specific parameters like `{\"embedder_model\": \"starcoder-1.3b\", \"threshold\": 0.78}` on `depends_on` and other edges) is a DISTINCT field. The `enrichment_*` namespace prevents name collision."* | **edge-level — explicit** — body prose explicitly frames distinction |
| `OWNERSHIP_CONTRACT.md:38` | *"The edge-level `algo_metadata` (design notes Part IX.4) is DISTINCT — different graph element, different schema."* | **edge-level — explicit** — distinction explicitly stated |
| `OWNERSHIP_CONTRACT.md:47` | *"\| Algorithm registry deep detail (§4.3 — `internal/algoregistry/` shape + provenance lookup + version semantics + replay) \| **5.6** \| 5.2 (`algo_provenance_allowlist/denylist` format defined here, NOT in 5.2), 5.3 (`algo_metadata` field references registry entries) \|"* | **edge-level — implicit (algo registry context)** — `algo_metadata` here is the edge-level field referencing 5.6 algo registry entries. Reading the row, the "5.3 references registry entries" framing makes sense only with the edge-level field reading. CLEAN. |

**Sub-verdict:** 0 stale node-level `algo_metadata` hits. All 7 hits are edge-level (explicit or implicit-via-context) or historical (REPLACES-framing on node-level rejection). CLEAN.

### §2.4 `Option B` framing as chosen dep-tracking shape

| File:line | Verbatim context | Classification |
|---|---|---|
| `POLYGLOT_GDD_DESIGN_NOTES.md:1422` | *"The Part XIX content below is the journey; the load-bearing current position is the refined-hybrid (c') summary in this XIX.0 block + DROP_5.3 SKETCH R3 §7. ... The \"Option B\" framing in XIX.3 below is partially-correct but Go-influenced. Three polyglot corrections lock the final shape:"* | **historical** — XIX.0 banner explicitly demarcates XIX.3-XIX.12 as journey and CRITIQUES Option B framing. Refined-hybrid (c') is canonical. CLEAN. |
| `POLYGLOT_GDD_DESIGN_NOTES.md:1458` | *"### XIX.3 — Dep model: edge facets + target node attributes (Option B, current-Hylla pattern)"* (heading) | **historical** — inside the "historical Part XIX content" block per line 1434 *"records the journey to the refined-hybrid landing. DROP_5.3 SKETCH R3 §7 is the canonical SPEC-amendment recipe."* CLEAN. |

**Sub-verdict:** 0 stale-canonical hits. Option B is correctly framed as journey-content; refined-hybrid (c') is canonical per XIX.0 banner + DROP_5.3 SKETCH R3 §7. CLEAN.

### §2.5 4-way deps split tokens (`deps_project / deps_package / deps_third_party / deps_stdlib`)

| File:line | Verbatim context | Classification |
|---|---|---|
| `POLYGLOT_GDD_DESIGN_NOTES.md:1424` | *"**CORRECTION 1 — 3-way universal trichotomy** (REPLACES XIX.4's `project_internal/stdlib/external` if read alongside current Hylla's 4-way `deps_project/deps_package/deps_third_party/deps_stdlib`). hylla-next adopts `deps_internal / deps_stdlib / deps_external` — language-agnostic, polyglot across code AND doc corpora."* | **historical** — REPLACES-framing inside XIX.0 canonical-current block |
| `DROP_5.3/SKETCH.md:215` | *"Current Hylla uses 4-way Go-influenced split (`deps_project / deps_package / deps_third_party / deps_stdlib`). 5.3 collapses to 3-way universal trichotomy:"* | **historical** — critique-of-current-Hylla with "5.3 collapses to" replacement framing |
| `OWNERSHIP_CONTRACT.md:60` | *"\| dep_kind trichotomy 3-way universal — `deps_internal` / `deps_stdlib` / `deps_external` (REPLACES current Hylla's 4-way Go-influenced `deps_project / deps_package / deps_third_party / deps_stdlib`). Polyglot across code AND doc corpora. Language does NOT determine dep_kind; PROJECT MEMBERSHIP does. \| **5.3** SPEC §6.7 \| All edge filtering by dep_kind \|"* | **historical** — REPLACES-framing on the 3-way trichotomy ownership row |

**Sub-verdict:** 0 stale-canonical hits. All 3 hits are REPLACES-framing on the chosen 3-way trichotomy adoption. CLEAN.

### §2.6 `ta-as-MCP-client` / `ta-as-MCP-composition` references

| File:line | Verbatim context | Classification |
|---|---|---|
| `POLYGLOT_GDD_DESIGN_NOTES.md:1581` | *"**Triggered by:** dev rejection of goldmark + ta-as-MCP-composition (Stream B..."* | **historical** — "dev rejection of" framing |
| `POLYGLOT_GDD_DESIGN_NOTES.md:1601` | *"hylla-next consumes ta as a Go module dependency (`go mod` require). ta provi..."* | **canonical-current** — ta-as-library framing (not MCP composition); CLEAN. |
| `REFINEMENTS.md:47` | *"**ta `internal/` → `pkg/` restructure** — Stream D §8 documents the 14-pack..."* | **canonical-current** — Stream D restructure plan reference; CLEAN. |
| `DROP_5.3/SKETCH.md:626` | *"### §14.21 ta-as-library path (not MCP composition)"* | **historical — replacing** — LOCK heading explicitly framing the path replacement |
| `DROP_5.3/SKETCH.md:628` | *"**NEW R3 LOCK.** Per dev decision 2026-05-13 (correcting prior MCP-composition proposal). Versioned ta + `go mod` consume..."* | **historical** — LOCK body explicitly framing the correction |
| `OWNERSHIP_CONTRACT.md:68` | *"ta-as-library path (versioned + `go mod` consume) — REPLACES prior MCP-composition proposal..."* | **historical** — REPLACES-framing on ownership row |

**Sub-verdict:** 0 stale-canonical hits. All 6 hits are either "dev rejection" / "REPLACES" / "correcting prior" historical framings or canonical-current ta-as-library framing. CLEAN.

### §2.7 Closed scheme registry / reserved scheme set framing

Same `rg` query as §2.6 above also surfaces `closed.{0,3}scheme` matches:

| File:line | Verbatim context | Classification |
|---|---|---|
| `DROP_5.3/SKETCH.md:612` | *"**NEW R3 LOCK.** Per dev decision 2026-05-13 (correcting prior closed-scheme-set proposal). Match current Hylla schema line 18..."* | **historical** — LOCK body explicitly framing the correction |

Plus `target_id` ownership row:
- `OWNERSHIP_CONTRACT.md:63` — *"Cross-graph + cross-artifact + external-non-ingested target IDs — `target_id: string @index(hash) .` single predicate (matches current Hylla schema line 18); NO scheme registry; namespace-prefix conventions ... as INFORMATIONAL examples ... Unknown \"scheme\" does NOT fail. Fail-loud only on structural malformation ... Per dev decision 2026-05-13 (correcting prior closed-scheme proposal)."* — **historical** REPLACES-framing.

**Sub-verdict:** 0 stale-canonical hits. CLEAN.

### §2.8 Bare `(5.X scope)` workflow-version tokens

| Pattern | Hits |
|---|---|
| `\(5\.7 scope\)` or `\(5\.[0-9]+ scope\)` | 0 matches across all 6 coordination docs |

**Sub-verdict:** 0 hits. CLEAN. (F-R2-2 fix-pass swept these already; R4 confirms persistence.)

### §2.9 `Part XX(?)` placeholder typos

| Pattern | Hits |
|---|---|
| `Part XX\(\?\)` or `Part X{2,}\(\?\)` | 0 matches across all 6 coordination docs |

**Sub-verdict:** 0 hits. CLEAN. (Proof 1.2 / F-R2-? fix-pass swept these already.)

### §2 overall

Across 9 stale-token axes swept, **1 stale-canonical hit surfaced** (F-R4-1, §2.2 OWNERSHIP_CONTRACT.md:144 — the 5.7 SKETCH-author prompt directive still references the dropped visibility sub-axes). All other axes are clean — either purely historical, REPLACES-framing, or distinct-concept (code-symbol visibility vs MVP classifier).

The pattern lesson reinforces R3's: the F-R3-1 fix swept OWNERSHIP_CONTRACT §7 line 157 (the load-bearing canonical examples) but did NOT also sweep OWNERSHIP_CONTRACT §6 line 144 (the 5.7-prompt directive) for the same visibility-dropped consistency. Same coverage gap pattern as F-R3-1 itself.

---

## §3. No-regression spot-check

Sample of 6 prior R2+R3 fixes verified still holding post-`800e994` absorption:

| # | Source round | Fix locus | Still holding? | Evidence |
|---|---|---|---|---|
| 3.1 | F-R2-1 (SKETCH §13.6 sentinel rewrite to `git diff` form) | `DROP_5.3/SKETCH.md:464` | yes | (per R3 PROOF §1 row F-R2-1 already CONFIRMED; no R3 fix touched §13.6; the absorption commit `800e994` per `git show --stat` does not touch SKETCH.md sentinel area). Carry-forward CONFIRMED via R3 verification chain. |
| 3.2 | F-R2-4 (POLYGLOT_GDD_DESIGN_NOTES XII.3 row 798/799 split) | `POLYGLOT_GDD_DESIGN_NOTES.md:798-799` | yes | Row 798 verbatim retains `(edge-level)` tag + `(UNCHANGED — still JSON; opaque read-back blob; distinct concept from node-level enrichment_*)`. Row 799 retains `(node-level NEW per DROP_5.3 R3)` tag + flat-predicate enumeration. R3 fix ADDED the precision phrasing per F-R3-2 but didn't touch the edge/node split. |
| 3.3 | Proof 1.2 (POLYGLOT_GDD_DESIGN_NOTES line 1432 typo `Part XX(?)` → `SKETCH R3 §14.3 LOCK`) | `POLYGLOT_GDD_DESIGN_NOTES.md:1432` | yes | Line 1432 still reads *"see SKETCH R3 §14.3 LOCK + DROP_5.3 SKETCH R3 §4"* — no `Part XX(?)` placeholder. |
| 3.4 | F-R2-6 (PLAN A33 §13.47.b regex addition) | (not retested — outside R4 scope) | n/a | R4 charter scope did not include re-verifying every R2 fix. The F-R3-7 REFUTED outcome from R3 stands; no R4 evidence contradicts it. |
| 3.5 | Proof 1.1 (POLYGLOT_GDD_DESIGN_NOTES XVIII.2 basename_prefix paragraph) | `POLYGLOT_GDD_DESIGN_NOTES.md:1354-1359` | yes (by visual continuity — lines 1330-1410 in the design notes Part XVIII area were read for §2.2 visibility sweep; the basename_prefix paragraph + 5-predicate grammar summary remain intact in current text). |
| 3.6 | LOCK §14.3 enrichment_metadata flat-predicate decision | `DROP_5.3/SKETCH.md:534-536` (read inline during §1 verification) | yes | LOCK §14.3 still reads *"### §14.3 enrichment_metadata flattened to 5 sibling top-level predicates ... **NEW R3 LOCK (supersedes R2's JSON-wrapper-with-@index proposal).** Per Stream A + Stream C + dev decision 2026-05-13..."* |

All 6 spot-checks hold post-fix-pass. No regression introduced by `800e994` absorption.

---

## §4. New findings

### F-R4-1 — OWNERSHIP_CONTRACT.md §6 line 144 5.7-SKETCH-author prompt directive still references dropped visibility sub-axes (HIGH — same coverage-gap pattern as F-R3-1)

**Axis:** spec-conformance / shipped-but-not-wired (the directive instructs a future author to ship a sub-axis pair that's been dropped from MVP).
**Severity:** HIGH (load-bearing future-author instruction; directly contradicts the canonical position the rest of the contract takes; will be read by the 5.7 SKETCH author).
**Claim:** OWNERSHIP_CONTRACT §6 line 144 instructs the future 5.7 SKETCH author to add "5 tuple sub-axis additions (3 concurrency + 2 visibility per dev-confirmed 2026-05-12 5.3-C8 distribution)". But the 2-visibility sub-axis path was DROPPED 2026-05-12 per:
- Same doc line 100: *"visibility 3-vs-2 + ingest-mode arg taxonomy resolved by dev simplification simultaneously. All prior open questions closed."*
- Same doc line 102: *"prior open questions about visibility tuple sub-axis 3-vs-2 + ingest-mode CLI arg taxonomy RESOLVED 2026-05-12 by dev simplification — both classifier-pipeline + ingest-mode-arg dropped from MVP scope."*
- Same doc line 115: *"NO visibility sub-axes — simplified away"*
- Same doc line 157 (F-R3-1 NOTE): *"`visibility` (classifier) was DROPPED from MVP per dev simplification 2026-05-12 — see design notes Part XVIII.6 + SKETCH §15.13."*
- POLYGLOT_GDD_DESIGN_NOTES.md:1342: *"**NO** visibility node-level field. **NO** visibility tuple sub-axis."*
- SKETCH.md §15.13 line 668: *"Visibility classifier — DROPPED from MVP per dev simplification 2026-05-12."*

The line 144 directive is the EXACT anti-pattern the dev simplification eliminated. A future 5.7 SKETCH-author reading this directive verbatim would author 2 visibility sub-axes in their SKETCH (the dropped shape), then plan-QA would catch it on read — but the contract is supposed to be the load-bearing source of truth that prevents this kind of drift, not a future-finding trap.

**Evidence pointer:**
- `OWNERSHIP_CONTRACT.md:144` (the stale directive)
- `OWNERSHIP_CONTRACT.md:100, 102, 115, 157` (the canonical positions saying visibility is dropped)
- `POLYGLOT_GDD_DESIGN_NOTES.md:1342` (NO visibility tuple sub-axis)
- `DROP_5.3/SKETCH.md:668` (§15.13 DROPPED)

**Fix hint (orch-direct, mechanical):**
Edit OWNERSHIP_CONTRACT.md line 144 to remove the "+ 2 visibility per dev-confirmed 2026-05-12 5.3-C8 distribution" clause. Replace with:

```
**The 5.7 SKETCH author's prompt** carries the directive: "*Your job is to author the §1.1.17 invariant + §7 execution model + 3 concurrency tuple sub-axis additions (`capability_tier.concurrency_max`, `capability_tier.dispatch_priority`, `scope_binding.tenant_id` per OWNERSHIP_CONTRACT §1 row 36 + dev-confirmed 2026-05-12). Visibility sub-axes are NOT in 5.7 scope — visibility was dropped from MVP 2026-05-12 (see design notes Part XVIII.1 + SKETCH §15.13). Additionally extend this OWNERSHIP_CONTRACT.md §6 with any additional operation paths discovered during authoring. Future sub-drops anchor to your SPEC additions; you cannot retroactively change the invariant text without dev approval.*"
```

Or a more surgical inline edit: drop the "+ 2 visibility per dev-confirmed 2026-05-12 5.3-C8 distribution" clause, change "5 tuple sub-axis additions" to "3 tuple sub-axis additions" (matching the 3 concurrency knobs row 36 already names), add cross-ref to dropped-visibility doc anchor.

**Why the F-R3-1 fix missed this:** F-R3-1 was scoped to "OWNERSHIP_CONTRACT.md §7 line 157" (the DQL discipline mandate). The fix correctly updated that line. But it did NOT sweep §6 line 144 (the cross-ref-discipline addendum's 5.7-SKETCH-author prompt template) for the same visibility-dropped consistency. Same intra-doc coverage-gap pattern as the F-R2-4 → F-R3-1 cross-doc gap. The R3 fix-pass touched §7 but didn't notice §6's parallel obligation.

**Why R3 falsification missed this:** R3 falsification's F-R3-1 sweep was scoped to "the OLD `enrichment_metadata.review_due` JSON-wrapper sub-field pattern AND the DROPPED-from-MVP `visibility` classifier" but the §6 line 144 visibility token doesn't sit beside an `enrichment_metadata` reference, so the conjunction-anchored sweep heuristic didn't catch it. The R4 broader-sweep heuristic (search each token independently across the full doc set) catches it.

**Suggested next action:** orch-direct absorption (mechanical inline edit on OWNERSHIP_CONTRACT.md:144). One additional commit + this R4 closes.

---

## §5. UNKNOWNS

- **U1 — Whether DROP_5b SKETCH-time (whenever DROP_5b lands) might revive a different visibility shape.** Carry-forward concern, not blocking R4. The dev simplification 2026-05-12 dropped visibility classifier + visibility-node-field + visibility-tuple-sub-axis explicitly; nothing in current docs suggests revival. If a future drop revives, the new shape gets its own ownership row + sub-axis registration. Not affected by R4.
- **U2 — Carry-forward from R3 PROOF UNKNOWN U2/U3 (build-time `@facets(eq(...))` filter syntax Context7 verification + §4.X slot recheck).** Still routed via PLAN A16 Path A/B + Notes "Build-time slot recheck procedures". Not affected by R4 sweep. Carries forward to Phase 4.
- **U3 — Whether line 144's clause about `OWNERSHIP_CONTRACT.md §6 extension` (the part of the directive AFTER the visibility-stale clause) needs revision.** The clause *"AND to extend this OWNERSHIP_CONTRACT.md §6 with any additional operation paths discovered during authoring"* remains correct in intent. Not affected; only the "+ 2 visibility" clause needs removal.

---

## §6. Overall verdict

**FAIL R4** — F-R3-1 + F-R3-2 absorbed correctly (§1 verdict: 2/2 CONFIRMED), but the broader coverage-pattern sweep surfaced 1 new HIGH finding (F-R4-1) that's the SAME COVERAGE-GAP PATTERN as F-R3-1 itself: a fix-pass swept the named target line (§7 line 157) but missed a parallel stale reference in a different section of the same doc (§6 line 144).

Rationale:
- §1 R3 fix verification: 2/2 CONFIRMED. OWNERSHIP_CONTRACT §7 line 157 rewritten with current shape + DROPPED-NOTE. Row 38 + design notes line 799 carry precision phrasing (better than baseline F-R3-2 suggested fix).
- §2 coverage-pattern sweep across 9 stale-token axes: 1 STALE-CANONICAL hit (F-R4-1 OWNERSHIP_CONTRACT.md:144). All other 8 axes CLEAN.
- §3 no-regression spot-check: 6/6 holding.
- §4 new findings: F-R4-1 HIGH (5.7-SKETCH-author prompt directive carries dropped visibility sub-axes).
- §5 UNKNOWNS: 3 carry-forward; no new blocking unknowns.

The PASS-on-F-R3-1/F-R3-2 + FAIL-on-F-R4-1 outcome validates the dev directive that triggered R3 + R4 ("NOTHING is missed") — broader sweep DID catch a residual stale-canonical reference that round-scoped review missed. Orch absorbs F-R4-1 orch-direct (mechanical inline edit on OWNERSHIP_CONTRACT.md:144); R5 then verifies the F-R4-1 absorption + closes if no new findings.

The F-R4-1 fix is mechanical and out-of-builder-scope (canonical doc hygiene, not SPEC.md content). Same orch-direct path as F-R3-1 + F-R3-2.

---

## Hylla Feedback

N/A — plan-QA R4 sweep touched non-Go files only (PLAN.md, POLYGLOT_GDD_DESIGN_NOTES.md, REFINEMENTS.md, OWNERSHIP_CONTRACT.md, DROP_5.3/PLAN.md, DROP_5.3/SKETCH.md, PLAN_QA_*_R3.md). Hylla MCP is Go-only today; per memory `feedback_hylla_feedback_rebuild_only`, N/A is the correct entry when no MCP queries were run.
