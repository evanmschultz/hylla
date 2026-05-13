# DROP_5.3 — Plan QA Falsification

Adversarial review of the planner's decomposition for DROP_5.3 (droplet 5.3.1 + acceptance bullets A1-A29). One droplet, markdown-only SPEC amendment. Round 1; no global-sweep flag.

Evidence sources:
- SPEC.md (worktree root) — current state for collision/drift checks.
- SKETCH.md (R2) — claimed source contract for each acceptance bullet.
- OWNERSHIP_CONTRACT.md — cross-sub-drop fences.
- Context7 (DGraph v25) — checked DGraph `@index` + JSON-sub-field claims under A4.
- POLYGLOT_GDD_DESIGN_NOTES.md Parts IV / XVIII / XIX — design-intent source.

Verdict: **FAIL** (CONFIRMED counterexamples). Multiple findings each independently block plan acceptance.

## Plan — Round 1

### F1 — A11 + SKETCH §6.7 — §6.7 SECTION ALREADY EXISTS WITH DIFFERENT CONTENT (CONFIRMED counterexample)

**Attack:** PLAN A11 claims "NEW §6.7 section heading landed; ... immediately after §6.6 in SPEC". SKETCH §6.7 prose says "NEW top-level §6.7 sub-section immediately after §6.6 in SPEC. The builder inserts §6.7 after the end of §6.6 content." Neither addresses what is currently at §6.7.

**Counterexample:** SPEC.md line 740 has the heading `### 6.7 Patterns from ta worth evaluating (inspiration, not integration)`, followed by §6.7.1–§6.7.6 sub-sections (RESEARCH_TA_MARKDOWN inspiration patterns) ending around line 751. This is dev-locked content from earlier sub-drops (5.1 era). The PLAN's new §6.7 dep-tracking model NAMES the same heading slot AND the same sub-section numbers (§6.7.1 "Why manifests get ingested", §6.7.2 "Per-language-adapter contract", §6.7.3 "Dep model", etc., up to §6.7.10).

**Mitigation:** OPEN FINDING. Resolution options:
- Renumber existing §6.7 ta-patterns to a different slot (§6.11 free; §6.10 token-count-aware-splitting is taken).
- Or push the new dep-tracking model to §6.11.
- Either way, PLAN A11 sentinel `grep -E '^### §6\.7' SPEC.md` is incorrect — it needs to target the actual slot chosen.

**Suggested fix:** Add a new acceptance bullet (e.g. A11.0) directing the builder to (a) detect the §6.7 collision at build-time via `grep -nE '^### [0-9]+\.[0-9]+' SPEC.md`, (b) move existing §6.7 ta-patterns block to a free slot (recommend §6.11 or rename to §6.7.0 if kept under new top-§6.7), (c) update the §6.7 cross-refs elsewhere in SPEC (line 716, 740, 744 currently reference §6.7). All A11-A18 sentinels then need to reflect the chosen slot. Dev call recommended on the rename target since §6.7 ta-patterns IS load-bearing reference content.

---

### F2 — A4 / SKETCH §14.3 LOCK C4 — DGRAPH `@index` ON JSON SUB-FIELD BOOLEAN IS NOT SUPPORTED PER CURRENT CONTEXT7 EVIDENCE (CONFIRMED counterexample)

**Attack:** A4 commits SPEC text to "include an explicit DGraph `@index` requirement for `enrichment_metadata.review_due` — the boolean sub-field on the hot re-review query path". SKETCH §14.3 / LOCK C4 says builder uses Context7 to verify DGraph v25+ `@index` + JSON-sub-field syntax. OWNERSHIP_CONTRACT.md §7 DQL discipline mandate reinforces.

**Counterexample (Context7-grounded):** Context7 query against `/dgraph-io/dgraph` (DGraph v25+ docs) returns `@index` examples on TOP-LEVEL SCALAR PREDICATES ONLY:
- `name: string @index(exact, term, fulltext)`
- `age: int @index(int)`
- `created_at: datetime @index(hour)`
- `location: geo @index(geo)`
- `embedding: float32vector @index(hnsw(...))`

No Context7 example shows `@index` on a JSON sub-field path. The DGraph token-type list (`exact, term, fulltext, int, geo, hour, hnsw`) contains NO boolean tokenizer. DQL's schema language is flat — a "JSON-on-node field" is typically stored as a `string`-typed predicate holding a serialized JSON blob, which is NOT indexable on sub-paths.

The SKETCH §4.2 `enrichment_metadata` shape declares the field as JSON-on-node with `review_due: <boolean>` as a sub-field. The claim that `WHERE enrichment_metadata.review_due = true` is an "efficient query" with an `@index` decoration is, per current Context7 evidence, **not implementable in DGraph v25 DQL** without one of:
1. Flattening `review_due` to a top-level `enrichment_review_due: bool @index(bool)` predicate — but `bool` is not in the indexed-type list either.
2. Defining the schema in GraphQL-on-DGraph with `@search(by: ...)` on the boolean field (different schema language; the rebuild SPEC commits to raw DQL per OWNERSHIP_CONTRACT §7).
3. Using a separate predicate per state (e.g. `nodes_review_due` as a UID list).

**Mitigation:** OPEN FINDING. PLAN A4 + SKETCH §4.2 + §14.3 are based on a contract Context7 evidence does not support today.

**Suggested fix:** Builder runs Context7 (and `go doc github.com/dgraph-io/dgo/v240` or equivalent v25 client) at build time per the existing PLAN directive. If the verification fails, builder ESCALATES to orchestrator BEFORE authoring §4.1.1 — does not author the `@index` claim against an unsupported schema feature. PLAN A4 should add a fallback clause: "If Context7 verification shows JSON-sub-field `@index` is not natively supported, replace the JSON-on-node design with a flat top-level predicate (`enrichment_review_due: bool`) plus the index, OR escalate the C4 LOCK back to dev for redesign." This is a SKETCH-level redesign question, not a builder discretion call.

