# DROP_5.6 — Plan-QA proof review (round 3)

**Verdict:** pass
**Round:** 3
**Reviewer mode:** proof discipline — every claim grounded in current-state evidence (Read of R3 PLAN.md + SPEC.md at each cited line + R2 PLAN_QA_FALSIFICATION_R2.md change-tracking).
**Scope:** R3 absorption audit of R2 falsification findings 2.1 (8th stale-pointer site at :1229 with distinct DROP_29+ replacement target), 2.2 (§6.9 cross-ref by reference, not 3-rule subset re-listing), 2.3 (§4.2 single-bullet REPLACE not augment), 2.4 (AC 13 :432 AMENDMENT not additive). Single-droplet markdown-only sub-drop; no global sweep.

R3 absorbs all 4 R2 unmitigated findings cleanly via widenings to ACs 2, 8, 12, 13 — no new ACs added. AC count remains 14. R1+R2-PASSED ACs (1, 3, 4, 5, 6, 7, 9, 10, 11, 14) preserved unchanged. Every R3 widening is yes/no-verifiable against post-build SPEC.md, every cited SPEC.md line resolves to actual current wording, and AC 12's row 8 carries the distinct DROP_29+ replacement target the R2 finding required. The exhaustive-search residual (sandbox-blocked grep) is explicitly handed to the builder.

---

## Grounded checks (each backed by an actual Read of R3 PLAN.md + SPEC.md)

### A. AC 12 — 8-site table accuracy (R2 finding 2.1 absorption)

R3 AC 12 (PLAN.md:92–105) widens from R2's 7-row table to an 8-row table. Each cited SPEC.md line was Read and confirmed to carry the stale forward-pointer wording AC 12's table claims:

| AC 12 row | SPEC.md line | Verified verbatim content (stale wording bold) |
|---|---|---|
| 1 (~255) | 255 | `\| trust \| trust.algo_provenance_allowlist \| ... entry format defined in a `**`forthcoming algo-registry SPEC-revision drop`**` \|` |
| 2 (~273) | 273 | "Entry format is defined in a **forthcoming algo-registry SPEC-revision drop**; ..." |
| 3 (~1229) | 1229 | "Default values + per-algo overrides are defined in the algorithm registry per §4.3; exact defaults are registry-owned (**a future algo-registry SPEC-revision drop specifies them**). This sub-section declares that per-algo caps EXIST at the SPEC level." |
| 4 (~1266) | 1266 | "Cross-artifact concept-edge resolution (§4.10; **deep semantics in a future algo-registry SPEC-revision drop**) traverses concurrently across listed artifacts." |
| 5 (~1289) | 1289 | "Algorithm registry entries (§4.3; **deep detail in a future algo-registry SPEC-revision drop**) carry an `output_mode` field ..." |
| 6 (~1299) | 1299 | "... The `output_mode` field shape in algo-entry records is owned by the algorithm registry (**deep detail in a future algo-registry SPEC-revision drop**)." |
| 7 (~1303) | 1303 | "... `model_keypath: string` field (field shape owned by the algorithm registry per §4.3; **deep detail in a future algo-registry SPEC-revision drop**). ..." |
| 8 (~1315) | 1315 | "... the algorithm registry (§4.3 algo-entry shape extension; **a future algo-registry SPEC-revision drop specifies it**)." |

All 8 lines verified to carry stale-pointer wording per current SPEC.md state. AC 12 enumerates exactly 8 rows; "ALL EIGHT sites" prose appears at PLAN.md:92.

**Row 8 (:1229) distinct replacement target check**: R2 finding 2.1's subtle root-cause divergence required row 8 to carry a different replacement target than the other 7 (the other 7 redirect to §4.3 / §4.3.3 / §4.10; row 8 must redirect to DROP_29+ algorithm-shipping drops because per-algo concurrency cap DEFAULTS are not 5.6 scope per Notes §3 YAGNI). PLAN.md:98 row 8 reads: *"Rewrite to defer to algorithm-shipping drops (DROP_29+): per-algo concurrency cap defaults are NOT 5.6 scope; §4.3 specifies the registry contract within which defaults live, but exact defaults are owned by algorithm-shipping drops (DROP_29+). Suggested wording: 'exact defaults are owned by algorithm-shipping drops (DROP_29+); §4.3 specifies the registry contract within which per-algo concurrency caps live.' NOTE: this site differs from the other 7 — it defers to DROP_29+, not to §4.3 for the default values themselves."* — distinct target correctly captured; the suggested replacement wording correctly preserves §4.3 as the registry-contract source while redirecting defaults to DROP_29+.

