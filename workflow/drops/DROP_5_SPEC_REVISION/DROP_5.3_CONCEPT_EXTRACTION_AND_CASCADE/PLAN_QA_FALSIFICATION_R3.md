# DROP_5.3 — Plan QA Falsification

Adversarial review of the R2 fix-pass for DROP_5.3 (PLAN R2 + R2-fix-pass 2026-05-13). Round 3; no global-sweep flag.

Charter (from spawn prompt): attack the 8 R2 fixes (F-R2-1, F-R2-2, F-R2-3, F-R2-4, F-R2-6, F-R2-7, Proof 1.1, Proof 1.2) for incomplete-fix / wrong-fix / regression / new-gap / stale-leftover. Dev directive: NOTHING is missed.

Evidence sources read:
- PLAN.md (R2 post-fix) — A1-A38 + Notes
- SKETCH.md (R3 post-fix) — §11.1 block-quote at line 427; §13.6 sentinel at line 464; §13.47 sentinel at line 517
- SPEC.md — §6.6 area (lines 714-738) for F-R2-3 alignment
- POLYGLOT_GDD_DESIGN_NOTES.md — Part XII.3 (lines 790-820); Part XVIII.2 (lines 1345-1359); Part XIX.0 (line 1432)
- OWNERSHIP_CONTRACT.md — §1 row 38; §7 line 157
- PLAN_QA_PROOF.md, PLAN_QA_FALSIFICATION.md (R1), PLAN_QA_PROOF_R2.md, PLAN_QA_FALSIFICATION_R2.md
- git log -15 for fix-pass commit confirmation (645b68e = "plan qa r2 + 8 finding fixes absorbed")

Verdict: **FAIL** — 2 CONFIRMED counterexamples (one HIGH, one LOW), 6 fix-attack REFUTED with fix verified correct.

The HIGH finding is a regression-by-omission: the F-R2-4 fix updated POLYGLOT_GDD_DESIGN_NOTES Part XII.3 correctly but DID NOT update OWNERSHIP_CONTRACT.md §7 line 157, which still carries TWO load-bearing stale references (`enrichment_metadata.review_due` JSON-wrapper sub-field pattern; `visibility` DROPPED-from-MVP classifier). Per dev directive "NO old or misleading context" this is a confirmed regression in the fix-pass's stale-content sweep coverage.

---

## Plan — Round 3

### F-R3-1 — OWNERSHIP_CONTRACT §7 line 157 carries STALE `enrichment_metadata.review_due` + STALE `visibility` references (CONFIRMED counterexample, HIGH — regression of F-R2-4 fix-pass coverage)

**Attack:** The F-R2-4 fix updated POLYGLOT_GDD_DESIGN_NOTES Part XII.3 row 798 (split into edge-level row 798 + node-level row 799). Sweep all canonical docs for the OLD `enrichment_metadata.review_due` JSON-wrapper sub-field pattern AND the DROPPED-from-MVP `visibility` classifier — verify both are removed everywhere a future planner would read them.

**Counterexample (verbatim quote, file:line):** `workflow/drops/DROP_5_SPEC_REVISION/OWNERSHIP_CONTRACT.md` line 157:

```
- **`@index` decorations on hot query paths** — e.g. `enrichment_metadata.review_due` (5.3), `visibility` (5.3), `algo_provenance` (5.6).
```

Both inline references are STALE:

1. **`enrichment_metadata.review_due` (5.3)** — this is the OLD JSON-wrapper sub-field shape that was rejected by Stream A + dev decision 2026-05-13 + LOCK §14.3 + Proof 1.2 fix. The canonical shape post-fix is flat top-level `enrichment_review_due: bool @index(bool)` (per SKETCH §4.1 line 89, PLAN A3 line 84, design notes XII.3 row 799 line 799 post-fix, design notes XIX.0 line 1432 post-fix). The dotted-sub-field reference is the exact anti-pattern the dev pivot eliminated.