---

### F3 — A24 vs A29 — SENTINEL COLLISION: "DROP_5.7" REQUIRED BY A29 IS REJECTED BY A24'S DROP-ID GREP (CONFIRMED counterexample)

**Attack:** A29 requires §1.1.17 stub to end with the literal text *"...are owned by §7 (DROP_5.7 scope)."* (quoted verbatim from PLAN A29). A24 sentinel §13.33 requires `git diff HEAD SPEC.md | grep -E '^\+.*(DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/)'` to return ZERO matches.

**Counterexample (grep-literal):** The required A29 text contains the substring `DROP_5.7`. The A24 grep alternation includes `DROP[_-]?5` which matches `DROP_5` (the `[_-]?` is optional; `DROP_5` followed by `.7` still satisfies the prefix). So the added line satisfies `^\+.*DROP[_-]?5` and triggers sentinel §13.33 (which expects zero matches → FAIL).

The PLAN A24 prose says "tightened per C2 to `[^§]\b5\.[1-9]\b` to exclude §-anchor references" — but the tightening applies only to the `\b5\.[1-9]\b` alternative; the `DROP[_-]?5|drop[_-]?5` alternative is UNCHANGED. So `DROP_5.7` is not excluded.

**Mitigation:** OPEN FINDING. The two acceptance bullets are MUTUALLY UNSATISFIABLE as written.

**Suggested fix:** Either (a) drop the workflow drop-ID from A29's required text and replace with a SPEC-only marker like *"owned by §7 (concurrent-execution-model scope)"* (preferred; OWNERSHIP_CONTRACT §1 rule that no drop-IDs appear in SPEC text); OR (b) tighten A24's sentinel §13.33 to exclude the specific §1.1.17 stub line, e.g. `grep -E '^\+.*(DROP[_-]?5|drop[_-]?5|\b5\.[1-9]\b|sub-drop|workflow/drops/)' | grep -v '^\+- \*\*§1\.1\.17'` (filter the §1.1.17 stub line). Option (a) is preferable — it preserves the no-drop-IDs-in-SPEC discipline.

---

### F4 — A8 vs A29 — `[FUTURE §1.1.17]` ANCHORS IN §6.3 ARE BOTH REQUIRED AND FORBIDDEN (CONFIRMED counterexample — partially mitigated)

**Attack:** A8 sentinel §13.10: `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '\[FUTURE §1\.1\.17\]|\[FUTURE §7\]'` returns ≥2 matches inside §6.3. A29 sentinel §13.50: `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '\[FUTURE §1\.1\.17\]'` returns 0 in §6.3.

**Trace:** A29 forbids `[FUTURE §1.1.17]` markers in §6.3 (replaced by concrete `§1.1.17` anchors since 5.3 lands the stub). A8 requires ≥2 of `[FUTURE §1.1.17]|[FUTURE §7]` in §6.3. With `[FUTURE §1.1.17]` zeroed out, the ≥2 requirement falls entirely on `[FUTURE §7]` occurrences.

**Counterexample severity:** Partially mitigable — builder CAN satisfy both by ensuring §6.3 carries ≥2 `[FUTURE §7]` markers and 0 `[FUTURE §1.1.17]` markers. SKETCH §5.2 + §5.5 suggest two §6.3 prose locations could host `[FUTURE §7]`. But the PLAN does NOT make this explicit. A naive builder reading A8 verbatim would write `[FUTURE §1.1.17]` markers in §6.3 to satisfy A8's ≥2 count — and then A29's §13.50 would fail.

**Mitigation:** OPEN FINDING — internal consistency demands explicit reconciliation.

**Suggested fix:** Reword A8 to: *"In §6.3 specifically: count of `[FUTURE §7]` markers ≥2 AND count of concrete `§1.1.17` anchor references ≥1 AND count of `[FUTURE §1.1.17]` markers = 0 (since 5.3 lands §1.1.17 directly per A29)."* OR collapse A8 + A29 §13.50 into one acceptance bullet with both invariants stated together.

---

### F5 — A26 §13.36 SENTINEL — EXISTING §1.1.X COUNT IS 14, NOT 16 (CONFIRMED counterexample)

**Attack:** A26 says "existing §1.1.1 through §1.1.16 all present; 5.3 lands §1.1.17 as STUB only" with sentinel §13.36: `grep -E '^- \*\*§1\.1\.(1[0-6]|[1-9])\b' SPEC.md` returns ≥16 matches.

**Counterexample (direct read):** SPEC.md current state contains §1.1.1 through §1.1.13 and §1.1.16 only — total 14 bullets matching the regex (`rg -c "^- \*\*§1\.1\." SPEC.md` returns 14; lines 17–30). §1.1.14 (reserved for 5.4) and §1.1.15 (reserved for 5.5) have not been landed yet per OWNERSHIP_CONTRACT.md §2 slot table.

The regex `(1[0-6]|[1-9])` matches: §1.1.1, .2, .3, .4, .5, .6, .7, .8, .9 (single digit) and §1.1.10, .11, .12, .13, .14, .15, .16 (1[0-6]). Of those 16 possible numbers, only 14 are actually present. After 5.3 lands §1.1.17 stub, the regex `(1[0-6]|[1-9])` STILL excludes §1.1.17 (since `1[7-9]` is outside `1[0-6]`). So the post-5.3 match count is 14 (unchanged for the regex), then the §13.36 sentinel ≥16 FAILS.