AC 12 verification clause at PLAN.md:105 explicitly directs QA to confirm "sites 1-2 and 4-8 carry a cross-ref to §4.3 family; site 3 (:1229) carries a reference to algorithm-shipping drops (DROP_29+) and does NOT claim §4.3 commits the exact defaults." Yes/no-verifiable post-build. **Pass.**

**Notes §2 cross-cut audit consistency**: PLAN.md:127 cross-cut row reads "5.2 (deferred via 'forthcoming' note) | §4.3 commits format... ; builder updates ALL 8 stale-pointer sites (§3.1.3 table line ~255; §3.1.3 behavioral rules line ~273; §7.2 line ~1229 — NOTE: replaces with DROP_29+ framing (per-algo cap defaults are algorithm-shipping-drop scope, not §4.3 defaults); §7.4 line ~1266; §7.6 line ~1289; §7.6 line ~1299; §7.7 line ~1303; §7.7 line ~1315)". 8 lines enumerated; :1229's distinct-target note duplicated coherently. **Pass.**

### B. AC 2 — §6.9 cross-ref by reference, not 3-rule subset (R2 finding 2.2 absorption)

R3 AC 2 (PLAN.md:82) widens from R2's "same normalization rule" parenthetical to a by-reference cross-ref framing:

> "The `slug` bullet's derivation prose CROSS-REFS §6.9 by reference (e.g., 'derived per §6.9 hierarchical-ID slug generation algorithm') — does NOT re-list normalization rules inline; §6.9 is the single source of truth for slug derivation. The §6.9 stable-slug-on-first-encounter rule (:1141) inherently grounds §1.1.18 slug immutability for concept slugs (same outcome: slug never changes after first creation). The §6.9 same-title disambiguation rule is noted as not applicable to concept canonical names (concept names unique within registry by design)."

**Grounding check against SPEC.md §6.9 (lines 1131–1147)**:

