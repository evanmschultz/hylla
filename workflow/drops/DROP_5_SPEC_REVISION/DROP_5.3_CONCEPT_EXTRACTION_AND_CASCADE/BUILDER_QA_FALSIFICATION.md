# DROP_5.3 — Build QA Falsification

Append a `## Droplet N.M — Round K` section per build-QA falsification attempt.

## Droplet 5.3.1 — Round 1

- **QA agent:** `go-qa-falsification-agent`
- **Started:** 2026-05-14
- **Files reviewed:**
  - `SPEC.md` (worktree root)
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/PLAN.md`
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/BUILDER_WORKLOG.md`
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/SKETCH.md` (§9, §11, §13)
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/RESEARCH/ta_inspiration_history.md`
  - `git show HEAD~1:SPEC.md` (pre-build SPEC) vs `git show 53fbf17 SPEC.md` (build commit diff)
- **Attack methodology:** read PLAN A1-A38 + builder claims, then read SPEC.md at each cited location plus the diff to verify the literal text against the prescribed text and against SKETCH instructions. No Hylla queries (markdown-only).

### Attack 1 — Acceptance-bullet false-pass attacks

1.1 **A4 `@index(hash)` count sentinel** — passes by intent. The actual added `@index(hash)` decorations land in §4.1.1 (×2: `enrichment_algo_provenance`, `enrichment_algo_version`), §4.2.1 (×1: `node_language`), §6.7 (×3: `target_id`, `parent_id`, `tail_symbol`). The sentinel `@index(hash)` count in the FILE is ≥7 — far above 5 — and the diff-form sentinel §13.6 (`git diff HEAD SPEC.md | grep -cE '^\+.*@index\(hash\)'`) gets ≥3. No false-pass.

1.2 **A14 refined-hybrid declaration** — passes meaningfully. Line 904: `### §6.7 Dep-tracking — refined-hybrid (c') model`. The three-layer model is explicitly enumerated (lines 910-916: scalar lists + `[uid] @reverse` edges + `@facets`). The 3-way trichotomy is explicit (lines 925-928). The phrase is load-bearing in context, NOT a near-miss.

1.3 **A21 `target_id: string @index(hash) .` declaration vs reference** — the SPEC text at line 1003 IS the predicate declaration in DQL form (backtick-wrapped): "`target_id: string @index(hash) .` is a single string predicate for targeting nodes in external artifacts or not-yet-ingested sources." This is the declaration, not just a reference. Sentinel passes meaningfully.

1.4 **A23 doc.* type families** — actually declared. Lines 409-425 enumerate 17 `doc.*` types in `- **\`doc.X\`** — description` form, including 15 of the 15 in the §13.31 allowlist (`Doc, Section, Paragraph, CodeBlock, List, Table, Blockquote, Image, Link, Figure, Equation, Citation, Abstract, Footnote, Frontmatter`) plus `DefinitionList` and `ReferenceEntry` as bonuses. `concept.Concept` at line 429 (×1). `paper.Paper` + `paper.Reference` at lines 433-434 (×2). All sentinels (§13.31, §13.32, §13.33) PASS.

1.5 **A30 §1.1.17 stub — verbatim text** — TEXT IS VERBATIM. SKETCH §11.1 specifies the exact bullet text. SPEC.md line 30 matches character-for-character. The stub ENDS with "owned by §7." (no `DROP_5.7`, no bare `5.7`). PASSES on text content.

1.6 **A36 heading sigil normalization completeness** — passes within the in-scope ranges (§4, §5, §6). Out-of-scope §7.X and §8.X headings remain un-prefixed (lines 1086, 1093, 1100, 1108, 1115, 1127, 1153, 1164, 1180) but this is OUT OF A36 SCOPE per the sentinel which is explicitly limited to §4/§5/§6. No false-pass within scope.

**EXHAUSTED Attack 1 — no concrete sentinel false-pass found.**

### Attack 2 — Cross-reference attacks

2.1 **§6.3 boundary line forward references** — line 827: "is per §1.1.17 and `[FUTURE §7]`." `§1.1.17` resolves to the newly-landed stub at line 30 (valid). `[FUTURE §7]` is a bracket-marker for §7 which does not exist (correctly left as a marker). PASS.