2. **`visibility` (5.3)** — the visibility classifier is DROPPED from MVP per dev simplification 2026-05-12. Evidence:
   - SKETCH §15.13 line 668: "**§15.13 Visibility classifier** — DROPPED from MVP per dev simplification 2026-05-12."
   - POLYGLOT_GDD_DESIGN_NOTES.md line 1342: "**NO** public/internal classifier in MVP. **NO** visibility node-level field. **NO** visibility tuple sub-axis."
   - PLAN.md scope section line 27: visibility scope-out absent (not in 5.3); the only mention is design-notes archival.

Both references appear in the SAME line of OWNERSHIP_CONTRACT.md §7 "DQL discipline mandate (dev-confirmed 2026-05-12)" — load-bearing canonical-current-position doc that every future planner reads. A future planner reading this line and seeing `enrichment_metadata.review_due` + `visibility` as `@index` hot-path examples for 5.3 would (a) reproduce the JSON-wrapper sub-field anti-pattern, (b) reintroduce the DROPPED visibility classifier.

**Why F-R2-4 fix missed it:** F-R2-4 was scoped to "POLYGLOT_GDD_DESIGN_NOTES.md Part XII.3 table line 798". The fix correctly split that row into 798 (edge-level UNCHANGED) + 799 (node-level NEW per DROP_5.3 R3). But it did NOT sweep for the same stale conflation elsewhere. OWNERSHIP_CONTRACT.md §7 line 157 carries the same conflation in a different doc — the fix-pass's stale-content sweep was incomplete.

This is precisely the dev-directive violation R2 was meant to surface and fix: "We DON'T want any old or misleading context!" PLAN_QA_PROOF_R2.md §5.6 explicitly verified OWNERSHIP_CONTRACT §1 row 38 (line 38) carries correct flat-predicate framing — but did NOT check OWNERSHIP_CONTRACT §7 line 157 in the same doc. The proof-pass coverage gap is mirrored in the fix-pass coverage gap.

**Mitigation in doc set:** NONE. Line 157 is the only authoritative DQL discipline mandate; no banner; no inline correction; no cross-ref to LOCK §14.3.

**Suggested fix:** Replace line 157 with:

```
- **`@index` decorations on hot query paths** — e.g. `enrichment_review_due: bool @index(bool)` (5.3 per LOCK §14.3 / design notes XII.3 row 799), `enrichment_algo_provenance: string @index(hash)` (5.3 per LOCK §14.3), `algo_provenance` (5.6). Visibility classifier is DROPPED from MVP per dev decision 2026-05-12 (see SKETCH §15.13).
```

Or a more surgical inline edit: drop `enrichment_metadata.review_due` and `visibility` references; substitute `enrichment_review_due` + `enrichment_algo_provenance` (the two scalars from LOCK §14.3 most likely to be queried as hot paths).

**Severity:** HIGH because (a) line 157 is in a load-bearing cross-sub-drop coordination doc, (b) it directly violates the dev directive that triggered R2, (c) it is the exact anti-pattern Stream A + dev pivot eliminated.

---

### F-R3-2 — OWNERSHIP_CONTRACT §1 row 38 + design notes XII.3 row 799 wording "5 sibling top-level @index'd predicates" is imprecise — only 3 of 5 carry `@index` (CONFIRMED counterexample, LOW)

**Attack:** The F-R2-4 fix introduced row 799 in design notes XII.3 with phrase "Add node-level `enrichment_*` as 5 sibling top-level @index'd predicates". OWNERSHIP_CONTRACT.md §1 row 38 line 38 uses the same phrase: "`enrichment_*` as 5 sibling top-level @index'd predicates". Verify against SKETCH §4.2 field semantics.

**Counterexample (verbatim quote):** SKETCH.md lines 96-101 (§4.2 Field semantics):

```
- `enrichment_algo_provenance` — string pointer to algorithm registry entry...
- `enrichment_algo_version` — string version dimension...
- `enrichment_review_due` — boolean flag set when a node needs re-enrichment. Primary hot-path query: `@filter(eq(enrichment_review_due, true))`.
- `enrichment_last_reviewed_at` — datetime. Non-indexed; date arithmetic happens client-side.
- `enrichment_review_pass` — int monotonic counter. Non-indexed.
```