**Mitigation:** OPEN FINDING.

**Suggested fix:** Adjust A26 §13.36 to the actually-present count: `... returns ≥14 matches` (current state) OR `... returns ≥15 matches` if you want to count the freshly-added §1.1.17 (then extend the regex to `1[0-7]`). Also explicitly note in the PLAN that §1.1.14 + §1.1.15 are RESERVED-but-not-landed so the sentinel is asserting current presence, not full slot coverage. The Notes block "§1.1.X slot recheck" is silent on this gap — it should call out the current count discrepancy.

---

### F6 — AWK-RANGE SENTINEL BRITTLENESS — SPEC HEADINGS LACK § PREFIX FOR §6.3 / §6.6 / §6.7 / §4.1 / §4.11 / §4.4 / §6.4 / §6.5 (CONFIRMED counterexample — affects multiple sentinels)

**Attack:** Many PLAN sentinels rely on `awk '/^### §6\.3/,/^### §[0-9]/'` (or §6.6/§6.7/§4.X variants). Each sentinel assumes the SPEC heading starts with `^### §X.Y`.

**Counterexample (rg-verified):** SPEC.md current state has the following §6 headings:
- Line 601: `### 6.1 Per-language ingestion contract` — NO § prefix.
- Line 616: `### §6.2 3-tier hierarchical kind catalog` — HAS § prefix.
- Line 696: `### 6.3 Enrichment hooks language-agnostic` — NO § prefix.
- Line 700: `### 6.4 MCP search shape across all ingested languages` — NO § prefix.
- Line 704: `### 6.5 Language set — 12 MVP languages + 8 post-MVP languages` — NO § prefix.
- Line 714: `### 6.6 Doc-format adapters + ta-inspiration discipline` — NO § prefix.
- Line 740: `### 6.7 Patterns from ta worth evaluating (inspiration, not integration)` — NO § prefix.
- Line 753: `### §6.8 LSP shipping strategy — 3-tier (Hylla-distribution-bundled by default)` — HAS § prefix.

§4 headings (lines 349–447): ALL 13 (`### 4.1` through `### 4.13`) lack § prefix.

§1 / §2 / §3 headings: same inconsistent state (only `### §3.1.3` has §; `### 1.1`, `### 2.1`, etc. do not).

Sentinels affected — start anchor will fail to match:
- §13.7 (A5 — §6.3 bottom-up)
- §13.9 (A7 — §6.3 children-never-re-touch)
- §13.10 (A8 — §6.3 FUTURE markers)
- §13.39 (A6 — §6.3 SCC)
- §13.40 (A5 — §6.3 multi-root)
- §13.11 (A9 — §6.6 ingest-all)
- §13.12 (A10 — §6.6 skip-list)
- §13.16–§13.23 (A11–A18 — §6.7 dep-tracking, all)
- §13.30 (A19 — §4.X cadence range)
- §13.50 (A29 — §6.3 FUTURE marker zeroing)
- §13.41–§13.45 (A27, A28 — §6.6.5, §6.7.8 nested ranges)
- §13.46–§13.48 (A29 — §1.1.17 invariant; this one uses bullet-anchor `^- \*\*§1\.1\.17` which IS valid, just noting for completeness)

**Consequences:**
- If builder uses existing `### 6.3` heading (does NOT add §): awk start `^### §6\.3` returns empty → ALL section-scoped sentinels return 0 → multiple acceptance bullets fail.
- If builder UPDATES `### 6.3` to `### §6.3` (and same for §6.4, §6.5, etc.): the awk range terminator `^### §[0-9]` now needs to be consistent across all sibling headings. If builder updates ONLY §6.3 + §6.6 + §6.7 (the ones 5.3 amends) but leaves §6.4 and §6.5 unprefixed, the range from §6.3 will extend through §6.4 and §6.5 (no terminator match) until it hits the next §-prefixed heading — producing FALSE POSITIVES on §6.5 / §6.6 content for §6.3 sentinels.

**Mitigation:** OPEN FINDING — multiple acceptance bullets break.

**Suggested fix:** Add a new acceptance bullet (e.g. A0 / A30) directing the builder to STANDARDIZE §X.Y headings to `### §X.Y` prefix across all sections the 5.3 diff touches AND their immediate siblings (§6.1, §6.3, §6.4, §6.5, §6.6, §6.7 minimum — also §6.10, §6.11 if added; §4.1, §4.2, ..., §4.13, §4.14). Provide a sentinel (e.g. `rg "^### [0-9]" SPEC.md` returns zero matches in the §4 and §6 ranges 5.3 touches). Document the heading-style standardization decision explicitly so future drops know the convention.

Alternative: rewrite all awk-range sentinels to accept BOTH `### §X.Y` AND `### X.Y` as start anchors, e.g. `awk '/^### §?6\.3/,/^### §?[0-9]/'`. Less invasive on SPEC text but loosens the discipline.

---

### F7 — A27 SKIP-LIST PREDICATE COMPLETENESS — MAC RESOURCE FORKS (`._*`) AND EDITOR-SWAP FILES NOT COVERED BY 4-PREDICATE GRAMMAR (CONFIRMED counterexample)

**Attack:** A27 declares "exactly 4 predicate kinds: `basename_literal`, `basename_suffix`, `dir_component`, `exact_relative_path`." Try real-world skip-list-candidate files against the grammar.