2.2 **§4.14 cadence reference to §3.1.3** — line 542: "The `capability_tier.review_cadence` object (§3.1.3)" resolves to line 240 of §3.1.3 ("Shape defined in §4.14 (re-review cadence)"). Bidirectional anchor PASSES.

2.3 **§4.11 cross-ref §4.10 + §4.14** — line 497: "concept's canonical slug per §4.10 as the join key" → §4.10 at line 482 exists. Line 505: "cadence (§4.14)" → §4.14 at line 540 exists. PASSES.

2.4 **§6.7 anchors — §6.1 + §4.10 + §4.3 + §6.3** — §6.7 references §6.1 (adapter contract, retroactive sub-drop), §4.3 (algo registry — exists at line 438), §6.3 (line 810 exists). PASSES.

**EXHAUSTED Attack 2 — no broken cross-references found.**

### Attack 3 — Stale-content regression attacks

3.1 **`enrichment_metadata.X` JSON-wrapper regression** — line 377 explicitly states "NO `enrichment_metadata: string` (JSON blob) predicate". No regression.

3.2 **`visibility` / `algo_metadata` / Option B / 4-way deps / ta-MCP / closed-scheme / Part XX(?) / DROP_5.7-in-stub** — none of these are reintroduced. The trichotomy is explicitly 3-way (lines 925-928) and labeled "replaces Go-influenced 4-way split". The §6.7 archive removal is clean. Pass.

3.3 **`DROP_5.7` / `DROP_5b` literals in SPEC text** — searched for these in the diff `+` lines. None added. Builder used "a retroactive sub-drop" and "a future build drop" instead — paraphrasing avoids the literal.

3.4 **`forthcoming` lines added** — none added by the builder. Pre-existing `forthcoming` references at lines 234 and 243 are not modified by this build. Sentinel §13.49 (diff-only) passes.

**EXHAUSTED Attack 3 — no stale-content regressions found.**

### Attack 4 — ta-patterns archival completeness

4.1 **Archive file content vs old SPEC §6.7 content** — read `RESEARCH/ta_inspiration_history.md` (21 lines) and compared with `git show HEAD~1:SPEC.md` §6.7 area. All six §6.7.1-§6.7.6 bullets from the prior SPEC are verbatim-preserved in the archive (lines 13-18 of the archive). The header "### 6.7 Patterns from ta worth evaluating (inspiration, not integration)" is preserved (line 9 of archive). The lead-in "Per `RESEARCH_TA_MARKDOWN.md` (verified):" is preserved (line 11). The trailing "Each pattern is an INPUT to the design conversation per rebuild drop" sentence is preserved (line 20). PASSES.

4.2 **§13.30 sentinel** — `grep -cE 'Patterns from ta worth evaluating' SPEC.md` returns 0. The phrase is REMOVED from SPEC.md. PASSES.

**EXHAUSTED Attack 4 — archive faithful and SPEC removal complete.**

### Attack 5 — Heading sigil normalization completeness (A36)

5.1 **Out-of-scope §7/§8 unchanged** — §7.X and §8.X headings (lines 1086-1115, 1127-1180+) remain un-prefixed. A36 explicit text limits scope to §4/§5/§6 — so this is NOT a violation of the sentinel.

5.2 **In-scope §4/§5/§6** — every §4.X heading 4.1-4.14 prefixed (lines 351, 389, 438, 448, 452, 456, 462, 466, 476, 482, 488, 512, 525, 540). §5.X 5.1-5.10 prefixed (lines 582, 597, 608, 618, 626, 638, 668, 678, 690, 700). §6.X 6.1-6.10 prefixed (lines 715, 730, 810, 833, 837, 847, 904, 1016, 1047, 1065). PASSES.

5.3 **§5.7-§5.10 normalization not in PLAN scope but done** — builder normalized §5.X comprehensively. Good.

**EXHAUSTED Attack 5 — A36 sentinel satisfied within declared scope.**

### Attack 6 — Builder's @facets Path B decision (A16)

6.1 **Path B declaration unambiguity** — line 920: "`@facets(eq(...))` DQL FILTER syntax is unverified in DGraph v25 documentation — Hylla uses retrieve-then-filter-in-Go for per-edge facet filtering." This is unambiguous: the SPEC commits to retrieve-then-filter-in-Go. PASSES.

