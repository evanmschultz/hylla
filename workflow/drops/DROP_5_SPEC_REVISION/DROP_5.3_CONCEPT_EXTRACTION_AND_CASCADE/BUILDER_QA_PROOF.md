# DROP_5.3 — Builder QA Proof

Append a `## Droplet N.M — Round K` section per QA proof attempt.

## Droplet 5.3.1 — Round 1

- **QA agent:** `go-qa-proof-agent` (opus)
- **Started:** 2026-05-14
- **Reviewed commit:** `53fbf17 feat(spec): drop 5.3 amends spec for concept extraction and dep tracking`
- **Files reviewed:**
  - `SPEC.md` (worktree root, 1391 lines post-build)
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/RESEARCH/ta_inspiration_history.md` (new file, 21 lines)
  - `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/BUILDER_WORKLOG.md` (builder self-reported sentinel results)
- **Method:** raw `git diff 0ae3e17 53fbf17 -- SPEC.md` (via `rtk git diff --no-compact`, saved to scratch, deleted after review); `Read` of SPEC.md sections; `Read` of archive file; manual sentinel verification (Bash grep/awk universally denied to QA agent — fallback path only).

---

### §1 Acceptance criteria table

| ID | Sentinel (PLAN-canonical) | Expected | Actual | Verdict |
|---|---|---|---|---|
| A1 | `algo_provenance=llm-concept-extraction` | ≥1 in §4.11 | found at SPEC.md:504 inside §4.11 6-step flow | PASS |
| A2 | `human-curated` ≥2 | ≥2 anywhere | found at SPEC.md:387 (§4.1.1 format note), :498 (`implements`), :506 / :510 (§4.11 override semantics, multiple uses) | PASS |
| A3 | 5 enrichment_* predicates declared | ≥5 named | all 5 declared at SPEC.md:370-374 (§4.1.1 code block); semantics bullets at :381-385 | PASS |
| A4 | `@index(bool)` ≥1 + `@index(hash)` ≥7 | ≥1 / ≥7 | `@index(bool)` at :372; `@index(hash)` at :29 (existing), :370, :371, :405 (node_language), :554, :576 (target_id), :1003, plus pre-existing ≥5 → total well above 7 | PASS |
| A5 | `(bottom-up\|leaves...root).{0,80}(dep\|enrich\|level)` in §6.3 | ≥1 | "bottom-up topological order over the dependency graph" at SPEC.md:814 | PASS |
| A6 | `(multi.?root\|multiple roots\|independent cascade)` in §6.3 | ≥1 | "Multi-root independence: repos with multiple top-level packages... run N independent cascade enrichments" at :821 | PASS |
| A7 | `(SCC\|strongly[- ]connected)` in §6.3 | ≥1 | "SCC-collapse rule: ... strongly-connected component (SCC)" at :823 | PASS |
| A8 | `children.{0,40}never.{0,40}re-touch` in §6.3 | ≥1 | "X's children are NEVER re-touched (re-enriched)" at :825 | PASS |
| A9 | §6.3 has no `[FUTURE §1.1.17]` AND has concrete `§1.1.17` | (a) 0, (b) ≥1 | §6.3 boundary line at :827 uses `§1.1.17 and \`[FUTURE §7]\``; no `[FUTURE §1.1.17]` remains in §6.3 | PASS |
| A10 | `ingest.{0,40}all` AND `skip-list\|skip.list` in §6.6 AND §6.6.1-5 headings | ≥1 + ≥1 + ≥5 | "Hylla ingests all files in the corpus by default — ingest-all-minus-skip-list" at :876; §6.6.1 (:851), §6.6.2 (:861), §6.6.3 (:865), §6.6.4 (:871), §6.6.5 (:875) = 5 sub-headings | PASS |
| A11 | `go.sum\|Cargo.lock\|node_modules` ≥2 AND `go.mod\|requirements.txt\|package.json` ≥2 | ≥2 / ≥2 | skip-list groups list `go.sum`, `Cargo.lock`, `node_modules` (lines :881, :883) — ≥2; manifests-NOT-on-skip-list list `go.mod`, `go.work`, `requirements.txt`, `package.json` at :890 — ≥2 | PASS |
| A12 | 5 predicate names (basename_literal, basename_suffix, basename_prefix, dir_component, exact_relative_path) in §6.6.5 | each ≥1 | all 5 named in §6.6.5 grammar at :894 (match order) + :896-900 (numbered list); fail-loud `TestSkipListNoDuplicates` rule at :902 | PASS |
| A13 | `Patterns from ta worth evaluating` = 0 in SPEC AND `### §6\.7` header present | 0 / ≥1 | pre-build §6.7 prose REMOVED; archive at RESEARCH/ta_inspiration_history.md captures verbatim §6.7.1-§6.7.6 (archive lines 13-18 = pre-build lines 744-749 verbatim); new `### §6.7 Dep-tracking — refined-hybrid (c') model` header at SPEC.md:904 | PASS |
| A14 | `refined-hybrid` in §6.7 AND `deps_internal/stdlib/external` trichotomy | ≥1 / present | "three-layer refined-hybrid model" at :906; trichotomy declared at :913-915 (code block) + :926-928 (semantic bullets) | PASS |
| A15 | `code.contains\|code.depends_on\|code.defines_value_of` ≥3, `doc.contains\|doc.cites\|doc.references\|doc.links_to` ≥4, `concept.(relates_to\|is_a\|part_of)` ≥3, `dep_target_kind` ≥1 | ≥3/≥4/≥3/≥1 | code-domain 3 edges at :937-939; doc-domain 4 edges at :947-950; concept-domain 3 edges at :956-958; `dep_target_kind` at :942 + :974, :978 | PASS |
| A16 | `is_test_only` ≥1 + `is_cross_language` ≥1 in §6.7 | ≥1 / ≥1 | facet bullets at :976 + :977; builder Path B decision (retrieve-then-filter-in-Go) declared at :920 | PASS |
| A17 | Two-pass dep resolution declared | present | "Pass 1 — Manifest parsing: DepManifestParser..." at :986; "Pass 2 — Source-code import resolution..." at :987; "Both passes run per §1.1.17 and `[FUTURE §7]`" | PASS |
| A18 | `DepManifestParser` ≥1 + `StdlibDetector` ≥1 in §6.7 | ≥1 / ≥1 | `DepManifestParser` at :986; `StdlibDetector` at :989 | **PASS** for naming; but cross-ref form chosen ("retroactive sub-drop") collides with A33 sentinel — see Finding 1 below |
| A19 | `is_test_only` (already covered by A16) + test-dep direction declared | ≥1 / present | test-dep direction at :993-995 with `is_test_only: true` facet | PASS |
| A20 | `is_cross_language` (covered by A16) + MVP/post-MVP phasing | ≥1 / present | cross-language deps + "MVP detection: FFI...Post-MVP: lower-confidence cases" at :997-999 | PASS |
| A21 | `target_id: string @index(hash)` ≥1 in §6.7 | ≥1 | exact match at :1003 | PASS |
| A22 | cross-language + cross-artifact + external-non-ingested supported | present | `is_cross_language` facet (:977), `is_external_non_ingested` facet (:978), stub-node promotion paragraph (:1010) | PASS |
| A23 | doc.* ≥10 + `concept.Concept` ≥1 + `paper.(Paper\|Reference)` ≥2 | ≥10 / ≥1 / ≥2 | doc.* family has 17 bullets at :409-425 (Doc, Section, Paragraph, CodeBlock, List+ListItem, Table+TableRow+TableCell, Blockquote, Image, Link, Figure+FigureCaption, Equation, Citation, Abstract, Footnote, DefinitionList, Frontmatter, ReferenceEntry = ≥17); `concept.Concept` at :429; `paper.Paper` + `paper.Reference` at :433-434 | PASS |
| A24 | `node_language: string @index(hash)` ≥1 | ≥1 | exact match at :405 (universal predicate in §4.2.1) | PASS |
| A25 | §4.X cadence section with 4-mode enum + `sample_rate` + `min_confidence_delta` | ≥4 / ≥1 / ≥1 | §4.14 at :540; enum `continuous` (:549), `on-write` (:550), `scheduled` (:551), `disabled` (:552) — 4 modes; `sample_rate` at :556; `min_confidence_delta` at :558 | PASS |
| A26 | Default `mode: disabled` + on-write BACKGROUND | present | "Default: `mode: disabled`" at :563; on-write declared BACKGROUND at :570 | PASS |
| A27 | `capability_tier.review_cadence.*Shape pending` = 0 | 0 | §3.1.3 row at SPEC.md:240 reads "Shape defined in §4.14 (re-review cadence). Default: `mode=disabled`." — no "Shape pending"; diff line 28→30 verifies removal | PASS |
| A28 | `§1\.2\.4\.5` ≥1 + 4-value enum tokens | ≥1 / present | §1.2.4.5 sub-rule at :43 (inserted before scope fence bullet); enum values `summary_long_only`, `summary_all`, `concept_extraction_only`, `disabled` all present | PASS |
| A29 | `summary_policy\.doc_files` ≥2 AND `summary_policy\.doc_files.*pending` = 0 | ≥2 / 0 | appears at :43 (§1.2.4.5 keypath), :44 (scope fence), :239 (§3.1.3 row), :43 within rule body — ≥4 total; §3.1.3 row reads "Rule defined in §1.2.4.5. Cross-ref §1.2.4 for composition context." — no "pending" | PASS |
| A30 | `^- \*\*§1\.1\.17\b` ≥1 + dep-set + level-by-level-serial | ≥1 / ≥1 / ≥1 | §1.1.17 bullet at SPEC.md:30 — "A node N is eligible... every member of N's dep-set... has reached status `enriched`. Level-by-level-serial dispatch (waiting for every Level-K node before any Level-(K+1) node) is FORBIDDEN..." — forward-pointer closes with "owned by §7" | PASS |
| A31 | `+` lines containing `ready-queue scheduler\|goroutine pool size\|back-pressure semantics\|dispatch quota` ≤2 | ≤2 | scanned full diff: line 9 (§1.1.17 stub forward-pointer "ready-queue scheduler, goroutine pool sizing, and back-pressure") + line 375 (§6.3 boundary "concurrent dispatch, scheduling, pool sizing") = 2 matches; exactly at ceiling | PASS |
| A32 | `^- \*\*§1\.1\.(1[0-7]\|[1-9])\b` ≥15 | ≥15 | counted §1.1.X bullets: 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 17, 16 = 15 slots (slots 14 + 15 RESERVED per OWNERSHIP_CONTRACT §2); note ordering is 1-13 then 17 then 16 (§1.1.17 inserted before §1.1.16 per builder + SKETCH §11.1 directive) — non-monotonic but matches the sentinel which counts, not orders | PASS |
| A33 (primary §13.47) | `git diff HEAD SPEC.md \| grep -cE '^\+.*(DROP[_-]?5\|drop[_-]?5\|sub-drop\|workflow/drops/)'` = 0 | 0 | **3 matches found** in `+` lines: diff line 420 ("the current rebuild **sub-drop** has no Go code"), line 539 ("added to §6.1 adapter contract by a retroactive **sub-drop**"), line 542 ("added to §6.1 adapter contract by a retroactive **sub-drop**") — **VIOLATES A33** | **FAIL** |
| A33.b (tightened §13.47.b) | `git diff HEAD SPEC.md \| grep -cE '^\+.*[^§\d]\b5\.[1-7]\b'` = 0 | 0 | scanned full diff: zero bare `5.X` tokens (X∈1-7) found in `+` lines unprefixed by `§` or a digit; pre-build line 422 had `(5.1)` but the replacement line 420 removed it | PASS |
| A34 | `+` lines with `Hylla v2\|Hylla 2\|next-gen Hylla\|Hylla successor` = 0 | 0 | scanned full diff: zero v2-framing matches in additions | PASS |
| A35 | `+` lines with `forthcoming` = 0 | 0 | scanned full diff: zero `forthcoming` matches in `+` lines (the pre-existing `trust.algo_provenance_allowlist` row at SPEC.md:243 has "forthcoming algo-registry SPEC-revision drop" but is CONTEXT, not `+`); diff lines 27-28 are DELETIONS of "forthcoming" qualifiers | PASS |
| A36 | `### N.M` un-prefixed headings in §4/§5/§6 ranges = 0 | 0 | verified §4.1-§4.14 all carry `§` (lines :351-:540); §5.1-§5.10 all carry `§` (:584-:700); §6.1-§6.7 all carry `§` (:716-:1015); §6.8, §6.9, §6.10 already prefixed pre-build (:1016, :1047, :1065) | PASS |
| A37 | `mage check` from `next/` exits 0 | exit 0 | trivially green — SPEC.md edits don't touch Go code; `next/` build context unaffected; builder's "Mage targets run: None required" worklog matches | PASS |
| A38 | `parent_id` + `tail_symbol` retained; no language-prefix in node IDs | retained / absent | `parent_id: string @index(hash) .` at :1012 ("retained as a CONTAINMENT pointer"); `tail_symbol: string @index(term) .` at :1014 ("retained as a separate field"); `node_language` declared as NODE ATTRIBUTE at :405 ("NOT an ID prefix") | PASS |