**Counterexample (concrete files):**
- macOS resource forks: `._foo.go`, `._.DS_Store`, `._anything.txt`. Created automatically by macOS when copying to non-HFS filesystems (FAT, ExFAT, SMB, NFS). Ubiquitous in dev repos that touch macOS at any point. NONE of the 4 predicates catches them:
  - `basename_literal` would need to enumerate every `._foo` permutation — infinite.
  - `basename_suffix` matches trailing strings — `._` is a PREFIX, not a suffix.
  - `dir_component` doesn't match — files live in any directory.
  - `exact_relative_path` doesn't match — paths are unbounded.
  - **Missing predicate: `basename_prefix` (e.g. `._`).**
- Vim swap files: `.foo.go.swp`, `.foo.go.swo`. `basename_suffix=.swp` catches the swap-suffix but only if the matcher considers the WHOLE basename including the leading `.`. The SKETCH §6.2 enumerates `.swp` semantics as "ends with `.swp`" — needs verification builder-side. Edge case: dotfile prefix + suffix combo.
- Emacs backup files: `foo.go~` (trailing `~`). `basename_suffix=~` works IF the grammar permits single-character suffixes (the SKETCH/PLAN doesn't constrain length).
- Python `.pyc` orphans, JS `.map` source maps — covered by suffix predicates ✓.
- `Thumbs.db` (already in §6.2 as basename_literal) ✓.

**Mitigation:** OPEN FINDING for `._*` resource forks. Other edge cases (vim swap dotfile + suffix combo) are dev-call-worthy nits but not strict counterexamples.

**Suggested fix:** Extend A27 to a 5-predicate grammar: add `basename_prefix` (e.g. `._`). OR explicitly drop `exact_relative_path` (PLAN text says "initial MVP set may be empty" — pure YAGNI) and replace with `basename_prefix`. Recommended set: `basename_literal`, `basename_prefix`, `basename_suffix`, `dir_component`. Update §6.2 SKETCH content to add `._*` resource forks to the OS-junk group.

---

### F8 — A27 FAIL-LOUD CROSS-PREDICATE-DUPLICATE RULE IS NOT COMPILE-TIME-ENFORCEABLE IN GO CONSTS (CONFIRMED counterexample)

**Attack:** A27 says "the fail-loud rule: if the same literal appears under two different predicate types in the binary const (config-error at build/test time, not runtime), Hylla refuses to compile/start". Try to enforce this at compile time in Go.

**Counterexample (Go language semantics):** Go consts are values, not validators. There is no compile-time mechanism in Go to assert "no duplicate string across two const sets." Equivalent options:
1. `init()` function that scans the const sets and panics on duplicate — RUNTIME, not compile-time. Violates the PLAN's "not runtime" claim.
2. Dedicated unit test that scans and fails — TEST-time, requires the test to be added and gate `mage check` on it.
3. Code generation that pre-validates at `go generate` time — BUILD-time, requires generator.
4. Compile-time impossible without generics-tricks-that-don't-fit-here.

The PLAN's "build/test time, not runtime" is ambiguous between options 2 and 3. The SPEC text under A27 will commit a fail-loud rule whose enforcement mechanism the PLAN doesn't pin down. Risk: a future DROP_8+ builder implements as `init()` panic, which is RUNTIME, contradicting the SPEC text.

**Mitigation:** OPEN FINDING.

**Suggested fix:** A27 should explicitly say: *"Enforcement: a dedicated `mage test` target (e.g. `TestSkipListNoDuplicates`) scans the const sets at test time. The duplicate rule MUST be guarded by a test that gates `mage check`; runtime `init()` panics are not sufficient (Hylla must not start with a buggy skip-list, but enforcement happens before the binary is shipped)."* This pins down enforcement to test-time + CI-gate and removes the "not runtime" ambiguity.

---

### F9 — A28 TARGET_ID GRAMMAR — GIT SSH URL COLLISION (`user@host:path`) (CONFIRMED counterexample — narrow)

**Attack:** A28 detection rule: "presence of `@` before the first colon" → artifact-form. Apply to Git SSH URLs.

**Counterexample:** Git SSH URL `git@github.com:foo/bar` is a common in-the-wild target identifier. Detection logic: first `:` at position 14 (`github.com`+colon); first `@` at position 3 (`git`+`@`); `@` < `:` → ARTIFACT-FORM per A28's rule. But `git@github.com` is NOT a Hylla artifact-id (Hylla's shape is `<host>/<path>@<version>`, e.g. `github.com/foo/bar@v1.2.3`).

The PLAN A28 says: "malformed artifact-ref (missing `@` or empty body) → config-error". `git@github.com:foo/bar` parses as artifact-ref=`git@github.com`, body=`foo/bar`. The artifact-ref has an `@` so the "missing @" check doesn't trip. But the artifact-ref `git@github.com` does NOT match Hylla's `<host>/<path>@<version>` shape (no `/` before `@`, no version after `@`). Whether the consistency-check at edge-creation time rejects this depends on the validation logic, which the PLAN does not constrain.

**Severity:** Narrow but concrete. Git SSH URLs are common enough that if a consumer pastes one as a `target_id`, Hylla either rejects (which the consumer must learn) or accepts (which adds a non-Hylla-artifact to the graph and breaks downstream resolution).

**Mitigation:** OPEN FINDING.

**Suggested fix:** A28 should explicitly state that artifact-form validation includes a SHAPE check on `<artifact-ref>`: must match the Hylla artifact-id regex (`<host>/<path>@<version>`), or it's rejected as config-error. Provide the validation regex inline (e.g. `^[a-zA-Z0-9.-]+/[a-zA-Z0-9./_-]+@[a-zA-Z0-9._-]+$` or whatever the rebuild's canonical artifact-id shape is). This closes the SSH-URL collision and gives the builder a concrete validation contract.

---

### F10 — §3.1.3 LINE 238 `review_cadence` "SHAPE PENDING" NOTE NOT UPDATED BY A19/A23 (CONFIRMED counterexample — moderate)