- **:1139** verbatim: "**Slug derivation**: deterministic from heading title. `## Quick Start` → `quick-start` (lowercase, spaces → hyphens, non-alphanumeric stripped, leading/trailing hyphens removed)." — confirms §6.9's 4-rule algorithm (the R2 finding 2.2 attack: R2's parenthetical listed only 3 of 4 rules; R3's by-reference framing eliminates the subset-mismatch failure mode by NOT enumerating rules inline at all).
- **:1141** verbatim: "**Stability across renames — stable-slug-on-first-encounter**: at first ingest, cache the slug derived from the heading title. On subsequent ingest, prefer the cached slug regardless of any rename; emit a `kind=section-rename` alias edge when the title-derived slug changes (new title → new slug, but old slug remains the canonical ID and continues to resolve via the alias edge)." — confirms the stability mechanism the R3 AC declares "inherently grounds §1.1.18 slug immutability for concept slugs."
- **:1143** verbatim: "**Same-title disambiguation (intra-file)**: when multiple sections share the same title within the same parent container in the same file, append a positional index suffix..." — §6.9's same-title rule is scoped intra-file (within same parent container in same file); the R3 AC's "concept names unique within registry by design" framing is a SPEC commitment about the §4.10 concept registry the builder must encode in §4.2 prose (not a claim about current §6.9 text or about §6.9's applicability to concepts). The §4.10 hybrid canonical-ID mechanism in droplet scope item 1 (PLAN.md:50) plus the §4.10 registry contract (AC 8) anchor the uniqueness commitment.

The R2 finding 2.2 attack stated: "AC 2's prose claims the rules are 'the same normalization rule' but the rule the AC literally enumerates is a proper subset of §6.9's actual algorithm." R3 absorbs by removing the inline enumeration entirely and adopting by-reference cross-ref ("derived per §6.9 hierarchical-ID slug generation algorithm"); the example phrase at the end of AC 2 ("leading/trailing hyphens also removed, as §6.9 specifies") explicitly acknowledges §6.9 carries additional rules beyond any abbreviated summary. **Pass.**

**Droplet scope item 2 cross-check (PLAN.md:50)**: droplet body reads "derived per §6.9 hierarchical-ID slug generation algorithm (§4.2 prose cross-refs §6.9 by reference — does NOT re-enumerate normalization rules; §6.9 is single source of truth)." Identical framing; no inline enumeration. **Pass.**

### C. AC 2 + AC 8 — §4.2 single-bullet REPLACE not augment (R2 finding 2.3 absorption)

R2 finding 2.3 raised the §4.2 schema-shape ambiguity: after R2 the §4.2 predicate list would carry BOTH `concept_id` AND `slug` as discrete bullets — a two-physical-predicate sync invariant the SPEC did not enforce, or a one-physical-predicate-two-names ambiguity left to the builder.

**R3 AC 2 (PLAN.md:82) explicit REPLACE statement**: "§4.2 concept-node shape carries `slug` field as a REPLACEMENT for the existing `concept_id` bullet at SPEC.md:466 (the `concept_id` bullet does NOT remain as a separate predicate entry after the build)... §4.2 predicate list post-build carries: `slug` (canonical, replacing `concept_id`), `external_refs` (new), `aliases` (existing), `domain` (existing), `provenance` (existing) — no `concept_id` bullet." Yes/no-verifiable: QA reads §4.2 post-build and confirms `concept_id` bullet absent + `slug` bullet present.

**R3 AC 8 (PLAN.md:88) §4.2 schema-shape resolution**: "**§4.2 schema-shape resolution:** the canonical DGraph predicate name is `slug`; the §4.2 bulleted predicate list at SPEC.md:466 has the existing `concept_id` bullet REPLACED (not augmented) by the new `slug` bullet. Post-build, §4.2 lists `slug` (canonical) + `external_refs` + `aliases` + `domain` + `provenance`; NO `concept_id` bullet remains in §4.2 (per AC 2). The §4.10 synonym statement explains why `concept_id` terminology survives in §4.8/§4.12/§4.13 prose and MCP response discussions despite the §4.2 schema using `slug`. QA checks: (a) §4.2 predicate list post-build has no `concept_id` bullet; (b) §4.2 has `slug` bullet; (c) §4.10 synonym statement present; (d) §4.8 `parent_concept_ids` / `children_concept_ids` field names unchanged; (e) §4.12 `concept_id` prose unchanged; (f) §4.13 `concept_id` prose unchanged."

The R2 ambiguity is resolved: `slug` is the canonical DGraph predicate name; `concept_id` is the prose synonym that survives in §4.8/§4.12/§4.13 field names + MCP prose. No two-physical-predicate sync invariant. AC 8 carries the 6-point yes/no QA checklist (a)–(f). **Pass.**

**Grounding check against current SPEC.md:466**: "`concept_id` — stable identifier." — confirmed as the existing bullet being replaced. Droplet scope item 2 (PLAN.md:50) reads "REPLACES the existing `concept_id` bullet at SPEC.md:466 (the canonical DGraph predicate name is `slug`...)" — consistent with both ACs. **Pass.**

**Notes §2 cross-cut audit (PLAN.md:136)**: "5.6 new — R2 absorption of falsification 5c; R3 absorption of falsification 2.3 | §4.10 carries explicit synonym statement; §4.8/§4.12/§4.13 `concept_id` field names unchanged (SYNONYM, not rename); §4.2 predicate list has existing `concept_id` bullet REPLACED (not augmented) by new `slug` bullet — canonical DGraph predicate name is `slug`; no two-bullet ambiguity post-build | Acceptance criterion 8 (widened in R3: requires §4.2 REPLACE, not ADD)". Coherent with ACs 2 and 8. **Pass.**

### D. AC 13 — §4.1:432 AMENDMENT not additive (R2 finding 2.4 absorption)

R2 finding 2.4 raised the "degenerate-coexistence" failure mode: AC 13's R2 framing required only a clarifying sentence ADDED near :432, leaving the existing :432 prose ("open key/value bag for algorithm-specific or human-curated annotation") intact and creating the overlap with `algo_metadata`'s "algorithm-specific structured params" claim.

**R3 AC 13 (PLAN.md:109) widened framing**: "§4.1 line 432 wording is AMENDED (not just supplemented) to remove the 'algorithm-specific' overlap with `algo_metadata`. The existing wording 'open key/value bag for algorithm-specific or human-curated annotation' MUST be replaced; new :432 wording: '`metadata` — open key/value bag for human-curated annotation or ad-hoc edge metadata. Algorithm-specific structured params go in `algo_metadata` (§4.3.3), NOT in `metadata`.' Additionally, §4.1 area gains a clarifying sentence cross-referencing §4.3.3 for algorithm-specific structured params (in addition to the :432 amendment). AND §4.3.3 prose explicitly states both fields coexist on cross-artifact edges."

Verbatim new :432 wording given. Yes/no-verifiable: QA reads SPEC.md:432 post-build, confirms (a) "algorithm-specific" no longer in `metadata`'s use-case description, (b) `metadata` field entry not removed, (c) cross-ref sentence present, (d) §4.3.3 coexistence statement present. The 5-point QA verification clause at end of AC 13 enumerates: "(a) §4.1 `metadata` field wording at ~:432 no longer contains 'algorithm-specific' in describing `metadata`'s use case; (b) §4.1 area contains a clarifying sentence cross-referencing §4.3.3; (c) §4.3.3 states both fields coexist; (d) §4.1's `metadata` field entry is NOT removed; (e) §4.3.3's `algo_metadata` entry is present with coexistence note."

**Grounding check against current SPEC.md:432**: verbatim "`metadata` — open key/value bag for algorithm-specific or human-curated annotation." — confirms current wording is the overlap-creating prose AC 13 requires to be replaced. **Pass.**

**Droplet scope item 3 cross-check (PLAN.md:64)**: "The §4.1 `metadata` field at SPEC.md:432 MUST be amended (not just supplemented) to remove the 'algorithm-specific' overlap: new wording for :432 is '`metadata` — open key/value bag for human-curated annotation or ad-hoc edge metadata. Algorithm-specific structured params go in `algo_metadata` (§4.3.3), NOT in `metadata`.'" Identical wording. **Pass.**

**Notes §2 cross-cut audit (PLAN.md:135)**: "5.6 new — R2 absorption of falsification 5a; R3 absorption of falsification 2.4 | §4.3.3 introduces `algo_metadata`...; §4.1 line ~432 wording is AMENDED (not just supplemented) to remove 'algorithm-specific' overlap — new :432 wording explicitly redirects algorithm-specific params to `algo_metadata`...| Acceptance criterion 13 (widened in R3: requires :432 wording amendment)". Coherent. **Pass.**

### E. AC numbering integrity (no new ACs in R3)

R3 PLAN.md acceptance criteria list (PLAN.md:81–110) runs: 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14 — sequential, no duplicates, no gaps. AC count = 14, unchanged from R2.

R3 absorbed R2 findings entirely via widenings to existing ACs 2, 8, 12, 13. No new ACs added (R2 had already added 13 + 14; R3 widens existing 13). **Pass.**

### F. R1+R2-PASSED ACs preserved (1, 3, 4, 5, 6, 7, 9, 10, 11, 14)

The R2 PROOF round confirmed 7 R1-PASSED ACs (1, 3, 4, 6, 7, 10, 11) plus 3 newly-passed-in-R2 ACs widened or added in R2 (5, 9, 14 — these passed R2 falsification). R3 widens only 2, 8, 12, 13 — so ACs 1, 3, 4, 5, 6, 7, 9, 10, 11, 14 should be unchanged from R2. Each was Read in R3 PLAN.md and confirmed substantively unchanged:

- **AC 1** (PLAN.md:81) — §1.1.18 invariant clause with slug immutability + external_refs-not-join-key + three falsifiable forms. Unchanged.
- **AC 3** (PLAN.md:83) — §4.2 `external_refs` field with consumer-curated semantics + no-Hylla-fetch + `graph_edit.update_metadata` population note. Unchanged.
- **AC 4** (PLAN.md:84) — §4.2 `aliases` field framing (backward-compat list + `kind=ConceptAlias` graph-node pattern). Unchanged.
- **AC 5** (PLAN.md:85) — §4.3 sub-section depth rubric (13 named items across §4.3.1/§4.3.2/§4.3.3; degenerate-treatment clause). Unchanged from R2.
- **AC 6** (PLAN.md:86) — edge-level algo fields vs node-level `enrichment_*` predicates distinction. Unchanged.
- **AC 7** (PLAN.md:87) — §4.3 §1.1.17 / §7 cross-ref for algorithm registry invocation. Unchanged.
- **AC 9** (PLAN.md:89) — §3.8 heading style verbatim form `### 3.8 Shadow-graph implementation strategy`. Unchanged from R2.
- **AC 10** (PLAN.md:90) — §3.8 §1.1.17 / §7 cross-refs for shadow create/merge/delete. Unchanged.
- **AC 11** (PLAN.md:91) — §3.1.15 L5 table forward-pointer update from `§3.X` to `§3.8 Shadow-graph implementation strategy`. Unchanged.
- **AC 14** (PLAN.md:110) — §4.3 one-sentence informational mention of per-artifact-scoped algorithm registrations + deferral-to-DROP_8 clause. Unchanged from R2.

All ten preserved ACs verified present and substantively unchanged. No silent mutation. **Pass.**

### G. Exhaustive-search residual handed to builder

R3 PLAN.md:107 adds the exhaustive-search note: "**Exhaustive-search note:** sandbox-blocked grep; exhaustive Read-based survey covered §3.1.3 (lines ~250-280), §4.1 (lines ~425-440), §4.2 (lines ~460-480), §4.9-§4.14 (lines ~550-640), §6.9 (lines ~1131-1147), §7.2-§7.7 (lines ~1225-1320) — all algorithm-registry-adjacent sections. Survey confirmed exactly 8 sites; no 9th found. If grep is available during the build phase, builder should run `grep -n \"SPEC-revision drop\" SPEC.md` to confirm no additional sites exist before closing build."

The caveat is explicit; the builder's grep-during-build is the residual safety net. The R2 falsification reviewer's own `rg` succeeded with 8 hits (R2 finding 2.1 evidence), independently confirming the count from a different tool path. Two independent paths (R2 `rg` + R3 Read-survey) converged on 8. Pass. **Pass.**

---

## Closing certificate

- **Premises:** every R2 unmitigated finding (2.1, 2.2, 2.3, 2.4) must have a corresponding R3 AC widening carrying verifiable wording; every cited SPEC.md line must genuinely contain the claimed stale wording; AC 12 row 8 (:1229) must carry the distinct DROP_29+ replacement target; AC 2 must cross-ref §6.9 by reference (no inline rule enumeration); ACs 2 + 8 must mandate §4.2 REPLACE not augment; AC 13 must require AMEND of :432 (not just additive clarifying sentence); AC numbering must remain 14 with no new ACs added; R1+R2-PASSED ACs (1, 3, 4, 5, 6, 7, 9, 10, 11, 14) must survive R3 unchanged.
- **Evidence:** R3 PLAN.md Read in full (PLAN.md:1-163); SPEC.md Read at lines 250-284, 425-475, 1125-1147, 1220-1316; R2 PLAN_QA_FALSIFICATION_R2.md Read for change-tracking; R2 PLAN_QA_PROOF_R2.md Read for AC-preservation baseline.
- **Trace or cases:** all 8 active-verification items from the orchestrator brief executed: (1) AC 12 8-site table + row 8 distinct target verified line-by-line; (2) AC 2 by-reference §6.9 framing verified, stable-slug-on-first-encounter grounding confirmed against :1141, same-title-disambiguation N/A-for-concepts is a coherent SPEC commitment grounded in §4.10 registry-uniqueness discipline; (3) AC 2 + droplet scope item 2 single-bullet REPLACE confirmed against :466; (4) AC 8 6-point yes/no checklist confirmed; (5) AC 13 :432 AMENDMENT with verbatim new wording confirmed against current :432; (6) AC numbering 1-14 sequential with no new ACs in R3; (7) 10 R1+R2-PASSED ACs confirmed unchanged; (8) exhaustive-search caveat confirmed in PLAN.md:107.
- **Conclusion:** PASS. Zero unmitigated counterexamples to PASS verdict; all 4 R2 unmitigated findings absorbed via verifiable AC widenings.
- **Unknowns:** none load-bearing. One informational residual — the sandbox-blocked grep is correctly handed to the builder via PLAN.md:107; R2 falsification's own `rg` independently confirmed 8 sites, providing convergence. If builder's grep finds a 9th site during build, the build-time absorption is a minor scope-expansion handled by builder + build-QA.

## Hylla Feedback

None — Hylla MCP was not used in this review (markdown-only verification of SPEC.md / PLAN.md / R2 QA files per project rule "Non-Go code: use Read, Grep, Glob, Bash directly. Hylla doesn't cover non-Go files."). N/A for this audit.