6.2 **Builder claim of Context7 verification** — builder worklog states two Context7 queries returned generic DQL filter examples but were silent on `@facets(eq(...))` filter syntax. This matches SKETCH §7.5 UNKNOWN status. Decision documented.

**EXHAUSTED Attack 6 — Path B declared unambiguously.**

### Attack 7 — Cross-sub-drop boundary violations

7.1 **§1.1.17 stub stays within "single paragraph invariant statement"** — line 30 is a single bullet (one paragraph). Forbidden content (scheduler/pool/back-pressure prose beyond forward-pointer) absent except the forward-pointer line itself. PASS per A31 sentinel.

7.2 **§4.X cadence avoided algo_scope entry format (5.6 scope)** — §4.14 mentions `algo_scope: list of string` (line 559) but defers entry format to §4.3 (line 574: "`algo_scope` entry format defers to the algorithm registry definition at §4.3"). NOT 5.6-scope authoring. PASS.

7.3 **§6.7 avoided authoring concept canonical-ID / algo registry shape / execution model** — §6.7 names `target_id` and `parent_id` as containment / external-target pointers but does NOT define `slug`, `aliases`, or `external_refs` (those are 5.6 §4.10's scope). Does NOT define algo registry entry shape (5.6 §4.3). Does NOT author scheduler / pool / back-pressure (5.7 §7). PASS.

7.4 **doc.*/concept.*/paper.* per-type predicate enumeration** — line 436: "Concrete predicate sets per type (e.g. `paper.Paper.doi: string @index(hash)`, `doc.Section.heading_level: int`) land in per-format adapter drops." This is the contract DEFERRAL line. Stubs only — no per-type predicates authored. PASS.

**EXHAUSTED Attack 7 — boundaries respected.**

### Attack 8 — Builder's slot recheck claims

8.1 **§4.14 was next available slot** — verified by reading SPEC.md lines 351-540: §4.1, §4.1.1, §4.2, §4.2.1, §4.3, §4.4, §4.5, §4.6, §4.7, §4.8, §4.9, §4.10, §4.11, §4.12, §4.13, §4.14. No prior §4.14 collision. Builder's slot claim PASSES.

8.2 **§1.1.17 not pre-present** — verified by reading `git show HEAD~1:SPEC.md` §1.1 area (lines 14-32 of pre-build SPEC). §1.1.17 absent in pre-build. Builder's claim PASSES.

8.3 **§6.6 sub-headings numbered** — verified lines 851, 861, 865, 871, 875 in SPEC.md contain `#### §6.6.1`, `§6.6.2`, `§6.6.3`, `§6.6.4`, `§6.6.5`. All 5 numbered correctly. PASSES.

**EXHAUSTED Attack 8 — slot rechecks correct.**

### Attack 9 — Sentinel false-pass on unexpected counts

9.1 **A4 sentinel §13.3 — `enrichment_review_due` ≥3** — actual count in SPEC.md is ~9 occurrences (lines 372, 383, 383, 542, 549, 552, 565, 569, 572). Above threshold but in EXPECTED locations (§4.1.1 + §4.14 + §1.2.4). Sentinel description in PLAN says "§4.1.1 definition + §4.X cadence connection + §4.4 query example". §4.4 query example does NOT mention `enrichment_review_due` (§4.4 is "Cross-repo dependency DAG"; lines 448-450). The sentinel description's `§4.4` claim is INACCURATE prose — but the numerical sentinel passes anyway because actual count > 3. **OPEN MINOR FINDING:** sentinel-description anchor `§4.4 query example` is inaccurate (§4.4 doesn't reference `enrichment_review_due`). Not a build failure, but a planning-doc accuracy nit.

9.2 **A3 sentinel §13.4 — 5 enrichment predicates** — each named at least once. Verified at lines 370-374. PASS.

9.3 **A11 sentinel §13.13 — `go.sum|Cargo.lock|node_modules`** — multiple matches; expected items in §6.6.5 skip-list (lines 881, 883). PASS in expected location.

**EXHAUSTED Attack 9 — no sentinel passes from unexpected locations.**

---

## Counterexamples

