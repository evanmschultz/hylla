# DROP_5.3 — Plan QA Falsification

Adversarial review of the planner's clean-rewrite decomposition for DROP_5.3 (droplet 5.3.1 + acceptance bullets A1-A38). One droplet, markdown-only SPEC amendment. Round 2; no global-sweep flag.

Charter (from spawn prompt): dev directive 2026-05-13 "DO that with QA following you. Make sure NOTHING is missed!" + "We want our plan files clean and clear. We DON'T want any old or misleading context!" — attack stale content, cross-doc inconsistencies, brittle sentinels, coverage gaps, unreflected research findings, and Plan-QA R1 regression.

Evidence sources read:
- PLAN.md (R2 clean rewrite; A1-A38)
- SKETCH.md (R3 clean rewrite; 50 sentinels, 25 LOCKS, 16 sections, 20 §16.X resolved items)
- OWNERSHIP_CONTRACT.md (§1 cross-cutting concepts; §2 invariant slots; §3-§8)
- PLAN_QA_PROOF.md (R1) and PLAN_QA_FALSIFICATION.md (R1) — durable audit trail per WORKFLOW.md
- POLYGLOT_GDD_DESIGN_NOTES.md (Parts IV, IX, XII.3, XVIII, XIX with XIX.0 revised banner, XX NEW)
- REFINEMENTS.md (DROP_5.3 research-findings section + prior drops)
- RESEARCH/FILE_UPDATE_TRACKER.md (phase status as of 2026-05-13)
- SPEC.md (current state — §1.1.X bullet list lines 17-30; §3.1.3 lines 230-244; §4.1-§4.13; §6.1-§6.10)

Verdict: **FAIL** — CONFIRMED counterexamples across two surfaces:
- **Sentinel correctness (HIGH):** §13.6 `@index(hash)` threshold is unsatisfiable as written (presumes pre-existing SPEC.md decorations that do not exist).
- **Cross-doc inconsistency (HIGH):** SKETCH §11.1 canonical §1.1.17 stub quote-text and SKETCH §11.2/§11.3 R3 correction disagree on whether `(5.7 scope)` belongs in the stub.
- **Brittleness (MEDIUM):** §6.6.4 promotion of an unnumbered paragraph to a numbered sub-heading has no heading-text guidance.
- **Stale-content (LOW):** design-notes Part XII.3 table line 798 conflates edge-level `algo_metadata` (still JSON) with node-level re-review-version-dimension (now `enrichment_algo_version` flat predicate).

Plus 5 attacks REFUTED with mitigation already in doc set, and 3 EXHAUSTED with no counterexample found.

---

## Plan — Round 2

### F-R2-1 — A4 sentinel §13.6 `@index(hash)` threshold ≥7 is unsatisfiable (CONFIRMED counterexample, HIGH)

**Attack:** PLAN A4 / SKETCH §13.6 sentinel: `grep -E '@index\(hash\)' SPEC.md` returns ≥7 (existing ≥5 + 2 new from `enrichment_algo_provenance` + `enrichment_algo_version`).

**Counterexample (rg-verified):** `rg "@index" /Users/evanschultz/Documents/Code/hylla/hylla/polyglot-foundation/SPEC.md` returns **zero matches**. SPEC.md current state contains NO `@index` annotations at all — the `@index(hash)` decorations exist only in current Hylla's runtime `schema.go`, NOT in SPEC.md narrative text.

After 5.3's diff lands, the new `@index(hash)` decorations added to SPEC.md are:
- `enrichment_algo_provenance: string @index(hash) .` (A3/A4)
- `enrichment_algo_version: string @index(hash) .` (A3/A4)
- `node_language: string @index(hash) .` (A24)
- `target_id: string @index(hash)` (A21 — declared inline)
- `parent_id: string @index(hash)` (A38 — RETAIN note, but not necessarily inlined)