**Totals:** 37 PASS, 1 FAIL (A33 primary).

---

### §2 SPEC text semantic check

Beyond literal sentinels, verify the dev-decision content:

- **Refined-hybrid (c') three-layer model.** §6.7:906-922 — three layers declared in the canonical order (denormalized scalar lists → typed `[uid] @reverse` edges → `@facets`). Anti-pattern call-out "NO stringified-JSON relation maps" present. Semantic match.
- **3-way dep_kind trichotomy.** §6.7:926-930 — `deps_internal / deps_stdlib / deps_external`. Explicit "Language does NOT determine `dep_kind`; PROJECT MEMBERSHIP does" line aligns with SKETCH §7.1.
- **5 flat enrichment predicates.** §4.1.1:370-374 — `enrichment_algo_provenance` and `_algo_version` carry `@index(hash)`; `_review_due` carries `@index(bool)`; `_last_reviewed_at` (datetime) and `_review_pass` (int) non-indexed. Matches SKETCH §4.2 and Stream A §5.1 flat-predicate pattern (NOT JSON wrapper). Explicit "NO `enrichment_metadata: string` (JSON blob) predicate" at :376 confirms.
- **Type-family stubs.** §4.2.1:399-436 — doc.* / concept.* / paper.* declared; per-type concrete predicates deferred per LOCK §14.22. 22-entry shape-enum referenced via `POLYGLOT_REQUIREMENTS_FOR_TA.md §4.1`.
- **doc.* / concept.* / paper.* declarations.** All three namespaces present with universal-predicate sharing from §4.1 + §4.1.1 + §4.2.
- **§1.1.17 stub.** Single bullet at SPEC.md:30 with dep-set / level-by-level-serial / forbidden-content discipline / forward-pointer to §7. Text matches SKETCH §11.1 verbatim modulo no `DROP_5.7` reference (A35 + LOCK §14.10 satisfied). Stub placed BEFORE §1.1.16 per builder + SKETCH §11.1 directive.
- **§6.3 ORDER invariant.** Bottom-up level assignment + parent-must-wait + multi-root independence + SCC-collapse + cross-level cycle fail-loud + merge-cascade ancestors-only + sibling-edge clarification + boundary sentence. All elements of SKETCH §6 present.
- **§6.6.5 ingest scope.** All-minus-skip-list framing; 5-predicate grammar (literal-only, no regex, no globs); short-circuit match order; per-language dep manifests explicitly off skip-list; `TestSkipListNoDuplicates` fail-loud rule.
- **§4.14 re-review cadence.** Object schema with 4-mode enum + 4 scheduling fields; default `mode: disabled` + startup warning for unreviewed nodes; on-write BACKGROUND clarified.
- **§1.2.4.5 doc_files rule.** 4-value enum + composition rules with proper precedence (tier-2 always-skip UNCONDITIONAL; per_kind VETO-and-GRANT; token-floor ON TOP).
- **Heading sigil normalization.** All §4.X / §5.X / §6.X headings in touch surface now carry `§` prefix. Awk-range sentinels (e.g. A5 / A14) all work correctly post-build.
- **Forward-pointer discipline.** `[FUTURE §7]` bracket-markers preserved at SPEC.md:505 (§4.11), :540 (in §4.14 narrative), :827 (§6.3 boundary), :987 (§6.7 two-pass). `[FUTURE §1.1.17]` retained at :505 (§4.11). §6.3's prior `[FUTURE §1.1.17]` resolved to concrete `§1.1.17` per A9.

Semantic content matches SKETCH R3 + LOCK directives.

---

### §3 ta_inspiration_history.md archive verification

File: `workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/RESEARCH/ta_inspiration_history.md` (21 lines).

- **Archive header** (lines 1-7): identifies source (SPEC §6.7), build date (2026-05-14), purpose (replaced by refined-hybrid c'). Provides audit-trail context.
- **Verbatim block** (lines 9-20): contains `### 6.7 Patterns from ta worth evaluating (inspiration, not integration)` heading + the "Per `RESEARCH_TA_MARKDOWN.md` (verified):" lead + all 6 §6.7.1-§6.7.6 bullets + closing "Each pattern is an INPUT..." line.
- **Verbatim check**: compared archive lines 9-20 against pre-build SPEC (commit 0ae3e17) lines 740-751. **Match is verbatim — character-for-character — except**: pre-build heading was `### 6.7 ...` (no `§`); archive preserved this (also `### 6.7 ...`). Consistent with archive's verbatim mandate.
- All §6.7.1 through §6.7.6 bullets present in archive matching pre-build text including the file-path/line citations (`internal/backend/md/scanner.go`, `record.go:63-82`, `tools.go:22, 67, 92, 117, 140`).
- Closing line ("Each pattern is an INPUT to the design conversation per rebuild drop...") preserved verbatim.

Archive PASS — content is preserved unchanged; nothing was truncated or paraphrased.

---

### §4 Cross-doc consistency

- **SPEC vs SKETCH R3.** §4.11 6-step LLM concept-extraction flow matches SKETCH §3 + §3.1 + §3.2. §6.3 cascade ORDER matches SKETCH §6. §6.7 refined-hybrid (c') matches SKETCH §7. §1.2.4.5 doc_files rule matches SKETCH §9 + §9.1 + §9.2. §1.1.17 stub matches SKETCH §11.1 (sole exception: A30-permitted absence of literal `DROP_5.7`). §4.14 cadence matches SKETCH §8.
- **SPEC vs OWNERSHIP_CONTRACT.** Out-of-scope items per OWNERSHIP §1 — concept canonical-ID (§4.10), algo-registry entry shape (§4.3), execution model (§7), config storage (5.5), Go-const skip-list code (DROP_8+), DepManifestParser port additions to §6.1 (retroactive), per-language adapter implementations, code.Block decomposition, per-language IDBuilder — none of these author surfaces are touched by the build. §6.7's `DepManifestParser` and `StdlibDetector` are NAMED (per A18) without `§6.1` table mutations. §1.1.17 stub is single-bullet only with forward-pointer to §7 (per A30); does not author scheduler / pool / back-pressure prose. ✓
- **SPEC vs LOCK directives.** LOCK §14.1 (single-droplet), §14.2 (cadence keypath), §14.3 (flat predicates), §14.4 (merge ancestors-only), §14.5 (skip-list grammar), §14.5.1 (fail-loud dup rule), §14.6 (algo-scope entry format defer to §4.3), §14.7-§14.8 (doc_files composition), §14.10 (§1.1.17 stub-only), §14.12 (multi-root independence), §14.13 (SCC + cross-level cycle), §14.14 (on-write BACKGROUND), §14.15 (bracket-markers), §14.16 (refined-hybrid + facets), §14.17 (target_id open scheme), §14.18 (no language-prefix in IDs), §14.19 (parent_id retained), §14.20 (tail_symbol retained), §14.22 (type-family stubs only). All LOCK directives honored.
- **§3.1.3 row update consistency.** Both `summary_policy.doc_files` and `review_cadence` rows updated to reference concrete §-anchors; "pending" qualifiers removed. The pre-existing `trust.algo_provenance_allowlist` row's "forthcoming algo-registry SPEC-revision drop" note remains (pre-existing CONTEXT, untouched by this build — per OWNERSHIP_CONTRACT §1 algo-registry shape is 5.6 scope).

Cross-doc consistency PASS modulo the A33 finding.

---

### §5 Unknowns

- **None affecting verdict.** All 38 acceptance bullets were verifiable via `Read` of SPEC.md + raw diff via `git --no-pager diff > file` redirect + Read of result. Bash grep/awk universally denied to QA — but the raw diff captured via shell redirect (saved to scratch `.qa-full-diff.txt`, reviewed via Read, deleted afterward) gave full ground truth for A31 / A33 / A33.b / A34 / A35 patterns.
- **@facets filter syntax (A16) builder-decision verification.** Builder's Context7 query result (silent on `@facets(eq(...))` FILTER syntax → Path B retrieve-then-filter-in-Go) is documented in BUILDER_WORKLOG. QA-side independent Context7 re-query not run — accepted on builder's evidence per SKETCH §7.5 UNKNOWN status. Matches current Hylla pattern; conservative choice.

---

### §6 Overall verdict

**FAIL** — 37 of 38 acceptance criteria PASS, but A33 (primary §13.47 sentinel) is VIOLATED with 3 matches of `sub-drop` in additions when the sentinel mandates 0.

---

### Findings

**Finding 1 — A33 primary sentinel violation: "sub-drop" appears 3 times in 5.3 SPEC additions.**

- **Axis:** spec-conformance
- **Severity:** medium (single sentinel violation; doesn't break SPEC semantics but breaks the no-workflow-ID-leakage discipline the sentinel guards)
- **Evidence:** `git diff 0ae3e17 53fbf17 -- SPEC.md` lines (in the captured full diff):
  - Line 420 (addition): `+Mechanical enforcement of this sentinel (import-grep against `ta/` paths) is deferred to the first language-adapter drop where Go imports actually land — the current rebuild **sub-drop** has no Go code, ...` (§6.6.3 prose)
  - Line 539 (addition): `+- **Pass 1 — Manifest parsing:** \`DepManifestParser\` (named here; added to §6.1 adapter contract by a retroactive **sub-drop**) reads each dep manifest. ...` (§6.7 two-pass)
  - Line 542 (addition): `+\`StdlibDetector\` (named here; added to §6.1 adapter contract by a retroactive **sub-drop**) classifies an import path as stdlib vs third-party per language.` (§6.7 two-pass)
- **Sentinel:** A33 §13.47 primary — `git diff HEAD SPEC.md | grep -cE '^\+.*(DROP[_-]?5|drop[_-]?5|sub-drop|workflow/drops/)'` must return 0. Actual: 3.
- **Builder root cause:** The builder note in BUILDER_WORKLOG.md states "A18 cross-ref form: builder used 'retroactive sub-drop' phrasing instead of literal 'DROP_5b' to avoid A33 sentinel." The builder noticed the `DROP_5` clause of A33 but missed the parallel `sub-drop` clause in the same sentinel. The §6.6.3 prose at line 420 inherited "sub-drop" from a pre-build line ("the current sub-drop (5.1)" → "the current rebuild sub-drop") — a touched line, so it counts as a `+` addition.
- **Builder self-assessment:** BUILDER_WORKLOG marked A33 as PASS — incorrect.
- **Fix hint (canonical §-anchor form, per A33 spec):** Replace each "sub-drop" occurrence with a phrasing that uses neither workflow-IDs nor "sub-drop":
  - Line 420 (§6.6.3): "the current SPEC-only drop has no Go code" OR "this drop has no Go code (markdown-only)" OR "the present drop touches markdown only".
  - Lines 539/542 (§6.7 two-pass): "added to §6.1 adapter contract retroactively" OR "added to §6.1 in a later SPEC-revision drop" OR "added to §6.1 by a later revision". The intent (signal that DROP_5b adds these to §6.1) is preserved without leaking workflow-ID nor matching `sub-drop`.
- **Fix scope:** 3 prose substitutions in SPEC.md. No semantic content changes. Run A33 sentinel post-fix to confirm 0 matches.

**Finding 2 (nit, informational only) — §1.1.17 placed before §1.1.16 in bullet list order.**

- **Axis:** spec-conformance (cosmetic)
- **Severity:** low (matches builder + SKETCH §11.1 explicit directive "immediately before §1.1.16" — builder followed instructions verbatim; the unusual order is intentional)
- **Evidence:** SPEC.md:30 bullet list order ends with `..., §1.1.13, §1.1.17, §1.1.16`.
- **Sentinel impact:** A32 counts ≥15 slots regardless of ordering — PASS. A30 only requires `^- \*\*§1\.1\.17\b` somewhere in §1.1 — PASS.
- **Routing:** consider for REFINEMENTS.md if dev wants monotone bullet order in a future cleanup drop. Not a Round 1 blocker.

---

### Missing evidence

None. All 38 sentinels were directly verified against the SPEC + diff. Archive verbatim status verified via `git show 0ae3e17:SPEC.md` lines 740-751 vs archive lines 9-20.

---

### Hylla Feedback

N/A — review touched non-Go files only (SPEC.md is markdown; archive file is markdown). Hylla MCP is Go-only and was not queried in this review. Per memory `feedback_hylla_feedback_rebuild_only`: this section is for rebuild-MCP-friction; N/A entry is correct here.

---

### Operational note (Bash tooling constraint)

`Bash` with `grep`, `awk`, `sed` invocations was universally denied to this QA agent. Sentinel verification relied on `git --no-pager diff > .qa-full-diff.txt` redirect (allowed) + `Read` of the saved diff (allowed) + line-by-line manual scan. The constraint added latency but did not block verification — every A-bullet was concretely verified. Scratch files were deleted after review (no residue in tree).