Only 3 of 5 carry `@index` decorations: `enrichment_algo_provenance: @index(hash)`, `enrichment_algo_version: @index(hash)`, `enrichment_review_due: @index(bool)`. The other 2 (`enrichment_last_reviewed_at`, `enrichment_review_pass`) are explicitly non-indexed per SKETCH §4.2 (line 100-101).

The summary phrase "5 sibling top-level @index'd predicates" implies all 5 carry `@index`. This is a minor precision drift in the F-R2-4 fix's wording. The bullet enumeration in OWNERSHIP_CONTRACT row 38 + design notes row 799 below the summary phrase DOES list the correct decorations per-predicate, so a careful reader can disambiguate. But the summary phrase is loose.

**Mitigation in doc set:** PARTIAL — the per-predicate enumeration immediately below each summary phrase explicitly states which carry `@index(hash)` / `@index(bool)` and which do not. A careful reader reaches the correct shape. But the summary phrase reads as universal.

**Suggested fix:** Replace "5 sibling top-level @index'd predicates" with "5 sibling top-level scalar predicates (3 with `@index` decorations on hot query paths; 2 non-indexed)". Apply in both OWNERSHIP_CONTRACT row 38 AND design notes XII.3 row 799.

**Severity:** LOW because (a) the per-predicate enumeration carries the precise truth immediately below the summary, (b) no sentinel grounds against the imprecise summary phrase. Cosmetic-precision improvement.

---

### F-R3-3 — F-R2-1 fix (SKETCH §13.6 sentinel rewrite) is correct and threshold of ≥3 is achievable (REFUTED — fix verified)

**Attack:** F-R2-1 fix rewrote sentinel §13.6 from `grep -E '@index(hash)' SPEC.md returns ≥7` (presuming 5 pre-existing decorations in SPEC.md, which was false) to `git diff HEAD SPEC.md | grep -cE '^\+.*@index\(hash\)' returns ≥3`. Verify the threshold of ≥3 is achievable from A-bullets that ADD `@index(hash)` to SPEC.md narrative.

**Trace (counted from PLAN.md A-bullets that add @index(hash)-annotated schema fragments):**
- A3 + A4 (§4.1.1 enrichment block) — `enrichment_algo_provenance: string @index(hash) .` + `enrichment_algo_version: string @index(hash) .` = 2 lines (PLAN.md lines 80-81 schema block).
- A21 (§6.7 target_id) — `target_id: string @index(hash) .` = 1 line.
- A24 (§4.2 universal predicates) — `node_language: string @index(hash) .` = 1 line.

Minimum guaranteed count = 4. Threshold ≥3 is satisfied. F-R2-1 fix is CORRECT.

**Mitigation:** REFUTED — sentinel rewrite is feasible. The F-R2-1 fix landed correctly.

---

### F-R3-4 — F-R2-2 fix (SKETCH §11.1 block-quote rewrite) — block-quote no longer contains bare `5.7`; meta-discussion of `5.7` in §11.2/§11.3 prose is appropriate (REFUTED — fix verified)

