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

---

## Droplet 5.3.1 — Round 2

- **QA agent:** `go-qa-falsification-agent`
- **Started:** 2026-05-14
- **Scope:** post-fix-pass cumulative SPEC.md state; re-attack R1 CEs for residuals + fresh attack vectors (cross-ref integrity, type-namespace consistency, stale concepts, fail-loud, YAGNI, ambiguity).
- **Files reviewed:**
  - `SPEC.md` (worktree root; sections §1.1, §1.2.4, §3.1.3, §4.1.1, §4.2.1, §4.11, §4.14, §6.2, §6.3, §6.6, §6.7)
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/SKETCH.md` (§9, §11, §13)
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/PLAN.md`
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/BUILDER_WORKLOG.md` (R1 + fix-pass)
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/BUILDER_QA_FALSIFICATION.md` (R1)
- **Methodology:** anti-fabrication — every CE backed by Read tool call with verbatim quote ≤2 lines; suspected-but-ungrounded findings recorded separately.

### Verdict

**fail** — 1 confirmed counterexample (cross-section type-namespace inconsistency that the R1 CE 2.2 fix-pass missed sweep-wise); 1 suspected-but-defensible (deferred); 2 informational findings.

### Re-attack of R1-resolved CEs (residual sweep)

#### CE 2.1 residual — §1.1.17 placement (RESOLVED, no residual)

**Attack vector:** verify §1.1.17 monotonic placement; check whether other §1.1.X bullets out of order or whether anything else cross-references §1.1.17 with an ordering assumption that the move broke.

**Evidence (Read SPEC.md:29-31):**
```
- **§1.1.13 Hylla does NOT use SQLite under any condition...
- **§1.1.16 Search-result + graph-nav consumer-gate invariant...
- **§1.1.17 — Bottom-up cascade ORDER is structurally observed...
```