Worst-case count (excluding A38 retention which doesn't require new SPEC text): 3-4. Threshold ≥7 FAILS regardless of how many of the 4-5 candidate decorations the builder lands.

**Mitigation in doc set:** NONE. SKETCH §13.6 explicitly grounds the threshold in "existing ≥5" — that premise is FALSE.

**Suggested fix:** Revise sentinel §13.6 to one of:
- (a) Lower threshold to ≥3 (just the new additions: `enrichment_algo_provenance` + `enrichment_algo_version` + `node_language`); drop the "existing ≥5" framing.
- (b) Scope the sentinel to a `git diff HEAD SPEC.md | grep -cE '^\+.*@index\(hash\)'` returns ≥3 (post-build diff count of NEW decorations).
- (c) Drop sentinel §13.6 entirely; it's a duplicate signal — sentinel §13.4 already verifies the 5 predicate names land.

Option (b) is the cleanest — it's a real check against builder regression without false dependency on baseline state.

---

### F-R2-2 — SKETCH §11.1 canonical §1.1.17 quote vs §11.2/§11.3 correction disagree (CONFIRMED counterexample, HIGH)

**Attack:** Compare SKETCH §11.1 (the literal quote-text the builder must reproduce as SPEC's §1.1.17 bullet) against SKETCH §11.2 + §11.3 (corrections on what the text MUST/MUST NOT contain) and PLAN A30 (the build contract).

**Counterexample (verbatim quotes):**

SKETCH §11.1 line 427 (block-quote of required text):

> **§1.1.17 — Bottom-up cascade ORDER is structurally observed by the execution model.** ... Concrete falsification clauses, ready-queue scheduler, goroutine pool sizing, and back-pressure are owned by §7 **(5.7 scope)**.

SKETCH §11.2-§11.3 lines 429-433 (correction prose):

> Per A24 sentinel + plan-QA F3 finding: the §1.1.17 stub MUST NOT contain literal `DROP_5.7` (would trigger A24 no-drop-ID grep). Use `§7 (5.7 scope)` form — "5.7" alone matches `[^§]\b5\.[1-9]\b` regex; surrounded by parenthesis context, OK. Final text uses `owned by §7` only — full DROP-ID stripped.
>
> (R3 correction: §11.1's text above uses `5.7 scope` — that's still flagged by A24's regex. **Builder text MUST use just `§7` with no "5.7" reference.** Updated wording: `Concrete falsification clauses, ready-queue scheduler, goroutine pool sizing, and back-pressure are owned by §7.`)

PLAN A30 line 175 (build contract):

> The §1.1.17 entry MUST end with: "Concrete falsification clauses, ready-queue scheduler, goroutine pool sizing, and back-pressure are owned by §7." NOTE: the stub text MUST NOT contain the literal `DROP_5.7` — per SKETCH §11.2 and sentinel §13.47 (see A35). Use `§7` only.

**Conflict:** SKETCH §11.1 (the canonical literal text builder is supposed to reproduce) ends with `(5.7 scope)`. SKETCH §11.2/§11.3 R3 correction PLUS PLAN A30 say drop the `(5.7 scope)` and use `§7.` only. The same document (SKETCH R3) contains both the bad text and the correction — a builder reading SKETCH §11.1 verbatim and missing §11.2/§11.3 would write `(5.7 scope)`.

**Secondary issue — A33 sentinel §13.47 doesn't catch `5.7`:** PLAN A33 sentinel §13.47: `git diff HEAD SPEC.md | grep -cE '^\+.*(DROP[_-]?5|drop[_-]?5|sub-drop|workflow/drops/)'` returns 0. This regex matches `DROP_5` / `DROP-5` / `DROP5` etc. and `sub-drop` / `workflow/drops/`. It does **NOT** match the bare token `5.7` or `5.7 scope`. SKETCH §11.2's claim that "`5.7` alone matches `[^§]\b5\.[1-9]\b` regex" refers to the OLDER A24 regex that's been DROPPED from §13.47. So even if the builder writes `(5.7 scope)`, A33 sentinel passes — the dropped regex protection is no longer there.

Net effect: if the builder follows SKETCH §11.1's block-quote literally, they ship `(5.7 scope)` into SPEC and no sentinel catches it. The "no drop-IDs in SPEC text" discipline (OWNERSHIP_CONTRACT §1 rule) fails silently.

**Mitigation in doc set:** PARTIAL — PLAN A30 and SKETCH §11.3 both correctly direct the builder to use just `§7.`. But the canonical block-quote at SKETCH §11.1 still carries the stale text. Per dev directive "clean and clear, no old or misleading context", the §11.1 block-quote should be updated.

**Suggested fix:** Three options:
- (a) Replace SKETCH §11.1 block-quote tail `owned by §7 (5.7 scope).` with `owned by §7.` to match the R3 correction. Delete the R3-correction paragraph at §11.3 (no longer needed once the block-quote is fixed).
- (b) Tighten PLAN A33 sentinel §13.47 to also catch bare `5.[1-7] scope` substrings — e.g. `git diff HEAD SPEC.md | grep -cE '^\+.*(DROP[_-]?5|drop[_-]?5|sub-drop|workflow/drops/|\b5\.[1-7] scope)'` returns 0.
- (c) Both — (a) for canonical correctness, (b) for defense-in-depth.

Option (a) is the minimum fix per dev directive on clean docs; (c) is the robust answer.

---

### F-R2-3 — A10 / Notes §6.6 promotion of unnumbered paragraph to §6.6.4 has no heading-text guidance (CONFIRMED counterexample, MEDIUM)

**Attack:** PLAN A10 + Notes "§6.6 sub-heading numbering (F14 fix)" direct the builder to promote a paragraph (not a heading) to a numbered sub-heading.

**Counterexample (rg-verified):** SPEC.md §6.6 (line 714) has three `####` sub-headings (lines 718, 728, 732) and an UNNUMBERED PARAGRAPH at line 738:

```
738: Markdown ingestion is load-bearing for research-paper artifacts (see §4.11 docs↔code edges) and for docstring-bearing source files. The rebuild ships a markdown adapter under `internal/lang/markdown/`.
```

PLAN A10 line 109 says:
> "the markdown-load-bearing paragraph becomes §6.6.4"

PLAN Notes line 237:
> "doc-format table → §6.6.1, research-spike gate → §6.6.2, never-use-ta-directly → §6.6.3, markdown-load-bearing prose → §6.6.4"

Promoting a paragraph to a `#### §6.6.4 <heading-text>` requires the builder to (1) choose a heading-text, (2) insert the new heading before the paragraph, (3) decide whether the paragraph stays as the content under the new heading or gets restructured. The PLAN does not constrain any of these.

Build-time ambiguity surfaces here. Two equally-valid builder choices:
- `#### §6.6.4 Markdown ingestion is load-bearing`
- `#### §6.6.4 Markdown-load-bearing prose`
- `#### §6.6.4 Markdown adapter scope`
- ...etc.

Each produces a DIFFERENT SPEC heading. None is "wrong" but the planner did not pin the choice. Builder discretion = uncontrolled SPEC text.

Sentinel §13.11 (`awk '/^### §6\.6/,/^### §6\.7/' SPEC.md | grep -cE 'ingest.{0,40}all'` returns ≥1) does NOT verify §6.6.4 structurally. The PLAN Notes mention `grep -cE '^#### §6\.6\.[1-4]' SPEC.md returns ≥4` as a build-time check, but this is NOT registered as an A-bullet sentinel — it's prose in Notes that the build-QA twins may or may not catch.

**Mitigation in doc set:** PARTIAL — PLAN Notes acknowledges the F14 issue and gives a manual check. Not a numbered A-bullet sentinel.

**Suggested fix:** Two changes:
- (a) Add explicit heading-text guidance to A10 (or to a new sub-bullet A10a): "When promoting the markdown-load-bearing paragraph to §6.6.4, use the heading text `#### §6.6.4 Markdown ingestion as load-bearing for docs and source-docstring artifacts` (or equivalent — builder may refine; if refining, the chosen text must convey 'markdown is load-bearing for docs + code-docstrings' in ≤80 chars)."
- (b) Promote the `grep -cE '^#### §6\.6\.[1-4]' SPEC.md returns ≥4` Notes-check to a registered sentinel under A10 (numbering §13.11a or a new §13.NN).

Either or both. Without (a), the builder choice of §6.6.4 heading-text is unconstrained and the post-5.3 SPEC text is undefined.

---

### F-R2-4 — Design notes XII.3 table line 798 conflates edge-level `algo_metadata` with node-level re-review version dimension (CONFIRMED stale content, LOW)

**Attack:** Per dev directive "no old or misleading context", scan POLYGLOT_GDD_DESIGN_NOTES for stale framings that contradict 2026-05-13 dev decisions.

**Counterexample (verbatim):** POLYGLOT_GDD_DESIGN_NOTES.md line 798 (Part XII.3 "Complete SPEC §s to amend in DROP_5"):

```
| **§4.1** | Add `algo_metadata` JSON field; name re-review version dimension | IV.6, IX.4 |
```

This row says §4.1 (SPEC) gets `algo_metadata` JSON field + re-review-version-dimension. Per 2026-05-13 decisions:
- Edge-level `algo_metadata` (Part IX.4) IS a JSON object, fine.
- BUT re-review-version-dimension now lives in `enrichment_algo_version` (NODE-level scalar predicate per SKETCH §4.1, declared in §4.1.1 NEW per A3).

Bundling these together implies they share a location. They don't:
- `algo_metadata` = edge-level, on `code.depends_on` and other edges, per Part IX.4 line 603.
- `enrichment_algo_version` = node-level, on every enriched node, per SKETCH §4.1 + §4.1.1 NEW.

SKETCH §4.4 explicitly draws this distinction:
> "The edge-level `algo_metadata` field (design notes Part IX.4 — algorithm-specific parameters like `{"embedder_model": "starcoder-1.3b", "threshold": 0.78}` on `depends_on` and other edges) is a DISTINCT field. The `enrichment_*` namespace prevents name collision."

So XII.3 table line 798 is a stale planning entry. The row should be split:
- §4.1 gets `algo_metadata` JSON edge-level field (IX.4) — STILL CORRECT.
- §4.1.1 NEW gets `enrichment_*` 5-predicate family (Stream A + R3 LOCK §14.3) — NEW SEPARATE ROW.

**Severity:** LOW. This is design-notes scaffolding-table from before the 2026-05-13 dev pivot. Anyone reading the canonical surfaces (SKETCH R3 §4 + OWNERSHIP_CONTRACT §1 row 38) gets the correct story. But XII.3 table is referenced as planning input — a future drop's planner could read line 798 and reproduce the conflation.

**Mitigation in doc set:** NONE. XII.3 table is not flagged as stale anywhere; no banner block; no R-N revised marker; no `[OBSOLETE per …]` annotation. Part XIX has an XIX.0 revised banner; Part XII does not.

**Suggested fix:** Add a banner block to Part XII.3 table or revise line 798 inline:
- (a) Inline revision: replace line 798 with two rows:
  - `| §4.1 | Add edge-level `algo_metadata` JSON field per Part IX.4 (algorithm-specific parameters on `code.depends_on` and other edges) | IX.4 |`
  - `| §4.1.1 NEW | Add 5 sibling top-level node-level `enrichment_*` predicates per SKETCH R3 §4 + LOCK §14.3 (replaces JSON-wrapper proposal); name re-review version dimension as `enrichment_algo_version` | DROP_5.3 R3 |`
- (b) Banner block prepended to XII.3: "**REVISED 2026-05-13** — Several rows in this table predate the DROP_5.3 R3 + Stream A research findings. The canonical surface for §4.1 / §4.1.1 / §4.2.X / §6.7 SPEC amendment is SKETCH R3 (`workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/SKETCH.md`) + OWNERSHIP_CONTRACT.md. This table records the original 2026-05-12 planning intent; use SKETCH R3 + OWNERSHIP_CONTRACT for current scope."

Option (b) is cheaper if other rows in XII.3 also have similar drift. Option (a) is more surgical.

---

### F-R2-5 — Sketch §15 deferred items missing tree-sitter grammar dispatch (LOW coverage gap, REFUTED with mitigation)

**Attack:** Cross-check REFINEMENTS DROP_5.3 post-MVP items against SKETCH §15 deferred items. Find post-MVP items in REFINEMENTS not reflected in SKETCH §15.

**Counterexample candidate:** REFINEMENTS line 57:
> "Tree-sitter grammar dispatch abstraction — Stream C: `next/internal/adapters/parser/treesitter/parser.go:33-38` hardcodes `tree_sitter_go.Language()` at init... Lands as part of hexagonal violation fix scope OR per-language adapter drops."

SKETCH §15 covers §15.15 (Hexagonal violation fix DROP_5c/5b) and §15.11 (Per-language DepManifestParser implementations) but no explicit "tree-sitter grammar dispatch abstraction" entry.

**Mitigation in doc set:** PRESENT. The REFINEMENTS entry explicitly routes to "hexagonal violation fix scope OR per-language adapter drops" — both of which ARE in SKETCH §15. So the item is implicitly covered by SKETCH §15.15. Not a hard counterexample.

**Mitigation:** REFUTED — REFINEMENTS routes the item to hexagonal-fix scope which SKETCH §15.15 covers. The cross-doc coherence holds.

**Suggested fix (cosmetic):** Add `§15.24 Tree-sitter grammar dispatch abstraction — see hexagonal violation fix scope (§15.15)` to SKETCH for explicit cross-reference. Optional.

---

### F-R2-6 — A33 sentinel §13.47 still permits §-anchor patterns like `5.7` bare token (CONFIRMED narrow counterexample, LOW — related to F-R2-2)

**Attack:** PLAN A33 sentinel §13.47: `git diff HEAD SPEC.md | grep -cE '^\+.*(DROP[_-]?5|drop[_-]?5|sub-drop|workflow/drops/)'` returns 0.

**Counterexample:** This regex matches `DROP_5`, `DROP-5`, `DROP5`, `drop_5`, `drop-5`, `drop5`, `sub-drop`, `workflow/drops/`. It does NOT match:
- `5.3` / `5.4` / `5.5` / `5.6` / `5.7` (bare)
- `Drop 5.3` / `Drop 5.7` (with space + capital `Drop`, no underscore)
- `DROP_5.3-text` (would match because `DROP_5` prefix)

So a builder could write into SPEC: "Per drop 5.7 scope" (lowercase `drop` + space) or "Per 5.7 scope" (no `drop` prefix), and the sentinel passes. The "no workflow drop-IDs in SPEC text" discipline is leaky.

PLAN_QA_FALSIFICATION (R1) F3 originally flagged this as the A24 vs A29 contradiction; R2's clean rewrite addressed the contradiction by removing `DROP_5.7` from A30's required text but did NOT widen the sentinel regex.

**Mitigation in doc set:** PARTIAL. PLAN A30 directs builder to use `§7` only — but discipline-by-prose is not the same as sentinel-enforced. A motivated or careless builder could ship `(5.7 scope)` and the sentinel doesn't catch it.

**Severity:** LOW. Coupled with F-R2-2's SKETCH §11.1 stale block-quote, this becomes a real risk path. Independently, the sentinel-tightness gap is a minor discipline-leak.

**Suggested fix:** Tighten sentinel §13.47 to ALSO catch bare-`<digit>.<digit>(\s|$)` patterns in contexts like `(<n>.<m> scope)`:
- `git diff HEAD SPEC.md | grep -cE '^\+.*(DROP[_-]?5|drop[_-]?5|sub-drop|workflow/drops/|[^§\d]\b5\.[1-7]\b\s)'` returns 0
- The `[^§\d]` negative-class ensures `§5.7` (§-anchor) and `v25.7` (semver) don't trigger.

Alternative: leave it as-is and lean on F-R2-2 fix (clean up SKETCH §11.1 canonical text) — that removes the source of the stale text. Either approach closes the leak.

---

### F-R2-7 — A36 heading normalization scope may not cover §5.X terminator (CONFIRMED narrow counterexample, LOW)

**Attack:** PLAN A36 directs builder to normalize §4.X and §6.X headings to `### §X.Y` prefix. But many awk-range sentinels use `^### §[0-9]` as the terminator. If §5.X headings are not normalized, awk ranges starting at §4.14 extend through §5.X and into §6.X before terminating.

**Counterexample (rg-verified):** SPEC.md §5 headings (lines 468, 483, 494, 504, 512, 524, 555, 565, 577, 586) ALL use `### 5.X` form — no `§` prefix. PLAN A36 line 191 normalization scope: "all §6.X headings it touches (§6.1 through at least §6.7, and all adjacent §6 headings that lack the `§` prefix) plus all §4.X headings it touches (§4.1 through at least §4.14)" — does NOT include §5.X.

For sentinel §13.35 (`awk '/^### §4\.14/,/^### §[0-9]/'`):
- Start: matches at the new §4.14 (after normalization).
- Terminator: matches first heading after §4.14 with `§` prefix. §5.1-§5.10 are unprefixed (skipped). §6.1-§6.7 will be prefixed after A36. So terminator matches §6.1 or later (depending on §6 normalization).

Awk range extends through §5.1-§5.10 + §6.1 (if normalized) until the first §-prefixed heading. That's not technically a bug — the §13.35 grep targets `continuous|on-write|scheduled|disabled` and (per rg verification) §5 has zero occurrences of `continuous`, `on-write`, `scheduled`. `disabled` appears in §3.1.3 (BEFORE §4.14, so outside awk range). After 5.3 adds §4.14 cadence with all four mode names, the sentinel sees ≥4 matches inside the new §4.14 alone. ✓

So this is a **bug-pattern, not a bug-instance** — the awk-range broadening doesn't break the current sentinels because the targeted regex doesn't false-positive in §5/§6. But the brittleness ratchets: any future drop that adds `disabled` / `scheduled` / `on-write` / `continuous` to §5 or §6 narrative would break §13.35 retroactively.

**Mitigation in doc set:** NONE. PLAN A36 scope explicitly excludes §5.X.

**Suggested fix:** Either:
- (a) Extend A36 normalization to ALSO cover §5.X headings (10 changes). Minor scope expansion; one-pass fix while builder is already normalizing §4 and §6.
- (b) Add an explicit normative note in A36: "§5.X headings remain unprefixed because they pre-date the §-sigil convention and are not in 5.3 scope; if a future drop adds new §5.X material the planner must include §5.X normalization in scope." Sufficient as scope-fence; doesn't fix the brittleness.
- (c) Rewrite all awk-range sentinels in §13 to use `^### §?[0-9]` (optional `§`) as the terminator — explicit narrow change. Fixes brittleness root-cause.

Option (c) is the brittleness-eliminating fix; (a) is the alignment-with-PLAN-A36 fix. Either acceptable.

---

### F-R2-8 — SKETCH §14.21 (ta-as-library) + §14.23 (3-layer doc-side) LOCKS are NOT reflected in any PLAN A-bullet AND not in "Cross-sub-drop boundaries" out-of-scope list (LOW coverage gap, REFUTED)

**Attack:** Cross-check SKETCH §14 LOCKS against PLAN A-bullets. Find LOCKS not directly authored as SPEC text by 5.3 AND not enumerated as out-of-scope.

**Counterexample candidates:**
- **§14.21 ta-as-library path (not MCP composition).** No PLAN A-bullet authors this into SPEC. Not in PLAN "Cross-sub-drop boundaries" list either.
- **§14.23 Shape-enum LLM-classification hybrid (Layer 2).** Same — no PLAN A-bullet, not in out-of-scope list.

**Reasoning:** These are dev-locked design decisions captured in:
- SKETCH §14.21 + §14.23 (the locks)
- OWNERSHIP_CONTRACT.md §1 rows 68 (ta-as-library) and 69 (doc-side 3-layer architecture)
- POLYGLOT_GDD_DESIGN_NOTES.md Part XX (XX.1-XX.7 NEW)

They do NOT generate SPEC text in 5.3 — per-format adapter implementations live in DROP_16+. So no A-bullet is needed. The implicit out-of-scope status is captured by:
- PLAN line 46-49 "Cross-sub-drop boundaries": "Per-language adapter implementations — per-language adapter drops (DROP_16+)" and "Per-type predicate enumeration for doc.*/concept.*/paper.*** — per-format adapter drops (DROP_16+)".

These two boundary rows DO cover §14.21 + §14.23 implicitly (ta consumption + Layer 2 LLM-classification are both per-format adapter concerns).

**Mitigation in doc set:** PRESENT (implicit). PLAN's "Cross-sub-drop boundaries" list covers the DROP_16+ scope, of which §14.21 and §14.23 are subsets.

**Mitigation:** REFUTED — implicit coverage holds. Not a real counterexample.

**Suggested fix (cosmetic):** Add to PLAN "Cross-sub-drop boundaries":
- "**ta-as-library integration path** — implementation in DROP_16+ adapter drops; ta-side `internal/` → `pkg/` restructure is ta-side roadmap (LOCK §14.21)."
- "**3-layer doc-side architecture (Layer 1 ta-shapes + Layer 2 LLM-shape-classification + Layer 3 line-count)** — per-format implementation in DROP_16+ adapter drops (LOCK §14.23)."

Cosmetic; not blocking. Improves cross-doc traceability.

---

### F-R2-9 — Plan-QA R1 F3 / F4 / F15 reconciliation hangs on PLAN A33 sentinel regex unchanged scope (REFUTED — R2 absorbs via A30 vocabulary fix)

**Attack:** Plan-QA R1 F3 said: A24 sentinel rejects A29's required `DROP_5.7` text. Plan-QA R1 F4+F15 said: A8 sentinel requires `[FUTURE §1.1.17]` while A29 sentinel forbids it in §6.3.

**Counterexample trace (R2 state):**
- **F3 absorption:** R2's PLAN A30 explicitly drops `DROP_5.7` from the stub text. The required text is now: "owned by §7." (period at end). PLAN A33 sentinel §13.47 still uses the unchanged regex `(DROP[_-]?5|drop[_-]?5|sub-drop|workflow/drops/)` — which does NOT match `§7` or `5.7 scope` bare. So if A30 is followed, A33 passes. ✓
- **F4+F15 absorption:** R2's PLAN A9 sentinel §13.45 has TWO halves: (a) `awk '/^### §6\.3/,/^### §[0-9]/' SPEC.md | grep -cE '\[FUTURE §1\.1\.17\]'` returns 0 (no remaining bracket-markers in §6.3); (b) `... | grep -cE '§1\.1\.17'` returns ≥1 (concrete reference present). So §6.3 has §1.1.17 anchors but NO `[FUTURE §1.1.17]` bracket-markers. PLAN A8 (merge-cascade ancestors-only) does NOT require `[FUTURE §1.1.17]` in §6.3 — A8 is about children-never-re-touch wording. R1's F4+F15 attack was based on PLAN R1's old A8 sentinel form which is now superseded. ✓

**Mitigation:** REFUTED — R2 absorbs all three R1 findings cleanly. No remaining counterexample.

**Note:** R2's A33 sentinel widening leaves the F-R2-2 / F-R2-6 leak open (bare `5.7` not caught), but that's a different issue (sentinel discipline, not R1 regression).

---

### F-R2-10 — Sentinel §13.49 / §13.44 boundary creep around §6.3 + §1.1.17 (REFUTED — R2 tightened threshold)

**Attack:** Plan-QA R1 F15 upgraded the "scheduler / pool / back-pressure" boundary check to CONFIRMED because §13.49 threshold was ≤1 but two lines were expected (§6.3 boundary + §1.1.17 stub forward-pointer).

**Counterexample trace (R2 state):** PLAN A31 sentinel §13.44 (renumbered from R1's §13.49):
> `git diff HEAD SPEC.md | grep -cE '^\+.*(ready-queue scheduler|goroutine pool size|back-pressure semantics|dispatch quota)'` returns ≤2

R2 explicitly raised the threshold from ≤1 to ≤2 (note in A31 prose: "the §6.3 boundary line + §1.1.17 stub forward-pointer line are the ONLY permissible lines containing these substrings"). The boundary text now passes.

**Mitigation:** REFUTED — R2 absorbs F15 cleanly.

**Note:** "goroutine pool size" appears in two locations: (a) SKETCH §11.1 stub block-quote contains "goroutine pool sizing"; (b) §6.3 boundary sentence contains "goroutine pool sizing". Both will be added in the same diff. §13.44 sees 2 matching lines. Threshold ≤2 satisfied. ✓

---

### F-R2-11 — A12 fail-loud enforcement clarification (REFUTED — R2 absorbs F8)

**Attack:** Plan-QA R1 F8 attacked the "fail-loud at build/test time, not runtime" claim on skip-list duplicate detection as compile-time-impossible in Go.

**Counterexample trace (R2 state):** PLAN A12 line 113:
> "Fail-loud rule stated: if the same literal appears under two different predicate types in the binary const, Hylla's test suite must fail at `mage check` time (a dedicated test `TestSkipListNoDuplicates` scans all 5 sets and calls `t.Fatal` on duplicates — this is `mage test`-time enforcement, not runtime-init)."

R2 explicitly pins the enforcement to `mage test`-time via a named test function `TestSkipListNoDuplicates` calling `t.Fatal`. This resolves F8's ambiguity.

**Mitigation:** REFUTED — R2 absorbs F8 cleanly.

---

### F-R2-12 — A38 retains parent_id + tail_symbol; no SPEC text added (REFUTED — non-additive A-bullet)

**Attack:** Why does A38 exist if it adds no SPEC text? Verify it's not vacuous.

**Counterexample trace:** PLAN A38 is a NEGATIVE acceptance bullet — it forbids the builder from adding text proposing to drop `parent_id` or `tail_symbol` or adding language-prefix to node IDs. Per LOCK §14.18 + §14.19 + §14.20. The sentinel form is implicit (no positive grep can prove the absence of a hypothetical text). A38 is documentation of the LOCK boundary for the build-QA twin to verify by reading the diff.

This is a defensible acceptance form. The build-QA twin reads `git diff HEAD SPEC.md` and verifies no new lines propose to drop `parent_id` / `tail_symbol` / add language-prefix.

**Mitigation:** REFUTED — A38 serves a legitimate negative-acceptance purpose. Not vacuous.

---

### F-R2-13 — Sentinel §13.3 wording "returns ≥3 matches" vs grep output semantics (LOW brittleness, REFUTED)

**Attack:** SKETCH §13.3: `grep -E 'enrichment_review_due' SPEC.md` returns ≥3 matches. The semantic of "matches" is ambiguous between grep's default (matching LINES output) vs occurrences vs `wc -l` chained.

**Counterexample trace:** Without `-c` flag, `grep -E` outputs matching lines themselves. The conventional builder-side interpretation is "the command output, piped to `wc -l` or similar, produces ≥3 lines." That's also `grep -cE`'s output. Either way, the threshold is line-count.

For `enrichment_review_due` to appear on ≥3 lines:
- §4.1.1 declaration line: `enrichment_review_due: bool @index(bool) .` — 1 line.
- §4.X cadence section may mention it.
- §4.4 query example may mention it (per A4's "Primary hot-path query: `@filter(eq(enrichment_review_due, true))`").

So if §4.1.1 + §4.X + §4.4 each have at least one line referencing `enrichment_review_due`, count = 3. Likely satisfied given the A-bullet directives. ✓

**Mitigation:** REFUTED — the threshold is achievable given A3/A4/A26's directives.

**Suggested cosmetic fix:** Standardize all SKETCH §13.X / PLAN sentinel wordings to either `grep -cE ... returns ≥N` or pipe to `wc -l` returns ≥N. The current mix of `grep -E ... returns ≥1 match` and `grep -cE ... returns ≥N` is internally consistent but invites builder confusion. Not blocking.

---

### F-R2-14 — Sentinel §13.31 regex misses `doc.ReferenceEntry` and `doc.DefinitionList` (LOW coverage gap, REFUTED)

**Attack:** PLAN A23 sentinel §13.31: `grep -cE '^- \*\*\`doc\.(Doc|Section|Paragraph|CodeBlock|List|Table|Blockquote|Image|Link|Figure|Equation|Citation|Abstract|Footnote|Frontmatter)\`' SPEC.md` returns ≥10.

**Counterexample (regex semantics):** The alternation `(Doc|Section|...|Frontmatter)` requires whole-token match between `doc.` and the trailing backtick. For `doc.ReferenceEntry`:
- The regex tries `Doc`, `Section`, ..., `Frontmatter` at the position right after `doc.`. None match the prefix `ReferenceEntry` (since the alternation tokens are full-word).
- Regex fails for `doc.ReferenceEntry` line.

Similarly `doc.DefinitionList` doesn't match (token `List` would match at position after `doc.`, but the next char must be backtick — actual is `i` from `Definition...`).

So 2 of SKETCH §5.1's 17 doc.* types are EXCLUDED from the regex.

**Mitigation in doc set:** PARTIAL via threshold slack. Threshold is ≥10; SKETCH §5.1 lists 17 doc.* types, of which 15 match the regex (`Doc`, `Section`, `Paragraph`, `CodeBlock`, `List`, `Table`, `Blockquote`, `Image`, `Link`, `Figure`, `Equation`, `Citation`, `Abstract`, `Footnote`, `Frontmatter`). 15 ≥ 10. ✓ Even with `doc.ReferenceEntry` and `doc.DefinitionList` missing from the regex, the threshold is achievable.

**Mitigation:** REFUTED — threshold slack absorbs the regex incompleteness.

**Suggested fix (cosmetic):** Add `ReferenceEntry` and `DefinitionList` to the alternation: `(Doc|Section|Paragraph|CodeBlock|List|ListItem|Table|TableRow|TableCell|Blockquote|Image|Link|Figure|FigureCaption|Equation|Citation|ReferenceEntry|Abstract|Footnote|DefinitionList|Frontmatter)` — completes coverage. Optional; not blocking.

---

### F-R2-15 — RESEARCH/ stream deliverables still contain pre-pivot "Option B" / "ta-as-MCP-composition" framings (EXHAUSTED — audit-trail artifact, not stale-context attack)

**Attack:** Per dev directive on stale content, scan RESEARCH/* for pre-pivot recommendations contradicting 2026-05-13 dev decisions.

**Counterexample candidates (rg-verified):**
- `RESEARCH/dgraph_v25_dep_shape.md:16, 235, 258, 350` — references "Option B" framing.
- `RESEARCH/doc_parsing_libs.md:498, 545, 670` — recommends ta-MCP-client adapter (pre-pivot).
- `RESEARCH/ta_polyglot_summary.md:566, 599` — Mode A pre-restructure uses MCP composition.

**Reasoning:** These are RESEARCH deliverables — INPUT documents to the design decision. They are not load-bearing canonical surfaces. The canonical surface for 5.3 SPEC amendment is SKETCH R3 + OWNERSHIP_CONTRACT + POLYGLOT_GDD_DESIGN_NOTES Part XIX.0 + Part XX. All three of those DO carry the post-pivot framing:
- SKETCH §14.21 LOCK + §11 etc.
- OWNERSHIP_CONTRACT row 68 explicitly says "REPLACES prior MCP-composition proposal."
- POLYGLOT_GDD_DESIGN_NOTES Part XIX.0 carries the refined-hybrid (c') banner; Part XX is NEW (post-pivot).
- FILE_UPDATE_TRACKER.md line 24 documents the "Stream B correction → dev pivot" explicitly.

Research deliverables are historical/audit-trail artifacts; they record the JOURNEY to the dev pivot. Per CLAUDE.md "Never `git rm` QA files between rounds" (also applies to research deliverables), they're durable.

A future planner reading RESEARCH/* without reading SKETCH R3 first MIGHT misread the canonical position. But that's a process discipline issue, not a stale-content issue per se.

**Mitigation:** EXHAUSTED with no actionable counterexample. Research deliverables ARE durable; the canonical surfaces correctly point past them.

**Suggested fix (optional):** Add a one-line banner to each pre-pivot RESEARCH deliverable: e.g. at the top of `dgraph_v25_dep_shape.md` line 1: "**Status (2026-05-13):** This research deliverable INFORMED but does NOT CONSTRAIN the final SPEC. See SKETCH R3 §7 (`workflow/drops/DROP_5_SPEC_REVISION/DROP_5.3_CONCEPT_EXTRACTION_AND_CASCADE/SKETCH.md`) for the canonical dep-tracking model." Not blocking; minor process hygiene.

---

### F-R2-16 — Stream A `@facets(eq(...))` filter UNKNOWN routing through A16 is correct (REFUTED)

**Attack:** Verify PLAN A16 routes the unverified `@facets(eq(...))` filter syntax to build-time Context7 verification (Stream A finding).

**Counterexample trace:** PLAN A16 line 131:
> "Regarding `@facets(eq(...))` FILTER syntax for per-edge filtering: builder verifies via Context7 at build time (SKETCH §7.5 marks this UNKNOWN). If Context7 confirms filter syntax, SPEC text commits to it; if not, SPEC text declares retrieve-then-filter-in-Go pattern (matching current Hylla). Builder does not author this without verification; escalate to orch if still inconclusive."

Plus PLAN Notes "@facets filter syntax — build-time Context7 verification" (line 243-245) reinforces the routing.

**Mitigation:** REFUTED — A16 + Notes route the Stream A UNKNOWN correctly. Path A (verify + commit) and Path B (fallback) both declared.

---

### F-R2-17 — OWNERSHIP_CONTRACT §1 cross-cutting concept rows fully cover SKETCH R3 LOCKS (EXHAUSTED — coverage verified)

**Attack:** Per dev directive on no missing context, verify every SKETCH R3 §14 LOCK is reflected in OWNERSHIP_CONTRACT §1 cross-cutting concept rows.

**Counterexample trace (LOCK-by-LOCK):**
- §14.1 single-droplet — Not an ownership concept; in SKETCH §12.
- §14.2 review_cadence default disabled — OWNERSHIP_CONTRACT §1 row 40 ("Re-review cadence §4.X").
- §14.3 enrichment_metadata flat — OWNERSHIP_CONTRACT §1 row 38.
- §14.4 children-never-re-touched — Implicit in cascade ORDER row 30.
- §14.5 ingest-all-minus-skip-list — Rows 53, 54.
- §14.5.1 5-predicate grammar — Implicit in row 54.
- §14.6 algo_scope defers to 5.6 — Implicit in row 47 (algorithm registry deep detail).
- §14.7 tier-2 always-skip — In SPEC §1.2.4.4, not a cross-cutting concept needing row.
- §14.8 doc_files composes with per_kind — In SPEC §1.2.4 composition.
- §14.9 concept-edges canonical-ID — Row 48.
- §14.10 §1.1.17 stub — Row 31 + §2 row.
- §14.11 no Go code in 5.3 — Standing principle.
- §14.12 multi-root — Row 30.
- §14.13 SCC-collapse — Row 30.
- §14.14 on-write BACKGROUND — Row 40 (implicit).
- §14.15 bracket-marker form — Standing principle.
- §14.16 refined-hybrid c' — Row 59.
- §14.17 target_id no scheme registry — Row 63.
- §14.18 no language-prefix in IDs — Row 65.
- §14.19 KEEP parent_id — Row 66.
- §14.20 KEEP tail_symbol — Row 67.
- §14.21 ta-as-library — Row 68.
- §14.22 doc.* / concept.* / paper.* stubs — Row 64.
- §14.23 3-layer doc-side — Row 69.
- §14.24 hexagonal violation DROP_6+ precondition — Row 70.
- §14.25 per-language IDBuilder DROP_5b — Row 72.

All 25 LOCKS have OWNERSHIP_CONTRACT representation or are standing principles.

**Mitigation:** EXHAUSTED — coverage is complete. No counterexample.

---

### F-R2-18 — Plan-QA R1 F6 heading-format § prefix — R2 absorbs via A36 (REFUTED)

**Attack:** Verify Plan-QA R1 F6 (heading-format inconsistency breaks 14+ awk-range sentinels) is absorbed by R2.

**Counterexample trace:** PLAN A36 line 191 directs builder to normalize ALL §6.X and §4.X headings to `### §X.Y` form during the same diff. Sentinel: `grep -cE '^### [0-9]+\.[0-9]' SPEC.md` in §4 and §6 ranges returns 0 after diff (no un-prefixed `### N.M` headings remain in those sections).

**Mitigation:** REFUTED — R2 absorbs F6 cleanly via A36. (See F-R2-7 for the residual §5.X scope concern — separate, narrower issue.)

---

### F-R2-19 — Stream E findings on `parent_id` + `tail_symbol` + ID-gen reflected in OWNERSHIP_CONTRACT + LOCKS (EXHAUSTED)

**Attack:** Verify Stream E research findings (parent_id direction, tail_symbol persistence, code ID-gen polyglot status) are durable in OWNERSHIP_CONTRACT + SKETCH LOCKS.

**Counterexample trace:**
- Stream E parent_id direction (containment, not inbound-deps) — OWNERSHIP_CONTRACT row 66 + SKETCH §14.19.
- Stream E tail_symbol field + per-language derivation — OWNERSHIP_CONTRACT row 67 + SKETCH §14.20.
- Stream E ID-gen deterministic but Go-shaped — OWNERSHIP_CONTRACT row 72 + SKETCH §14.25.

**Mitigation:** EXHAUSTED — all Stream E findings captured. No counterexample.

---

### F-R2-20 — Stream D ta restructure tracked in REFINEMENTS post-MVP (EXHAUSTED)

**Attack:** Verify Stream D ta `internal/` → `pkg/` restructure plan is in REFINEMENTS as a post-MVP item.

**Counterexample trace:** REFINEMENTS line 47: "ta `internal/` → `pkg/` restructure — Stream D §8 documents the 14-package restructure ta needs for `go mod` library consumption. ... 10-15 sprint roadmap in `POLYGLOT_REQUIREMENTS_FOR_TA.md` §11 (M1-M9). NOT blocking hylla-next MVP if ta-as-library path delays — but it IS the chosen path per dev decision 2026-05-13..."

Plus OWNERSHIP_CONTRACT row 68 + SKETCH §14.21 + §15.23 reference the restructure.

**Mitigation:** EXHAUSTED — Stream D findings captured. No counterexample.

---

### F-R2-21 — Stream C 13 structural flaws — partial coverage (LOW gap, refuted)

**Attack:** Stream C found 13 structural flaws in current Hylla. Verify all 13 are routed somewhere (REFINEMENTS, SKETCH §15, OWNERSHIP_CONTRACT cross-sub-drop).

**Counterexample candidates (sampling Stream C flaws as referenced in OWNERSHIP_CONTRACT row 70 + REFINEMENTS):**
- Hexagonal violation (parser.go imports golang.*) — OWNERSHIP_CONTRACT row 70 + REFINEMENTS line 50 + SKETCH §15.15.
- CLI 15.8KLOC monolith — REFINEMENTS line 51 + SKETCH §15.18.
- code.Block decomp — OWNERSHIP_CONTRACT row 71 + REFINEMENTS line 54.
- code.Comment first-class — REFINEMENTS line 52 + SKETCH §15.17.
- Tree-sitter grammar dispatch — REFINEMENTS line 57.
- Stringified-JSON relation maps (dual-write anti-pattern) — SKETCH §7 + OWNERSHIP_CONTRACT row 59.

The full 13-flaw list from Stream C is not explicitly enumerated 1-by-1 in REFINEMENTS, but the high-impact flaws are routed. Lower-priority flaws may be implicit in the "post-MVP refinement" framing.

**Mitigation:** REFUTED — high-impact flaws routed; lower-priority flaws covered by general post-MVP framing in REFINEMENTS line 51 ("Structurally wrong but not MVP-blocking. Post-MVP refactor into per-concern sub-packages").

**Suggested fix (optional):** Could explicitly enumerate the 13 flaws in REFINEMENTS as separate bullets for traceability. Not blocking.

---

### F-R2-22 — Coverage of dev directive "we want our plan files clean and clear" (CONFIRMED via F-R2-2, F-R2-4)

**Attack:** Per dev directive 2026-05-13: "We want our plan files clean and clear. We DON'T want any old or misleading context!"

**Counterexample (combined finding):** Two locations carry stale or misleading context:
1. SKETCH §11.1 block-quote (canonical §1.1.17 stub text) ends with `(5.7 scope)` — flagged as stale by SKETCH's own §11.3 R3 correction note. (F-R2-2)
2. POLYGLOT_GDD_DESIGN_NOTES Part XII.3 table line 798 — conflates edge-level `algo_metadata` with node-level re-review-version-dimension. (F-R2-4)

Both are CONFIRMED instances of "old or misleading context" the dev directive forbids.

**Mitigation:** PARTIAL — PLAN A30 and OWNERSHIP_CONTRACT rows 38/47 + SKETCH §4.4 distinguish correctly, but the source docs (SKETCH §11.1 canonical block-quote + design notes XII.3 table) carry the stale text.

**Suggested fix:** Per individual finding fixes — F-R2-2's SKETCH §11.1 block-quote update + F-R2-4's design notes XII.3 row revision (or banner block).

---

## Verdict

**FAIL — Round 2.**

Substantive findings:

| ID | Severity | Issue | Mitigation status |
|---|---|---|---|
| F-R2-1 | HIGH | A4 sentinel §13.6 `@index(hash)` threshold ≥7 unsatisfiable | No mitigation; rewrite needed |
| F-R2-2 | HIGH | SKETCH §11.1 stub block-quote contains stale `(5.7 scope)` contradicting §11.3 correction + PLAN A30 | Partial mitigation via A30; canonical source needs cleanup |
| F-R2-3 | MEDIUM | A10 §6.6.4 paragraph→heading promotion lacks heading-text guidance | Partial via Notes; needs A-bullet sentinel |
| F-R2-4 | LOW | Design notes Part XII.3 line 798 conflates edge-level + node-level metadata | None; needs banner or inline revision |
| F-R2-6 | LOW | A33 sentinel §13.47 leaks bare `5.7` token | None; needs regex tightening OR F-R2-2 fix |
| F-R2-7 | LOW | A36 heading normalization scope omits §5.X | None; needs scope expansion OR awk terminator fix |

Refuted / exhausted (no counterexample):

| ID | Outcome |
|---|---|
| F-R2-5 | REFUTED — implicit coverage of tree-sitter dispatch via hexagonal-fix routing |
| F-R2-8 | REFUTED — §14.21 + §14.23 implicit out-of-scope via per-format adapter drops |
| F-R2-9 | REFUTED — R2 absorbs R1 F3/F4/F15 via A30 vocabulary fix |
| F-R2-10 | REFUTED — §13.44 threshold raised to ≤2 |
| F-R2-11 | REFUTED — R2 pins skip-list dup enforcement to `mage test` via `TestSkipListNoDuplicates` |
| F-R2-12 | REFUTED — A38 is legitimate negative-acceptance bullet |
| F-R2-13 | REFUTED — sentinel "matches" wording achievable |
| F-R2-14 | REFUTED — A23 regex threshold slack absorbs missing `ReferenceEntry` / `DefinitionList` |
| F-R2-15 | EXHAUSTED — RESEARCH artifacts are durable audit trail; canonical surfaces correctly point past them |
| F-R2-16 | REFUTED — A16 + Notes correctly route Stream A `@facets` filter UNKNOWN to build time |
| F-R2-17 | EXHAUSTED — 25 SKETCH LOCKS all covered in OWNERSHIP_CONTRACT or as standing principles |
| F-R2-18 | REFUTED — R2 absorbs R1 F6 via A36 |
| F-R2-19 | EXHAUSTED — Stream E findings durable in OWNERSHIP_CONTRACT + SKETCH LOCKS |
| F-R2-20 | EXHAUSTED — Stream D ta restructure durable in REFINEMENTS + OWNERSHIP_CONTRACT |
| F-R2-21 | REFUTED — Stream C 13 flaws routed (high-impact explicit; low-impact implicit) |
| F-R2-22 | CONFIRMED (composite of F-R2-2 + F-R2-4) — dev "clean and clear" directive violated in two specific spots |

Severity ranking (highest plan-blocking impact first):

1. **F-R2-1** — A4 sentinel §13.6 unsatisfiable threshold. Builder will hit build-time sentinel failure with no path forward without orch intervention.
2. **F-R2-2** — SKETCH §11.1 canonical stub text contradicts PLAN A30. Builder reading SKETCH §11.1 literally writes wrong text. Dev directive on clean docs violated.
3. **F-R2-3** — §6.6.4 heading-text unspecified. Builder discretion produces undefined SPEC heading text.
4. **F-R2-4** — Design notes XII.3 line 798 stale conflation. Future planners may misread.
5. **F-R2-6** — A33 sentinel `5.7` leak (narrow; coupled with F-R2-2).
6. **F-R2-7** — A36 scope omits §5.X (brittleness-pattern; no current-instance bug).

Recommended next action: orchestrator presents F-R2-1 through F-R2-4 as planner R3 absorption candidates. F-R2-1 is mechanical (sentinel threshold rewrite, no dev call). F-R2-2 + F-R2-4 are dev-confirmable per the "clean and clear" directive. F-R2-3 needs planner discretion on heading-text language OR a small dev call. F-R2-6 + F-R2-7 are mechanical sentinel/scope tightening that can ride along.

## Hylla Feedback

N/A — plan-QA touched non-Go files only (PLAN.md, SKETCH.md, SPEC.md, OWNERSHIP_CONTRACT.md, POLYGLOT_GDD_DESIGN_NOTES.md, REFINEMENTS.md, FILE_UPDATE_TRACKER.md). Hylla MCP was not queried in this pass; Hylla is Go-only today. No fallback misses to record.