### Counterexample 2.1 — §1.1.17 stub placed BEFORE §1.1.16 (non-monotonic slot ordering)

**Severity:** medium (textual quality issue; numeric ordering convention violated).

**Evidence:** SPEC.md line 30 contains `§1.1.17` stub; line 31 contains `§1.1.16`. Slot order in §1.1 is now: §1.1.13 (line 29) → §1.1.17 (line 30) → §1.1.16 (line 31). Builder worklog explicitly states "added verbatim stub per SKETCH §11.1 immediately before §1.1.16."

**Reasoning:** The §1.1.X invariants are an ORDERED numeric list (1, 2, 3, …, N). Inserting §1.1.17 BEFORE §1.1.16 violates the natural numeric monotonic ordering convention for the list. PLAN A30 says "added verbatim stub per SKETCH §11.1" — SKETCH §11.1 says "single bullet in SPEC's §1.1 invariant list" without explicit order. But OWNERSHIP_CONTRACT §2 reserves §1.1.14 and §1.1.15 (not landed) — implying §1.1.16 would naturally be followed by §1.1.17. Builder's choice to place §1.1.17 BEFORE §1.1.16 is unjustified.

**A32 sentinel §13.46 status:** PASSES technically (count ≥15) — sentinel doesn't check ordering.

**Suggested fix:** swap lines 30 and 31 so the slot order reads §1.1.13 → §1.1.16 → §1.1.17. Single Edit operation.

### Counterexample 2.2 — `kind=doc.Section` vs PLAN-locked `kind=Section`

**Severity:** medium (semantic content deviation from locked spec text).

**Evidence:** SPEC.md line 43 contains "`summary_long_only` (DEFAULT) — LLM summary on `kind=doc.Section` ONLY". PLAN A28 prescribes: "`summary_long_only` (DEFAULT — LLM summary on `kind=Section` ONLY". SKETCH §9.1 (line 379) prescribes: "`summary_long_only` (DEFAULT) — LLM summary on `kind=Section` ONLY".