**Attack:** F-R2-2 fix updated SKETCH §11.1 canonical block-quote of required §1.1.17 SPEC text to remove the stale `(5.7 scope)` suffix. Verify (a) the block-quote no longer contains bare `5.7`, (b) the §11.2/§11.3 explanatory prose containing `5.7` does NOT leak into SPEC.md (it's meta-commentary on what NOT to put in SPEC).

**Trace (verbatim quote — SKETCH.md line 427):**

```
> **§1.1.17 — Bottom-up cascade ORDER is structurally observed by the execution model.** A node N is eligible for enrichment dispatch IFF every member of N's dep-set (defined per §6.3) has reached status `enriched`. Level-by-level-serial dispatch (waiting for every Level-K node before any Level-(K+1) node) is FORBIDDEN — once N's specific dep-set is satisfied, N is dispatch-eligible regardless of other Level-K peers' state. Concrete falsification clauses, ready-queue scheduler, goroutine pool sizing, and back-pressure are owned by §7.
```

Block-quote ends with `owned by §7.` — bare `5.7` is GONE. F-R2-2 fix landed correctly.

The §11.2 prose at line 431 ("MUST NOT contain bare `5.7` token...") and other SKETCH-internal `5.7` references at lines 21, 33, 37, 404-405, 574, 660-661 are SKETCH meta-commentary about ownership/scope — they are NOT instructions for the builder to insert into SPEC. The §13.47.b sentinel runs on `git diff HEAD SPEC.md`, not on SKETCH.md, so they are out of sentinel scope.

**Mitigation:** REFUTED — block-quote fix landed; meta-prose `5.7` references in SKETCH are not SPEC-text destination, sentinel-out-of-scope.

---

### F-R3-5 — F-R2-3 fix (PLAN A10 explicit 5 sub-heading texts) — heading texts align with existing SPEC §6.6 paragraph content (REFUTED — fix verified)

**Attack:** PLAN A10 lines 111-115 now specify 5 sub-heading texts. Verify they align with the existing paragraph content in SPEC.md §6.6 (lines 714-738) before the §6.6.5 addition.

**Trace (verbatim cross-check — SPEC.md §6.6 area):**

| PLAN A10 heading | Existing SPEC.md content (line) | Alignment |
|---|---|---|
| §6.6.1 Doc-format table | Line 718 `#### Doc-format table` + table at 720-724 | EXACT match |
| §6.6.2 Research-spike gate | Line 728 `#### Research-spike gate before doc-adapter implementation` + para at 730 | Heading shortened but content matches |
| §6.6.3 Never-use-ta-directly discipline | Line 732 `#### Never-use-ta-directly discipline` + para at 734-736 | EXACT match |
| §6.6.4 Markdown load-bearing for docs and source-docstrings | Line 738 unnumbered para "Markdown ingestion is load-bearing for research-paper artifacts..." | Promotion from para to heading + content match |
| §6.6.5 Ingest scope — all-minus-binary-skip-list | NEW (not in current SPEC.md) | NEW addition |

All 5 heading texts align with their target content. F-R2-3 fix is CORRECT.

**Sub-attack:** Does the F-R2-3 heading text capture "markdown is load-bearing for docs + code-docstrings" semantic? PLAN A10 heading: "Markdown load-bearing for docs and source-docstrings". SPEC paragraph (line 738): "Markdown ingestion is load-bearing for research-paper artifacts (see §4.11 docs↔code edges) and for docstring-bearing source files". The heading carries both axes ("docs" + "source-docstrings"). Semantic alignment holds.

**Mitigation:** REFUTED — F-R2-3 fix produces 5 well-aligned headings.

---

### F-R3-6 — F-R2-4 fix (POLYGLOT_GDD_DESIGN_NOTES XII.3 row split) — row pair correctly distinguishes edge-level vs node-level (REFUTED — fix verified, but see F-R3-1 for incomplete-sweep regression)

**Attack:** Read the new pair of rows verbatim and verify edge-level/node-level distinction.

**Trace (verbatim quotes — POLYGLOT_GDD_DESIGN_NOTES.md lines 798-799):**

Row 798 (post-fix):
```
| **§4.1 (edge-level)** | Add edge-level `algo_metadata` JSON field on `depends_on` and other edges — algorithm-specific parameters like `{"embedder_model": "starcoder-1.3b", "threshold": 0.78}` per Part IX.4 (UNCHANGED — still JSON; opaque read-back blob; distinct concept from node-level enrichment_*) | IV.6, IX.4 |
```

Row 799 (post-fix):
```
| **§4.1.1 (node-level NEW per DROP_5.3 R3)** | Add node-level `enrichment_*` as 5 sibling top-level @index'd predicates per SKETCH R3 §4 + LOCK §14.3 (`enrichment_algo_provenance: string @index(hash)`, `enrichment_algo_version: string @index(hash)`, `enrichment_review_due: bool @index(bool)`, `enrichment_last_reviewed_at: datetime`, `enrichment_review_pass: int`). REPLACES prior `algo_metadata` JSON-wrapper proposal for the node-level re-review-version-dimension role. | IV.6, IX.4 + SKETCH R3 §4 / §14.3 |
```

Edge-level (798) vs node-level (799) split is correct. Row 798 explicitly tags "edge-level" + "UNCHANGED — still JSON; opaque read-back blob; distinct concept from node-level enrichment_*". Row 799 explicitly tags "node-level NEW per DROP_5.3 R3" + "REPLACES prior `algo_metadata` JSON-wrapper proposal for the node-level re-review-version-dimension role".

A future planner reading both rows gets the precise distinction.

**Mitigation:** REFUTED — XII.3 row split correctly distinguishes edge-level vs node-level. (Note: F-R3-1 surfaces an INCOMPLETE-sweep counterexample — the same stale conflation persists in OWNERSHIP_CONTRACT §7 line 157, which the F-R2-4 scope didn't reach.)

---

### F-R3-7 — F-R2-6 fix (PLAN A33 §13.47.b regex tightening) — regex correctly catches bare `5.7`-style tokens while allowing §-anchor references; semver false-positive analysis (REFUTED with one caveat)

**Attack:** PLAN A33 §13.47.b regex: `^\+.*[^§\d]\b5\.[1-7]\b`. Test against expected false-positives + true-positives.

**Trace (mentally evaluated against each case):**

| Test input | Should catch? | Regex result | Verdict |
|---|---|---|---|
| `(5.7 scope)` | YES | `(` is `[^§\d]`; `\b5` boundary holds (`(` non-word, `5` word); `\.[1-7]` matches `.7`; `\b` after `7` boundary (next char space) | CAUGHT ✓ |
| `§5.7` | NO (legitimate §-anchor) | `§` is excluded by `[^§\d]` | NOT CAUGHT ✓ |
| `v5.7.1` | NO (semver) | `v` is `[^§\d]` BUT `\b5` fails — between `v` (word) and `5` (word) no word boundary | NOT CAUGHT ✓ |
| `v5.2.1` | NO (semver, PLAN A33 explicitly claims allowed) | Same as above — `\b5` fails | NOT CAUGHT ✓ |
| `Drop 5.7` (capital, space) | YES | ` ` (space) is `[^§\d]`; `\b5` boundary holds | CAUGHT ✓ |
| `drop_5.7` (snake_case) | NO via §13.47.b (underscore is word char) | `_` is `[^§\d]` BUT `\b5` fails | NOT CAUGHT — but A33 PRIMARY sentinel `drop[_-]?5` catches `drop_5` |
| `Drop5.7` (camelCase) | NO via §13.47.b (`5` preceded by word char `p`) | `\b5` fails | NOT CAUGHT — A33 primary regex also misses (case-sensitive; pattern is `DROP[_-]?5` or `drop[_-]?5`, neither matches `Drop5`) |

**Caveat:** The `Drop5.7` case (capital-D camelCase, no underscore/hyphen) is NOT caught by either §13.47 primary OR §13.47.b. But this is an extremely unlikely writing pattern — no canonical doc uses `Drop5` format. The "Drop" plus space form (caught by both regexes) is the realistic writing pattern.

**Mitigation:** REFUTED — F-R2-6 fix lands correctly for realistic writing patterns. The `Drop5.7` edge case is a narrow theoretical leak; not a practical risk.

---

### F-R3-8 — F-R2-7 fix (PLAN A36 §5.X scope extension) — extension is preventive even though no current sentinel uses `^### §5\.` anchor (REFUTED — fix verified as preventive)

**Attack:** PLAN A36 line 199 now claims scope EXTENDED to §5.X "specifically the §5 area adjacent to the §4.X cadence section". Verify whether any current PLAN A-bullet sentinel uses `^### §5\.` as anchor — if no, the extension is a no-op.

**Trace:**
- `rg -n "### §5\\\\\\." workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/PLAN.md SKETCH.md` returns 0 matches.
- No A-bullet sentinel uses §5.X as range start anchor.

**However**, multiple awk-range sentinels use `^### §[0-9]` as TERMINATOR (e.g. §13.7, §13.8, §13.9, §13.10, §13.21-§13.29, §13.35). If §5.X headings are unprefixed (`### 5.1` rather than `### §5.1`), the awk range starting at §4.X cadence extends through unprefixed §5 headings until it hits the first §-prefixed heading downstream (which would be §6.1 after A36 normalization).

F-R2-7 fix prevents that runaway-range brittleness by extending the heading normalization to §5.X. Even though no current sentinel triggers a bug-instance from this brittleness (per PLAN_QA_FALSIFICATION_R2 F-R2-7's own analysis: "bug-pattern, not a bug-instance — the awk-range broadening doesn't break current sentinels"), F-R2-7 is a preventive fix that closes a real ratchet path.

**Mitigation:** REFUTED — F-R2-7 fix is preventive and correctly scoped. No current sentinel uses `^### §5\.` start anchor, so the fix is "trivially correct" in the sense that any §5.X normalization extension is harmless and forward-defensive.

---

### F-R3-9 — Proof 1.1 fix (POLYGLOT_GDD_DESIGN_NOTES XVIII.2 basename_prefix paragraph) — predicate addition covers all 5 grammar predicates correctly; Mac `._*` example placed correctly (REFUTED — fix verified)

**Attack:** Verify XVIII.2 now names `basename_prefix` predicate explicitly; verify Mac `._*` resource fork example is in the right place.

**Trace (verbatim quotes — POLYGLOT_GDD_DESIGN_NOTES.md):**

Line 1354 (post-fix):
```
- **OS junk** (basename_literal match): `.DS_Store`, `Thumbs.db`, `desktop.ini`.
- **OS junk** (basename_prefix match): `._*` — Mac resource forks created automatically by macOS on non-HFS filesystems (FAT external drives, SMB shares, NFS mounts). Per plan-QA R1 F7 finding + SKETCH §14.5.1 5-predicate grammar (Updated 2026-05-13).
```

Line 1359 (post-fix):
```
**Skip-list predicate grammar** (per SKETCH R3 §14.5.1, plan-QA R1 F7 absorption 2026-05-13): the binary Go const uses 5 literal-only predicates — `basename_literal` (exact filename match), `basename_suffix` (exact extension match), `basename_prefix` (exact filename prefix match — catches Mac `._*`), `dir_component` (any path component equals one of a literal set), `exact_relative_path` (exact relative-path match). NO regex; NO globs. Fail-loud at `mage test` time on cross-predicate duplicates.
```

The fix:
1. Adds `(basename_prefix match)` annotation on the Mac `._*` line.
2. Adds the closing "Skip-list predicate grammar" paragraph enumerating all 5 predicates with their canonical definitions.

All 5 predicates named: `basename_literal`, `basename_suffix`, `basename_prefix`, `dir_component`, `exact_relative_path`. Definitions match SKETCH §14.5.1 + PLAN A12. Mac `._*` example correctly placed under `basename_prefix`.

**Mitigation:** REFUTED — Proof 1.1 fix lands correctly.

---

### F-R3-10 — Proof 1.2 fix (POLYGLOT_GDD_DESIGN_NOTES line 1432 `Part XX(?)` → `SKETCH R3 §14.3 LOCK`) — new reference is correct (REFUTED — fix verified)

**Attack:** Verify the new reference `SKETCH R3 §14.3 LOCK` actually carries the `enrichment_metadata` flat-predicate decision.

**Trace (verbatim quote — SKETCH.md §14.3 line 534-536):**

```
### §14.3 enrichment_metadata flattened to 5 sibling top-level predicates

**NEW R3 LOCK (supersedes R2's JSON-wrapper-with-@index proposal).** Per Stream A + Stream C + dev decision 2026-05-13. `enrichment_algo_provenance / enrichment_algo_version / enrichment_review_due / enrichment_last_reviewed_at / enrichment_review_pass` as top-level scalar predicates; NO JSON wrapper. Anti-pattern of dual-write (JSON blob + companion indexed fields) avoided per Stream C §3.
```

§14.3 LOCK correctly carries the enrichment_metadata flat-predicate decision. The fix-text at design notes line 1432 ("see SKETCH R3 §14.3 LOCK + DROP_5.3 SKETCH R3 §4") is now anchored to a real, content-bearing section that affirms the decision.

**Mitigation:** REFUTED — Proof 1.2 fix lands correctly.

---

## Verdict

**FAIL — Round 3** with one HIGH counterexample.

### Substantive findings

| ID | Severity | Issue | Mitigation status |
|---|---|---|---|
| F-R3-1 | HIGH | OWNERSHIP_CONTRACT §7 line 157 carries STALE `enrichment_metadata.review_due` JSON-wrapper sub-field + STALE `visibility` DROPPED-from-MVP references — F-R2-4 fix-pass coverage gap | No mitigation; line 157 needs inline edit per F-R3-1 suggested fix |
| F-R3-2 | LOW | OWNERSHIP_CONTRACT §1 row 38 + design notes XII.3 row 799 wording "5 sibling top-level @index'd predicates" is imprecise (only 3 of 5 carry `@index`) | Partial via per-predicate enumeration; cosmetic precision improvement available |

### Refuted (fix verified)

| ID | Outcome |
|---|---|
| F-R3-3 | REFUTED — F-R2-1 fix's threshold of ≥3 is achievable (4 @index(hash) decorations across A3/A4/A21/A24) |
| F-R3-4 | REFUTED — F-R2-2 fix's SKETCH §11.1 block-quote no longer contains bare `5.7`; §11.2/§11.3 meta-prose is sentinel-out-of-scope |
| F-R3-5 | REFUTED — F-R2-3 fix's 5 sub-heading texts align with existing SPEC.md §6.6 paragraph content |
| F-R3-6 | REFUTED — F-R2-4 fix's XII.3 row 798/799 split correctly distinguishes edge-level vs node-level (note: incomplete-sweep regression caught separately as F-R3-1) |
| F-R3-7 | REFUTED — F-R2-6 fix's §13.47.b regex catches realistic bare `5.7`-style tokens while allowing §-anchors + semver; `Drop5.7` camelCase edge case is impractical |
| F-R3-8 | REFUTED — F-R2-7 fix's §5.X scope extension is preventive; no current sentinel uses `^### §5\.` start anchor |
| F-R3-9 | REFUTED — Proof 1.1 fix's XVIII.2 basename_prefix paragraph names all 5 predicates with correct definitions; Mac `._*` example correctly placed |
| F-R3-10 | REFUTED — Proof 1.2 fix's new reference (`SKETCH R3 §14.3 LOCK`) correctly anchors enrichment_metadata flat-predicate decision |

### Severity ranking

1. **F-R3-1** — HIGH. OWNERSHIP_CONTRACT.md §7 line 157 carries the exact anti-pattern Stream A + dev pivot eliminated AND the DROPPED-from-MVP visibility classifier. Load-bearing canonical-current-position doc. Future planners reading this line and seeing `enrichment_metadata.review_due` + `visibility` as `@index` hot-path examples reproduce the wrong shape. Direct dev-directive violation. Mechanical inline edit fix.

2. **F-R3-2** — LOW. Precision drift in summary phrase ("5 sibling top-level @index'd predicates") doesn't match per-predicate truth (3 indexed, 2 non-indexed). Per-predicate enumeration below carries correct truth. Cosmetic.

### Recommended next action

Orchestrator absorbs F-R3-1 as orch-direct edit to OWNERSHIP_CONTRACT.md §7 line 157 (mechanical inline rewrite per F-R3-1 suggested fix). F-R3-2 absorbs in same pass (cosmetic precision improvement to OWNERSHIP_CONTRACT row 38 + design notes XII.3 row 799 — same precision drift in two places, single sweep).

Both are orch-direct (no planner re-spawn needed); both are out-of-scope-for-builder (this is canonical doc hygiene, not SPEC.md content). The R3 fix-pass clears once F-R3-1 + F-R3-2 are absorbed.

## Hylla Feedback

N/A — plan-QA touched non-Go files only (PLAN.md, SKETCH.md, SPEC.md, OWNERSHIP_CONTRACT.md, POLYGLOT_GDD_DESIGN_NOTES.md, PLAN_QA_*_R2.md). Hylla MCP is Go-only today; per memory `feedback_hylla_feedback_rebuild_only` — N/A is the correct entry when no MCP queries were run.