**Attack:** SPEC.md line 238 reads: `| ... | \`capability_tier.review_cadence\` | object | (consumer-defined) | Shape pending a forthcoming SPEC-revision drop. This drop registers the keypath name only. |`. After 5.3 lands the cadence shape in new §4.X, this note is stale.

**Counterexample:** A23 explicitly addresses only the §1.2.4.5 keypath (`summary_policy.doc_files`), removing its "pending" qualifier. A19 lands the cadence shape in §4.X. NEITHER acceptance bullet directs the builder to update line 238's "Shape pending a forthcoming SPEC-revision drop" annotation.

Result: post-5.3 SPEC will have a §4.X with the full cadence shape AND a §3.1.3 table row that still says "Shape pending". Internally inconsistent.

**Mitigation:** OPEN FINDING.

**Suggested fix:** Add to A19 (or a new A19a): *"The §3.1.3 table row for `capability_tier.review_cadence` (line 238) updates its rightmost-column note from `'Shape pending a forthcoming SPEC-revision drop. This drop registers the keypath name only.'` to `'Shape defined in §4.X (re-review cadence). Default: mode=disabled.'` (or equivalent text cross-refing the new §4.X slot)."* Add sentinel: `grep -E 'capability_tier.review_cadence.*Shape pending' SPEC.md` returns zero matches.

---

### F11 — A29 STUB "DISPATCH-ELIGIBLE" / "FORBIDDEN" LANGUAGE ARGUABLY CROSSES 5.7 BOUNDARY (BOUNDARY-FENCE FINDING; dev-call recommended)

**Attack:** A29 requires §1.1.17 stub to contain: *"level-by-level-serial dispatch (waiting for every Level-K node before any Level-(K+1) node) is FORBIDDEN — once N's specific dep-set is satisfied, N is dispatch-eligible regardless of other Level-K peers' state."*

OWNERSHIP_CONTRACT §1 row "Concurrent-by-construction invariant (§1.1.17 NEW) | **5.7** (dev-confirmed 2026-05-12)" assigns canonical ownership to 5.7. SKETCH §14.10 REFINED (post-TME-audit) splits 5.3 = stub paragraph; 5.7 = full clauses. The refinement is dev-confirmed per SKETCH §14.10.

**Counterexample (boundary):** "Forbidding level-by-level-serial dispatch" IS a falsification clause about scheduler semantics — it constrains the execution model. "Dispatch-eligible" vocabulary implies a scheduler decides eligibility. Both ARE 5.7 territory per OWNERSHIP_CONTRACT §1.

**Severity:** REFUTED IN PART. The dev explicitly authorized this stub-level boundary in the §14.10 REFINED LOCK on 2026-05-12. SKETCH §14.10 calls out the boundary explicitly. So the dev signed off on the placement.

**Remaining question (worth flagging):** A cleaner stub framing would state the INVARIANT (dep-set-satisfied is the necessary condition for dispatch) WITHOUT using scheduler-laden vocabulary like "dispatch-eligible" or "FORBIDDEN". Example alternative: *"Necessary condition for enrichment of node N: every member of N's dep-set (per §6.3) has reached status `enriched`. Sufficient conditions, scheduler shape, and falsifiable throughput targets are owned by §7."* This expresses the same invariant in property terms (necessary condition) without prescribing a scheduling pattern.

**Mitigation:** REFUTED (dev-authorized). Flagged for dev consideration: would the cleaner property-style framing be preferred? Not strictly a counterexample.