§1.1.17 sits after §1.1.16. Monotonic restoration verified. §1.1.14 + §1.1.15 are absent (reserved per OWNERSHIP_CONTRACT §2; not within 5.3's authorship scope per A32 sentinel description). §6.3 cross-ref to §1.1.17 (line 827: "is per §1.1.17 and `[FUTURE §7]`") resolves correctly. No downstream cross-ref ordering assumption broken.

**Status:** mitigated by fix-pass.

#### CE 2.2 residual — `kind=doc.Section` substitution (STILL STANDING — cross-section inconsistency)

**Attack vector (load-bearing fresh sweep):** the fix-pass justified `kind=doc.Section` via §4.2.1 type-family namespace. But does §6.2 (which 5.3 did NOT touch) still use UNprefixed `Document` / `Section` / `Heading` / `Paragraph` kind names for doc-side tier-1? If yes, §1.2.4.5's `kind=doc.Section` references a namespace prefix that §6.2's tier-1 catalog does NOT carry.

**Evidence (Read SPEC.md:752-758, §6.2 doc-side tier-1 table):**

```
**Document-side, Tier 1** (per design notes Part II):

| Family | Kinds |
|---|---|
| Structural | `Document`, `Section`, `Heading`, `Paragraph` (content-heavy) |
| Academic (paper-specific) | `Theorem`, `Lemma`, `Proof`, `Definition`, `Corollary`, `Example`, `Remark`, `BibEntry` |
```

Unprefixed: `Document`, `Section`, `Heading`, `Paragraph`, `Theorem`, etc.

**Evidence (Read SPEC.md:399-425, §4.2.1 type-family stubs):**

```
**`doc.*` type family** (structural document nodes):
- **`doc.Doc`** — root container for a document...
- **`doc.Section`** — heading-anchored container.
- **`doc.Paragraph`** — leaf prose block.
```

Prefixed: `doc.Doc`, `doc.Section`, `doc.Paragraph`, etc.

**Evidence (Read SPEC.md:43, §1.2.4.5):**

> `summary_long_only` (DEFAULT) — LLM summary on `kind=doc.Section` ONLY; all other doc-side tier-1 kinds skip

References the PREFIXED namespace.

**Reasoning:** the drop introduced the `doc.*` prefix namespace in §4.2.1 (NEW) and §1.2.4.5 (NEW), but §6.2's pre-existing tier-1 doc kind catalog uses UNPREFIXED kind names. A reader querying `kind=doc.Section` against the §6.2-cataloged kinds gets ZERO results; a reader querying `kind=Section` against the §4.2.1-namespaced types gets ZERO results. Either:

- (a) §4.2.1 should NOT use the `doc.` prefix (align with §6.2 convention), OR
- (b) §6.2 needs an update to use `doc.*` prefix (but 5.3 SCOPE excludes §6.2 per OWNERSHIP_CONTRACT — would be a different drop), OR
- (c) SPEC needs an explicit reconciliation paragraph: "§6.2's tier-1 doc kinds map to §4.2.1 namespace as `doc.<kind>`" or equivalent.

R1 fix-pass justified `kind=doc.Section` based on §4.2.1's namespace consistency — but that justification looked only at §4.2.1↔§1.2.4.5 alignment; the cross-section pair §6.2↔§4.2.1 was unswept. This is the same pattern dev called out: "every concept fix-pass touched, sweep for the SAME concept elsewhere."

**Defensibility consideration:** one could argue §6.2 will be updated retroactively by DROP_5b mechanical sed-replacement (the same way bracket-markers get absorbed). But:

1. §6.2 kind updates are NOT a mechanical text replacement — they touch the canonical kind catalog and are load-bearing for the kind registry (§6.2 line 803 "Registry package: `internal/core/kindregistry/`"). This is semantic, not mechanical.
2. SKETCH §11.3 partition explicitly enumerates bracket-marker absorption; no parallel SKETCH provision for cross-section kind-name reconciliation exists.
3. No SPEC text states "§6.2 tier-1 doc kinds are implicitly `doc.*`-prefixed." A reader cannot infer the reconciliation; ambiguity is silent.

**Severity:** medium — load-bearing semantic inconsistency. Affects the kind registry's discriminator. If a future per-format adapter emits `kind=doc.Section`, the §6.2-cataloged `Section` kind never matches; if it emits `kind=Section`, the §1.2.4.5 `doc_files` rule's `summary_long_only` mode never fires.

**Suggested fix:** add a one-paragraph reconciliation note in §4.2.1 immediately after the type-family declaration: "Type-family-prefixed kind names (`doc.Doc`, `doc.Section`, etc.) are the canonical predicate values; the §6.2 tier-1 doc kind catalog's un-prefixed names (`Document`, `Section`, etc.) are SHORTHAND for cross-language family-naming and resolve to the prefixed form at registry-write time." OR explicitly defer the §6.2↔§4.2.1 reconciliation to a future drop in SKETCH-supplement form, but record that gap in REFINEMENTS.md so the next adapter drop catches it.

**Status:** still standing.

#### CE 2.3 residual — `[FUTURE §1.1.17]` partition (RESOLVED, no residual)

**Attack vector:** verify every `[FUTURE §1.1.17]` and `§1.1.17` occurrence aligns with SKETCH §11.3 partition (§6.3 concrete; §4.11 + §4.14 + §6.7 keep bracket).

**Evidence (Read SPEC.md:827, §6.3 boundary):**

> The EXECUTION MODEL — concurrent dispatch, scheduling, pool sizing — is per §1.1.17 and `[FUTURE §7]`.

Concrete `§1.1.17` ✓ (per SKETCH §11.3 partition for §6.3).

**Evidence (Read SPEC.md:505, §4.11 step 5):**

> operation timing per `[FUTURE §1.1.17]` / `[FUTURE §7]`.

Bracket form ✓.

**Evidence (Read SPEC.md:569, §4.14 mode-semantics `continuous`):**

> Scheduling and pool sizing per `[FUTURE §1.1.17]` and `[FUTURE §7]`.

Bracket form ✓.

**Evidence (Read SPEC.md:987, §6.7 Pass 2):**

> Both passes run per `[FUTURE §1.1.17]` and `[FUTURE §7]`.

Bracket form ✓.

All four occurrences match SKETCH §11.3 partition exactly. No residual.

**Status:** mitigated by fix-pass.

#### A33 residual — sub-drop / drop-ID tokens (RESOLVED, no residual; minor demonstrative ambiguity)

**Attack vector:** verify zero `sub-drop` / `DROP_5` / `workflow/drops/` tokens in 5.3 additions; check whether the substituted prose introduces new ambiguity.

**Evidence (Read SPEC.md:867-869, §6.6.3):**

> **NEVER USE ta DIRECTLY.** ta is a one-way design study...
> Mechanical enforcement of this sentinel (import-grep against `ta/` paths) is deferred to the first language-adapter drop where Go imports actually land — this SPEC-only drop has no Go code, so the sentinel has nothing to check.

Phrase: "this SPEC-only drop has no Go code". The demonstrative "this" lacks a clear antecedent within SPEC itself (the SPEC doesn't define what "drop" means or which drop "this" is). A reader reading SPEC.md cold encounters undefined "this SPEC-only drop."

**Defensibility consideration:** the prose semantically conveys "the SPEC-revision drop that authored this paragraph." A reader can infer it from context. The substitution achieves the A33 sentinel goal (no `sub-drop` literal) without inventing a worse alternative. The ambiguity is mild prose noise, not a load-bearing semantic gap.

**Status:** mitigated by fix-pass; minor prose ambiguity noted but not load-bearing.

### Fresh attack vectors

#### Fresh CE 3.1 — §6.6.5 glob-notation contradicts no-glob predicate grammar (CONFIRMED, low severity)

**Attack vector:** SPEC §6.6.5 explicitly states "no regex; no globs" for the 5-predicate grammar, but the content-group enumeration immediately above uses `*.X` glob notation.

**Evidence (Read SPEC.md:885, 888, §6.6.5 skip-list content groups):**

```
- Binaries: `*.exe`, `*.dll`, `*.so`, `*.dylib`, `*.pyc`, `*.pyo`, `*.class`, `*.o`, `*.a`
- Archives: `*.zip`, `*.tar`, `*.gz`, `*.bz2`, `*.xz`, `*.7z`, `*.rar`
```

**Evidence (Read SPEC.md:892, §6.6.5 grammar declaration):**

> **Skip-list 5-predicate grammar (literal-only; no regex; no globs):**

**Evidence (Read SPEC.md:897):**

> 2. `basename_suffix` — exact extension match including the dot — literal trailing-string on basename, NOT a glob (e.g. `.pyc`, `.exe`).

The basename_suffix examples are correctly given as `.pyc`, `.exe` (literal suffix form). But the immediately-above content groups use `*.pyc`, `*.exe` notation — which IS glob notation by convention.

**Reasoning:** A careful reader sees the glob-notation list, then the "no globs" rule, then the literal-suffix predicate. The mapping `*.exe` (content group) → `basename_suffix=.exe` (predicate) is implicit but unstated. A SPEC implementer copy-pasting the content groups into binary const literals would write `*.exe` and break the predicate semantics.

**Severity:** low — confusing but not load-bearing. A binary-const implementor following the predicate grammar will translate correctly; a naive reader gets a brief contradictory impression.

**Suggested fix:** in §6.6.5 content groups, either (a) change `*.exe` to `.exe` to match the basename_suffix literal form, OR (b) add a one-line reconciliation note before the content groups: "Content-group notation `*.X` is informal shorthand for the `basename_suffix` predicate value `.X` (no actual glob matching)."

**Status:** still standing as a low-severity polish item.

### Suspected-but-defensible findings

#### Suspected 4.1 — §6.3 wait-for-deps deadlock potential on external/stdlib deps

**Attack vector:** §6.3 ORDER invariant requires every dep-set member reach `enriched`. External / stdlib deps may never be ingested (stub-node status). Without explicit auto-enrichment for stubs, parent enrichment would deadlock.

**Evidence (Read SPEC.md:819, §6.3 ORDER invariant):**

> parent enrichment MUST NOT begin until ALL members of a node's dep-set (defined per the refined-hybrid dep-tracking model at §6.7 — denormalized scalar lists `deps_internal / deps_stdlib / deps_external` plus typed `[uid] @reverse` edges) have reached status `enriched`.

**Evidence (Read SPEC.md:1010, §6.7 stub-node retention):**

> Stub nodes may stand in for not-yet-ingested targets. Future ingest of the target source promotes stub to full node; edge retains validity.

**Reasoning:** the invariant says "ALL members" — including `deps_stdlib` and `deps_external` which may be stubs. No SPEC text states "stub nodes default to `status=enriched` for ORDER-eligibility purposes" or "external/stdlib dep-set members are treated as enriched at dispatch-eligibility time." A reader could conclude this is a deadlock condition.

**Defensibility:** the actual ORDER semantics are fully owned by 5.7's §1.1.17 expansion (per SKETCH §11.4); 5.3 explicitly only lands the stub invariant. The "treat external/stub members as enriched" detail belongs to 5.7's scheduler logic. Not a 5.3 spec gap; a 5.7 obligation.

**Status:** suspected — could not construct concrete grounded CE without crossing into 5.7's scope; tools tried: Read of §6.3, §6.7, §1.1.17 stub. Mark as Unknown routed to dev for 5.7 attention.

### Informational findings (not CEs)

#### Finding 5.1 — §1.1.14 + §1.1.15 numeric gap

§1.1 list jumps §1.1.13 → §1.1.16 → §1.1.17. §1.1.14 + §1.1.15 are absent without an in-SPEC "reserved" marker. PLAN A32 + SKETCH note these are reserved per OWNERSHIP_CONTRACT §2 for 5.4/5.5 — but SPEC itself doesn't flag the gap. A cold reader sees an unexplained numeric jump. Not a 5.3 issue (5.3 didn't create the gap; the gap existed in HEAD~1); just noted. No action.

#### Finding 5.2 — §1.1.17 stub cross-refs §6.3 for dep-set definition, but §6.3 cross-refs §6.7 for the actual definition

Cross-ref chain: §1.1.17 → §6.3 → §6.7. One level of indirection. Defensible because §6.3 IS where the ORDER invariant is stated (and uses dep-set from §6.7 as substrate). Reading the cross-refs in either direction lands the reader on the right substrate. Mild but not a violation.

---

## Counterexamples (Round 2)

### CE 2.2-R2 — Type-namespace inconsistency between §6.2 tier-1 doc catalog (unprefixed) and §4.2.1 type-family namespace (prefixed)

**Severity:** medium. Load-bearing semantic gap missed by the R1 fix-pass scope (which only swept §4.2.1↔§1.2.4.5 pair). The §6.2 (pre-existing) ↔ §4.2.1 (new in 5.3) pair was unswept.

**Verbatim evidence:**
- SPEC.md:756 (§6.2 tier-1 doc): `| Structural | \`Document\`, \`Section\`, \`Heading\`, \`Paragraph\` (content-heavy) |`
- SPEC.md:410 (§4.2.1): `- **\`doc.Section\`** — heading-anchored container.`
- SPEC.md:43 (§1.2.4.5): `LLM summary on \`kind=doc.Section\` ONLY`

**Suggested fix:** orchestrator-direct one-paragraph reconciliation in §4.2.1 OR defer the §6.2↔§4.2.1 namespace reconciliation to REFINEMENTS.md for a future adapter drop, but record the gap explicitly so it doesn't propagate silently.

### CE 3.1-R2 — §6.6.5 glob-notation in content groups contradicts "no globs" rule

**Severity:** low. Polish / clarity gap; not load-bearing for correctness (binary-const implementor will follow predicate grammar, not content-group notation).

**Verbatim evidence:**
- SPEC.md:885: `Binaries: \`*.exe\`, \`*.dll\`, \`*.so\`, \`*.dylib\`, \`*.pyc\`, \`*.pyo\`, \`*.class\`, \`*.o\`, \`*.a\``
- SPEC.md:892: `**Skip-list 5-predicate grammar (literal-only; no regex; no globs):**`

**Suggested fix:** one-line reconciliation note in §6.6.5 OR substitute `.exe` for `*.exe` in content-group lines.

---

## Summary

**Verdict:** fail (1 medium CE + 1 low CE confirmed; R1's 3 CEs all mitigated; 1 suspected routed to 5.7).

**Confirmed counterexamples (R2):**
- **CE 2.2-R2 (medium)** — §6.2 unprefixed tier-1 doc kinds vs §4.2.1 prefixed namespace inconsistency. R1 fix-pass swept §4.2.1↔§1.2.4.5 but missed the §6.2 pair. Resolution: either reconciliation paragraph in §4.2.1, OR defer to REFINEMENTS.md with explicit gap-note.
- **CE 3.1-R2 (low)** — §6.6.5 content-group glob notation (`*.exe`) inside a section that explicitly bans globs. Polish gap.

**Mitigated R1 CEs (confirmed resolved by fix-pass):**
- CE 2.1 (§1.1.17 placement): order is §1.1.13 → §1.1.16 → §1.1.17. ✓
- CE 2.3 (`[FUTURE §1.1.17]` partition): §6.3 concrete; §4.11/§4.14/§6.7 bracket. ✓
- A33 (sub-drop tokens): zero occurrences in additions. ✓

**Suspected (routed):** §6.3 wait-for-deps deadlock on external/stdlib stub members — 5.7-scope expansion obligation, not 5.3 gap.

**Routing recommendation:** orch to dispatch a build-R3 absorption OR orch-direct fix-pass for the 2 confirmed CEs. CE 2.2-R2 is the load-bearing one — needs a reconciliation paragraph in §4.2.1 (one Edit) OR explicit REFINEMENTS.md entry. CE 3.1-R2 is a polish single-line touch in §6.6.5. Suspected 4.1 routes to dev for 5.7 attention (not actionable in 5.3).

## Hylla Feedback

N/A — review touched non-Go files only (SPEC.md, SKETCH.md, PLAN.md, BUILDER_WORKLOG.md, prior BUILDER_QA_FALSIFICATION.md). Hylla MCP is Go-only; no Hylla queries were run.