**Reasoning:** Both PLAN and SKETCH explicitly say `kind=Section` (no `doc.` namespace prefix). Builder unilaterally substituted `kind=doc.Section`. This is arguably MORE precise (consistent with §4.2.1's `doc.*` type-family scheme) but it's a substantive deviation from locked text. The PLAN's "yes/no verifiable" criterion is met by the SKETCH/PLAN text, NOT by the builder's reinterpretation.

**Note:** This may be acceptable refinement given §4.2.1 introduces the `doc.*` namespace in THIS same diff. But the deviation should be explicitly justified somewhere (e.g. in BUILDER_WORKLOG.md) rather than silent.

**Suggested fix:** either (a) revert to `kind=Section` per PLAN, OR (b) document the refinement reason in BUILDER_WORKLOG.md + add a justification note in §1.2.4.5 prose ("`kind=doc.Section` per §4.2.1 doc.* namespace") so the deviation is traceable.

### Counterexample 2.3 — Inconsistent `[FUTURE §1.1.17]` bracket-marker resolution against SKETCH §11.3

**Severity:** medium (instruction violation; mechanical-pass scope leaked).

**Evidence:**

- SKETCH §11.3 (line 433-435): "`[FUTURE §1.1.17]` markers in §6.3 specifically get REPLACED with concrete `§1.1.17` anchors. `[FUTURE §7]` and `[FUTURE §1.1.17]` markers elsewhere (e.g. §4.X cadence, §6.7 dep tracking) remain as bracket-markers — only §6.3's anchor to §1.1.17 resolves in 5.3; rest stays for DROP_5b."
- SPEC.md §4.14 line 569: "Scheduling and pool sizing per §1.1.17 and `[FUTURE §7]`." — `§1.1.17` is CONCRETE (should have been `[FUTURE §1.1.17]`).
- SPEC.md §6.7 Pass 2 line 987: "Both passes run per §1.1.17 and `[FUTURE §7]`." — `§1.1.17` is CONCRETE (should have been `[FUTURE §1.1.17]`).
- SPEC.md §4.11 line 505: "operation timing per `[FUTURE §1.1.17]` / `[FUTURE §7]`." — correctly LEFT as bracket-marker.

**Reasoning:** The builder selectively resolved §1.1.17 bracket-markers in §4.14 and §6.7 to concrete anchors despite SKETCH §11.3 explicitly stating only §6.3's anchor should resolve. §4.11 was left correctly. Inconsistency means DROP_5b's mechanical sed-replacement absorption pass now has partial work (§4.11 still needs sed; §4.14 and §6.7 already done). The SKETCH explicitly partitioned this work to keep DROP_5b's absorption mechanical.

**Defensibility consideration:** §1.1.17 IS landed by 5.3, so referencing it concretely is factually correct. But the SKETCH instruction was explicit about which references resolve in 5.3 vs DROP_5b. Inconsistency is the violation.

**Suggested fix:** either (a) restore `[FUTURE §1.1.17]` in §4.14 line 569 and §6.7 line 987 (revert to SKETCH §11.3 intent), OR (b) resolve §4.11 line 505 too (full resolution in 5.3, supersede SKETCH §11.3 partition explicitly). Option (a) restores SKETCH intent; option (b) requires a written supersede note in BUILDER_WORKLOG.md.

---

## Open findings (not counterexamples; warrant attention but not blocking)

### Finding 3.1 — A4 sentinel-description (§13.3) anchor inaccuracy

Sentinel §13.3 description says `enrichment_review_due` appears in "§4.1.1 definition + §4.X cadence connection + §4.4 query example". §4.4 ("Cross-repo dependency DAG", line 448) does NOT mention `enrichment_review_due`. The sentinel passes numerically but the description's "§4.4 query example" anchor is wrong. Planning-doc accuracy nit — not a build issue. No action required on the build; consider correcting in any future SKETCH/PLAN doc edits.

### Finding 3.2 — Pre-existing `forthcoming` instances at lines 234 and 243

Sentinel §13.49 is diff-only (`^+` lines), so pre-existing `forthcoming` text was correctly NOT touched. This is intentional: line 234 references "forthcoming GDD-primitives SPEC-revision drop" and line 243 references "forthcoming algo-registry SPEC-revision drop". Both are PRE-EXISTING from prior drops and out of 5.3 scope. No issue with the build. Just noting these exist and the sentinel correctly ignores them.

### Finding 3.3 — §6.6.3 prose modification ("current sub-drop (5.1)" → "current rebuild sub-drop")

The builder removed the parenthetical "(5.1)" from §6.6.3 prose ("the current sub-drop (5.1) has no Go code" → "the current rebuild sub-drop has no Go code"). This is a stale-reference cleanup (5.1 is no longer the "current" sub-drop in 5.3's context). Not in 5.3's scope per PLAN.md, but defensible as drive-by cleanup of an inaccuracy in untouched prose. Mark as a minor scope-creep — not blocking, but worth noting that the builder edited prose outside the locked amendments.

---

## Summary

**Verdict:** FAIL (3 confirmed counterexamples, 0 attack-family exhaustion failures).

**Confirmed counterexamples:** 3 (all medium severity; none load-bearing for correctness, but all warrant fix-in-R2 absorption):

- 2.1 §1.1.17 stub placement before §1.1.16 (non-monotonic slot ordering — quick swap fix)
- 2.2 `kind=doc.Section` substitution vs locked `kind=Section` (justify refinement OR revert)
- 2.3 Inconsistent `[FUTURE §1.1.17]` bracket-marker resolution (SKETCH §11.3 partition violated for §4.14 + §6.7)

**Open findings:** 3 (informational; not blocking):

- 3.1 §13.3 sentinel description anchor inaccuracy
- 3.2 Pre-existing `forthcoming` instances correctly untouched
- 3.3 §6.6.3 drive-by stale-reference cleanup (scope-creep but defensible)

**Routing recommendation:** Orchestrator dispatches a build-R2 absorption with the 3 confirmed counterexamples. R2 is a single SPEC.md edit pass: swap §1.1.16/§1.1.17 ordering, decide `kind=Section` vs `kind=doc.Section` (with dev consent if substitution kept), revert §4.14 line 569 + §6.7 line 987 to `[FUTURE §1.1.17]` bracket-marker form (assuming SKETCH §11.3 partition stays in force). All three are surgical edits.

## Hylla Feedback

N/A — review touched non-Go files only. Hylla MCP is Go-only; no Hylla queries were run.