**Suggested fix (if dev agrees):** A29 reword `dispatch-eligible` → `necessary-condition-satisfied`; reword `level-by-level-serial dispatch ... is FORBIDDEN` → `level-by-level-serial dispatch is not implied by the ORDER constraint` (or remove the forbidden negative entirely and let 5.7's falsification clause own it). No action required if dev sticks with current §14.10 REFINED framing.

---

### F12 — A19 §4.X SLOT — INCONSISTENT § PREFIX WITH §4.1–§4.13 (STYLE/CONSISTENCY FINDING)

**Attack:** A19 commits the new cadence section as §4.X with `### §4.14` (presumed slot per SKETCH §16.5). But §4.1 through §4.13 in SPEC.md all use `### 4.X` without § prefix.

**Counterexample:** After 5.3, §4 will have 13 unprefixed headings and 1 prefixed heading (the new §4.14). Style/consistency violation. PLAN A19 sentinel §13.30 uses `^### §4\.(1[4-9]|...` — requires the § prefix on the NEW section. PLAN does not direct standardization of §4.1–§4.13.

**Severity:** Cosmetic / consistency issue; not a hard counterexample on its own — but compounds with F6 (heading-format drift across SPEC).

**Mitigation:** OPEN FINDING — couple with F6's suggested fix (standardize all §4.X and §6.X heading prefixes in scope).

---

### F13 — A27/A28 RESERVED-SCHEME LIST OMISSIONS (YAGNI/SCOPE FINDING — narrow)

**Attack:** A28 reserved-scheme set: `graph`, `arxiv`, `doi`, `pypi`, `npm`, `cargo`, `gopkg`, `https`, `http`, `file` (9 schemes). Try concrete ecosystems Hylla aims to support.

**Counterexample (ecosystem coverage):**
- 12 MVP languages per §6.5: Go, TypeScript, JavaScript, Python, Rust, Java, C, C++, C#, Swift, Kotlin, Ruby. Missing schemes: `maven` (Java/Kotlin), `nuget` (C#), `swiftpm`/`cocoapods` (Swift), `rubygems` (Ruby), `vcpkg`/`conan` (C/C++).
- 8 post-MVP languages: PHP (`packagist`/`composer`), Scala (`maven` again), Elixir (`hex`), Bash (n/a), Lua (`luarocks`), Dart (`pub`), Zig (n/a), Haskell (`hackage`).
- Doc/paper ecosystems: `isbn` (books), `pubmed` (medical papers).

Adding a scheme requires a SPEC-amendment drop per A28 ("extension by future drop is allowed but must amend this section, not silently extend"). That's a high coordination cost per added ecosystem.

**Severity:** YAGNI question — is 9 reserved + future-extension-via-SPEC the right balance? The MVP language set ONLY uses `gopkg`, `pypi`, `npm`, `cargo` (4 of 9). `arxiv`, `doi` are paper-specific. `graph`, `file`, `https`, `http` are generic. So 9 is reasonable for MVP. Adding `maven` / `nuget` / `swiftpm` / `cocoapods` / `rubygems` is post-MVP work — each per-language-adapter drop adds its scheme as a SPEC-amendment piggyback.

**Mitigation:** REFUTED — current 9-scheme set is reasonable MVP coverage. The "amend SPEC to extend" rule is appropriately heavy-weight (schemes are durable contracts; ad-hoc extension would proliferate inconsistencies).

**Suggested fix:** Add a note to A28: *"Per-language-adapter drops MAY piggyback their ecosystem scheme registration (e.g. DROP_16 Go adapter adds `gopkg` if not already present; DROP_18 Python adds `pypi`)."* This makes the extension path predictable without inflating MVP scope. Not strictly required; can defer to per-adapter drops.

---

### F14 — SKETCH §6.6.5 ASSUMES PRE-EXISTING §6.6.4 — DOES NOT EXIST IN SPEC (CONFIRMED counterexample)

**Attack:** A9 says "ADDS a new sub-section `§6.6.5 Ingest scope — all-minus-binary-skip-list` AFTER the existing §6.6.4 (markdown-load-bearing)". SKETCH §6.1 says "after §6.6.4 (markdown-load-bearing)".

**Counterexample (rg-verified):** SPEC.md §6.6 (line 714) has level-4 sub-headings:
- Line 718: `#### Doc-format table`
- Line 728: `#### Research-spike gate before doc-adapter implementation`
- Line 732: `#### Never-use-ta-directly discipline`

None of these are numbered `§6.6.1` / `§6.6.2` / `§6.6.3` / `§6.6.4`. The "markdown-load-bearing" sub-section referenced in PLAN A9 / SKETCH §6.1 does NOT exist as a numbered heading. SPEC §6.6 line 738 has a paragraph `Markdown ingestion is load-bearing for research-paper artifacts (see §4.11 docs↔code edges) and for docstring-bearing source files. The rebuild ships a markdown adapter under \`internal/lang/markdown/\`.` — this is PROSE inside §6.6, NOT a sub-section.

**Consequence:** Builder cannot ADD §6.6.5 "after existing §6.6.4" because §6.6.4 doesn't exist. Two resolution paths:
1. Builder renumbers existing §6.6 level-4 sub-headings to §6.6.1 / §6.6.2 / §6.6.3 / §6.6.4 (markdown-load-bearing prose promoted to §6.6.4) — substantial restructuring not authorized by PLAN.
2. Builder adds §6.6.5 at end of §6.6 regardless of preceding numbering — but then the "after §6.6.4" placement claim is vacuous.

**Mitigation:** OPEN FINDING.

**Suggested fix:** A9 should explicitly direct the builder to either (a) promote the existing level-4 sub-headings to numbered §6.6.1 / §6.6.2 / §6.6.3 / §6.6.4 with the markdown-load-bearing paragraph becoming §6.6.4, then add §6.6.5 — with a sentinel verifying §6.6.1–§6.6.4 exist post-edit; OR (b) drop the "after §6.6.4" specificity and just say "appended to §6.6 as the new last sub-section, numbered as the next available §6.6.N slot". Option (a) is preferable (preserves the numbering scheme and lets future drops cross-ref `§6.6.4 markdown-load-bearing`).

---

### F15 — SCOPE-LEAK ATTACK ON A8 (REFUTED with caveat)

**Attack:** A8's §6.3 forward-pointer to `[FUTURE §1.1.17]` and `[FUTURE §7]` is in 5.3 scope. But A29 commits 5.3 to also land §1.1.17 stub directly. Does the boundary sentence in §6.3 (per SKETCH §5.2 "Critical 5.3/5.7 boundary") leak 5.7 content into §6.3?

**Counterexample attempt:** The SKETCH §5.2 boundary sentence reads: *"The ORDER is the dependency constraint graph. The EXECUTION MODEL — concurrent dispatch, ready-queue scheduling, goroutine pool sizing — is defined in `[FUTURE §1.1.17]` and `[FUTURE §7]`."* The names "ready-queue scheduling" and "goroutine pool sizing" appear inside the SPEC text. A29 §13.49 sentinel checks `git diff HEAD SPEC.md | grep -E '^\+.*(ready-queue scheduler|goroutine pool size|back-pressure semantics|dispatch quota)' | wc -l` returns ≤1.

Trace: §6.3 boundary sentence adds ONE line containing "ready-queue scheduling" + "goroutine pool sizing". The regex `goroutine pool size` matches the substring inside "goroutine pool sizing". So `wc -l` on the SINGLE line = 1. §13.49 satisfied (≤1). The §1.1.17 stub's forward-pointer to §7 — same regex — would also be ON THAT SAME LINE OR ON A DIFFERENT LINE depending on placement.

Wait — A29 says the §1.1.17 entry "MUST end with a forward-pointer to 5.7's execution model: `'Concrete falsification clauses, ready-queue scheduler, goroutine pool sizing, and back-pressure are owned by §7 (DROP_5.7 scope).'`" — that's another LINE. Plus §6.3's boundary sentence has its own occurrences. `wc -l` counts LINES. Two lines: §6.3 boundary line + §1.1.17 stub line. `wc -l ≥ 2`. §13.49 fails (≤1 required).

**Refinement:** Actually `wc -l` counts lines in input, not regex matches. `grep -E ... | wc -l` returns the number of LINES with at least one match. So §6.3 boundary line (1 line) + §1.1.17 stub forward-pointer line (1 line) = 2 lines. §13.49 sentinel ≤1 FAILS.

**Counterexample upgraded: CONFIRMED.** A29 §13.49 sentinel is too tight given A8 + A29's combined demands.

**Mitigation:** OPEN FINDING (upgrades F15 from refuted-with-caveat to confirmed).

**Suggested fix:** Loosen §13.49 to `≤2` (allowing the §6.3 boundary line + the §1.1.17 stub line). OR scope the sentinel to exclude §1.1.17's intentional forward-pointer line, e.g. `grep -E '^\+.*(ready-queue scheduler|...)' | grep -v '^\+.*§7 (DROP_5.7 scope)' | wc -l` returns ≤1. The latter is cleaner — preserves the "no scheduler text outside the intentional forward-pointer" semantic. (Also relates to F3's DROP_5.7 collision — same line is doubly contentious.)

---

### F16 — F-PREFIX SUMMARY OF SCOPE-LEAK ATTACKS (NONE BEYOND F11/F15 FOUND)

**Attack:** Compare A1–A29 against OWNERSHIP_CONTRACT §1 cross-sub-drop ownership rows. Find any acceptance bullet that authors SPEC text in 5.4 / 5.5 / 5.6 / 5.7 territory.

**Trace through ownership table rows:**
- §1.1.3 GDD primitives + file_write_mode — 5.4 owns. PLAN A1-A29 has no file_write_mode authoring. ✓
- §1.1.14 Hylla never runs tests — 5.4 owns. PLAN doesn't touch. ✓
- §1.1.15 Config canonical TOML — 5.5 owns. PLAN doesn't touch. ✓
- §1.1.17 invariant — 5.7 owns canonical / 5.3 lands stub per §14.10 REFINED. F11 above covers this (REFUTED dev-authorized).
- §7 Execution Model — 5.7 owns. F15 above flagged the §13.49 boundary creep — CONFIRMED upgrade.
- §4.3 algo registry deep detail — 5.6 owns. PLAN A19 §14.6 defers `algo_scope` format to §4.3 ✓.
- §4.10 concept canonical-ID — 5.6 owns. PLAN A1 + A18 use "per §4.10" cross-ref form ✓.
- §3.1.X config storage — 5.5 owns. PLAN doesn't authorize new config-cascade structure ✓.
- L0-L6 cascade — 5.5 owns. PLAN doesn't touch ✓.
- Multi-tenant — 5.7 owns. PLAN doesn't touch ✓.
- Shadow-graph predicate prefix — 5.6 owns. PLAN doesn't touch ✓.
- DepManifestParser / StdlibDetector port DEFINITIONS — DROP_5b retroactive. PLAN A16 uses "per §6.1 (retroactively added by DROP_5b)" cross-ref form. ✓
- Per-language DepManifestParser implementations — per-language adapter drops. PLAN doesn't author. ✓
- Skip-list Go const code — DROP_8+. PLAN A9 + A10 + A27 declare SPEC pattern only. ✓

No additional scope-leak findings beyond F11 and F15.

**Mitigation:** Section closes clean — scope-leak attack is mostly exhausted; only F11 (dev-authorized boundary), F15 (sentinel-tightness leak on §13.49) remain.

---

### F17 — DECOMPOSITION ATTACKS (ONE-DROPLET RATIONALE IS ROBUST)

**Attack:** Try to break the single-droplet decision. Could 5.3.1 be split into 5.3.1a + 5.3.1b to reduce risk?

**Trace:** SKETCH §14.1 + PLAN's single-droplet rationale: SPEC-amendment drops are markdown-only; single file (`SPEC.md`); same precedent as DROP_5.1 §14.1 + DROP_5.2 §12. The exception trigger ("if build-QA finds the single-droplet is producing ambiguous QA verdicts") is documented.

**Counterexample attempts:**
- Could split 5.3.1a (§4.11 + §4.1.1 + §1.2.4.5 + new §4.X) vs 5.3.1b (§6.3 + §6.6 + §6.7) reduce blast radius? Yes, but at cost of `blocked_by` on same file. SKETCH/PLAN both acknowledge this trade-off explicitly. The two halves are semantically coherent — A1-A4 + A19-A23 vs A5-A18 + A27-A29. Splitting would require careful blocker-graph (5.3.1b blocked_by 5.3.1a). Not strictly wrong — but the PLAN's rationale that "build-QA falsification's section-by-section attack covers all §s regardless of droplet count" is sound. ONE droplet is fine.
- Could 20 droplets (one per A-bullet) work? No — same-file write contention without quality gain; classic over-decomposition.
- Could 4 droplets (one per major §-block: §4.11/§4.1.1, §6.3, §6.6/§6.7, §4.X/§1.2.4.5) work? Possibly — slightly better QA-localization than 1 droplet. But same-file `blocked_by` chain (4 droplets serialized on same file) adds coordination overhead with marginal benefit.

**Mitigation:** REFUTED — single-droplet decision is robust per SKETCH/PLAN rationale + DROP_5.1/5.2 precedent. The exception-trigger clause preserves the option if build-QA surfaces ambiguity.

---

### F18 — YAGNI ATTACK ON A27 4TH PREDICATE (`exact_relative_path`) (REFUTED)

**Attack:** A27 includes `exact_relative_path` as the 4th predicate type with "initial MVP set may be empty." Pure YAGNI?

**Trace:** The 4th predicate enables future skip-list overrides like "always skip `cmd/legacy/scaffold/migrations.sql`" — a corpus-specific path the binary const can't anticipate. F7 above proposes replacing `exact_relative_path` with `basename_prefix` (more useful for Mac resource forks). But `exact_relative_path` is the only predicate that supports CORPUS-RELATIVE matching — different concern entirely.

Actual question: is `exact_relative_path` needed in MVP if the MVP const set is empty? Probably no (YAGNI applies). But it's a SPEC pattern declaration — the predicate exists so future post-MVP config can add entries; the Go const set can be empty. The PLAN A27 carve-out "initial MVP set may be empty" is explicit. Cost of keeping it: low (declaration in SPEC + struct field in Go const). Cost of removing it: forces a SPEC-amendment drop to add it back later when needed.

**Severity:** Borderline YAGNI; defensible to keep. F7's `basename_prefix` recommendation is independent (adds the missing predicate, doesn't remove `exact_relative_path`).

**Mitigation:** REFUTED — `exact_relative_path` is defensible as forward-compat. F7's `basename_prefix` addition is the real fix.

---

### F19 — CONTEXT7 INVALIDATION CASCADE (A11-A15 `@facets` FILTERING CLAIMS — INSUFFICIENT EVIDENCE)

**Attack:** A11-A15 claim DGraph v25+ supports `@facets` filtering in a single query (per-edge facets queryable in DQL). Try Context7 to verify.

**Trace:** Context7 query against `/dgraph-io/dgraph` for `@facets` filtering in graph traversal returned generic DQL query examples (no specific `@facets` filtering example). The standard DGraph documentation (DGraph v25 docs at dgraph.io) supports `@facets` retrieval syntax (`edge @facets(facet_a, facet_b)`) and `@filter(@facets(eq(facet_x, val)))` for facet-based filtering. The PLAN claims align with widely-documented DGraph behavior — but Context7 didn't surface the specific example I queried.

**Severity:** INSUFFICIENT EVIDENCE for a CONFIRMED counterexample on A11-A15. The DGraph v25 docs DO support facet-based filtering, but the specific syntax for `@filter(@facets(eq(...)))` should be verified by the builder at build-time per OWNERSHIP_CONTRACT §7.

**Mitigation:** UNKNOWN — not a counterexample, but the PLAN A11-A15 should add a build-time Context7-verification note similar to A4. The current PLAN A11-A15 don't direct the builder to verify DQL facet-filtering syntax before writing it into SPEC.

**Suggested fix:** Extend the "DGraph `@index` requirement for `enrichment_metadata.review_due`" note in PLAN.md (line 152-154) to ALSO cover DQL `@facets` filtering syntax for the §6.7 dep-tracking model. Builder runs Context7 for both `@index` and `@facets` before authoring §4.1.1 and §6.7.

---

## Verdict

**FAIL** — CONFIRMED counterexamples F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F14, F15. (12 confirmed plan-breaking findings; 4 boundary/style/YAGNI findings refuted or partially mitigated.)

Severity ranking (highest plan-blocking impact first):
1. **F1** — §6.7 slot collision with existing ta-patterns content (blocks A11-A18, requires dev call on rename target).
2. **F2** — DGraph `@index` on JSON sub-field boolean not supported per Context7 (blocks A4 / SKETCH §14.3 LOCK C4; redesign question, escalate to dev).
3. **F6** — Heading-format § prefix inconsistency across SPEC breaks 14+ awk-range sentinels (blocks A5-A18, A19, A27-A29).
4. **F14** — §6.6.4 doesn't exist; A9's placement directive is unsatisfiable as written.
5. **F3** — A24 sentinel rejects A29's required `DROP_5.7` text (literal sentinel contradiction).
6. **F4** + **F15** — A8/A29/§13.49 internal-sentinel-tightness conflicts on §6.3 boundary text.
7. **F5** — A26 §13.36 expects ≥16 §1.1.X bullets; current count is 14 (off by 2).
8. **F7** + **F8** — A27 skip-list grammar misses Mac resource forks (`._*`) AND fail-loud rule enforcement mechanism is ambiguous.
9. **F9** — A28 target_id grammar admits Git SSH URLs incorrectly.
10. **F10** — §3.1.3 line 238 `review_cadence` "Shape pending" note not updated by A19/A23.

Refuted / dev-call / cosmetic:
- F11 (§1.1.17 stub boundary — dev-authorized via §14.10 REFINED).
- F12 (§4.14 heading-prefix inconsistency — couple with F6 fix).
- F13 (reserved-scheme list — YAGNI defensible).
- F16 (scope-leak summary — no findings beyond F11/F15).
- F17 (single-droplet — robust).
- F18 (`exact_relative_path` YAGNI — defensible as forward-compat).
- F19 (`@facets` Context7 — insufficient evidence to confirm; add build-time verification clause).

Recommended next action: orchestrator presents F1-F10 + F14-F15 to dev. F1 (§6.7 rename) and F2 (DGraph `@index` redesign) are blockers requiring dev calls before R2 plan revision. F3-F10, F14-F15 are mechanical PLAN-text fixes the planner can absorb in R2 without dev intervention.

## Hylla Feedback

N/A — plan-QA touched non-Go files only (PLAN.md, SKETCH.md, SPEC.md, OWNERSHIP_CONTRACT.md, design notes markdown). Hylla is Go-only today.
